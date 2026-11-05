//! Compile-only global eval. Context creation, file I/O and bytecode disposal
//! stay outside the acknowledged perf window. No script is executed.
#[path = "../../counters.rs"]
mod counters;
use rquickjs_sys as qjs;
use std::{ffi::CString, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source_path = std::env::args().nth(1).ok_or("source.js required")?;
    let source = CString::new(std::fs::read(&source_path)?)?;
    let filename = CString::new(source_path)?;
    let mut counters = counters::Counters::open()?;
    // SAFETY: the runtime, context, input and compiled value are owned by this
    // thread and remain live until the corresponding QuickJS release call.
    unsafe {
        let runtime = qjs::JS_NewRuntime();
        assert!(!runtime.is_null());
        let context = qjs::JS_NewContext(runtime);
        assert!(!context.is_null());
        counters.set(true)?;
        let start = Instant::now();
        let compiled = qjs::JS_Eval(context, source.as_ptr(), source.as_bytes().len() as _, filename.as_ptr(),
            (qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY) as i32);
        let elapsed = start.elapsed().as_secs_f64();
        counters.set(false)?;
        let failed = qjs::JS_IsException(compiled);
        qjs::JS_FreeValue(context, compiled);
        if failed { qjs::JS_FreeValue(context, qjs::JS_GetException(context)); }
        qjs::JS_FreeContext(context);
        qjs::JS_FreeRuntime(runtime);
        if failed { return Err("QuickJS compile-only eval failed".into()); }
        println!("{{\"seconds\":{elapsed},\"compile_only\":true}}");
    }
    Ok(())
}
