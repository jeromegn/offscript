//! Structured, isolated script execution for conformance accounting.
//! This path never guesses an exception's type from its text or mutable name.
#[cfg(test)]
#[path = "test262_batch_probe.rs"]
mod batch_probe;

use anyhow::{Context, Result};
use boa_ast::scope::Scope;
use boa_interner::Interner;
use boa_parser::{Parser, Source};
use serde::{Deserialize, Serialize};
use tarnik_ast::{Global, WasmType as T, WatFunction, WatInstruction as W};

#[derive(Deserialize, Default)]
pub struct Request {
    pub source: String,
    #[serde(default)]
    pub harness: String,
    #[serde(default)]
    pub strict: bool,
    #[serde(default)]
    pub raw: bool,
    /// The source is a module (Test262 `flags: [module]`), loaded from
    /// `path`, whose directory resolves its imports (docs/modules.md).
    #[serde(default)]
    pub module: bool,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Outcome {
    pub protocol: u32,
    pub phase: String,
    pub status: String,
    pub error_type: Option<String>,
    pub diagnostic: Option<String>,
    pub stdout: String,
    /// A thrown object's `message`, truncated, for grouping failures by cause.
    /// Diagnostic only: classification never depends on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Outcome {
    fn new(phase: &str, status: &str) -> Self {
        Self {
            protocol: 1,
            phase: phase.into(),
            status: status.into(),
            error_type: None,
            diagnostic: None,
            stdout: String::new(),
            message: None,
        }
    }
}

/// Precedes the thrown object's message, after any guest output.
const ERROR_MARKER: &str = "FERROSCRIPT_TEST262_ERROR";
const MESSAGE_LIMIT: usize = 1024;

/// The optional optimization passes take a large share of compiling the shared
/// runtime. Iteration can skip them; results then describe the unoptimized
/// compiler, and the runner keeps them apart from shipping-configuration runs.
pub(crate) fn compile_options() -> crate::JavascriptOptions {
    if std::env::var_os("FERROSCRIPT_TEST262_UNOPTIMIZED").is_some() {
        crate::JavascriptOptions::UNOPTIMIZED
    } else {
        Default::default()
    }
}

/// Classify syntax errors and known unsupported lowering without translating
/// the shared runtime. Cases marked pass still require normal compilation.
pub fn preflight_batch(requests: &[Request]) -> Result<Vec<Outcome>> {
    anyhow::ensure!(
        (1..=32).contains(&requests.len()),
        "batch must contain 1 to 32 cases"
    );
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                Ok(requests
                    .iter()
                    .map(|request| {
                        let source = if request.strict && !request.raw {
                            std::borrow::Cow::Owned(format!("\"use strict\";\n{}", request.source))
                        } else {
                            std::borrow::Cow::Borrowed(request.source.as_str())
                        };
                        let mut source_interner = Interner::default();
                        let script = match Parser::new(Source::from_bytes(source.as_bytes()))
                            .parse_script(&Scope::default(), &mut source_interner)
                        {
                            Ok(script) => script,
                            Err(error) => {
                                let mut outcome = Outcome::new("parse", "throw");
                                outcome.error_type = Some("SyntaxError".into());
                                outcome.diagnostic = Some(error.to_string());
                                return outcome;
                            }
                        };
                        let mut harness_interner = Interner::default();
                        let harness =
                            match Parser::new(Source::from_bytes(request.harness.as_bytes()))
                                .parse_script(&Scope::default(), &mut harness_interner)
                            {
                                Ok(script) => script,
                                Err(error) => {
                                    let mut outcome = Outcome::new("harness", "throw");
                                    outcome.error_type = Some("SyntaxError".into());
                                    outcome.diagnostic = Some(error.to_string());
                                    return outcome;
                                }
                            };
                        for (script, interner) in
                            [(&harness, &harness_interner), (&script, &source_interner)]
                        {
                            // Units lower direct eval; whole modules reject it.
                            if let Err(error) =
                                crate::syntax_support::check_with(script, interner, units_enabled())
                            {
                                let mut outcome = Outcome::new("compile", "error");
                                outcome.diagnostic = Some(format!("{error:#}"));
                                return outcome;
                            }
                        }
                        Outcome::new("compile", "pass")
                    })
                    .collect())
            })?
            .join()
            .unwrap_or_else(|error| std::panic::resume_unwind(error))
    })
}

