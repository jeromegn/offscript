use anyhow::{Context, Result, anyhow, ensure};
use boa_ast::scope::Scope;
use boa_interner::Interner;
use boa_parser::{Parser, Source};
use jawsm::{
    WasmTranslator, async_functions_transformer::AsyncFunctionsTransformer,
    await_keyword_transformer::AwaitKeywordTransformer,
    generator_functions_transformer::GeneratorFunctionsTransformer,
    hoisting_transformer::HoistingTransformer,
};
use tarnik_ast::{Global, Nullable, WasmType, WatFunction, WatInstruction as W};

pub fn export_stateful(
    translator: &mut WasmTranslator,
    program: &crate::ir::Program,
    entries: crate::StatefulEntrypoints<'_>,
) -> Result<()> {
    let index = |name| {
        program
            .functions
            .iter()
            .position(|f| f.name == name)
            .unwrap()
    };
    let setup = index(entries.setup);
    let step = index(entries.step);
    let inspect = index(entries.inspect);
    let state = crate::lower::wasm_type(
        program.functions[setup].return_type.as_ref().unwrap(),
        program,
    );
    let WasmType::Ref(name, _) = &state else {
        anyhow::bail!("state must remain a native record");
    };
    let nullable = WasmType::Ref(name.clone(), Nullable::True);
    translator.module.globals.insert(
        "$fs_benchmark_state".into(),
        Global {
            name: "$fs_benchmark_state".into(),
            ty: nullable.clone(),
            init: vec![W::ref_null(nullable)],
            mutable: true,
        },
    );
    let mut reset = WatFunction::new("fs_setup");
    reset.add_instructions(vec![
        W::call(format!("$typed_fn_{setup}")),
        W::global_set("$fs_benchmark_state"),
    ]);
    translator.module.add_function(reset);
    translator
        .module
        .add_export("ferroscript.setup", "func", "$fs_setup");
    for (name, export, target, argument) in [
        ("fs_step", "ferroscript.benchmark", step, false),
        ("fs_inspect", "ferroscript.inspect", inspect, true),
    ] {
        let mut function = WatFunction::new(name);
        function.add_param("$argument", &WasmType::F64);
        function.add_result(WasmType::F64);
        function.add_instructions(vec![
            W::global_get("$fs_benchmark_state"),
            W::ref_cast(state.clone()),
        ]);
        if argument {
            function.add_instruction(W::local_get("$argument"));
        }
        function.add_instruction(W::call(format!("$typed_fn_{target}")));
        translator.module.add_function(function);
        translator
            .module
            .add_export(export, "func", format!("${name}"));
    }
    Ok(())
}

pub fn export_benchmark(translator: &mut WasmTranslator, name: &str, boxed: bool) -> Result<()> {
    if !boxed {
        let function = translator.module.get_function(name).unwrap();
        ensure!(
            function.params.len() == 1
                && function.params[0].1 == WasmType::F64
                && function.results == vec![WasmType::F64],
            "benchmark function must take and return exactly one number"
        );
        translator
            .module
            .add_export("ferroscript.benchmark", "func", format!("${name}"));
        return Ok(());
    }
    // Call the original JAWSM function with its unchanged JS calling convention.
    // The wrapper boxes the Rust argument and unboxes the result. It bypasses
    // dynamic name lookup for the selected entry only; calls inside stay intact.
    let mut wrapper = WatFunction::new("ferroscript_benchmark_entry");
    wrapper.add_param("$argument", &WasmType::F64);
    wrapper.add_result(WasmType::F64);
    wrapper.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(WasmType::Ref("$Scope".into(), Nullable::False)),
        W::ref_null(WasmType::Anyref),
        W::local_get("$argument"),
        W::call("$new_number"),
        W::call("$create_arguments_1"),
        W::ref_null(WasmType::Anyref),
        W::call(format!("${name}")),
        W::ref_cast(WasmType::Ref("$Number".into(), Nullable::False)),
        W::struct_get("$Number", "$value"),
    ]);
    translator.module.add_function(wrapper);
    translator.module.add_export(
        "ferroscript.benchmark",
        "func",
        "$ferroscript_benchmark_entry",
    );
    Ok(())
}

pub fn start(js: &str) -> Result<WasmTranslator> {
    start_with_forwarding(js, false)
}

pub fn start_with_forwarding(js: &str, forwarding: bool) -> Result<WasmTranslator> {
    start_configured(js, forwarding, true, false)
}

pub fn start_with_call_options(
    js: &str,
    forwarding: bool,
    scalar_arguments: bool,
) -> Result<WasmTranslator> {
    start_configured(js, forwarding, true, scalar_arguments)
}

#[cfg(feature = "http")]
pub fn start_http(js: &str) -> Result<WasmTranslator> {
    start_configured(js, true, false, true)
}

fn start_configured(
    js: &str,
    forwarding: bool,
    legacy_timers: bool,
    scalar_arguments: bool,
) -> Result<WasmTranslator> {
    start_scripts(&[js], forwarding, scalar_arguments, legacy_timers)
}

/// The runtime's own JavaScript: the preludes every compilation path
/// prepends and the drain call appended after the program. The RegExp
/// analysis (src/feature_use.rs) covers every other script; these never name
/// the engine's entry points, which a test checks.
pub(crate) const RUNTIME_SOURCES: &[&str] = &[
    include_str!("../vendor/jawsm/prepend.js"),
    include_str!("javascript.js"),
    crate::ecmascript::SOURCE,
    include_str!("iterables.js"),
    include_str!("collections.js"),
    crate::ecmascript::ASYNC_ITERATION_SOURCE,
    crate::temporal::SOURCE,
    crate::intl::SOURCE,
    "__fsDrain();",
    #[cfg(feature = "http")]
    include_str!("http/guest.js"),
    #[cfg(feature = "http")]
    include_str!("http/web.js"),
    #[cfg(feature = "http")]
    include_str!("http/url.js"),
    #[cfg(feature = "http")]
    include_str!("http/timers.js"),
];

