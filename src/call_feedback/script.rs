use super::{Bodies, Target};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

pub(crate) const EXTENSION: &[u8; 4] = b"CFB\x01";
pub(crate) const MAX_SITES: usize = 1024;
pub(crate) const GUARDS_PER_FUNCTION: usize = 4;
pub(crate) const GUARDS_PER_UNIT: usize = 256;
pub(crate) const MAX_CALLER_INSNS: usize = 700;
pub(crate) const MAX_NUMBER_BODY_BYTES: usize = 1024;
pub(crate) const UNIT_CODE_BUDGET: usize = 512 << 10;

#[derive(Debug)]
pub(crate) struct CodeBudgetExceeded;

impl std::fmt::Display for CodeBudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("script call feedback exceeds its unit code budget")
    }
}

impl std::error::Error for CodeBudgetExceeded {}
const SITE_BYTES: usize = 20;

/// Caller byte span and a byte offset from its start, then target byte span.
/// All positions are in the exact source identified by the history key.
pub type SiteKey = (u32, u32, u32);
pub type Span = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
    pub site: SiteKey,
    pub target: Span,
}

pub type ScriptTable = Vec<Site>;

/// None means that the site is polymorphic or its observed target cannot be
/// represented in this source. Keep those tombstones while the script lives
/// in history, including across later monomorphic visits.
type Observation = (SiteKey, Option<Span>);

#[derive(Clone, Default)]
pub(crate) struct Observations(Vec<Observation>);

impl Observations {
    pub(crate) fn new() -> Self {
        Self::default()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Observation> {
        self.0.iter()
    }
    pub(crate) fn allocated_bytes(&self) -> usize {
        self.0.capacity() * size_of::<Observation>()
    }
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
    #[cfg(test)]
    pub(crate) fn insert(&mut self, site: SiteKey, target: Option<Span>) {
        match self.0.binary_search_by_key(&site, |entry| entry.0) {
            Ok(at) => self.0[at].1 = target,
            Err(at) => self.0.insert(at, (site, target)),
        }
    }
}

pub(crate) fn observe(entries: &mut Observations, site: SiteKey, observed: Option<Span>) {
    match entries.0.binary_search_by_key(&site, |entry| entry.0) {
        Ok(at) if entries.0[at].1 != observed => entries.0[at].1 = None,
        Err(at) if observed.is_some() && entries.0.len() < MAX_SITES => {
            entries.0.insert(at, (site, observed));
        }
        _ => {}
    }
}

/// Outstanding observations collected without the history lock. Room for
/// every tracked site plus one table's worth of new candidates.
pub(crate) struct Capture {
    known: Option<std::sync::Arc<Observations>>,
    incoming: Observations,
    new_sites: usize,
    untracked_unusable: Vec<SiteKey>,
}

impl Capture {
    pub(crate) fn new(known: Option<std::sync::Arc<Observations>>) -> Self {
        Self {
            known,
            incoming: Observations::new(),
            new_sites: 0,
            untracked_unusable: Vec::new(),
        }
    }

    pub(crate) fn observe(&mut self, site: SiteKey, target: Option<Span>) {
        let entries = &mut self.incoming.0;
        match entries.binary_search_by_key(&site, |entry| entry.0) {
            Ok(at) if entries[at].1 != target => entries[at].1 = None,
            Ok(_) => {}
            Err(at) => {
                let known = self.known.as_ref().is_some_and(|known| {
                    known.0.binary_search_by_key(&site, |entry| entry.0).is_ok()
                });
                if known || (target.is_some() && self.new_sites < MAX_SITES) {
                    self.new_sites += usize::from(!known);
                    entries.insert(at, (site, target));
                } else if target.is_none() {
                    // Another drain may admit this site while we read guest
                    // memory. It is tested against the table at merge time.
                    self.untracked_unusable.push(site);
                }
            }
        }
    }

    pub(crate) fn finish(mut self) -> Captured {
        self.untracked_unusable.sort_unstable();
        self.untracked_unusable.dedup();
        Captured { incoming: self.incoming, untracked_unusable: self.untracked_unusable }
    }
}

pub(crate) struct Captured {
    incoming: Observations,
    untracked_unusable: Vec<SiteKey>,
}

impl Captured {
    pub(crate) fn is_empty(&self) -> bool {
        self.incoming.is_empty() && self.untracked_unusable.is_empty()
    }