/// Parse user input separately before compiling any runtime or harness code.
/// Expected syntax errors cannot be satisfied by failures in those other units.
pub fn compile(request: &Request) -> Result<std::result::Result<crate::Artifact, Outcome>> {
    if request.module {
        return compile_module(request);
    }
    let source = if request.strict && !request.raw {
        format!("\"use strict\";\n{}", request.source)
    } else {
        request.source.clone()
    };
    for (phase, text) in [
        ("parse", source.as_str()),
        ("harness", request.harness.as_str()),
    ] {
        if let Err(error) = Parser::new(Source::from_bytes(text))
            .parse_script(&Scope::default(), &mut Interner::default())
        {
            let mut result = Outcome::new(phase, "throw");
            result.error_type = Some("SyntaxError".into());
            result.diagnostic = Some(error.to_string());
            return Ok(Err(result));
        }
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                if let Some(artifact) = compile_unit(request, &source) {
                    return Ok(Ok(artifact));
                }
                let sources = [
                    include_str!("javascript.js"),
                    crate::ecmascript::SOURCE,
                    include_str!("iterables.js"),
                    include_str!("collections.js"),
                    request.harness.as_str(),
                    source.as_str(),
                    "__fsDrain();",
                ];
                let mut translator = crate::backend::start_scripts_with_hook(
                    &sources,
                    true,
                    true,
                    true,
                    |translator, index| {
                        // Index zero is the backend's own prelude.
                        let phase = if index < 5 {
                            0
                        } else if index == 5 {
                            1
                        } else {
                            2
                        };
                        translator
                            .function_stack
                            .last_mut()
                            .unwrap()
                            .add_instructions(vec![
                                W::i32_const(phase),
                                W::global_set("$fs_test_phase"),
                            ]);
                        // The Test262 harness supplies a deliberate custom
                        // Test262Error type. Capture its prototype after the
                        // harness script has run and before test code can
                        // replace the constructor or its prototype.
                        if index == 6 {
                            let (name, _) = translator.module.add_data(
                                "Test262Error".encode_utf16().flat_map(u16::to_le_bytes).collect(),
                            );
                            let (prototype, _) = translator.module.add_data(
                                "prototype".encode_utf16().flat_map(u16::to_le_bytes).collect(),
                            );
                            let scope_type = T::r#ref("$Scope");
                            translator.function_stack.last_mut().unwrap().add_instructions(vec![
                                W::global_get("$global_scope"), W::ref_cast(scope_type.clone()),
                                W::i32_const(name as i32), W::call("$get_variable_for_typeof"),
                                W::ref_test(T::r#ref("$Function")),
                                W::r#if(
                                    vec![
                                        W::global_get("$global_scope"), W::ref_cast(scope_type),
                                        W::i32_const(name as i32), W::call("$get_variable_for_typeof"),
                                        W::i32_const(prototype as i32), W::call("$get_property_value"),
                                        W::global_set("$fs_test_test262_error_prototype"),
                                    ],
                                    Some(vec![W::ref_null_any(), W::global_set("$fs_test_test262_error_prototype")]),
                                ),
                            ]);
                        }
                    },
                )?;
                crate::javascript::install(&mut translator)?;
                crate::ecmascript::install(&mut translator, false)?;
                instrument(&mut translator.module)?;
                crate::backend::finish_javascript(translator, compile_options()).map(Ok)
            })?
            .join()
            .unwrap_or_else(|error| std::panic::resume_unwind(error))
    })
}

/// Whether to compile cases as script units linked against a separately
/// compiled runtime (docs/runtime-split.md). `FERROSCRIPT_UNITS=0` disables it.
fn units_enabled() -> bool {
    std::env::var_os("FERROSCRIPT_UNITS").is_none_or(|value| value != "0")
}

/// Compile the harness, test and drain as one unit, with the same phase
/// markers as the whole-module path. Any failure means "compile it whole".
/// Must run on a compiler thread.
fn compile_unit(request: &Request, source: &str) -> Option<crate::Artifact> {
    if !units_enabled() {
        return None;
    }
    // import() in a script resolves against the test file.
    let referrer = (!request.path.is_empty())
        .then(|| serde_json::to_string(&request.path).map(|path| format!("__es.module_set_referrer({path});")))
        .transpose()
        .ok()?;
    let mut scripts = vec![request.harness.as_str()];
    scripts.extend(referrer.as_deref());
    let test = scripts.len();
    scripts.extend([source, "__fsDrain();"]);
    crate::units::runtime(crate::units::Variant::Test262, compile_options())
        .and_then(|runtime| {
            runtime.compile(&scripts, |translator, index| {
                mark_phase(translator, if index < test { 1 } else { 2 }, index == test)
            })
        })
        .inspect_err(crate::units::report)
        .ok()
}

