use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=sha-ni");
    if env::var_os("CARGO_FEATURE_PASSWORD").is_none() {
        return;
    }

    // x86_64-unknown-none uses the soft-float ABI. LLVM cannot lower
    // __m128i there, even in #[target_feature] functions. Isolate just
    // the intrinsics in a freestanding ELF archive with no red zone.
    // The guest calls it through the shared integer-only SysV ABI.
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let status = Command::new(env::var_os("RUSTC").unwrap())
        .args([
            "--edition=2024",
            "--crate-name=offscript_sha_ni",
            "--crate-type=rlib",
            "--target=x86_64-unknown-linux-gnu",
            "-Cpanic=abort",
            "-Cno-redzone=yes",
            "-Crelocation-model=static",
            "-Copt-level=3",
            "-Cembed-bitcode=no",
            "-Ctarget-feature=+sha,+ssse3,+sse4.1",
            "sha-ni/lib.rs",
            "-o",
        ])
        .arg(out.join("liboffscript_sha_ni.a"))
        .status()
        .expect("compile RustCrypto SHA-NI kernel");
    assert!(status.success(), "failed to build SHA-NI kernel");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=offscript_sha_ni");
}
