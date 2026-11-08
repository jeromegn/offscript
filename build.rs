use std::{env, path::PathBuf};
use sha2::{Digest, Sha256};

fn main() {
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
        hashes.push_str(&format!("pub const {name}: &str = \"{:x}\";\n", Sha256::digest(bytes)));
    }
    std::fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("engine_hashes.rs"),
        hashes,
    ).expect("write embedded engine identities");

    println!("cargo:rustc-check-cfg=cfg(ferroscript_cli_startup_layout)");
    println!("cargo:rerun-if-changed=link/host-startup.ld");
    println!("cargo:rerun-if-env-changed=FERROSCRIPT_HOST_STARTUP_LAYOUT");
    println!("cargo:rerun-if-env-changed=FERROSCRIPT_ELF_RELR");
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
    // Pack the many relative relocations in shipped optimized executables.
    // This requires a DT_RELR-capable deployment loader (glibc 2.36+); older
    // deployments can opt out with FERROSCRIPT_ELF_RELR=0. Like the placement
    // script, this affects package targets, not downstream embedding links.
    if env::var("FERROSCRIPT_ELF_RELR").as_deref() != Ok("0") {
        println!("cargo:rustc-link-arg=-Wl,-z,pack-relative-relocs");
    }
    if env::var("FERROSCRIPT_HOST_STARTUP_LAYOUT").as_deref() == Ok("0") {
        return;
    }
    println!("cargo:rustc-cfg=ferroscript_cli_startup_layout");
    let script =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("link/host-startup.ld");
    if env::var("FERROSCRIPT_HOST_STARTUP_LAYOUT").as_deref() == Ok("all") {
        println!("cargo:rustc-link-arg=-T{}", script.display());
    } else {
        println!("cargo:rustc-link-arg-bin=ferroscript=-T{}", script.display());
    }
}
