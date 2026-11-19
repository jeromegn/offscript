//! Manual scheduler with one compiler, two fresh child realms, three turns per visit.
//! visit_tiers SOURCE.js TURN.js boundary|checkpoint same|fresh THRESHOLD [repetitions]
#[path = "tier0/instructions.rs"]
mod instructions;
#[path = "tier0/page.rs"]
mod page;
#[path = "tier0/support.rs"]
mod support;

use anyhow::{Context, Result, ensure};
use ferroscript::{
    embedding as e,
    lazy::LazyOptions,
    units::{self, Variant},
};
use std::{
    sync::{Arc, Mutex, OnceLock, mpsc},
    time::Instant,
};
use support::{Host, error};
use wasmtime::{AsContextMut, Engine, Instance, Linker, Module, Store, StoreContextMut, Val};

type Completion = (e::TierUpTicket, Result<e::CompiledTierUp>);
struct Scheduler {
    work: mpsc::Sender<e::TierUpRequest>,
    results: Mutex<mpsc::Receiver<Completion>>,
    outstanding: Mutex<Vec<e::TierUpTicket>>,
    wake: Arc<OnceLock<e::TierUpWake>>,
    start: Instant,
}
impl Scheduler {
    fn new(engine: Engine, start: Instant, delays: Vec<u64>) -> Result<(Arc<Self>, std::thread::JoinHandle<()>)> {
        let (work, rx) = mpsc::channel::<e::TierUpRequest>();
        let (done, results) = mpsc::channel();
        let wake = Arc::new(OnceLock::<e::TierUpWake>::new());
        let notify = wake.clone();
        let worker = std::thread::Builder::new()
            .name("visit-compiler".into())
            .spawn(move || {
                for (n, request) in rx.into_iter().enumerate() {
                    let ticket = request.ticket();
                    println!("worker,{ticket:?},{:.3}", ms(start));
                    if !delays.is_empty() {
                        std::thread::sleep(std::time::Duration::from_millis(delays[n % delays.len()]));
                    }
                    let mut compiled = false;
                    let result = request.compile(&engine, |engine, wasm, full| {
                        compiled = true;
                        let module = units::script_module(engine, wasm, full)?;
                        let image = module.image_range();
                        println!(
                            "image,{ticket:?},{:x},{:x}",
                            image.start.addr(),
                            image.end.addr()
                        );
                        Ok(module)
                    });
                    println!("done,{ticket:?},{:.3},{compiled}", ms(start));
                    if done.send((ticket, result)).is_err() {
                        break;
                    }
                    if let Some(wake) = notify.get() {
                        wake.notify();
                    }
                }
            })?;
        Ok((
            Arc::new(Self {
                work,
                results: Mutex::new(results),
                outstanding: Default::default(),
                wake,
                start,
            }),
            worker,
        ))
    }
    fn poll(&self, mut store: StoreContextMut<Host>, flush: bool) -> Result<()> {
        for cached in e::take_cached_tier_ups(&mut store, usize::MAX) {
            let ticket = cached.ticket();
            let installed = e::install_tier_up(&mut store, cached)?;
            println!("replay,{ticket:?},{:.3},{installed}", ms(self.start));
        }
        while let Ok((ticket, result)) = { self.results.lock().unwrap().try_recv() } {
            let installed = e::install_tier_up(&mut store, result?)?;
            self.outstanding.lock().unwrap().retain(|t| *t != ticket);
            println!("install,{ticket:?},{:.3},{installed}", ms(self.start));
        }
        let slots = if flush {
            usize::MAX
        } else {
            usize::from(self.outstanding.lock().unwrap().is_empty())
        };
        for r in e::take_tier_up_requests_limited(&mut store, slots)? {
            println!(
                "dispatch,{:?},{:.3},{:.3},{}",
                r.ticket(),
                r.opened_at()
                    .map_or(-1., |t| t.duration_since(self.start).as_secs_f64() * 1000.),
                ms(self.start),
                r.functions()
            );
            self.outstanding.lock().unwrap().push(r.ticket());
            self.work
                .send(r)
                .map_err(|_| anyhow::anyhow!("worker disconnected"))?;
        }
        Ok(())
    }
    fn cancel(&self, store: &mut impl AsContextMut<Data = Host>) -> Result<Vec<e::TierUpTicket>> {
        let tickets = std::mem::take(&mut *self.outstanding.lock().unwrap());
        for &ticket in &tickets {
            ensure!(e::cancel_tier_up(store, ticket));
            println!("cancel,{ticket:?},{:.3}", ms(self.start));
        }
        Ok(tickets)
    }
    fn discard(
        &self,
        store: &mut impl AsContextMut<Data = Host>,
        cancelled: Vec<e::TierUpTicket>,
    ) -> Result<()> {
        for ticket in cancelled {
            let (finished, result) = self.results.lock().unwrap().recv()?;
            ensure!(finished == ticket && !e::install_tier_up(store, result?)?);
        }
        Ok(())
    }
}
fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}
fn clock() -> f64 {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
}
fn store(
    engine: &Engine,
    module: &Module,
    linker: &Linker<Host>,
) -> Result<(Store<Host>, Instance)> {
    let mut store = Store::new(engine, Host {
        disk_cache: std::env::var_os("FERROSCRIPT_VISIT_DISK_ONLY").is_some(),
        ..Host::default()
    });
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let rt = linker.instantiate(&mut store, module).map_err(error)?;
    e::enable_dynamic(&mut store, rt, Variant::Browser, Default::default())?;
    store.data_mut().state.enable_lazy_profiling(true);
    rt.get_typed_func::<(), ()>(&mut store, "func/fs_runtime_start")
        .map_err(error)?
        .call(&mut store, ())
        .map_err(error)?;
    rt.get_typed_func::<(), i32>(&mut store, "page_init")
        .map_err(error)?
        .call(&mut store, ())
        .map_err(error)?;
    Ok((store, rt))
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|s| s == "--replay-stress") {
        return ferroscript::target::on_compiler_thread("replay-stress", |_| replay_stress(&args[2..]));
    }
    let process = instructions::Instructions::open_with_children(true)?;
    ferroscript::target::on_compiler_thread("visit-page", |_| run(&process))
}
fn run(process: &instructions::Instructions) -> Result<()> {
    let a: Vec<_> = std::env::args().collect();
    ensure!(
        a.len() >= 6,
        "SOURCE TURN boundary|checkpoint same|fresh THRESHOLD [repetitions]"
    );
    let source = std::fs::read_to_string(&a[1])?;
    let cold_probe = std::env::var_os("FERROSCRIPT_VISIT_COLD_PROBE")
        .map(|_| format!("/* previously unseen page */\n{source}"));
    let turn = std::fs::read_to_string(&a[2])?;
    let checkpoint = a[3] == "checkpoint";
    let sync = a[3] == "sync";
    ensure!(checkpoint || sync || a[3] == "boundary");
    let fresh = a[4] == "fresh";
    ensure!(fresh || a[4] == "same");
    let threshold = a[5].parse()?;
    let repeats = a.get(6).map_or(Ok(1usize), |n| n.parse())?;
    let turn = turn.repeat(repeats);
    let mut config = ferroscript::runtime_config();
    config.epoch_interruption(true);
    let engine = Engine::new(&config).map_err(error)?;
    let (module, linker) = page::runtime(&engine, Variant::Browser)?;
    let lazy = LazyOptions {
        tier_threshold: Some(threshold),
        batch_bytes: 1,
        ..Default::default()
    };
    let snapshot = e::LazyScriptSnapshot::independent(
        Variant::Browser,
        Default::default(),
        source.into(),
        0,
        lazy,
    );
    let unit = e::compile_lazy_script_snapshot(&snapshot)?;
    let script_module = units::quick_module(&engine, &unit.unit.wasm)?;
    let driver = e::compile_script_snapshot(&e::ScriptSnapshot::independent(
        Variant::Browser,
        Default::default(),
        turn,
    ))?;
    let driver_module = units::quick_module(&engine, &driver.wasm)?;
    let pmu = instructions::Instructions::open()?;
    let disk_only = std::env::var_os("FERROSCRIPT_VISIT_DISK_ONLY").is_some();
    ensure!(!disk_only || fresh && checkpoint, "disk-only probe uses checkpoint fresh");
    let mut history = e::TierUpHistory::default();
    let start = Instant::now();
    println!("origin,{:.9}", clock() - start.elapsed().as_secs_f64());
    println!("page_tid,{}", unsafe { libc::gettid() });
    let mut visits = 0;
    while visits < 2 {
        let (mut store, runtime) = store(&engine, &module, &linker)?;
        let (scheduler, worker) = Scheduler::new(engine.clone(), start, Vec::new())?;
        if !sync {
            e::enable_background_tier_up(&mut store, 128)?;
        }
        if checkpoint {
            let host = scheduler.clone();
            let wake = e::enable_tier_up_checkpoints(&mut store, history.clone(), move |store| {
                host.poll(store, false)
            })?;
            scheduler.wake.set(wake).ok().context("duplicate wake")?;
        }
        loop {
            visits += 1;
            let visit_start = Instant::now();
            let whole = process.read();
            let visit_ins = pmu.read();
            println!("visit,{visits},{:.3}", ms(start));
            page::enter_child_id(&mut store, runtime, visits + 6)?;
            runtime
                .get_typed_func::<(), ()>(&mut store, "func/bp_install")
                .map_err(error)?
                .call(&mut store, ())
                .map_err(error)?;
            let memory = runtime.get_memory(&mut store, "memory").unwrap();
            let table = runtime
                .get_table(&mut store, "table/fs_js_code_table")
                .unwrap();
            let entries = runtime
                .get_global(&mut store, "global/fs_tier0_entries")
                .unwrap();
            let all_before = entries.get(&mut store).i32().unwrap();
            let (linear_before, slots_before) = (memory.data_size(&store), table.size(&store));
            let before = pmu.read();
            let link = Instant::now();
            let entry = e::link_lazy_script_unit(&mut store, &unit, &script_module)?;
            println!(
                "link,{visits},{:.3},{},{:?}",
                ms(link),
                pmu.read() - before,
                history.usage()
            );
            println!(
                "placement,{visits},{},{}",
                memory.data_size(&store) - linear_before,
                table.size(&store) - slots_before
            );
            let mut out = [Val::null_any_ref()];
            entry.call(&mut store, &[], &mut out).map_err(error)?;
            if !sync {
                scheduler.poll(store.as_context_mut(), !checkpoint)?;
            }
            let driver = e::link_script_unit(&mut store, &driver, &driver_module)?;
            for n in 1..=3 {
                let count = entries.get(&mut store).i32().unwrap();
                let begin = clock();
                let before = pmu.read();
                driver.call(&mut store, &[], &mut out).map_err(error)?;
                let instructions = pmu.read() - before;
                let end = clock();
                let calls = entries.get(&mut store).i32().unwrap().wrapping_sub(count);
                println!("turn,{visits},{n},{begin:.9},{end:.9},{instructions},{calls}");
                if !sync {
                    scheduler.poll(store.as_context_mut(), !checkpoint || n == 3)?;
                }
            }
            println!(
                "total,{visits},{:.3},{}",
                ms(visit_start),
                pmu.read() - visit_ins
            );
            let all_calls = entries.get(&mut store).i32().unwrap().wrapping_sub(all_before);
            println!("all_calls,{visits},{all_calls}");
            let cancelled = scheduler.cancel(&mut store)?;
            scheduler.discard(&mut store, cancelled)?;
            println!(
                "quiescent,{visits},{:.3},{}",
                ms(visit_start), process.read() - whole
            );
            if fresh || visits == 2 {
                break;
            }
        }
        drop(store);
        drop(scheduler);
        worker.join().unwrap();
        if disk_only && visits == 1 { history = e::TierUpHistory::default(); }
    }
    // Pair an ordinary cold link with a miss in the populated visit history.
    // Both use the same lazy shell and a fresh Store for every observation.
    if let Some(source) = cold_probe {
        let snapshot = e::LazyScriptSnapshot::independent(
            Variant::Browser, Default::default(), source.into(), 0,
            LazyOptions { tier_threshold: Some(threshold), batch_bytes: 1, ..Default::default() },
        );
        let unit = e::compile_lazy_script_snapshot(&snapshot)?;
        let shell = units::quick_module(&engine, &unit.unit.wasm)?;
        for pair in 0..6 {
            for plain in [pair % 2 == 0, pair % 2 != 0] {
                let (mut store, runtime) = store(&engine, &module, &linker)?;
                e::enable_background_tier_up(&mut store, 128)?;
                if !plain {
                    e::enable_tier_up_checkpoints(&mut store, history.clone(), |_| {
                        anyhow::bail!("unexpected stored batch for a different page")
                    })?;
                }
                page::enter_child_id(&mut store, runtime, 7)?;
                let before = pmu.read();
                let link = Instant::now();
                let _entry = e::link_lazy_script_unit(&mut store, &unit, &shell)?;
                let elapsed = link.elapsed().as_nanos();
                let count = pmu.read() - before;
                println!("cold_link,{pair},{plain},{count},{elapsed}");
            }
        }
    }
    Ok(())
}