/// Their functions are built-ins and print as native code, and their text is
/// never kept for `Function.prototype.toString`; a runtime source missing from
/// the list above is retained by every program (the minimal program's output
/// size shows it).
pub(crate) fn is_runtime_source(source: &str) -> bool {
    RUNTIME_SOURCES.iter().any(|runtime| {
        runtime.len() == source.len() && (runtime.as_ptr() == source.as_ptr() || *runtime == source)
    })
}

/// The names through which a module can compile source while it runs
/// (agent/runtime-eval, src/dynamic.rs): the host stores its compiler in
/// this global, and the runtime enters it through this function. Dynamic
/// source is not known when the module is compiled, so the RegExp analysis
/// cannot cover it.
pub(crate) const DYNAMIC_COMPILER_GLOBAL: &str = "$fs_dynamic_compiler";
pub(crate) const DYNAMIC_COMPILE_FUNCTION: &str = "fs_dynamic_compile";

fn compiles_dynamically(module: &tarnik_ast::WatModule) -> bool {
    module.globals.contains_key(DYNAMIC_COMPILER_GLOBAL)
        || module.get_function(DYNAMIC_COMPILE_FUNCTION).is_some()
}

/// Whether an embedded engine is linked: as the analysis decided unless the
/// options override it. A runtime that script units link against always
/// carries it, since the units are not known yet, and so does any module
/// that can compile source at run time; omitting it there on request is an
/// error.
fn link_engine(
    name: &str,
    may_use: bool,
    choice: crate::EngineLinking,
    module: &tarnik_ast::WatModule,
    partition: &Partition<'_>,
) -> Result<bool> {
    if matches!(partition, Partition::Runtime(_)) {
        return Ok(true);
    }
    let dynamic = compiles_dynamically(module);
    Ok(match choice {
        crate::EngineLinking::Auto => dynamic || may_use,
        crate::EngineLinking::Always => true,
        crate::EngineLinking::Never => {
            ensure!(
                !dynamic,
                "the {name} cannot be omitted from a program that compiles source at run time"
            );
            false
        }
    })
}

/// Parse source units independently: runtime declarations must not consume a
/// user's directive prologue or hide script-level early errors.
pub(crate) fn start_scripts(
    sources: &[&str],
    forwarding: bool,
    scalar_arguments: bool,
    legacy_timers: bool,
) -> Result<WasmTranslator> {
    start_scripts_with_hook(
        sources,
        forwarding,
        scalar_arguments,
        legacy_timers,
        |_, _| {},
    )
}

pub(crate) fn start_scripts_with_hook(
    sources: &[&str],
    forwarding: bool,
    scalar_arguments: bool,
    legacy_timers: bool,
    before_script: impl FnMut(&mut WasmTranslator, usize),
) -> Result<WasmTranslator> {
    start_scripts_with_driver(sources, forwarding, scalar_arguments, legacy_timers, false, None, None, before_script)
}

/// Like `start_scripts`, attaching TypeScript hints (src/type_hints.rs) to
/// the functions of `sources[source]`.
pub(crate) fn start_scripts_with_hints(
    sources: &[&str],
    forwarding: bool,
    scalar_arguments: bool,
    legacy_timers: bool,
    source: usize,
    hints: &crate::type_hints::TypeHints,
) -> Result<WasmTranslator> {
    let hints = (!hints.is_empty()).then_some((source + 1, hints));
    start_scripts_hinted(sources, forwarding, scalar_arguments, legacy_timers, false, None, None, |_, _| {}, hints)
}

/// `start_scripts_with_hook`, also lowering the async generator driver when
/// `async_iteration` is set: the separately compiled runtime carries it for
/// every unit, whether or not its own preludes use async iteration.
/// `temporal` and `intl` decide whether the program gets Temporal
/// (docs/temporal.md) and Intl (docs/intl.md) instead of the analysis of its
/// scripts: the runtime always does, and a module bundle decides from its
/// modules.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_scripts_with_driver(
    sources: &[&str],
    forwarding: bool,
    scalar_arguments: bool,
    legacy_timers: bool,
    async_iteration: bool,
    temporal: Option<bool>,
    intl: Option<bool>,
    before_script: impl FnMut(&mut WasmTranslator, usize),
) -> Result<WasmTranslator> {
    start_scripts_hinted(sources, forwarding, scalar_arguments, legacy_timers, async_iteration, temporal, intl, before_script, None)
}

/// The separately compiled runtime's prelude: like `start_scripts_with_driver`
/// with the async generator driver, keeping the runtime that units may need
/// although its own scripts do not (object environments, Temporal).
pub(crate) fn start_runtime_scripts(
    sources: &[&str],
    forwarding: bool,
    scalar_arguments: bool,
    legacy_timers: bool,
) -> Result<WasmTranslator> {
    start_scripts_options(sources, forwarding, scalar_arguments, legacy_timers, true, true, Some(true), Some(true), |_, _| {}, None)
}