    pub(crate) fn merge_into(self, tracked: &mut Observations) {
        // Search at most the retained table, even if this dispatch observed
        // many sites that have never qualified. No new tombstones are made
        // from unusable-only observations.
        if !self.untracked_unusable.is_empty() {
            for (site, target) in &mut tracked.0 {
                if target.is_some() && self.untracked_unusable.binary_search(site).is_ok() {
                    *target = None;
                }
            }
        }
        for (site, target) in self.incoming.0 {
            observe(tracked, site, target);
        }
    }
}

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    super::enabled()
        && *ON.get_or_init(|| {
            std::env::var_os("OFFSCRIPT_SCRIPT_CALL_FEEDBACK").is_none_or(|v| v != "0")
        })
}

impl Site {
    fn words(self) -> [u32; 5] {
        let (start, end, offset) = self.site;
        [start, end, offset, self.target.0, self.target.1]
    }

    fn from_bytes(bytes: &[u8]) -> Self {
        let mut words = bytes
            .chunks_exact(4)
            .map(|word| u32::from_le_bytes(word.try_into().unwrap()));
        let mut next = || words.next().unwrap();
        Self {
            site: (next(), next(), next()),
            target: (next(), next()),
        }
    }

    fn valid(self, source: &str) -> bool {
        let (start, end, offset) = self.site;
        let (target_start, target_end) = self.target;
        start < end
            && target_start < target_end
            && offset < end - start
            && self.words().iter().enumerate().all(|(i, &at)| {
                source.is_char_boundary(if i == 2 { start + at } else { at } as usize)
            })
    }
}

pub(crate) fn append_extension(bytes: &mut Vec<u8>, sites: &ScriptTable) -> Result<()> {
    if !sites.is_empty() {
        ensure!(
            sites.len() <= MAX_SITES,
            "snapshot call feedback exceeds site limit"
        );
        bytes.extend_from_slice(EXTENSION);
        bytes.extend_from_slice(&((sites.len() * SITE_BYTES) as u32).to_le_bytes());
        for site in sites {
            for word in site.words() {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
    }
    Ok(())
}

pub(crate) fn decode_extension<'a>(
    tail: &'a [u8],
    source: &str,
) -> Result<(ScriptTable, &'a [u8])> {
    let Some(tail) = tail.strip_prefix(EXTENSION) else {
        return Ok((Vec::new(), tail));
    };
    let (length, rest) = tail
        .split_at_checked(4)
        .context("truncated snapshot call feedback length")?;
    let length = u32::from_le_bytes(length.try_into().unwrap()) as usize;
    ensure!(
        length != 0 && length <= SITE_BYTES * MAX_SITES && length % SITE_BYTES == 0,
        "invalid snapshot call feedback length"
    );
    let (payload, rest) = rest
        .split_at_checked(length)
        .context("truncated snapshot call feedback")?;
    let sites = || payload.chunks_exact(SITE_BYTES).map(Site::from_bytes);
    let mut previous = None;
    for site in sites() {
        ensure!(
            previous.is_none_or(|previous| previous < site.site) && site.valid(source),
            "invalid snapshot call feedback position"
        );
        previous = Some(site.site);
    }
    // The entire extension, including the boundary of a following legacy
    // parameter trailer, is checked before reserving the table.
    ensure!(
        rest.is_empty() || rest.starts_with(crate::dynamic::SNAPSHOT_PARAM_FEEDBACK_EXT),
        "trailing bytes after snapshot call feedback"
    );
    Ok((sites().collect(), rest))
}

/// The syntax check can prove that a wide fixed-arity call never has a scalar
/// site. Use the same filter for the key and the compiler: even an unused
/// nomination could otherwise change its caller's priority under the caps.
pub(crate) fn source_sites<'a>(
    source: &str,
    sites: &'a ScriptTable,
    program: Option<&oxc_ast::ast::Program<'_>>,
) -> Vec<&'a Site> {
    use oxc_ast::ast::{CallExpression, Expression};
    use oxc_ast_visit::{Visit, walk::walk_call_expression};
    use oxc_span::GetSpan;
    if !enabled() || sites.is_empty() || sites.len() > MAX_SITES { return Vec::new(); }

    struct Arities(BTreeMap<u32, u8>);
    impl<'a> Visit<'a> for Arities {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let position = match call.callee.get_inner_expression() {
                Expression::StaticMemberExpression(member) => member.property.span.start,
                Expression::ComputedMemberExpression(member) => member.expression.span().start,
                Expression::PrivateFieldExpression(member) => member.field.span.start,
                callee => callee.span().start,
            };
            if let Some(flags) = self.0.get_mut(&position) {
                // Parenthesized nested calls can share one source offset.
                // Suppress it only if every matching call is provably wide.
                let wide = call.arguments.len() > 4 && call.arguments.iter().all(|arg| arg.as_expression().is_some());
                *flags |= if wide { 1 } else { 2 };
            }
            walk_call_expression(self, call);
        }
    }
    let mut arities = Arities(sites.iter().filter(|site| site.valid(source))
        .map(|site| (site.site.0 + site.site.2, 0)).collect());
    if !arities.0.is_empty() && !source.starts_with('\u{feff}') {
        if let Some(program) = program {
            arities.visit_program(program);
        } else {
            let arena = oxc_allocator::Allocator::default();
            let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script()).parse();
            if parsed.diagnostics.is_empty() {
                arities.visit_program(&parsed.program);
            }
        }
    }
    sites.iter().filter(|site| site.valid(source) && arities.0[&(site.site.0 + site.site.2)] != 1).collect()
}

