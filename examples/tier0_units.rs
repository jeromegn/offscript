//! Two fresh realms, changing only inline data on the second visit.
#[path = "../bench/tier0/counters.rs"]
mod counters;
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{embedding, lazy::LazyOptions, units::{self, Variant}};
use std::time::Instant;
use support::{Host, error, linker};
use wasmtime::{Engine, Module, Store, Val};

fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("tier0-units", |_| run())
}
fn native(engine: &Engine, wasm: &[u8], quick: bool) -> Result<Module> {
    if quick { units::quick_module(engine, wasm) } else { Module::new(engine, wasm).map_err(error) }
}
fn start(engine: &Engine, runtime: &Module, bootstrap: &Module) -> Result<(Store<Host>, wasmtime::Instance)> {
    let mut host = Host::default();
    host.state.enable_lazy_profiling(true);
    let mut store = Store::new(engine, host);
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) = units::instantiate(&mut store, &linker(engine)?, runtime, bootstrap).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, Default::default())?;
    ensure!(unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run").map_err(error)?.call(&mut store, ()).map_err(error)? == 0, "bootstrap failed");
    Ok((store, instance))
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args.get(1).context("combined|independent shim.js base.js")?;
    let quick = std::env::var("PROBE_CONFIG").as_deref() == Ok("quick");
    let phase = std::env::var("PROBE_PHASE").unwrap_or_default();
    let mut counters = counters::Counters::open()?;
    let shim = std::fs::read_to_string(args.get(2).context("shim")?)?;
    let base = std::fs::read_to_string(args.get(3).context("base")?)?;
    let threshold = ferroscript::tier0::threshold()?.unwrap_or(10000);
    let lazy = LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() };
    ferroscript::set_wat_text(false);
    let mut config = ferroscript::runtime_config();
    config.gc_heap_initial_size(8 << 20);
    if quick {
        config.consume_fuel(false).epoch_interruption(true).compiler_inlining(wasmtime::Inlining::No)
            .gc_heap_initial_size(1 << 20).async_stack_size(8 << 20).max_wasm_stack(4 << 20)
            .ferroscript_quick_compiler(Some((wasmtime::OptLevel::None, wasmtime::RegallocAlgorithm::Backtracking)));
    }
    let engine = Engine::new(&config).map_err(error)?;
    let runtime = units::runtime(Variant::Script, Default::default())?;
    let runtime_module = units::runtime_module(&engine, Variant::Script, Default::default(), &runtime.manifest.id, || Ok(runtime.wasm.clone()))?;
    // Seed all fixed engines outside the counters, as in the shared-runtime
    // cold gate. Both measured Stores remain fresh and script-native cold.
    let seed = runtime.compile_lazy_program(&["new RegExp('x'); new Intl.NumberFormat('en').format(1); Temporal.Now.instant(); 'a'.normalize();", "__fsDrain();"], &lazy)?;
    start(&engine, &runtime_module, &native(&engine, &seed.wasm, quick)?)?;
    let empty = runtime.compile_lazy_program(&["", "__fsDrain();"], &lazy)?;
    let bootstrap = native(&engine, &empty.wasm, quick)?;
    let mut cached = Vec::<(embedding::LazyScriptUnit, Module)>::new();
    let mut rows = Vec::new();
    for visit in 0..2 {
        let label = if visit == 0 { "cold" } else { "warm" };
        counters.set(phase == label)?;
        let begin = Instant::now();
        let inline = format!("var inlineVisit = {visit}; function inlineProbe() {{ return inlineVisit; }} if(inlineProbe() !== {visit}) throw Error('inline'); print(typeof window + ',' + typeof yt + ',' + typeof _yt_player + ',' + typeof onYouTubePlayerReady + ',' + inlineVisit);\n");
        let mut units = Vec::new();
        let output;
        let profiles;
        if mode == "combined" {
            let source = format!("{shim}\n{base}\n{inline}");
            let now = Instant::now();
            let artifact = runtime.compile_lazy_program(&[&source, "__fsDrain();"], &lazy)?;
            let frontend = now.elapsed().as_secs_f64();
            let now = Instant::now();
            let module = native(&engine, &artifact.wasm, quick)?;
            let native_s = now.elapsed().as_secs_f64();
            let bytes = module.serialize().map_err(error)?.len();
            let now = Instant::now();
            let (mut store, _) = start(&engine, &runtime_module, &module)?;
            let execution = now.elapsed().as_secs_f64();
            output = String::from_utf8(store.data().output.clone())?;
            profiles = store.data_mut().state.take_lazy_profiles();
            units.push(serde_json::json!({"script":"combined", "frontend_s":frontend,"native_s":native_s,"link_execute_s":execution,"wasm_bytes":artifact.wasm.len(),"native_text_bytes":module.text().len(),"serialized_bytes":bytes}));
        } else {
            ensure!(mode == "independent", "unknown mode");
            let (mut store, _) = start(&engine, &runtime_module, &bootstrap)?;
            for (index, source) in [shim.as_str(), base.as_str(), inline.as_str()].into_iter().enumerate() {
                let now = Instant::now();
                let hit = visit != 0 && index != 2;
                if !hit {
                    let snapshot = embedding::LazyScriptSnapshot::independent(Variant::Script, Default::default(), source.into(), index, lazy.clone());
                    let unit = embedding::compile_lazy_script_snapshot(&snapshot)?;
                    let frontend = now.elapsed().as_secs_f64();
                    let now = Instant::now();
                    let module = native(&engine, &unit.unit.wasm, quick)?;
                    let native_s = now.elapsed().as_secs_f64();
                    let mut bytecode_region = 0;
                    let mut directory_bytes = 0;
                    let mut relocation_bytes = 0;
                    for section in wasmparser::Parser::new(0).parse_all(&unit.unit.wasm) {
                        if let wasmparser::Payload::CustomSection(section) = section? {
                            if matches!(section.name(), "ferroscript.tier0.link.v4" | "ferroscript.tier0.link.fixed.v4") {
                                let bytes = section.data();
                                let dir = u32::from_le_bytes(bytes[..4].try_into()?) as usize;
                                let count = u32::from_le_bytes(bytes[4..8].try_into()?) as usize;
                                directory_bytes = count * 4;
                                let records = &unit.unit.data[dir..dir + directory_bytes];
                                if let Some(first) = records.chunks_exact(4)
                                    .map(|word| u32::from_le_bytes(word.try_into().unwrap()) as usize)
                                    .filter(|&address| address != 0).min()
                                {
                                    bytecode_region = dir + unit.unit.data_start as usize - first;
                                }
                                relocation_bytes = bytes.len() - 8;
                            }
                        }
                    }
                    units.push(serde_json::json!({"script":index,"hit":false,"frontend_s":frontend,"native_s":native_s,"wasm_bytes":unit.unit.wasm.len(),"data_bytes":unit.unit.data.len(),"native_text_bytes":module.text().len(),"serialized_bytes":module.serialize().map_err(error)?.len(),"bytecode_region_bytes":bytecode_region,"directory_bytes":directory_bytes,"relocation_bytes":relocation_bytes}));
                    // Exercise the actual persisted-source metadata path.
                    let restored = embedding::LazyScriptUnit::restore(unit.unit.wasm.clone(), &unit.link_metadata()?, source)?;
                    if index < cached.len() { cached[index] = (restored, module); }
                    else { cached.push((restored, module)); }
                } else {
                    units.push(serde_json::json!({"script":index,"hit":true,"frontend_s":0,"native_s":0}));
                }
                let now = Instant::now();
                let (unit, module) = &cached[index];
                let entry = embedding::link_lazy_script_unit(&mut store, unit, module)?;
                let link = now.elapsed().as_secs_f64();
                let now = Instant::now();
                entry.call(&mut store, &[], &mut [Val::AnyRef(None)]).map_err(error)?;
                units.last_mut().unwrap()["link_s"] = link.into();
                units.last_mut().unwrap()["execute_s"] = now.elapsed().as_secs_f64().into();
            }
            output = String::from_utf8(store.data().output.clone())?;
            profiles = store.data_mut().state.take_lazy_profiles();
        }
        let elapsed = begin.elapsed().as_secs_f64();
        counters.set(false)?;
        ensure!(output == format!("object,object,object,undefined,{visit}\n"), "unexpected load output: {output}");
        rows.push(serde_json::json!({"visit":label,"seconds":elapsed,"units":units,"output":output,"tierups":profiles.len(),
            "native_compile_requests":profiles.len(),
            "compiled_descriptors":profiles.iter().map(|p|p.functions).sum::<usize>(),
            "translation_ms":profiles.iter().map(|p|p.translation_ms).sum::<f64>(),
            "native_ms":profiles.iter().map(|p|p.native_ms).sum::<f64>(),
            "link_ms":profiles.iter().map(|p|p.link_ms).sum::<f64>(),
            "compile_total_ms":profiles.iter().map(|p|p.total_ms).sum::<f64>()}));
    }
    println!("{}", serde_json::json!({"mode":mode,"quick":quick,"threshold":threshold,"visits":rows}));
    Ok(())
}
