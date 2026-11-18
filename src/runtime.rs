//! Optional startup warm-up of the normal, private runtime cache.
pub use crate::precompiled::RuntimeTarget;
use anyhow::Result;
use wasmtime::Engine;

/// Native artifacts compiled by this call, and artifacts already on disk.
/// Restored artifacts were serialized from a trusted package or an existing
/// in-process module without compiling.
#[derive(Debug, Default)]
pub struct PrecompileReport {
    pub compiled: Vec<String>,
    pub skipped: Vec<String>,
    pub restored: Vec<String>,
}

/// Warm the exact Engine's runtime, fixed tier-0 entries, shell and optional
/// engines. Safe alongside page loads; publication locks are shared with them.
/// Work is sequential (one artifact at a time); configure Wasmtime's compilation
/// parallelism on the Engine if the host also needs to bound compiler threads.
/// Returns an error when a private writable cache is unavailable.
pub fn precompile(engine: &Engine, targets: &[RuntimeTarget]) -> Result<PrecompileReport> {
    crate::units::precompile_private(engine, targets)
}

/// Existence/security checks only: no compiler, Wasm decode or deserialization.
/// Cache eviction, a new runtime/build, config or target set makes this false.
/// This is a readiness hint; files can be removed after the check.
pub fn is_precompiled(engine: &Engine, targets: &[RuntimeTarget]) -> bool {
    crate::units::private_is_precompiled(engine, targets)
}

thread_local! {
    static COMPILED: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}
pub(crate) fn note_compiled(name: Option<&str>) {
    #[cfg(test)]
    if let Some(name) = name.filter(|_| COUNT_COMPILES.load(std::sync::atomic::Ordering::Relaxed)) {
        *COMPILE_COUNTS
            .lock()
            .unwrap()
            .entry(name.to_owned())
            .or_default() += 1;
    }
    COMPILED.with_borrow_mut(|active| {
        if let Some(active) = active {
            active.push(name.unwrap_or("uncached").to_owned());
        }
    });
}
pub(crate) fn track<T>(work: impl FnOnce() -> Result<T>) -> Result<(T, Vec<String>)> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            COMPILED.with_borrow_mut(|active| *active = None);
        }
    }
    COMPILED.with_borrow_mut(|active| *active = Some(Vec::new()));
    let _reset = Reset;
    let result = work()?;
    let compiled = COMPILED.with_borrow_mut(|active| active.take().unwrap());
    Ok((result, compiled))
}

#[cfg(test)]
static COUNT_COMPILES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(crate) static COMPILE_COUNTS: std::sync::Mutex<std::collections::BTreeMap<String, usize>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{path::PathBuf, time::Instant};

    #[test]
    fn precompiled_private_roundtrip_and_page_race_both_profiles() {
        let root = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("precompiled-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for profile in ["cli", "bowser"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "runtime::tests::precompiled_private_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("FERROSCRIPT_PRECOMPILE_TEST", profile)
                .env("FERROSCRIPT_CACHE_DIR", root.join(profile))
                .env("FERROSCRIPT_PRECOMPILED_DIR", root.join("absent"))
                .env_remove("FERROSCRIPT_TEST262_CACHE_DIR")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            eprint!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "isolated child cache; invoked by roundtrip test"]
    fn precompiled_private_child() {
        COUNT_COMPILES.store(true, std::sync::atomic::Ordering::Relaxed);
        let profile = std::env::var("FERROSCRIPT_PRECOMPILE_TEST").unwrap();
        crate::set_wat_text(false);
        let mut config = crate::engine_profile(if profile == "bowser" {
            crate::Profile::Browser
        } else {
            crate::Profile::Cli
        });
        // runtime_config intentionally disables inlining in unit tests.
        // Match the production CLI preset embedded by the bootstrap producer.
        if profile == "cli" {
            config.compiler_inlining(wasmtime::Inlining::Yes);
        }
        let engine = Engine::new(&config).unwrap();
        // A single-profile package deliberately falls back for the other
        // preset. Assert zero compilation only for a matching embedded config.
        let embedded_matches = cfg!(feature = "embed-precompiled-runtimes")
            && crate::precompiled::module(&engine, "compatibility").is_some();
        let targets = [RuntimeTarget::default()];
        assert!(!is_precompiled(&engine, &targets));
        let started = Instant::now();
        std::thread::scope(|scope| {
            let warm = scope.spawn(|| precompile(&engine, &targets).unwrap());
            std::thread::sleep(std::time::Duration::from_millis(500));
            let opened = Instant::now();
            crate::units::on_compiler_thread(|| {
                let runtime = crate::units::runtime_preparation(
                    crate::units::Variant::Script,
                    Default::default(),
                )?;
                let module = runtime.module(&engine)?;
                for spec in &crate::regex_engine::ENGINES[..crate::engines::INTL_BASE] {
                    crate::units::cached_engine_module(&engine, spec)?;
                }
                for part in 0..crate::intl_partition::CALLS.len() {
                    crate::units::cached_intl_module(&engine, part)?;
                }
                drop(module);
                Ok(())
            })
            .unwrap();
            eprintln!("{profile} page after 500ms: {:?}", opened.elapsed());
            let report = warm.join().unwrap();
            eprintln!(
                "{profile} warm: {:?}; compiled {}, skipped {}, restored {}",
                started.elapsed(),
                report.compiled.len(),
                report.skipped.len(),
                report.restored.len()
            );
        });
        assert!(is_precompiled(&engine, &targets));
        {
            let counts = COMPILE_COUNTS.lock().unwrap();
            if embedded_matches {
                assert!(
                    counts.is_empty(),
                    "embedded warm-up should not compile native code"
                );
            } else {
                assert!(!counts.is_empty());
            }
            assert!(
                counts.values().all(|count| *count == 1),
                "duplicate compiles: {counts:?}"
            );
        }
        let checked = Instant::now();
        let report = precompile(&engine, &targets).unwrap();
        eprintln!("{profile} ready call: {} us", checked.elapsed().as_micros());
        assert!(report.compiled.is_empty() && report.restored.is_empty());
        assert!(!report.skipped.is_empty());
        let mut wrong = crate::engine_profile(crate::Profile::Cli);
        wrong.consume_fuel(true);
        assert!(!is_precompiled(&Engine::new(&wrong).unwrap(), &targets));
        let cache =
            PathBuf::from(std::env::var_os("FERROSCRIPT_CACHE_DIR").unwrap()).join("runtimes");
        // A host that used only ordinary page loads has no receipt yet.
        for entry in std::fs::read_dir(&cache).unwrap().flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("runtime-ready")
            {
                std::fs::remove_file(entry.path()).unwrap();
            }
        }
        assert!(is_precompiled(&engine, &targets));
        let discovered = precompile(&engine, &targets).unwrap();
        assert!(discovered.compiled.is_empty() && discovered.restored.is_empty());
        let native = report
            .skipped
            .iter()
            .find(|name| name.ends_with(".cwasm"))
            .unwrap();
        std::fs::remove_file(cache.join(native)).unwrap();
        assert!(!is_precompiled(&engine, &targets));
        precompile(&engine, &targets).unwrap();
        assert!(is_precompiled(&engine, &targets));
    }
}
