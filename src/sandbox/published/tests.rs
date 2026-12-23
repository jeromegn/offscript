use super::*;
use serde_json::{Value, json};
use std::sync::{Mutex, OnceLock};

// Keep a single copy of the runtime. Serialize these cases so overlapping
// test workers cannot occupy another test's dynamic compiler slot.
fn with_runtime(test: impl FnOnce(&Runtime) -> anyhow::Result<()> + Send) -> anyhow::Result<()> {
    static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
    crate::with_guest_stack(|| {
        let runtime = RUNTIME.get_or_init(|| Mutex::new(Runtime::new().unwrap()));
        let guard = runtime.lock().unwrap_or_else(|e| e.into_inner());
        test(&guard)
    })
}

fn publish(runtime: &Runtime, source: &str) -> anyhow::Result<Program> {
    let key = PublicationKey::generate()?;
    let bytes = runtime.publish(source, &key)?;
    runtime.load(&bytes, &key)
}

#[test]
fn checked_typescript_round_trip_and_independent_loads() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let key = PublicationKey::generate()?;
        assert!(
            runtime
                .publish_typescript("const invalid: number = 'text';", &key)
                .is_err()
        );
        let bytes = runtime.publish_typescript(
            r#"
                let index = 0;
                function post(row: {title: string}) {
                    console.log(row.title);
                    return {title: row.title.trim(), index: ++index};
                }
            "#,
            &key,
        )?;
        let first = runtime.load(&bytes, &key)?;
        let second = runtime.load(&bytes, &key)?;
        drop(bytes);
        let mut a = first.sandbox().build()?;
        let mut b = second.sandbox().build()?;
        drop((first, second));
        let row = json!({"title": " 星🌌 "});
        assert_eq!(a.call("post", &row)?, json!({"title":"星🌌", "index":1}));
        assert_eq!(a.output(), " 星🌌 \n".as_bytes());
        assert!(b.output().is_empty());
        assert_eq!(a.call("post", &row)?["index"], 2);
        assert_eq!(b.call("post", &row)?["index"], 1);
        Ok(())
    })
}

#[test]
fn loads_require_an_intact_publication_from_the_trusted_key() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let key = PublicationKey::generate()?;
        let other = PublicationKey::generate()?;
        let mut bytes = runtime.publish("function answer() { return 42; }", &key)?;
        assert!(runtime.load(&bytes, &other).is_err());
        assert!(runtime.load(&[], &key).is_err());
        assert!(runtime.load(&bytes[..bytes.len() - 1], &key).is_err());
        for at in [0, bytes.len() / 2, bytes.len() - 1] {
            bytes[at] ^= 1;
            assert!(runtime.load(&bytes, &key).is_err(), "changed byte {at}");
            bytes[at] ^= 1;
        }
        bytes.push(0);
        assert!(runtime.load(&bytes, &key).is_err());
        bytes.pop();
        let mut sandbox = runtime.load(&bytes, &key)?.sandbox().build()?;
        assert_eq!(sandbox.call("answer", &Value::Null)?, 42);
        Ok(())
    })
}

#[test]
fn dynamic_code_permission_belongs_to_each_instance() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
                function direct(code) { return eval(code); }
                function indirect(code) { return (0, eval)(code); }
                function make(code) { return new Function(code)(); }
            "#,
        )?;
        let mut allowed = program.sandbox().allow_eval(true).build()?;
        for (entry, source) in [
            ("direct", "6 * 7"),
            ("indirect", "6 * 7"),
            ("make", "return 6 * 7"),
        ] {
            // A successful call must never transfer its permission to a
            // sibling running exactly the same published code and input.
            assert_eq!(allowed.call(entry, &json!(source))?, 42);
            let mut denied = program.sandbox().build()?;
            assert!(denied.call(entry, &json!(source)).is_err(), "{entry}");
        }
        Ok(())
    })
}

