use sha2::{Digest, Sha256};
use std::{env, path::PathBuf};

#[allow(dead_code)]
#[path = "src/intl_partition.rs"]
mod intl_partition;

fn intl_partitions() {
    use std::fmt::Write;
    let wasm = std::fs::read("src/intl.wasm").expect("read Intl Wasm");
    let (owners, common) = intl_partition::plan(&wasm).expect("plan Intl components");
    let mut source = format!(
        "pub const OWNERS: &[u8] = &{owners:?};\npub const SHARED: &[u32] = &{common:?};\n"
    );
    let count = intl_partition::CALLS.len();
    writeln!(source, "pub const HASHES: [&str; {count}] = [").unwrap();
    for part in 0..count {
        let bytes = intl_partition::module(&wasm, part, &owners, &common)
            .expect("encode Intl component");
        writeln!(source, "    \"{:x}\",", Sha256::digest(&bytes)).unwrap();
    }
    source.push_str("];\n");
    std::fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("intl_partitions.rs"),
        source,
    ).expect("write the Intl partition plan");
}

fn source_identity() -> String {
    fn collect(root: &std::path::Path, paths: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(root).expect("read source directory") {
            let entry = entry.expect("source entry");
            let path = entry.path();
            if matches!(
                entry.file_name().to_str(),
                Some(".git" | "target" | "node_modules" | "__pycache__" | ".DS_Store")
            ) {
                continue;
            }
            // Untracked Python bytecode must not change the runtime build ID.
            if entry.file_name().to_str().is_some_and(|name| name.ends_with(".pyc")) {
                continue;
            }
            if entry.file_type().unwrap().is_dir() {
                collect(&path, paths);
            } else if entry.file_type().unwrap().is_file() {
                // Runtime preludes and native build inputs are not all Rust
                // (notably src/*.js). Bind their bytes as well as the builders.
                paths.push(path);
            }
        }
    }
    let mut paths = vec![
        PathBuf::from("Cargo.toml"),
        PathBuf::from("Cargo.lock"),
        PathBuf::from("build.rs"),
    ];
    for root in ["src", "crates", "vendor"] {
        collect(std::path::Path::new(root), &mut paths);
    }
    paths.sort();
    let mut hash = Sha256::new();
    hash.update(env::var("TARGET").unwrap().as_bytes());
    let mut features: Vec<_> = env::vars()
        .filter(|(key, _)| {
            key.starts_with("CARGO_FEATURE_")
                && !matches!(
                    key.as_str(),
                    "CARGO_FEATURE_DEFAULT"
                        | "CARGO_FEATURE_JEMALLOC"
                        | "CARGO_FEATURE_TEST262_CACHE"
                        | "CARGO_FEATURE_EMBED_PRECOMPILED_RUNTIMES"
                )
                && !key.starts_with("CARGO_FEATURE_PROBE_")
        })
        .collect();
    features.sort();
    for (key, value) in features {
        hash.update(key.as_bytes());
        hash.update(value.as_bytes());
    }
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        hash.update(path.to_string_lossy().as_bytes());
        hash.update([0]);
        hash.update(std::fs::read(path).expect("read build source"));
    }
    format!("{:x}", hash.finalize())
}

