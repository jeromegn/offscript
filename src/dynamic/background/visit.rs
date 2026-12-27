//! Optional checkpoints for a host which owns its compiler and completion queue.
use super::*;
pub use crate::units::tier_up_cache::TierUpHistory;
use std::{
    any::Any,
    sync::atomic::{AtomicBool, Ordering},
};
use wasmtime::AsContextMut;

/// Sendable notification only. Publish a completion to the host's queue first.
#[derive(Clone)]
pub struct TierUpWake(Arc<AtomicBool>);

impl TierUpWake {
    pub fn notify(&self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) struct Manual {
    pub history: TierUpHistory,
    wake: TierUpWake,
    hook: Box<dyn Any + Send + Sync>,
    running: bool,
    replay: Vec<(CompiledTierUp, usize)>,
}

type Hook<T> = Arc<dyn Fn(wasmtime::StoreContextMut<'_, T>) -> Result<()> + Send + Sync>;

/// Opt in after enabling manual background tier-up, before linking scripts.
/// The callback drains work without blocking and may install completed code.
/// Never run page script from this callback.
pub fn enable_tier_up_checkpoints<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
    history: TierUpHistory,
    hook: impl Fn(wasmtime::StoreContextMut<'_, T>) -> Result<()> + Send + Sync + 'static,
) -> Result<TierUpWake> {
    let state = store
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .context("enable dynamic first")?;
    ensure!(
        state.options.optimize_function_tables,
        "mid-turn tier-up requires indexed function tables"
    );
    let queue = state
        .background
        .as_mut()
        .context("enable background tier-up first")?;
    ensure!(
        queue.manual.is_none() && queue.workers.is_none() && queue.pending.is_empty(),
        "enable checkpoints before scheduling work"
    );
    let wake = TierUpWake(Arc::new(AtomicBool::new(false)));
    let hook: Hook<T> = Arc::new(hook);
    queue.manual = Some(Box::new(Manual {
        history,
        wake: wake.clone(),
        running: false,
        replay: Vec::new(),
        hook: Box::new(hook),
    }));
    Ok(wake)
}

pub(in crate::dynamic) fn checkpoint<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
) -> Result<()> {
    let mut store = store.as_context_mut();
    let state = store
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .context("dynamic state")?;
    let runtime = state.runtime;
    let Some(queue) = &mut state.background else {
        return Ok(());
    };
    let Some(manual) = &mut queue.manual else {
        return Ok(());
    };
    if manual.running {
        return Ok(());
    }
    let ready = manual.wake.0.swap(false, Ordering::AcqRel);
    if ready || !manual.replay.is_empty() || queue.pending.iter().any(|p| !p.dispatched) {
        let hook = manual.hook.downcast_ref::<Hook<T>>().unwrap().clone();
        manual.running = true;
        let result = hook(store.as_context_mut());
        store
            .data_mut()
            .offscript_mut()
            .dynamic
            .as_mut()
            .unwrap()
            .background
            .as_mut()
            .unwrap()
            .manual
            .as_mut()
            .unwrap()
            .running = false;
        result?;
    }
    let queue = store
        .data()
        .offscript()
        .dynamic
        .as_ref()
        .unwrap()
        .background
        .as_ref()
        .unwrap();
    let background = if queue.pending.is_empty() { 1 } else { 3 };
    set_global_i32(
        &mut store,
        runtime,
        RuntimeGlobal::Tier0Background,
        background,
    )
}

/// Take already compiled results offered at namespace link, in heat order.
pub fn take_cached_tier_ups<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    limit: usize,
) -> Vec<CompiledTierUp> {
    let mut store = store.as_context_mut();
    let Some(manual) = store
        .data_mut()
        .offscript_mut()
        .dynamic
        .as_mut()
        .and_then(|s| s.background.as_mut())
        .and_then(|q| q.manual.as_mut())
    else {
        return Vec::new();
    };
    manual
        .replay
        .drain(..limit.min(manual.replay.len()))
        .map(|(compiled, _)| compiled)
        .collect()
}

impl Manual {
    pub(super) fn cancel(&mut self, ticket: TierUpTicket) {
        self.replay.retain(|(c, _)| c.ticket != ticket);
    }
}

