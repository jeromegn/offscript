//! At the first completed HTTP request, group hot bodies by module and fill
//! spare capacity with complete sibling sets. Use the existing lazy linker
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
/// classic scripts fit a whole-program batch. Measure even small module
/// graphs so importing a library does not by itself promote its functions.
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
    let small_script =
        namespaces <= MAX_NAMESPACES && !state.lazy_scripts.iter().any(|s| is_module(&s.program));
    let count = global_i32(store, runtime, RuntimeGlobal::Tier0Count)? as usize;
    if count == 0
        || count > MAX_HEAT_SAMPLES
        || namespaces > MAX_SAMPLE_NAMESPACES
        || (count <= MAX_FUNCTIONS && small_script)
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
    let queue = state.background.as_mut().unwrap();
    let mut heat = vec![0; count].into_boxed_slice();
    for (index, value) in heat.iter_mut().enumerate() {
        let record = read_u32(data, directory + index * 4)? as usize;
        if record != 0 {
            *value = read_u32(data, record + 8)?;
        }
    }
    queue.workers.as_mut().unwrap().http_heat = Some((queue.crossings, heat));
    Ok(())
}

fn is_module(program: &crate::lazy::Program) -> bool {
    program.scripts.first().is_some_and(|s| s.module)
}

/// The queue counts batches. Speculation also charges every function and
/// its full source span, including nested spans that overlap their parent.
#[derive(Default, Clone, Copy)]
struct Cost {
    functions: usize,
    bytes: usize,
}

impl Cost {
    fn take(&mut self, cost: Self) -> bool {
        if cost.functions > self.functions || cost.bytes > self.bytes {
            return false;
        }
        self.functions -= cost.functions;
        self.bytes -= cost.bytes;
        true
    }
}

/// Only modules with at most 64 lazy batches qualify for expansion. Track
/// uncalled IDs inline so examining idle libraries allocates nothing.
#[derive(Default)]
struct Cold {
    mask: u64,
    cost: Cost,
}

impl Cold {
    fn insert(&mut self, batch: u32, cost: Cost) -> bool {
        if cost.bytes > MAX_SOURCE_BYTES - self.cost.bytes {
            return false;
        }
        self.mask |= 1u64 << batch;
        self.cost.functions += cost.functions;
        self.cost.bytes += cost.bytes;
        true
    }
}

/// A small amount of unused first-turn capacity can benefit a later route.
/// Record attempted expansions, including failed ones, so the next demand
/// threshold after a compiler failure tries the ordinary hot batch alone.
pub(super) struct Promotions {
    first_turn_end: u64,
    remaining: Cost,
    expanded: [u32; MAX_NAMESPACES],
    len: usize,
}

impl Promotions {
    fn full(&self) -> bool {
        self.remaining.functions == 0 || self.remaining.bytes == 0 || self.len == MAX_NAMESPACES
    }

    fn expand(&mut self, request: &mut Pending, cold: Cold, disk_cache: bool) -> usize {
        // Bound speculation for a library with only one or two hot exports.
        let Cold { mut mask, cost } = cold;
        if mask == 0
            || self.full()
            || cost.functions > (request.batches.len() * 2).max(8)
            || request.bytes > MAX_SOURCE_BYTES - cost.bytes
            || !self.remaining.take(cost)
        {
            return 0;
        }
        self.expanded[self.len] = request.base;
        self.len += 1;
        request.origin = Origin::Http { disk_cache };
        request.cached = disk_cache;
        request.bytes += cost.bytes;
        request.batches.reserve(mask.count_ones() as usize);
        while mask != 0 {
            request.batches.push(mask.trailing_zeros());
            mask &= mask - 1;
        }
        request.batches.sort_unstable();
        cost.functions
    }
}

struct Directory<'a> {
    data: &'a [u8],
    start: usize,
    count: u32,
}