// Bind the optional native hosts to the CLI at release build time. A copied
// CLI still works by itself. A stale or substituted sibling is never bundled.
fn compact_runners() {
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_COMPACT_RUNNER_DIR");
    let Some(dir) = env::var_os("OFFSCRIPT_COMPACT_RUNNER_DIR") else { return };
    // One tagged constant lets a cross-compiler read the same pins from a
    // trusted target CLI without executing it or trusting a sidecar manifest.
    let mut pins = format!("OFFSCRIPT_HOSTS_V3/{}/{}/", env!("CARGO_PKG_VERSION"), env::var("TARGET").unwrap());
    for kind in ["script", "http", "http-crypto", "node"] {
        let path = PathBuf::from(&dir).join(format!("offscript-runner-{kind}"));
        println!("cargo:rerun-if-changed={}", path.display());
        let mut file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut hash = Sha256::new();
        let size = std::io::copy(&mut file, &mut hash).expect("read compact runner");
        assert!(size != 0, "empty compact runner");
        pins.push_str(&format!("{size}:{:x};", hash.finalize()));
    }
    println!("cargo:rustc-env=OFFSCRIPT_HOST_PINS={pins}");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(offscript_latency_gc)");
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_BUILD_LATENCY_GC");
    if env::var("OFFSCRIPT_BUILD_LATENCY_GC").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=offscript_latency_gc");
    }
    println!("cargo:rustc-check-cfg=cfg(offscript_compact)");
    compact_runners();
    // Shared sources also build in the standalone runner and private WAL manifests.
    println!("cargo:rustc-check-cfg=cfg(feature, values(\"node\", \"unikernel-local-wal\"))");
    println!(
        "cargo:rustc-env=OFFSCRIPT_HOST_TRIPLE={}",
        env::var("TARGET").unwrap()
    );
    let fetch = include_str!("src/web_fetch.js");
    let marker = "const hostTransport=undefined;";
    assert_eq!(fetch.matches(marker).count(), 1);
    std::fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("host_fetch.js"),
        fetch.replace(marker, include_str!("src/host_fetch.js"))).expect("assemble host Fetch prelude");
    let identity = source_identity();
    println!("cargo:rustc-env=OFFSCRIPT_RUNTIME_BUILD_ID={identity}");
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_PRECOMPILE_BIN");
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_PRECOMPILE_LAYOUT");
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_PRECOMPILE_CONFIGS");
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_PRECOMPILE_TARGET");
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_PRECOMPILE_RUNTIMES");
    #[cfg(feature = "embed-precompiled-runtimes")]
    embed_runtimes(&identity);
    // Cache hits must not fault in the embedded engines just to hash their
    // immutable bytes. Keep the same content identities as runtime SHA-256.
    let mut hashes = String::new();
    for (name, file) in [
        ("REGEX", "regex_engine"),
        ("NORMALIZER", "normalizer"),
        ("TEMPORAL", "temporal"),
        ("INTL", "intl"),
    ] {
        let path = format!("src/{file}.wasm");
        println!("cargo:rerun-if-changed={path}");
        let bytes = std::fs::read(&path).expect("read embedded engine");
        hashes.push_str(&format!(
            "pub const {name}: &str = \"{:x}\";\n",
            Sha256::digest(bytes)
        ));
    }
    std::fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("engine_hashes.rs"),
        hashes,
    )
    .expect("write embedded engine identities");

    intl_partitions();

    // WebAssembly JSPI runs guest continuations on Wasmtime's stack-switching
    // fibers, which exist only on x86-64 Unix (Linux and Intel macOS). Elsewhere
    // (aarch64 Linux/macOS) the vendored Wasmtime rejects private continuation
    // adapters, so JSPI is not advertised rather than failing at first use.
    println!("cargo:rustc-check-cfg=cfg(offscript_jspi)");
    if env::var_os("CARGO_FEATURE_WASM_OWNED_CONTINUATIONS").is_some()
        && env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|f| f.split(',').any(|f| f == "unix"))
        && env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64")
    {
        println!("cargo:rustc-cfg=offscript_jspi");
    }
    println!("cargo:rustc-check-cfg=cfg(offscript_cli_startup_layout)");
    println!("cargo:rerun-if-changed=link/host-startup.ld");
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_HOST_STARTUP_LAYOUT");
    println!("cargo:rerun-if-env-changed=OFFSCRIPT_ELF_RELR");
    // This is a placement hint for the optimized Linux CLI, not a requirement
    // on embedders' linkers or on another architecture's startup path. `all`
    // lets package examples exercise the same final link as an embedder; these
    // arguments do not propagate to downstream executables. See
    // docs/embedding-startup-layout.md for their final-link configuration.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("x86_64")
        || env::var("OPT_LEVEL").as_deref() != Ok("3")
    {
        return;
    }
    // Only GNU builds use the glibc 2.36+ loader's packed relocations.
    // Static musl PIE startup processes ordinary relocations itself.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
        && env::var("OFFSCRIPT_ELF_RELR").as_deref() != Ok("0")
    {
        println!("cargo:rustc-link-arg=-Wl,-z,pack-relative-relocs");
    }
    if env::var("OFFSCRIPT_HOST_STARTUP_LAYOUT").as_deref() == Ok("0") {
        return;
    }
    println!("cargo:rustc-cfg=offscript_cli_startup_layout");
    let script =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("link/host-startup.ld");
    if env::var("OFFSCRIPT_HOST_STARTUP_LAYOUT").as_deref() == Ok("all") {
        println!("cargo:rustc-link-arg=-T{}", script.display());
    } else {
        println!(
            "cargo:rustc-link-arg-bin=offscript=-T{}",
            script.display()
        );
    }
}