#[allow(clippy::too_many_arguments)]
fn start_scripts_hinted(
    sources: &[&str],
    forwarding: bool,
    scalar_arguments: bool,
    legacy_timers: bool,
    async_iteration: bool,
    temporal: Option<bool>,
    intl: Option<bool>,
    before_script: impl FnMut(&mut WasmTranslator, usize),
    hints: Option<(usize, &crate::type_hints::TypeHints)>,
) -> Result<WasmTranslator> {
    start_scripts_options(sources, forwarding, scalar_arguments, legacy_timers, async_iteration, false, temporal, intl, before_script, hints)
}

#[allow(clippy::too_many_arguments)]
fn start_scripts_options(
    sources: &[&str],
    forwarding: bool,
    scalar_arguments: bool,
    legacy_timers: bool,
    async_iteration: bool,
    runtime: bool,
    temporal: Option<bool>,
    intl: Option<bool>,
    mut before_script: impl FnMut(&mut WasmTranslator, usize),
    hints: Option<(usize, &crate::type_hints::TypeHints)>,
) -> Result<WasmTranslator> {
    let mut interner = Interner::default();
    let mut scripts = Vec::new();
    let parsing = crate::timings::phase("parse");
    for source in
        std::iter::once(include_str!("../vendor/jawsm/prepend.js")).chain(sources.iter().copied())
    {
        scripts.push(
            Parser::new(Source::from_bytes(source))
                .parse_script(&Scope::default(), &mut interner)
                .map_err(|e| anyhow!("JAWSM parse: {e}"))?,
        );
    }
    drop(parsing);
    crate::timings::time("syntax check", || {
        scripts.iter().try_for_each(|script| crate::syntax_support::check(script, &interner))
    })?;
    let analysis = crate::timings::phase("feature analysis");
    // The async generator driver is runtime code only scripts with async
    // iteration need. Lower it right after prepend.js, before any caller
    // script, without renumbering the caller's script indices.
    let async_iteration = (async_iteration
        || scripts.iter().any(crate::syntax_support::uses_async_iteration))
        .then(|| {
            Parser::new(Source::from_bytes(crate::ecmascript::ASYNC_ITERATION_SOURCE))
                .parse_script(&Scope::default(), &mut interner)
                .map_err(|e| anyhow!("JAWSM parse: {e}"))
        })
        .transpose()?;
    let program: Vec<&boa_ast::Script> = std::iter::once(include_str!("../vendor/jawsm/prepend.js"))
        .chain(sources.iter().copied())
        .zip(&scripts)
        .filter(|(source, _)| !is_runtime_source(source))
        .map(|(_, script)| script)
        .collect();
    // FERROSCRIPT_REGEXP_REASONS=1 and FERROSCRIPT_NORMALIZER_REASONS=1 report
    // why an engine is needed.
    let decide = |feature: crate::feature_use::Feature, variable: &str, label: &str| {
        if std::env::var_os(variable).is_none() {
            return crate::feature_use::may_use(&program, &interner, feature);
        }
        let analysis = crate::feature_use::analyze(&program, &interner, feature);
        let reasons: Vec<String> = analysis.reasons.iter().map(ToString::to_string).collect();
        eprintln!(
            "ferroscript: {label} use: {}{}",
            if reasons.is_empty() { "none".into() } else { reasons.join(", ") },
            if analysis.keys.is_empty() { String::new() } else { format!("; keys: {}", analysis.keys.join(" | ")) }
        );
        !reasons.is_empty()
    };
    let may_use_regexp = decide(crate::feature_use::Feature::RegExp, "FERROSCRIPT_REGEXP_REASONS", "RegExp");
    let may_use_normalizer = decide(
        crate::feature_use::Feature::Normalizer,
        "FERROSCRIPT_NORMALIZER_REASONS",
        "normalizer",
    );
    // Temporal's JavaScript layer is lowered after the other preludes (it
    // extends Date.prototype) and before the program, only into programs that
    // can reach it.
    let may_use_temporal = temporal.unwrap_or_else(|| {
        decide(crate::feature_use::Feature::Temporal, "FERROSCRIPT_TEMPORAL_REASONS", "Temporal")
    });
    let may_use_intl = intl
        .unwrap_or_else(|| runtime || decide(crate::feature_use::Feature::Intl, "FERROSCRIPT_INTL_REASONS", "Intl"));
    let temporal_prelude = may_use_temporal
        .then(|| {
            Parser::new(Source::from_bytes(crate::temporal::SOURCE))
                .parse_script(&Scope::default(), &mut interner)
                .map_err(|e| anyhow!("JAWSM parse: {e}"))
        })
        .transpose()?;
    // Intl's JavaScript layer is lowered only into programs that can reach
    // it, and always into a runtime for script units (docs/intl.md). It runs
    // after the other preludes, whose methods it replaces, and before the
    // program, so that realms (src/realms.rs) get it too.
    let intl_prelude = may_use_intl
        .then(|| {
            Parser::new(Source::from_bytes(crate::intl::SOURCE))
                .parse_script(&Scope::default(), &mut interner)
                .map_err(|e| anyhow!("JAWSM parse: {e}"))
        })
        .transpose()?;
    // A whole module's init runs the preludes and then the program. Realm
    // creation (src/realms.rs) runs init again for the preludes alone, so
    // mark where the program starts.
    let preludes = &RUNTIME_SOURCES[1..5];
    let program_start = (sources.len() > preludes.len()
        && sources.iter().zip(preludes).all(|(source, prelude)| source == prelude))
    .then_some(preludes.len() + 1);
    drop(analysis);
    let mut module = crate::timings::time("generate runtime", jawsm::wasm::generate_module);
    // Name resolution through object environments is code only `with`
    // needs; without it the module is exactly as before that runtime existed.
    if !runtime && !scripts.iter().any(crate::syntax_support::uses_with) {
        jawsm::object_environments::strip(&mut module);
    }
    let mut translator = WasmTranslator::new(interner, module);
    translator.may_use_regexp = may_use_regexp;
    translator.may_use_normalizer = may_use_normalizer;
    translator.may_use_temporal = may_use_temporal;
    translator.may_use_intl = may_use_intl;
    translator.optimize_argument_forwarding = forwarding;
    // Forwarding is enabled only together with the binding optimizer, which
    // keeps the renamed lexical bindings in Wasm locals.
    translator.localize_lexicals = forwarding;
    // ecmascript::install selects native async lowering for these programs.
    translator.native_async_locals = forwarding;
    translator.optimize_scalar_arguments = scalar_arguments;
    if scalar_arguments {
        crate::call_arguments::install_stub(&mut translator.module);
        crate::intrinsics::install_stubs(&mut translator.module);
    }
    translator.legacy_timers = legacy_timers;
    // Index zero is the backend's prelude. Every other script that is not a
    // runtime source reports its own text from Function.prototype.toString.
    let retained: Vec<bool> = std::iter::once(false)
        .chain(sources.iter().map(|source| !is_runtime_source(source) && !(runtime && crate::browser::page::binding_source(source))))
        .collect();
    let texts: Vec<&str> = std::iter::once(include_str!("../vendor/jawsm/prepend.js"))
        .chain(sources.iter().copied())
        .collect();
    // Before the first script that is not a runtime prelude, or at the end:
    // Temporal's layer, then Intl's, which replaces Date's locale methods.
    let temporal_index = texts
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, text)| !is_runtime_source(text))
        .map_or(texts.len(), |(index, _)| index);
    let script_count = scripts.len();
    let late_preludes: Vec<&boa_ast::Script> = temporal_prelude.iter().chain(&intl_prelude).collect();
    let _lowering = crate::timings::phase("lower");
    translator.prelude = true;
    for (index, script) in scripts.into_iter().enumerate() {
        if index == temporal_index {
            for prelude in &late_preludes {
                translator
                    .translate_script(prelude)
                    .map_err(|error| anyhow!("JAWSM lowering: {error}"))?;
            }
            // The program's own scripts follow the preludes.
            translator.program_functions = Some(translator.translated_functions.len());
            translator.prelude = false;
        }
        if Some(index) == program_start {
            if let Some(init) = translator.function_stack.last_mut() {
                init.add_instructions(crate::realms::program_start());
            }
        }
        before_script(&mut translator, index);
        if let Some((_, hints)) = hints.filter(|&(target, _)| target == index) {
            // Keyed by body address: attach to `script` where it is translated.
            translator.function_hints =
                crate::type_hints::attach(&script, &translator.interner, hints);
        }
        translate_script(&mut translator, &script, texts[index], retained[index])?;
        translator.function_hints.clear();
        if index == 0 {
            if let Some(prelude) = &async_iteration {
                translator
                    .translate_script(prelude)
                    .map_err(|error| anyhow!("JAWSM lowering: {error}"))?;
            }
        }
    }
    if temporal_index == script_count {
        for prelude in &late_preludes {
            translator
                .translate_script(prelude)
                .map_err(|error| anyhow!("JAWSM lowering: {error}"))?;
        }
    }
    translator.prelude = false;
    Ok(translator)
}

