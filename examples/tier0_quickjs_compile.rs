//! QuickJS-NG compile-only reference. Build with --features http-quickjs.
#[path = "../bench/tier0/counters.rs"]
mod counters;
#[cfg(feature = "http-quickjs")]
fn main() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use rquickjs::qjs;
    use std::{ffi::CString, time::Instant};
    let path = std::env::args().nth(1).context("source.js")?;
    let source = std::fs::read(&path)?;
    let bytes = source.len();
    let source = CString::new(source)?;
    let filename = CString::new(path)?;
    let mut counters = counters::Counters::open()?;
    // SAFETY: the context and compiled value are used and freed on this thread;
    // the source has a trailing NUL and remains live throughout JS_Eval.
    unsafe {
        let runtime = qjs::JS_NewRuntime();
        ensure!(!runtime.is_null(), "QuickJS runtime allocation");
        let context = qjs::JS_NewContext(runtime);
        if context.is_null() {
            qjs::JS_FreeRuntime(runtime);
            anyhow::bail!("QuickJS context allocation");
        }
        counters.set(true)?;
        let start = Instant::now();
        let compiled = qjs::JS_Eval(
            context,
            source.as_ptr(),
            bytes as _,
            filename.as_ptr(),
            (qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY) as _,
        );
        let seconds = start.elapsed().as_secs_f64();
        counters.set(false)?;
        let failed = qjs::JS_IsException(compiled);
        qjs::JS_FreeValue(context, compiled);
        qjs::JS_FreeContext(context);
        qjs::JS_FreeRuntime(runtime);
        ensure!(!failed, "QuickJS compile failed");
        println!(
            "{}",
            serde_json::json!({"bytes":bytes,"seconds":seconds,"compile_only":true})
        );
    }
    Ok(())
}
#[cfg(not(feature = "http-quickjs"))]
fn main() {
    eprintln!("build with --features http-quickjs");
    std::process::exit(2);
}
