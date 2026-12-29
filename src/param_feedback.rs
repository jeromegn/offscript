//! Store-owned, non-rooting parameter-kind feedback.
//!
//! Tier 0 records a general value-kind bitmask and compact object-shape id for
//! up to `MAX_PARAMS` parameters of each tierable function in a fixed trailer
//! immediately after the record's `scope_keys` table (zero GC roots, zero
//! allocations). Snapshots carry `ParamKind` across tier-up requests,
//! per-origin `TierUpHistory`, and `ScriptSnapshot` whole-script precompiles.
//! Consumers emit guarded typed entries for always-Number parameters and for
//! parameters that only ever held Number-element typed arrays (with or
//! without a Number parameter beside them), and value-kind facts
//! (`Fact::Value`, `Fact::ValueOrNullish`) for parameters that only held
//! Booleans, Arrays, ordinary objects or functions (strings are opt-in,
//! `string_facts`), alone or with `null`/`undefined`: their truthiness and
//! strict-equality tests try that kind first, with the general predicate
//! for every other value (`numeric_locals::value_kind_sites`). Facts use
//! only store-independent value kinds, never raw shape ids, which are not
//! portable across Stores.
use std::collections::{BTreeMap, HashMap};

use jawsm::type_hints::{Fact, FunctionHint, ValueKind};
use sha2::{Digest, Sha256};

/// Maximum number of leading formal parameters recorded per function.
pub(crate) const MAX_PARAMS: usize = 8;

/// Maximum serialized/accounted parameter-feedback bytes per script snapshot
/// and per origin `TierUpHistory`.
pub(crate) const MAX_FEEDBACK_BYTES: usize = 256 << 10;

/// Maximum number of function entries accepted in one script's feedback table.
pub(crate) const MAX_FEEDBACK_FUNCTIONS: usize = 4096;

/// Accounted memory footprint of one script's `ScriptTable` payload.
pub(crate) fn table_bytes(functions: &ScriptTable) -> usize {
    functions
        .values()
        .map(|params| 32 + params.len() * std::mem::size_of::<ParamKind>())
        .sum()
}

pub const KIND_SMALL_INT: u32 = 1 << 0;
pub const KIND_NUMBER: u32 = 1 << 1;
pub const KIND_STRING: u32 = 1 << 2;
pub const KIND_OBJECT: u32 = 1 << 3;
pub const KIND_ARRAY: u32 = 1 << 4;
pub const KIND_TYPED_ARRAY: u32 = 1 << 5;
pub const KIND_BOOLEAN: u32 = 1 << 6;
pub const KIND_NULL: u32 = 1 << 7;
pub const KIND_UNDEFINED: u32 = 1 << 8;
pub const KIND_FUNCTION: u32 = 1 << 9;
pub const KIND_OTHER: u32 = 1 << 10;

pub const SHAPE_NONE: u32 = 0;
pub const SHAPE_MULTI: u32 = u32::MAX;

/// General observed kind summary for one parameter position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ParamKind {
    /// Bitmask of `KIND_*` flags observed at this parameter position.
    pub kinds: u32,
    /// `0` if no plain object observed, `shape_id + 1` if every plain object
    /// shared one compact shape, or `u32::MAX` (`SHAPE_MULTI`) if >1 shape or
    /// an unshaped/dictionary object was observed.
    pub shape: u32,
}

impl ParamKind {
    pub fn merge(&mut self, other: ParamKind) {
        self.kinds |= other.kinds;
        self.shape = match (self.shape, other.shape) {
            (SHAPE_NONE, s) | (s, SHAPE_NONE) => s,
            (a, b) if a == b => a,
            _ => SHAPE_MULTI,
        };
    }

    pub fn is_number(self) -> bool {
        self.kinds != 0 && (self.kinds & !(KIND_SMALL_INT | KIND_NUMBER)) == 0
    }

    pub fn is_number_elements(self) -> bool {
        self.kinds == KIND_TYPED_ARRAY
    }

    /// The one non-numeric value kind this position held, with whether it
    /// also held `null` or `undefined`. Objects include typed arrays (both
    /// are `$Object`s); anything else mixed in (`KIND_OTHER`: symbols,
    /// BigInts, host references) gives no fact.
    pub fn value_kind(self) -> Option<(ValueKind, bool)> {
        let nullish = KIND_NULL | KIND_UNDEFINED;
        let kinds = self.kinds & !nullish;
        let kind = match kinds {
            KIND_BOOLEAN => ValueKind::Boolean,
            KIND_STRING => ValueKind::String,
            KIND_ARRAY => ValueKind::Array,
            KIND_FUNCTION => ValueKind::Function,
            k if k == KIND_OBJECT || k == KIND_OBJECT | KIND_TYPED_ARRAY => ValueKind::Object,
            _ => return None,
        };
        Some((kind, self.kinds & nullish != 0))
    }

