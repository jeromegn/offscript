use super::*;
use serde_json::{Value, json};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

// Keep one copy of both Wasm modules. Parallel tests can use their own stores
// after compilation without competing for the runtime's compiler slots.
fn with_compiler(f: impl FnOnce(&Runtime) -> anyhow::Result<Program>) -> anyhow::Result<Program> {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    static COMPILER: Mutex<()> = Mutex::new(());
    let runtime = RUNTIME.get_or_init(|| Runtime::new().unwrap());
    let _guard = COMPILER.lock().unwrap();
    f(runtime)
}

fn compile(js: &str) -> anyhow::Result<Program> {
    with_compiler(|runtime| runtime.compile(js))
}

fn expect_limit<T>(result: anyhow::Result<T>, expected: LimitError) {
    let error = result.err().expect("expected a resource limit");
    assert_eq!(
        error.downcast_ref::<LimitError>(),
        Some(&expected),
        "{error:#}"
    );
}

#[test]
fn types_and_globals_are_private() -> anyhow::Result<()> {
    let program = with_compiler(|runtime| {
        runtime.compile_typescript(
            r#"
        type Cart = { items: string[] };
        let total = 0;
        function add(cart: Cart) {
            console.log(cart.items[0]);
            total += cart.items.length;
            return { total, items: cart.items };
        }
        function count() { return total; }
        "#,
        )
    })?;
    // A previous check must not leave declarations visible to the next one.
    let invalid = with_compiler(|runtime| {
        runtime.compile_typescript("function size(cart: Cart) { return cart.items.length; }")
    });
    let diagnostic = invalid.err().expect("Cart should be out of scope");
    assert!(format!("{diagnostic:#}").contains("Cart"), "{diagnostic:#}");

    let mut a = program.sandbox().build()?;
    let mut b = program.sandbox().build()?;
    drop(program);
    let input = json!({"items": ["星🌌", "tea"]});
    assert_eq!(
        a.call("add", &input)?,
        json!({"total": 2, "items": ["星🌌", "tea"]})
    );
    assert_eq!(a.output(), "星🌌\n".as_bytes());
    assert_eq!(b.call("count", &Value::Null)?, 0);
    assert!(b.output().is_empty());
    assert_eq!(a.call("count", &Value::Null)?, 2);
    assert!(a.output().is_empty());
    Ok(())
}

#[test]
fn compiler_limits_leave_the_next_compilation_usable() -> anyhow::Result<()> {
    let source = "function answer() { return 42; } // 星";
    let limits = CompileLimits::default();
    for (cap, expected) in [
        (
            CompileLimits {
                source_bytes: source.len() - 1,
                ..limits
            },
            LimitError::Source,
        ),
        (
            CompileLimits {
                memory_bytes: 65536,
                ..limits
            },
            LimitError::CompilerMemory,
        ),
        (
            CompileLimits {
                bytecode_bytes: 1,
                ..limits
            },
            LimitError::Bytecode,
        ),
        (
            CompileLimits {
                host_bytes: 1,
                ..limits
            },
            LimitError::HostWork,
        ),
    ] {
        expect_limit(
            with_compiler(|r| r.compile_with_limits(source, &cap)),
            expected,
        );
    }
    let bad = "const count: number = 'one';";
    let terse = CompileLimits {
        diagnostic_bytes: 1,
        ..limits
    };
    expect_limit(
        with_compiler(|r| r.compile_typescript_with_limits(bad, &terse)),
        LimitError::Diagnostics,
    );
    let low = CompileLimits { fuel: 1, ..limits };
    let ts = "function answer(): number { return 42; }";
    expect_limit(
        with_compiler(|r| r.compile_typescript_with_limits(ts, &low)),
        LimitError::Fuel,
    );
    let program = with_compiler(|r| r.compile_typescript(ts))?;
    assert_eq!(program.sandbox().build()?.call("answer", &Value::Null)?, 42);
    Ok(())
}

#[test]
fn guest_errors_are_recoverable() -> anyhow::Result<()> {
    let mut s = compile(
        r#"
        function fail() { throw new Error("guest failure"); }
        function pending() { return Promise.resolve(1); }
        function echo(value) { return value; }
        "#,
    )?
    .sandbox()
    .build()?;
    for name in ["fail", "pending", "missing"] {
        assert!(s.call(name, &Value::Null).is_err());
        assert!(!s.is_retired());
    }
    for v in [
        Value::Null,
        json!(false),
        json!({"a": [1.5, "\0", "\n", "🌊"]}),
    ] {
        assert_eq!(s.call("echo", &v)?, v);
    }
    Ok(())
}

