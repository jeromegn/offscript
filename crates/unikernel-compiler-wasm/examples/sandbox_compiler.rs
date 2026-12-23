//! One-shot JS/TS frontend for the Rust sandbox. WASI stdin and stdout
//! are bounded memory buffers. No host paths or environment are available.
#[cfg(target_arch = "wasm32")]
#[path = "../src/platform.rs"]
mod platform;

use std::io::{self, Read, Write};

fn main() -> anyhow::Result<()> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    offscript::target::on_compiler_thread("sandbox", |compiler| {
        let mut out = io::stdout().lock();
        offscript::units::standalone::prepare_sandbox(&input, compiler, &mut out)?;
        out.flush()?;
        Ok(())
    })
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn offscript_check() -> i32 {
    match main() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error:#}");
            1
        }
    }
}
