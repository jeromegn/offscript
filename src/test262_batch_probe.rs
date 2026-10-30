//! A generated-code feasibility probe for batching Test262 cases in one module.
//! Each selected case still runs in its own freshly instantiated Store.

use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};

#[test]
fn batch_rejects_empty_or_oversized_requests() {
    let requests: Vec<_> = (0..33)
        .map(|_| super::Request {
            source: String::new(),
            harness: String::new(),
            strict: false,
            raw: false,
            ..Default::default()
        })
        .collect();
    assert!(super::compile_batch(&[]).is_err());
    assert!(super::compile_batch(&requests).is_err());
    assert!(super::execute_batch(&[], 0).is_err());
    assert!(super::execute_batch(&[], 33).is_err());
    let invalid_module = super::execute_batch(b"invalid wasm", 1).unwrap_err();
    assert!(super::is_batch_module_compilation_error(&invalid_module));
}

#[test]
fn preflight_matches_single_case_parse_and_unsupported_results() {
    // Units lower regular expression literals, direct eval, import() and
    // with statements; super() in an arrow of a constructor whose class
    // has fields is still unsupported.
    const UNSUPPORTED: &str = "class A extends Object { x = 1; constructor() { (() => super())(); } }";
    let nested = format!("function f() {{ {UNSUPPORTED} }}");
    let mut requests: Vec<_> = [
        ("", "let = ;"),
        ("let = ;", "let x = 1;"),
        ("", nested.as_str()),
        ("", UNSUPPORTED),
        (UNSUPPORTED, "eval('1');"),
        (UNSUPPORTED, "let = ;"),
        ("", "let x = 1;"),
    ]
    .into_iter()
    .map(|(harness, source)| super::Request {
        source: source.into(),
        harness: harness.into(),
        strict: false,
        raw: false,
        ..Default::default()
    })
    .collect();
    // A SyntaxError when "use strict" is prepended; raw, sloppy code that
    // does not lower.
    for raw in [false, true] {
        requests.push(super::Request {
            source: format!("with ({{}}) {{}} {UNSUPPORTED}"),
            harness: String::new(),
            strict: true,
            raw,
            ..Default::default()
        });
    }
    let outcomes = super::preflight_batch(&requests).unwrap();
    for (index, (request, actual)) in requests.iter().zip(&outcomes).enumerate() {
        if index == 6 {
            assert_eq!(
                (actual.phase.as_str(), actual.status.as_str()),
                ("compile", "pass")
            );
            continue;
        }
        let expected = match super::compile(request) {
            Ok(Err(outcome)) => outcome,
            Err(error) => {
                let mut outcome = super::Outcome::new("compile", "error");
                outcome.diagnostic = Some(format!("{error:#}"));
                outcome
            }
            Ok(Ok(_)) => panic!("case {index} unexpectedly compiled"),
        };
        assert_eq!(
            (
                &actual.phase,
                &actual.status,
                &actual.error_type,
                &actual.diagnostic
            ),
            (
                &expected.phase,
                &expected.status,
                &expected.error_type,
                &expected.diagnostic
            ),
            "case {index}"
        );
    }
}

fn case_entry(name: &str) -> WatFunction {
    let mut function = WatFunction::new(name);
    function.add_local_exact("$scope", T::r#ref("$Scope"));
    function.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(T::r#ref("$Scope")),
        W::local_set("$scope"),
    ]);
    function
}