    /// The fact this position gives its function, if any.
    pub fn fact(self) -> Option<Fact> {
        if self.is_number() {
            Some(Fact::Number)
        } else if self.is_number_elements() {
            Some(Fact::NumberElements)
        } else if !value_facts() {
            None
        } else {
            match self.value_kind()? {
                (ValueKind::String, _) if !string_facts() => None,
                (kind, false) => Some(Fact::Value(kind)),
                (kind, true) => Some(Fact::ValueOrNullish(kind)),
            }
        }
    }
}

/// String facts (kind-first string truthiness, -0.8% instructions on a
/// string-parameter microbenchmark) are opt-in with
/// `OFFSCRIPT_PARAM_STRING_FACTS=1`: `dynamic`'s snapshot test still pins
/// string-only feedback to the plain cache bucket (non-code-affecting).
pub(crate) fn string_facts() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("OFFSCRIPT_PARAM_STRING_FACTS").is_some_and(|v| v == "1")
    })
}

/// `OFFSCRIPT_PARAM_VALUE_FACTS=0` keeps only the numeric facts (for
/// measurements); the hint digests then match a build without them.
pub(crate) fn value_facts() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("OFFSCRIPT_PARAM_VALUE_FACTS").is_none_or(|v| v != "0")
    })
}

/// Namespace-local function id -> observed parameter kinds (for `LazyRequest`).
pub type Snapshot = BTreeMap<u32, Vec<ParamKind>>;

/// Script source byte span `(start, end)` -> observed parameter kinds (for
/// `TierUpHistory` and `ScriptSnapshot`).
pub type ScriptTable = BTreeMap<(u32, u32), Vec<ParamKind>>;

/// Parameters that give their function a code-affecting fact
/// (`function_hint`): always-Number ones, Number-element typed arrays and
/// the value-kind facts. Embedders refresh a whole-script compile when this
/// count grows.
pub(crate) fn numeric_hint_count(table: &ScriptTable) -> u32 {
    if !enabled() { return 0; }
    table.values()
        .flat_map(|params| &params[..params.len().min(MAX_PARAMS)])
        .filter(|kind| kind.fact().is_some())
        .count() as u32
}

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("OFFSCRIPT_PARAM_FEEDBACK").is_none_or(|v| v != "0")
    })
}

/// Infinite-threshold runs cannot promote functions, so keep their tier-0
/// runtime and record layout identical to disabled mode.
pub(crate) fn collecting() -> bool {
    static COLLECTING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COLLECTING.get_or_init(|| {
        enabled()
            && std::env::var_os("OFFSCRIPT_TIER_THRESHOLD").is_none_or(|v| v != "inf")
    })
}

pub(crate) fn stats() -> bool {
    static STATS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STATS.get_or_init(|| std::env::var_os("OFFSCRIPT_PARAM_FEEDBACK_STATS").is_some())
}

pub(crate) fn cache_tag() -> &'static str {
    if !enabled() {
        ""
    } else if !collecting() {
        "-pf2-dormant"
    } else {
        "-pf2"
    }
}

pub(crate) fn recorded_params(parameters: u32, no_tierup: bool, suspension: u8, threshold: u32) -> usize {
    if !collecting() || no_tierup || suspension != 0 || threshold == u32::MAX || parameters == 0 {
        0
    } else {
        (parameters as usize).min(MAX_PARAMS)
    }
}

pub(crate) fn max_trailer_len(parameters: u32, no_tierup: bool, suspension: u8) -> usize {
    recorded_params(parameters, no_tierup, suspension, 0) * 8
}

pub(crate) fn trailer_len(parameters: u32, no_tierup: bool, suspension: u8, threshold: u32) -> usize {
    recorded_params(parameters, no_tierup, suspension, threshold) * 8
}

pub(crate) fn append_trailer(
    code: &mut Vec<u8>,
    parameters: u32,
    no_tierup: bool,
    suspension: u8,
    threshold: u32,
) -> bool {
    let count = recorded_params(parameters, no_tierup, suspension, threshold);
    if count == 0 {
        return false;
    }
    code.resize(code.len() + count * 8, 0);
    true
}

