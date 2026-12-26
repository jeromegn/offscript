//! Bootstrap-only shared runtime layout. Count a fixed, local workload on
//! exactly the Wasm being packaged. The distribution compiler then consumes
//! those counts once, without instrumenting anything shipped to the user.
use crate::{
    JavascriptOptions,
    precompiled::{Profile, RuntimeTarget},
    units::{Variant, option_bits},
};
use anyhow::{Context, Result, ensure};
use std::time::{Duration, Instant};
use wasmtime::{Engine, Module, OffscriptTrainer};

mod fetch;
mod node;
mod script;

type Workload = fn(&Module, JavascriptOptions) -> Result<()>;

fn workload(profile: Profile, target: RuntimeTarget) -> Option<Workload> {
    if target.variant != Variant::Script {
        return None;
    }
    let bits = option_bits(target.options);
    let node = JavascriptOptions {
        node_compat: true,
        host_fetch: true,
        ..Default::default()
    };
    match profile {
        Profile::Cli if bits == option_bits(Default::default()) || bits == option_bits(node) => {
            Some(script::exercise)
        }
        Profile::Http if bits == option_bits(crate::http::guest::runtime_options()) => {
            Some(fetch::exercise)
        }
        Profile::Http if bits == option_bits(node) => Some(node::exercise),
        _ => None,
    }
}

/// Build-time only. Capture one runtime at a time, falling back to the
/// ordinary second compilation for larger runtimes and unsupported ISAs.
const RECORDING_BYTES: usize = 64 << 20;

pub(crate) fn train(
    engine: &Engine,
    profile: Profile,
    target: RuntimeTarget,
    wasm: &[u8],
) -> Result<Option<Vec<u8>>> {
    let Some(exercise) = workload(profile, target) else {
        return Ok(None);
    };
    if std::env::var("OFFSCRIPT_PRECOMPILE_LAYOUT").as_deref() == Ok("0") {
        return Ok(None);
    }

    let trainer =
        OffscriptTrainer::for_precompilation(engine).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    let counted = trainer.engine();
    if !counted.offscript_supports_block_counters() {
        eprintln!("Runtime layout training unavailable on this target");
        return Ok(None);
    }
    let (measured, recording) = trainer
        .compile(wasm, RECORDING_BYTES)
        .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    std::thread::scope(|scope| -> Result<()> {
        let worker = crate::host::guest_thread_builder()
            .name("offscript-training".into())
            .spawn_scoped(scope, || exercise(&measured, target.options))?;
        // The HTTP engine uses epoch interruption. Hold its clock still
        // during a successful run so deadlines cannot skew the profile.
        if profile == Profile::Http {
            let start = Instant::now();
            while !worker.is_finished() {
                std::thread::sleep(Duration::from_millis(10));
                if start.elapsed() > Duration::from_secs(600) {
                    counted.increment_epoch();
                }
            }
        }
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("runtime training panicked"))?
    })?;
    let functions = measured
        .offscript_block_counters()
        .context("the shared runtime has no block counters")?
        .functions()
        .filter(|function| function.counts().any(|count| count >= 32))
        .count();
    ensure!(
        functions >= 500,
        "only {functions} functions ran often enough"
    );
    let native = if let Some(recording) = recording {
        recording.precompile_layout(measured)
    } else {
        let mut builder = wasmtime::CodeBuilder::new(engine);
        builder
            .wasm_binary(wasm, None)
            .and_then(|builder| builder.offscript_block_layout(&measured))
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        drop(measured);
        builder.compile_module_serialized()
    }
    .map_err(|e| anyhow::anyhow!("{e:#}"))?;
    eprintln!(
        "Trained {profile:?} {} runtime layout on {functions} hot functions",
        target.describe()
    );
    Ok(Some(native))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_four_release_variants_train() {
        for (spec, cli, http) in [
            ("script", true, false),
            ("script+host_fetch+node_compat", true, true),
            ("http", false, true),
            ("script+host_fetch", false, false),
            ("browser", false, false),
            ("test262", false, false),
        ] {
            let target = RuntimeTarget::parse(spec).unwrap();
            assert_eq!(workload(Profile::Cli, target).is_some(), cli, "{spec}");
            assert_eq!(workload(Profile::Http, target).is_some(), http, "{spec}");
            assert!(workload(Profile::Default, target).is_none());
            assert!(workload(Profile::Browser, target).is_none());
        }
    }
}
