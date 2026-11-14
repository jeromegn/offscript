//! SharedArrayBuffer data in a shared linear memory (docs/atomics.md).
//!
//! Wasm GC objects cannot cross threads and a Wasmtime `Store` is
//! single-threaded, so a SharedArrayBuffer's data block lives in a shared
//! memory that every agent of a cluster imports through a small accessor
//! module; each agent's SharedArrayBuffer object is its own GC wrapper
//! around a handle to the block.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tarnik_ast::{Nullable, Signature, WasmType as T, WatInstruction as W, WatModule};
use wasmtime::{AnyRef, Caller, Engine, ExternRef, Func, Global, Instance, MemoryType, Module, Rooted, SharedMemory, Store, Val};

use crate::host::Host;

const PAGE: u64 = 65536;
/// A 32-bit shared memory: about 4 GiB of SharedArrayBuffer data per cluster.
const MAX_PAGES: u64 = 65536;
/// Each block starts with its current byte length (u32, atomic) and its
/// maximum (u32; equal for fixed-length buffers), padded to 16 bytes.
const HEADER: u32 = 16;
/// Address 0 is never a block, so a zero base cannot be mistaken for one.
const FIRST_BLOCK: u32 = 64;
/// Blocks are 16-byte aligned, so every element of a view is naturally
/// aligned for the atomic instructions.
const ALIGN: u64 = 16;

/// Exported globals through which the runtime reaches the host and the
/// accessor module (docs/atomics.md). The host sets the first two after
/// instantiation; the last two when it attaches the accessor module.
pub(crate) const ALLOC_EXPORT: &str = "ferroscript.shared.alloc";
pub(crate) const HOST_EXPORT: &str = "ferroscript.shared.host";
pub(crate) const MEMORY_EXPORT: &str = "ferroscript.shared.memory";
pub(crate) const COPY_EXPORT: &str = "ferroscript.shared.copy";

/// Operations of the host function (`fs_shared_host_call`).
pub(crate) const HOST_BASE: i32 = 0;
pub(crate) const HOST_MAX: i32 = 1;
/// `wait(address, expected, timeout_ms)` on a 32- or 64-bit cell: 0 "ok", 1
/// "not-equal", 2 "timed-out", -1 when the agent cannot block.
pub(crate) const HOST_WAIT32: i32 = 2;
pub(crate) const HOST_WAIT64: i32 = 3;
/// `notify(address, count)`: the number of waiters woken.
pub(crate) const HOST_NOTIFY: i32 = 4;
/// `waitAsync(address | id << 32, expected, timeout_ms)` on a 32- or 64-bit
/// cell: 1 "not-equal", 2 "timed-out" at once, or 0 for a pending waiter
/// whose promise the runtime keeps under `id`.
pub(crate) const HOST_WAIT_ASYNC32: i32 = 5;
pub(crate) const HOST_WAIT_ASYNC64: i32 = 6;
/// The next settled waitAsync of this store as `id * 4 + result` (0 "ok", 2
/// "timed-out"), waiting for one when it can still come; -1 otherwise.
pub(crate) const HOST_POLL: i32 = 7;
/// `timer(id, _, ms)`: a pending entry with no cell, "timed-out" after `ms`.
pub(crate) const HOST_TIMER: i32 = 8;
/// Monotonic elapsed nanoseconds (a=0), or origin epoch microseconds (a=1).
pub(crate) const HOST_CLOCK: i32 = 9;
/// The address of a timer's entry: never a cell.
const NO_CELL: u32 = u32::MAX;

/// The agents of one program, and the shared memory their blocks live in.
pub(crate) struct Cluster {
    memory: SharedMemory,
    allocator: Mutex<Allocator>,
    /// The WaiterLists of every cell, in one critical section: notify must
    /// keep FIFO order across blocked agents and (later) promise waiters.
    waiters: Mutex<HashMap<u32, VecDeque<Arc<Waiter>>>>,
    /// Set when the program that owns the cluster ends: blocked agents stop.
    closed: AtomicBool,
    /// Stores attached to the memory: another one may settle a waitAsync.
    stores: std::sync::atomic::AtomicUsize,
}

/// A blocked agent, or a pending waitAsync, in a WaiterList.
struct Waiter {
    notified: AtomicBool,
    wake: Condvar,
    /// An async waiter's store queue and promise id.
    promise: Option<(Arc<Settled>, u32)>,
}

/// waitAsync promises of one store that other agents settled ("ok").
#[derive(Default)]
pub(crate) struct Settled {
    ids: Mutex<VecDeque<u32>>,
    signal: Condvar,
}

/// A store's pending waitAsync waiter.
struct Pending {
    address: u32,
    deadline: Option<Instant>,
    waiter: Option<Arc<Waiter>>,
    order: u64,
}

#[derive(Default)]
struct Allocator {
    /// End of the used part of the memory; everything after it is unused
    /// and zero.
    end: u64,
    /// Freed ranges by start, coalesced, below `end`.
    free: BTreeMap<u32, u32>,
    /// Bytes in live blocks, and allocated since a store last collected
    /// for this cluster (see `pressure`).
    live: u64,
    since_collection: u64,
}

/// A collection is due once the blocks allocated since the last one exceed
/// the live blocks, and at least this much: the collector sees only the
/// small buffer objects, not the memory they hold.
const COLLECTION_THRESHOLD: u64 = 64 << 20;

/// A SharedArrayBuffer's data block. Every agent's buffer object holds a
/// clone through its handle; the last drop frees the range.
pub(crate) struct Block {
    cluster: Arc<Cluster>,
    start: u32,
    size: u32,
    /// Maximum byte length of a growable buffer, or -1.
    max: i64,
}