#[test]
fn direct_eval_reads_and_updates_the_current_native_frame() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
                function apply(row) {
                    let total = row.start;
                    const delta = row.delta;
                    const result = eval(row.source);
                    return [result, total];
                }
            "#,
        )?;
        let mut sandbox = program.sandbox().allow_eval(true).build()?;
        let mut row = json!({"start": 18, "delta": 3, "source": "total += delta; total * 2"});
        assert_eq!(sandbox.call("apply", &row)?, json!([42, 21]));
        row["start"] = json!(8);
        row["delta"] = json!(-1);
        assert_eq!(sandbox.call("apply", &row)?, json!([14, 7]));
        Ok(())
    })
}

#[test]
fn indirect_eval_and_function_constructors_use_the_private_global_scope() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
                globalThis.factor = 6;
                function set(code) { return (0, eval)(code); }
                function read(code) {
                    const factor = 2;
                    return [eval(code), (0, eval)(code), new Function("return " + code)()];
                }
            "#,
        )?;
        let mut a = program.sandbox().allow_eval(true).build()?;
        let mut b = program.sandbox().allow_eval(true).build()?;
        let expr = json!("factor * 7");
        assert_eq!(a.call("read", &expr)?, json!([14, 42, 42]));
        assert_eq!(a.call("set", &json!("globalThis.factor = 9"))?, 9);
        assert_eq!(a.call("read", &expr)?, json!([14, 63, 63]));
        assert_eq!(b.call("read", &expr)?, json!([14, 42, 42]));
        Ok(())
    })
}

#[test]
fn generated_functions_and_captured_locals_survive_later_calls() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
                let next, combine;
                function install(code) {
                    let state = 0;
                    next = eval(code);
                    return next(1);
                }
                function configure(body) {
                    combine = new Function("a", "b", body);
                    return combine(3, 4);
                }
                function advance(n) { return combine(next(n), 2); }
            "#,
        )?;
        let mut sandbox = program.sandbox().allow_eval(true).build()?;
        let closure = json!("(function advance(n) { state += n; return state; })");
        assert_eq!(sandbox.call("install", &closure)?, 1);
        assert_eq!(sandbox.call("configure", &json!("return a * b;"))?, 12);
        assert_eq!(sandbox.call("advance", &json!(20))?, 42);
        assert_eq!(sandbox.call("advance", &json!(1))?, 44);
        Ok(())
    })
}

#[test]
fn dynamic_syntax_errors_are_catchable_and_do_not_poison_later_calls() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
                function evaluate(input) {
                    try {
                        if (input.make) return new Function(input.code)();
                        return eval(input.code);
                    } catch (error) {
                        if (error instanceof SyntaxError) return "syntax";
                        throw error;
                    }
                }
            "#,
        )?;
        let mut sandbox = program.sandbox().allow_eval(true).build()?;
        for (make, code) in [(false, "const x = ;"), (true, "return )")] {
            let invalid = json!({"make":make, "code":code});
            assert_eq!(sandbox.call("evaluate", &invalid)?, "syntax");
            assert!(!sandbox.is_retired());
        }
        assert_eq!(sandbox.call("evaluate", &json!({"code":"40 + 2"}))?, 42);
        Ok(())
    })
}

#[test]
fn dynamic_policy_applies_during_initialization_without_granting_host_apis() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
                const inspect = new Function(
                    "return [typeof process, typeof require, typeof Deno, typeof Bun]"
                );
                function globals() { return inspect(); }
            "#,
        )?;
        assert!(program.sandbox().build().is_err());
        let mut sandbox = program.sandbox().allow_eval(true).build()?;
        assert_eq!(
            sandbox.call("globals", &Value::Null)?,
            json!(["undefined", "undefined", "undefined", "undefined"])
        );
        Ok(())
    })
}

