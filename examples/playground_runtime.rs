//! Emit the shared Wasm GC interpreter for the browser playground.
use anyhow::{Context, Result};
use offscript::JavascriptOptions;

fn main() -> Result<()> {
    let output = std::env::args_os()
        .nth(1)
        .context("expected a destination Wasm file")?;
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
        std::fs::write(output, offscript::units::standalone::interpreter(options)?)?;
        Ok(())
    })
}
