//! Store lifecycle and manual compiler worker shared with the page-host corpus.
use super::support::{Host, error};
use anyhow::{Result, ensure};
use ferroscript::{
    embedding as e,
    units::{self, Variant},
};
use std::{
    sync::{Arc, Mutex, OnceLock, mpsc},
    time::Instant,
};
use wasmtime::{AsContextMut, Engine, Instance, Linker, Module, Store, StoreContextMut};
macro_rules! trace {
    ($enabled:expr, $($arg:tt)*) => { if $enabled { println!($($arg)*) } };
}
type Completion = (e::TierUpTicket, Result<e::CompiledTierUp>);
pub(super) struct Scheduler {
    trace: bool,
    #[cfg(test)]
    pub(super) replayed: std::sync::atomic::AtomicUsize,
    work: mpsc::Sender<e::TierUpRequest>,
    results: Mutex<mpsc::Receiver<Completion>>,
    outstanding: Mutex<Vec<e::TierUpTicket>>,
    pub(super) wake: Arc<OnceLock<e::TierUpWake>>,
    start: Instant,
}
impl Scheduler {
    pub(super) fn new(
        engine: Engine,
        start: Instant,
        delays: Vec<u64>,
        trace: bool,
        train_after_retirement: Option<mpsc::Receiver<()>>,
    ) -> Result<(Arc<Self>, std::thread::JoinHandle<()>)> {
        let (work, rx) = mpsc::channel::<e::TierUpRequest>();
        let (done, results) = mpsc::channel();
        let wake = Arc::new(OnceLock::<e::TierUpWake>::new());
        let notify = wake.clone();
        let worker = std::thread::Builder::new()
            .name("visit-compiler".into())
            .spawn(move || {
                // The regression host can hold a training batch until the
                // document has been collected. Closing the sender also opens
                // the gate on every error path.
                if let Some(resume) = train_after_retirement {
                    let _ = resume.recv();
                }
                for (n, request) in rx.into_iter().enumerate() {
                    let ticket = request.ticket();
                    trace!(trace, "worker,{ticket:?},{:.3}", ms(start));
                    if !delays.is_empty() {
                        std::thread::sleep(std::time::Duration::from_millis(
                            delays[n % delays.len()],
                        ));
                    }
                    let mut compiled = false;
                    let result = request.compile(&engine, |engine, wasm, full| {
                        compiled = true;
                        let module = units::script_module(engine, wasm, full)?;
                        let image = module.image_range();
                        trace!(
                            trace,
                            "image,{ticket:?},{:x},{:x}",
                            image.start.addr(),
                            image.end.addr()
                        );
                        Ok(module)
                    });
                    trace!(trace, "done,{ticket:?},{:.3},{compiled}", ms(start));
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
                trace,
                #[cfg(test)]
                replayed: Default::default(),
                results: Mutex::new(results),
                outstanding: Default::default(),
                wake,
                start,
            }),
            worker,
        ))
    }
    pub(super) fn poll(&self, mut store: StoreContextMut<Host>, flush: bool) -> Result<()> {
        for cached in e::take_cached_tier_ups(&mut store, usize::MAX) {
            let ticket = cached.ticket();
            let installed = e::install_tier_up(&mut store, cached)?;
            #[cfg(test)]
            if installed {
                self.replayed
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            trace!(
                self.trace,
                "replay,{ticket:?},{:.3},{installed}",
                ms(self.start)
            );
        }
        while let Ok((ticket, result)) = { self.results.lock().unwrap().try_recv() } {
            let installed = e::install_tier_up(&mut store, result?)?;
            self.outstanding.lock().unwrap().retain(|t| *t != ticket);
            trace!(
                self.trace,
                "install,{ticket:?},{:.3},{installed}",
                ms(self.start)
            );
        }
        let slots = if flush {
            usize::MAX
        } else {
            usize::from(self.outstanding.lock().unwrap().is_empty())
        };
        for r in e::take_tier_up_requests_limited(&mut store, slots)? {
            trace!(
                self.trace,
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
    pub(super) fn cancel(
        &self,
        store: &mut impl AsContextMut<Data = Host>,
    ) -> Result<Vec<e::TierUpTicket>> {
        let tickets = std::mem::take(&mut *self.outstanding.lock().unwrap());
        for &ticket in &tickets {
            ensure!(e::cancel_tier_up(store, ticket));
            trace!(self.trace, "cancel,{ticket:?},{:.3}", ms(self.start));
        }
        Ok(tickets)
    }
    pub(super) fn discard(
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
pub(super) fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}
pub(super) fn store(
    engine: &Engine,
    module: &Module,
    linker: &Linker<Host>,
) -> Result<(Store<Host>, Instance)> {
    store_with_options(engine, module, linker, Default::default())
}

pub(super) fn store_with_options(
    engine: &Engine,
    module: &Module,
    linker: &Linker<Host>,
    options: ferroscript::JavascriptOptions,
) -> Result<(Store<Host>, Instance)> {
    let mut store = Store::new(
        engine,
        Host {
            disk_cache: std::env::var_os("FERROSCRIPT_VISIT_DISK_ONLY").is_some(),
            ..Host::default()
        },
    );
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let rt = linker.instantiate(&mut store, module).map_err(error)?;
    e::enable_dynamic(&mut store, rt, Variant::Browser, options)?;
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
