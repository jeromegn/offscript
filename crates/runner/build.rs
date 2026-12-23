fn main() {
    // These modules are also built by the full CLI. Only this package
    // excludes the source compiler and the portable recompilation path.
    println!("cargo:rustc-check-cfg=cfg(offscript_compact)");
    println!("cargo:rustc-cfg=offscript_compact");
    println!("cargo:rustc-check-cfg=cfg(offscript_cli_startup_layout)");
    println!(
        "cargo:rustc-check-cfg=cfg(feature, values(\"http-memory-diagnostics\", \"unikernel-vm\"))"
    );
}
