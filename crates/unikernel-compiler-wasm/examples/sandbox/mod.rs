//! One-shot WASI driver. All streams are bounded memory buffers.
#[cfg(target_arch = "wasm32")]
#[path = "../../src/platform.rs"]
mod platform;

use std::io::{self, Read, Write};

pub fn run(
    prepare: impl FnOnce(&[u8], &mut io::StdoutLock<'_>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    let mut out = io::stdout().lock();
    prepare(&input, &mut out)?;
    out.flush()?;
    Ok(())
}

#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn offscript_check() -> i32 {
    match crate::main() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error:#}");
            1
        }
    }
}
