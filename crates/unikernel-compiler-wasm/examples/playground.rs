//! One-shot JS-to-Wasm compiler for the static site. Uses this workspace's
//! wasm32-wasip1 dependency patches, but never builds native machine code.
#[cfg(target_arch = "wasm32")]
#[path = "../src/platform.rs"]
mod platform;

use offscript::target::{self, Scripts};
use std::io::{self, Read, Write};

fn main() -> anyhow::Result<()> {
    let mut source = String::new();
    io::stdin().read_to_string(&mut source)?;
    offscript::set_wat_text(false);
    let program = target::on_compiler_thread("playground", |compiler| {
        let [js, es, iterables, collections] = target::RUNTIME_PRELUDES;
        let scripts = [js, es, iterables, collections, &source, target::DRAIN_JOBS];
        let mut translation = compiler.translate(Scripts::new(&scripts))?;
        translation.install_runtime()?;
        // The browser has no native script registry for Function#toString.
        translation.embed_script_sources(&[&source]);
        translation.finish()
    })?;
    io::stdout().lock().write_all(&program.wasm)?;
    Ok(())
}