/// Lower one parsed script. A script with functions that is not a runtime
/// source also registers its text for the `script_source` host import.
pub(crate) fn translate_script(
    translator: &mut WasmTranslator,
    script: &boa_ast::Script,
    source: &str,
    user: bool,
) -> Result<()> {
    if !user {
        return translator
            .translate_script(script)
            .map_err(|error| anyhow!("JAWSM lowering: {error}"));
    }
    translate_script_showing(translator, script, source, None)
}

/// `translate_script` for a program's own script, returning its identity
/// when a function of it needs its text (`jawsm::script_identity`).
pub(crate) fn translate_user_script(
    translator: &mut WasmTranslator,
    script: &boa_ast::Script,
    source: &str,
) -> Result<Option<(u64, u32)>> {
    let identity = translator
        .translate_script_showing(script, source, None)
        .map_err(|error| anyhow!("JAWSM lowering: {error}"))?;
    if let Some(identity) = identity {
        crate::script_sources::register_identified(identity, source);
    }
    Ok(identity)
}

/// `translate_script` for a program's own script whose functions report
/// `shown` rather than the parsed `source` (see `jawsm::ShownSource`).
pub(crate) fn translate_script_showing(
    translator: &mut WasmTranslator,
    script: &boa_ast::Script,
    source: &str,
    shown: Option<jawsm::ShownSource<'_>>,
) -> Result<()> {
    let identity = translator
        .translate_script_showing(script, source, shown)
        .map_err(|error| anyhow!("JAWSM lowering: {error}"))?;
    // The translator hashed the text when it had functions to describe.
    if let Some(identity) = identity {
        crate::script_sources::register_identified(identity, shown.map_or(source, |shown| shown.text));
    }
    Ok(())
}

/// Match upstream main.rs, followed by the shared legacy-EH compatibility pass.
pub fn finish(translator: WasmTranslator) -> Result<crate::Artifact> {
    finish_javascript(
        translator,
        crate::JavascriptOptions {
            optimize_bindings: false,
            optimize_numbers: false,
            optimize_additions: false,
            optimize_lookups: false,
            optimize_forwarding: false,
            optimize_constants: false,
            optimize_empty_arguments: false,
            optimize_strings: false,
            optimize_function_tables: false,
            optimize_call_arguments: false,
            optimize_properties: false,
            regexp_engine: crate::RegExpEngine::Auto,
            normalizer: crate::Normalizer::Auto,
        },
    )
}

