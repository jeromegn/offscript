//! Linux instruction and memory probe for Browser Store script-unit churn.
#[path = "tier0/support.rs"]
mod support;

use anyhow::{Result, ensure};
use ferroscript::{embedding, lazy::LazyOptions, units::{self, Variant}};
use std::{os::fd::{AsRawFd, FromRawFd, OwnedFd}, time::Instant};
use support::{Host, error, linker};
use wasmtime::{Engine, ExternType, Global, GlobalType, Instance, Module, Mutability, RootScope, Store, Val, ValType};

struct Instructions(OwnedFd);

impl Instructions {
    fn open() -> Result<Self> {
        let mut attr = [0u64; 8];
        attr[0] = 64u64 << 32;
        attr[1] = 1; // PERF_COUNT_HW_INSTRUCTIONS
        attr[5] = (1 << 5) | (1 << 6); // exclude kernel and hypervisor
        let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 8) };
        ensure!(fd >= 0, "perf_event_open: {}", std::io::Error::last_os_error());
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd as i32) }))
    }

    fn read(&self) -> u64 {
        let mut bytes = [0; 8];
        assert_eq!(unsafe { libc::read(self.0.as_raw_fd(), bytes.as_mut_ptr().cast(), 8) }, 8);
        u64::from_ne_bytes(bytes)
    }
}

fn rss_anon() -> usize {
    std::fs::read_to_string("/proc/self/status").unwrap().lines()
        .find_map(|line| line.strip_prefix("RssAnon:"))
        .unwrap().split_whitespace().next().unwrap().parse().unwrap()
}

fn collect(store: &mut Store<Host>, counter: &Instructions) -> Result<(u64, u128)> {
    let mut samples = [(0, 0); 9];
    for sample in &mut samples {
        let start = Instant::now();
        let before = counter.read();
        store.gc(None).map_err(error)?;
        *sample = (counter.read() - before, start.elapsed().as_nanos());
    }
    let mut elapsed = samples.map(|(_, ns)| ns);
    elapsed.sort_unstable();
    samples.sort_unstable();
    Ok((samples[4].0, elapsed[4]))
}

fn browser(engine: &Engine) -> Result<(Store<Host>, Instance)> {
    let runtime = units::runtime(Variant::Browser, Default::default())?;
    let module = units::runtime_module(engine, Variant::Browser, Default::default(), &runtime.manifest.id,
        || Ok(runtime.wasm.clone()))?;
    let mut linker = linker(engine)?;
    linker.alias("wasi_snapshot_preview1", "fd_write", "bowser_console_v1", "fd_write").map_err(error)?;
    for import in module.imports() {
        if !matches!(import.module(), "bowser_document_v1" | "bowser_page_io_v1") {
            continue;
        }
        let name = import.name();
        let ExternType::Func(ty) = import.ty() else { anyhow::bail!("unexpected Browser import {name}") };
        let value = if name == "trusted_script_next" { -1 } else { 0 };
        linker.func_new(import.module(), name, ty, move |_, _, results| {
            if let Some(result) = results.first_mut() {
                *result = Val::I32(value);
            }
            Ok(())
        }).map_err(error)?;
    }
    let mut store = Store::new(engine, Host::default());
    ferroscript::configure_gc_heap(&mut store);
    let instance = linker.instantiate(&mut store, &module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Browser, Default::default())?;
    instance.get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start").map_err(error)?
        .call(&mut store, ()).map_err(error)?;
    instance.get_typed_func::<(), i32>(&mut store, "page_init").map_err(error)?
        .call(&mut store, ()).map_err(error)?;
    Ok((store, instance))
}

fn relocation_count(module: &Module) -> usize {
    module.imports().filter(|i| i.module() == "ferroscript:unit" && matches!(i.ty(), ExternType::Global(_))).count()
}

fn native_suite(
    engine: &Engine, sources: &[String],
) -> Result<(Vec<(embedding::ScriptUnit, Module)>, &'static str)> {
    use sha2::{Digest, Sha256};
    let cache = std::env::var_os("FERROSCRIPT_LINK_PROBE_CACHE").map(std::path::PathBuf::from);
    let mut loaded_all = cache.is_some();
    let mut units = Vec::with_capacity(sources.len());
    for source in sources {
        let paths = cache.as_ref().map(|cache| {
            let stem = cache.join(format!("{:x}", Sha256::digest(source)));
            (stem.with_extension("wasm"), stem.with_extension("link"), stem.with_extension("cwasm"))
        });
        if let Some((wasm, link, native)) = &paths
            && wasm.is_file() && link.is_file() && native.is_file()
        {
            let unit = embedding::ScriptUnit::restore(std::fs::read(wasm)?, &std::fs::read(link)?)?;
            // SAFETY: the probe's private cache only contains artifacts it
            // serialized for this Engine. Bytes are read before deserializing.
            let module = unsafe { Module::deserialize(engine, std::fs::read(native)?) }.map_err(error)?;
            units.push((unit, module));
        } else {
            loaded_all = false;
            let snapshot = embedding::ScriptSnapshot::independent(Variant::Browser, Default::default(), source.clone());
            let unit = embedding::compile_script_snapshot(&snapshot)?;
            let module = units::quick_module(engine, &unit.wasm)?;
            units.push((unit, module));
        }
    }
    Ok((units, if loaded_all { "cache-hit" } else { "cold" }))
}

