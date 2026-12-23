use super::*;
use serde_json::json;
use std::sync::OnceLock;
fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| Runtime::new().unwrap())
}

#[test]
fn independent_state_and_checked_typescript() -> Result<()> {
    let runtime = runtime();
    assert!(
        runtime
            .compile_typescript("const invalid: number = 'not a number';")
            .is_err()
    );
    let program = runtime.compile_typescript(
        r#"
        let count = 0;
        function transform(row: {title: string}) {
            console.log(row.title);
            return {title: row.title.trim(), index: ++count};
        }
    "#,
    )?;
    let mut a = program.sandbox().build()?;
    let mut b = program.sandbox().build()?;
    let row = json!({"title":" 星🌌 "});
    for sandbox in [&mut a, &mut b] {
        assert_eq!(
            sandbox.call("transform", &row)?,
            json!({"title":"星🌌","index":1})
        );
        assert_eq!(sandbox.output(), " 星🌌 \n".as_bytes());
    }
    assert_eq!(a.call("transform", &row)?["index"], 2);
    assert_eq!(a.output(), " 星🌌 \n".as_bytes());
    assert_eq!(b.call("transform", &row)?["index"], 2);
    Ok(())
}

#[test]
fn limits_and_recovery() -> Result<()> {
    let program = runtime().compile(
        r#"
        function echo(x){ return x; }
        function reject(){ throw new Error("test exception"); }
        function cycle(){ const o={}; o.self=o; return o; }
        function pending(){ return Promise.resolve(1); }
        function large(){ return 'x'.repeat(16385); }
        function spam(){ console.log('a'.repeat(17000)); return 9; }
    "#,
    )?;
    assert!(program.sandbox().timeout(Duration::ZERO).build().is_err());
    assert!(program.sandbox().gc_heap_limit(1024).build().is_err());
    let mut s = program.sandbox().build()?;
    for name in [
        "reject",
        "pending",
        "missing",
        "cycle",
        "toString",
        "x'); throw 1; ('",
    ] {
        let e = s.call(name, &Value::Null).unwrap_err();
        assert!(e.to_string().contains("plugin:"), "{name}: {e:#}");
    }
    assert!(s.call("echo", &json!("x".repeat(MAX_UNITS))).is_err());
    for v in [
        Value::Null,
        json!(false),
        json!({"x":["\0", "🌊", "\n", "!", "a\\b"]}),
        json!("x".repeat(MAX_UNITS - 2)),
    ] {
        assert_eq!(s.call("echo", &v)?, v);
    }
    assert_eq!(s.call("spam", &Value::Null)?, 9);
    assert_eq!(s.output().len(), 16384);
    assert!(
        s.call("large", &Value::Null)
            .unwrap_err()
            .to_string()
            .contains("output too long")
    );
    Ok(())
}

#[test]
fn builtins_and_eval_policy() -> Result<()> {
    let program = runtime().compile(
        r#"
        function format(n) { return new Intl.NumberFormat("en-US").format(n); }
        function runCode() { return eval("6 * 7"); }
    "#,
    )?;
    // First use of Intl can compile its builtins on a cold debug build.
    // Exercise the dynamic-code policy here. The interrupt test owns timing.
    let timeout = Duration::from_secs(30);
    let mut restricted = program.sandbox().timeout(timeout).build()?;
    assert_eq!(restricted.call("format", &json!(1000))?, "1,000");
    assert!(restricted.call("runCode", &Value::Null).is_err());
    let mut trusted = program
        .sandbox()
        .allow_eval(true)
        .timeout(timeout)
        .build()?;
    assert_eq!(trusted.call("runCode", &Value::Null)?, 42);
    assert!(restricted.call("runCode", &Value::Null).is_err());
    Ok(())
}

