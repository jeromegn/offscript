//! Compare final function IR after linking it to a different concrete placement.
//! Both translations start with the same source, free names and call feedback.
//! Reading a relocation as a number may appear to work at the compiler's own
//! placement. The fixed control deliberately uses another data and table base.
use super::{CONTROL_DATA_SHIFT, CONTROL_NAMESPACE, CONTROL_TABLE_SHIFT};
use anyhow::{Context, Result, ensure};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use tarnik_ast::{WatFunction, WatModule};

pub(crate) fn enabled() -> bool {
    static MODE: OnceLock<bool> = OnceLock::new();
    *MODE.get_or_init(|| {
        std::env::var_os("OFFSCRIPT_CHECK_PORTABLE").is_some_and(|value| value != "0")
    })
}

static SIZE_DIFFERENCES: AtomicUsize = AtomicUsize::new(0);
static BATCHES: AtomicUsize = AtomicUsize::new(0);
static COMPARED: AtomicUsize = AtomicUsize::new(0);
static DIFFERENT: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn totals() -> (usize, usize, usize, usize) {
    (
        BATCHES.load(Ordering::Relaxed),
        COMPARED.load(Ordering::Relaxed),
        DIFFERENT.load(Ordering::Relaxed),
        SIZE_DIFFERENCES.load(Ordering::Relaxed),
    )
}

/// Compare independently optimized bodies first. If a compact metadata load
/// crossed the size threshold, also compile the fixed unit with that same
/// inlining decision. Its helpers and every caller must then compare exactly.
pub(super) fn compile(
    runtime: &super::Runtime,
    request: &crate::lazy::LazyRequest,
    track: bool,
    ids: Option<&[u32]>,
) -> Result<super::CompiledLazyUnit> {
    use super::{LazyPlacement, compile_lazy_bodies};
    let mut bodies = Bodies::default();
    let mut sizes = HashMap::new();
    let visit = compile_lazy_bodies(
        runtime,
        request,
        track,
        ids,
        LazyPlacement::Visit,
        None,
        Some(&mut |name, small| {
            sizes.insert(name.to_owned(), small);
            small
        }),
        Some(&mut |module| bodies.capture(module)),
    )?;
    let changed = Cell::new(false);
    let mut errors = 0;
    compile_lazy_bodies(
        runtime,
        request,
        track,
        ids,
        LazyPlacement::FixedControl,
        None,
        Some(&mut |name, small| {
            if sizes.get(name).is_some_and(|s| *s != small) {
                changed.set(true);
            }
            small
        }),
        Some(&mut |module| {
            errors = bodies.compare(module, !changed.get(), true)?;
            Ok(())
        }),
    )?;
    if errors != 0 && changed.get() {
        let independent = errors;
        compile_lazy_bodies(
            runtime,
            request,
            track,
            ids,
            LazyPlacement::FixedControl,
            None,
            Some(&mut |name, small| sizes.get(name).copied().unwrap_or(small)),
            Some(&mut |module| {
                errors = bodies.compare(module, true, false)?;
                Ok(())
            }),
        )?;
        SIZE_DIFFERENCES.fetch_add(independent.saturating_sub(errors), Ordering::Relaxed);
    }
    DIFFERENT.fetch_add(errors, Ordering::Relaxed);
    ensure!(
        errors == 0 || std::env::var("OFFSCRIPT_CHECK_PORTABLE").as_deref() == Ok("report"),
        "{errors} differences in fixed and portable functions"
    );
    Ok(visit)
}

#[derive(Default)]
struct Bodies(BTreeMap<String, String>);

impl Bodies {
    fn definitions(module: &WatModule) -> impl Iterator<Item = &WatFunction> {
        module
            .functions()
            .into_iter()
            .filter(|f| !f.body.borrow().is_empty())
    }