fn save_native_suite(sources: &[String], units: &[(embedding::ScriptUnit, Module)]) -> Result<()> {
    use sha2::{Digest, Sha256};
    let Some(cache) = std::env::var_os("FERROSCRIPT_LINK_PROBE_CACHE") else { return Ok(()) };
    let cache = std::path::PathBuf::from(cache);
    for (source, (unit, module)) in sources.iter().zip(units) {
        let stem = cache.join(format!("{:x}", Sha256::digest(source)));
        std::fs::write(stem.with_extension("wasm"), &unit.wasm)?;
        std::fs::write(stem.with_extension("link"), unit.link_metadata()?)?;
        std::fs::write(stem.with_extension("cwasm"), module.serialize().map_err(error)?)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("link-globals", |_| run())
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "eager".into());
    let rounds = args.next().map_or(Ok(320), |s| s.parse::<u64>())?;
    let width = args.next().map_or(Ok(0), |s| s.parse::<usize>())?;
    ensure!(rounds > 0, "round count must be positive");
    ensure!(matches!(mode.as_str(), "eager" | "interpreter" | "tier2" | "position" | "scalar"),
        "unknown mode {mode}");
    let source_file = args.next().unwrap_or_else(|| "target/link-globals/receipt/payload.js".into());
    let mut config = ferroscript::runtime_config();
    config.collector(wasmtime::Collector::Generational)
        .compiler_inlining(wasmtime::Inlining::No)
        .gc_heap_initial_size(1 << 20);
    let engine = Engine::new(&config).map_err(error)?;
    let (mut store, runtime) = browser(&engine)?;
    let counter = Instructions::open()?;
    if mode == "scalar" {
        let ty = GlobalType::new(ValType::I32, Mutability::Const);
        let mut count = 0;
        for target in [0, 7_755, 155_391, 320 * 7_755] {
            for i in count..target {
                Global::new(&mut store, ty.clone(), Val::I32(i)).map_err(error)?;
            }
            count = target;
            let (instructions, ns) = collect(&mut store, &counter)?;
            println!("scalar,{count},{instructions},{ns},{},{}", rss_anon(), store.gc_heap_allocated_bytes());
        }
        return Ok(());
    }

    let payload = std::fs::read_to_string(source_file)?;
    let payload = payload.replace("16000", "16").replace("15999", "15");
    let mut sources = [
        format!("var location={{search:'?mode=cleared'}};{payload}"),
        "if (typeof readPayload !== 'object') throw Error('payload still live');".into(),
        "if (typeof payload !== 'object' || payload.length !== 0) throw Error('not cleared');".into()
    ];
    for (unit, source) in sources.iter_mut().enumerate() {
        for i in 0..width {
            use std::fmt::Write;
            writeln!(source, "if (({{name{unit}_{i}: {i}}}).name{unit}_{i} !== {i}) throw 99;")?;
        }
    }
    let start = counter.read();
    let started = Instant::now();
    let mut units = Vec::new();
    let mut lazy_units = Vec::new();
    let policy = LazyOptions { tier_threshold: Some(if mode == "tier2" { 2 } else { u32::MAX }), batch_bytes: 1, ..Default::default() };
    let phase = if mode == "eager" {
        let (compiled, phase) = native_suite(&engine, &sources)?;
        units = compiled;
        phase
    } else if mode != "position" {
        for source in &sources {
            let snapshot = embedding::LazyScriptSnapshot::independent(Variant::Browser, Default::default(), source.clone(), 0, policy.clone());
            let unit = embedding::compile_lazy_script_snapshot(&snapshot)?;
            let module = units::quick_module(&engine, &unit.unit.wasm)?;
            lazy_units.push((unit, module));
        }
        "cold"
    } else {
        "positional"
    };
    let preparation_instructions = counter.read() - start;
    let preparation_ns = started.elapsed().as_nanos();
    let constants: usize = units.iter().map(|(_, m)| relocation_count(m))
        .chain(lazy_units.iter().map(|(_, m)| relocation_count(m))).sum();
    eprintln!("prepare,{phase},{mode},{width},{constants},{preparation_instructions},{preparation_ns}");
    if mode == "eager" && phase == "cold" {
        save_native_suite(&sources, &units)?;
    }
    let enter = runtime.get_func(&mut store, "func/fs_realm_enter_probe").unwrap();
    let restore = runtime.get_func(&mut store, "func/fs_realm_restore").unwrap();
    let property = runtime.get_func(&mut store, "func/get_property_value_str").unwrap();
    let key_bytes = b"Object";
    let key_pos = runtime.get_typed_func::<i32, i32>(&mut store, "page_alloc").map_err(error)?
        .call(&mut store, key_bytes.len() as i32).map_err(error)?;
    runtime.get_memory(&mut store, "memory").unwrap()
        .write(&mut store, key_pos as usize, key_bytes)?;
    let mut result = [Val::null_any_ref()];
    runtime.get_func(&mut store, "func/br_decode").unwrap()
        .call(&mut store, &[Val::I32(key_pos), Val::I32(key_bytes.len() as i32)], &mut result).map_err(error)?;
    let key = result[0];
    let bootstrap = embedding::compile_script_unit(&mut store, "function __ferroJobs() { __fsDrain(); }")?;
    let module = units::quick_module(&engine, &bootstrap.wasm)?;
    let entry = embedding::link_script_unit(&mut store, &bootstrap, &module)?;
    entry.call(&mut store, &[], &mut [Val::null_any_ref()]).map_err(error)?;
    let jobs = runtime.get_typed_func::<(), i32>(&mut store, "page_jobs").map_err(error)?;
    let first = wasmtime::ferroscript::instance_retention_statistics(&store);
    eprintln!("initial,{},{},{}", first.host_globals, first.host_global_bytes, first.instances);
    let mut links = Vec::with_capacity(rounds as usize);
    for round in 1..=rounds {
        let mut link_instructions = 0;
        {
            let mut scope = RootScope::new(&mut store);
            let child = embedding::create_realm(&mut scope, runtime, 1000 + round)?;
            let mut object = [Val::null_any_ref()];
            property.call(&mut scope, &[Val::AnyRef(child), key], &mut object).map_err(error)?;
            let mut parent = [Val::null_any_ref()];
            enter.call(&mut scope, &object, &mut parent).map_err(error)?;
            if mode == "eager" {
                for (unit, module) in &units {
                    let before = counter.read();
                    let entry = embedding::link_script_unit(&mut scope, unit, module)?;
                    link_instructions += counter.read() - before;
                    entry.call(&mut scope, &[], &mut [Val::null_any_ref()]).map_err(error)?;
                }
            } else if mode == "position" {
                for source in &sources {
                    let before = counter.read();
                    let unit = embedding::compile_script_unit(&mut scope, source)?;
                    let module = units::quick_module(&engine, &unit.wasm)?;
                    let entry = embedding::link_script_unit(&mut scope, &unit, &module)?;
                    link_instructions += counter.read() - before;
                    entry.call(&mut scope, &[], &mut [Val::null_any_ref()]).map_err(error)?;
                }
            } else {
                for (unit, module) in &lazy_units {
                    let before = counter.read();
                    let entry = embedding::link_lazy_script_unit(&mut scope, unit, module)?;
                    link_instructions += counter.read() - before;
                    entry.call(&mut scope, &[], &mut [Val::null_any_ref()]).map_err(error)?;
                }
            }
            restore.call(&mut scope, &parent, &mut []).map_err(error)?;
        }
        embedding::finish_tier_up(&mut store)?;
        ensure!(jobs.call(&mut store, ()).map_err(error)? == 0, "page jobs");
        // No native entry handles survive this round.
        let retired = unsafe { embedding::release_unused_script_units(&mut store)? };
        links.push(link_instructions);
        if matches!(round, 1 | 20 | 80 | 160 | 320) || round == rounds {
            let (instructions, ns) = collect(&mut store, &counter)?;
            let stats = wasmtime::ferroscript::instance_retention_statistics(&store);
            println!("round,{mode},{round},{},{},{},{},{retired},{instructions},{ns},{},{}",
                stats.host_globals, stats.host_global_bytes, stats.instances, store.gc_heap_allocated_bytes(), rss_anon(), link_instructions);
        }
    }
    links.sort_unstable();
    eprintln!("median-link,{mode},{}", links[links.len() / 2]);
    Ok(())
}