/// Replay an independently linked namespace before its entry escapes to the
/// embedder. An evicted record is an ordinary cold start. Overlapping records
/// are skipped; no function is published twice.
pub(in crate::dynamic) fn linked<T: crate::embedding::Host>(
    store: &mut impl wasmtime::AsContextMut<Data = T>,
    base: u32,
    mut unlinked_entry: Option<wasmtime::Instance>,
) -> Result<()> {
    let mut store = store.as_context_mut();
    let state = store.data().offscript().dynamic.as_ref().unwrap();
    let Some(queue) = &state.background else {
        return Ok(());
    };
    let Some(manual) = &queue.manual else {
        return Ok(());
    };
    let dynamic = state.eval_key(base);
    let disk = store.data().dynamic_disk_cache();
    let Some(script) = state
        .lazy_scripts
        .last()
        .filter(|s| s.base == base && s.program.tiered && s.share_history)
    else {
        return Ok(());
    };
    let program = script.program.clone();
    if !disk
        && !program
            .scripts
            .first()
            .is_some_and(|s| manual.history.may_contain(s.identity))
    {
        return Ok(());
    }
    let identity = crate::units::tier_up_cache::Identity::for_visit(
        manual.history.clone(),
        disk,
        store.engine(),
        state.variant,
        state.options,
        &program,
        dynamic,
    );
    let Some(identity) = identity else {
        return Ok(());
    };
    let index = CacheIndex::new(identity, store.engine(), &program);
    let mut entries: Vec<_> = index.entries.iter().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.heat));
    let mut published = std::collections::HashSet::<u32>::new();
    let mut bytes = manual.replay.iter().map(|(_, bytes)| *bytes).sum::<usize>();
    let remaining = 64usize.saturating_sub(manual.replay.len());
    let mut offered = false;
    for e in entries.into_iter().take(remaining) {
        if e.ids.iter().any(|id| published.contains(id)) {
            continue;
        }
        let state = store.data().offscript().dynamic.as_ref().unwrap();
        let queue = state.background.as_ref().unwrap();
        if e.batches.len() + queue.pending.iter().map(|p| p.batches.len()).sum::<usize>()
            > queue.limit
        {
            continue;
        }
        let history_digest = if crate::param_feedback::enabled() {
            let mut snap = crate::param_feedback::Snapshot::new();
            let mut tables: std::collections::HashMap<u32, crate::param_feedback::ScriptTable> =
                std::collections::HashMap::new();
            let history = &queue.manual.as_ref().unwrap().history;
            for &id in &e.ids {
                if let Some(function) = program.function(id as usize)
                    && let Some(script) = program.scripts.get(function.candidate.script as usize)
                {
                    let table = tables.entry(function.candidate.script).or_insert_with(|| {
                        history.param_feedback(crate::param_feedback::source_hash(&script.text))
                    });
                    if let Some(params) =
                        table.get(&(function.candidate.start, function.candidate.end))
                    {
                        snap.insert(id, params.clone());
                    }
                }
            }
            (!snap.is_empty()).then(|| crate::param_feedback::hint_digest_snapshot(&snap))
        } else {
            None
        };
        // Distinguish "history observed polymorphic/non-numeric calls for e.ids"
        // (`Some([0; 32])`) from "history has no feedback yet, e.g. cold restart"
        // (`None`, where the warm disk entry's own `e.param_digest` applies).
        let param_digest = history_digest.unwrap_or(e.param_digest);
        let Some((unit, module)) = index.identity.load(
            store.engine(),
            e,
            program.batch_full_tier(e.batches[0]),
            param_digest,
        ) else {
            continue;
        };
        let image = module.image_range();
        let size = unit.data.len()
            + unit.wasm.len()
            + (image.end.addr() - image.start.addr())
            + unit
                .names
                .iter()
                .chain(&unit.dependencies)
                .map(|(_, bytes)| bytes.len())
                .sum::<usize>();
        bytes += size;
        if bytes > 8 << 20 {
            break;
        }
        // A native eval root ordinarily appends its code tables on entry.
        // A replay installer can append to those same tables in this hook.
        // Reserve the root's slots first, without executing author code.
        if let Some(instance) = unlinked_entry.take() {
            instance.get_typed_func::<(), ()>(&mut store, "offscript.dynamic.link")
                .map_err(|e| anyhow::anyhow!("{e:#}"))?
                .call(&mut store, ()).map_err(|e| anyhow::anyhow!("{e:#}"))?;
        }
        let state = store.data_mut().offscript_mut().dynamic.as_mut().unwrap();
        let queue = state.background.as_mut().unwrap();
        queue.serial += 1;
        let ticket = TierUpTicket {
            store: state.id,
            serial: queue.serial,
        };
        queue.pending.push(Pending {
            origin: Origin::Demand,
            ticket,
            program: program.clone(),
            base,
            batches: e.batches.clone(),
            group: None,
            opened_turn: queue.node_turns,
            dispatched: true,
            opened: queue.crossings,
            bytes: 0,
            opened_at: tier_stats().then(std::time::Instant::now),
            cached: true,
            cache_rejected: false,
            expired: false,
            heat: e.heat,
            late: Vec::new(),
        });
        queue.manual.as_mut().unwrap().replay.push((
            CompiledTierUp {
                #[cfg(feature = "adaptive-codegen")]
                publish: None,
                ticket,
                unit,
                module,
                cached: true,
                whole: None,
            },
            size,
        ));
        published.extend(e.ids.iter().copied());
        offered = true;
    }
    if offered {
        store
            .data_mut()
            .offscript_mut()
            .dynamic
            .as_mut()
            .unwrap()
            .background
            .as_mut()
            .unwrap()
            .caches
            .insert(base, Some(index));
        checkpoint(&mut store)?;
    }
    Ok(())
}
