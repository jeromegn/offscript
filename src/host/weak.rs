/// Which sentinels the collector has swept, for weak collections and
/// FinalizationRegistry cells (docs/weak-references.md).
///
/// The guest hangs a sentinel `externref` on something only the object it
/// watches can reach. Wasmtime drops an `externref`'s host data inside the
/// collection that finds it unreachable, so a [`Sentinel`]'s `Drop` runs there;
/// it cannot touch the store, and only records its id. The guest drains the
/// ids at points of its choosing. Each list is bounded by the number of live
/// sentinels, and the guest drains one each time it creates one.
#[derive(Default)]
pub(crate) struct WeakDeaths {
    retained: std::sync::atomic::AtomicUsize,
    slots: std::sync::Mutex<Vec<u32>>,
    /// Cells by kind: 1 plus the realm that registered them, so one realm's
    /// poll never takes another's.
    cells: std::sync::Mutex<
        std::collections::HashMap<i32, std::collections::BinaryHeap<std::cmp::Reverse<(u64, u64)>>>,
    >,
    queued_slots: std::sync::atomic::AtomicUsize,
    queued_cells: std::sync::atomic::AtomicUsize,
}

impl WeakDeaths {
    /// Inspect a weak collection death without polling or consuming its notice.
    #[cfg(not(offscript_compact))]
    pub(crate) fn diagnostic_dead_slot(&self, slot: u32) -> bool {
        self.slots.lock().unwrap_or_else(|e| e.into_inner()).contains(&slot)
    }

    pub(crate) fn reserve(&self, limit: usize) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.retained.try_update(Relaxed, Relaxed, |n| (n < limit).then(|| n + 1)).is_ok()
    }

    /// A queued weak collection slot, if any. The count makes the usual
    /// empty answer a single atomic load.
    pub(crate) fn pop_slot(&self) -> Option<u32> {
        use std::sync::atomic::Ordering::Relaxed;
        if self.queued_slots.load(Relaxed) == 0 {
            return None;
        }
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let slot = slots.pop();
        if slot.is_some() { self.retained.fetch_sub(1, Relaxed); }
        self.queued_slots.store(slots.len(), Relaxed);
        slot
    }

    /// Discard dead large-buffer runs without consuming the death notices:
    /// the guest still needs them to add runs to its allocator's free list.
    #[cfg(any(not(offscript_compact), feature = "http"))]
    pub(crate) fn discard_linear_runs(&self, mut discard: impl FnMut(u64) -> usize) -> usize {
        let mut cells = self.cells.lock().unwrap_or_else(|e| e.into_inner());
        let Some(runs) = cells.get_mut(&-1) else { return 0 };
        let mut entries = std::mem::take(runs).into_vec();
        let mut bytes = 0;
        for std::cmp::Reverse((_, id)) in &mut entries {
            if *id & (1u64 << 40) != 0 { continue; }
            let released = discard(*id);
            if released != 0 { *id |= 1u64 << 40; bytes += released; }
        }
        *runs = std::collections::BinaryHeap::from(entries);
        bytes
    }

    /// A queued FinalizationRegistry cell id of this kind, if any.
    pub(crate) fn pop_cell(&self, kind: i32) -> Option<u64> {
        use std::sync::atomic::Ordering::{Relaxed, SeqCst};
        if self.queued_cells.load(Relaxed) == 0 {
            return None;
        }
        let mut cells = self.cells.lock().unwrap_or_else(|e| e.into_inner());
        // Earliest registration first, so callbacks run in registration order
        // whatever ids the guest reuses.
        let heap = cells.get_mut(&kind)?;
        let cell = heap.pop().map(|std::cmp::Reverse((_, id))| id);
        // Keep a small reusable queue, not the capacity of a completed burst.
        if heap.is_empty() && heap.capacity() > 64 { heap.shrink_to(16); }
        if cell.is_some() {
            self.queued_cells.fetch_sub(1, SeqCst);
            self.retained.fetch_sub(1, Relaxed);
        }
        cell
    }
}

/// The host data of a sentinel `externref`.
pub(crate) struct Sentinel {
    pub kind: i32,
    pub id: u64,
    /// Registration order of a cell.
    pub order: u64,
    pub deaths: std::sync::Arc<WeakDeaths>,
}

impl Drop for Sentinel {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        if self.kind == 0 {
            let mut slots = self.deaths.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots.push(self.id as u32);
            self.deaths.queued_slots.store(slots.len(), Relaxed);
        } else {
            let mut cells = self.deaths.cells.lock().unwrap_or_else(|e| e.into_inner());
            cells
                .entry(self.kind)
                .or_default()
                .push(std::cmp::Reverse((self.order, self.id)));
            self.deaths.queued_cells.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}
