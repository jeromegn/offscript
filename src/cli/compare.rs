use anyhow::{Context, Result, ensure};
use std::{fs, path::PathBuf};

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let input = PathBuf::from(args.next().unwrap_or_else(|| "examples/hybrid.ts".into()));
    let output = PathBuf::from(args.next().unwrap_or_else(|| "target/demo".into()));
    let mut with_deno = false;
    let mut with_quickjs = false;
    let mut options = ferroscript::BenchmarkOptions::default();
    let benchmark = match args.next() {
        None => None,
        Some(flag) => {
            ensure!(
                flag == "--bench",
                "usage: ferroscript [input.ts] [output-directory] [--bench function iterations [--quickjs] [--deno] [--warmup N] [--samples N] [--batch N]]"
            );
            let function = args.next().context("--bench requires a function name")?;
            let iterations = args
                .next()
                .context("--bench requires an iteration count")?
                .parse::<u32>()?;
            options.argument = f64::from(iterations);
            while let Some(flag) = args.next() {
                match flag.as_str() {
                    "--deno" => with_deno = true,
                    "--quickjs" => with_quickjs = true,
                    "--warmup" => {
                        options.warmup_runs =
                            args.next().context("--warmup requires a count")?.parse()?;
                    }
                    "--samples" => {
                        options.samples =
                            args.next().context("--samples requires a count")?.parse()?;
                        ensure!(options.samples > 0, "--samples must be positive");
                    }
                    "--batch" => {
                        options.calls_per_sample =
                            args.next().context("--batch requires a count")?.parse()?;
                        ensure!(options.calls_per_sample > 0, "--batch must be positive");
                    }
                    _ => anyhow::bail!("unexpected benchmark flag {flag}"),
                }
            }
            Some((function, iterations))
        }
    };
    let source =
        fs::read_to_string(&input).with_context(|| format!("reading {}", input.display()))?;
    println!(
        "Checking TypeScript {} with tsrs",
        ferroscript::typescript_version()
    );
    let comparison = match &benchmark {
        Some((function, _)) => ferroscript::compile_for_benchmark(&source, function)?,
        None => ferroscript::compile(&source)?,
    };
    fs::create_dir_all(&output)?;
    fs::write(output.join("baseline.js"), &comparison.javascript)?;
    fs::write(output.join("program.ir.txt"), &comparison.ir)?;
    fs::write(output.join("record-plan.txt"), &comparison.record_plan)?;
    fs::write(output.join("scalar.ir.txt"), &comparison.scalar_ir)?;
    fs::write(output.join("scalar-plan.txt"), &comparison.scalar_plan)?;
    for (name, artifact) in [
        ("baseline", Some(&comparison.baseline)),
        ("hybrid", comparison.hybrid.as_ref()),
        ("typed", Some(&comparison.typed)),
        ("scalar", Some(&comparison.scalar)),
    ]
    .into_iter()
    .filter_map(|(name, artifact)| artifact.map(|a| (name, a)))
    {
        fs::write(
            output.join(format!("{name}.legacy.wat")),
            &artifact.legacy_wat,
        )?;
        fs::write(output.join(format!("{name}.wat")), &artifact.wat)?;
        fs::write(output.join(format!("{name}.wasm")), &artifact.wasm)?;
    }
    for (prefix, functions) in [
        ("baseline", &comparison.baseline_functions),
        ("hybrid", &comparison.hybrid_functions),
        ("typed", &comparison.specialized_functions),
        ("scalar", &comparison.scalar_functions),
    ] {
        for (index, (name, wat)) in functions.iter().enumerate() {
            fs::write(
                output.join(format!("{prefix}-function-{index}.wat")),
                format!(";; {name}\n{wat}"),
            )?;
        }
    }
    let baseline = ferroscript::execute(&comparison.baseline.wasm).context("baseline")?;
    let hybrid = comparison
        .hybrid
        .as_ref()
        .map(|a| ferroscript::execute(&a.wasm))
        .transpose()
        .context("hybrid")?;
    if let Some(reason) = &comparison.hybrid_unavailable {
        println!("Frozen hybrid unavailable for this source: {reason}");
        fs::write(output.join("hybrid-unavailable.txt"), reason)?;
    }
    let typed = ferroscript::execute(&comparison.typed.wasm).context("typed")?;
    let scalar = ferroscript::execute(&comparison.scalar.wasm).context("scalar")?;
    ensure!(
        baseline.stdout == typed.stdout
            && hybrid.as_ref().is_none_or(|h| h.stdout == typed.stdout)
            && scalar.stdout == typed.stdout,
        "output mismatch: baseline {:?}, hybrid {:?}, typed {:?}, scalar {:?}",
        baseline.stdout,
        hybrid.as_ref().map(|h| &h.stdout),
        typed.stdout,
        scalar.stdout
    );
    println!(
        "All {} available programs printed: {:?}",
        if hybrid.is_some() { 4 } else { 3 },
        scalar.stdout
    );
    println!(
        "                         JAWSM baseline       Old hybrid    Native records   Scalar replaced"
    );
    println!(
        "Wasm bytes               {:>14}    {:>13}    {:>14}    {:>14}",
        comparison.baseline.wasm.len(),
        comparison
            .hybrid
            .as_ref()
            .map(|h| h.wasm.len().to_string())
            .unwrap_or_else(|| "n/a".into()),
        comparison.typed.wasm.len(),
        comparison.scalar.wasm.len()
    );
    println!(
        "Wasmtime fuel (whole run){:>15}    {:>13}    {:>14}    {:>14}",
        baseline.fuel,
        hybrid
            .as_ref()
            .map(|h| h.fuel.to_string())
            .unwrap_or_else(|| "n/a".into()),
        typed.fuel,
        scalar.fuel
    );
    println!("Fuel includes shared runtime startup; it is not a wall-clock benchmark.");
    for (index, (name, typed)) in comparison.specialized_functions.iter().enumerate() {
        let baseline = &comparison.baseline_functions[index].1;
        let scalar = &comparison.scalar_functions[index].1;
        let calls = |wat: &str| {
            wat.lines()
                .filter(|line| line.trim_start().starts_with("call "))
                .count()
        };
        println!(
            "{name}: JAWSM {}, hybrid {}, native {}, scalar {} call sites in the function body",
            calls(baseline),
            comparison
                .hybrid_functions
                .get(index)
                .map(|(_, w)| calls(w).to_string())
                .unwrap_or_else(|| "n/a".into()),
            calls(typed),
            calls(scalar)
        );
    }
    if let Some((function, iterations)) = benchmark {
        println!(
            "Benchmarking {function}({iterations}): {} warmups, {} timed samples of {} calls",
            options.warmup_runs, options.samples, options.calls_per_sample
        );
        let baseline =
            ferroscript::benchmark(&comparison.baseline, options).context("baseline benchmark")?;
        let hybrid = comparison
            .hybrid
            .as_ref()
            .map(|a| ferroscript::benchmark(a, options))
            .transpose()
            .context("hybrid benchmark")?;
        let typed =
            ferroscript::benchmark(&comparison.typed, options).context("typed benchmark")?;
        let scalar =
            ferroscript::benchmark(&comparison.scalar, options).context("scalar benchmark")?;
        for (name, variant) in [
            ("baseline", Some(&baseline)),
            ("hybrid", hybrid.as_ref()),
            ("native", Some(&typed)),
        ]
        .into_iter()
        .filter_map(|(name, b)| b.map(|b| (name, b)))
        {
            ensure!(
                variant.work.result.to_bits() == scalar.work.result.to_bits()
                    || (variant.work.result.is_nan() && scalar.work.result.is_nan()),
                "{name} benchmark result differs from scalar replacement"
            );
            ensure!(
                variant.startup_stdout == scalar.startup_stdout,
                "{name} benchmark startup output differs from scalar replacement"
            );
        }
        let mut report = benchmark_report(
            &function,
            iterations,
            &baseline,
            hybrid.as_ref(),
            &typed,
            &scalar,
            options,
        );
        if with_deno {
            println!("Benchmarking tsrs-emitted JavaScript in Deno with the same protocol");
            let deno = ferroscript::benchmark_deno(
                &output,
                &function,
                options,
                scalar.work.result,
                &scalar.startup_stdout,
            )?;
            report.push_str(&format!(
                "\nDeno {} / V8 {} (TypeScript input checked/emitted by tsrs {})\n\
                 Deno bundled TypeScript {} is not used for checking or emission.\n\
                 Deno warm execution median, ms: {:.6}\n\
                 Deno timing samples, ms: {:?}\n\
                 Scalar Wasmtime / Deno elapsed-time ratio: {:.3}\n\
                 Deno startup is excluded; fuel and GC allocation counts are not measured.\n",
                deno.deno,
                deno.v8,
                ferroscript::typescript_version(),
                deno.bundled_typescript,
                deno.median_ms(),
                deno.samples_ms,
                scalar.median().as_secs_f64() * 1000.0 / deno.median_ms(),
            ));
        }
        if with_quickjs {
            println!("Benchmarking tsrs-emitted JavaScript in QuickJS with the same protocol");
            let quickjs = ferroscript::benchmark_quickjs(
                &output,
                &function,
                options,
                scalar.work.result,
                &scalar.startup_stdout,
            )?;
            report.push_str(&format!(
                "\n{} (TypeScript input checked/emitted by tsrs {})\n\
                 QuickJS executable: {}\n\
                 QuickJS warm execution median, ms: {:.6}\n\
                 QuickJS timing samples, ms: {:?}\n\
                 QuickJS / scalar Wasmtime elapsed-time ratio: {:.3}\n\
                 QuickJS startup is excluded; fuel and GC allocation counts are not measured.\n",
                quickjs.engine,
                ferroscript::typescript_version(),
                quickjs.executable,
                quickjs.median_ms(),
                quickjs.samples_ms,
                quickjs.median_ms() / (scalar.median().as_secs_f64() * 1000.0),
            ));
        }
        println!("{report}");
        fs::write(output.join("benchmark.txt"), report)?;
    }
    println!("Artifacts: {}", output.display());
    Ok(())
}