impl Directory<'_> {
    /// A native-only, already installed, or deliberately disabled member
    /// makes the entire existing lazy batch ineligible. Never mutate heat.
    fn inspect(
        &self,
        base: u32,
        program: &crate::lazy::Program,
        batch: u32,
        samples: Option<&[u32]>,
    ) -> Result<Option<(Cost, u64)>> {
        let ids = program.batch(batch as usize).context("HTTP lazy batch")?;
        if ids.len() == 0 || ids.len() > MAX_FUNCTIONS || !program.batch_full_tier(batch) {
            return Ok(None);
        }
        let mut cost = Cost {
            functions: ids.len(),
            bytes: 0,
        };
        let mut hits = 0u64;
        for id in ids.iter() {
            let Some(index) = base.checked_add(id).filter(|&index| index < self.count) else {
                return Ok(None);
            };
            let record = read_u32(self.data, self.start + index as usize * 4)? as usize;
            if record == 0 || matches!(read_u32(self.data, record + 12)?, 0 | u32::MAX) {
                return Ok(None);
            }
            if let Some(samples) = samples {
                let Some(&before) = samples.get(index as usize) else {
                    return Ok(None);
                };
                hits += u64::from(read_u32(self.data, record + 8)?.saturating_sub(before));
            }
            let (start, end) = program
                .function_span(id as usize)
                .context("HTTP lazy function span")?;
            cost.bytes = cost.bytes.saturating_add((end - start) as usize);
        }
        Ok(Some((cost, hits)))
    }
}

fn can_extend(request: &Pending) -> bool {
    request.origin == Origin::Demand
        && !request.dispatched
        && !request.cached
        && !request.cache_rejected
        && request.bytes <= MAX_SOURCE_BYTES
        && is_module(&request.program)
        && request
            .batches
            .iter()
            .all(|&batch| request.program.batch_full_tier(batch))
}

