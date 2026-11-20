//! Shared discovery, output oracle and bounded worker pool for host corpora.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

pub(crate) fn expected(path: &Path, actual: &[u8]) -> Result<()> {
    match std::fs::read(path.with_extension("stdout")) {
        Ok(expected) if expected != actual => {
            // Distinct stack traces can be correct or wrong independently as
            // the worker promotes their callers. Sign each changed output line
            // so a new frame or value cannot hide behind a known first mismatch.
            if expected.iter().filter(|&&b| b == b'\n').count()
                == actual.iter().filter(|&&b| b == b'\n').count()
                && expected.ends_with(b"\n") == actual.ends_with(b"\n")
            {
                let mut differences = Vec::new();
                for (i, (want, got)) in expected.split_inclusive(|b| *b == b'\n')
                    .zip(actual.split_inclusive(|b| *b == b'\n')).enumerate()
                {
                    if want != got {
                        let snippet = |v: &[u8]| String::from_utf8_lossy(&v[..v.len().min(160)]).into_owned();
                        differences.push(format!(
                            "stdout line {}: expected {:?}, got {:?} (line sha256 {:x})",
                            i + 1, snippet(want), snippet(got), Sha256::digest(got)
                        ));
                    }
                }
                if !differences.is_empty() { anyhow::bail!("{}", differences.join("\n")); }
            }
            let offset = expected
                .iter()
                .zip(actual)
                .take_while(|(a, b)| a == b)
                .count();
            let start = offset.saturating_sub(24);
            let snippet = |v: &[u8]| {
                String::from_utf8_lossy(&v[start..v.len().min(offset + 80)]).into_owned()
            };
            anyhow::bail!(
                "stdout differs at byte {offset}: expected {:?}, got {:?} (stdout sha256 {:x})",
                snippet(&expected),
                snippet(actual),
                Sha256::digest(actual)
            );
        }
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

pub(crate) fn run(
    label: &str,
    default_workers: usize,
    skip: fn(&str) -> Option<&'static str>,
    case: impl Fn(&Path, &str) -> Result<()> + Sync,
) -> Result<()> {
    let start = Instant::now();
    let filter = std::env::var("FERROSCRIPT_HOST_CORPUS_FILTER").unwrap_or_default();
    let directory = std::env::var_os("FERROSCRIPT_HOST_CORPUS_DIR")
        .map_or_else(|| PathBuf::from("tests/js"), PathBuf::from);
    let mut paths = std::fs::read_dir(&directory)?
        .map(|p| Ok(p?.path()))
        .collect::<std::io::Result<Vec<PathBuf>>>()?;
    paths.retain(|p| {
        p.extension().is_some_and(|e| e == "js")
            && filter
                .split(',')
                .any(|s| p.file_stem().unwrap().to_string_lossy().contains(s))
    });
    paths.sort();
    ensure!(!paths.is_empty(), "no matching scripts");
    let total = paths.len();
    paths.retain(|p| match skip(p.file_stem().unwrap().to_str().unwrap()) {
        None => true,
        Some(reason) => {
            eprintln!("skip {}: {reason}", p.display());
            false
        }
    });
    let workers = std::env::var("FERROSCRIPT_HOST_CORPUS_THREADS")
        .map_or(Ok(default_workers), |s| s.parse::<usize>())?;
    ensure!((1..=12).contains(&workers), "select 1 to 12 corpus threads");
    let next = AtomicUsize::new(0);
    let failures = AtomicUsize::new(0);
    std::thread::scope(|scope| -> Result<()> {
        for _ in 0..workers.min(paths.len()) {
            ferroscript::guest_thread_builder()
                .stack_size(16 << 20)
                .spawn_scoped(scope, || {
                    while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            case(path, &std::fs::read_to_string(path)?)
                        }))
                        .unwrap_or_else(|p| {
                            Err(anyhow::anyhow!(
                                "panic: {}",
                                p.downcast_ref::<String>()
                                    .map(String::as_str)
                                    .or_else(|| p.downcast_ref::<&str>().copied())
                                    .unwrap_or("unknown")
                            ))
                        });
                        if let Err(e) = result.with_context(|| path.display().to_string()) {
                            eprintln!("FAIL {e:#}");
                            failures.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                })?;
        }
        Ok(())
    })?;
    let (_, _, peak) = ferroscript::load_timings::resident();
    let failures = failures.into_inner();
    eprintln!(
        "{label}: scripts={} skipped={} failures={} elapsed={:.2}s peak_rss={} KiB",
        paths.len(),
        total - paths.len(),
        failures,
        start.elapsed().as_secs_f64(),
        peak
    );
    ensure!(failures == 0, "{failures} failed scripts; see FAIL lines");
    Ok(())
}