/// A module test: the harness runs as a script; the next script loads and
/// links the test module and its fixtures (the resolution phase), then the
/// module is evaluated, jobs are drained and a rejected evaluation throws.
/// Modules exist only in separately compiled units.
fn compile_module(request: &Request) -> Result<std::result::Result<crate::Artifact, Outcome>> {
    let mut interner = Interner::default();
    if let Err(error) = Parser::new(Source::from_bytes(request.source.as_str()))
        .parse_module(&Scope::default(), &mut interner)
    {
        let mut result = Outcome::new("parse", "throw");
        result.error_type = Some("SyntaxError".into());
        result.diagnostic = Some(error.to_string());
        return Ok(Err(result));
    }
    if let Err(error) = Parser::new(Source::from_bytes(request.harness.as_str()))
        .parse_script(&Scope::default(), &mut Interner::default())
    {
        let mut result = Outcome::new("harness", "throw");
        result.error_type = Some("SyntaxError".into());
        result.diagnostic = Some(error.to_string());
        return Ok(Err(result));
    }
    if !units_enabled() {
        let mut result = Outcome::new("compile", "error");
        result.diagnostic = Some("modules are not supported without units".into());
        return Ok(Err(result));
    }
    let link = format!(
        "__es.module_link_entry({}, {});",
        serde_json::to_string(&request.path)?,
        serde_json::to_string(&request.source)?
    );
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let runtime = crate::units::runtime(crate::units::Variant::Test262, compile_options())?;
                let scripts = [
                    request.harness.as_str(),
                    link.as_str(),
                    "__es.module_evaluate_entry();",
                    "__fsDrain();",
                    "__es.module_check();",
                ];
                let artifact = runtime.compile(&scripts, |translator, index| {
                    mark_phase(translator, [1, 3, 2, 2, 2][index], index == 1)
                })?;
                Ok(Ok(artifact))
            })?
            .join()
            .unwrap_or_else(|error| std::panic::resume_unwind(error))
    })
}

/// Record the phase at a script's start; after the harness, capture the
/// harness's Test262Error prototype before test code can replace it.
fn mark_phase(translator: &mut jawsm::WasmTranslator, phase: i32, capture: bool) {
    translator
        .function_stack
        .last_mut()
        .unwrap()
        .add_instructions(vec![W::i32_const(phase), W::global_set("$fs_test_phase")]);
    if capture {
        let (name, _) = translator.module.add_data(
            "Test262Error".encode_utf16().flat_map(u16::to_le_bytes).collect(),
        );
        let (prototype, _) = translator
            .module
            .add_data("prototype".encode_utf16().flat_map(u16::to_le_bytes).collect());
        let scope_type = T::r#ref("$Scope");
        translator.function_stack.last_mut().unwrap().add_instructions(vec![
            W::global_get("$global_scope"), W::ref_cast(scope_type.clone()),
            W::i32_const(name as i32), W::call("$get_variable_for_typeof"),
            W::ref_test(T::r#ref("$Function")),
            W::r#if(
                vec![
                    W::global_get("$global_scope"), W::ref_cast(scope_type),
                    W::i32_const(name as i32), W::call("$get_variable_for_typeof"),
                    W::i32_const(prototype as i32), W::call("$get_property_value"),
                    W::global_set("$fs_test_test262_error_prototype"),
                ],
                Some(vec![W::ref_null_any(), W::global_set("$fs_test_test262_error_prototype")]),
            ),
        ]);
    }
}

/// The conformance runtime's Wasm, built on a compiler thread.
fn runtime_wasm() -> Result<(Vec<u8>, String)> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let runtime =
                    crate::units::runtime(crate::units::Variant::Test262, compile_options())?;
                Ok((runtime.wasm.clone(), runtime.manifest.id.clone()))
            })?
            .join()
            .unwrap_or_else(|error| std::panic::resume_unwind(error))
    })
}

/// Compile the runtime a unit links against, with the unit's engine.
fn runtime_module(engine: &wasmtime::Engine, id: &str) -> Result<wasmtime::Module> {
    crate::units::runtime_module(engine, crate::units::Variant::Test262, compile_options(), id, || {
        Ok(runtime_wasm()?.0)
    })
}

