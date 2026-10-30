use anyhow::{Context, Result, ensure};

fn main() -> Result<()> {
    // The guest runs on the thread that calls into it; the main thread's stack
    // is the process limit, so use one with the stack Wasmtime's limit assumes
    // (docs/stack-overflow.md).
    ferroscript::with_guest_stack(run)
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .context("usage: profile module.wasm iterations repeats")?;
    let argument = args
        .next()
        .context("missing iteration count")?
        .parse::<u32>()?;
    let repeats = args
        .next()
        .context("missing repeat count")?
        .parse::<usize>()?;
    ensure!(args.next().is_none(), "unexpected argument");
    ferroscript::profile_workload(&std::fs::read(path)?, f64::from(argument), repeats)
}