#[test]
fn compilation_counts_reset_per_turn_and_expire_with_the_store() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
            function apply(code) { return eval(code); }
            function both(pair) { return [eval(pair[0]), eval(pair[1])]; }
        "#,
        )?;
        let build = || {
            program
                .sandbox()
                .allow_eval(true)
                .eval_limits(EvalLimits {
                    per_turn: 1,
                    per_sandbox: 2,
                    ..Default::default()
                })
                .build()
        };
        let mut first = build()?;
        assert_eq!(first.call("apply", &json!("21 * 2"))?, 42);
        // A linked entry is reusable even when the compilation budget is spent.
        assert_eq!(first.call("apply", &json!("40 + 2"))?, 42);
        assert_eq!(first.call("apply", &json!("21 * 2"))?, 42);
        let err = first.call("apply", &json!("1")).unwrap_err();
        assert_eq!(
            err.downcast_ref::<LimitError>(),
            Some(&LimitError::EvalCompilations),
            "{err:#}"
        );
        assert!(first.is_retired());

        let mut second = build()?;
        let err = second.call("both", &json!(["1", "2"])).unwrap_err();
        assert_eq!(
            err.downcast_ref::<LimitError>(),
            Some(&LimitError::EvalCompilations),
            "{err:#}"
        );
        assert!(second.is_retired());
        Ok(())
    })
}

#[test]
fn generated_code_is_metered_during_compilation_and_execution() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(runtime, "function apply(code) { return eval(code); }")?;
        for expected in [
            LimitError::Source,
            LimitError::Fuel,
            LimitError::CompilerMemory,
            LimitError::EvalBytes,
            LimitError::Bytecode,
        ] {
            let mut limits = EvalLimits::default();
            match expected {
                LimitError::Source => limits.compiler.source_bytes = 2,
                LimitError::Fuel => limits.compiler.fuel = 1,
                LimitError::CompilerMemory => limits.compiler.memory_bytes = 1024,
                LimitError::EvalBytes => limits.total_bytes = 1,
                LimitError::Bytecode => limits.compiler.bytecode_bytes = 1,
                _ => unreachable!(),
            }
            let mut sandbox = program
                .sandbox()
                .allow_eval(true)
                .eval_limits(limits)
                .build()?;
            let err = sandbox.call("apply", &json!("6 * 7")).unwrap_err();
            assert_eq!(err.downcast_ref::<LimitError>(), Some(&expected), "{err:#}");
            assert!(sandbox.is_retired());
        }
        let mut sandbox = program.sandbox().allow_eval(true).build()?;
        let err = sandbox.call("apply", &json!("for (;;) {}")).unwrap_err();
        assert_eq!(
            err.downcast_ref::<LimitError>(),
            Some(&LimitError::Fuel),
            "{err:#}"
        );
        assert!(sandbox.is_retired());
        let mut fresh = program.sandbox().allow_eval(true).build()?;
        assert_eq!(fresh.call("apply", &json!("6 * 7"))?, 42);
        Ok(())
    })
}

#[test]
fn serving_without_an_eval_compiler_cannot_fall_back_to_native_compilation() -> anyhow::Result<()> {
    with_runtime(|publisher| {
        let key = PublicationKey::generate()?;
        // Even if the publisher has already warmed eval, the image omits it.
        publisher.prepare_eval()?;
        let image = publisher.precompile(&key)?;
        let package =
            publisher.publish_typescript("function scale(x: number) { return x * 2; }", &key)?;
        let server = Server::from_precompiled_with_capacity(
            &image,
            &key,
            Capacity {
                programs: 1,
                ..Default::default()
            },
        )?;
        drop(image);
        assert!(server.0.code.names.is_empty());
        let program = server.load(&package, &key)?;
        let error = program.sandbox().allow_eval(true).build().err().unwrap();
        assert!(
            error
                .to_string()
                .contains("does not include the eval compiler")
        );
        let mut store = program.sandbox().build()?;
        drop(program);
        assert_eq!(store.call("scale", &json!(21))?, 42);
        let full = server.clone().load(&package, &key).err().unwrap();
        assert_eq!(
            full.downcast_ref::<LimitError>(),
            Some(&LimitError::Programs)
        );
        drop(store);
        server.load(&package, &key)?;
        assert!(!server.0.core.engine.offscript_compiler_initialized());
        Ok(())
    })
}