/// Run a batch as units against one runtime, each case in its own store.
/// `None` means some case did not compile as a unit; the caller then uses
/// the whole-module batch.
pub fn execute_units(requests: &[Request]) -> Result<Option<Vec<Outcome>>> {
    anyhow::ensure!((1..=32).contains(&requests.len()), "batch must contain 1 to 32 cases");
    if !units_enabled() {
        return Ok(None);
    }
    let compiled = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || -> Option<(Vec<u8>, String, Vec<Vec<u8>>)> {
                let runtime = crate::units::runtime(
                    crate::units::Variant::Test262,
                    compile_options(),
                )
                .ok()?;
                let mut units = Vec::new();
                for request in requests {
                    let source = if request.strict && !request.raw {
                        format!("\"use strict\";\n{}", request.source)
                    } else {
                        request.source.clone()
                    };
                    units.push(compile_unit(request, &source)?.wasm);
                }
                Some((runtime.wasm.clone(), runtime.manifest.id.clone(), units))
            })
            .map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|error| std::panic::resume_unwind(error))
            })
    })?;
    let Some((runtime, id, units)) = compiled else {
        return Ok(None);
    };
    let (engine, _cache) = engine()?;
    let Ok(runtime) = crate::units::runtime_module(
        &engine,
        crate::units::Variant::Test262,
        compile_options(),
        &id,
        || Ok(runtime),
    ) else {
        return Ok(None);
    };
    let mut modules = Vec::new();
    for unit in units {
        let Ok(module) = wasmtime::Module::new(&engine, unit) else {
            return Ok(None);
        };
        modules.push(module);
    }
    modules
        .iter()
        .map(|module| {
            let outcome = execute_module(&engine, module, Some(&runtime), None)?;
            // Do not retain arbitrarily large output from multiple stores.
            anyhow::ensure!(outcome.stdout.len() <= 128 * 1024, "batch output exceeds limit");
            Ok(outcome)
        })
        .collect::<Result<_>>()
        .map(Some)
}

/// Compile a small group of independent scripts into one module. A failure
/// applies to the batch only; callers must retry its cases individually.
pub fn compile_batch(requests: &[Request]) -> Result<crate::Artifact> {
    anyhow::ensure!(
        !requests.is_empty() && requests.len() <= 32,
        "batch must contain 1 to 32 cases"
    );
    let sources: Vec<String> = requests
        .iter()
        .map(|request| {
            if request.strict && !request.raw {
                format!("\"use strict\";\n{}", request.source)
            } else {
                request.source.clone()
            }
        })
        .collect();
    // A syntax error cannot prevent the rest of the group being measured:
    // the caller falls back to the existing single-case protocol.
    for (request, source) in requests.iter().zip(&sources) {
        for text in [source.as_str(), request.harness.as_str()] {
            Parser::new(Source::from_bytes(text))
                .parse_script(&Scope::default(), &mut Interner::default())
                .map_err(|error| anyhow::anyhow!("batch parse: {error}"))?;
        }
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let mut scripts = vec![
                    include_str!("javascript.js"),
                    crate::ecmascript::SOURCE,
                    include_str!("iterables.js"),
                    include_str!("collections.js"),
                ];
                for (request, source) in requests.iter().zip(&sources) {
                    scripts.extend([request.harness.as_str(), source.as_str(), "__fsDrain();"]);
                }
                let mut translator = crate::backend::start_scripts_with_hook(
                    &scripts,
                    true,
                    true,
                    true,
                    |translator, index| {
                        if index >= 5 && (index - 5) % 3 == 0 {
                            let case = (index - 5) / 3;
                            if case != 0 {
                                translator.exit_function();
                            }
                            let mut entry =
                                tarnik_ast::WatFunction::new(&format!("fs_test_case_{case}"));
                            entry.add_param("$this", &T::Anyref);
                            entry.add_local_exact("$scope", T::r#ref("$Scope"));
                            entry.add_instructions(vec![
                                W::global_get("$global_scope"),
                                W::ref_cast(T::r#ref("$Scope")),
                                W::local_set("$scope"),
                            ]);
                            translator.function_stack.push(entry);
                        }
                        let phase = if index < 5 {
                            0
                        } else if (index - 5) % 3 == 0 {
                            1
                        } else {
                            2
                        };
                        translator
                            .function_stack
                            .last_mut()
                            .unwrap()
                            .add_instructions(vec![
                                W::i32_const(phase),
                                W::global_set("$fs_test_phase"),
                            ]);
                        if index >= 5 && (index - 5) % 3 == 1 {
                            let (name, _) = translator.module.add_data(
                                "Test262Error"
                                    .encode_utf16()
                                    .flat_map(u16::to_le_bytes)
                                    .collect(),
                            );
                            let (prototype, _) = translator.module.add_data(
                                "prototype"
                                    .encode_utf16()
                                    .flat_map(u16::to_le_bytes)
                                    .collect(),
                            );
                            let scope_type = T::r#ref("$Scope");
                            translator
                                .function_stack
                                .last_mut()
                                .unwrap()
                                .add_instructions(vec![
                                    W::global_get("$global_scope"),
                                    W::ref_cast(scope_type.clone()),
                                    W::i32_const(name as i32),
                                    W::call("$get_variable_for_typeof"),
                                    W::ref_test(T::r#ref("$Function")),
                                    W::r#if(
                                        vec![
                                            W::global_get("$global_scope"),
                                            W::ref_cast(scope_type),
                                            W::i32_const(name as i32),
                                            W::call("$get_variable_for_typeof"),
                                            W::i32_const(prototype as i32),
                                            W::call("$get_property_value"),
                                            W::global_set("$fs_test_test262_error_prototype"),
                                        ],
                                        Some(vec![
                                            W::ref_null_any(),
                                            W::global_set("$fs_test_test262_error_prototype"),
                                        ]),
                                    ),
                                ]);
                        }
                    },
                )?;
                translator.exit_function();
                let init = translator.function_stack.last_mut().unwrap();
                for case in 0..requests.len() {
                    init.add_instructions(vec![
                        W::global_get("$fs_test_case"),
                        W::i32_const(case as i32),
                        W::I32Eq,
                        W::r#if(
                            vec![
                                W::global_get("$global_this"),
                                W::call(format!("$fs_test_case_{case}")),
                            ],
                            None,
                        ),
                    ]);
                }
                translator.module.globals.insert(
                    "$fs_test_case".into(),
                    Global {
                        name: "$fs_test_case".into(),
                        ty: T::I32,
                        mutable: true,
                        init: vec![W::i32_const(0)],
                    },
                );
                translator
                    .module
                    .add_export("ferroscript.test.case", "global", "$fs_test_case");
                crate::javascript::install(&mut translator)?;
                crate::ecmascript::install(&mut translator, false)?;
                instrument(&mut translator.module)?;
                crate::backend::finish_javascript(translator, compile_options())
            })?
            .join()
            .unwrap_or_else(|error| std::panic::resume_unwind(error))
    })
}