#[test]
fn message_units_and_console_bytes_are_independent() -> anyhow::Result<()> {
    let p = compile(
        r#"
        let calls = 0;
        function echo(x) { ++calls; console.log("hello"); return x; }
        function count() { return calls; }
        function large() { return "x".repeat(16); }
        "#,
    )?;
    let mut s = p
        .sandbox()
        .limits(ExecutionLimits {
            message_units: 16,
            console_bytes: 3,
            ..Default::default()
        })
        .build()?;
    // Seven surrogate pairs and two JSON quotes fit exactly.
    let fits = json!("🌌".repeat(7));
    for _ in 0..2 {
        assert_eq!(s.call("echo", &fits)?, fits);
        assert_eq!(s.output(), b"hel");
    }
    expect_limit(s.call("echo", &json!("🌌".repeat(8))), LimitError::Message);
    assert_eq!(s.call("count", &Value::Null)?, 2);
    assert!(s.output().is_empty());
    expect_limit(s.call("large", &Value::Null), LimitError::Message);
    Ok(())
}

#[test]
fn initial_reservations_and_weak_handles_obey_store_limits() -> anyhow::Result<()> {
    let program = compile("function read(x) { return new WeakRef(x).deref() === x; }")?;
    let limits = ExecutionLimits::default();
    for (cap, expected) in [
        (
            ExecutionLimits {
                memory_bytes: 1,
                ..limits
            },
            LimitError::Memory,
        ),
        (
            ExecutionLimits {
                total_memory_bytes: 1,
                ..limits
            },
            LimitError::Memory,
        ),
        (
            ExecutionLimits {
                table_elements: 1,
                ..limits
            },
            LimitError::Table,
        ),
    ] {
        expect_limit(program.sandbox().limits(cap).build(), expected);
    }
    let mut bounded = program
        .sandbox()
        .limits(ExecutionLimits {
            weak_records: 0,
            ..limits
        })
        .build()?;
    expect_limit(bounded.call("read", &json!({})), LimitError::WeakRecords);
    assert_eq!(program.sandbox().build()?.call("read", &json!({}))?, true);
    Ok(())
}

#[test]
fn turn_budgets_apply_to_calls_and_queued_jobs() -> anyhow::Result<()> {
    let program = compile(
        r#"
        function depth(n) { return n > 0 ? 1 + depth(n - 1) : 0; }
        function jobs(n) {
            for (let i = 0; i < n; ++i) Promise.resolve(i).then(x => x);
            return n;
        }
        function log(n) { const s = "x".repeat(n); console.log(s); console.log(s); return n; }
        "#,
    )?;
    let mut normal = program.sandbox().build()?;
    assert_eq!(normal.call("depth", &json!(40))?, 40);
    assert_eq!(normal.call("jobs", &json!(8))?, 8);
    assert_eq!(normal.call("log", &json!(600))?, 600);

    let mut small = program
        .sandbox()
        .limits(ExecutionLimits {
            call_depth: 16,
            microtasks: 2,
            ..Default::default()
        })
        .build()?;
    assert!(small.call("depth", &json!(40)).is_err());
    assert_eq!(small.call("depth", &json!(2))?, 2);
    assert!(small.call("jobs", &json!(8)).is_err());

    // Truncation only bounds retained output. Each write counts in full.
    let mut bounded = program
        .sandbox()
        .limits(ExecutionLimits {
            host_bytes: 1024,
            console_bytes: 3,
            ..Default::default()
        })
        .build()?;
    assert_eq!(bounded.call("log", &json!(100))?, 100);
    expect_limit(bounded.call("log", &json!(600)), LimitError::HostWork);
    Ok(())
}

#[test]
fn hot_functions_run_without_ambient_hosts() -> anyhow::Result<()> {
    let mut s = compile(
        r#"
        function inc(x) { return x + 1; }
        function run(n) {
            let x = 0;
            for (let i = 0; i < n; ++i) x = inc(x);
            return [x, typeof process, typeof require, typeof Deno, typeof Bun];
        }
        "#,
    )?
    .sandbox()
    .build()?;
    assert_eq!(
        s.call("run", &json!(2048))?,
        json!([2048, "undefined", "undefined", "undefined", "undefined"])
    );
    Ok(())
}

#[test]
fn dynamic_compilers_and_timers_are_unavailable() {
    for body in [
        "return eval('6 * 7');",
        "return (new Function('return 42'))();",
        "new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0])); return true;",
        "setTimeout(() => {}, 1); return true;",
    ] {
        // Unsupported features can be rejected by the frontend or the host.
        let result = compile(&format!("function run() {{ {body} }}"))
            .and_then(|p| p.sandbox().build())
            .and_then(|mut s| s.call("run", &Value::Null));
        let error = result.expect_err(body);
        assert!(
            error.downcast_ref::<LimitError>().is_none(),
            "{body}: {error:#}"
        );
    }
}