#[test]
fn publication_survives_process_restart() -> anyhow::Result<()> {
    use anyhow::Context;
    use rand::{RngCore, rngs::OsRng};
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    const CHILD: &str = "OFFSCRIPT_TEST_PUBLISH_CHILD";
    if std::env::var_os(CHILD).is_some() {
        // The publisher only compiles this fixed test fixture. It never
        // deserializes anything from the parent.
        let mut secret = [0u8; 32];
        std::io::stdin().read_exact(&mut secret)?;
        // SAFETY: a fresh, private test key passed via the parent's pipe.
        let key = unsafe { PublicationKey::from_trusted_bytes(secret) };
        return with_runtime(|runtime| {
            let bytes = runtime.publish(
                "function answer(input) { const x = 41; return eval(input); }",
                &key,
            )?;
            let image = runtime.precompile_with_eval(&key)?;
            let mut out = std::io::stdout().lock();
            out.write_all(b"OFFSCRIPT-PACKAGE\0")?;
            out.write_all(&(bytes.len() as u64).to_le_bytes())?;
            out.write_all(&(image.len() as u64).to_le_bytes())?;
            out.write_all(&bytes)?;
            out.write_all(&image)?;
            Ok(())
        });
    }
    let mut secret = [0u8; 32];
    OsRng.try_fill_bytes(&mut secret)?;
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "sandbox::published::tests::publication_survives_process_restart",
        ])
        .env(CHILD, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(&secret)?;
    let output = child.wait_with_output()?;
    assert!(output.status.success(), "publisher failed");
    // Locate the binary package between the test harness's progress lines.
    let marker = b"OFFSCRIPT-PACKAGE\0";
    let head = output
        .stdout
        .windows(marker.len())
        .position(|w| w == marker)
        .context("publisher did not return a package")?
        + marker.len();
    let at = head + 16;
    let end = at + u64::from_le_bytes(output.stdout[head..head + 8].try_into()?) as usize;
    let image_end = end + u64::from_le_bytes(output.stdout[head + 8..at].try_into()?) as usize;
    // SAFETY: the secret was only shared with this executable via stdin.
    let key = unsafe { PublicationKey::from_trusted_bytes(secret) };
    crate::with_guest_stack(move || {
        let server = Server::from_precompiled(&output.stdout[end..image_end], &key)?;
        let program = server.load(&output.stdout[at..end], &key)?;
        drop(output);
        let input = json!("x + 1");
        assert!(program.sandbox().build()?.call("answer", &input).is_err());
        let mut sandbox = program
            .sandbox()
            .allow_eval(true)
            .eval_limits(EvalLimits {
                per_sandbox: 1,
                ..Default::default()
            })
            .build()?;
        assert_eq!(sandbox.call("answer", &input)?, 42);
        assert_eq!(sandbox.call("answer", &input)?, 42);
        let err = sandbox.call("answer", &json!("x + 2")).unwrap_err();
        assert_eq!(
            err.downcast_ref::<LimitError>(),
            Some(&LimitError::EvalCompilations)
        );
        assert!(!server.0.core.engine.offscript_compiler_initialized());
        Ok(())
    })
}

#[test]
fn contextual_eval_and_constructor_source() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
            function run(code) { let x = 13; return [eval(code), x]; }
            function method(code) {
                return { x: 41, read() { return eval(code); } }.read();
            }
            function show(body) { return new Function("x", body).toString(); }
        "#,
        )?;
        let mut sandbox = program.sandbox().allow_eval(true).build()?;
        for (source, expected) in [
            ("let a = x + 1; a * 3", json!(42)),
            ("'ok'", json!("ok")),
            ("'use strict'; var x = 2; x", json!(2)),
            ("new.target === undefined", json!(true)),
        ] {
            assert_eq!(
                sandbox.call("run", &json!(source))?,
                json!([expected, 13]),
                "{source}"
            );
        }
        assert_eq!(sandbox.call("method", &json!("this.x + 1"))?, 42);
        assert_eq!(
            sandbox.call("show", &json!("return x"))?,
            "function anonymous(x\n) {\nreturn x\n}"
        );
        Ok(())
    })
}

