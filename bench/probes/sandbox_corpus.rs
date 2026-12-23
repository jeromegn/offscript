//! Exercise the Rust sandbox APIs with the repository's JS programs.
//! Run from the repository root. Optional arguments filter by filename.
//! Use --published for precompiled apps, --tier0 for the restricted host.
//! Override the SDK's eval policy with --allow-eval or --no-eval.
//! This measures host compatibility, including scripts expecting capabilities
//! this host deliberately omits. It does not replace the JS regression suite.
use anyhow::{Context, Result, ensure};
use offscript::sandbox::Runtime;
#[cfg(feature = "sandbox-tier0")]
use offscript::sandbox::published;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

enum Host {
    Native(Runtime),
    #[cfg(feature = "sandbox-tier0")]
    Tier0(offscript::sandbox::restricted::Runtime),
    #[cfg(feature = "sandbox-tier0")]
    Published(
        published::Runtime,
        published::Server,
        published::PublicationKey,
    ),
}

fn check(host: &Host, path: &Path, eval: Option<bool>, default_limits: bool) -> Result<bool> {
    let source = fs::read_to_string(path)?;
    match host {
        Host::Native(runtime) => {
            let program = runtime.compile(&source).context("compile")?;
            let mut builder = program.sandbox();
            if let Some(allow) = eval {
                builder = builder.allow_eval(allow);
            }
            if !default_limits {
                builder = builder
                    .console_limit(512 << 10)
                    .timeout(Duration::from_secs(10))
                    .gc_heap_limit(128 << 20);
            }
            let sandbox = builder.build().context("initialize")?;
            compare(path, sandbox.output())
        }
        #[cfg(feature = "sandbox-tier0")]
        Host::Published(runtime, server, key) => {
            let bytes = runtime.publish(&source, key).context("publish")?;
            let program = server.load(&bytes, key).context("load")?;
            drop(bytes);
            let mut builder = program.sandbox();
            if let Some(allow) = eval {
                builder = builder.allow_eval(allow);
            }
            if !default_limits {
                // Stress fixtures intentionally generate hundreds of distinct
                // sources. Keep finite limits even in the larger profile.
                builder = builder
                    .limits(published::ExecutionLimits {
                        console_bytes: 512 << 10,
                        timeout: Duration::from_secs(10),
                        gc_heap_bytes: 128 << 20,
                        memory_bytes: 128 << 20,
                        total_memory_bytes: 256 << 20,
                        host_bytes: 32 << 20,
                        fuel: 1_000_000_000,
                        ..Default::default()
                    })
                    .eval_limits(published::EvalLimits {
                        per_turn: 512,
                        per_sandbox: 512,
                        total_bytes: 16 << 20,
                        ..Default::default()
                    });
            }
            let sandbox = builder.build().context("initialize")?;
            compare(path, sandbox.output())
        }
        #[cfg(feature = "sandbox-tier0")]
        Host::Tier0(runtime) => {
            let program = runtime.compile(&source).context("compile")?;
            let sandbox = program.sandbox().build().context("initialize")?;
            compare(path, sandbox.output())
        }
    }
}

fn compare(path: &Path, output: &[u8]) -> Result<bool> {
    let expected = path.with_extension("stdout");
    if expected.try_exists()? {
        let expected = fs::read(expected)?;
        if expected != output {
            let offset = expected
                .iter()
                .zip(output)
                .take_while(|(x, y)| x == y)
                .count();
            anyhow::bail!(
                "console differs at byte {offset}, expected {:?}, got {:?}",
                String::from_utf8_lossy(&expected[offset..expected.len().min(offset + 60)]),
                String::from_utf8_lossy(&output[offset..output.len().min(offset + 60)])
            );
        }
        return Ok(true);
    }
    Ok(false)
}

fn main() -> Result<()> {
    offscript::with_guest_stack(|| {
        let mut filters = Vec::new();
        let mut eval = None;
        #[cfg(feature = "sandbox-tier0")]
        let (mut tier0, mut published) = (false, false);
        let mut default_limits = false;
        for arg in std::env::args().skip(1) {
            match arg.as_str() {
                "--allow-eval" | "--no-eval" => {
                    let allow = arg == "--allow-eval";
                    ensure!(
                        eval.is_none_or(|value| value == allow),
                        "choose either --allow-eval or --no-eval"
                    );
                    eval = Some(allow);
                }
                #[cfg(feature = "sandbox-tier0")]
                "--tier0" => tier0 = true,
                #[cfg(feature = "sandbox-tier0")]
                "--published" => published = true,
                "--default-limits" => default_limits = true,
                option if option.starts_with('-') => anyhow::bail!("unknown option {option}"),
                _ => filters.push(arg),
            }
        }
        let mut scripts = Vec::new();
        for file in fs::read_dir("tests/js")? {
            let path = file?.path();
            if path.extension().is_some_and(|ext| ext == "js")
                && (filters.is_empty()
                    || filters.iter().any(|f| path.to_string_lossy().contains(f)))
            {
                scripts.push(path);
            }
        }
        ensure!(!scripts.is_empty(), "no matching scripts");
        scripts.sort();
        #[cfg(feature = "sandbox-tier0")]
        let runtime = if published {
            ensure!(!tier0, "choose one sandbox mode");
            let runtime = published::Runtime::new()?;
            let key = published::PublicationKey::generate()?;
            let image = runtime.precompile(&key)?;
            let server = published::Server::from_precompiled(&image, &key)?;
            Host::Published(runtime, server, key)
        } else if tier0 {
            ensure!(eval != Some(true), "the restricted SDK never enables eval");
            Host::Tier0(offscript::sandbox::restricted::Runtime::new()?)
        } else {
            Host::Native(Runtime::new()?)
        };
        #[cfg(not(feature = "sandbox-tier0"))]
        let runtime = Host::Native(Runtime::new()?);
        let start = Instant::now();
        let mut failures = 0;
        let mut matched = 0;
        for (index, path) in scripts.iter().enumerate() {
            match check(&runtime, path, eval, default_limits) {
                Ok(true) => matched += 1,
                Ok(false) => (),
                Err(e) => {
                    failures += 1;
                    eprintln!("{} {e:#}", path.display());
                }
            }
            if (index + 1) % 100 == 0 {
                eprintln!("checked {} in {:.1?}", index + 1, start.elapsed());
            }
        }
        println!(
            "{} of {} completed, {} exact output matches, {} failed in {:.1?}",
            scripts.len() - failures,
            scripts.len(),
            matched,
            failures,
            start.elapsed()
        );
        ensure!(failures == 0, "some programs did not run in the sandbox");
        Ok(())
    })
}