/// `Function.builtin` flags of the [[IsHTMLDDA]] object: bit 29 (set only
/// together with the length bit on ordinary functions, so unique here) | 8 (no
/// lazy `prototype`) | 2 (nonconstructible) | 1 (built-in receiver handling).
const HTML_DDA_BUILTIN: i32 = (1 << 29) | 8 | 2 | 1;

/// Annex B.3.6 asks hosts for an object with an [[IsHTMLDDA]] internal slot;
/// Test262 reaches it as `$262.IsHTMLDDA`. It is a nonconstructible built-in
/// function marked by its exact `builtin` flags. The three operations that
/// treat such an object specially (typeof, ToBoolean and loose equality) get a
/// check prepended in this test instrumentation only, so the shipping runtime
/// and every ordinary program keep their code and cost unchanged.
///
/// The object is bound to the const global `__fs_test262_html_dda`, which the
/// bootstrap reads and exposes; ordinary programs have no way to make or name
/// such an object.
fn install_html_dda(module: &mut tarnik_ast::WatModule) -> Result<()> {
    use tarnik_ast::Nullable;
    let utf16 = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    // Called with no arguments or with "" it returns null; any other call
    // returns undefined, which the specification leaves to the host.
    crate::ecmascript::raw(
        module,
        "fs_test_html_dda_call",
        &[
            ("$scope", T::Ref("$Scope".into(), Nullable::False)),
            ("$this", T::Anyref),
            ("$arguments", T::Ref("$JSArgs".into(), Nullable::False)),
            ("$meta", T::Anyref),
        ],
        Some(T::Anyref),
        &[("$first", T::Anyref)],
        "local.get $arguments array.len i32.eqz if i32.const 2 ref.i31 return end \
         local.get $arguments i32.const 0 array.get $JSArgs local.set $first \
         local.get $first ref.test (ref $StaticString) if \
           local.get $first ref.cast (ref $StaticString) struct.get $StaticString $length i32.eqz \
           if i32.const 2 ref.i31 return end end \
         local.get $first ref.test (ref $String) if \
           local.get $first ref.cast (ref $String) struct.get $String $length i32.eqz \
           if i32.const 2 ref.i31 return end end \
         ref.null any",
    );
    crate::ecmascript::raw(
        module,
        "fs_test_is_html_dda",
        &[("$value", T::Anyref)],
        Some(T::I32),
        &[],
        &format!(
            "local.get $value ref.test (ref $Function) if \
               local.get $value ref.cast (ref $Function) struct.get $Function $builtin \
               i32.const {HTML_DDA_BUILTIN} i32.eq return end \
             i32.const 0"
        ),
    );
    // Prepended checks. A null result of typeof is the string "undefined"; JS
    // null is the private immediate 2.
    let (undefined, _) = module.add_data(utf16("undefined"));
    let prepend = |module: &mut tarnik_ast::WatModule, name: &str, body: String| -> Result<()> {
        module
            .get_function_mut(name)
            .with_context(|| format!("{name} runtime function"))?
            .prepend_instructions(vec![W::Identifier(crate::allocator::flat_body(&body))]);
        Ok(())
    };
    prepend(
        module,
        "type_of",
        format!(
            "local.get $arg call $fs_test_is_html_dda if \
               i32.const {undefined} i32.const 9 call $new_static_string return end"
        ),
    )?;
    prepend(
        module,
        "cast_ref_to_i32_bool",
        "local.get $arg call $fs_test_is_html_dda if i32.const 0 return end".into(),
    )?;
    prepend(
        module,
        "loose_equal",
        "local.get $arg1 call $fs_test_is_html_dda if \
           local.get $arg2 call $is_null_or_undefined if i32.const 1 ref.i31 return end end \
         local.get $arg2 call $fs_test_is_html_dda if \
           local.get $arg1 call $is_null_or_undefined if i32.const 1 ref.i31 return end end"
            .into(),
    )?;
    let (name, _) = module.add_data(utf16("__fs_test262_html_dda"));
    // Structured instructions (not raw text) let the function-table pass see the
    // code reference passed to $new_function.
    let scope = || T::Ref("$Scope".into(), Nullable::False);
    let mut install = WatFunction::new("fs_test_html_dda_install");
    install.add_local_exact("$function", T::Ref("$Function".into(), Nullable::True));
    install.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope()),
        W::ref_func("$fs_test_html_dda_call"),
        W::ref_null_any(),
        W::call("$new_function"),
        W::local_set("$function"),
        W::local_get("$function"),
        W::i32_const(HTML_DDA_BUILTIN),
        W::struct_set("$Function", "$builtin"),
        W::global_get("$global_scope"),
        W::ref_cast(scope()),
        W::i32_const(name as i32),
        W::local_get("$function"),
        W::i32_const(1),
        W::call("$declare_variable"),
    ]);
    module.add_function(install);
    module
        .get_function_mut("install_globals")
        .context("global initializer")?
        .add_instruction(W::call("$fs_test_html_dda_install"));
    Ok(())
}