#[test]
fn restricted_host() -> Result<()> {
    let mut s = runtime()
        .compile(
            r#"
        function globals(){return [typeof process, typeof require, typeof Deno];}
        function clocks(){console.time("x"); return typeof performance.now();}
        function dynamic(){return (new Function("return 7"))();}
        function wasm(){return new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0]));}
        function timer(){setTimeout(()=>{},1);return 1;}
    "#,
        )?
        .sandbox()
        .build()?;
    assert_eq!(
        s.call("globals", &Value::Null)?,
        json!(["undefined", "undefined", "undefined"])
    );
    assert_eq!(s.call("clocks", &Value::Null)?, "number");
    assert!(s.output().is_empty());
    for name in ["dynamic", "wasm", "timer"] {
        let e = s.call(name, &Value::Null).unwrap_err();
        assert!(!e.to_string().contains("retired"), "{name}: {e:#}");
    }
    Ok(())
}

#[test]
fn interrupts_only_the_busy_store() -> Result<()> {
    let timeout = Duration::from_millis(25);
    let program = runtime().compile("function spin(){while(true){}} function ok(){return 7;}")?;
    let mut busy = program.sandbox().timeout(timeout).build()?;
    let mut healthy = program.sandbox().build()?;
    let handle = crate::guest_thread_builder().spawn(move || {
        let error = busy.call("spin", &Value::Null).unwrap_err();
        assert!(busy.is_retired());
        assert!(error.to_string().contains("interrupt"), "{error:#}");
        assert!(
            busy.call("ok", &Value::Null)
                .unwrap_err()
                .to_string()
                .contains("retired")
        );
    })?;
    for _ in 0..100 {
        assert_eq!(healthy.call("ok", &Value::Null)?, 7);
    }
    handle.join().unwrap();
    assert_eq!(healthy.call("ok", &Value::Null)?, 7);
    let init = runtime()
        .compile("while(true){}")?
        .sandbox()
        .timeout(timeout)
        .build()
        .err()
        .expect("init timed out");
    assert!(init.to_string().contains("interrupt"), "{init:#}");
    Ok(())
}

#[test]
fn bounded_gc_and_temporary_roots() -> Result<()> {
    let program = runtime().compile(
        r#"
        function echo(value) { return value; }
        function grow() {
            const values = [];
            for (let i = 0; i < 50000; i++) values.push({i, list: [i, i+1, i+2]});
            return values.length;
        }
    "#,
    )?;
    let mut small = program
        .sandbox()
        .gc_heap_limit(MIN_HEAP)
        .timeout(Duration::from_secs(2))
        .build()?;
    let row = json!({"value":"x".repeat(512)});
    for _ in 0..4096 {
        assert_eq!(small.call("echo", &row)?, row);
    }
    let err = small.call("grow", &Value::Null).unwrap_err();
    assert!(err.to_string().contains("GC heap out of memory"), "{err:#}");
    let mut other = program
        .sandbox()
        .gc_heap_limit(64 << 20)
        .timeout(Duration::from_secs(2))
        .build()?;
    assert_eq!(other.call("grow", &Value::Null)?, 50000);
    Ok(())
}

#[test]
fn large_strings_use_free_space_across_the_nursery_boundary() -> Result<()> {
    // Each string is slightly larger than 4 MiB with its object header.
    // Exercise heap growth without enabling dynamic compilation.
    let program = runtime().compile(
        r#"
        'x'.repeat(3 << 20);
        const held = [];
        for (let i = 0; i < 3; i++) held.push('y'.repeat(4 << 20));
        console.log(held.length, held[2].length);
        "#,
    )?;
    let s = program
        .sandbox()
        .gc_heap_limit(128 << 20)
        .timeout(Duration::from_secs(10))
        .build()?;
    assert_eq!(s.output(), b"3 4194304\n");
    Ok(())
}