fn benchmark_report(
    function: &str,
    iterations: u32,
    baseline: &ferroscript::Benchmark,
    hybrid: Option<&ferroscript::Benchmark>,
    typed: &ferroscript::Benchmark,
    scalar: &ferroscript::Benchmark,
    options: ferroscript::BenchmarkOptions,
) -> String {
    use std::fmt::Write as _;
    let variants = [
        ("JAWSM baseline", Some(baseline)),
        ("Old hybrid", hybrid),
        ("Native records", Some(typed)),
        ("Scalar replaced", Some(scalar)),
    ];
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    let mut report = format!(
        "{function}({iterations}) = {}\nBuild profile: {}\nProtocol: {} warmups, {} samples of {} calls; reported times are per call\n",
        scalar.work.result,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        options.warmup_runs,
        options.samples,
        options.calls_per_sample,
    );
    write!(report, "{:<35}", "Measurement").unwrap();
    for (name, _) in variants {
        write!(report, "{name:>18}").unwrap();
    }
    report.push('\n');
    let mut row = |name: &str, value: &dyn Fn(&ferroscript::Benchmark) -> String| {
        write!(report, "{name:<35}").unwrap();
        for (_, benchmark) in variants {
            write!(
                report,
                "{:>18}",
                benchmark.map(value).unwrap_or_else(|| "n/a".into())
            )
            .unwrap();
        }
        report.push('\n');
    };
    row("Wasmtime compile, ms", &|b| {
        format!("{:.6}", ms(b.compile_time))
    });
    row("Instantiate + top-level run, ms", &|b| {
        format!("{:.6}", ms(b.startup_time))
    });
    row("Warm execution median, ms", &|b| {
        format!("{:.6}", ms(b.median()))
    });
    row("Workload fuel", &|b| b.work.fuel.to_string());
    row("Number allocations", &|b| {
        b.work.number_allocations.to_string()
    });
    row("All GC allocations", &|b| b.work.gc_allocations.to_string());
    for (name, benchmark) in variants {
        if let Some(benchmark) = benchmark {
            let samples = benchmark
                .samples
                .iter()
                .map(|d| format!("{:.6}", ms(*d)))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(report, "{name} timing samples, ms: [{samples}]").unwrap();
        }
    }
    report.push_str("Timing excludes startup; fuel and allocation counts come from separate runs.\nAllocation counts are executed GC allocation instructions per workload call, not bytes.\nBaseline entry boxes one argument and unboxes its result; internal JS calls are unchanged.\n");
    report
}