/// The host data of a buffer object's handle `externref`.
struct Handle(Arc<Block>);

impl Block {
    pub(crate) fn base(&self) -> u32 {
        self.start + HEADER
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        self.cluster.release(self.start, self.size);
    }
}

impl Cluster {
    pub(crate) fn new(engine: &Engine) -> Result<Arc<Self>> {
        let memory = native(SharedMemory::new(engine, MemoryType::shared(1, MAX_PAGES as u32)))?;
        Ok(Arc::new(Self {
            memory,
            allocator: Mutex::new(Allocator {
                end: FIRST_BLOCK as u64,
                ..Allocator::default()
            }),
            waiters: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
            stores: std::sync::atomic::AtomicUsize::new(0),
        }))
    }

    fn pointer(&self, address: u32) -> *mut u8 {
        self.memory.data()[address as usize].get()
    }

    /// A zeroed block for `length` bytes that can grow to `max`, or `None`
    /// when the memory is exhausted.
    pub(crate) fn allocate(self: &Arc<Self>, length: u32, max: Option<u32>) -> Option<Arc<Block>> {
        let capacity = max.unwrap_or(length) as u64;
        let size = HEADER as u64 + capacity.div_ceil(ALIGN) * ALIGN;
        let size = u32::try_from(size).ok()?;
        let mut allocator = self.allocator.lock().unwrap_or_else(|e| e.into_inner());
        let found = allocator
            .free
            .iter()
            .find(|(_, length)| **length >= size)
            .map(|(start, length)| (*start, *length));
        let start = if let Some((start, length)) = found {
            allocator.free.remove(&start);
            if length > size {
                allocator.free.insert(start + size, length - size);
            }
            // Only this allocation can reach a range taken from the free
            // list, so plain writes are safe.
            unsafe { std::ptr::write_bytes(self.pointer(start), 0, size as usize) };
            start
        } else {
            let start = allocator.end;
            let end = start + size as u64;
            if end > MAX_PAGES * PAGE {
                return None;
            }
            let pages = end.div_ceil(PAGE);
            let current = self.memory.size();
            if pages > current {
                self.memory.grow(pages - current).ok()?;
            }
            allocator.end = end;
            start as u32
        };
        allocator.live += size as u64;
        allocator.since_collection += size as u64;
        drop(allocator);
        self.header(start).store(length, SeqCst);
        unsafe { (*(self.pointer(start + 4) as *const AtomicU32)).store(capacity as u32, SeqCst) };
        Some(Arc::new(Block {
            cluster: self.clone(),
            start,
            size,
            max: max.map_or(-1, i64::from),
        }))
    }

    /// DoWait's critical section and suspension for a blocking agent:
    /// `address` is validated, aligned and inside a live block.
    /// The cell, read inside the critical section, equals `expected`.
    fn holds(&self, address: u32, expected: i64, wide: bool) -> bool {
        unsafe {
            if wide {
                (*(self.pointer(address) as *const AtomicI64)).load(SeqCst) == expected
            } else {
                (*(self.pointer(address) as *const AtomicI32)).load(SeqCst) == expected as i32
            }
        }
    }

