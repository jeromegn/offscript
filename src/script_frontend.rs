//! Complete-script parsing with a source-ordered interner barrier.
use anyhow::{Result, anyhow};
use boa_ast::{
    Script,
    scope::Scope,
    visitor::{VisitWith, VisitorMut},
};
use boa_interner::{Interner, Sym};
use boa_parser::{Parser, Source};
use std::ops::ControlFlow;

// No constructor accepts an AST, scope, parser or interner from a caller.
// Parsing/analysis start with private scopes; every non-atomic
// reference-counted object in this packet was created by that parse. All
// aliases stay inside the packet, or are destroyed before it is returned.
// Boa's JsString constants are immutable statics (their count is never changed),
// and its other strings here are private scope bindings. Moving the whole
// graph is safe; sharing or cloning it is not. The interner is independently
// Send + Sync and never contains scope/string reference-counted handles.
struct ParsedScript {
    script: Script,
    catalog: crate::function_catalog::FunctionCatalog,
}

// SAFETY: the only producer is `parse_private` below, and the packet has no
// Clone, Sync, borrowed accessor or public fields. A receiver consumes it.
unsafe impl Send for ParsedScript {}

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

fn parse_private(source: &str) -> Result<(ParsedScript, Interner)> {
    let catalog = crate::function_catalog::FunctionCatalog::parse(source)?;
    let mut interner = Interner::default();
    let script = Parser::new(Source::from_bytes(source))
        .parse_script_syntax(&mut interner)
        .map_err(|error| anyhow!("Boa lowering: {error}"))?;
    Ok((ParsedScript { script, catalog }, interner))
}

struct Remap<'a>(&'a [Sym]);
impl<'ast> VisitorMut<'ast> for Remap<'_> {
    type BreakTy = ();
    fn visit_sym_mut(&mut self, symbol: &'ast mut Sym) -> ControlFlow<()> {
        *symbol = self.0[symbol.get()];
        ControlFlow::Continue(())
    }
}

