//! Exercise the restricted Rust host with the repository's JS programs.
//! Run from the repository root. Optional arguments filter by filename.
//! This measures host compatibility, including scripts expecting capabilities
//! this host deliberately omits. It does not replace the JS regression suite.
use anyhow::{Context, Result, ensure};
use offscript::sandbox::Runtime;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn check(runtime: &Runtime, path: &Path, eval: bool, default_limits: bool) -> Result<bool> {
    let source = fs::read_to_string(path)?;
    let program = runtime.compile(&source).context("compile")?;
    let mut builder = program.sandbox().allow_eval(eval);
    if !default_limits {
        builder = builder
            .console_limit(512 << 10)
            .timeout(Duration::from_secs(10))
            .gc_heap_limit(128 << 20);
    }
    let sandbox = builder.build().context("initialize")?;
    let expected = path.with_extension("stdout");
    if expected.try_exists()? {
        let expected = fs::read(expected)?;
        let output = sandbox.output();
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
        let mut eval = false;
        let mut default_limits = false;
        for arg in std::env::args().skip(1) {
            match arg.as_str() {
                "--allow-eval" => eval = true,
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
        let runtime = Runtime::new()?;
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
        ensure!(
            failures == 0,
            "some programs did not run under the restricted host"
        );
        Ok(())
    })
}