    fn wait(&self, address: u32, expected: i64, wide: bool, timeout: f64) -> Result<i64> {
        let mut lists = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        if !self.holds(address, expected, wide) {
            return Ok(1);
        }
        let waiter = Arc::new(Waiter {
            notified: AtomicBool::new(false),
            wake: Condvar::new(),
            promise: None,
        });
        lists.entry(address).or_default().push_back(waiter.clone());
        let deadline = deadline(timeout);
        loop {
            if waiter.notified.load(SeqCst) {
                return Ok(0);
            }
            let closed = self.closed.load(SeqCst);
            let now = Instant::now();
            if closed || deadline.is_some_and(|deadline| now >= deadline) {
                if let Some(list) = lists.get_mut(&address) {
                    list.retain(|other| !Arc::ptr_eq(other, &waiter));
                    if list.is_empty() {
                        lists.remove(&address);
                    }
                }
                anyhow::ensure!(!closed, "the agent cluster ended while this agent waited");
                return Ok(2);
            }
            lists = match deadline {
                Some(deadline) => waiter.wake.wait_timeout(lists, deadline - now).unwrap_or_else(|e| e.into_inner()).0,
                None => waiter.wake.wait(lists).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    /// RemoveWaiters and NotifyWaiter for up to `count` waiters on `address`.
    fn notify(&self, address: u32, count: i64) -> i64 {
        let mut lists = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        let Some(list) = lists.get_mut(&address) else {
            return 0;
        };
        let mut woken = 0;
        while woken < count {
            let Some(waiter) = list.pop_front() else { break };
            waiter.notified.store(true, SeqCst);
            match &waiter.promise {
                Some((settled, id)) => {
                    settled.ids.lock().unwrap_or_else(|e| e.into_inner()).push_back(*id);
                    settled.signal.notify_all();
                }
                None => waiter.wake.notify_one(),
            }
            woken += 1;
        }
        if list.is_empty() {
            lists.remove(&address);
        }
        woken
    }

    /// End the cluster: every blocked agent wakes and stops.
    pub(crate) fn close(&self) {
        self.closed.store(true, SeqCst);
        let lists = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        for waiter in lists.values().flatten() {
            waiter.wake.notify_all();
            if let Some((settled, _)) = &waiter.promise {
                let _guard = settled.ids.lock().unwrap_or_else(|e| e.into_inner());
                settled.signal.notify_all();
            }
        }
    }

    /// Remove `waiter` from its list unless a notify did; whether it did.
    fn withdraw(&self, address: u32, waiter: &Arc<Waiter>) -> bool {
        let mut lists = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        if waiter.notified.load(SeqCst) {
            return false;
        }
        if let Some(list) = lists.get_mut(&address) {
            list.retain(|other| !Arc::ptr_eq(other, waiter));
            if list.is_empty() {
                lists.remove(&address);
            }
        }
        true
    }

    /// The current byte length word of the block at `start`.
    fn header(&self, start: u32) -> &AtomicU32 {
        unsafe { &*(self.pointer(start) as *const AtomicU32) }
    }

    /// Whether the store allocating next should collect first, so that dead
    /// buffers return their blocks; resets the count when it says so.
    fn pressure(&self) -> bool {
        let mut allocator = self.allocator.lock().unwrap_or_else(|e| e.into_inner());
        if allocator.since_collection < COLLECTION_THRESHOLD.max(allocator.live - allocator.since_collection.min(allocator.live)) {
            return false;
        }
        allocator.since_collection = 0;
        true
    }

    fn release(&self, start: u32, size: u32) {
        let mut allocator = self.allocator.lock().unwrap_or_else(|e| e.into_inner());
        allocator.live -= size as u64;
        let mut start = start;
        let mut size = size;
        if let Some((&before, &length)) = allocator.free.range(..start).next_back() {
            if before + length == start {
                allocator.free.remove(&before);
                start = before;
                size += length;
            }
        }
        if let Some(&length) = allocator.free.get(&(start + size)) {
            allocator.free.remove(&(start + size));
            size += length;
        }
        if start as u64 + size as u64 == allocator.end {
            // Unused memory past `end` must be zero; this range is zeroed
            // when it is allocated again from the free list only.
            unsafe { std::ptr::write_bytes(self.pointer(start), 0, size as usize) };
            allocator.end = start as u64;
        } else {
            allocator.free.insert(start, size);
        }
    }
}

fn deadline(timeout: f64) -> Option<Instant> {
    timeout
        .is_finite()
        .then(|| Instant::now().checked_add(Duration::from_secs_f64(timeout / 1000.0)))
        .flatten()
}

/// Per-store shared-memory state, in `Host`.
pub(crate) struct State {
    pub cluster: Option<Arc<Cluster>>,
    /// [[CanBlock]] of this agent.
    pub can_block: bool,
    memory_global: Option<Global>,
    copy_global: Option<Global>,
    attached: bool,
    /// Pending waitAsync waiters by promise id, and those settled ("ok").
    pending: HashMap<u32, Pending>,
    next_order: u64,
    clock_origin: Instant,
    clock_epoch_micros: i64,
    // Large queues avoid an O(n) deadline scan for every completion. Small
    // queues keep the allocation-free scan; drop the index below 9 entries.
    deadlines: Option<BTreeSet<(Instant, u64, u32)>>,
    settled: Arc<Settled>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            cluster: None,
            can_block: true,
            memory_global: None,
            copy_global: None,
            attached: false,
            pending: HashMap::new(),
            next_order: 0,
            clock_origin: Instant::now(),
            clock_epoch_micros: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_micros().min(i64::MAX as u128) as i64),
            deadlines: None,
            settled: Arc::default(),
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let (true, Some(cluster)) = (self.attached, &self.cluster) {
            cluster.stores.fetch_sub(1, SeqCst);
        }
        // Waiters of this store must not outlive it in the lists.
        if let Some(cluster) = &self.cluster {
            for pending in self.pending.values().filter(|pending| pending.address != NO_CELL) {
                cluster.withdraw(pending.address, pending.waiter.as_ref().expect("cell waiter"));
            }
        }
    }
}

impl State {
    fn insert_pending(&mut self, id: u32, pending: Pending) {
        if let Some(index)=&mut self.deadlines {
            if let Some(old)=self.pending.get(&id) {
                if let Some(deadline)=old.deadline {index.remove(&(deadline,old.order,id));}
            }
            if let Some(deadline)=pending.deadline {index.insert((deadline,pending.order,id));}
        }
        self.pending.insert(id,pending);
        if self.deadlines.is_none() && self.pending.len()>16 {
            self.deadlines=Some(self.pending.iter().filter_map(|(&id,p)|p.deadline.map(|d|(d,p.order,id))).collect());
        }
    }

    fn remove_pending(&mut self, id: u32) -> Option<Pending> {
        let pending=self.pending.remove(&id)?;
        if let Some(index)=&mut self.deadlines {
            if let Some(deadline)=pending.deadline {index.remove(&(deadline,pending.order,id));}
        }
        if self.pending.len()<=8 {self.deadlines=None;}
        if self.pending.capacity()>32 && self.pending.len()<self.pending.capacity()/8 {
            self.pending.shrink_to(self.pending.len().max(16));
        }
        Some(pending)
    }

    /// DoWait in async mode, after validation.
    fn wait_async(&mut self, address: u32, id: u32, expected: i64, wide: bool, timeout: f64) -> Result<i64> {
        let cluster = self.cluster.clone().context("no shared memory")?;
        let mut lists = cluster.waiters.lock().unwrap_or_else(|e| e.into_inner());
        if !cluster.holds(address, expected, wide) {
            return Ok(1);
        }
        if timeout == 0.0 {
            return Ok(2);
        }
        let waiter = Arc::new(Waiter {
            notified: AtomicBool::new(false),
            wake: Condvar::new(),
            promise: Some((self.settled.clone(), id)),
        });
        lists.entry(address).or_default().push_back(waiter.clone());
        drop(lists);
        self.next_order = self.next_order.wrapping_add(1);
        self.insert_pending(id, Pending { address, deadline: deadline(timeout), waiter: Some(waiter), order: self.next_order });
        Ok(0)
    }

