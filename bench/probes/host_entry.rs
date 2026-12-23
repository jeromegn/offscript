//! Linux host-entry microbenchmark. Compilation and setup are outside the counter.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Result, ensure};
use offscript::{
    embedding,
    units::{self, Variant},
};
use std::hint::black_box;
use wasmtime::{Caller, ExportKey, RootScope};
#[path = "tier0/instructions.rs"]
mod instructions;
use instructions::Instructions;
use support::{Host, error, linker};
use wasmtime::{Engine, ExternType, Instance, Linker, Module, Store, Val};

fn runtime(engine: &Engine, variant: Variant) -> Result<(Module, Linker<Host>)> {
    let runtime = units::runtime(variant, Default::default())?;
    let module = units::runtime_module(
        engine,
        variant,
        Default::default(),
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    let mut linker = linker(engine)?;
    linker
        .alias(
            "wasi_snapshot_preview1",
            "fd_write",
            "bowser_console_v1",
            "fd_write",
        )
        .map_err(error)?;
    for import in module.imports() {
        if !matches!(import.module(), "bowser_document_v1" | "bowser_page_io_v1") {
            continue;
        }
        let name = import.name();
        let ExternType::Func(ty) = import.ty() else {
            anyhow::bail!("unexpected Browser import {name}")
        };
        let value = if name == "trusted_script_next" { -1 } else { 0 };
        linker
            .func_new(import.module(), name, ty, move |_, _, results| {
                if let Some(result) = results.first_mut() {
                    *result = Val::I32(value);
                }
                Ok(())
            })
            .map_err(error)?;
    }

    Ok((module, linker))
}

fn command(store: &mut Store<Host>, source: &str) -> Result<wasmtime::Func> {
    let unit = embedding::compile_script_unit(&mut *store, source)?;
    let module = units::script_module(store.engine(), &unit.wasm, true)?;
    embedding::link_script_unit(store, &unit, &module)
}
fn main() -> Result<()> {
    offscript::target::on_compiler_thread("host-entry", |_| run())
}

#[inline(never)]
fn trace_start() {
    unsafe {
        std::arch::asm!("nop", options(nostack));
    }
}
#[inline(never)]
fn trace_end() {
    unsafe {
        std::arch::asm!("nop", "nop", options(nostack));
    }
}

fn trace(name: &str, mut op: impl FnMut()) {
    if std::env::var("HOST_TRACE").as_deref() == Ok(name) {
        eprintln!(
            "TRACE {} {:x} {:x}",
            // Thread id for perf attach; Linux-only (0 elsewhere).
            {
                #[cfg(target_os = "linux")]
                let tid = unsafe { libc::syscall(libc::SYS_gettid) } as i64;
                #[cfg(not(target_os = "linux"))]
                let tid = 0i64;
                tid
            },
            trace_start as *const () as usize,
            trace_end as *const () as usize
        );
        let mut go = String::new();
        std::io::stdin().read_line(&mut go).unwrap();
        trace_start();
        op();
        trace_end();
    }
}

fn measure(pmu: &Instructions, name: &str, iterations: usize, mut op: impl FnMut()) {
    if std::env::var("HOST_ROWS").is_ok_and(|rows| !rows.split(',').any(|r| r == name)) {
        return;
    }
    for _ in 0..10 {
        op();
    }
    trace(name, &mut op);
    if std::env::var_os("HOST_TIME").is_some() {
        for _ in 0..5 {
            let start = std::time::Instant::now();
            for _ in 0..iterations {
                op();
            }
            eprintln!(
                "ns,{name},{:.2}",
                start.elapsed().as_nanos() as f64 / iterations as f64
            );
        }
    }
    for _ in 0..3 {
        let start = pmu.read();
        for _ in 0..iterations {
            op();
        }
        println!(
            "{name},{:.2}",
            (pmu.read() - start) as f64 / iterations as f64
        );
    }
}

fn run() -> Result<()> {
    use anyhow::Context;
    let epoch = std::env::var_os("HOST_EPOCH").is_some();
    let mut config = offscript::runtime_config();
    let fuel = std::env::var_os("HOST_FUEL").is_some();
    config.epoch_interruption(epoch).consume_fuel(fuel);
    let engine = Engine::new(&config).map_err(error)?;
    let (module, mut linker) = runtime(&engine, Variant::Browser)?;
    let mut s = Store::new(&engine, Host::default());
    if fuel {
        s.set_fuel(u64::MAX / 4).map_err(error)?;
    }
    s.set_epoch_deadline(1);
    if epoch {
        s.epoch_deadline_callback(|_| Ok(wasmtime::UpdateDeadline::Continue(1)));
    }
    offscript::configure_gc_heap(&mut s);
    let rt = linker.instantiate(&mut s, &module).map_err(error)?;
    embedding::enable_dynamic(&mut s, rt, Variant::Browser, Default::default())?;
    rt.get_typed_func::<(), ()>(&mut s, "func/fs_runtime_start")
        .map_err(error)?
        .call(&mut s, ())
        .map_err(error)?;
    rt.get_typed_func::<(), i32>(&mut s, "page_init")
        .map_err(error)?
        .call(&mut s, ())
        .map_err(error)?;
    let mut out = [Val::null_any_ref()];
    let init = command(
        &mut s,
        "function __offscriptJobs(){__fsDrain()} function listener(){return 7} listener;",
    )?;
    init.call(&mut s, &[], &mut out).map_err(error)?;
    fn listener(s: &mut Store<Host>, rt: Instance) -> Result<Val> {
        let ptr = rt
            .get_typed_func::<i32, i32>(&mut *s, "page_alloc")
            .map_err(error)?
            .call(&mut *s, 8)
            .map_err(error)?;
        rt.get_memory(&mut *s, "memory")
            .unwrap()
            .write(&mut *s, ptr as usize, b"listener")?;
        let mut out = [Val::null_any_ref()];
        rt.get_func(&mut *s, "func/br_decode")
            .unwrap()
            .call(&mut *s, &[Val::I32(ptr), Val::I32(8)], &mut out)
            .map_err(error)?;
        let global = rt
            .get_global(&mut *s, "global/global_this")
            .unwrap()
            .get(&mut *s);
        rt.get_func(&mut *s, "func/get_property_value_str")
            .unwrap()
            .call(s, &[global, out[0]], &mut out)
            .map_err(error)?;
        Ok(out[0])
    }
    let local = listener(&mut s, rt)?;
    let realm_counter = Instructions::open()?;
    let realm_before = realm_counter.read();
    let child = embedding::create_realm(&mut s, rt, 7)?;
    eprintln!(
        "create-realm: {} instructions (runtime creation)",
        realm_counter.read() - realm_before
    );
    let ptr = rt
        .get_typed_func::<i32, i32>(&mut s, "page_alloc")
        .map_err(error)?
        .call(&mut s, 6)
        .map_err(error)?;
    rt.get_memory(&mut s, "memory")
        .unwrap()
        .write(&mut s, ptr as usize, b"Object")?;
    rt.get_func(&mut s, "func/br_decode")
        .unwrap()
        .call(&mut s, &[Val::I32(ptr), Val::I32(6)], &mut out)
        .map_err(error)?;
    let property = rt.get_func(&mut s, "func/get_property_value_str").unwrap();
    property
        .call(&mut s, &[Val::AnyRef(child), out[0]], &mut out)
        .map_err(error)
        .context("child Object")?;
    let enter = rt.get_func(&mut s, "func/fs_realm_enter_probe").unwrap();
    let restore = rt.get_func(&mut s, "func/fs_realm_restore").unwrap();
    enter.call(&mut s, &[out[0]], &mut out).map_err(error)?;
    let parent = out;
    let func = command(&mut s, "function listener(){return 7} listener;")?;
    func.call(&mut s, &[], &mut out).map_err(error)?;
    let foreign = listener(&mut s, rt)?;
    restore.call(&mut s, &parent, &mut []).map_err(error)?;
    ensure!(embedding::current_realm_id(&mut s, rt)? == 0);
    let a0 = rt.get_func(&mut s, "func/create_arguments_0").unwrap();
    a0.call(&mut s, &[], &mut out).map_err(error)?;
    let args = out[0];
    const CALL: ExportKey = ExportKey::new("func/call_function");
    const JOBS: ExportKey = ExportKey::new("page_jobs");
    const ENTER: ExportKey = ExportKey::new("func/fs_realm_enter_probe");
    const RESTORE: ExportKey = ExportKey::new("func/fs_realm_restore");
    const G: ExportKey = ExportKey::new("global/fs_first_realm_host_id");
    let pmu = Instructions::open()?;
    trace("prepare-store", || {
        // Trace the first installation. A separate invocation supplies the PMU total.
        black_box(embedding::PageEntry::new(&mut s, rt).unwrap());
    });
    let setup_start = std::time::Instant::now();
    let setup_before = pmu.read();
    let page_entry = rt
        .get_func(&mut s, "page_call_listener")
        .map(|_| embedding::PageEntry::new(&mut s, rt))
        .transpose()
        .map_err(error)?;
    let setup_instructions = pmu.read() - setup_before;
    let setup_time = setup_start.elapsed();
    if page_entry.is_some() {
        eprintln!(
            "prepare: {setup_instructions} instructions, {setup_time:?}, PageEntry={} B, ListenerList={} B",
            std::mem::size_of::<embedding::PageEntry>(),
            std::mem::size_of::<embedding::ListenerList>()
        );
    }
    if std::env::var_os("HOST_SETUP").is_some() {
        // A second initialized instance of the very same compiled Module.
        // Keep instantiation outside each setup counter.
        for split in [false, true] {
            let mut other = Store::new(&engine, Host::default());
            if fuel {
                other.set_fuel(u64::MAX / 4).map_err(error)?;
            }
            other.set_epoch_deadline(1);
            if epoch {
                other.epoch_deadline_callback(|_| Ok(wasmtime::UpdateDeadline::Continue(1)));
            }
            offscript::configure_gc_heap(&mut other);
            let instance = linker.instantiate(&mut other, &module).map_err(error)?;
            embedding::enable_dynamic(&mut other, instance, Variant::Browser, Default::default())?;
            instance
                .get_typed_func::<(), ()>(&mut other, "func/fs_runtime_start")
                .map_err(error)?
                .call(&mut other, ())
                .map_err(error)?;
            instance
                .get_typed_func::<(), i32>(&mut other, "page_init")
                .map_err(error)?
                .call(&mut other, ())
                .map_err(error)?;
            if split {
                let before = pmu.read();
                wasmtime::offscript::prepare_realm_transfers(&mut other, instance)
                    .map_err(error)?;
                eprintln!("prepare-bank: {} instructions", pmu.read() - before);
            }
            if !split {
                trace("prepare-shared", || {
                    black_box(embedding::PageEntry::new(&mut other, instance).unwrap());
                });
            }
            let before = pmu.read();
            let prepared = embedding::PageEntry::new(&mut other, instance).map_err(error)?;
            black_box(&prepared);
            eprintln!(
                "prepare-{}: {} instructions",
                if split { "remaining" } else { "shared" },
                pmu.read() - before
            );
        }
    }
    if let Some(slot) = rt.get_global(&mut s, "page_bank_transfer") {
        if std::env::var_os("HOST_PORTABLE_BANK").is_some() {
            slot.set(&mut s, Val::FuncRef(None)).map_err(error)?;
        }
        eprintln!(
            "bulk realm transfers {}",
            slot.get(&mut s).unwrap_funcref().is_some()
        );
    }
    let n = std::env::var("HOST_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20000);
    let jobs = rt
        .get_cached_typed_func::<(), i32>(&mut s, JOBS)
        .map_err(error)?;
    let noop = rt
        .get_typed_func::<(), i64>(&mut s, "page_heap_stats")
        .map_err(error)?;
    let call = rt.get_cached_func(&mut s, CALL).unwrap();
    measure(&pmu, "scalar-noop", n, || {
        black_box(noop.call(&mut s, ()).unwrap());
    });
    measure(&pmu, "cached-typed-jobs", n, || {
        black_box(
            rt.get_cached_typed_func::<(), i32>(&mut s, JOBS)
                .unwrap()
                .call(&mut s, ())
                .unwrap(),
        );
    });
    measure(&pmu, "resolved-jobs", n, || {
        black_box(jobs.call(&mut s, ()).unwrap());
    });
    for (name, target) in [("same", local), ("child", foreign)] {
        measure(&pmu, &format!("switch-{name}"), n, || {
            let mut scope = RootScope::new(&mut s);
            rt.get_cached_func(&mut scope, ENTER)
                .unwrap()
                .call(&mut scope, &[target], &mut out)
                .unwrap();
            rt.get_cached_func(&mut scope, RESTORE)
                .unwrap()
                .call(&mut scope, &out, &mut [])
                .unwrap();
        });
        for count in [1usize, 5, 100] {
            measure(
                &pmu,
                &format!("host-calls-{name}-{count}"),
                n / count,
                || {
                    let mut scope = RootScope::new(&mut s);
                    for _ in 0..count {
                        rt.get_cached_func(&mut scope, CALL)
                            .unwrap()
                            .call(
                                &mut scope,
                                &[target, Val::null_any_ref(), args, Val::null_any_ref()],
                                &mut out,
                            )
                            .unwrap();
                    }
                    black_box(out[0]);
                },
            );
        }
        measure(&pmu, &format!("resolved-call-{name}"), n, || {
            let mut scope = RootScope::new(&mut s);
            call.call(
                &mut scope,
                &[target, Val::null_any_ref(), args, Val::null_any_ref()],
                &mut out,
            )
            .unwrap();
        });
    }
    let scalar = rt.get_func(&mut s, "func/fs_call_scalar").unwrap();
    linker.define(&s, "probe", "call", scalar).map_err(error)?;
    let batch = Module::new(&engine,r#"(module
      (import "probe" "call" (func $call (param anyref anyref anyref anyref anyref anyref i32 anyref) (result anyref)))
      (func (export "dispatch") (param $listener anyref) (param $n i32)
        loop $again local.get $listener ref.null any ref.null any ref.null any ref.null any ref.null any i32.const 0 ref.null any call $call drop
        local.get $n i32.const 1 i32.sub local.tee $n br_if $again end))"#).map_err(error)?;
    let batch = linker
        .instantiate(&mut s, &batch)
        .map_err(error)?
        .get_typed_func::<(Option<wasmtime::Rooted<wasmtime::AnyRef>>, i32), ()>(&mut s, "dispatch")
        .map_err(error)?;
    for (name, target) in [("same", local), ("child", foreign)] {
        for count in [1, 5, 100] {
            measure(
                &pmu,
                &format!("guest-batch-{name}-{count}"),
                n / count,
                || {
                    batch
                        .call(&mut s, (target.unwrap_anyref().copied(), count as i32))
                        .unwrap();
                },
            );
        }
    }
    if let Some(entry) = &page_entry {
        if fuel {
            let enqueue = command(&mut s, "queueMicrotask(listener);")?;
            for work in [false, true] {
                if work {
                    enqueue.call(&mut s, &[], &mut out).map_err(error)?;
                }
                let before = s.get_fuel().map_err(error)?;
                entry.drain_jobs(&mut s).map_err(error)?;
                eprintln!(
                    "drain fuel (queued={work}): {}",
                    before - s.get_fuel().map_err(error)?
                );
            }
            for (label, function) in [("same", local), ("child", foreign)] {
                let before = s.get_fuel().map_err(error)?;
                let previous = entry
                    .enter_realm(&mut s, *function.unwrap_anyref().unwrap())
                    .map_err(error)?;
                let selected = s.get_fuel().map_err(error)?;
                entry.restore_realm(&mut s, previous).map_err(error)?;
                eprintln!(
                    "realm fuel ({label}): enter={} restore={}",
                    before - selected,
                    selected - s.get_fuel().map_err(error)?
                );
            }
        }
        measure(&pmu, "direct-drain", n, || {
            entry.drain_jobs(&mut s).unwrap()
        });
        if std::env::var_os("HOST_JOB_ROW").is_some() {
            let enqueue = command(&mut s, "queueMicrotask(listener);")?;
            let mut queue = || enqueue.call(&mut s, &[], &mut out).unwrap();
            queue();
            trace("nonempty-drain", || entry.drain_jobs(&mut s).unwrap());
            entry.drain_jobs(&mut s).unwrap();
            let mut costs = Vec::new();
            let mut clocks = Vec::new();
            for _ in 0..1000 {
                enqueue.call(&mut s, &[], &mut out).unwrap();
                let before = pmu.read();
                entry.drain_jobs(&mut s).unwrap();
                costs.push(pmu.read() - before);
                let before = pmu.read();
                clocks.push(pmu.read() - before);
            }
            costs.sort_unstable();
            clocks.sort_unstable();
            println!("nonempty-drain,{}", costs[500] - clocks[500]);
        }
        for (name, target) in [("same", local), ("child", foreign)] {
            let target = *target.unwrap_anyref().unwrap();
            measure(&pmu, &format!("page-switch-{name}"), n, || {
                let mut scope = RootScope::new(&mut s);
                let previous = entry.enter_realm(&mut scope, target).unwrap();
                entry.restore_realm(&mut scope, previous).unwrap();
            });
            measure(&pmu, &format!("page-i32-{name}"), n, || {
                black_box(entry.call_i32(&mut s, target).unwrap());
            });
            measure(&pmu, &format!("notify-{name}"), n, || {
                entry.notify(&mut s, target).unwrap()
            });
            measure(&pmu, &format!("page-call-{name}"), n, || {
                let mut scope = RootScope::new(&mut s);
                black_box(entry.call(&mut scope, target, None, None).unwrap());
            });
            for count in [1, 5, 100] {
                let listeners = entry
                    .listeners(&mut s, &vec![target; count])
                    .map_err(error)?;
                measure(&pmu, &format!("list-{name}-{count}"), n / count, || {
                    listeners.dispatch(&mut s, None, None).unwrap()
                });
                if std::env::var_os("HOST_EVENT_ARGS").is_some() {
                    // Distinct object identities exercise both reference lanes;
                    // the trivial listener deliberately reads neither object.
                    let parent = rt
                        .get_global(&mut s, "global/global_this")
                        .unwrap()
                        .get(&mut s);
                    let receiver = parent.unwrap_anyref().copied();
                    measure(
                        &pmu,
                        &format!("list-refs-{name}-{count}"),
                        n / count,
                        || listeners.dispatch(&mut s, receiver, Some(child)).unwrap(),
                    );
                }
            }
        }
    }
    linker
        .func_wrap("probe", "read", |mut c: Caller<'_, Host>| -> i64 {
            c.get_cached_export(G)
                .unwrap()
                .into_global()
                .unwrap()
                .get(&mut c)
                .unwrap_i64()
        })
        .map_err(error)?;
    let global = rt
        .get_global(&mut s, "global/fs_first_realm_host_id")
        .unwrap();
    linker.define(&s, "probe", "g", global).map_err(error)?;
    let wrapper=Module::new(&engine,r#"(module
      (import "probe" "read" (func $read (result i64)))
      (import "probe" "g" (global $g (mut i64))) (export "global/fs_first_realm_host_id" (global $g))
      (func (export "run") (result i64) call $read))"#).map_err(error)?;
    let wrapper = linker.instantiate(&mut s, &wrapper).map_err(error)?;
    let read = wrapper
        .get_typed_func::<(), i64>(&mut s, "run")
        .map_err(error)?;
    measure(&pmu, "host-import-global", n, || {
        black_box(read.call(&mut s, ()).unwrap());
    });
    Ok(())
}
