//! Type-check a script and emit Tier 0 data for the browser's interpreter.
#[cfg(target_arch = "wasm32")]
#[path = "../src/platform.rs"]
mod platform;

use offscript::target;
use std::io::{self, Read};

fn main() -> anyhow::Result<()> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    target::on_compiler_thread("playground", |compiler| {
        offscript::units::standalone::prepare(&input, compiler, io::stdout().lock())
    })
}
