//! At the first completed HTTP request, optimize small programs together or
//! just the active bodies of larger ones. Use the existing lazy linker
//! so future calls see native code without re-running any top-level JS or
//! replacing live lexical environments, module records or suspended frames.
use super::*;

// Bound both startup work and speculative native code per Store. Larger
// programs also have a bounded sampling pass. Ordinary heat thresholds and
// between-request flushes remain available for every body.
const MAX_NAMESPACES: usize = 8;
const MAX_FUNCTIONS: usize = 64;
const MAX_SOURCE_BYTES: usize = 32 << 10;

// At most 16 KiB per worker, released after the first successful request.
const MAX_HEAT_SAMPLES: usize = 4096;
const MAX_SAMPLE_NAMESPACES: usize = 256;

/// Separate module-initialization heat from first-request activity. Small
/// programs fit a whole-program batch and need no measurement.
pub(crate) fn prepare_http_program<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
) -> Result<()> {
    let Some(state) = store.data().offscript().dynamic.as_ref() else {
        return Ok(());
    };
    let Some(queue) = &state.background else {
        return Ok(());
    };
    if queue.workers.is_none() || queue.http_seeded || !state.options.optimize_function_tables {
        return Ok(());
    }
    let runtime = state.runtime;
    let namespaces = state.lazy_scripts.len() + usize::from(state.lazy.is_some());
    let count = global_i32(store, runtime, RuntimeGlobal::Tier0Count)? as usize;
    if count == 0
        || count > MAX_HEAT_SAMPLES
        || namespaces > MAX_SAMPLE_NAMESPACES
        || (count <= MAX_FUNCTIONS && namespaces <= MAX_NAMESPACES)
    {
        return Ok(());
    }
    let directory = global_i32(store, runtime, RuntimeGlobal::Tier0Directory)? as usize;
    if directory == 0 {
        return Ok(());
    }
    let memory = runtime
        .get_cached_memory(&mut *store, export_key!("memory"))
        .context("runtime memory")?;
    let (data, host) = memory.data_and_store_mut(store);
    let state = host.offscript_mut().dynamic.as_mut().unwrap();
    let workers = state.background.as_mut().unwrap().workers.as_mut().unwrap();
    let mut heat = vec![0; count].into_boxed_slice();
    for (index, value) in heat.iter_mut().enumerate() {
        let record = read_u32(data, directory + index * 4)? as usize;
        if record != 0 {
            *value = read_u32(data, record + 8)?;
        }
    }
    workers.http_heat = Some(heat);
    Ok(())
}