#[test]
fn large_buffer_fallback_reclaims_linear_pages() -> Result<()> {
    // Two of these arrays cannot coexist in either memory. The second
    // allocation falls back to GC and the third needs the first one's pages.
    let program = runtime().compile(
        r#"
        let buffer;
        function replace(n) {
            buffer = new Uint8Array(64 << 20);
            const clean = buffer[0] === 0;
            buffer[0] = n;
            return clean && buffer[0] === n;
        }
        "#,
    )?;
    let mut s = program
        .sandbox()
        .gc_heap_limit(128 << 20)
        .timeout(Duration::from_secs(10))
        .build()?;
    for n in 1..=4 {
        assert_eq!(s.call("replace", &json!(n))?, true);
    }
    Ok(())
}

#[test]
fn reports_denied_growth_on_a_guest_allocation_trap() -> Result<()> {
    let program = runtime()
        .compile("function test(n) { return new RegExp('a|'.repeat(n) + 'z').test('z'); }")?;
    let timeout = Duration::from_secs(10);
    let mut s = program.sandbox().timeout(timeout).build()?;
    // Constrain the regex engine locally to avoid a huge pattern in this test.
    s.instance.as_mut().unwrap().0.data_mut().memory_limit = 4 << 20;
    let err = s.call("test", &json!(20_000)).unwrap_err().to_string();
    assert!(err.contains("denied memory growth"), "{err}");
    assert!(err.contains("4194304 bytes per memory"), "{err}");
    assert!(err.contains("unreachable"), "{err}");
    assert!(s.is_retired());
    let mut other = program.sandbox().timeout(timeout).build()?;
    assert_eq!(other.call("test", &json!(20_000))?, true);
    Ok(())
}

#[test]
fn growth_diagnostics_expire_at_the_next_turn() {
    use wasmtime::{ResourceLimiter, Trap};

    let mut host = Host::new(MIN_HEAP, 0, false);
    let trap = || wasmtime::Error::from(Trap::UnreachableCodeReached);
    let limit = 64 << 20;
    assert_eq!(host.memories(), 8);
    assert!(host.table_growing(0, 100_000, None).unwrap());
    assert!(!host.table_growing(0, 100_001, None).unwrap());
    assert!(!host.table_growing(0, 10, Some(9)).unwrap());
    assert!(host.memory_growing(0, limit, None).unwrap());
    assert!(!host.memory_growing(0, limit, Some(limit / 2)).unwrap());
    assert!(!host.guest_error(trap()).to_string().contains("denied"));
    assert!(!host.memory_growing(0, limit + 65536, None).unwrap());
    assert!(host.guest_error(trap()).to_string().contains("denied"));
    let timeout = host.guest_error(wasmtime::Error::from(Trap::Interrupt));
    assert!(!timeout.to_string().contains("denied"));
    host.begin_turn();
    assert!(!host.guest_error(trap()).to_string().contains("denied"));
}

#[test]
fn console_and_input_limits() -> Result<()> {
    let program = runtime().compile(
        r#"
        console.log("hello");
        function log(input) { console.log(input); return input; }
    "#,
    )?;
    let mut small = program.sandbox().console_limit(3).build()?;
    let mut silent = program.sandbox().console_limit(0).build()?;
    assert_eq!(small.output(), b"hel");
    assert!(silent.output().is_empty());
    let too_large = json!("x".repeat(1 << 20));
    assert!(small.call("log", &too_large).is_err());
    assert!(small.input.0.capacity() < 128 << 10);
    assert!(!small.is_retired());
    for s in [&mut small, &mut silent] {
        assert_eq!(s.call("log", &json!("planet"))?, "planet");
    }
    assert_eq!(small.output(), b"pla");
    assert!(silent.output().is_empty());
    Ok(())
}

#[test]
fn reports_initialization_errors() -> Result<()> {
    let program = runtime().compile("throw new Error('missing config');")?;
    let error = program
        .sandbox()
        .build()
        .err()
        .expect("initialization failed");
    assert!(error.to_string().contains("missing config"), "{error:#}");
    Ok(())
}