    fn capture(&mut self, module: &WatModule) -> Result<()> {
        // Removing a validated relocation initializer from the comparison is
        // only sound if every linked metadata global actually has one.
        let mut missing: HashSet<&str> = module
            .globals
            .iter()
            .filter(|(name, global)| global.mutable && name.starts_with("$fs_binding_metadata_"))
            .map(|(name, _)| name.as_str())
            .collect();
        for window in module.unit_initializers.windows(4) {
            use tarnik_ast::WatInstruction as W;
            if let [
                W::GlobalGet(key),
                W::I32Const(flags),
                W::Call(helper),
                W::GlobalSet(target),
            ] = window
                && helper == "$fs_binding_metadata"
                && let Some(key) = key.strip_prefix("$fs_unit_data_")
                && target.as_str() == format!("$fs_binding_metadata_{key}_{flags}")
            {
                missing.remove(target.as_str());
            }
        }
        ensure!(
            missing.is_empty(),
            "uninitialized portable binding metadata: {missing:?}"
        );
        BATCHES.fetch_add(1, Ordering::Relaxed);
        for f in Self::definitions(module) {
            self.0.insert(f.name.to_string(), normalized(module, f)?);
        }
        Ok(())
    }

    fn compare(&self, module: &WatModule, diagnose: bool, count: bool) -> Result<usize> {
        let mut seen = HashSet::new();
        let mut errors = 0;
        for f in Self::definitions(module) {
            if count {
                COMPARED.fetch_add(1, Ordering::Relaxed);
            }
            seen.insert(f.name.as_str());
            let fixed = normalized(module, f)?;
            let visit = self.0.get(f.name.as_str());
            if visit == Some(&fixed) {
                continue;
            }
            errors += 1;
            if !diagnose {
                continue;
            }
            let visit = visit.map(String::as_str).unwrap_or("<missing>");
            if let Some(dir) = std::env::var_os("OFFSCRIPT_PORTABLE_DIFF_DIR") {
                // Optional debugging output never grows with corpus size.
                static EXAMPLES: AtomicUsize = AtomicUsize::new(0);
                if visit.len().max(fixed.len()) <= 1 << 20 {
                    let index = EXAMPLES.fetch_add(1, Ordering::Relaxed);
                    if index < 4 {
                        let dir = std::path::Path::new(&dir);
                        std::fs::write(dir.join(format!("diff-{index}.portable")), visit)?;
                        std::fs::write(dir.join(format!("diff-{index}.fixed")), &fixed)?;
                        eprintln!("portable difference in {} saved as diff-{index}", f.name);
                    }
                }
            }
            let mut a = visit.split_ascii_whitespace();
            let mut b = fixed.split_ascii_whitespace();
            let (left, right) = loop {
                let pair = (a.next(), b.next());
                if pair.0 != pair.1 || pair.0.is_none() {
                    break pair;
                }
            };
            eprintln!(
                "portable difference {}: {:?} {:?} / {:?} {:?}",
                f.name,
                left,
                a.take(7).collect::<Vec<_>>(),
                right,
                b.take(7).collect::<Vec<_>>()
            );
        }
        for name in self.0.keys().filter(|name| !seen.contains(name.as_str())) {
            if diagnose {
                eprintln!("portable-only function: {name}");
            }
            errors += 1;
        }
        Ok(errors)
    }
}

