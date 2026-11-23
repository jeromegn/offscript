//! Portable distribution keys deliberately exclude executable path/inode.
use super::*;

pub(crate) fn distribution_stem(variant: Variant, options: crate::JavascriptOptions) -> String {
    format!(
        "runtime-package-{}-v{VERSION}-{}-{:03x}{}{}{}",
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
        },
        crate::call_protocol::leaf_budget_cache_tag(),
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

pub(super) fn intl_package_key(engine: &wasmtime::Engine, key: &str, digest: &str) -> String {
    format!("engine-{key}-{digest}-{}", engine_content_hash(engine))
}

fn linked_engine_specs() -> impl Iterator<Item = &'static crate::regex_engine::Spec> {
    crate::regex_engine::ENGINES[..crate::engines::INTL_BASE].iter().copied()
}

/// First-use batches an explicit private warm-up prepares. Other sets can
/// still be compiled as one batch when a script first needs them.
fn intl_warm_batches() -> impl Iterator<Item = crate::intl_partition::Parts> {
    [0, 1 << 1, 1 << 2, 1 << 3, 1 << 4, (1 << 5) | (1 << 1),
        1 << 6, 1 << 7, 1 << 8, 1 << 9, (1 << 10) | (1 << 1), crate::intl_partition::ALL].into_iter()
}

fn private_intl_batch_name(engine: &wasmtime::Engine, parts: crate::intl_partition::Parts) -> Option<String> {
    private_engine_part_name(engine, &intl_batch_key(parts), crate::regex_engine::INTL.module_hash())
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
    for spec in linked_engine_specs() {
        crate::precompiled::publish(
            engine,
            files,
            index,
            &engine_key(spec),
            spec.module(),
            false,
        )?;
    }
    // A package carries the shared code once, for any set of operations.
    // Consumers explicitly enabling it trade that single mapping for JIT.
    let parts = crate::intl_partition::ALL;
    crate::precompiled::publish(
        engine, files, index,
        &intl_package_key(engine, &intl_batch_key(parts), crate::regex_engine::INTL.module_hash()),
        &intl_batch_wasm(parts)?,
        false,
    )?;
    Ok(())
}

