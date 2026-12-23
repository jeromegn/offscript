//! Between-turn memory operations shared by the embedding API and standalone runners.

/// Cost of an explicit between-turn memory-pressure action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum TrimLevel {
    /// Discard pages already known unused; never collect or execute guest code.
    Light,
    /// Full synchronous collection, followed by the light steps. Blocks the caller.
    Full,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct TrimReport {
    /// Successful discard ranges, including pages that may already be nonresident.
    pub gc_heap_bytes: usize,
    pub linear_memory_bytes: usize,
    /// Approximate evicted cache weight; shared references may keep these bytes alive.
    pub cache_bytes: usize,
    /// Resident GC + runtime/auxiliary-engine linear mappings, not code, native allocator,
    /// other instances' memories or external buffers. None if unavailable.
    pub resident_before_bytes: Option<u64>,
    pub resident_after_bytes: Option<u64>,
    pub duration_micros: u64,
}

/// Shared by explicit pressure trims and serve's existing idle GC. Idle GC
/// keeps its headroom and warm caches; only an explicit trim evicts caches.
pub(crate) fn reclaim_gc_memory(
    store: &mut impl wasmtime::AsContextMut,
    level: TrimLevel,
    keep_bytes: usize,
) -> anyhow::Result<usize> {
    if level == TrimLevel::Full {
        store
            .as_context_mut()
            .gc(None)
            .map_err(|e| anyhow::anyhow!("full memory trim: {e:#}"))?;
    }
    store
        .as_context_mut()
        .reclaim_gc_heap_pages(keep_bytes)
        .map_err(|e| anyhow::anyhow!("GC page discard: {e:#}"))
}

/// Bounded scratch even for very large mappings. mincore observes residency
/// without faulting pages in, unlike reading them; unsupported OSes return None.
pub(crate) fn resident_pages(address: usize, size: usize) -> Option<u64> {
    if size == 0 {
        return Some(0);
    }
    #[cfg(target_os = "linux")]
    {
        let page = rustix::param::page_size();
        let start = address / page * page;
        let end = address.checked_add(size)?.checked_add(page - 1)? / page * page;
        let mut offset = start;
        let mut total = 0;
        let mut residency = [0u8; 4096];
        while offset < end {
            let pages = ((end - offset) / page).min(residency.len());
            // SAFETY: mincore only observes the supplied mapping and writes at
            // most one byte per page into our bounded writable scratch array.
            if unsafe { libc::mincore(offset as *mut _, pages * page, residency.as_mut_ptr()) } != 0
            {
                return None;
            }
            total +=
                residency[..pages].iter().filter(|&&b| b & 1 != 0).count() as u64 * page as u64;
            offset += pages * page;
        }
        Some(total)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (address, size);
        None
    }
}

// A compiler-free runner has no guest engine definitions. Only their
// named exports contribute to the resident memory measurement.
#[cfg(any(test, offscript_compact))]
const RUNNER_MEMORIES: [&str; 4] = [
    "fs-regex:memory",
    "fs-norm:memory",
    "fs-temporal:memory",
    "fs-intl:memory",
];

#[cfg(all(test, not(offscript_compact)))]
#[test]
fn runner_accounts_for_all_guest_engine_memories() {
    assert_eq!(
        RUNNER_MEMORIES,
        crate::regex_engine::ENGINES.map(|engine| engine.memory_export)
    );
}

pub(crate) fn store_resident(
    store: &mut impl wasmtime::AsContextMut,
    runtime: wasmtime::Instance,
) -> Option<u64> {
    let (base, capacity) = store.as_context().gc_heap_memory_range();
    let mut total = resident_pages(base, capacity)?;
    // Only engine-owned memories, never enumerate arbitrary foreign instances.
    // Deduplicate aliases with bounded stack storage, no per-page allocation.
    let mut ranges = [(0usize, 0usize); 5];
    #[cfg(not(offscript_compact))]
    let auxiliary = crate::regex_engine::ENGINES.iter().map(|s| s.memory_export);
    #[cfg(offscript_compact)]
    let auxiliary = RUNNER_MEMORIES;
    let names = std::iter::once("memory").chain(auxiliary);
    let mut count = 0;
    for name in names {
        if let Some(memory) = runtime.get_memory(&mut *store, name) {
            let range = (memory.data_ptr(&*store) as usize, memory.data_size(&*store));
            if ranges[..count].contains(&range) {
                continue;
            }
            ranges[count] = range;
            count += 1;
            total += resident_pages(range.0, range.1)?;
        }
    }
    Some(total)
}