/// Called exactly once per managed HTTP queue. Build at most one request per
/// namespace: the native frontend can fold calls between siblings, while each
/// module retains its own lazy-ID base and binding layout.
pub(super) fn enqueue_program<T: crate::embedding::Host>(
    store: &mut wasmtime::Store<T>,
) -> Result<()> {
    let started = store
        .data()
        .offscript()
        .lazy_profiles
        .is_some()
        .then(std::time::Instant::now);
    let runtime = store.data().offscript().dynamic.as_ref().unwrap().runtime;
    let directory = global_i32(store, runtime, RuntimeGlobal::Tier0Directory)? as usize;
    let count = global_i32(store, runtime, RuntimeGlobal::Tier0Count)? as u32;
    let memory = runtime
        .get_cached_memory(&mut *store, export_key!("memory"))
        .context("runtime memory")?;
    let (data, host) = memory.data_and_store_mut(store);
    let allow_cache = host.dynamic_disk_cache() && crate::units::tier_up_cache::enabled();
    let state = host.offscript_mut().dynamic.as_mut().unwrap();
    let queue = state.background.as_mut().unwrap();
    queue.http_seeded = true;
    let initial_heat = queue.workers.as_mut().and_then(|w| w.http_heat.take());
    let mut functions = 0;
    let mut bytes = 0;
    let mut namespaces = 0;
    let program_count = state.lazy_scripts.len() + usize::from(state.lazy.is_some());
    let small = count as usize <= MAX_FUNCTIONS && program_count <= MAX_NAMESPACES;
    if directory != 0 && program_count <= MAX_SAMPLE_NAMESPACES && (small || initial_heat.is_some())
    {
        let mut remaining = MAX_FUNCTIONS
            .min(queue.limit)
            .saturating_sub(queue.pending.iter().map(|p| p.batches.len()).sum());
        let programs = state.lazy.iter().map(|program| (0, program, true)).chain(
            state
                .lazy_scripts
                .iter()
                .filter(|s| s.dynamic_key.is_none())
                .map(|script| (script.base, &script.program, script.share_history)),
        );
        let mut scan = MAX_HEAT_SAMPLES;
        for (base, program, share_history) in programs {
            if remaining == 0 || namespaces == MAX_NAMESPACES {
                break;
            }
            let cost = program.functions().max(program.batches());
            // Pending requests can include aliases of the same bytecode header.
            // An unsampled namespace only qualifies if all its bodies fit.
            if !program.tiered
                || cost == 0
                || cost > scan
                || (initial_heat.is_none() && cost > remaining)
                || queue.pending.iter().any(|p| p.base == base)
            {
                continue;
            }
            scan -= cost;
            let mut batches = Vec::new();
            let mut batch_bytes = 0;
            let mut members = 0;
            'batch: for batch in 0..program.batches() {
                let ids = program.batch(batch).context("HTTP lazy batch")?;
                if ids.len() == 0 || ids.len() > remaining || !program.batch_full_tier(batch as u32)
                {
                    continue;
                }
                let mut size = 0usize;
                for id in ids.iter() {
                    // A zero record denotes native-only first-use compilation.
                    // Preserve installed code and bodies marked never-promote.
                    let Some(index) = base.checked_add(id).filter(|&index| index < count) else {
                        continue 'batch;
                    };
                    let record = read_u32(data, directory + index as usize * 4)? as usize;
                    if record == 0 || matches!(read_u32(data, record + 12)?, 0 | u32::MAX) {
                        continue 'batch;
                    }
                    if let Some(heat) = &initial_heat {
                        // Read only: preserve normal promotion when the queue
                        // fills, a batch is ineligible or compilation fails.
                        let Some(&before) = heat.get(index as usize) else {
                            continue 'batch;
                        };
                        if read_u32(data, record + 8)? <= before {
                            continue 'batch;
                        }
                    }
                    let (start, end) = program
                        .function_span(id as usize)
                        .context("HTTP lazy function span")?;
                    size = size.saturating_add((end - start) as usize);
                }
                if size > MAX_SOURCE_BYTES - bytes - batch_bytes {
                    // Hot calls still enqueue the ordinary demand-driven batch.
                    continue;
                }
                batch_bytes += size;
                members += ids.len();
                remaining -= ids.len();
                batches.push(batch as u32);
            }
            if batches.is_empty() {
                continue;
            }
            // Keep the ordinary script cache policy. ESM owns a separate
            // module cache and generated code was excluded above.
            let disk_cache =
                allow_cache && share_history && !program.scripts.first().is_some_and(|s| s.module);
            queue.serial += 1;
            queue.pending.push(Pending {
                heat: 0,
                ticket: TierUpTicket {
                    store: state.id,
                    serial: queue.serial,
                },
                program: program.clone(),
                base,
                batches,
                bytes: batch_bytes,
                opened: queue.crossings,
                opened_at: tier_stats().then(std::time::Instant::now),
                cached: disk_cache,
                dispatched: false,
                origin: Origin::Http { disk_cache },
            });
            namespaces += 1;
            functions += members;
            bytes += batch_bytes;
        }
    }
    if let Some(started) = started {
        queue.totals.requests += functions as u64;
        queue.totals.enqueue_ms += started.elapsed().as_secs_f64() * 1e3;
    }
    if tier_stats() {
        eprintln!(
            "offscript-tier-http: {}",
            serde_json::json!({
                "namespaces":namespaces, "functions":functions, "bytes":bytes,
                "sampled": initial_heat.as_ref().map_or(0, |h| h.len()),
            })
        );
    }
    Ok(())
}
