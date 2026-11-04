//! Replay a numbering record while compiling complete classic scripts as a page.
//! Usage: frontend_layout_probe PARTS.json PREVIOUS.layout|- OUT.wasm OUT.layout
use anyhow::{Context, Result};
fn main() -> Result<()> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    anyhow::ensure!(
        arguments.len() == 4,
        "usage: frontend_layout_probe PARTS.json PREVIOUS.layout|- OUT.wasm OUT.layout"
    );
    ferroscript::with_guest_stack(|| -> Result<()> {
        let paths: Vec<std::path::PathBuf> =
            serde_json::from_slice(&std::fs::read(&arguments[0])?)?;
        let sources = paths
            .iter()
            .map(|path| std::fs::read_to_string(path).with_context(|| path.display().to_string()))
            .collect::<Result<Vec<_>>>()?;
        let sources: Vec<_> = sources.iter().map(String::as_str).collect();
        let previous = if arguments[1] == "-" {
            None
        } else {
            Some(ferroscript::layout::LayoutRecord::decode(&std::fs::read(
                &arguments[1],
            )?)?)
        };
        let runtime =
            ferroscript::units::runtime(ferroscript::units::Variant::Script, Default::default())?;
        let (artifact, record) =
            ferroscript::layout::session(previous, || runtime.compile_page(&sources))?;
        std::fs::write(&arguments[2], artifact.wasm)?;
        std::fs::write(&arguments[3], record.encode()?)?;
        Ok(())
    })
}
