use super::*;
pub(super) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut out = None;
    let mut profile = offscript::Profile::Cli;
    let mut target = offscript::PrecompileTarget::Baseline;
    let mut runtime_specs: Vec<String> = Vec::new();
    let mut host_fetch = false;
    let mut node_compat = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(args.next().context("--out DIR")?)),
            "--config" => {
                let raw = args.next().context("--config default|cli|http|browser")?;
                profile = raw.parse()?;
            }
            "--target" => {
                target = match args.next().as_deref() {
                    Some("x86-64-v2") => offscript::PrecompileTarget::X86_64V2,
                    Some("x86-64-v3") => offscript::PrecompileTarget::X86_64V3,
                    Some("baseline") => offscript::PrecompileTarget::Baseline,
                    Some("native") => offscript::PrecompileTarget::Native,
                    _ => bail!("--target baseline|x86-64-v2|x86-64-v3|native"),
                }
            }
            "--runtime" => {
                runtime_specs.push(
                    args.next()
                        .context("--runtime SPEC[,SPEC...] (e.g. script+host_fetch,script+host_fetch+node_compat)")?,
                );
            }
            "--host-fetch" => host_fetch = true,
            "--node" | "--node-compat" => node_compat = true,
            _ => bail!("unknown precompile argument {arg}"),
        }
    }
    let out = out.context("precompile requires --out DIR")?;
    ensure!(
        runtime_specs.is_empty() || (!host_fetch && !node_compat),
        "pass +host_fetch/+node_compat inside --runtime specs instead of mixing --runtime with --host-fetch/--node"
    );
    let targets = if !runtime_specs.is_empty() {
        offscript::parse_runtime_targets(&runtime_specs.join(","))?
    } else if host_fetch || node_compat {
        let mut options = offscript::JavascriptOptions::default();
        options.host_fetch = host_fetch;
        options.node_compat = node_compat;
        vec![offscript::RuntimeTarget {
            variant: offscript::units::Variant::Script,
            options,
        }]
    } else {
        vec![offscript::RuntimeTarget::default()]
    };
    offscript::set_wat_text(false);
    let mut config = offscript::engine_profile(profile);
    offscript::configure_precompile_target(&mut config, target)?;
    let engine = wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    offscript::precompiled::precompile_profile(&engine, &out, &targets, Some(profile))?;
    let profile_label = match profile {
        offscript::Profile::Default => "default",
        offscript::Profile::Cli => "CLI",
        #[cfg(feature = "http")]
        offscript::Profile::Http => "HTTP",
        offscript::Profile::Browser => "browser",
    };
    let runtime_labels: Vec<String> = targets.iter().map(|t| t.describe()).collect();
    println!(
        "Precompiled {} runtime ({}) and optional engines into {}",
        profile_label,
        runtime_labels.join(", "),
        out.display()
    );
    Ok(())
}