#[cfg(test)]
mod static_string_equality_tests {
    use super::*;

    #[test]
    fn static_strings_compare_utf16_contents_and_lengths_without_copying() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let mut translator = start("").unwrap();
                let (first, _) = translator.insert_data_string("identical");
                let (second, _) = translator.insert_data_string("prefix-identical");
                let (different, _) = translator.insert_data_string("identicax");
                let (astral_a, _) = translator.insert_data(&[0xd83d, 0xde00]);
                let (astral_b, _) = translator.insert_data(&[0xd83d, 0xde00]);
                crate::ecmascript::raw(
                    &mut translator.module,
                    "fs_test_static_equality",
                    &[
                        ("$a", WasmType::I32),
                        ("$alen", WasmType::I32),
                        ("$b", WasmType::I32),
                        ("$blen", WasmType::I32),
                    ],
                    Some(WasmType::I32),
                    &[],
                    "local.get $a local.get $alen call $new_static_string local.get $b local.get $blen call $new_static_string call $strict_equal i31.get_u",
                );
                translator.module.add_export(
                    "test.static_equality", "func", "$fs_test_static_equality",
                );
                let artifact = finish(translator).unwrap();
                let engine = crate::host::engine(false).unwrap();
                let module = wasmtime::Module::new(&engine, &artifact.wasm).unwrap();
                let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
                let equal = instance
                    .get_typed_func::<(i32, i32, i32, i32), i32>(&mut store, "test.static_equality")
                    .unwrap();
                for (left, left_len, right, right_len, expected) in [
                    (first, 9, second + 14, 9, 1),
                    (first, 9, first, 9, 1),
                    (first, 8, first, 9, 0),
                    (first, 9, different, 9, 0),
                    (-1, 0, 0, 0, 1),
                    (astral_a, 2, astral_b, 2, 1),
                    (astral_a, 1, astral_b, 2, 0),
                ] {
                    assert_eq!(
                        equal.call(&mut store, (left, left_len, right, right_len)).unwrap(),
                        expected,
                    );
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}

pub fn finish_javascript(
    translator: WasmTranslator,
    options: crate::JavascriptOptions,
) -> Result<crate::Artifact> {
    finish_with_module(translator, options, |_| Ok(()))
}

pub(crate) fn finish_with_module(
    translator: WasmTranslator,
    options: crate::JavascriptOptions,
    finish: impl FnOnce(&mut tarnik_ast::WatModule) -> Result<()>,
) -> Result<crate::Artifact> {
    finish_with_partition(translator, options, Partition::Whole, finish)
}

/// A whole program, or a runtime that script units link against
/// (docs/runtime-split.md).
pub(crate) enum Partition<'a> {
    Whole,
    Runtime(&'a mut RuntimeState),
}

/// What units continue from: the runtime's name table, which they extend,
/// and the translator's naming state after every pass.
#[derive(Default)]
pub(crate) struct RuntimeState {
    pub names: Vec<(usize, Vec<u8>)>,
    pub counters: std::collections::HashMap<String, u32>,
    pub template_source: u64,
    pub template_sites: usize,
    pub new_sites: usize,
}

pub(crate) fn finish_with_partition(
    mut translator: WasmTranslator,
    options: crate::JavascriptOptions,
    mut partition: Partition<'_>,
    finish: impl FnOnce(&mut tarnik_ast::WatModule) -> Result<()>,
) -> Result<crate::Artifact> {
    finish_partition(translator, options, partition, finish, None)
}

/// Native browser lowering supplies a small WAT fragment after shared passes.
/// Other targets retain the direct binary encoder.
pub(crate) fn finish_with_wat(
    translator: WasmTranslator,
    options: crate::JavascriptOptions,
    finish: impl FnOnce(&mut tarnik_ast::WatModule) -> Result<()>,
    mut text: impl FnMut(&mut String) -> Result<()>,
) -> Result<crate::Artifact> {
    finish_partition(translator, options, Partition::Whole, finish, Some(&mut text))
}

fn finish_partition(
    mut translator: WasmTranslator,
    options: crate::JavascriptOptions,
    mut partition: Partition<'_>,
    finish: impl FnOnce(&mut tarnik_ast::WatModule) -> Result<()>,
    mut text_hook: Option<&mut dyn FnMut(&mut String) -> Result<()>>,
) -> Result<crate::Artifact> {
    translator.exit_function();
    let scope_type = WasmType::Ref("$Scope".into(), Nullable::False);
    let init = translator.module.get_function_mut("init").unwrap();
    init.add_local_exact("$scope", scope_type.clone());
    init.prepend_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope_type),
        W::local_set("$scope"),
    ]);
    use crate::timings::time;
    let mut module = time("copy module", || translator.module.clone());
    crate::allocator::install(&mut module);
    crate::shared_memory::install(&mut module)?;
    crate::linear_buffers::install(&mut module)?;
    crate::realms::install(&mut module, matches!(partition, Partition::Runtime(_)))?;
    time("hoisting", || HoistingTransformer::new(&mut module).transform());
    let construction_stats = options.optimize_properties.then(|| {
        time("construction", || {
            crate::construction::install(&mut module, &translator.translated_functions)
        })
    });
    let binding_phase = crate::timings::phase("lexical locals and bindings");
    let binding_stats = options.optimize_bindings.then(|| {
        // Native HTTP continuations spill Wasm locals into their GC frame.
        // Legacy async/generator lowering still requires lexical-scope storage.
        let native_async = module.get_function("fs_http_async_start").is_some();
        let suspended = translator
            .async_functions
            .iter()
            .filter(|_| !native_async)
            .chain(&translator.generator_functions)
            .chain(&translator.async_generator_functions)
            .cloned()
            .collect();
        if crate::binding_report::enabled() {
            crate::binding_report::record_declarations(&mut module, &translator.translated_functions);
        }
        crate::lexical_locals::promote(
            &mut module,
            &translator.localized_lexicals,
            &translator.translated_functions,
            &suspended,
        );
        crate::bindings::optimize(&mut module, &translator.translated_functions, &suspended)
    });
    drop(binding_phase);
    let suspending = crate::timings::phase("generators, async, await");
    GeneratorFunctionsTransformer::new(&mut module, &mut translator).transform();
    if module.get_function("fs_http_async_start").is_some() {
        // Prove numeric locals before the coroutine split, so they become
        // f64 frame fields and continuations compute without boxing.
        if options.optimize_numbers {
            // Type hints apply to the typed entries of the main pass only.
            crate::numeric_locals::optimize(
                &mut module,
                &translator.async_functions,
                options.optimize_additions,
                &Default::default(),
                &Default::default(),
                None,
            )?;
        }
        crate::ecmascript::async_lower::lower(&mut module, &translator.async_functions)?;
        translator.async_functions.clear();
    }
    AsyncFunctionsTransformer::new(&mut module, &mut translator).transform();
    AwaitKeywordTransformer::new(&mut module).transform();
    drop(suspending);
    if options.optimize_bindings && crate::binding_report::enabled() {
        let probe = matches!(partition, Partition::Whole);
        crate::binding_report::report(&mut module, &translator.translated_functions, probe);
    }
    let numbering = crate::timings::phase("numeric locals");
    let (number_stats, typed_entries) = options
        .optimize_numbers
        .then(|| {
            crate::numeric_locals::optimize(
                &mut module,
                &translator.translated_functions,
                options.optimize_additions,
                &translator.translated_function_hints,
                &translator.strict_hinted_functions,
                None,
            )
        })
        .transpose()?
        .unzip();
    drop(numbering);
    let numeric_stats = time("numeric helpers", || crate::numeric_helpers::inline(&mut module))?;
    let late = crate::timings::phase("late passes");
    let constant_stats = options
        .optimize_constants
        .then(|| crate::constant_numbers::pool(&mut module))
        .transpose()?;
    let empty_arguments = options
        .optimize_empty_arguments
        .then(|| crate::empty_arguments::share(&mut module))
        .transpose()?;
    if options.optimize_bindings {
        crate::scope_storage::pool_declarations(&mut module)?;
    }
    if options.optimize_strings {
        crate::constant_strings::install(&mut module)?;
        crate::string_lengths::install(&mut module)?;
    }
    if options.optimize_lookups {
        // Typed functions (docs/typescript-hints.md) are translated code too.
        let typed = typed_entries.iter().flatten();
        if typed.clone().next().is_none() {
            crate::lookups::read_sites(&mut module, &translator.translated_functions)?;
        } else {
            let mut functions = translator.translated_functions.clone();
            functions.extend(typed.map(|(_, entry, _)| entry.trim_start_matches('$').to_owned()));
            crate::lookups::read_sites(&mut module, &functions)?;
        }
    }
    let small_indices = options
        .optimize_lookups
        .then(|| crate::lookups::small_index_names(&mut module))
        .transpose()?;
    if let Partition::Runtime(state) = &mut partition {
        state.names = module.data.iter().filter(|(offset, _)| module.is_name(*offset)).cloned().collect();
    }
    // Raw data (a large literal's encoding) is not a name.
    // Borrow the segments: filtering must not copy every remaining name's
    // UTF-16 bytes whenever a program has an encoded literal.
    let names = module.data.iter().filter(|(offset, _)| module.is_name(*offset));
    let data = if options.optimize_lookups {
        crate::lookups::ordered_names(names.clone())?
    } else {
        jawsm::generate_data_string(names.clone())
    };
    let name_index = options
        .optimize_lookups
        .then(|| crate::lookups::string_index(names))
        .transpose()?;
    let (offset, _) = module.add_data(data);
    module.globals.insert(
        "$data_offsets_offset".into(),
        Global {
            name: "$data_offsets_offset".into(),
            ty: WasmType::I32,
            init: vec![W::I32Const(offset as i32)],
            mutable: false,
        },
    );
    if let Some(index) = name_index {
        let units = matches!(partition, Partition::Runtime(_));
        crate::lookups::install(&mut module, index, small_indices.unwrap(), units)?;
    }
    crate::scope_storage::install_decoder(&mut module);
    module
        .globals
        .get_mut("$fs_string_concat_enabled")
        .unwrap()
        .init = vec![W::I32Const(i32::from(options.optimize_strings))];
    module
        .globals
        .get_mut("$fs_compact_properties_enabled")
        .unwrap()
        .init = vec![W::I32Const(i32::from(options.optimize_properties))];
    if let Partition::Runtime(_) = partition {
        crate::dynamic::reserve(&mut module)?;
    }
    // The functions' source descriptors go after every name, string and table,
    // so that no literal's address depends on them (jawsm::function_source).
    jawsm::resolve_function_sources(&mut module, &translator.source_table)
        .map_err(anyhow::Error::msg)?;
    crate::lookups::reserve_scratch(&mut module)?;
    if let Partition::Runtime(_) = partition {
        // Each unit registers its own names when it starts.
        for name in crate::lookups::UNIT_NAMES {
            module.globals.get_mut(name).context("unit names")?.mutable = true;
        }
    }
    crate::lookups::specialize_configuration(&mut module)?;
    let function_table_stats = options
        .optimize_function_tables
        .then(|| crate::function_tables::lower(&mut module, None))
        .transpose()?;
    let call_argument_stats = (options.optimize_call_arguments
        && options.optimize_function_tables
        && module.get_function("fs_call_scalar").is_some())
    .then(|| crate::call_arguments::lower(&mut module, None, Some(&translator.program_functions.map(|start| translator.translated_functions[start..].iter().cloned().collect()).unwrap_or_default())))
    .transpose()?;
    if call_argument_stats.is_some() {
        time("intrinsics", || crate::intrinsics::lower(&mut module))?;
    }
    time("local slots before call protocol", || crate::local_slots::run(&mut module));
    // Code indices are final: mark closures that need no call protocol.
    let call_protocol_stats = function_table_stats
        .is_some()
        .then(|| {
            // Direct calls only in the program's own code: the runtime's
            // preludes would make every program carry them.
            let program: std::collections::BTreeSet<String> = translator
                .program_functions
                .map(|start| translator.translated_functions[start..].to_vec())
                .unwrap_or_default()
                .into_iter()
                .collect();
            time("call protocol", || {
                crate::call_protocol::mark(&mut module, None, &Default::default(), false, Some(&program))
            })
        })
        .transpose()?;
    let typed_call_stats = (call_argument_stats.is_some()
        && matches!(partition, Partition::Whole))
    .then(|| crate::typed_calls::install(&mut module, typed_entries.as_deref().unwrap_or_default()))
    .transpose()?;
    // After every pass that reads `i32.const name; call $fs_global_get`. A
    // runtime's own functions keep the runtime's read (its units have theirs).
    let record_stats = (matches!(partition, Partition::Whole) && crate::global_records::available(&module)).then(|| {
        let program: std::collections::BTreeSet<String> = translator
            .program_functions
            .map(|start| translator.translated_functions[start..].to_vec())
            .unwrap_or_default()
            .into_iter()
            .collect();
        time("global records", || {
            crate::global_records::run(&mut module, Some(&program), &translator.global_lexical_names)
        })
    });
    let split_stats = time("function splitting", || crate::function_splitting::split(&mut module))?;
    if let Partition::Runtime(_) = partition {
        // Units drop calls to the markers without seeing their bodies.
        crate::late_cleanup::check_markers(&module)?;
    }
    time("local slots", || crate::local_slots::run_final(&mut module));
    let cleanup_stats = time("late cleanup", || crate::late_cleanup::run(&mut module))?;
    // After every pass that adds or moves code (docs/call-protocol.md).
    let pad_stats = time("landing pads", || crate::call_protocol::landing_pads(&mut module, false));
    time("shared call adapters", || crate::call_adapters::run(&mut module, matches!(partition, Partition::Runtime(_)), 0));
    finish(&mut module)?;
    drop(late);
    let regexp_engine = link_engine(
        "RegExp engine",
        translator.may_use_regexp,
        options.regexp_engine,
        &module,
        &partition,
    )?;
    let normalizer = link_engine(
        "Unicode normalizer",
        translator.may_use_normalizer,
        options.normalizer,
        &module,
        &partition,
    )?;
    // Intl's runtime half exists only where the analysis allowed it
    // (src/intl.rs), and it always declares the engine.
    let intl = module.memories.contains_key(tarnik_ast::NameText::new("$fs_intl_memory"));
    // Temporal's runtime half exists only where the analysis allowed it
    // (src/temporal.rs), and it always declares the engine. Source compiled
    // at run time may name Temporal; the only modules that compile it are
    // runtimes for script units, which always include Temporal
    // (`units::baseline`).
    let temporal = module.memories.contains_key(tarnik_ast::NameText::new("$fs_temporal_memory"));
    // Without an engine's placeholder memory and stub exports,
    // regex_engine::link returns the module unchanged; the stubs throw an
    // internal error if the engine is entered anyway.
    for (linked, spec) in [(regexp_engine, &crate::regex_engine::REGEX), (normalizer, &crate::regex_engine::NORMALIZER)] {
        if !linked {
            module
                .exports
                .retain(|(name, _, _)| !name.starts_with(spec.function_prefix));
        }
    }
    if let Partition::Runtime(state) = &mut partition {
        // Units link against this runtime; its engines load on first use.
        crate::engines::defer(&mut module)?;
        state.counters = translator.function_name_counters.clone();
        state.template_source = translator.tagged_template_source;
        state.template_sites = translator.tagged_template_site_count;
        state.new_sites = translator.new_sites;
    }
    // Encoded from the syntax trees, unless that fails (`encode`) or text
    // is wanted anyway.
    let encoded = if text_hook.is_none() && crate::encode::enabled() {
        match time("encode module", || crate::encode::module(&module)) {
            Ok(wasm) => Some(wasm),
            Err(error) => {
                crate::encode::report(&error);
                None
            }
        }
    } else {
        None
    };
    let text = encoded.is_none() || crate::wat_text() || crate::encode::check();
    let (legacy_wat, mut wat) = if text {
        let legacy_wat = time("print WAT", || module.to_string());
        crate::timings::size("WAT", legacy_wat.len());
        let wat = time("exception modernization", || crate::exceptions::modernize(&legacy_wat))?;
        (legacy_wat, wat)
    } else {
        (String::new(), String::new())
    };
    time("drop module", || drop(module));
    if text {
        // Lines in the order they precede the module.
        let mut header = Vec::new();
        if let Some(Some(stats)) = typed_call_stats {
            header.push(format!(";; JS typed calls: {stats:?}\n"));
        }
        if split_stats.chunks + split_stats.kept_inline != 0 {
            header.push(format!(";; Function splitting: {split_stats:?}\n"));
        }
        header.push(format!(";; Late cleanup: {cleanup_stats:?}\n"));
        if let Some(stats) = &record_stats {
            header.push(format!(";; Global records: {stats:?}\n"));
        }
        if let Some(stats) = call_argument_stats {
            header.push(format!(";; JS scalar argument ABI: {stats:?}\n"));
        }
        if let Some(stats) = function_table_stats {
            header.push(format!(";; JS function table: {stats:?}\n"));
        }
        if let Some(sites) = empty_arguments {
            header.push(format!(";; JS shared empty argument buffers: {sites} sites\n"));
        }
        if let Some(stats) = constant_stats {
            header.push(format!(
                ";; JS constant numbers: {} constants, {} sites\n",
                stats.constants, stats.sites
            ));
        }
        if let Some(stats) = number_stats {
            header.push(format!(";; JS numeric locals: {stats:?}\n"));
        }
        if let Some(stats) = construction_stats.filter(|stats| stats.constructors != 0) {
            header.push(format!(";; JS class construction: {stats:?}\n"));
        }
        if let Some(stats) = call_protocol_stats {
            header.push(format!(";; JS call protocol: {stats:?}; {pad_stats:?}\n"));
        }
        if let Some(stats) = binding_stats {
            header.push(format!(";; JS binding pass: {stats:?}\n"));
        }
        header.push(format!(
            ";; RegExp engine: {} ({:?})\n",
            if regexp_engine { "linked" } else { "omitted" },
            options.regexp_engine
        ));
        header.push(format!(
            ";; Unicode normalizer: {} ({:?})\n",
            if normalizer { "linked" } else { "omitted" },
            options.normalizer
        ));
        // Only linked modules say so: the WAT of a program without Intl
        // stays as it was.
        if intl {
            header.push(";; Intl: linked\n".into());
        }
        header.push(format!(";; Temporal: {}\n", if temporal { "linked" } else { "omitted" }));
        header.push(format!(";; Numeric helper inlining: {numeric_stats:?}\n"));
        header.push(format!(
            ";; JS argument forwarding: {} functions\n",
            translator.forwarded_functions.len()
        ));
        wat.insert_str(0, &header.concat());
    }
    if let Some(hook) = text_hook.as_mut() { hook(&mut wat)?; }
    let wasm = match encoded {
        Some(wasm) => {
            if crate::encode::check() {
                crate::encode::compare(&wasm, &wat::parse_str(&wat)?)?;
            }
            wasm
        }
        None => time("WAT to Wasm", || wat::parse_str(&wat))?,
    };
    let wasm = time("link engines and prune names", || {
        crate::regex_engine::link(wasm).and_then(crate::wasm_names::prune)
    })?;
    crate::timings::size("Wasm", wasm.len());
    // A separately compiled runtime is shared by every process of the
    // executable and rebuilt by whichever one misses the cache, so its bytes
    // (and id) must not depend on per-process settings: `test262 compile`
    // embeds source text and `test262 run` does not. Its prelude functions
    // are built-ins and report native code, so it carries no source section.
    let wasm = if matches!(partition, Partition::Runtime(_)) {
        wasm
    } else {
        crate::script_sources::embed(wasm, translator.source_table.scripts())
    };
    Ok(crate::Artifact {
        legacy_wat,
        wat,
        wasm,
        lazy_program: None,
    })
}

