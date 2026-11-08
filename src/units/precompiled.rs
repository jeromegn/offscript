//! Portable distribution keys deliberately exclude executable path/inode.
use super::*;

pub(crate) fn distribution_stem(variant: Variant, options: crate::JavascriptOptions) -> String {
    format!(
        "runtime-package-{}-v{VERSION}-{}-{:03x}{}{}",
        crate::precompiled::BUILD_ID,
        variant.name(),
        option_bits(options),
        if crate::wasm_names::keep_all() {
            "-names"
        } else {
            ""
        },
        if variant == Variant::Browser {
            crate::browser::page::binding_key()
        } else {
            String::new()
        }
    )
}
pub(super) fn runtime_key(variant: Variant, options: crate::JavascriptOptions, id: &str) -> String {
    format!("{}-{id}", distribution_stem(variant, options))
}
pub(super) fn engine_key(spec: &crate::regex_engine::Spec) -> String {
    format!("engine-{}-{}", spec.key(), spec.module_hash())
}
pub(super) fn shell_key(options: crate::JavascriptOptions) -> String {
    format!("shell-{}", distribution_stem(Variant::Script, options))
}
pub(super) fn entry_key(engine: &wasmtime::Engine, code: &[u8], full: bool) -> String {
    format!(
        "entry-{}-{}",
        if full {
            "full".to_owned()
        } else {
            format!(
                "quick-{}",
                sha256(format!("{:?}", engine.ferroscript_quick_compiler_settings()).as_bytes())
            )
        },
        sha256(code)
    )
}

#[cfg(unix)]
pub(crate) fn precompile_distribution(
    engine: &wasmtime::Engine,
    files: &FileStore,
    index: &mut crate::precompiled::Index,
    targets: &[crate::precompiled::RuntimeTarget],
) -> Result<()> {
    for target in targets {
        let crate::precompiled::RuntimeTarget { variant, options } = *target;
        on_compiler_thread(|| {
            let runtime = runtime_metadata(variant, options)?;
            let image = runtime_image(&runtime)?.bytes(runtime.manifest.wasm_check)?;
            let stem = distribution_stem(variant, options);
            files.write(&format!("{stem}.wasm"), image.as_ref())?;
            files.write(
                &format!("{stem}.manifest"),
                &postcard::to_allocvec(&*runtime.manifest)?,
            )?;
            crate::precompiled::publish(
                engine,
                files,
                index,
                &runtime_key(variant, options, &runtime.manifest.id),
                image.as_ref(),
                false,
            )?;
            let entry = script_record::template(&runtime, 0, 0)?;
            let code_end = script_record::read(&entry)?
                .context("entry record")?
                .code_end;
            let code = &entry[..code_end];
            let mut template = code.to_vec();
            template.extend(fnv(code).to_le_bytes());
            files.write(
                &format!("{stem}-{}-tier0-entry.wasm", runtime.manifest.id),
                &template,
            )?;
            for full in [true, false] {
                if full || engine.ferroscript_has_quick_compiler() {
                    crate::precompiled::publish(
                        engine,
                        files,
                        index,
                        &entry_key(engine, code, full),
                        code,
                        !full,
                    )?;
                }
            }
            if variant == Variant::Script {
                let shell = runtime.compile_page(&[])?.wasm;
                crate::precompiled::publish(
                    engine,
                    files,
                    index,
                    &shell_key(options),
                    &shell,
                    false,
                )?;
            }
            Ok(())
        })?;
    }
    for spec in crate::regex_engine::ENGINES {
        crate::precompiled::publish(
            engine,
            files,
            index,
            &engine_key(spec),
            spec.module(),
            false,
        )?;
    }
    Ok(())
}

#[cfg(feature = "embed-precompiled-runtimes")]
pub(super) fn load_embedded(
    variant: Variant,
    options: crate::JavascriptOptions,
    keep: bool,
) -> Option<(Runtime, RuntimeImage)> {
    let stem = distribution_stem(variant, options);
    let manifest: Manifest = postcard::from_bytes(crate::precompiled::embedded_bytes(&format!(
        "{stem}.manifest"
    ))?)
    .ok()?;
    if manifest.version != VERSION {
        return None;
    }
    let image =
        RuntimeImage::Embedded(crate::precompiled::embedded_bytes(&format!("{stem}.wasm"))?);
    let wasm = image.read(keep, manifest.wasm_check).ok()?;
    let fingerprint = manifest.fingerprint.clone();
    Some((
        Runtime {
            variant,
            options,
            wasm,
            manifest: std::sync::Arc::new(manifest),
            baseline_globals: Default::default(),
            baseline: Default::default(),
            release_after_native_view: Default::default(),
            shared_baseline: Default::default(),
            fingerprint,
            lookups: Default::default(),
        },
        image,
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn precompiled_runtime_round_trip_both_configs() {
        let path = std::env::current_dir()
            .unwrap()
            .join("target")
            .join(format!("precompiled-roundtrip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let target = crate::precompiled::RuntimeTarget::default();
        for mut config in [
            crate::precompiled::cli_runtime_config(),
            crate::bowser_runtime_config(),
        ] {
            crate::configure_precompile_target(&mut config, crate::PrecompileTarget::Baseline)
                .unwrap();
            let producer = wasmtime::Engine::new(&config).unwrap();
            crate::precompile_runtimes(&producer, &path, &[target]).unwrap();
        }
        let files = FileStore::distribution(&path, false).unwrap();
        let index: crate::precompiled::Index = serde_json::from_slice(
            &files
                .read(&crate::precompiled::index_name(), 1 << 20)
                .unwrap(),
        )
        .unwrap();
        for config in [
            crate::precompiled::cli_runtime_config(),
            crate::bowser_runtime_config(),
        ] {
            let engine = wasmtime::Engine::new(&config).unwrap();
            on_compiler_thread(|| {
                let (runtime, _) = load_from(
                    &files,
                    &distribution_stem(target.variant, target.options),
                    target.variant,
                    target.options,
                    false,
                )
                .unwrap();
                assert!(runtime.wasm.is_empty());
                assert!(
                    crate::precompiled::map_candidates(
                        &engine,
                        &files,
                        &index,
                        &runtime_key(target.variant, target.options, &runtime.manifest.id)
                    )
                    .is_some()
                );
                for spec in crate::regex_engine::ENGINES {
                    assert!(
                        crate::precompiled::map_candidates(
                            &engine,
                            &files,
                            &index,
                            &engine_key(spec)
                        )
                        .is_some(),
                        "{}",
                        spec.key()
                    );
                }
                let entry = script_record::template(&runtime, 0, 0)?;
                let end = script_record::read(&entry)?.unwrap().code_end;
                for full in [true, false] {
                    assert!(
                        crate::precompiled::map_candidates(
                            &engine,
                            &files,
                            &index,
                            &entry_key(&engine, &entry[..end], full)
                        )
                        .is_some()
                    );
                }
                assert!(
                    crate::precompiled::map_candidates(
                        &engine,
                        &files,
                        &index,
                        &shell_key(target.options)
                    )
                    .is_some()
                );
                Ok(())
            })
            .unwrap();
        }
        std::fs::remove_dir_all(path).unwrap();
    }
}