pub(crate) fn instrument(module: &mut tarnik_ast::WatModule) -> Result<()> {
    for name in ["fs_test_phase", "fs_test_exception"] {
        module.globals.insert(
            format!("${name}"),
            Global {
                name: format!("${name}"),
                ty: T::I32,
                mutable: true,
                init: vec![W::i32_const(0)],
            },
        );
        module.add_export(
            format!("ferroscript.test.{name}"),
            "global",
            format!("${name}"),
        );
    }
    for name in ["$fs_test_test262_error_prototype", "$fs_test_thrown"] {
        module.globals.insert(
            name.into(),
            Global {
                name: name.into(),
                ty: T::Anyref,
                mutable: true,
                init: vec![W::ref_null_any()],
            },
        );
    }
    let mut cases = String::new();
    // Capture intrinsic prototype identity before the harness/test can replace
    // globals or mutate Error.name. Unknown thrown values remain unclassified.
    for (index, name) in [
        "error",
        "type_error",
        "reference_error",
        "range_error",
        "syntax_error",
        "eval_error",
        "uri_error",
    ]
    .iter()
    .enumerate()
    {
        let global = format!("$fs_test_{name}");
        module.globals.insert(
            global.clone(),
            Global {
                name: global.clone(),
                ty: T::Anyref,
                mutable: true,
                init: vec![W::ref_null_any()],
            },
        );
        let local = if *name == "syntax_error" {
            None
        } else {
            Some(format!("${name}_prototype"))
        };
        let capture = if let Some(local) = local {
            vec![W::local_get(local)]
        } else {
            let (key, _) = module.add_data(
                "prototype"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            );
            vec![
                W::local_get("$syntax_error_constructor"),
                W::i32_const(key as i32),
                W::call("$get_property_value"),
            ]
        };
        let init = module
            .get_function_mut("install_globals")
            .context("global initializer")?;
        init.add_instructions(capture);
        init.add_instruction(W::global_set(&global));
        cases.push_str(&format!("local.get $error ref.cast (ref $Object) struct.get $Object $own_prototype ref.cast (ref null eq) global.get {global} ref.cast (ref null eq) ref.eq if i32.const {} return end\n", index + 1));
    }
    cases.push_str("global.get $fs_test_test262_error_prototype ref.test (ref $Object) if local.get $error ref.cast (ref $Object) struct.get $Object $own_prototype ref.cast (ref null eq) global.get $fs_test_test262_error_prototype ref.cast (ref null eq) ref.eq if i32.const 8 return end end\n");
    crate::ecmascript::raw(
        module,
        "fs_test_error_kind",
        &[("$error", T::Anyref)],
        Some(T::I32),
        &[],
        &format!("local.get $error ref.test (ref $Object) if {cases} end i32.const -1"),
    );
    install_html_dda(module)?;
    crate::realms::instrument_test262(module)?;
    crate::test262_agents::instrument(module)?;
    // Print a thrown object's message after any guest output, as the ordinary
    // script entry does; execute_module moves it out of stdout.
    let utf16 = |text: &str| text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let (marker, _) = module.add_data(utf16(ERROR_MARKER));
    let (message, _) = module.add_data(utf16("message"));
    crate::ecmascript::raw(
        module,
        "fs_test_report_error",
        &[("$error", T::Anyref)],
        None,
        &[],
        &format!(
            "local.get $error ref.test (ref $Object) if \
             i32.const {marker} i32.const {} call $new_static_string \
             local.get $error i32.const {message} call $get_property_value \
             call $create_arguments_2 call $log end",
            ERROR_MARKER.len()
        ),
    );
    let outer = module
        .get_function_mut("outer_init")
        .context("script entry")?;
    let mut found = false;
    for instruction in outer.body.borrow_mut().iter_mut() {
        if let W::Try { catches, .. } = instruction {
            for (tag, body) in catches {
                if tag == "$JSException" {
                    *body.borrow_mut() = vec![
                        W::global_set("$fs_test_thrown"),
                        W::global_get("$fs_test_thrown"),
                        W::call("$fs_test_error_kind"),
                        W::global_set("$fs_test_exception"),
                        // Best effort and after classification: reading the
                        // message can run guest getters, which may throw.
                        W::r#try(
                            vec![
                                W::global_get("$fs_test_thrown"),
                                W::call("$fs_test_report_error"),
                            ],
                            vec![],
                            Some(vec![]),
                        ),
                        W::ref_null_any(),
                        W::global_set("$fs_test_thrown"),
                        W::i32_const(1),
                        W::r#return(),
                    ];
                    found = true;
                }
            }
        }
    }
    anyhow::ensure!(found, "script exception boundary missing");
    Ok(())
}

