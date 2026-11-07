//! Compatibility syntax for contextual eval and deferred native bodies.
use anyhow::{Result, anyhow};
use boa_ast::{Script, scope::Scope};
use boa_interner::Interner;
use boa_parser::{Parser, Source};

pub(crate) fn parse(source: &str, interner: &mut Interner) -> Result<Script> {
    let catalog = crate::function_catalog::FunctionCatalog::parse(source)?;
    parse_catalog(source, interner, &catalog)
}

pub(crate) fn parse_catalog(source: &str, interner: &mut Interner, catalog: &crate::function_catalog::FunctionCatalog) -> Result<Script> {
    let mut script = parse_syntax(source, interner)?;
    crate::timings::time("parse scopes", || materialize_scopes(&mut script, interner, catalog))?;
    Ok(script)
}

pub(crate) fn parse_module(source: &str, interner: &mut Interner) -> Result<boa_ast::Module> {
    let catalog = crate::function_catalog::FunctionCatalog::parse_context(source, true, Default::default())?;
    parse_module_catalog(source, interner, &catalog)
}

pub(crate) fn parse_module_catalog(source: &str, interner: &mut Interner, catalog: &crate::function_catalog::FunctionCatalog) -> Result<boa_ast::Module> {
    let mut module = Parser::new(Source::from_bytes(source)).parse_module_syntax(interner)
        .map_err(|error| anyhow!("Boa lowering: {error}"))?;
    if !module.collect_scope_bindings(&Scope::default(), interner) {
        return Err(anyhow!("Boa lowering: invalid native module environments"));
    }
    module.scope().import_binding_layout(|_| Some(catalog.native_synthetic_local(0, crate::function_catalog::SyntheticBinding::Global)));
    crate::function_catalog::boa::adapt(catalog, &module, false);
    module.finish_scope_layouts();
    Ok(module)
}

fn parse_syntax(source: &str, interner: &mut Interner) -> Result<Script> {
    crate::timings::time("parse syntax", || {
        Parser::new(Source::from_bytes(source)).parse_script_syntax(interner)
    })
    .map_err(|error| anyhow!("Boa lowering: {error}"))
}

/// Parse only the native shell. oxc has already validated complete source and
/// emitted each omitted body. Summaries preserve escape/binding facts for the
/// native shell; its caller must prove every summary became a lazy stub.
pub(crate) fn parse_tiered_scripts(sources: &[&str], catalogs: &mut [crate::tier0::Catalog], options: &crate::lazy::LazyOptions) -> Result<(Vec<Script>, Interner, std::collections::HashSet<jawsm::lazy::BodyKey>)> {
    let _phase = crate::timings::phase("parse");
    let mut interner = Interner::default();
    let mut scripts = Vec::with_capacity(sources.len());
    let mut elided = std::collections::HashSet::new();
    for (index, (source, catalog)) in sources.iter().zip(catalogs).enumerate() {
        catalog.validate()?;
        let shell = crate::timings::time("tier0 native shell", || catalog.prepare_shell(source, options, index));
        let mut source_index = None;
        let mut script = if let Some(shell) = &shell {
            match parse_syntax(&shell.text, &mut interner) {
                Ok(mut script) => {
                    source_index = Some(crate::timings::time("tier0 source positions", || shell.restore_positions(&mut script, source)));
                    script
                }
                Err(_) => {
                    // Preserve original diagnostics, including their positions.
                    catalog.discard_summaries();
                    crate::timings::time("tier0 Boa fallback", || parse_syntax(source, &mut interner))?
                }
            }
        } else { parse_syntax(source, &mut interner)? };
        drop(shell);
        let omitted = crate::timings::time("tier0 binding summaries", || catalog.restore_shell(&mut script, source_index.take(), &mut interner, index as u32));
        match crate::timings::time("parse scopes", || materialize_scopes(&mut script, &interner, &catalog.functions)) {
            Ok(()) => elided.extend(omitted),
            Err(_) if !omitted.is_empty() => {
                // Native lowering may need fuller scope facts than the compact
                // shell can restore. oxc already validated the original source.
                catalog.discard_summaries();
                script = crate::timings::time("tier0 Boa fallback", || parse(source, &mut interner))?;
            }
            Err(error) => return Err(error),
        }
        scripts.push(script);
    }
    Ok((scripts, interner, elided))
}

pub(crate) fn materialize_scopes(script: &mut Script, interner: &Interner, catalog: &crate::function_catalog::FunctionCatalog) -> Result<()> {
    let root = Scope::default();
    if !script.collect_scope_bindings(&root, interner) {
        return Err(anyhow!("Boa lowering: invalid native environment construction"));
    }
    crate::timings::time("native catalog adapter", || crate::function_catalog::boa::adapt(catalog, script, false));
    // Global script bindings always reside in the global environment.
    root.import_binding_layout(|_| Some(catalog.native_synthetic_local(0, crate::function_catalog::SyntheticBinding::Global)));
    script.finish_scope_layouts(&root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_catalog_constructs_default_exports_and_captured_cells() {
        let source = "export default 7; export function make() { let x = 3; return () => x; }";
        let mut interner = Interner::default();
        let actual = parse_module(source, &mut interner).unwrap();
        let expected = Parser::new(Source::from_bytes(source))
            .parse_module(&Scope::default(), &mut interner).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn page_bytes_match_at_every_worker_count() {
        let mut source = format!("/*{}*/\n", "padding".repeat(19000));
        for n in 0..600 {
            source.push_str(&format!("function fn{n}(value) {{ let local = value; return {{ x: local, arrow: () => local }}; }}\n"));
        }
        let second = format!("/*{}*/ print(fn599(9).arrow());", "padding".repeat(19000));
        let sources = [source.as_str(), second.as_str()];
        for options in [
            crate::JavascriptOptions::default(),
            crate::JavascriptOptions::UNOPTIMIZED,
        ] {
            let runtime = crate::units::runtime(crate::units::Variant::Script, options).unwrap();
            let serial = crate::parallel::with_threads(1, || runtime.compile_page(&sources))
                .unwrap()
                .wasm;
            for count in [2, 4, 8] {
                let parallel =
                    crate::parallel::with_threads(count, || runtime.compile_page(&sources))
                        .unwrap()
                        .wasm;
                assert_eq!(serial, parallel, "page output at {count} workers");
            }
        }
    }
}