    /// HOST_POLL: the next settled waitAsync, waiting while one can come.
    fn poll(&mut self) -> Result<i64> {
        let cluster = self.cluster.clone();
        loop {
            let settled_id=self.settled.ids.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
            if let Some(id) = settled_id {
                self.remove_pending(id);
                return Ok(id as i64 * 4);
            }
            let now = Instant::now();
            let expired = match &self.deadlines {
                Some(index)=>index.first().filter(|(deadline,_,_)|*deadline<=now).map(|(_,_,id)|*id),
                None=>self.pending.iter().filter(|(_,p)|p.deadline.is_some_and(|d|d<=now))
                    .min_by_key(|(_,p)|(p.deadline,p.order)).map(|(&id,_)|id),
            };
            if let Some(id) = expired {
                let pending = self.remove_pending(id).context("pending waiter")?;
                let withdrawn = match &cluster {
                    Some(cluster) if pending.address != NO_CELL => cluster.withdraw(pending.address, pending.waiter.as_ref().expect("cell waiter")),
                    _ => true,
                };
                if withdrawn {
                    return Ok(id as i64 * 4 + 2);
                }
                // A notify took it first; its id is queued.
                self.insert_pending(id, pending);
                continue;
            }
            let earliest = match &self.deadlines {
                Some(index)=>index.first().map(|(deadline,_,_)|*deadline),
                None=>self.pending.values().filter_map(|pending|pending.deadline).min(),
            };
            let others = cluster.as_ref().is_some_and(|cluster| cluster.stores.load(SeqCst) > 1);
            let closed = cluster.as_ref().is_some_and(|cluster| cluster.closed.load(SeqCst));
            if self.pending.is_empty() || !self.can_block || closed || (earliest.is_none() && !others) {
                return Ok(-1);
            }
            let ids = self.settled.ids.lock().unwrap_or_else(|e| e.into_inner());
            if ids.is_empty() {
                match earliest {
                    Some(deadline) => drop(self.settled.signal.wait_timeout(ids, deadline.saturating_duration_since(now))),
                    None => drop(self.settled.signal.wait(ids)),
                }
            }
        }
    }
}

/// The accessor module: the only code that addresses the shared memory.
///
/// `op(code, address, a, b)`: `code` is `operation * 4 + width` with width 0
/// to 3 for 1, 2, 4 and 8 bytes; values are zero-extended to i64.
/// Operations: 0 load, 1 store `a`, 2 atomic load, 3 atomic store `a`, 4 add,
/// 5 sub, 6 and, 7 or, 8 xor, 9 exchange (each returns the old value), 10
/// compare-exchange of `a` by `b` (returns the old value), 11
/// `memory.copy(address, a, b)`, 12 `memory.fill(address, a, b)`.
/// `copy(direction, bytes, offset, address, length)`: direction 0 copies
/// shared memory to the byte array, 1 the other way.
pub(crate) fn accessor_wat() -> String {
    let suffix = ["8_u", "16_u", "32_u", ""];
    let rmw = ["8", "16", "32", ""];
    let mut cases = Vec::new();
    for operation in 0..13 {
        for width in 0..4 {
            let (s, r) = (suffix[width], rmw[width]);
            let store = match width { 0 => "8", 1 => "16", 2 => "32", _ => "" };
            let body = match operation {
                0 => format!("local.get $address i64.load{s}"),
                1 => format!("local.get $address local.get $a i64.store{store} i64.const 0"),
                2 => format!("local.get $address i64.atomic.load{s}"),
                3 => format!("local.get $address local.get $a i64.atomic.store{store} i64.const 0"),
                4..=9 => {
                    let name = ["add", "sub", "and", "or", "xor", "xchg"][operation - 4];
                    let dot = if r.is_empty() { String::new() } else { format!("{r}") };
                    let tail = if r.is_empty() { name.to_string() } else { format!("{name}_u") };
                    format!("local.get $address local.get $a i64.atomic.rmw{dot}.{tail}")
                }
                10 => {
                    let tail = if r.is_empty() { "cmpxchg".to_string() } else { "cmpxchg_u".to_string() };
                    format!("local.get $address local.get $a local.get $b i64.atomic.rmw{r}.{tail}")
                }
                11 => "local.get $address local.get $a i32.wrap_i64 local.get $b i32.wrap_i64 memory.copy i64.const 0".into(),
                _ => "local.get $address local.get $a i32.wrap_i64 local.get $b i32.wrap_i64 memory.fill i64.const 0".into(),
            };
            cases.push(body);
        }
    }
    let labels: Vec<String> = (0..cases.len()).map(|i| format!("$c{i}")).collect();
    let mut body = String::new();
    for label in labels.iter().rev() {
        body.push_str(&format!("(block {label} "));
    }
    body.push_str(&format!(
        "local.get $code br_table {} $default)",
        labels.join(" ")
    ));
    // Case i follows the end of block $ci and is closed by the end of the
    // next block; the last one ends inside $default.
    for (index, case) in cases.iter().enumerate() {
        body.push_str(&format!(" {case} return"));
        if index + 1 < cases.len() {
            body.push(')');
        }
    }
    format!(
        r#"(module
  (type $bytes (array (mut i8)))
  (import "ferroscript" "shared" (memory 1 {MAX_PAGES} shared))
  (func (export "op") (param $code i32) (param $address i32) (param $a i64) (param $b i64) (result i64)
    (block $default {body})
    unreachable)
  (func (export "copy") (param $direction i32) (param $bytes (ref $bytes)) (param $offset i32) (param $address i32) (param $length i32)
    (local $i i32)
    (if (i32.eqz (local.get $length)) (then return))
    (if (local.get $direction)
      (then
        (loop $in
          (i32.store8 (i32.add (local.get $address) (local.get $i))
            (array.get_u $bytes (local.get $bytes) (i32.add (local.get $offset) (local.get $i))))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br_if $in (i32.lt_u (local.get $i) (local.get $length)))))
      (else
        (loop $out
          (array.set $bytes (local.get $bytes) (i32.add (local.get $offset) (local.get $i))
            (i32.load8_u (i32.add (local.get $address) (local.get $i))))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br_if $out (i32.lt_u (local.get $i) (local.get $length)))))))
)"#,
        body = body
    )
}