#[test]
fn fuel_exhaustion_retires_only_the_busy_store() -> anyhow::Result<()> {
    let program =
        compile("let n = 0; function count() { return ++n; } function spin() { while (true) {} }")?;
    let mut busy = program
        .sandbox()
        .limits(ExecutionLimits {
            fuel: 10_000_000,
            timeout: Duration::from_secs(10),
            ..Default::default()
        })
        .build()?;
    let mut sibling = program.sandbox().build()?;
    assert_eq!(busy.call("count", &Value::Null)?, 1);
    assert_eq!(sibling.call("count", &Value::Null)?, 1);
    expect_limit(busy.call("spin", &Value::Null), LimitError::Fuel);
    assert!(busy.is_retired());
    assert!(busy.call("count", &Value::Null).is_err());
    assert_eq!(sibling.call("count", &Value::Null)?, 2);
    assert_eq!(program.sandbox().build()?.call("count", &Value::Null)?, 1);
    Ok(())
}

#[test]
fn initialization_is_subject_to_the_deadline() -> anyhow::Result<()> {
    let program = compile("while (true) {}")?;
    let limits = ExecutionLimits {
        // Leave a finite backstop even if deadline handling regresses.
        fuel: 5_000_000_000,
        timeout: Duration::from_millis(100),
        ..Default::default()
    };
    expect_limit(
        program.sandbox().limits(limits).build(),
        LimitError::Timeout,
    );
    Ok(())
}

#[test]
fn runtime_clones_share_limits_and_failed_work_releases_slots() -> anyhow::Result<()> {
    let runtime = Runtime::with_capacity(Capacity {
        compilers: 1,
        programs: 1,
        sandboxes: 1,
        turns: 1,
    })?;
    let other = runtime.clone();
    let compiler = runtime.0.compilers.take()?;
    expect_limit(other.compile(""), LimitError::Compilers);
    drop(compiler);
    assert!(other.compile("function (").is_err());
    let source = "let n = 0; function count() { return ++n; } function spin() { for (;;) {} }";
    let first = runtime.compile(source)?;
    let program = first.clone();
    drop(first);
    expect_limit(other.compile(""), LimitError::Programs);
    let turn = runtime.0.turns.take()?;
    expect_limit(program.sandbox().build(), LimitError::Turns);
    drop(turn);
    expect_limit(
        program
            .sandbox()
            .limits(ExecutionLimits {
                fuel: 1,
                ..Default::default()
            })
            .build(),
        LimitError::Fuel,
    );
    let mut sandbox = program.sandbox().build()?;
    expect_limit(program.sandbox().build(), LimitError::Sandboxes);
    let turn = other.0.turns.take()?;
    expect_limit(sandbox.call("count", &Value::Null), LimitError::Turns);
    drop(turn);
    assert_eq!(sandbox.call("count", &Value::Null)?, 1);
    assert!(sandbox.fuel_consumed().unwrap() > 0);
    assert!(sandbox.host_bytes() > 0);
    assert!(sandbox.memory_bytes() >= super::MIN_HEAP);
    expect_limit(sandbox.call("spin", &Value::Null), LimitError::Fuel);
    assert!(sandbox.is_retired());
    assert_eq!(sandbox.memory_bytes(), 0);
    let mut replacement = program.sandbox().build()?;
    drop(program);
    let _next = other.compile(source)?;
    assert_eq!(replacement.call("count", &Value::Null)?, 1);
    Ok(())
}

#[test]
fn different_stores_can_run_on_different_threads() -> anyhow::Result<()> {
    let program = compile("let n = 0; function add(x) { return n += x; }")?;
    std::thread::scope(|scope| -> anyhow::Result<()> {
        let mut joins = Vec::new();
        for amount in [1, 3, 5, 7] {
            let program = program.clone();
            joins.push(crate::guest_thread_builder().spawn_scoped(
                scope,
                move || -> anyhow::Result<()> {
                    let mut store = program.sandbox().build()?;
                    for n in 1..=100 {
                        assert_eq!(store.call("add", &json!(amount))?, n * amount);
                    }
                    Ok(())
                },
            )?);
        }
        for join in joins {
            join.join().unwrap()?;
        }
        Ok(())
    })
}

#[test]
fn recursion_limits_apply_before_host_stack_exhaustion() -> anyhow::Result<()> {
    let mut sandbox = compile(
        r#"
        function recurse() { return recurse() + 1; }
        function check() {
            try { recurse(); } catch (e) { return e instanceof RangeError; }
            return false;
        }
        function ok() { return 42; }
    "#,
    )?
    .sandbox()
    .build()?;
    assert_eq!(sandbox.call("check", &Value::Null)?, true);
    let deep = (0..128).fold(Value::Null, |v, _| Value::Array(vec![v]));
    expect_limit(sandbox.call("ok", &deep), LimitError::Message);
    assert_eq!(sandbox.call("ok", &Value::Null)?, 42);
    Ok(())
}