#[cfg(feature = "embed-precompiled-runtimes")]
fn embed_runtimes(identity: &str) {
    let producer = env::var_os("OFFSCRIPT_PRECOMPILE_BIN")
        .expect("run scripts/build-embedded.sh, or set OFFSCRIPT_PRECOMPILE_BIN to an exact-source bootstrap CLI");
    println!(
        "cargo:rerun-if-changed={}",
        PathBuf::from(&producer).display()
    );
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("precompiled-runtimes");
    let _ = std::fs::remove_dir_all(&output);
    std::fs::create_dir_all(&output).unwrap();
    let cache = output.join("producer-cache");
    let configs_raw =
        env::var("OFFSCRIPT_PRECOMPILE_CONFIGS").unwrap_or_else(|_| "cli,browser".into());
    let configs: Vec<&str> = configs_raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    assert!(!configs.is_empty(), "select at least one embedded config");
    let target = env::var("OFFSCRIPT_PRECOMPILE_TARGET").unwrap_or_else(|_| "baseline".into());
    let runtimes: Vec<String> = match env::var("OFFSCRIPT_PRECOMPILE_RUNTIMES") {
        Ok(raw) if !raw.trim().is_empty() => raw
            .split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    };
    for config in configs {
        assert!(
            matches!(config, "default" | "cli" | "browser" | "bowser" | "http"),
            "unknown embedded config: {config} (expected default, cli, http, or browser)"
        );
        let mut cmd = std::process::Command::new(&producer);
        cmd.args(["precompile", "--out"])
            .arg(&output)
            .args(["--config", config, "--target", &target]);
        // Both kinds of server need epoch interruption. Node servers use
        // the CLI's Node + host fetch bindings, so the Wasm and manifest
        // are shared but the native module needs an HTTP-engine build.
        if config == "http" {
            cmd.args(["--runtime", "http"]);
            if runtimes.is_empty() || runtimes.iter().any(|spec| {
                // Match RuntimeTarget::parse aliases, including omitted
                // "script" and reordered modifiers in a custom selection.
                let (mut fetch, mut node) = (false, false);
                for token in spec.split('+').map(str::trim) {
                    match token {
                        "default" | "script" => {}
                        "host-fetch" | "host_fetch" => fetch = true,
                        "node-compat" | "node_compat" => node = true,
                        _ => return false,
                    }
                }
                fetch && node
            }) {
                cmd.args(["--runtime", "script+host_fetch+node_compat"]);
            }
        } else {
            for runtime in &runtimes {
                cmd.args(["--runtime", runtime]);
            }
        }
        let status = cmd
            .env("OFFSCRIPT_CACHE_DIR", &cache)
            .env_remove("OFFSCRIPT_PRECOMPILED_DIR")
            .status()
            .expect("run runtime precompiler");
        assert!(status.success(), "runtime precompiler failed");
    }
    let _ = std::fs::remove_dir_all(cache);
    assert!(
        output
            .join(format!("runtime-package-{identity}.json"))
            .exists(),
        "bootstrap CLI is stale; rebuild it from these sources and semantic features"
    );
    let mut paths: Vec<_> = std::fs::read_dir(&output)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    let mut generated = String::from("pub(super) static ARTIFACTS: &[(&str, &[u8])] = &[\n");
    for path in paths {
        let bytes = std::fs::read(&path).unwrap();
        let compressed = zstd::stream::encode_all(bytes.as_slice(), 19).unwrap();
        let encoded = path.with_extension(format!(
            "{}.zst",
            path.extension().unwrap().to_str().unwrap()
        ));
        std::fs::write(&encoded, compressed).unwrap();
        generated.push_str(&format!(
            "({:?}, include_bytes!({:?})),\n",
            path.file_name().unwrap().to_str().unwrap(),
            encoded
        ));
    }
    generated.push_str("];\n");
    std::fs::write(
        output.parent().unwrap().join("embedded_runtime.rs"),
        generated,
    )
    .unwrap();
}