pub(crate) fn parse_scripts(sources: &[&str]) -> Result<(Vec<Script>, Interner)> {
    let _phase = crate::timings::phase("parse");
    let mut interner = Interner::default();
    // Source bytes cheaply estimate independent work. A page dominated by
    // one bundle cannot shorten that bundle's parse; avoid adding the merge
    // barrier there. Every job still parses a complete Script.
    let (bytes, largest) = sources
        .iter()
        .fold((0usize, 0usize), |(total, largest), source| {
            (
                total.saturating_add(source.len()),
                largest.max(source.len()),
            )
        });
    if sources.len() < 2
        || bytes < 128 * 1024
        || largest > bytes - bytes / 4
        || crate::parallel::threads() == 1
    {
        let scripts = sources
            .iter()
            .map(|source| parse(source, &mut interner))
            .collect::<Result<_>>()?;
        return Ok((scripts, interner));
    }
    let parsed = crate::timings::time("parse syntax workers", || {
        crate::parallel::parse_map(sources.to_vec(), parse_private)
    })?;
    let scripts = crate::timings::time("merge parsed symbols", || {
        parsed
            .into_iter()
            .enumerate()
            .map(|(index, parsed)| {
                // Keep syntax errors in their source slots until scope analysis
                // completes: an earlier scope error must precede a later syntax
                // error, just as on the direct path.
                let (ParsedScript { mut script, catalog }, local) = parsed?;
                // The first parser already has exactly the serial namespace.
                // Transfer its buffers instead of copying all its strings.
                if index == 0 {
                    interner = local;
                    return Ok(ParsedScript { script, catalog });
                }
                let symbols = interner.merge_from(&local);
                if !symbols
                    .iter()
                    .enumerate()
                    .skip(1)
                    .all(|(index, symbol)| symbol.get() == index)
                {
                    let _ = script.visit_with_mut(&mut Remap(&symbols));
                }
                Ok::<_, anyhow::Error>(ParsedScript { script, catalog })
            })
            .collect::<Vec<_>>()
    });
    let scripts = crate::timings::time("parse scope workers", || {
        crate::parallel::parse_map(scripts, |parsed| {
            let mut parsed = parsed?;
            materialize_scopes(&mut parsed.script, &interner, &parsed.catalog)?;
            Ok(parsed)
        })
    })?
    .into_iter()
    .map(|script| script.map(|parsed| parsed.script))
    .collect::<Result<_>>()?;
    Ok((scripts, interner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use boa_interner::ToIndentedString;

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
    fn parser_workers_keep_the_serial_recursion_budget() {
        crate::with_guest_stack(|| {
            let depth = 1000;
            let source = format!(
                "/*{}*/var deep={}0{};",
                "x".repeat(70000),
                "(".repeat(depth),
                ")".repeat(depth)
            );
            let sources = [source.as_str(), source.as_str()];
            let serial = crate::parallel::with_threads(1, || parse_scripts(&sources)).unwrap();
            let parallel = crate::parallel::with_threads(4, || parse_scripts(&sources)).unwrap();
            assert_eq!(serial.0, parallel.0);
        });
    }

    #[test]
    fn private_parsers_merge_every_symbol_and_preserve_scope_analysis() {
        // Include every symbol-bearing syntax family, Unicode, lone surrogates,
        // inferred names, labels, raw/cooked templates and regex flags. Enough
        // padding exercises the production eligibility guard.
        let source = format!(
            r#"
            /* {} */
            var first = "\ud800", é = 2;
            label: for (let [x, ...rest] of [[1,2]]) {{ if (x) break label; }}
            function outer({{key: value = é}}, ...args) {{
                let captured = value;
                return {{[value]: args, method(x) {{ return captured + x; }},
                    get accessor() {{ return /ab/giu; }},
                    arrow: ({{x}}) => `raw\n${{x}}`,
                    async *generator(x) {{ yield await x; }} }};
            }}
            class Child extends Object {{ #private = first; method() {{ return this.#private; }} }}
        "#,
            "padding".repeat(19000)
        );
        let vars = (0..100)
            .map(|n| format!("variable{n}"))
            .collect::<Vec<_>>()
            .join(",");
        let second = format!(
            "/*{}*/ 'use strict'; var second = first; function other() {{ var {vars}; let local = 1; return () => [variable50, variable99, local, outer]; }}",
            "padding".repeat(19000)
        );
        let sources = [source.as_str(), second.as_str()];
        let serial = crate::parallel::with_threads(1, || parse_scripts(&sources)).unwrap();
        for count in [2, 4, 8] {
            let (parallel, phases) = crate::parallel::with_threads(count, || {
                crate::timings::capture(|| parse_scripts(&sources))
            });
            assert!(
                phases
                    .iter()
                    .any(|phase| phase.name == "parse syntax workers")
            );
            assert!(
                phases
                    .iter()
                    .any(|phase| phase.name == "parse scope workers")
            );
            let parallel = parallel.unwrap();
            assert_eq!(serial.1.len(), parallel.1.len());
            let symbols = Interner::default().merge_from(&serial.1);
            for symbol in symbols.into_iter().skip(1) {
                assert_eq!(
                    serial.1.resolve_expect(symbol),
                    parallel.1.resolve_expect(symbol)
                );
            }
            for (a, b) in serial.0.iter().zip(&parallel.0) {
                assert_eq!(a, b);
                assert_eq!(
                    a.to_indented_string(&serial.1, 0),
                    b.to_indented_string(&parallel.1, 0)
                );
            }
        }
    }

    #[test]
    fn parallel_parse_errors_keep_source_order_and_directive_boundaries() {
        let padding = format!("/*{}*/", "x".repeat(70000));
        let sources = [
            padding.as_str(),
            padding.as_str(),
            "'use strict'; with ({}) {}",
            "let x; let x;",
        ];
        let serial = crate::parallel::with_threads(1, || parse_scripts(&sources))
            .unwrap_err()
            .to_string();
        let parallel = crate::parallel::with_threads(4, || parse_scripts(&sources))
            .unwrap_err()
            .to_string();
        assert_eq!(serial, parallel);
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