#[cfg(all(feature = "test262-cache", target_os = "linux"))]
type Cache = Option<std::sync::Arc<crate::test262_cache::DiskCache>>;
#[cfg(not(all(feature = "test262-cache", target_os = "linux")))]
type Cache = ();

fn engine() -> Result<(wasmtime::Engine, Cache)> {
    let mut config = crate::runtime_config();
    config.gc_heap_initial_size(2 * 1024 * 1024);
    // Test262 executes short, independent scripts. Module-wide inlining retains
    // compiler IR for every function and can greatly increase peak memory.
    config.compiler_inlining(wasmtime::Inlining::No);
    // The runner already executes cases in parallel processes.
    config.parallel_compilation(false);
    #[cfg(all(feature = "test262-cache", target_os = "linux"))]
    let cache = crate::test262_cache::configure(&mut config);
    #[cfg(not(all(feature = "test262-cache", target_os = "linux")))]
    let cache = ();
    let engine = wasmtime::Engine::new(&config).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    Ok((engine, cache))
}

pub fn execute(wasm: &[u8]) -> Result<Outcome> {
    use wasmtime::Module;
    let (engine, cache) = engine()?;
    // Backend output can be syntactically valid Wasm but fail validation or
    // native compilation. Preserve that distinction in the protocol instead
    // of exiting without an outcome and hiding the compiler failure as an
    // adapter failure.
    let module = match Module::new(&engine, wasm) {
        Ok(module) => module,
        Err(error) => {
            let mut outcome = Outcome::new("compile", "error");
            outcome.diagnostic = Some(format!("{error:#}"));
            return Ok(outcome);
        }
    };
    let runtime = match crate::units::runtime_id(&module) {
        Some(id) => match runtime_module(&engine, &id) {
            Ok(runtime) => Some(runtime),
            Err(error) => {
                let mut outcome = Outcome::new("compile", "error");
                outcome.diagnostic = Some(format!("{error:#}"));
                return Ok(outcome);
            }
        },
        None => None,
    };
    let outcome = execute_module(&engine, &module, runtime.as_ref(), None)?;
    #[cfg(all(feature = "test262-cache", target_os = "linux"))]
    if let Some(cache) = cache {
        eprintln!(
            "test262-cache hits={} misses={} inserts={} collisions={} oversize={} corrupt={} bytes={}",
            cache.hits(),
            cache.misses(),
            cache.inserts(),
            cache.collisions(),
            cache.oversize(),
            cache.corrupt(),
            cache.bytes_written()
        );
    }
    Ok(outcome)
}

#[derive(Debug)]
struct BatchModuleCompilation;

