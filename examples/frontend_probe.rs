//! Compile complete classic scripts as one page, without executing Wasmtime.
//! Usage: frontend_probe PARTS.json OUTPUT.wasm (a JSON list of local paths).
use anyhow::{Context, Result};
fn main() -> Result<()> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    anyhow::ensure!(
        arguments.len() == 2,
        "usage: frontend_probe PARTS.json OUTPUT.wasm"
    );
    ferroscript::with_guest_stack(|| -> Result<()> {
        let paths: Vec<std::path::PathBuf> =
            serde_json::from_slice(&std::fs::read(&arguments[0])?)?;
        let sources = paths
            .iter()
            .map(|path| std::fs::read_to_string(path).with_context(|| path.display().to_string()))
            .collect::<Result<Vec<_>>>()?;
        let sources: Vec<_> = sources.iter().map(String::as_str).collect();
        let runtime =
            ferroscript::units::runtime(ferroscript::units::Variant::Script, Default::default())?;
        let _compile = ferroscript::timings::phase("page frontend compile");
        let artifact = runtime.compile_page(&sources)?;
        std::fs::write(&arguments[1], artifact.wasm)?;
        Ok(())
    })
}