/// The accessor module compiled for `engine`, once per engine.
static ACCESSOR_MODULES: Mutex<Vec<(Engine, Module)>> = Mutex::new(Vec::new());

pub(crate) fn trim_cache(engine: &Engine) -> usize {
    let Ok(mut modules) = ACCESSOR_MODULES.try_lock() else { return 0 };
    let mut bytes = 0;
    modules.retain(|(known, module)| {
        if Engine::same(known, engine) { bytes += module.text().len(); false } else { true }
    });
    bytes
}

fn accessor_module(engine: &Engine) -> Result<Module> {
    let mut modules = ACCESSOR_MODULES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, module)) = modules.iter().find(|(e, _)| Engine::same(e, engine)) {
        return Ok(module.clone());
    }
    let module = native(Module::new(engine, accessor_wat()))?;
    // A process has few engines; keep the newest few.
    if modules.len() >= 4 {
        modules.remove(0);
    }
    modules.push((engine.clone(), module.clone()));
    Ok(module)
}

fn wasm<T>(result: Result<T>) -> wasmtime::Result<T> {
    result.map_err(|error| wasmtime::format_err!("{error:#}"))
}

fn native<T>(result: wasmtime::Result<T>) -> Result<T> {
    result.map_err(|error| anyhow::anyhow!("{error:#}"))
}

/// The store's cluster, created on first use.
pub(crate) fn cluster(caller: &mut Caller<'_, Host>) -> Result<Arc<Cluster>> {
    if let Some(cluster) = &caller.data().shared.cluster {
        return Ok(cluster.clone());
    }
    let cluster = Cluster::new(caller.engine())?;
    caller.data_mut().shared.cluster = Some(cluster.clone());
    Ok(cluster)
}

/// Instantiate the accessor module in this store and point the runtime at it.
fn attach(caller: &mut Caller<'_, Host>, cluster: &Arc<Cluster>) -> Result<()> {
    if caller.data().shared.attached {
        return Ok(());
    }
    let module = accessor_module(caller.engine())?;
    let instance = native(Instance::new(&mut *caller, &module, &[cluster.memory.clone().into()]))?;
    let op = instance.get_func(&mut *caller, "op").context("accessor op")?;
    let copy = instance.get_func(&mut *caller, "copy").context("accessor copy")?;
    let state = &caller.data().shared;
    let memory = state.memory_global.context("runtime lacks the shared memory globals")?;
    let copies = state.copy_global.context("runtime lacks the shared memory globals")?;
    native(memory.set(&mut *caller, Val::FuncRef(Some(op))))?;
    native(copies.set(&mut *caller, Val::FuncRef(Some(copy))))?;
    cluster.stores.fetch_add(1, SeqCst);
    caller.data_mut().shared.attached = true;
    Ok(())
}

/// The block behind a buffer object's handle.
pub(crate) fn block(caller: &mut Caller<'_, Host>, handle: Option<Rooted<AnyRef>>) -> Result<Arc<Block>> {
    let handle = handle.context("missing SharedArrayBuffer handle")?;
    let external = native(ExternRef::convert_any(&mut *caller, handle))?;
    let data = native(external.data(&*caller))?.context("SharedArrayBuffer handle without data")?;
    Ok(data.downcast_ref::<Handle>().context("not a SharedArrayBuffer handle")?.0.clone())
}

/// A handle `externref` for `block` in this store, attaching the accessor
/// module first so that the runtime can read the block.
pub(crate) fn handle(caller: &mut Caller<'_, Host>, block: Arc<Block>) -> Result<Option<Rooted<AnyRef>>> {
    let cluster = block.cluster.clone();
    attach(caller, &cluster)?;
    let external = native(ExternRef::new(&mut *caller, Handle(block)))?;
    Ok(Some(native(AnyRef::convert_extern(&mut *caller, external))?))
}

fn alloc(mut caller: Caller<'_, Host>, length: i32, max: i32) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    caller.data_mut().import_calls += 1;
    wasm((|| {
        let cluster = cluster(&mut caller)?;
        let max = (max >= 0).then_some(max as u32);
        if cluster.pressure() {
            native(caller.gc(None))?;
        }
        let block = match cluster.allocate(length as u32, max) {
            Some(block) => Some(block),
            // Dead buffers may hold the space: collect, then try once more.
            None => {
                native(caller.gc(None))?;
                cluster.allocate(length as u32, max)
            }
        };
        match block {
            Some(block) => handle(&mut caller, block),
            None => Ok(None),
        }
    })())
}