/// The first request may have been a health check. Look only at demand
/// tickets already selected for dispatch. No per-request graph scan, new
/// worker, extra ticket, or persistent profiling is needed.
pub(super) fn expand_demand(
    queue: &mut Queue,
    scripts: &[crate::dynamic::lazy_script::Linked],
    data: &[u8],
    directory: usize,
    ready: &[usize],
    cache_modules: bool,
) -> Result<usize> {
    let Some(promotions) = queue.http_promotions.as_mut() else {
        return Ok(0);
    };
    if directory == 0
        || !ready
            .iter()
            .any(|&at| queue.pending[at].opened > promotions.first_turn_end)
    {
        return Ok(0);
    }
    let used = queue.pending.iter().map(|p| p.batches.len()).sum::<usize>();
    let mut room = queue.limit.saturating_sub(used);
    let mut promoted = 0;
    for &at in ready {
        if room == 0 || promotions.full() {
            break;
        }
        let p = &queue.pending[at];
        let program = &p.program;
        if p.opened <= promotions.first_turn_end
            || !can_extend(p)
            || program.batches() <= p.batches.len()
            || program.batches().max(program.functions()) > u64::BITS as usize
            || promotions.expanded[..promotions.len].contains(&p.base)
            || queue
                .pending
                .iter()
                .enumerate()
                .any(|(other, q)| other != at && q.base == p.base)
        {
            continue;
        }
        let Ok(script) = scripts.binary_search_by_key(&p.base, |s| s.base) else {
            continue;
        };
        let script = &scripts[script];
        if script.dynamic_key.is_some() {
            continue;
        }
        // The linker has checked this namespace's complete ID range.
        let records = Directory {
            data,
            start: directory,
            count: script.base + script.program.functions() as u32,
        };
        let mut cold = Cold::default();
        for batch in 0..program.batches() as u32 {
            if p.batches.contains(&batch) {
                continue;
            }
            if let Some((cost, _)) = records.inspect(p.base, program, batch, None)?
                && (!cold.insert(batch, cost) || cold.cost.functions > room)
            {
                cold.mask = 0;
                break;
            }
        }
        let added = promotions.expand(
            &mut queue.pending[at],
            cold,
            cache_modules && script.share_history,
        );
        room -= added;
        promoted += added;
    }
    if promotions.full() {
        queue.http_promotions = None;
    }
    Ok(promoted)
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
    let allow_modules = allow_cache && host.module_cache() && crate::units::module_cache::enabled();
    let state = host.offscript_mut().dynamic.as_mut().unwrap();
    let queue = state.background.as_mut().unwrap();
    queue.http_seeded = true;
    let initial_heat = queue.workers.as_mut().and_then(|w| w.http_heat.take());
    let mut namespaces = 0;
    let mut siblings = 0;
    let budget = Cost {
        functions: MAX_FUNCTIONS
            .min(queue.limit)
            .saturating_sub(queue.pending.iter().map(|p| p.batches.len()).sum()),
        bytes: MAX_SOURCE_BYTES,
    };
    let mut promotions = Promotions {
        first_turn_end: queue.crossings,
        remaining: budget,
        expanded: [0; MAX_NAMESPACES],
        len: 0,
    };
    let records = Directory {
        data,
        start: directory,
        count,
    };
    let samples = initial_heat.as_ref().map(|(_, heat)| heat.as_ref());
    let program_count = state.lazy_scripts.len() + usize::from(state.lazy.is_some());
    let small = count as usize <= MAX_FUNCTIONS && program_count <= MAX_NAMESPACES;
    if directory != 0 && program_count <= MAX_SAMPLE_NAMESPACES && (small || initial_heat.is_some())
    {
        let programs = state.lazy.iter().map(|program| (0, program, true)).chain(
            state
                .lazy_scripts
                .iter()
                .filter(|s| s.dynamic_key.is_none())
                .map(|s| (s.base, &s.program, s.share_history)),
        );
        let mut scan = MAX_HEAT_SAMPLES;
        let mut candidates = Vec::new();
        for (base, program, share_history) in programs {
            if promotions.full() {
                break;
            }
            let cost = program.functions().max(program.batches());
            if !program.tiered
                || cost == 0
                || cost > scan
                || (initial_heat.is_none() && cost > promotions.remaining.functions)
            {
                continue;
            }
            scan -= cost;
            let module = is_module(program);
            // A module first imported during dispatch has no initial sample.
            // Only small classic scripts qualify for unmeasured promotion.
            if module && initial_heat.is_none() {
                continue;
            }
            // First-turn threshold crossings reset the heat counter. The
            // still-open demand ticket proves activity even when it is zero.
            // Never race a dispatched ticket, alias a second ticket's shared
            // header, or extend a cached replay with a different ID set.
            let mut matching = queue
                .pending
                .iter()
                .enumerate()
                .filter(|(_, p)| p.base == base);
            let open = match matching.next() {
                Some((index, p))
                    if can_extend(p)
                        && matching.next().is_none()
                        && initial_heat
                            .as_ref()
                            .is_some_and(|(start, _)| p.opened > *start) =>
                {
                    Some(index)
                }
                Some(_) => continue,
                None if namespaces == MAX_NAMESPACES => continue,
                None => None,
            };
            let mut heat = open.map_or(0, |i| queue.pending[i].heat);
            let mut hot = Vec::new();
            let mut hot_cost = Cost::default();
            // A partial collection of cold siblings is never submitted.
            let mut cold = (module && initial_heat.is_some() && cost <= u64::BITS as usize)
                .then(Cold::default);
            let mut available = promotions.remaining;
            if let Some(index) = open {
                available.bytes = available
                    .bytes
                    .min(MAX_SOURCE_BYTES - queue.pending[index].bytes);
            }
            for batch in 0..program.batches() as u32 {
                if open.is_some_and(|i| queue.pending[i].batches.contains(&batch)) {
                    continue;
                }
                let Some((size, hits)) = records.inspect(base, program, batch, samples)? else {
                    continue;
                };
                if initial_heat.is_none() || hits != 0 {
                    if available.take(size) {
                        hot.push(batch);
                        hot_cost.functions += size.functions;
                        hot_cost.bytes += size.bytes;
                        heat = heat.saturating_add(hits);
                    } else {
                        cold = None;
                    }
                } else if let Some(siblings) = cold.as_mut()
                    && !siblings.insert(batch, size)
                {
                    cold = None;
                }
            }
            if open.is_none() && hot.is_empty() {
                continue;
            }
            let disk_cache = share_history && if module { allow_modules } else { allow_cache };
            let origin = Origin::Http { disk_cache };
            let index = if let Some(index) = open {
                let request = &mut queue.pending[index];
                if !hot.is_empty() {
                    request.batches.extend(hot);
                    request.batches.sort_unstable();
                    request.bytes += hot_cost.bytes;
                    request.heat = heat;
                    request.origin = origin;
                    request.cached = disk_cache;
                }
                index
            } else {
                queue.serial += 1;
                queue.pending.push(Pending {
                    heat,
                    ticket: TierUpTicket {
                        store: state.id,
                        serial: queue.serial,
                    },
                    program: program.clone(),
                    base,
                    batches: hot,
                    group: None,
                    opened_turn: queue.node_turns,
                    bytes: hot_cost.bytes,
                    opened: queue.crossings,
                    opened_at: tier_stats().then(std::time::Instant::now),
                    cached: disk_cache,
                    cache_rejected: false,
                    expired: false,
                    dispatched: false,
                    origin,
                    late: Vec::new(),
                });
                namespaces += 1;
                queue.pending.len() - 1
            };
            promotions.remaining.take(hot_cost);
            if let Some(cold) = cold
                && cold.mask != 0
            {
                candidates.push((index, heat, disk_cache, cold));
            }
        }
        // Reserve room for all observed activity before expanding the
        // hottest modules, even if a cold library appears first in source.
        candidates.sort_unstable_by_key(|(index, heat, _, cold)| {
            (std::cmp::Reverse(*heat), cold.cost.functions, *index)
        });
        for (index, _, disk_cache, cold) in candidates {
            siblings += promotions.expand(&mut queue.pending[index], cold, disk_cache);
        }
    }
    let functions = budget.functions - promotions.remaining.functions;
    let bytes = budget.bytes - promotions.remaining.bytes;
    if !promotions.full()
        && (state.http_modules.is_some()
            || (initial_heat.is_some() && state.lazy_scripts.iter().any(|s| is_module(&s.program))))
    {
        queue.http_promotions = Some(Box::new(promotions));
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
                "sampled": initial_heat.as_ref().map_or(0, |(_, h)| h.len()), "siblings":siblings,
            })
        );
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::dynamic::background::tests::turn;
    use crate::embedding::{self, ModuleAnswer, ModuleEntry};
    use crate::units::testing;

    pub(in crate::dynamic::background) fn modules(
        limit: usize,
        sources: &'static [(&'static str, &'static str)],
        cache: bool,
    ) -> wasmtime::Store<crate::host::Host> {
        modules_with_threshold(limit, sources, cache, 2)
    }

    pub(in crate::dynamic::background) fn modules_with_threshold(
        limit: usize,
        sources: &'static [(&'static str, &'static str)],
        cache: bool,
        threshold: u32,
    ) -> wasmtime::Store<crate::host::Host> {
        let options = crate::JavascriptOptions::default();
        let shell = testing::units(Variant::Script, options, &[""]).remove(0);
        let (mut store, runtime, result) = testing::start(options, &shell, true);
        assert_eq!(result.unwrap(), 0);
        let host = store.data_mut();
        host.module_cache = Some(cache);
        host.module_lazy = Some(Arc::new(crate::lazy::LazyOptions {
            tier_threshold: Some(threshold),
            batch_bytes: 1,
            ..Default::default()
        }));
        host.module_loader = Some(Box::new(move |_, _, specifier, _| {
            let (_, text) = sources.iter().find(|(name, _)| *name == specifier).unwrap();
            ModuleAnswer::Ready {
                key: specifier.into(),
                url: specifier.into(),
                source: (*text).into(),
            }
        }));
        enable_background_tier_up_workers(&mut store, limit, 1, false, crate::units::script_module)
            .unwrap();
        for &(key, _) in sources {
            assert_eq!(
                embedding::import_module(&mut store, runtime, key).unwrap(),
                ModuleEntry::Evaluated
            );
        }
        prepare_http_program(&mut store).unwrap();
        store
    }

    fn queue(store: &wasmtime::Store<crate::host::Host>) -> &Queue {
        store
            .data()
            .embedded
            .dynamic
            .as_ref()
            .unwrap()
            .background
            .as_ref()
            .unwrap()
    }

    #[test]
    fn http_pending_module_absorbs_siblings_without_replaying_initialization() {
        if !crate::dynamic::tiered_modules() {
            return;
        }
        let mut store = modules(
            64,
            &[
                (
                    "idle.mjs",
                    r#"
                export function startup(x) { return x + 1; }
                globalThis.httpInit = startup(3);
                globalThis.httpStartup = startup;
            "#,
                ),
                (
                    "active.mjs",
                    r#"
                let n = 0;
                export function tick() { return ++n; }
                export function inspect() { return tick === globalThis.httpTick ? n : -1; }
                globalThis.httpInit++;
                globalThis.httpTick = tick;
                globalThis.httpInspect = inspect;
            "#,
                ),
            ],
            false,
        );
        // Cross the threshold exactly. The heat counter has reset, but the
        // demand ticket still belongs to this first request.
        turn(&mut store, "print(httpTick()); print(httpTick());");
        let pending = &queue(&store).pending;
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].dispatched);
        let ticket = pending[0].ticket;
        assert_eq!(promote_http_program(&mut store).unwrap(), 0);
        let pending = &queue(&store).pending;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].ticket, ticket);
        assert_eq!(pending[0].batches.len(), 2);
        assert!(matches!(
            pending[0].origin,
            Origin::Http { disk_cache: false }
        ));
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);
        turn(
            &mut store,
            "print(httpInit); print(httpInspect()); print(httpTick()); print(httpInspect());",
        );
        assert_eq!(finish_tier_up(&mut store).unwrap(), 0);
        // Only initialization touched this library. Its next call should
        // still cross the ordinary threshold.
        turn(&mut store, "print(httpStartup(9));");
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);
        assert_eq!(store.data().stdout, b"1\n2\n5\n2\n3\n3\n10\n");
    }

    #[test]
    fn http_unmeasured_import_does_not_prewarm_an_idle_module() {
        if !crate::dynamic::tiered_modules() {
            return;
        }
        let mut store = modules(64, &[], false);
        let runtime = store.data().embedded.dynamic.as_ref().unwrap().runtime;
        store.data_mut().module_loader = Some(Box::new(|_, _, key, _| ModuleAnswer::Ready {
            key: key.into(),
            url: key.into(),
            source: "export function later() { return 7; } globalThis.httpLater = later;".into(),
        }));
        assert_eq!(
            embedding::import_module(&mut store, runtime, "later.mjs").unwrap(),
            ModuleEntry::Evaluated
        );
        promote_http_program(&mut store).unwrap();
        assert!(queue(&store).pending.is_empty());
        turn(&mut store, "print(httpLater());");
        assert_eq!(finish_tier_up(&mut store).unwrap(), 0);
        turn(&mut store, "print(httpLater());");
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);
        assert_eq!(store.data().stdout, b"7\n7\n");
    }

    #[test]
    fn http_health_check_does_not_prevent_later_module_promotion() {
        if !crate::dynamic::tiered_modules() {
            return;
        }
        let mut store = modules(
            64,
            &[
                (
                    "health.mjs",
                    r#"
                export function health() { return "ok"; }
                globalThis.httpHealth = health;
            "#,
                ),
                (
                    "route.mjs",
                    r#"
                let n = 0;
                export function hit() { return ++n; }
                export function read() { return n; }
                globalThis.httpHit = hit;
                globalThis.httpRead = read;
            "#,
                ),
            ],
            false,
        );
        turn(&mut store, "print(httpHealth());");
        promote_http_program(&mut store).unwrap();
        let pending = &queue(&store).pending;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].batches.len(), 1);
        let health_base = pending[0].base;
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);
        turn(&mut store, "print(httpHit());");
        promote_http_program(&mut store).unwrap();
        assert!(queue(&store).pending.is_empty());
        turn(&mut store, "print(httpHit());");
        promote_http_program(&mut store).unwrap();
        let pending = &queue(&store).pending;
        assert_eq!(pending.len(), 1);
        assert_ne!(pending[0].base, health_base);
        assert_eq!(pending[0].batches.len(), 2);
        assert_eq!(finish_tier_up(&mut store).unwrap(), 1);
        turn(
            &mut store,
            "print(httpRead()); print(httpHit()); print(httpRead());",
        );
        assert_eq!(finish_tier_up(&mut store).unwrap(), 0);
        assert_eq!(store.data().stdout, b"ok\n1\n2\n2\n3\n3\n");
    }

    #[test]
    fn http_active_modules_take_priority_over_unused_siblings() {
        if !crate::dynamic::tiered_modules() {
            return;
        }
        let mut store = modules(
            2,
            &[
                (
                    "left.mjs",
                    r#"
                export function idle() { return 0; }
                export function left(x) { return x + 1; }
                globalThis.httpLeft = left;
            "#,
                ),
                (
                    "right.mjs",
                    r#"
                export function right(x) { return x + 2; }
                export function spare() { return 99; }
                globalThis.httpRight = right;
            "#,
                ),
            ],
            false,
        );
        turn(&mut store, "print(httpLeft(1)); print(httpRight(1));");
        enqueue_program(&mut store).unwrap();
        let pending = &queue(&store).pending;
        assert_eq!(pending.len(), 2);
        assert_ne!(pending[0].base, pending[1].base);
        assert!(pending.iter().all(|p| p.batches.len() == 1));
        assert_eq!(finish_tier_up(&mut store).unwrap(), 2);
        turn(&mut store, "print(httpLeft(2)); print(httpRight(2));");
        assert_eq!(finish_tier_up(&mut store).unwrap(), 0);
        assert_eq!(store.data().stdout, b"2\n3\n3\n4\n");
    }
}
