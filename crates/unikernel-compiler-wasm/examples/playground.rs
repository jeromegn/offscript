//! Type-check a script and emit Tier 0 data for the browser's interpreter.
#[cfg(target_arch = "wasm32")]
#[path = "../src/platform.rs"]
mod platform;

use offscript::target;
use std::io::{self, Read, Write};

fn main() -> anyhow::Result<()> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    target::on_compiler_thread("playground", |compiler| {
        let mut out = io::stdout().lock();
        offscript::units::standalone::prepare(&input, compiler, &mut out)?;
        out.flush()?;
        Ok(())
    })
}

// _start is a one-shot WASI command. The worker calls this entry for each
// edit, with fresh I/O and a new compiler arena. Only bundled libs survive.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn offscript_check() -> i32 {
    thread_local! {
        static LIBRARIES: offscript::LibraryCache = Default::default();
    }
    match LIBRARIES.with(|libraries| libraries.scope(main)) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("Error: {error:?}");
            1
        }
    }
}
