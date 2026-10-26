use anyhow::{Context, Result, ensure};

fn main() -> Result<()> {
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
