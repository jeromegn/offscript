use super::*;
pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut out = None;
    let mut bowser = false;
    let mut target = ferroscript::PrecompileTarget::Baseline;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(args.next().context("--out DIR")?)),
            "--config" => {
                bowser = match args.next().as_deref() {
                    Some("cli") => false,
                    Some("bowser") => true,
                    _ => bail!("--config cli|bowser"),
                }
            }
            "--target" => {
                target = match args.next().as_deref() {
                    Some("x86-64-v2") => ferroscript::PrecompileTarget::X86_64V2,
                    Some("x86-64-v3") => ferroscript::PrecompileTarget::X86_64V3,
                    Some("baseline") => ferroscript::PrecompileTarget::Baseline,
                    Some("native") => ferroscript::PrecompileTarget::Native,
                    _ => bail!("--target baseline|x86-64-v2|x86-64-v3|native"),
                }
            }
            _ => bail!("unknown precompile argument {arg}"),
        }
    }
    let out = out.context("precompile requires --out DIR")?;
    ferroscript::set_wat_text(false);
    let mut config = if bowser {
        ferroscript::bowser_runtime_config()
    } else {
        ferroscript::precompiled::cli_runtime_config()
    };
    ferroscript::configure_precompile_target(&mut config, target)?;
    let engine = wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    ferroscript::precompile_runtimes(&engine, &out, &[Default::default()])?;
    println!(
        "Precompiled {} runtime and optional engines into {}",
        if bowser { "Bowser" } else { "CLI" },
        out.display()
    );
    Ok(())
}