#[test]
fn cache_hits_run_under_the_current_scope_without_a_compiler_slot() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
            function read(row) { const x = row.x; return eval(row.code); }
        "#,
        )?;
        let mut a = program.sandbox().allow_eval(true).build()?;
        let mut b = program.sandbox().allow_eval(true).build()?;
        let mut input = json!({"x":41, "code":"eval('x + 1')"});
        assert_eq!(a.call("read", &input)?, 42);
        let slots = (0..Capacity::default().compilers)
            .map(|_| runtime.0.core.compilers.take())
            .collect::<anyhow::Result<Vec<_>>>()?;
        input["x"] = json!(9);
        assert_eq!(a.call("read", &input)?, 10);
        let error = b.call("read", &input).unwrap_err();
        assert_eq!(
            error.downcast_ref::<LimitError>(),
            Some(&LimitError::Compilers),
            "{error:#}"
        );
        assert!(b.is_retired());
        drop(slots);
        let mut c = program.sandbox().allow_eval(true).build()?;
        assert_eq!(c.call("read", &input)?, 10);
        Ok(())
    })
}

#[test]
fn dynamically_created_functions_stay_interpreted_when_hot() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
            const plus = new Function("x", "return x + 1");
            function apply(n) {
                let sum = 0;
                for (let i = 0; i < n; i++) sum = plus(sum);
                return sum;
            }
            function describe() {
                return [typeof WebAssembly, typeof fetch, typeof process];
            }
        "#,
        )?;
        let mut sandbox = program
            .sandbox()
            .allow_eval(true)
            .eval_limits(EvalLimits {
                per_sandbox: 1,
                ..Default::default()
            })
            .build()?;
        for _ in 0..3 {
            assert_eq!(sandbox.call("apply", &json!(2000))?, 2000);
        }
        assert_eq!(
            sandbox.call("describe", &Value::Null)?,
            json!(["undefined", "undefined", "undefined"])
        );
        Ok(())
    })
}

#[test]
fn declaration_environments_across_nested_eval_and_catch() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        for (name, source) in [
            (
                "nested",
                include_str!("../../../tests/js/nested-eval-variable-scope.js"),
            ),
            (
                "catch",
                include_str!("../../../tests/js/tier0-catch-direct-eval-declarations.js"),
            ),
        ] {
            publish(runtime, source)?
                .sandbox()
                .allow_eval(true)
                .build()
                .with_context(|| format!("{name} environment"))?;
        }
        Ok(())
    })
}

#[test]
fn var_initialization_and_hoisting_choose_distinct_environments() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
            function check() {
                try { throw 7; } catch (x) {
                    eval("var x = 12");
                    if (x !== 12) throw Error("initializer");
                    eval("function x() {}");
                    if (x !== 12) throw Error("declaration");
                }
                return typeof x;
            }
        "#,
        )?;
        let mut sandbox = program.sandbox().allow_eval(true).build()?;
        assert_eq!(sandbox.call("check", &Value::Null)?, "function");
        Ok(())
    })
}

#[test]
fn parallel_eval_stores_do_not_share_bindings_or_call_budgets() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
            let total = 0;
            function add(row) { const n = row.n; return eval(row.source); }
        "#,
        )?;
        std::thread::scope(|scope| -> anyhow::Result<()> {
            let mut handles = Vec::new();
            for n in [1, 3] {
                let program = program.clone();
                handles.push(crate::guest_thread_builder().spawn_scoped(
                    scope,
                    move || -> anyhow::Result<()> {
                        let mut store = program.sandbox().allow_eval(true).build()?;
                        let input = json!({"n":n,"source":"total += n"});
                        for round in 1..=100 {
                            assert_eq!(store.call("add", &input)?, round * n);
                        }
                        Ok(())
                    },
                )?);
            }
            for handle in handles {
                handle.join().unwrap()?;
            }
            Ok(())
        })
    })
}

#[test]
fn invalid_assignment_calls_only_evaluate_the_target() -> anyhow::Result<()> {
    with_runtime(|runtime| {
        let program = publish(
            runtime,
            r#"
            function check(code) {
                let calls = 0;
                function target() { calls++; }
                try { eval(code); }
                catch (error) { return [error.name, calls]; }
                return null;
            }
        "#,
        )?;
        let mut sandbox = program.sandbox().allow_eval(true).build()?;
        for source in [
            "target() = (calls += 10)",
            "++target()",
            "for (target() of [1]) {}",
        ] {
            assert_eq!(
                sandbox.call("check", &json!(source))?,
                json!(["ReferenceError", 1]),
                "{source}"
            );
        }
        Ok(())
    })
}
