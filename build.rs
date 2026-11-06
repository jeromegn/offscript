use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(ferroscript_cli_startup_layout)");
    println!("cargo:rerun-if-changed=link/host-startup.ld");
    println!("cargo:rerun-if-env-changed=FERROSCRIPT_HOST_STARTUP_LAYOUT");
    // This is a placement hint for the optimized Linux CLI, not a requirement
    // on embedders' linkers or on another architecture's startup path.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("x86_64")
        || env::var("OPT_LEVEL").as_deref() != Ok("3")
        || env::var("FERROSCRIPT_HOST_STARTUP_LAYOUT").as_deref() == Ok("0")
    {
        return;
    }
    println!("cargo:rustc-cfg=ferroscript_cli_startup_layout");
    let script =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("link/host-startup.ld");
    println!(
        "cargo:rustc-link-arg-bin=ferroscript=-T{}",
        script.display()
    );
}