#[cfg(test)]
mod tagged_template_unit_tests {
    #[test]
    fn distinct_source_units_do_not_share_template_sites() {
        std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn(|| {
            let sources = [
                include_str!("javascript.js"),
                crate::ecmascript::SOURCE,
                include_str!("iterables.js"),
                include_str!("collections.js"),
                "function tag(t){return t;} function first(){return tag`same`;} var saved=first();",
                "function second(){return tag`same`;} if(first()!==saved || second()===saved) throw new Error('site collision'); print('units ok');",
                "__fsDrain();",
            ];
            let mut translator = super::start_scripts(&sources, false, false, true).unwrap();
            crate::javascript::install(&mut translator).unwrap();
            crate::ecmascript::install(&mut translator, false).unwrap();
            let artifact = super::finish_javascript(translator, crate::JavascriptOptions::default()).unwrap();
            assert_eq!(crate::execute_javascript(&artifact.wasm).unwrap(), "units ok\n");
        }).unwrap().join().unwrap();
    }
}

/// A page unit's scripts each run in their own top-level function
/// (`units::compile_page`), named with this prefix and their index.
pub(crate) const SCRIPT_PREFIX: &str = "fs_script_";

/// The functions that run top-level code: `init`, and a page unit's
/// per-script functions, which passes treat as they treat `init`.
pub(crate) fn top_level(module: &tarnik_ast::WatModule) -> Vec<String> {
    let mut names = vec!["init".to_owned()];
    while module.get_function(&format!("{SCRIPT_PREFIX}{}", names.len() - 1)).is_some() {
        names.push(format!("{SCRIPT_PREFIX}{}", names.len() - 1));
    }
    names
}