pub(crate) fn source_hash(source: &str) -> [u8; 32] {
    Sha256::digest(source.as_bytes()).into()
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// Snapshot parameter feedback for `ids` on the Store thread. No GC roots.
///
/// Only reads records explicitly tagged with engine-written `HAS_PARAM_FEEDBACK`
/// (and never deferred stubs); parameter count is derived solely from the
/// engine-written header `parameters` field clamped to `MAX_PARAMS`.
pub(crate) fn snapshot(
    data: &[u8],
    directory: usize,
    base: u32,
    ids: &[u32],
) -> Snapshot {
    if !enabled() || directory == 0 {
        return Snapshot::new();
    }
    let mut out = Snapshot::new();
    for &id in ids {
        let Some(index) = base.checked_add(id).and_then(|n| (n as usize).checked_mul(4)) else {
            continue;
        };
        let Some(dir_slot) = directory.checked_add(index) else {
            continue;
        };
        let Some(header) = word(data, dir_slot).filter(|h| *h != 0).map(|h| h as usize) else {
            continue;
        };
        let Some(flags) = header.checked_add(20).and_then(|a| word(data, a)) else {
            continue;
        };
        if (flags & crate::tier0::HAS_PARAM_FEEDBACK) == 0
            || (flags & crate::tier0::deferred::FLAG) != 0
        {
            continue;
        }
        let Some(parameters) = header.checked_add(4).and_then(|a| word(data, a)) else {
            continue;
        };
        let count = (parameters as usize).min(MAX_PARAMS);
        if count == 0 {
            continue;
        }
        let Some(scope_keys) = header.checked_add(24).and_then(|a| word(data, a)).map(|p| p as usize) else {
            continue;
        };
        let Some(scope_count) = header.checked_add(28).and_then(|a| word(data, a)).map(|n| n as usize) else {
            continue;
        };
        let Some(at) = scope_count.checked_mul(8).and_then(|n| scope_keys.checked_add(n)) else {
            continue;
        };
        let Some(end) = at.checked_add(count * 8) else {
            continue;
        };
        if end > data.len() {
            continue;
        }
        let mut params = Vec::with_capacity(count);
        let mut any = false;
        for i in 0..count {
            let slot = at + i * 8;
            let (Some(kinds), Some(shape)) = (word(data, slot), word(data, slot + 4)) else {
                any = false;
                break;
            };
            any |= kinds != 0;
            params.push(ParamKind { kinds, shape });
        }
        if any {
            out.insert(id, params);
        }
    }
    out
}

fn fact_tag(fact: Option<Fact>) -> u8 {
    let kind = |kind| match kind {
        ValueKind::Boolean => 0,
        ValueKind::String => 1,
        ValueKind::Array => 2,
        ValueKind::Object => 3,
        ValueKind::Function => 4,
    };
    match fact {
        None => 0,
        Some(Fact::Number) => 1,
        Some(Fact::NumberElements) => 2,
        Some(Fact::Value(k)) => 0x10 | kind(k),
        Some(Fact::ValueOrNullish(k)) => 0x20 | kind(k),
    }
}

/// One byte per parameter, with zeroes for the unused suffix. The same
/// function in an identical program has the same formal parameter count.
pub(crate) fn hint_tags(params: &[ParamKind]) -> u64 {
    let mut tags = [0; MAX_PARAMS];
    for (tag, param) in tags.iter_mut().zip(params) {
        *tag = fact_tag(param.fact());
    }
    u64::from_le_bytes(tags)
}

/// A short prefix of calls may have seen only one side of a nullable
/// value guard, or not yet reached an optional slot (`kinds == 0`).
/// A generic parameter makes no assumption about its input.
pub(crate) fn accepts_observations(tags: u64, params: &[ParamKind]) -> bool {
    tags.to_le_bytes().into_iter().zip(params).all(|(tag, param)| {
        if param.kinds == 0 || tag == 0 || tag == fact_tag(param.fact()) { return true; }
        if tag < 0x20 { return false; }
        let nullish = KIND_NULL | KIND_UNDEFINED;
        if param.kinds & !nullish == 0 { return true; }
        let widened = ParamKind { kinds: param.kinds | nullish, ..*param };
        tag == fact_tag(widened.fact())
    })
}

/// Canonical digest of the code-affecting specialization hints in a batch
/// `Snapshot`. Returns `[0; 32]` when no function has a hint (`function_hint`)
/// so unhinted batches share one cache key.
pub(crate) fn hint_digest_snapshot(snapshot: &Snapshot) -> [u8; 32] {
    if !enabled() || snapshot.is_empty() {
        return [0; 32];
    }
    let mut digest = Sha256::new();
    let mut any = false;
    for (&id, params) in snapshot {
        let tags = hint_tags(params);
        if tags == 0 { continue; }
        if !any {
            digest.update(b"pfb-hint-v1\0");
            any = true;
        }
        let count = params.len().min(MAX_PARAMS);
        digest.update(id.to_le_bytes());
        digest.update((count as u32).to_le_bytes());
        digest.update(&tags.to_le_bytes()[..count]);
    }
    if any { digest.finalize().into() } else { [0; 32] }
}

/// Canonical digest of the code-affecting specialization hints in a
/// `ScriptTable`. Returns `[0; 32]` when no function has a hint.
pub(crate) fn hint_digest_table(table: &ScriptTable) -> [u8; 32] {
    if !enabled() || table.is_empty() {
        return [0; 32];
    }
    let mut digest = Sha256::new();
    let mut any = false;
    for (&(start, end), params) in table {
        let Some(hint) = function_hint(params, false) else {
            continue;
        };
        if !any {
            digest.update(b"pfb-table-v1\0");
            any = true;
        }
        digest.update(start.to_le_bytes());
        digest.update(end.to_le_bytes());
        digest.update((hint.facts.len() as u32).to_le_bytes());
        for &fact in &hint.facts {
            digest.update([fact_tag(fact)]);
        }
    }
    if any { digest.finalize().into() } else { [0; 32] }
}

/// Convert observed parameter kinds into a `FunctionHint` for the numeric
/// specialization pass. Only functions with at least one parameter that has
/// a fact (`ParamKind::fact`) get a hint; everything else returns `None`. A
/// typed-array fact alone takes effect only where `numeric_locals` finds
/// element accesses to rewrite (in a loop, or enough of them), under the
/// same guard and growth caps; a value-kind fact only where the body tests
/// that parameter.
pub(crate) fn function_hint(params: &[ParamKind], constructor: bool) -> Option<FunctionHint> {
    let params = &params[..params.len().min(MAX_PARAMS)];
    if !enabled() {
        return None;
    }
    let facts: Vec<Option<Fact>> = params.iter().map(|p| p.fact()).collect();
    if facts.iter().all(Option::is_none) {
        return None;
    }
    Some(FunctionHint {
        parameters: vec![None; facts.len()],
        facts,
        returns: None,
        constructor,
        name: None,
        locals: Vec::new(),
        speculative: true,
    })
}

/// Build a speculative `Fact::Number` hint for up to 4 scalar parameter slots
/// (`mask & (1 << slot) != 0`) when intra-unit callers pass unboxed `f64`
/// values into an unhinted numeric helper body.
pub(crate) fn synthetic_number_hint(arity: usize, mask: u8) -> Option<FunctionHint> {
    let count = arity.min(4);
    let active = mask & ((1u8 << count) - 1);
    if active == 0 {
        return None;
    }
    let facts: Vec<Option<Fact>> = (0..count)
        .map(|slot| (active & (1 << slot) != 0).then_some(Fact::Number))
        .collect();
    Some(FunctionHint {
        parameters: vec![None; count],
        facts,
        returns: None,
        constructor: false,
        name: None,
        locals: Vec::new(),
        speculative: true,
    })
}

/// Attach script-level parameter feedback to Oxc function bodies by exact
/// source byte span `(start, end)`.
pub(crate) fn attach_oxc_spans(
    program: &oxc_ast::ast::Program<'_>,
    table: &ScriptTable,
) -> HashMap<usize, FunctionHint> {
    if !enabled() || table.is_empty() {
        return HashMap::new();
    }
    use oxc_ast::ast as o;
    use oxc_ast_visit::{Visit, walk};
    struct Collector<'t> {
        table: &'t ScriptTable,
        out: HashMap<usize, FunctionHint>,
    }
    impl<'a> Visit<'a> for Collector<'_> {
        fn visit_method_definition(&mut self, method: &o::MethodDefinition<'a>) {
            let is_ctor = method.kind == o::MethodDefinitionKind::Constructor;
            if let Some(body) = &method.value.body
                && !method.value.r#async
                && !method.value.generator
            {
                let span = (method.span.start, method.span.end);
                let alt = (method.value.span.start, method.value.span.end);
                if let Some(params) = self.table.get(&span).or_else(|| self.table.get(&alt))
                    && let Some(hint) = function_hint(params, is_ctor)
                {
                    let key = body.as_ref() as *const o::FunctionBody<'_> as usize;
                    self.out.insert(key, hint);
                }
            }
            walk::walk_method_definition(self, method);
        }
        fn visit_object_property(&mut self, prop: &o::ObjectProperty<'a>) {
            if (prop.method || prop.kind != o::PropertyKind::Init)
                && let o::Expression::FunctionExpression(function) = &prop.value
                && let Some(body) = &function.body
                && !function.r#async
                && !function.generator
            {
                let span = (prop.span.start, prop.span.end);
                let alt = (function.span.start, function.span.end);
                if let Some(params) = self.table.get(&span).or_else(|| self.table.get(&alt))
                    && let Some(hint) = function_hint(params, false)
                {
                    let key = body.as_ref() as *const o::FunctionBody<'_> as usize;
                    self.out.insert(key, hint);
                }
            }
            walk::walk_object_property(self, prop);
        }
        fn visit_function(&mut self, function: &o::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {
            if let Some(body) = &function.body
                && !function.r#async
                && !function.generator
            {
                let key = body.as_ref() as *const o::FunctionBody<'_> as usize;
                if !self.out.contains_key(&key)
                    && let Some(params) = self.table.get(&(function.span.start, function.span.end))
                    && let Some(hint) = function_hint(params, false)
                {
                    self.out.insert(key, hint);
                }
            }
            walk::walk_function(self, function, oxc_syntax::scope::ScopeFlags::empty());
        }
        fn visit_arrow_function_expression(&mut self, function: &o::ArrowFunctionExpression<'a>) {
            if !function.r#async
                && let Some(params) = self.table.get(&(function.span.start, function.span.end))
                && let Some(hint) = function_hint(params, false)
            {
                let key = match &function.body {
                    o::ArrowFunctionBody::FunctionBody(body) => {
                        body.as_ref() as *const o::FunctionBody<'_> as usize
                    }
                    body => body.as_expression().unwrap() as *const o::Expression<'_> as usize,
                };
                self.out.insert(key, hint);
            }
            walk::walk_arrow_function_expression(self, function);
        }
    }
    let mut collector = Collector {
        table,
        out: HashMap::new(),
    };
    collector.visit_program(program);
    collector.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn param_kind_merge_preserves_single_shape_and_marks_multi() {
        let mut a = ParamKind { kinds: KIND_OBJECT, shape: 10 };
        a.merge(ParamKind { kinds: KIND_OBJECT, shape: 10 });
        assert_eq!(a, ParamKind { kinds: KIND_OBJECT, shape: 10 });
        a.merge(ParamKind { kinds: KIND_NULL, shape: 0 });
        assert_eq!(a, ParamKind { kinds: KIND_OBJECT | KIND_NULL, shape: 10 });
        a.merge(ParamKind { kinds: KIND_OBJECT, shape: 11 });
        assert_eq!(a, ParamKind { kinds: KIND_OBJECT | KIND_NULL, shape: SHAPE_MULTI });
    }

    #[test]
    fn numeric_hint_requires_a_number_or_number_elements_param() {
        let non_num = [
            ParamKind { kinds: KIND_TYPED_ARRAY | KIND_ARRAY, shape: 0 },
            ParamKind { kinds: KIND_OBJECT | KIND_STRING, shape: 5 },
            ParamKind { kinds: KIND_STRING | KIND_OTHER, shape: 0 },
        ];
        assert!(function_hint(&non_num, false).is_none());

        let elements_only = [
            ParamKind { kinds: KIND_OBJECT | KIND_ARRAY, shape: 5 },
            ParamKind { kinds: KIND_TYPED_ARRAY, shape: 0 },
        ];
        let hint = function_hint(&elements_only, false).expect("typed-array hint");
        assert!(hint.speculative);
        assert_eq!(hint.facts, vec![None, Some(Fact::NumberElements)]);
        let mut table = ScriptTable::new();
        table.insert((0, 10), elements_only.to_vec());
        table.insert((20, 30), non_num.to_vec());
        assert_eq!(numeric_hint_count(&table), 1);
        assert_ne!(hint_digest_table(&table), [0; 32]);

        let with_num = [
            ParamKind { kinds: KIND_TYPED_ARRAY, shape: 0 },
            ParamKind { kinds: KIND_SMALL_INT | KIND_NUMBER, shape: 0 },
            ParamKind { kinds: KIND_SMALL_INT | KIND_STRING, shape: 0 },
        ];
        let hint = function_hint(&with_num, false).expect("speculative hint");
        assert!(hint.speculative);
        assert_eq!(hint.facts, vec![Some(Fact::NumberElements), Some(Fact::Number), None]);
    }

    #[test]
    fn value_kinds_give_store_independent_facts() {
        use jawsm::type_hints::ValueKind as K;
        let kind = |kinds, shape| ParamKind { kinds, shape };
        assert_eq!(kind(KIND_OBJECT, 7).fact(), Some(Fact::Value(K::Object)));
        assert_eq!(kind(KIND_OBJECT | KIND_TYPED_ARRAY, SHAPE_MULTI).fact(), Some(Fact::Value(K::Object)));
        assert_eq!(kind(KIND_OBJECT | KIND_NULL, 7).fact(), Some(Fact::ValueOrNullish(K::Object)));
        assert_eq!(kind(KIND_ARRAY | KIND_UNDEFINED, 0).fact(), Some(Fact::ValueOrNullish(K::Array)));
        assert_eq!(kind(KIND_STRING, 0).value_kind(), Some((K::String, false)));
        assert_eq!(kind(KIND_STRING | KIND_NULL, 0).value_kind(), Some((K::String, true)));
        let string_fact = string_facts().then_some(Fact::Value(K::String));
        assert_eq!(kind(KIND_STRING, 0).fact(), string_fact);
        assert_eq!(kind(KIND_BOOLEAN, 0).fact(), Some(Fact::Value(K::Boolean)));
        assert_eq!(kind(KIND_FUNCTION | KIND_NULL | KIND_UNDEFINED, 0).fact(), Some(Fact::ValueOrNullish(K::Function)));
        // Mixed kinds, `KIND_OTHER`, and only nullish values give no fact.
        for kinds in [KIND_OBJECT | KIND_ARRAY, KIND_STRING | KIND_BOOLEAN, KIND_OBJECT | KIND_OTHER,
            KIND_OTHER, KIND_NULL, KIND_NULL | KIND_UNDEFINED, KIND_FUNCTION | KIND_SMALL_INT, 0]
        {
            assert_eq!(kind(kinds, 0).fact(), None, "kinds {kinds:#x}");
        }
        // Numeric facts keep precedence.
        assert_eq!(kind(KIND_SMALL_INT | KIND_NUMBER, 0).fact(), Some(Fact::Number));
        assert_eq!(kind(KIND_TYPED_ARRAY, 0).fact(), Some(Fact::NumberElements));

        // A value-kind parameter alone gives a speculative hint.
        let hint = function_hint(&[kind(KIND_NUMBER | KIND_STRING, 0), kind(KIND_OBJECT, 3)], false)
            .expect("object hint");
        assert!(hint.speculative);
        assert_eq!(hint.facts, vec![None, Some(Fact::Value(K::Object))]);

        // Raw shape ids are not portable across Stores: they never reach a
        // digest. Different kinds do.
        let digest = |params: Vec<ParamKind>| {
            let mut table = ScriptTable::new();
            table.insert((0, 10), params);
            hint_digest_table(&table)
        };
        assert_eq!(digest(vec![kind(KIND_OBJECT, 3)]), digest(vec![kind(KIND_OBJECT, 9)]));
        assert_ne!(digest(vec![kind(KIND_OBJECT, 3)]), [0; 32]);
        assert_ne!(digest(vec![kind(KIND_OBJECT, 3)]), digest(vec![kind(KIND_OBJECT | KIND_NULL, 3)]));
        assert_ne!(digest(vec![kind(KIND_OBJECT, 0)]), digest(vec![kind(KIND_ARRAY, 0)]));
        assert_ne!(digest(vec![kind(KIND_FUNCTION, 0)]), digest(vec![kind(KIND_BOOLEAN, 0)]));
        assert_eq!(digest(vec![kind(KIND_OBJECT | KIND_ARRAY, 3)]), [0; 32]);

        // Embedders refresh when hinted parameters grow: value kinds count.
        let mut table = ScriptTable::new();
        table.insert((0, 10), vec![kind(KIND_OBJECT, 0), kind(KIND_SMALL_INT, 0), kind(KIND_OTHER, 0)]);
        table.insert((20, 30), vec![kind(KIND_ARRAY | KIND_NULL, 0)]);
        assert_eq!(numeric_hint_count(&table), 3);
    }

    #[test]
    fn attach_oxc_spans_matches_functions_methods_and_arrows() {
        let source = "function add(a, b) { return a + b; }\n\
            const o = { m(x) { return x + 1; } };\n\
            class C { constructor(k) { this.k = k; } run(n) { return n + this.k; } }\n\
            const f = (v) => v + 2;\n\
            function nonNum(s) { return s; }\n";
        let allocator = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(
            &allocator,
            source,
            oxc_span::SourceType::default().with_script(true),
        )
        .parse();
        assert!(parsed.diagnostics.is_empty());
        let num = vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }];
        let two_num = vec![
            ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE },
            ParamKind { kinds: KIND_NUMBER, shape: SHAPE_NONE },
        ];
        let str_only = vec![ParamKind { kinds: KIND_STRING | KIND_SMALL_INT, shape: SHAPE_NONE }];
        let mut table = ScriptTable::new();
        let add_start = source.find("function add").unwrap() as u32;
        let add_end = add_start + "function add(a, b) { return a + b; }".len() as u32;
        table.insert((add_start, add_end), two_num);
        let m_start = source.find("m(x)").unwrap() as u32;
        let m_end = m_start + "m(x) { return x + 1; }".len() as u32;
        table.insert((m_start, m_end), num.clone());
        let ctor_start = source.find("constructor(k)").unwrap() as u32;
        let ctor_end = ctor_start + "constructor(k) { this.k = k; }".len() as u32;
        table.insert((ctor_start, ctor_end), num.clone());
        let run_start = source.find("run(n)").unwrap() as u32;
        let run_end = run_start + "run(n) { return n + this.k; }".len() as u32;
        table.insert((run_start, run_end), num.clone());
        let arrow_start = source.find("(v) => v + 2").unwrap() as u32;
        let arrow_end = arrow_start + "(v) => v + 2".len() as u32;
        table.insert((arrow_start, arrow_end), num);
        let nn_start = source.find("function nonNum").unwrap() as u32;
        let nn_end = nn_start + "function nonNum(s) { return s; }".len() as u32;
        table.insert((nn_start, nn_end), str_only);

        let hints = attach_oxc_spans(&parsed.program, &table);
        assert_eq!(hints.len(), 5, "all 5 numeric functions matched, nonNum skipped");
        assert!(hints.values().all(|h| h.speculative));
        assert_eq!(hints.values().filter(|h| h.constructor).count(), 1);
    }

    #[test]
    fn attach_oxc_spans_matches_object_setters_and_skips_async_and_generators() {
        let source = "const o = {\n\
            set v(x) { this._v = x + 1; },\n\
            async am(x) { return x + 1; },\n\
            *gm(x) { yield x + 1; }\n\
        };\n\
        class C {\n\
            set v(x) { this._v = x + 1; }\n\
            async am(x) { return x + 1; }\n\
            *gm(x) { yield x + 1; }\n\
        }\n";
        let allocator = oxc_allocator::Allocator::default();
        let parsed = oxc_parser::Parser::new(
            &allocator,
            source,
            oxc_span::SourceType::default().with_script(true),
        )
        .parse();
        assert!(parsed.diagnostics.is_empty());
        let num = vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }];
        let mut table = ScriptTable::new();
        for needle in [
            "set v(x) { this._v = x + 1; }",
            "async am(x) { return x + 1; }",
            "*gm(x) { yield x + 1; }",
        ] {
            let mut from = 0usize;
            while let Some(rel) = source[from..].find(needle) {
                let start = (from + rel) as u32;
                let end = start + needle.len() as u32;
                table.insert((start, end), num.clone());
                from += rel + needle.len();
            }
        }
        assert_eq!(table.len(), 6);
        let hints = attach_oxc_spans(&parsed.program, &table);
        assert_eq!(
            hints.len(),
            2,
            "only sync object setter and sync class setter should match; async/generator methods must be skipped"
        );
    }

    #[test]
    fn snapshot_requires_header_flag_clamps_params_and_ignores_forged_magic() {
        let mut mem = vec![0u8; 4096];
        let dir = 64usize;
        let write_u32 = |buf: &mut [u8], at: usize, v: u32| {
            buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
        };

        // Record 0: 0-parameter body WITHOUT HAS_PARAM_FEEDBACK whose trailing
        // bytes contain forged "PFB1" + count=1 + KIND_SMALL_INT.
        let h0 = 256usize;
        let sk0 = 320usize;
        write_u32(&mut mem, dir, h0 as u32);
        write_u32(&mut mem, h0 + 4, 0);
        write_u32(&mut mem, h0 + 20, 0);
        write_u32(&mut mem, h0 + 24, sk0 as u32);
        write_u32(&mut mem, h0 + 28, 0);
        write_u32(&mut mem, sk0, 0x5046_4231);
        write_u32(&mut mem, sk0 + 4, 1);
        write_u32(&mut mem, sk0 + 8, KIND_SMALL_INT);

        // Record 1: deferred stub (FLAG bit 31 set) with HAS_PARAM_FEEDBACK
        // mistakenly set — must still be rejected.
        let h1 = 512usize;
        let sk1 = 576usize;
        write_u32(&mut mem, dir + 4, h1 as u32);
        write_u32(&mut mem, h1 + 4, 2);
        write_u32(
            &mut mem,
            h1 + 20,
            crate::tier0::HAS_PARAM_FEEDBACK | crate::tier0::deferred::FLAG,
        );
        write_u32(&mut mem, h1 + 24, sk1 as u32);
        write_u32(&mut mem, h1 + 28, 0);
        write_u32(&mut mem, sk1, KIND_SMALL_INT);

        // Record 2: valid record with parameters = 32 (> MAX_PARAMS); must clamp
        // to MAX_PARAMS (8) and read only the 8 allocated slots.
        let h2 = 768usize;
        let sk2 = 832usize;
        write_u32(&mut mem, dir + 8, h2 as u32);
        write_u32(&mut mem, h2 + 4, 32);
        write_u32(&mut mem, h2 + 20, crate::tier0::HAS_PARAM_FEEDBACK);
        write_u32(&mut mem, h2 + 24, sk2 as u32);
        write_u32(&mut mem, h2 + 28, 2);
        let trailer2 = sk2 + 2 * 8;
        for i in 0..MAX_PARAMS {
            write_u32(&mut mem, trailer2 + i * 8, KIND_SMALL_INT);
            write_u32(&mut mem, trailer2 + i * 8 + 4, SHAPE_NONE);
        }
        // Sentinel past the 8 slots must never be read.
        write_u32(&mut mem, trailer2 + MAX_PARAMS * 8, KIND_STRING);

        // Record 3: valid flag, 1 param, trailer points near end of linear memory (OOB).
        let h3 = 1024usize;
        let near_end = (mem.len() - 4) as u32;
        write_u32(&mut mem, dir + 12, h3 as u32);
        write_u32(&mut mem, h3 + 4, 1);
        write_u32(&mut mem, h3 + 20, crate::tier0::HAS_PARAM_FEEDBACK);
        write_u32(&mut mem, h3 + 24, near_end);
        write_u32(&mut mem, h3 + 28, 0);

        let snap = snapshot(&mem, dir, 0, &[0, 1, 2, 3]);
        assert!(!snap.contains_key(&0), "forged magic without HAS_PARAM_FEEDBACK must be ignored");
        assert!(!snap.contains_key(&1), "deferred stub must be ignored");
        assert!(!snap.contains_key(&3), "truncated trailer must be ignored");
        let rec2 = snap.get(&2).expect("valid record must snapshot");
        assert_eq!(rec2.len(), MAX_PARAMS, "param count must be clamped to MAX_PARAMS");
        assert!(rec2.iter().all(|p| p.kinds == KIND_SMALL_INT));
    }

    #[test]
    fn cached_guards_accept_only_covered_values() {
        let kind = |kinds| ParamKind { kinds, shape: SHAPE_NONE };
        let nullable = hint_tags(&[kind(KIND_OBJECT | KIND_NULL)]);
        if value_facts() {
            for kinds in [KIND_OBJECT, KIND_NULL, KIND_UNDEFINED, KIND_OBJECT | KIND_UNDEFINED] {
                assert!(accepts_observations(nullable, &[kind(kinds)]));
            }
            assert!(!accepts_observations(nullable, &[kind(KIND_BOOLEAN)]));
            assert!(!accepts_observations(nullable, &[kind(KIND_ARRAY | KIND_NULL)]));
            assert!(!accepts_observations(hint_tags(&[kind(KIND_OBJECT)]), &[kind(KIND_NULL)]));
        }
        let numeric = hint_tags(&[kind(KIND_NUMBER), kind(KIND_SMALL_INT | KIND_OBJECT)]);
        assert!(accepts_observations(numeric, &[kind(KIND_SMALL_INT), kind(KIND_ARRAY)]));
        assert!(!accepts_observations(numeric, &[kind(KIND_SMALL_INT | KIND_STRING), kind(KIND_OBJECT)]));
    }

    #[test]
    fn hint_digest_ignores_unhinted_and_distinguishes_numeric() {
        let mut non_num = Snapshot::new();
        non_num.insert(0, vec![ParamKind { kinds: KIND_STRING | KIND_SMALL_INT, shape: SHAPE_NONE }]);
        assert_eq!(hint_digest_snapshot(&non_num), [0; 32]);

        let mut numeric = Snapshot::new();
        numeric.insert(0, vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }]);
        let d_num = hint_digest_snapshot(&numeric);
        assert_ne!(d_num, [0; 32]);

        let mut with_ta = Snapshot::new();
        with_ta.insert(
            0,
            vec![
                ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE },
                ParamKind { kinds: KIND_TYPED_ARRAY, shape: SHAPE_NONE },
            ],
        );
        assert_ne!(hint_digest_snapshot(&with_ta), d_num);
    }
}
