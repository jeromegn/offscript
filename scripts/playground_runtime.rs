//! Emit the shared Wasm GC interpreter for the browser playground.
use anyhow::{Context, Result};
use offscript::JavascriptOptions;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).peekable();
    let sandbox = args.next_if(|arg| arg == "--sandbox").is_some();
    let output = args.next().context("expected a destination Wasm file")?;
    let project = args.next();
    offscript::set_wat_text(false);
    offscript::target::on_compiler_thread("playground-runtime", |_| {
        let options = JavascriptOptions {
            web_fetch: Some(false),
            web_crypto: false,
            web_compression: Some(false),
            web_assembly: Some(false),
            web_blob: Some(false),
            web_form_data: Some(false),
            web_headers: Some(false),
            web_url_pattern: false,
            web_streams: false,
            web_url: false,
            web_messaging: Some(false),
            web_performance: Some(false),
            web_timers: Some(false),
            ..Default::default()
        };
        if sandbox {
            std::fs::write(
                output,
                offscript::units::standalone::sandbox_interpreter(options)?,
            )?;
            return Ok(());
        }
        std::fs::write(output, offscript::units::standalone::interpreter(options)?)?;
        if let Some(path) = project {
            // Projects use the real Web API objects for scripts and virtual HTTP calls.
            // No outbound fetch handler or host network is linked.
            let options = JavascriptOptions {
                web_fetch: Some(true),
                web_headers: Some(true),
                web_blob: Some(true),
                web_form_data: Some(true),
                web_streams: true,
                web_url: true,
                web_url_pattern: true,
                web_crypto: true,
                web_timers: Some(true),
                web_compression: Some(true),
                ..options
            };
            std::fs::write(
                path,
                offscript::units::standalone::project_interpreter(options)?,
            )?;
        }
        Ok(())
    })
}