/// A row is the fixture, exact host phase, readable label and normalized diagnostic.
/// Only addresses, generated module identities and intervening Wasm frames are
/// removed. A different JS exception, output or trapping operation is a new row.
#[derive(Default)]
pub(crate) struct Findings(std::sync::Mutex<std::collections::BTreeSet<String>>);

fn signature(detail: &str) -> String {
    if detail.starts_with("JS ") || detail.starts_with("stdout differs at byte ") || detail.starts_with("stdout line ") {
        return detail.to_owned();
    }
    let (body, _) = detail.split_once("; console ").unwrap_or((detail, ""));
    if let Some((_, exception)) = body.rsplit_once("; exception ") {
        if !exception.trim().is_empty() {
            return format!("JS {}", exception.trim());
        }
    }
    if let Some((_, message)) = body.split_once("dynamic compilation failed: ") {
        if message.starts_with("duplicate type identifier") {
            if let Some((_, ty)) = message.split_once("(type $") {
                return format!(
                    "duplicate type ${}",
                    ty.split_whitespace().next().unwrap_or("")
                );
            }
        }
        return format!(
            "dynamic compilation: {}",
            message.trim_end_matches("; exception ").trim()
        );
    }
    if let Some((_, frames)) = body.split_once("error while executing at wasm backtrace:") {
        if let Some((_, leaf)) = frames.lines().find_map(|line| line.split_once('!')) {
            if let Some((_, reason)) = frames.rsplit_once(": wasm trap: ") {
                return format!(
                    "trap {}: {}",
                    leaf.split(':').next().unwrap(),
                    reason.trim_end_matches("; exception ").trim()
                );
            }
        }
    }
    body.to_string()
}

fn issue_label(fixture: &str, message: &str) -> &'static str {
    if message.starts_with("trap fs_dynamic_run:") {
        return "dynamic entry";
    }
    if message.starts_with("duplicate type $fs_construct_call_type") {
        return "constructor type";
    }
    if message == "dynamic compilation: name out of bounds" {
        return "large dynamic source";
    }
    match fixture {
        "instanceof-fast-path" | "instanceof-compact-constructor" => "child instanceof",
        "web-assembly-jstag-lazy" => "child JSTag",
        "tier0-class-body-context" => "eval heritage new.target",
        "tier0-preparse-methods" => "eval computed method new.target",
        "error-stack" => "realm stack frames",
        "text-decoder" | "web-assembly-error-prototypes" => "Reflect.construct prototype read",
        "lexical-locals" => "TDZ name",
        "oxc-catch-var-bindings" => "catch binding",
        "function-tostring"
        | "function-tostring-lines"
        | "tier0-setup-sites"
        | "tier0-setup-programs"
        | "oxc-eager-script"
        | "oxc-native-class-bindings"
        | "oxc-native-class-islands"
        | "tier0-class-recipes"
        | "tier0-direct-class-evaluation"
        | "tier0-shared-class-bindings"
        | "tier0-shared-implicit-constructors"
        | "tier0-stream-unicode" => "class source in Function",
        _ => "diagnostic",
    }
}

impl Findings {
    pub(crate) fn record(&self, path: &Path, phase: &str, error: &str) {
        let fixture = path.file_stem().unwrap().to_str().unwrap();
        let message = signature(error);
        let add = |diagnostic: &str| {
            let label = issue_label(fixture, diagnostic);
            let row = format!("{fixture}\t{phase}\t{label}\t{}", serde_json::to_string(diagnostic).unwrap());
            eprintln!("OBSERVED {row}");
            self.0.lock().unwrap().insert(row);
        };
        if message.starts_with("stdout line ") {
            for line in message.lines() { add(line); }
        } else {
            add(&message);
        }
    }