fn host(mut caller: Caller<'_, Host>, op: i32, handle: Option<Rooted<AnyRef>>, a: i64, b: i64, c: f64) -> wasmtime::Result<i64> {
    caller.data_mut().import_calls += 1;
    wasm((|| match op {
        HOST_BASE => Ok(block(&mut caller, handle)?.base() as i64),
        HOST_MAX => Ok(block(&mut caller, handle)?.max),
        HOST_WAIT32 | HOST_WAIT64 => {
            if !caller.data().shared.can_block {
                return Ok(-1);
            }
            // A shared view exists, so this store has its cluster.
            let cluster = caller.data().shared.cluster.clone().context("no shared memory")?;
            cluster.wait(a as u32, b, op == HOST_WAIT64, c)
        }
        HOST_NOTIFY => {
            let cluster = caller.data().shared.cluster.clone().context("no shared memory")?;
            Ok(cluster.notify(a as u32, b))
        }
        HOST_WAIT_ASYNC32 | HOST_WAIT_ASYNC64 => {
            caller.data_mut().shared.wait_async(a as u32, (a >> 32) as u32, b, op == HOST_WAIT_ASYNC64, c)
        }
        HOST_POLL => caller.data_mut().shared.poll(),
        HOST_CLOCK => {
            let shared=&caller.data().shared;
            Ok(if a==0 { shared.clock_origin.elapsed().as_nanos().min(i64::MAX as u128) as i64 }
                else { shared.clock_epoch_micros })
        }
        HOST_TIMER => {
            if b == 1 {
                let shared=&mut caller.data_mut().shared;
                if shared.pending.get(&(a as u32)).is_some_and(|p| p.address == NO_CELL) {
                    shared.remove_pending(a as u32);
                }
                return Ok(0);
            }
            let deadline = Instant::now().checked_add(Duration::from_secs_f64(c.clamp(0.0, 1e12) / 1000.0));
            let shared=&mut caller.data_mut().shared;
            shared.next_order=shared.next_order.wrapping_add(1);
            shared.insert_pending(a as u32, Pending { address: NO_CELL, deadline, waiter: None, order: shared.next_order });
            Ok(0)
        }
        _ => anyhow::bail!("unknown shared memory operation {op}"),
    })())
}

/// Give an instantiated module's runtime the host's shared-memory functions.
/// Modules without the globals (older output) are left alone; nothing is
/// allocated until a program creates a SharedArrayBuffer.
pub(crate) fn enable(store: &mut Store<Host>, instance: &Instance) -> Result<()> {
    let Some(alloc_global) = instance.get_global(&mut *store, ALLOC_EXPORT) else {
        return Ok(());
    };
    let host_global = instance.get_global(&mut *store, HOST_EXPORT).context("shared host global")?;
    let memory_global = instance.get_global(&mut *store, MEMORY_EXPORT);
    let copy_global = instance.get_global(&mut *store, COPY_EXPORT);
    let state = &mut store.data_mut().shared;
    state.memory_global = memory_global;
    state.copy_global = copy_global;
    let alloc_func = Func::wrap(&mut *store, alloc);
    native(alloc_global.set(&mut *store, Val::FuncRef(Some(alloc_func))))?;
    let host_func = Func::wrap(&mut *store, host);
    native(host_global.set(&mut *store, Val::FuncRef(Some(host_func))))?;
    Ok(())
}

/// The strings of the runtime's shared-memory block, by `fs_shared_text`
/// index (property names, results and error texts). They are added when the
/// module is finished, after every prelude and program string: placing them
/// in the `wasm!` data would move the offsets of all later names, which the
/// lookup caches hash (docs/atomics.md, "Data layout").
const TEXTS: &[&str] = &[
    "SharedArrayBuffer requires new",
    "Invalid maximum byte length",
    "Array buffer allocation failed",
    "SharedArrayBuffer is not growable",
    "Invalid SharedArrayBuffer length",
    "Invalid SharedArrayBuffer species",
    "Invalid SharedArrayBuffer species result",
    "SharedArrayBuffer",
    "growable",
    "get growable",
    "grow",
    "Invalid TypedArray offset",
    "Invalid TypedArray length",
    "TypedArray is out of bounds",
    "Cannot mix BigInt and other types",
    "Source is too large",
    "DataView is out of bounds",
    "Invalid DataView access",
    "Invalid DataView offset",
    "Invalid DataView length",
    "Atomics needs an integer typed array",
    "Atomics needs an Int32Array or BigInt64Array",
    "Invalid atomic access index",
    "Cannot convert value to a BigInt",
    "Atomics.pause needs an integral Number",
    "Atomics.wait needs a SharedArrayBuffer",
    "not-equal",
    "timed-out",
    "ok",
    "Atomics.wait cannot block this agent",
    "async",
    "and",
    "compareExchange",
    "exchange",
    "isLockFree",
    "load",
    "notify",
    "or",
    "pause",
    "store",
    "wait",
    "waitAsync",
    "xor",
    "Atomics",
    // Not shared-memory text: Float16Array's name, for the same reason
    // (vendor/jawsm/src/wasm.rs, docs/typedarray-storage.md).
    "Float16Array",
];

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn func_type(module: &mut WatModule, name: &str, params: Vec<T>, result: Option<T>) {
    module.add_type(
        name,
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: params.into_iter().map(|ty| (None, ty)).collect(),
                result,
            }),
        },
    );
}

fn replace(module: &mut WatModule, name: &str, params: &[(&str, T)], result: Option<T>, body: &str) -> Result<()> {
    let mut function = tarnik_ast::WatFunction::new(name);
    for (param, ty) in params {
        function.add_param(*param, ty);
    }
    if let Some(ty) = result {
        function.add_result(ty);
    }
    function.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
    module
        .get_function_mut(name)
        .with_context(|| format!("missing shared memory stub {name}"))?
        .replace(function);
    Ok(())
}