/// Conservative source identity for the nominations. Unknown positions,
/// spans and later compiler choices remain part of the key.
pub(crate) fn cache_digest(source: &str, sites: &ScriptTable) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut digest = None;
    for site in source_sites(source, sites, None) {
        let digest = digest.get_or_insert_with(Sha256::new);
        for word in site.words() {
            digest.update(word.to_le_bytes());
        }
    }
    digest.map(|digest| digest.finalize().into())
}

pub(crate) fn extend_cache_key(bytes: &mut Vec<u8>, digest: Option<[u8; 32]>) {
    bytes.extend_from_slice(EXTENSION);
    bytes.extend_from_slice(&[
        u8::from(enabled()),
        u8::from(super::enabled()),
        u8::from(super::stats()),
        u8::from(crate::spec_inline::enabled()),
    ]);
    bytes.extend_from_slice(crate::units::optimization_tag().as_bytes());
    if let Some(digest) = digest {
        bytes.extend_from_slice(&digest);
    }
}

/// Rebind only nominated spans. A range with multiple body names is
/// ambiguous and deliberately left out. Resolve UTF-16 reflection ranges
/// from byte spans once, in the worker, without changing the wire format.
pub(crate) fn bodies(source: &str, sites: &[&Site], sources: &jawsm::SourceTable) -> Bodies {
    if sites.is_empty() {
        return Bodies::new();
    }
    let index = (!source.is_ascii()).then(|| crate::lazy::SourceIndex::new(source));
    let to_units = |(start, end): Span| {
        index.as_ref().map_or((start, end), |index| {
            (
                index.position(start as usize).utf16,
                index.position(end as usize).utf16,
            )
        })
    };
    let mut wanted = BTreeMap::<Span, Option<&str>>::new();
    let mut positions = Vec::with_capacity(sites.len());
    for site in sites {
        let caller = to_units((site.site.0, site.site.1));
        let target = to_units(site.target);
        wanted.insert(caller, None);
        wanted.insert(target, None);
        positions.push((caller, site.site.2, target));
    }
    let Some(&identity) = sources.scripts().first() else {
        return Bodies::new();
    };
    let mut ambiguous = BTreeSet::new();
    for (name, script, start, end) in sources.function_ranges() {
        if script == identity
            && let Some(slot) = wanted.get_mut(&(start, end))
        {
            if slot.is_some_and(|existing| existing != name) {
                ambiguous.insert((start, end));
            }
            *slot = Some(name);
        }
    }
    let mut bodies = Bodies::new();
    for (caller, offset, target) in positions {
        if ambiguous.contains(&caller) || ambiguous.contains(&target) {
            continue;
        }
        if let (Some(caller), Some(target)) = (wanted[&caller], wanted[&target]) {
            bodies
                .entry(caller.trim_start_matches('$').to_owned())
                .or_default()
                .insert(
                    offset,
                    Target {
                        body: target.trim_start_matches('$').to_owned(),
                        construct: false,
                        protocol: false,
                        // A span does not say; the receiver guard decides.
                        arrow: false,
                        clone_of: None,
                    },
                );
        }
    }
    bodies
}
