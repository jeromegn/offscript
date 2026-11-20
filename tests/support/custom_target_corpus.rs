//! This integration test depends on the public crate, built without cfg(test).
#[path = "../../src/corpus_cases.rs"]
mod corpus_cases;
#[path = "standalone_host.rs"]
mod standalone_host;

#[test]
#[ignore = "standalone consumer corpus; build with --no-default-features"]
fn custom_target_js_corpus() -> anyhow::Result<()> {
    use ferroscript::target::{self, Scripts};
    let mut config = ferroscript::runtime_config();
    config.compiler_inlining(wasmtime::Inlining::No);
    let engine = wasmtime::Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    // The public WAT-only producer omits install_runtime. The JavaScript
    // producer below installs it and can otherwise mask a missing dependency.
    let helper_check = target::on_compiler_thread("target-reader-dependencies", |compiler| {
        let mut t = compiler.translate_without_scripts(Default::default())?;
        t.install_host_boundary("embedding_test_console")?;
        t.finish().map(drop)
    });
    if let Err(error) = &helper_check {
        eprintln!("FAIL custom target runtime dependencies: {error:#}");
    }
    let findings = corpus_cases::Findings::default();
    let cases = corpus_cases::run(
        "custom_target_js_corpus",
        6,
        custom_target_skip,
        |path, source| {
            let compiled = target::on_compiler_thread("corpus-target", |compiler| {
                let [js, es, iterators, collections] = target::RUNTIME_PRELUDES;
                let sources = [js, es, iterators, collections, source, target::DRAIN_JOBS];
                let mut translation = compiler.translate(Scripts::new(&sources))?;
                translation.install_runtime()?;
                translation.install_host_boundary("embedding_test_console")?;
                let module = translation.module();
                target::add_wat_function(
                    module,
                    "test_run",
                    &[],
                    None,
                    &[],
                    "call $install_globals call $init",
                );
                module.add_export("run", "func", "$test_run");
                module.add_export("log_exception", "func", "$fs_http_log_value");
                translation.embed_script_sources(&sources);
                translation.finish()
            });
            let artifact = match compiled {
                Ok(artifact) => artifact,
                Err(error) => {
                    findings.record(path, "standalone/compile", &format!("{error:#}"));
                    return Ok(());
                }
            };
            match standalone_host::run(&engine, &artifact, &[]) {
                Ok(output) => {
                    if let Err(e) = corpus_cases::expected(path, output.as_bytes()) {
                        findings.record(path, "standalone/stdout", &format!("{e:#}"));
                    }
                }
                Err(e) => findings.record(path, "standalone/run", &format!("{e:#}")),
            }
            Ok(())
        },
    );
    cases?;
    helper_check?;
    findings.check("target")
}

fn custom_target_skip(name: &str) -> Option<&'static str> {
    match name {
        "direct-call-feedback"
        | "error-stack"
        | "startup-encoded-descriptors"
        | "web-assembly-import-scalars" => {
            Some("the public standalone linker supplies error headers without JavaScript frames")
        }
        "web-crypto-25519"
        | "web-crypto-aes"
        | "web-crypto-constructor"
        | "web-crypto-curves"
        | "web-crypto-derive"
        | "web-crypto-digest-mac"
        | "web-crypto-gcm"
        | "web-crypto-random"
        | "web-crypto-rsa"
        | "web-crypto-standalone"
        | "web-crypto-webassembly"
            if !cfg!(feature = "web-crypto") =>
        {
            Some("the standalone dependency is built without web-crypto")
        }
        "web-compression" if !cfg!(feature = "web-compression") => {
            Some("the standalone dependency is built without web-compression")
        }
        "wasm-promise-integration" if !cfg!(feature = "wasm-owned-continuations") => {
            Some("the standalone dependency is built without JSPI continuations")
        }
        _ => None,
    }
}
