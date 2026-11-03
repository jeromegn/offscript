//! The Bowser app target (src/browser/app.rs) built as an out-of-tree crate:
//! an example links Ferroscript as a dependency and sees only its public API,
//! so this compiles only while the target uses nothing but
//! `ferroscript::target` and the other public items (docs/custom-targets.md).
//!
//!     scripts/agent-cargo.sh build --example app_target
//!     target/test262/examples/app_target app.ts [app.wasm]
//!
//! It compiles the file (`.js` JavaScript, `.native.ts` the native UI subset,
//! other `.ts` checked TypeScript), prints the module's size and phases, and
//! writes the module if given a second path.
#[allow(dead_code)]
#[path = "../src/browser/app.rs"]
mod app;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: app_target FILE [OUTPUT]");
    let mode = if path.ends_with(".native.ts") {
        app::Mode::Native
    } else if path.ends_with(".ts") {
        app::Mode::Typescript
    } else {
        app::Mode::Javascript
    };
    let source = std::fs::read_to_string(&path)?;
    let compiled = app::compile_app(&source, mode, &std::sync::atomic::AtomicBool::new(false))?;
    println!("{path}: {} bytes of Wasm", compiled.artifact.wasm.len());
    if let Some(output) = args.next() {
        std::fs::write(output, &compiled.artifact.wasm)?;
    }
    for phase in compiled.phases {
        println!("{}{}: {:.2} ms", "  ".repeat(phase.depth), phase.name, phase.duration_ms);
    }
    Ok(())
}
