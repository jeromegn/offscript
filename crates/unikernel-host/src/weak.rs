//! `#![no_std]` weak-reference and `FinalizationRegistry` sentinel death queues.
//!
//! Mirrors `src/host.rs`'s `WeakDeaths` and `Sentinel` without `std::sync::Mutex`
//! or `std::collections::HashMap`, using a compact spinlock + `BTreeMap` so
//! `WeakRef`, `WeakMap`, `WeakSet`, and `FinalizationRegistry` work directly in
//! Ring 0.

use alloc::collections::{BTreeMap, BinaryHeap};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::cmp::Reverse;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct SpinLock<T> {
    locked: AtomicBool,
    value: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for SpinLock<T> {}
unsafe impl<T: Send> Send for SpinLock<T> {}

impl<T> SpinLock<T> {
    const fn new(value: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    #[inline]
    fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        let result = f(unsafe { &mut *self.value.get() });
        self.locked.store(false, Ordering::Release);
        result
    }
}

pub const DEFAULT_WEAK_LIMIT: usize = 65_536;

/// Queues of collected weak-collection slots and `FinalizationRegistry` cells.
pub struct WeakDeaths {
    retained: AtomicUsize,
    slots: SpinLock<Vec<u32>>,
    cells: SpinLock<BTreeMap<i32, BinaryHeap<Reverse<(u64, u64)>>>>,
    queued_slots: AtomicUsize,
    queued_cells: AtomicUsize,
}

impl Default for WeakDeaths {
    fn default() -> Self {
        Self {
            retained: AtomicUsize::new(0),
            slots: SpinLock::new(Vec::new()),
            cells: SpinLock::new(BTreeMap::new()),
            queued_slots: AtomicUsize::new(0),
            queued_cells: AtomicUsize::new(0),
        }
    }
}

impl WeakDeaths {
    pub fn reserve(&self, limit: usize) -> bool {
        let mut cur = self.retained.load(Ordering::Relaxed);
        loop {
            if cur >= limit {
                return false;
            }
            match self.retained.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(actual) => cur = actual,
            }
        }
    }

    pub fn pop_slot(&self) -> Option<u32> {
        if self.queued_slots.load(Ordering::Relaxed) == 0 {
            return None;
        }
        self.slots.with(|slots| {
            let slot = slots.pop();
            if slot.is_some() {
                self.retained.fetch_sub(1, Ordering::Relaxed);
            }
            self.queued_slots.store(slots.len(), Ordering::Relaxed);
            slot
        })
    }

    pub fn pop_cell(&self, kind: i32) -> Option<u64> {
        if self.queued_cells.load(Ordering::Relaxed) == 0 {
            return None;
        }
        self.cells.with(|cells| {
            let heap = cells.get_mut(&kind)?;
            let cell = heap.pop().map(|Reverse((_, id))| id);
            if heap.is_empty() && heap.capacity() > 64 {
                heap.shrink_to(16);
            }
            if cell.is_some() {
                self.queued_cells.fetch_sub(1, Ordering::SeqCst);
                self.retained.fetch_sub(1, Ordering::Relaxed);
            }
            cell
        })
    }
}

/// Host payload attached to an `externref` sentinel; enqueues death on GC drop.
pub struct Sentinel {
    pub kind: i32,
    pub id: u64,
    pub order: u64,
    pub deaths: Arc<WeakDeaths>,
}

impl Drop for Sentinel {
    fn drop(&mut self) {
        if self.kind == 0 {
            self.deaths.slots.with(|slots| {
                slots.push(self.id as u32);
                self.deaths
                    .queued_slots
                    .store(slots.len(), Ordering::Relaxed);
            });
        } else {
            self.deaths.cells.with(|cells| {
                cells
                    .entry(self.kind)
                    .or_default()
                    .push(Reverse((self.order, self.id)));
                self.deaths.queued_cells.fetch_add(1, Ordering::SeqCst);
            });
        }
    }
}