impl std::fmt::Display for BatchModuleCompilation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("batch Wasm validation or compilation failed")
    }
}

impl std::error::Error for BatchModuleCompilation {}

/// Distinguish Wasm validation/compilation failures from execution failures.
pub fn is_batch_module_compilation_error(error: &anyhow::Error) -> bool {
    error.downcast_ref::<BatchModuleCompilation>().is_some()
}

/// The caller must impose a process deadline and retry cases independently if
/// the batch fails or times out. Every case gets a fresh store and instance.
pub fn execute_batch(wasm: &[u8], count: usize) -> Result<Vec<Outcome>> {
    anyhow::ensure!((1..=32).contains(&count), "batch must contain 1 to 32 cases");
    let mut config = crate::runtime_config();
    config.gc_heap_initial_size(2 * 1024 * 1024);
    config.compiler_inlining(wasmtime::Inlining::No);
    config.parallel_compilation(false);
    #[cfg(all(feature = "test262-cache", target_os = "linux"))]
    let _cache = crate::test262_cache::configure(&mut config);
    let engine = wasmtime::Engine::new(&config).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    let module = wasmtime::Module::new(&engine, wasm)
        .map_err(|error| anyhow::anyhow!("{error:#}"))
        .context(BatchModuleCompilation)?;
    (0..count)
        .map(|case| {
            let outcome = execute_module(&engine, &module, None, Some(case))?;
            // Do not retain arbitrarily large output from multiple stores.
            // The runner retries independently to apply its normal limit.
            anyhow::ensure!(outcome.stdout.len() <= 128 * 1024, "batch output exceeds limit");
            Ok(outcome)
        })
        .collect()
}

fn execute_module(
    engine: &wasmtime::Engine,
    module: &wasmtime::Module,
    runtime: Option<&wasmtime::Module>,
    case: Option<usize>,
) -> Result<Outcome> {
    use wasmtime::Store;
    let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
    let mut store = Store::new(engine, crate::host::Host::default());
    let linker = crate::host::linker(&engine).map_err(convert)?;
    let instance = match runtime {
        Some(runtime) => {
            let (runtime, unit) =
                crate::units::instantiate(&mut store, &linker, runtime, module).map_err(convert)?;
            crate::shared_memory::enable(&mut store, &runtime)?;
            crate::dynamic::enable(
                &mut store,
                runtime,
                crate::units::Variant::Test262,
                compile_options(),
            )?;
            unit
        }
        None => {
            let instance = linker.instantiate(&mut store, module).map_err(convert)?;
            crate::shared_memory::enable(&mut store, &instance)?;
            instance
        }
    };
    if let Some(case) = case {
        instance
            .get_global(&mut store, "ferroscript.test.case")
            .context("batch selector required")?
            .set(&mut store, wasmtime::Val::I32(case.try_into()?))
            .map_err(convert)?;
    }
    let run = instance
        .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
        .map_err(convert)?;
    let call = run.call(&mut store, ());
    // Agents of this case (docs/atomics.md) end with it.
    crate::test262_agents::finish(&mut store);
    let mut integer = |name| -> Result<i32> {
        Ok(instance
            .get_global(&mut store, name)
            .context("conformance artifact required")?
            .get(&mut store)
            .i32()
            .context("invalid conformance global")?)
    };
    let phase = match integer("ferroscript.test.fs_test_phase")? {
        0 => "initialization",
        1 => "harness",
        3 => "resolution",
        _ => "runtime",
    };
    let kind = integer("ferroscript.test.fs_test_exception")?;
    let mut outcome = Outcome::new(
        phase,
        if kind != 0 {
            "throw"
        } else if call.is_err() {
            "trap"
        } else {
            "pass"
        },
    );
    if kind > 0 {
        outcome.error_type = Some(
            [
                "Error",
                "TypeError",
                "ReferenceError",
                "RangeError",
                "SyntaxError",
                "EvalError",
                "URIError",
                "Test262Error",
            ][kind as usize - 1]
                .into(),
        );
    }
    if let Err(error) = call {
        outcome.diagnostic = Some(error.to_string());
    }
    let mut stdout = String::from_utf8_lossy(&store.data().stdout).into_owned();
    if kind != 0 {
        if let Some(start) = stdout.rfind(ERROR_MARKER) {
            let reported = &stdout[start + ERROR_MARKER.len()..];
            let reported = reported.strip_prefix(' ').unwrap_or(reported);
            let reported = reported.strip_suffix('\n').unwrap_or(reported);
            outcome.message = Some(reported.chars().take(MESSAGE_LIMIT).collect());
            stdout.truncate(start);
        }
    }
    outcome.stdout = stdout;
    Ok(outcome)
}