/// The runtime's side: function types, the exported globals and the calls
/// through them, replacing the stubs of `vendor/jawsm/src/wasm.rs`.
pub(crate) fn install(module: &mut WatModule) -> Result<()> {
    if module.get_function("fs_shared_op").is_none() {
        return Ok(());
    }
    let bytes = T::Ref("$ArrayBufferBytes".into(), Nullable::False);
    func_type(module, "$fs_shared_alloc_type", vec![T::I32, T::I32], Some(T::Anyref));
    func_type(module, "$fs_shared_host_type", vec![T::I32, T::Anyref, T::I64, T::I64, T::F64], Some(T::I64));
    func_type(module, "$fs_shared_memory_type", vec![T::I32, T::I32, T::I64, T::I64], Some(T::I64));
    func_type(module, "$fs_shared_copy_type", vec![T::I32, bytes.clone(), T::I32, T::I32, T::I32], None);
    for (name, export) in [
        ("$fs_shared_alloc", ALLOC_EXPORT),
        ("$fs_shared_host", HOST_EXPORT),
        ("$fs_shared_memory", MEMORY_EXPORT),
        ("$fs_shared_copy", COPY_EXPORT),
    ] {
        module.globals.insert(
            name.into(),
            tarnik_ast::Global {
                name: name.into(),
                ty: T::Ref("func".into(), Nullable::True),
                mutable: true,
                init: vec![W::Identifier("ref.null func".into())],
            },
        );
        module.add_export(export, "global", name.to_string());
    }
    let offsets: Vec<String> = TEXTS
        .iter()
        .map(|text| format!("i32.const {}", module.add_data(utf16(text)).0))
        .collect();
    module.globals.insert(
        "$fs_shared_texts".into(),
        tarnik_ast::Global {
            name: "$fs_shared_texts".into(),
            ty: T::Ref("$I32Array".into(), Nullable::False),
            mutable: false,
            init: vec![W::Identifier(format!("{} array.new_fixed $I32Array {}", offsets.join(" "), TEXTS.len()))],
        },
    );
    replace(
        module,
        "fs_shared_text",
        &[("$index", T::I32)],
        Some(T::I32),
        "global.get $fs_shared_texts local.get $index array.get $I32Array",
    )?;
    let (error, _) = module.add_data(utf16("TypeError"));
    let text = "SharedArrayBuffer is not supported by this host";
    let (message, _) = module.add_data(utf16(text));
    let unsupported = format!(
        "i32.const {error} i32.const {message} i32.const {} call $new_static_string call $convert_static_string_to_string call $create_error throw $JSException",
        text.encode_utf16().count()
    );
    replace(
        module,
        "fs_shared_alloc_call",
        &[("$byte_length", T::I32), ("$max_byte_length", T::I32)],
        Some(T::Anyref),
        &format!(
            "global.get $fs_shared_alloc ref.is_null if {unsupported} end
             local.get $byte_length local.get $max_byte_length
             global.get $fs_shared_alloc ref.cast (ref $fs_shared_alloc_type) call_ref $fs_shared_alloc_type"
        ),
    )?;
    replace(
        module,
        "fs_shared_host_call",
        &[("$op", T::I32), ("$handle", T::Anyref), ("$a", T::I64), ("$b", T::I64), ("$c", T::F64)],
        Some(T::I64),
        &format!(
            "global.get $fs_shared_host ref.is_null if {unsupported} end
             local.get $op local.get $handle local.get $a local.get $b local.get $c
             global.get $fs_shared_host ref.cast (ref $fs_shared_host_type) call_ref $fs_shared_host_type"
        ),
    )?;
    replace(module, "fs_shared_host_ready", &[], Some(T::I32), "global.get $fs_shared_host ref.is_null i32.eqz")?;
    // A shared buffer exists only after the host attached the accessor, so
    // these cannot find the globals null.
    replace(
        module,
        "fs_shared_op",
        &[("$code", T::I32), ("$address", T::I32), ("$a", T::I64), ("$b", T::I64)],
        Some(T::I64),
        "local.get $code local.get $address local.get $a local.get $b
         global.get $fs_shared_memory ref.cast (ref $fs_shared_memory_type) call_ref $fs_shared_memory_type",
    )?;
    replace(
        module,
        "fs_shared_copy",
        &[("$direction", T::I32), ("$bytes", bytes), ("$offset", T::I32), ("$address", T::I32), ("$length", T::I32)],
        None,
        "local.get $direction local.get $bytes local.get $offset local.get $address local.get $length
         global.get $fs_shared_copy ref.cast (ref $fs_shared_copy_type) call_ref $fs_shared_copy_type",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use wasmtime::{Engine, Instance, MemoryType, Module, SharedMemory, Store};

    const WAT: &str = r#"(module
      (type $bytes (array (mut i8)))
      (type $box (struct (field (mut anyref))))
      (tag $e (param anyref))
      (import "env" "shared" (memory $s 1 65536 shared))
      (memory $own 1)
      (func (export "add") (param i32 i32) (result i32)
        local.get 0 local.get 1 i32.atomic.rmw.add $s)
      (func (export "add64") (param i32 i64) (result i64)
        local.get 0 local.get 1 i64.atomic.rmw.add $s)
      (func (export "load") (param i32) (result i32)
        local.get 0 i32.atomic.load $s)
      (func (export "wait") (param i32 i32 i64) (result i32)
        local.get 0 local.get 1 local.get 2 memory.atomic.wait32 $s)
      (func (export "notify") (param i32 i32) (result i32)
        local.get 0 local.get 1 memory.atomic.notify $s)
      ;; GC allocation, exceptions and a private memory alongside the shared one.
      (func (export "gc") (param i32) (result i32) (local $b (ref null $bytes)) (local $i i32)
        (local.set $b (array.new_default $bytes (local.get 0)))
        (loop $l
          (array.set $bytes (local.get $b) (local.get $i) (i32.load8_u $s (local.get $i)))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br_if $l (i32.lt_u (local.get $i) (local.get 0))))
        (i32.store $own (i32.const 0) (i32.const 7))
        (block $caught (result anyref)
          (try_table (catch $e $caught)
            (throw $e (struct.new $box (ref.i31 (i32.const 3)))))
          unreachable)
        ref.cast (ref $box) struct.get $box 0 ref.cast (ref i31) i31.get_s
        (array.len (local.get $b)) i32.add
        (i32.load $own (i32.const 0)) i32.add)
    )"#;

    #[test]
    fn pending_timers_keep_deadline_order_and_release_capacity() {
        let mut state=super::State::default();state.can_block=false;
        let now=std::time::Instant::now();
        for order in 0..128u64 {
            state.insert_pending(255-order as u32,super::Pending {address:super::NO_CELL,
                deadline:Some(now),waiter:None,order});
        }
        state.remove_pending(250); // Cancellation must remove its index entry.
        for order in 0..128u64 {
            let id=255-order as u32;if id==250 {continue;}
            assert_eq!(state.poll().unwrap(),i64::from(id)*4+2);
        }
        assert_eq!(state.poll().unwrap(),-1);
        assert!(state.deadlines.is_none() && state.pending.capacity()<=32);
        state.insert_pending(1,super::Pending {address:super::NO_CELL,deadline:None,waiter:None,order:0});
        assert_eq!(state.poll().unwrap(),-1);state.remove_pending(1);
        eprintln!("timer host layout: Pending={} deadline-key={} Waiter={} State={}",
            std::mem::size_of::<super::Pending>(),std::mem::size_of::<(std::time::Instant,u64,u32)>(),
            std::mem::size_of::<super::Waiter>(),std::mem::size_of::<super::State>());
    }

    #[test]
    fn accessor_operations() {
        let engine = Engine::new(&crate::host::runtime_config()).unwrap();
        let memory = SharedMemory::new(&engine, MemoryType::shared(1, 65536)).unwrap();
        let module = Module::new(&engine, super::accessor_wat()).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[memory.into()]).unwrap();
        let op = instance.get_typed_func::<(i32, i32, i64, i64), i64>(&mut store, "op").unwrap();
        let mut call = |operation: i32, width: i32, address: i32, a: i64, b: i64| {
            op.call(&mut store, (operation * 4 + width, address, a, b)).unwrap()
        };
        call(1, 3, 64, -1, 0);
        assert_eq!(call(0, 0, 64, 0, 0), 255);
        assert_eq!(call(0, 3, 64, 0, 0), -1);
        call(3, 2, 72, 41, 0);
        assert_eq!(call(4, 2, 72, 1, 0), 41, "add returns the old value");
        assert_eq!(call(2, 2, 72, 0, 0), 42);
        assert_eq!(call(10, 2, 72, 41, 7), 42, "failed compare-exchange");
        assert_eq!(call(10, 2, 72, 42, 7), 42, "compare-exchange");
        assert_eq!(call(2, 2, 72, 0, 0), 7);
        assert_eq!(call(5, 1, 80, 1, 0), 0);
        assert_eq!(call(0, 1, 80, 0, 0), 0xffff, "16-bit sub wraps");
        assert_eq!(call(9, 0, 81, 3, 0), 0xff, "exchange");
        call(12, 0, 96, 9, 8);
        call(11, 0, 104, 96, 8);
        assert_eq!(call(0, 3, 104, 0, 0), 0x0909090909090909);
    }

    #[test]
    fn wasmtime_shares_memory_next_to_gc_across_threads() {
        let mut config = crate::host::runtime_config();
        config.wasm_threads(true).shared_memory(true);
        let engine = Engine::new(&config).unwrap();
        let memory = SharedMemory::new(&engine, MemoryType::shared(1, 65536)).unwrap();
        let module = Module::new(&engine, WAT).unwrap();
        let spawn = |memory: SharedMemory, body: fn(&mut Store<()>, &Instance) -> i64| {
            let engine = engine.clone();
            let module = module.clone();
            crate::host::guest_thread_builder().spawn(move || {
                let mut store = Store::new(&engine, ());
                let instance = Instance::new(&mut store, &module, &[memory.into()]).unwrap();
                body(&mut store, &instance)
            }).unwrap()
        };
        let waiter = spawn(memory.clone(), |store, instance| {
            let wait = instance.get_typed_func::<(i32, i32, i64), i32>(&mut *store, "wait").unwrap();
            wait.call(&mut *store, (64, 0, 10_000_000_000)).unwrap() as i64
        });
        // Wait until the waiter is parked, then wake it from another store.
        let waker = spawn(memory.clone(), |store, instance| {
            let notify = instance.get_typed_func::<(i32, i32), i32>(&mut *store, "notify").unwrap();
            let add = instance.get_typed_func::<(i32, i32), i32>(&mut *store, "add").unwrap();
            let add64 = instance.get_typed_func::<(i32, i64), i64>(&mut *store, "add64").unwrap();
            let gc = instance.get_typed_func::<i32, i32>(&mut *store, "gc").unwrap();
            for i in 0..1000 { add.call(&mut *store, (0, i)).unwrap(); }
            add64.call(&mut *store, (8, 1 << 40)).unwrap();
            assert_eq!(gc.call(&mut *store, 16).unwrap(), 3 + 16 + 7);
            let start = std::time::Instant::now();
            loop {
                let woken = notify.call(&mut *store, (64, 1)).unwrap();
                if woken == 1 { return 1; }
                assert!(start.elapsed().as_secs() < 10, "waiter never parked");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        assert_eq!(waker.join().unwrap(), 1);
        assert_eq!(waiter.join().unwrap(), 0, "woken by notify");
        let data = memory.data();
        let word = unsafe { std::ptr::read_volatile(data[0].get() as *const u32) };
        assert_eq!(word, (0..1000).sum::<u32>());
        let wide = unsafe { std::ptr::read_volatile(data[8].get() as *const u64) };
        assert_eq!(wide, 1 << 40);
    }
}
