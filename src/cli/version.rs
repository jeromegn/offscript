/// Release builds inject the exact Git revision. A source archive may have
/// no Git metadata, so fall back to the runtime's content-derived identity.
pub(super) fn print() {
    let (kind, id) = match option_env!("OFFSCRIPT_BUILD_REVISION") {
        Some(revision) if !revision.is_empty() => ("revision", revision),
        _ => ("runtime build", env!("OFFSCRIPT_RUNTIME_BUILD_ID")),
    };
    println!(
        "offscript {} ({} {}; {}; TypeScript {}; Wasmtime 50.0.0; HTTP {})",
        env!("CARGO_PKG_VERSION"),
        kind,
        id,
        env!("OFFSCRIPT_HOST_TRIPLE"),
        offscript::typescript_version(),
        if cfg!(feature = "http") {
            "enabled"
        } else {
            "disabled"
        },
    );
}