// Rotate the order of generated programs without changing the application's
// text. Drop every host root and entry from a visit before reclaiming units.
fn replay_stress(args: &[String]) -> Result<()> {
    ensure!(
        (3..=5).contains(&args.len()),
        "--replay-stress THRESHOLD VISITS DELAY_MS[,DELAY_MS...] [CHURN] [FIRST_PHASE]"
    );
    let threshold = args[0].parse()?;
    let visits: u64 = args[1].parse()?;
    let churn: u32 = args.get(3).map(|n| n.parse()).transpose()?.unwrap_or(0);
    let first_phase: usize = args.get(4).map(|n| n.parse()).transpose()?.unwrap_or(0);
    let delays = args[2]
        .split(',')
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()?;
    let mut config = ferroscript::runtime_config();
    config.epoch_interruption(true);
    let engine = Engine::new(&config).map_err(error)?;
    let (module, linker) = page::runtime(&engine, Variant::Browser)?;
    let (mut store, runtime) = store(&engine, &module, &linker)?;
    let history = e::TierUpHistory::default();
    let start = Instant::now();
    let (scheduler, worker) = Scheduler::new(engine.clone(), start, delays)?;
    e::enable_background_tier_up(&mut store, 128)?;
    let host = scheduler.clone();
    let wake =
        e::enable_tier_up_checkpoints(&mut store, history.clone(), move |s| host.poll(s, false))?;
    scheduler.wake.set(wake).ok().context("duplicate wake")?;
    let source = include_str!("../tests/js/replay-defaults-template.js");
    let policy = LazyOptions {
        tier_threshold: Some(threshold),
        batch_bytes: 1,
        ..Default::default()
    };
    let unit = e::compile_lazy_script_snapshot(&e::LazyScriptSnapshot::independent(
        Variant::Browser,
        Default::default(),
        source.into(),
        0,
        policy,
    ))?;
    let shell = units::quick_module(&engine, &unit.unit.wasm)?;
    let compile = |text: String| -> Result<_> {
        let unit = e::compile_script_snapshot(&e::ScriptSnapshot::independent(
            Variant::Browser,
            Default::default(),
            text,
        ))?;
        let shell = units::quick_module(&engine, &unit.wasm)?;
        Ok((unit, shell))
    };
    let phases = (0..8)
        .map(|n| {
            compile(format!(
                "var replayVisit = {n}; var visitFiller{n} = 1;
        if (typeof __ferroTTInstall === 'function') __ferroTTInstall(x=>x,x=>x);
        for (var j=0; j<{churn}; j++) Function('return ' + (j + {n} * {churn}));"
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let (driver, driver_shell) = compile("replayRender();".into())?;
    for visit in 0..visits {
        println!("visit,{},{}", visit + 1, ms(start));
        {
            let mut s = wasmtime::RootScope::new(&mut store);
            let parent = page::enter_scoped_child(&mut s, runtime, 29939 + visit)?;
            runtime
                .get_typed_func::<(), ()>(&mut s, "func/bp_install")
                .map_err(error)?
                .call(&mut s, ())
                .map_err(error)?;
            let (phase, module) =
                &phases[(visit as usize + first_phase % phases.len()) % phases.len()];
            let mut out = [Val::null_any_ref()];
            e::link_script_unit(&mut s, phase, module)?
                .call(&mut s, &[], &mut out)
                .map_err(error)?;
            let setup = e::link_lazy_script_unit(&mut s, &unit, &shell)?;
            setup.call(&mut s, &[], &mut out).map_err(error)?;
            s.as_context_mut().gc(None).map_err(error)?;
            let render = e::link_script_unit(&mut s, &driver, &driver_shell)?;
            let result = render.call(&mut s, &[], &mut out);
            let output = std::mem::take(&mut s.as_context_mut().data_mut().output);
            let output = String::from_utf8(output)?;
            println!("digest,{visit},{output:?}");
            result
                .map_err(error)
                .with_context(|| format!("visit {visit}, page output {output:?}"))?;
            ensure!(
                output.trim() == "defaults template ok",
                "visit {visit}: {output}"
            );
            scheduler.poll(s.as_context_mut(), true)?;
            runtime
                .get_func(&mut s, "func/fs_realm_restore")
                .unwrap()
                .call(&mut s, &[parent], &mut [])
                .map_err(error)?;
        }
        let cancelled = scheduler.cancel(&mut store)?;
        store.gc(None).map_err(error)?;
        // No script entry Func, child root or foreign instance survives this visit.
        let retired = unsafe { e::release_unused_script_units(&mut store) }?;
        println!("retired,{visit},{retired},{:?}", history.usage());
        scheduler.discard(&mut store, cancelled)?;
    }
    drop(store);
    drop(scheduler);
    worker.join().unwrap();
    Ok(())
}