#[cfg(feature = "embed-precompiled-runtimes")]
pub(super) fn load_embedded(
    variant: Variant,
    options: crate::JavascriptOptions,
    keep: bool,
) -> Option<(Runtime, RuntimeImage)> {
    let stem = distribution_stem(variant, options);
    #[cfg(unix)]
    if let Some(files) = crate::precompiled::embedded_file(&format!("{stem}.manifest")) {
        if crate::precompiled::embedded_file(&format!("{stem}.wasm")).is_some() {
            return load_from(&files, &stem, variant, options, keep);
        }
    }
    let manifest: Manifest = postcard::from_bytes(&crate::precompiled::read(
        &format!("{stem}.manifest"),
        STORED_LIMIT,
    )?)
    .ok()?;
    if manifest.version != VERSION {
        return None;
    }
    let image = RuntimeImage::Owned(crate::precompiled::read(
        &format!("{stem}.wasm"),
        STORED_LIMIT,
    )?);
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
        for mut config in [
            crate::precompiled::cli_runtime_config(),
            crate::bowser_runtime_config(),
        ] {
            let engine = wasmtime::Engine::new(&config).unwrap();
            crate::configure_precompile_target(&mut config, crate::PrecompileTarget::Baseline)
                .unwrap();
            let exact = wasmtime::Engine::new(&config).unwrap();
            config.consume_fuel(true);
            let incompatible = wasmtime::Engine::new(&config).unwrap();
            let name = intl_batch_key(crate::intl_partition::ALL);
            let digest = crate::regex_engine::INTL.module_hash();
            let key = intl_package_key(&exact, &name, digest);
            let intl = crate::precompiled::map_candidates(&exact, &files, &index, &key)
                .expect("the package contains an exact-target Intl batch");
            assert!(intl.exports().any(|export| export.name() == crate::intl_partition::DISPATCH));
            assert!(!index.contains_key(&intl_package_key(&incompatible, &name, digest)));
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
                for spec in linked_engine_specs() {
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

pub(super) fn private_engine_name(
    engine: &wasmtime::Engine,
    spec: &crate::regex_engine::Spec,
) -> Option<String> {
    private_engine_part_name(engine, spec.key(), spec.module_hash())
}

pub(super) fn private_engine_part_name(
    engine: &wasmtime::Engine,
    key: &str,
    digest: &str,
) -> Option<String> {
    build_tokens().map(|(_, current)| {
        format!("runtime-engine-{key}{current}-{digest}-{:016x}.cwasm", engine_hash(engine))
    })
}
pub(super) fn private_runtime_name(
    engine: &wasmtime::Engine,
    variant: Variant,
    options: crate::JavascriptOptions,
    id: &str,
) -> Option<String> {
    stored_name(variant, options)
        .map(|name| format!("{name}-{id}-{:016x}.cwasm", engine_hash(engine)))
}

#[cfg(unix)]
fn receipt_name(engine: &wasmtime::Engine, targets: &[crate::RuntimeTarget]) -> Option<String> {
    if targets.is_empty() || targets.len() > 16 {
        return None;
    }
    let (_, current) = unit_tokens()?;
    let mut identity = format!(
        "{}-{:?}",
        engine_hash(engine),
        engine.ferroscript_quick_compiler_settings()
    );
    for target in targets {
        identity.push_str(&distribution_stem(target.variant, target.options));
    }
    Some(format!(
        "runtime-ready{current}-{}.json",
        sha256(identity.as_bytes())
    ))
}

#[cfg(unix)]
fn ready(files: &FileStore, receipt: &str) -> Option<Vec<String>> {
    let names: Vec<String> = serde_json::from_slice(&files.read(receipt, 64 << 10)?).ok()?;
    if names.is_empty() || names.len() > 128 {
        return None;
    }
    names
        .iter()
        .all(|name| {
            files
                .open_file(name, NATIVE_LIMIT)
                .is_some_and(|(_, size)| size > 0)
        })
        .then_some(names)
}

// Normal page loads predate the optional readiness receipt. Discover their
// native names and the small entry template without decoding runtime metadata
// or deserializing any Module. The receipt makes later calls simpler still.
#[cfg(unix)]
fn discover_ready(
    files: &FileStore,
    engine: &wasmtime::Engine,
    targets: &[crate::RuntimeTarget],
) -> Option<Vec<String>> {
    let available = files.runtime_names()?;
    let suffix = format!("-{:016x}.cwasm", engine_hash(engine));
    let mut names = Vec::new();
    for target in targets {
        let stem = stored_name(target.variant, target.options)?;
        let prefix = format!("{stem}-");
        let native = available.iter().find(|name| {
            name.starts_with(&prefix)
                && name.ends_with(&suffix)
                && name.len() == prefix.len() + 16 + suffix.len()
        })?;
        let id = &native[prefix.len()..prefix.len() + 16];
        if !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        names.extend([
            native.clone(),
            format!("{stem}.wasm"),
            format!("{stem}.manifest"),
        ]);
        let template = format!("{stem}-{id}-tier0-entry.wasm");
        let bytes = files.read(&template, 64 << 10)?;
        let end = bytes.len().checked_sub(8)?;
        let code = &bytes[..end];
        if !code.starts_with(b"\0asm\x01\0\0\0")
            || fnv(code) != u64::from_le_bytes(bytes[end..].try_into().ok()?)
        {
            return None;
        }
        names.push(template);
        for full in [true, false] {
            if full || engine.ferroscript_has_quick_compiler() {
                names.push(script_record::native_name(engine, code, full)?);
            }
        }
        if target.variant == Variant::Script {
            let (_, current) = unit_tokens()?;
            names.push(format!(
                "runtime-tier0-shell-v1{current}-{:03x}{suffix}",
                option_bits(target.options)
            ));
        }
    }
    for spec in linked_engine_specs() {
        names.push(private_engine_name(engine, spec)?);
    }
    for (part, &key) in crate::intl_partition::NAMES.iter().enumerate().skip(1) {
        names.push(private_engine_part_name(engine, key, intl_partitions::HASHES[part])?);
    }
    for parts in intl_warm_batches() {
        names.push(private_intl_batch_name(engine, parts)?);
    }
    names.sort();
    names.dedup();
    (names.len() <= 128
        && names.iter().all(|name| {
            files
                .open_file(name, NATIVE_LIMIT)
                .is_some_and(|(_, size)| size > 0)
        }))
    .then_some(names)
}

pub(crate) fn private_is_precompiled(
    engine: &wasmtime::Engine,
    targets: &[crate::RuntimeTarget],
) -> bool {
    #[cfg(unix)]
    {
        FileStore::open()
            .zip(receipt_name(engine, targets))
            .is_some_and(|(files, receipt)| {
                ready(&files, &receipt)
                    .or_else(|| discover_ready(&files, engine, targets))
                    .is_some()
            })
    }
    #[cfg(not(unix))]
    {
        let _ = (engine, targets);
        false
    }
}

pub(crate) fn precompile_private(
    engine: &wasmtime::Engine,
    targets: &[crate::RuntimeTarget],
) -> Result<crate::runtime::PrecompileReport> {
    #[cfg(unix)]
    {
        let files =
            FileStore::open().context("precompile requires a writable private runtime cache")?;
        let receipt =
            receipt_name(engine, targets).context("select 1 to 16 cacheable runtime targets")?;
        if let Some(names) = ready(&files, &receipt) {
            return Ok(crate::runtime::PrecompileReport {
                skipped: names,
                ..Default::default()
            });
        }
        if let Some(names) = discover_ready(&files, engine, targets) {
            files.write(&receipt, &serde_json::to_vec(&names)?)?;
            return Ok(crate::runtime::PrecompileReport {
                skipped: names,
                ..Default::default()
            });
        }
        static WARMING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _warming = WARMING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(names) = ready(&files, &receipt) {
            return Ok(crate::runtime::PrecompileReport {
                skipped: names,
                ..Default::default()
            });
        }
        on_compiler_thread(|| {
            let mut names = Vec::new();
            let mut metadata_names = Vec::new();
            let mut report = crate::runtime::PrecompileReport::default();
            let ((), compiled) = crate::runtime::track(|| {
                // Serialize a package/in-process hit into the ordinary private
                // namespace too. Each module is dropped before the next engine.
                let mut native = |name: String,
                                  load: &mut dyn FnMut() -> Result<wasmtime::Module>|
                 -> Result<()> {
                    let module = load()?;
                    if files.open_file(&name, NATIVE_LIMIT).is_none() {
                        files.write(
                            &name,
                            &module.serialize().map_err(|e| anyhow::anyhow!("{e:#}"))?,
                        )?;
                        report.restored.push(name.clone());
                    } else {
                        // Includes artifacts published by a concurrent page
                        // while this call waited on its publication lock.
                        report.skipped.push(name.clone());
                    }
                    names.push(name);
                    Ok(())
                };
                for target in targets {
                    let crate::RuntimeTarget { variant, options } = *target;
                    let runtime = runtime_metadata(variant, options)?;
                    let stem = stored_name(variant, options).context("runtime cache identity")?;
                    let raw = format!("{stem}.wasm");
                    let manifest = format!("{stem}.manifest");
                    if files.open_file(&raw, STORED_LIMIT).is_none() {
                        let image = runtime_image(&runtime)?.bytes(runtime.manifest.wasm_check)?;
                        files.write(&raw, image.as_ref())?;
                    }
                    if files.open_file(&manifest, STORED_LIMIT).is_none() {
                        files.write(&manifest, &postcard::to_allocvec(&*runtime.manifest)?)?;
                    }
                    let entry = script_record::template(&runtime, 0, 0)?;
                    let end = script_record::read(&entry)?
                        .context("entry record")?
                        .code_end;
                    let template_name = format!("{stem}-{}-tier0-entry.wasm", runtime.manifest.id);
                    if files.open_file(&template_name, NATIVE_LIMIT).is_none() {
                        let mut template = entry[..end].to_vec();
                        template.extend(fnv(&entry[..end]).to_le_bytes());
                        files.write(&template_name, &template)?;
                    }
                    metadata_names.push(template_name);
                    for full in [true, false] {
                        if full || engine.ferroscript_has_quick_compiler() {
                            native(
                                script_record::native_name(engine, &entry[..end], full).unwrap(),
                                &mut || prepare_tier0_entry(engine, &runtime, full),
                            )?;
                        }
                    }
                    if variant == Variant::Script {
                        let (_, current) = unit_tokens().unwrap();
                        let name = format!(
                            "runtime-tier0-shell-v1{current}-{:03x}-{:016x}.cwasm",
                            option_bits(options),
                            engine_hash(engine)
                        );
                        native(name, &mut || {
                            tier0_program_shell_with_runtime(engine, options, Some(&runtime))
                        })?;
                    }
                    native(
                        private_runtime_name(engine, variant, options, &runtime.manifest.id)
                            .unwrap(),
                        &mut || {
                            runtime_module_bytes(
                                engine,
                                variant,
                                options,
                                &runtime.manifest.id,
                                || runtime_image(&runtime)?.bytes(runtime.manifest.wasm_check),
                            )
                        },
                    )?;
                    metadata_names.extend([raw, manifest]);
                }
                for spec in linked_engine_specs() {
                    native(
                        private_engine_name(engine, spec).context("engine cache identity")?,
                        &mut || cached_engine_module(engine, spec),
                    )?;
                }
                for (part, &key) in crate::intl_partition::NAMES.iter().enumerate().skip(1) {
                    native(
                        private_engine_part_name(engine, key, intl_partitions::HASHES[part])
                            .context("Intl engine cache identity")?,
                        &mut || cached_intl_module(engine, part),
                    )?;
                }
                for parts in intl_warm_batches() {
                    native(
                        private_intl_batch_name(engine, parts).context("Intl batch cache identity")?,
                        &mut || cached_intl_batch(engine, parts),
                    )?;
                }
                Ok(())
            })?;
            report.restored.retain(|name| !compiled.contains(name));
            report.skipped.retain(|name| !compiled.contains(name));
            report.compiled = compiled;
            names.extend(metadata_names);
            names.sort();
            names.dedup();
            ensure!(names.len() <= 128, "too many precompiled cache entries");
            ensure!(
                names
                    .iter()
                    .all(|name| files.open_file(name, NATIVE_LIMIT).is_some()),
                "cache evicted an artifact during warm-up; reduce target count"
            );
            files.write(&receipt, &serde_json::to_vec(&names)?)?;
            Ok(report)
        })
    }
    #[cfg(not(unix))]
    {
        let _ = (engine, targets);
        anyhow::bail!("private runtime precompile currently requires Unix")
    }
}