// Data and code bases in the fixed control differ by one memory page and
// 128 table entries respectively. These are address spaces, not numeric JS
// values, so an unrelocated immediate in executable code remains visible.
fn normalized(module: &WatModule, function: &WatFunction) -> Result<String> {
    let portable = module.unit_data_base.is_some();
    let offset = |value: i32| {
        value
            .checked_add(CONTROL_DATA_SHIFT as i32)
            .context("differential data address overflow")
    };
    let parameters: HashMap<_, _> = function
        .params
        .iter()
        .enumerate()
        .filter_map(|(index, (name, _))| Some((name.as_ref()?.as_str(), index)))
        .collect();
    let mut local_ids: HashMap<&str, usize> = HashMap::new();
    let mut body = String::new();
    for instruction in function.body.borrow().iter() {
        writeln!(body, "{instruction}")?;
    }
    let wat = body.replace('(', " ( ").replace(')', " ) ");
    let mut input = wat.split_ascii_whitespace().peekable();
    let mut out = String::with_capacity(wat.len());
    for (_, ty) in &function.params {
        write!(out, "(param {ty}) ")?;
    }
    for ty in &function.results {
        write!(out, "(result {ty}) ")?;
    }
    // Alpha-rename locals by first use while retaining parameter ordinals,
    // declared types and every subsequent use of a given local.
    while let Some(token) = input.next() {
        if matches!(token, "local.get" | "local.set" | "local.tee") {
            let name = input.next().context("missing local operand")?;
            if let Some(index) = parameters.get(name) {
                write!(out, "{token} $param{index} ")?;
            } else if let Some(ty) = function.locals.get(tarnik_ast::NameText::new(name)) {
                let next = local_ids.len();
                let index = local_ids.entry(name).or_insert(next);
                write!(out, "{token} $local{index}:{ty} ")?;
            } else {
                write!(out, "{token} {name} ")?;
            }
            continue;
        }
        if portable && token == "i32.const" {
            let mut after = input.clone();
            if let Some(n) = after.next().and_then(|n| n.parse::<i32>().ok())
                && after.next() == Some("global.get")
                && after.next() == Some("$fs_unit_lazy_base")
                && after.next() == Some("i32.add")
            {
                write!(
                    out,
                    "i32.const {} ",
                    n.checked_add(CONTROL_NAMESPACE as i32)
                        .context("namespace overflow")?
                )?;
                input = after;
                continue;
            }
        }
        if portable && token == "global.get" {
            let name = input.peek().copied().context("missing global operand")?;
            // The fixed unit's metadata reference is initialized at compile
            // time. Verify the portable linker's key/flags/target agree before
            // treating precisely this initializer as the same relocation.
            if let Some(key) = name
                .strip_prefix("$fs_unit_data_")
                .and_then(|n| n.parse::<i32>().ok())
            {
                let mut after = input.clone();
                after.next();
                if after.next() == Some("i32.const")
                    && let Some(flags) = after.next()
                    && after.next() == Some("call")
                    && after.next() == Some("$fs_binding_metadata")
                    && after.next() == Some("global.set")
                    && let Some(target) = after.next()
                    && target == format!("$fs_binding_metadata_{key}_{flags}")
                {
                    input = after;
                    continue;
                }
            }
            let number = if let Some(value) = name
                .strip_prefix("$fs_unit_data_")
                .or_else(|| name.strip_prefix("$fs_unit_source_"))
                .and_then(|suffix| suffix.parse::<i32>().ok())
            {
                Some(offset(value)?)
            } else if let Some(value) = name.strip_prefix("$fs_unit_code_") {
                Some(
                    value
                        .parse::<i32>()?
                        .checked_add(CONTROL_TABLE_SHIFT as i32)
                        .context("code overflow")?,
                )
            } else if name == "$fs_unit_table_base" {
                Some(i32::try_from(
                    module.unit_table_base.context("missing unit table base")?
                        + CONTROL_TABLE_SHIFT,
                )?)
            } else if name == "$fs_unit_lazy_base" {
                Some(CONTROL_NAMESPACE as i32)
            } else {
                None
            };
            if let Some(number) = number {
                input.next();
                write!(out, "i32.const {number} ")?;
                continue;
            }
            if name == "$fs_unit_key_table" {
                let mut after = input.clone();
                if [after.next(), after.next(), after.next()]
                    == [Some(name), Some("call"), Some("$fs_data_literal_keyed")]
                {
                    input = after;
                    out.push_str("call $fs_data_literal ");
                    continue;
                }
            }
            if let Some(pair) = name.strip_prefix("$fs_binding_metadata_") {
                let (key, flags) = pair.split_once('_').context("metadata symbol")?;
                let key: i32 = key.parse()?;
                if key >= module.unit_data_base.unwrap() as i32 {
                    let key = offset(key)?;
                    let flags: i32 = flags.parse()?;
                    if (0..=0x03ff_ffff).contains(&key) && (0..=31).contains(&flags) {
                        write!(out, "i32.const {} ref.i31 ", (key << 5) | flags)?;
                    } else {
                        write!(out, "global.get $fs_binding_metadata_{key}_{flags} ")?;
                    }
                    input.next();
                    continue;
                }
            }
        }
        if portable
            && let Some(id) = token.strip_prefix("$fs_external_code_")
            && let Ok(id) = id.parse::<u32>()
        {
            // The linker populates this namespace-qualified feedback target
            // from the scalar table. Its initializer is checked as code too.
            write!(
                out,
                "$fs_external_code_{} ",
                id.checked_add(CONTROL_NAMESPACE)
                    .context("external id overflow")?
            )?;
        } else if portable
            && let Some((prefix, field)) = token
                .strip_prefix("$fs_binding_")
                .map(|field| ("$fs_binding_", field))
                .or_else(|| token.strip_prefix("$fs_lexical_").map(|field| ("$fs_lexical_", field)))
            && let (key, suffix) = field.split_at(field.find('_').unwrap_or(field.len()))
            && let Ok(key) = key.parse::<i32>()
            && key >= module.unit_data_base.unwrap() as i32
        {
            // Suspension copies lexical locals into named Wasm struct fields.
            write!(out, "{prefix}{}{suffix} ", offset(key)?)?;
        } else if portable
            && let Some(rest) = token.strip_prefix("$fs_node_")
            && let Some((node, tail)) = rest.split_once('_')
            && let (key, suffix) = tail.split_at(tail.find('_').unwrap_or(tail.len()))
            && let Ok(key) = key.parse::<i32>()
            && key >= module.unit_data_base.unwrap() as i32
        {
            write!(out, "$fs_node_{node}_{}{suffix} ", offset(key)?)?;
        } else if portable
            && let Some(pair) = token.strip_prefix("$fs_constant_string_")
            && let Some((address, len)) = pair.split_once('_')
            && let Ok(address) = address.parse::<i32>()
            && address >= module.unit_data_base.unwrap() as i32
        {
            write!(out, "$fs_constant_string_{}_{len} ", offset(address)?)?;
        } else {
            out.push_str(token);
            out.push(' ');
        }
    }
    let mut unused: Vec<_> = function
        .locals
        .iter()
        .filter(|(name, _)| !local_ids.contains_key(name.as_str()))
        .map(|(_, ty)| ty.to_string())
        .collect();
    unused.sort_unstable();
    for ty in unused {
        write!(out, "(unused {ty}) ")?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tarnik_ast::WatInstruction as W;

    #[test]
    fn metadata_relocation_needs_its_matching_initializer() {
        let mut module = WatModule::new();
        module.unit_data_base = Some(2000);
        module.data_offset = 2012;
        crate::scope_storage::reference(&mut module, 2004, 2);
        Bodies::default().capture(&module).unwrap();
        module.unit_initializers[1] = W::i32_const(1);
        assert!(Bodies::default().capture(&module).is_err());
    }

    #[test]
    fn raw_virtual_address_is_not_a_linked_operand() {
        let mut visit = WatModule::new();
        visit.unit_data_base = Some(2000);
        let fixed = WatModule::new();
        let mut body = WatFunction::new("f");
        body.set_body(vec![W::global_get("$fs_unit_data_2004")]);
        let relocated = normalized(&visit, &body).unwrap();
        body.set_body(vec![W::i32_const(2004 + 65536)]);
        assert_eq!(relocated, normalized(&fixed, &body).unwrap());
        body.set_body(vec![W::i32_const(2004)]);
        assert_ne!(relocated, normalized(&visit, &body).unwrap());
    }
}