#[test]
#[ignore = "generated-code compilation probe; run explicitly"]
fn generated_cases_share_compilation_but_not_runtime_state() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            // Index zero in the hook is JAWSM's prepend.js. Index five is the
            // first case's harness; index eight is the second one's harness.
            let sources = [
                include_str!("javascript.js"),
                crate::ecmascript::SOURCE,
                include_str!("iterables.js"),
                include_str!("collections.js"),
                "var harnessValue = 1; function selected() { return 1; }",
                "if (harnessValue !== 1 || selected() !== 1) throw new Error('A'); globalThis.marker = 1; print('A');",
                "__fsDrain();",
                "var harnessValue = 2; function selected() { return 2; }",
                "if (harnessValue !== 2 || selected() !== 2 || 'marker' in globalThis) throw new Error('B'); print('B');",
                "__fsDrain();",
            ];
            let started = std::time::Instant::now();
            let mut translator = crate::backend::start_scripts_with_hook(
                &sources,
                true,
                true,
                true,
                |translator, index| {
                    if index == 5 {
                        translator.function_stack.push(case_entry("fs_test_case_0"));
                    } else if index == 8 {
                        translator.exit_function();
                        translator.function_stack.push(case_entry("fs_test_case_1"));
                    }
                },
            )
            .unwrap();
            translator.exit_function();
            crate::javascript::install(&mut translator).unwrap();
            crate::ecmascript::install(&mut translator, false).unwrap();
            for index in 0..2 {
                translator.module.add_export(
                    format!("ferroscript.test.case.{index}"),
                    "func",
                    format!("$fs_test_case_{index}"),
                );
            }
            let artifact = crate::backend::finish_javascript(translator, Default::default()).unwrap();
            let compiler_ms = started.elapsed().as_secs_f64() * 1000.0;
            let engine = wasmtime::Engine::new(&crate::runtime_config()).unwrap();
            let module_started = std::time::Instant::now();
            let module = wasmtime::Module::new(&engine, &artifact.wasm).unwrap();
            let module_ms = module_started.elapsed().as_secs_f64() * 1000.0;
            let wasm_bytes = artifact.wasm.len();
            drop(artifact);
            eprintln!("batch_probe compiler_ms={compiler_ms:.1} module_ms={module_ms:.1} wasm_bytes={wasm_bytes}");
            for (index, expected) in [(0, b"A\n".as_slice()), (1, b"B\n".as_slice())] {
                let mut store = wasmtime::Store::new(&engine, crate::host::Host::default());
                let instance = crate::host::linker(&engine)
                    .unwrap()
                    .instantiate(&mut store, &module)
                    .unwrap();
                let run = instance
                    .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                    .unwrap();
                assert_eq!(run.call(&mut store, ()).unwrap(), 0);
                let case = instance
                    .get_typed_func::<(), ()>(&mut store, &format!("ferroscript.test.case.{index}"))
                    .unwrap();
                case.call(&mut store, ()).unwrap();
                assert_eq!(store.data().stdout, expected);
            }
            drop(module);

            // Keep the comparison in the probe so its cost uses the same
            // compiler, Wasmtime configuration, and two source programs.
            let mut separate_compiler_ms = 0.0;
            let mut separate_module_ms = 0.0;
            let mut separate_wasm_bytes = 0;
            for (harness, source, expected) in [
                (sources[4], sources[5], b"A\n".as_slice()),
                (sources[7], sources[8], b"B\n".as_slice()),
            ] {
                let started = std::time::Instant::now();
                let mut translator = crate::backend::start_scripts(
                    &[sources[0], sources[1], sources[2], sources[3], harness, source, "__fsDrain();"],
                    true,
                    true,
                    true,
                )
                .unwrap();
                crate::javascript::install(&mut translator).unwrap();
                crate::ecmascript::install(&mut translator, false).unwrap();
                let artifact = crate::backend::finish_javascript(translator, Default::default()).unwrap();
                separate_compiler_ms += started.elapsed().as_secs_f64() * 1000.0;
                separate_wasm_bytes += artifact.wasm.len();
                let started = std::time::Instant::now();
                let module = wasmtime::Module::new(&engine, &artifact.wasm).unwrap();
                separate_module_ms += started.elapsed().as_secs_f64() * 1000.0;
                drop(artifact);
                let mut store = wasmtime::Store::new(&engine, crate::host::Host::default());
                let instance = crate::host::linker(&engine)
                    .unwrap()
                    .instantiate(&mut store, &module)
                    .unwrap();
                let run = instance
                    .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                    .unwrap();
                assert_eq!(run.call(&mut store, ()).unwrap(), 0);
                assert_eq!(store.data().stdout, expected);
            }
            eprintln!(
                "separate_probe compiler_ms={separate_compiler_ms:.1} module_ms={separate_module_ms:.1} wasm_bytes={separate_wasm_bytes}"
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
#[ignore = "generated-code compilation probe; run explicitly"]
fn structured_batch_matches_individual_outcomes() {
    let mut requests: Vec<super::Request> = [
        ("", "globalThis.marker = 1; print('first');"),
        (
            "",
            "if ('marker' in globalThis) throw new Error('leak'); print('second');",
        ),
        ("throw new TypeError('harness');", "print('unreachable');"),
        ("", "throw new RangeError('runtime');"),
        ("function Test262Error() {}", "throw new Test262Error();"),
        ("", "if (this !== globalThis) throw new Error('top-level this');"),
        ("", "if ((() => this)() !== globalThis) throw new Error('arrow this');"),
        ("", "class C { static f = () => this; } if (C.f() !== C) throw new Error('static arrow this');"),
    ]
    .into_iter()
    .map(|(harness, source)| super::Request {
        source: source.into(),
        harness: harness.into(),
        strict: false,
        raw: false,
        ..Default::default()
    })
    .collect();
    requests[5].strict = true;
    requests[6].strict = true;
    let artifact = super::compile_batch(&requests).unwrap();
    let outcomes = super::execute_batch(&artifact.wasm, requests.len()).unwrap();
    for (index, (request, actual)) in requests.iter().zip(outcomes.iter()).enumerate() {
        let single = super::compile(request).unwrap().unwrap();
        let expected = super::execute(&single.wasm).unwrap();
        if index >= 5 {
            assert_eq!(
                expected.status, "pass",
                "individual case {index}: {expected:?}"
            );
        }
        assert_eq!(
            (
                &actual.phase,
                &actual.status,
                &actual.error_type,
                &actual.stdout
            ),
            (
                &expected.phase,
                &expected.status,
                &expected.error_type,
                &expected.stdout
            ),
            "case {index}"
        );
    }
    assert!(
        super::compile_batch(&[super::Request {
            source: "let = ;".into(),
            harness: "".into(),
            strict: false,
            raw: false,
            ..Default::default()
        }])
        .is_err()
    );
    let large = super::Request {
        source: format!(
            "for (var i = 0; i < 1400; i++) print('{}');",
            "x".repeat(100)
        ),
        harness: String::new(),
        strict: false,
        raw: false,
        ..Default::default()
    };
    let artifact = super::compile_batch(&[large]).unwrap();
    assert!(
        super::execute_batch(&artifact.wasm, 1)
            .unwrap_err()
            .to_string()
            .contains("batch output exceeds limit")
    );
}