    pub(crate) fn check(self, suite: &str) -> Result<()> {
        use std::collections::BTreeSet;
        let threshold = std::env::var("FERROSCRIPT_TIER_THRESHOLD")
            .context("set FERROSCRIPT_TIER_THRESHOLD")?;
        ensure!(
            threshold == "inf" || threshold.parse::<u32>().is_ok(),
            "invalid corpus threshold"
        );
        let path = PathBuf::from(format!("tests/host-corpus/{suite}-{threshold}.tsv"));
        let filter = std::env::var("FERROSCRIPT_HOST_CORPUS_FILTER").unwrap_or_default();
        let external = std::env::var_os("FERROSCRIPT_HOST_CORPUS_DIR").is_some();
        let rewrite = std::env::var("FERROSCRIPT_HOST_CORPUS_REWRITE").as_deref() == Ok("1");
        ensure!(
            !rewrite || (!external && filter.is_empty()),
            "inventory updates require the full tests/js corpus"
        );
        let mut known = BTreeSet::new();
        if !external {
            if path.exists() || (!rewrite && matches!(threshold.as_str(), "2" | "300" | "inf")) {
                for line in std::fs::read_to_string(&path)
                    .with_context(|| path.display().to_string())?
                    .lines()
                {
                    if line.starts_with('#') || line.is_empty() {
                        continue;
                    }
                    let fields: Vec<_> = line.split('\t').collect();
                    ensure!(fields.len() == 4, "malformed inventory row {line}");
                    if filter.split(',').any(|f| fields[0].contains(f)) {
                        serde_json::from_str::<String>(fields[3])
                            .with_context(|| format!("invalid signature in {line}"))?;
                        ensure!(
                            known.insert(line.to_owned()),
                            "duplicate inventory row {line}"
                        );
                    }
                }
            }
        }
        let observed = self.0.into_inner().unwrap();
        let fixture = |row: &String| row.split_once('\t').unwrap().0.to_owned();
        let previously_failed: BTreeSet<_> = known.iter().map(fixture).collect();
        let still_failed: BTreeSet<_> = observed.iter().map(fixture).collect();
        for name in previously_failed.difference(&still_failed) {
            eprintln!("NOW PASSING / no failure observed for {name}");
        }
        for row in known.difference(&observed) {
            eprintln!("SIGNATURE NO LONGER OBSERVED  {row}");
        }
        for row in observed.difference(&known) {
            eprintln!("NEW FAILURE  {row}");
        }
        let new = observed.difference(&known).count();
        eprintln!(
            "{suite} threshold={threshold} observed={} inventoried={} new={new} resolved={}",
            observed.len(),
            known.len(),
            known.difference(&observed).count()
        );
        if rewrite {
            let mut contents = String::from("# fixture\tphase\tlabel\tsignature (JSON string)\n");
            for row in observed {
                contents.push_str(&row);
                contents.push('\n');
            }
            let temp = path.with_extension(format!("{}.tmp", std::process::id()));
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(&temp, contents)?;
            std::fs::rename(temp, &path)?;
            eprintln!("Rewrote {}", path.display());
        } else {
            ensure!(
                new == 0,
                "{new} unexpected failure signatures in {suite} at {threshold}"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod inventory_tests {
    use super::signature;

    #[test]
    fn compare_exception_messages_and_trapping_functions() {
        let trap = |module: &str, leaf: &str| {
            format!(
                "run: error while executing at wasm backtrace:\n 0: 0x42 - {module}!{leaf}: wasm trap: wasm `unreachable` instruction executed"
            )
        };
        assert_eq!(
            signature(&trap("module1", "entry")),
            signature(&trap("module2", "entry"))
        );
        assert_ne!(
            signature(&trap("module1", "entry")),
            signature(&trap("module1", "install"))
        );
        assert_ne!(signature("JS Error: one"), signature("JS Error: two"));
    }
}
