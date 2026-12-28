//! SharedArrayBuffer data in a shared linear memory.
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
use wasmtime::{AsContextMut, AnyRef, Caller, Engine, ExternRef, Func, Global, Instance, MemoryType, Module, Rooted, SharedMemory, Store, Val};

use crate::embedding::Host;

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
/// accessor module. The host sets the first two after
/// instantiation; the last two when it attaches the accessor module.
pub(crate) const ALLOC_EXPORT: &str = "offscript.shared.alloc";
pub(crate) const HOST_EXPORT: &str = "offscript.shared.host";
pub(crate) const MEMORY_EXPORT: &str = "offscript.shared.memory";
pub(crate) const COPY_EXPORT: &str = "offscript.shared.copy";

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
const HOST_LENGTH:i32=10;
const HOST_GROW:i32=11;
/// The address of a timer's entry: never a cell.
const NO_CELL: u32 = u32::MAX;
const MAX_WAITERS: usize = 4096;
const WAIT_TICK: Duration = Duration::from_millis(10);
type WaitKey = (u64, u32);

/// The agents of one program, and the shared memory their blocks live in.
pub(crate) struct Cluster {
    memory: SharedMemory,
    allocator: Mutex<Allocator>,
    /// The WaiterLists of every cell, in one critical section: notify must
    /// keep FIFO order across blocked agents and (later) promise waiters.
    waiters: Mutex<HashMap<WaitKey, VecDeque<Arc<Waiter>>>>,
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
    wake: std::sync::OnceLock<Arc<dyn Fn()+Send+Sync>>,
}

/// A store's pending waitAsync waiter.
struct Pending {
    // A pending wait must keep its data block from being freed/reused.
    block: Option<Arc<Block>>,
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
    foreign: Option<SharedMemory>,
}

/// A structured-clone message payload: bytes and queue ownership, no GC roots.
#[derive(Clone)]
pub struct SharedBufferTransfer { block:Arc<Block> }
/// Cancellation/join handle for an agent cluster. Close it before joining
/// workers during teardown; closing is idempotent and wakes native waits.
#[derive(Clone)]
pub struct SharedMemoryCluster { cluster:Arc<Cluster> }
impl SharedMemoryCluster {
    /// Create on first shared use, then attach workers before their first use.
    pub fn new(engine:&Engine)->Result<Self>{Ok(Self{cluster:Cluster::new(engine)?})}
    pub fn close(&self){self.cluster.close();}
    pub fn attach<T:Host>(&self,context:&mut impl AsContextMut<Data=T>)->Result<()> {
        anyhow::ensure!(!self.cluster.closed.load(SeqCst),"shared agent cluster is closed");
        let s=&mut context.as_context_mut();
        join(s,&self.cluster)?;
        let can_block=s.data_mut().shared_memory_state().can_block;
        s.offscript_set_can_block(can_block);
        Ok(())
    }
}
impl SharedBufferTransfer {
    pub fn cluster(&self)->SharedMemoryCluster {SharedMemoryCluster{cluster:self.block.cluster.clone()}}
    /// Extract a transfer payload from this runtime's actual SAB wrapper.
    pub fn from_buffer<T:Host>(context:&mut impl AsContextMut<Data=T>,runtime:Instance,buffer:Rooted<AnyRef>)->Result<Self> {
        let mut scope=wasmtime::RootScope::new(context);let s=&mut scope.as_context_mut();
        let function=runtime.get_cached_func(&mut *s,export_key!("func/fs_shared_record")).context("runtime shared buffer record")?;
        let mut result=[Val::AnyRef(None)];native(function.call(&mut *s,&[Val::AnyRef(Some(buffer))],&mut result))?;
        let record=result[0].unwrap_anyref().context("shared buffer record")?;
        let record=native(record.as_struct(&*s))?.context("shared buffer record type")?;
        let handle=native(record.field(&mut *s,0))?.unwrap_anyref().copied();
        Ok(Self{block:block(s,handle)?})
    }
    /// Make the receiving realm's SAB wrapper over exactly the same bytes.
    /// A structured-clone wrapper is extensible, like an ordinary cloned SAB.
    pub fn to_buffer<T:Host>(&self,context:&mut impl AsContextMut<Data=T>,runtime:Instance)->Result<wasmtime::OwnedRooted<AnyRef>> {
        let mut scope=wasmtime::RootScope::new(context);let s=&mut scope.as_context_mut();
        self.cluster().attach(s)?;
        if self.block.foreign.is_some() {
            let realm=crate::embedding::current_realm_id(&mut *s,runtime)?;
            anyhow::ensure!(s.data().allow_web_assembly(realm),"Wasm sharing is disabled by this host");
            // HOST_BASE requires the new wrapper's a=1 handshake before any
            // foreign header access; older precompiled runtimes fail cleanly.
        }
        let globals = [export_key!(ALLOC_EXPORT), export_key!(HOST_EXPORT),
            export_key!(MEMORY_EXPORT), export_key!(COPY_EXPORT)]
            .map(|key| runtime.get_cached_global(&mut *s, key));
        let [Some(a),Some(h),Some(m),Some(c)]=globals else{anyhow::bail!("runtime shared globals")};
        enable_globals(s,[a,h,m,c])?;
        let handle=handle(s,self.block.clone())?;
        let prototype=runtime.get_cached_global(&mut *s,export_key!("global/global_sharedarraybuffer_prototype")).context("runtime shared prototype")?.get(&mut *s);
        let wrap=runtime.get_cached_func(&mut *s,export_key!("func/fs_shared_wrap")).context("runtime shared wrapper")?;
        let mut result=[Val::AnyRef(None)];native(wrap.call(&mut *s,&[Val::AnyRef(handle),prototype],&mut result))?;
        let buffer=result[0].unwrap_anyref().context("runtime shared wrapper result")?;
        native(buffer.to_owned_rooted(s))
    }
    /// Native author instantiation in the receiving store may import this
    /// memory. The token retains fixed/growable JS wrapper semantics separately.
    pub fn wasm_memory(&self)->Option<SharedMemory>{self.block.foreign.clone()}
}

/// The native allocation and JS queue share this backing identity. The queue
/// owns no handle to the memory, avoiding memory -> queue -> memory cycles.
struct NativeWaitQueue { cluster: Arc<Cluster>, backing: u64 }
impl wasmtime::OffscriptSharedWait for NativeWaitQueue {
    fn as_any(&self)->&dyn std::any::Any {self}
    fn wait(&self, address:u64, expected:u64, _wide:bool, timeout:Option<Duration>,
        load:&mut dyn FnMut()->u64, poll:&mut dyn FnMut()->wasmtime::Result<()>) -> wasmtime::Result<u32> {
        let address=u32::try_from(address).map_err(|_|wasmtime::format_err!("shared wait address exceeds memory32"))?;
        self.cluster.wait_on((self.backing,address),timeout.map_or(f64::INFINITY,|d|d.as_secs_f64()*1000.0),||load()==expected,poll).map(|n|n as u32)
    }
    fn notify(&self,address:u64,count:u32)->u32 {
        self.cluster.notify_on((self.backing,address as u32),i64::from(count)) as u32
    }
}

/// The host data of a buffer object's handle `externref`.
struct Handle(Arc<Block>);

impl Block {
    pub(crate) fn base(&self) -> u32 {
        if self.foreign.is_some() {0} else {self.start + HEADER}
    }
    fn key(&self,address:u32)->WaitKey {(self.foreign.as_ref().map_or(0,|m|m.offscript_identity() as u64),address)}
    fn holds(&self,address:u32,expected:i64,wide:bool)->bool {
        if let Some(memory)=&self.foreign {
            let data=memory.data();let width=if wide {8}else{4};
            if address as usize+width>data.len() || address as usize%width!=0 {return false;}
            unsafe {if wide {AtomicI64::from_ptr(data[address as usize].get().cast()).load(SeqCst)==expected}
                else {AtomicI32::from_ptr(data[address as usize].get().cast()).load(SeqCst)==expected as i32}}
        }else{self.cluster.holds(address,expected,wide)}
    }
    fn length(&self)->u32 {if let Some(m)=&self.foreign {if self.max>=0 {m.data().len() as u32}else{self.size}}else{self.cluster.header(self.start).load(SeqCst)}}
}

impl Drop for Block {
    fn drop(&mut self) {
        if self.foreign.is_none() {self.cluster.release(self.start, self.size);}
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
            foreign: None,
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

    #[cfg(test)]
    fn wait(&self, address: u32, expected: i64, wide: bool, timeout: f64) -> Result<i64> {
        native(self.wait_on((0,address), timeout, || self.holds(address,expected,wide), &mut || Ok(())))
    }

    fn wait_on(
        &self, key: WaitKey, timeout: f64, holds: impl FnOnce() -> bool,
        poll: &mut dyn FnMut() -> wasmtime::Result<()>,
    ) -> wasmtime::Result<i64> {
        poll()?;
        let mut lists = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        if !holds() { return Ok(1); }
        if timeout == 0.0 { return Ok(2); }
        if lists.values().map(VecDeque::len).sum::<usize>() >= MAX_WAITERS {
            return Err(wasmtime::format_err!("shared waiter quota exceeded"));
        }
        let waiter = Arc::new(Waiter {notified: AtomicBool::new(false), wake: Condvar::new(), promise: None});
        lists.entry(key).or_default().push_back(waiter.clone());
        let deadline = deadline(timeout);
        loop {
            // An epoch callback may re-enter host code or yield; never invoke
            // it while holding the waiter-list mutex.
            drop(lists);
            let interruption = poll();
            lists = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
            if interruption.is_err() || self.closed.load(SeqCst) {
                if let Some(list) = lists.get_mut(&key) {
                    list.retain(|other| !Arc::ptr_eq(other,&waiter));
                    if list.is_empty() {lists.remove(&key);}
                }
                interruption?;
                return Err(wasmtime::Trap::Interrupt.into());
            }
            if waiter.notified.load(SeqCst) {return Ok(0);}
            let now = Instant::now();
            if deadline.is_some_and(|d|now>=d) {
                if let Some(list)=lists.get_mut(&key) {
                    list.retain(|other|!Arc::ptr_eq(other,&waiter));
                    if list.is_empty(){lists.remove(&key);}
                }
                return Ok(2);
            }
            let remaining = deadline.map_or(WAIT_TICK,|d|d.saturating_duration_since(now).min(WAIT_TICK));
            lists=waiter.wake.wait_timeout(lists,remaining).unwrap_or_else(|e|e.into_inner()).0;
        }
    }

    /// RemoveWaiters and NotifyWaiter for up to `count` waiters on `address`.
    fn notify(&self, address: u32, count: i64) -> i64 {self.notify_on((0,address),count)}

    fn notify_on(&self, key: WaitKey, count: i64) -> i64 {
        let mut lists = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        let Some(list) = lists.get_mut(&key) else {
            return 0;
        };
        let mut woken = 0;
        let mut wake=Vec::new(); // Allocates only for newly ready nonblocking hosts.
        while woken < count {
            let Some(waiter) = list.pop_front() else { break };
            waiter.notified.store(true, SeqCst);
            match &waiter.promise {
                Some((settled, id)) => {
                    let mut ids=settled.ids.lock().unwrap_or_else(|e|e.into_inner());
                    let empty=ids.is_empty();ids.push_back(*id);drop(ids);
                    settled.signal.notify_all();
                    if empty {if let Some(callback)=settled.wake.get(){wake.push(callback.clone());}}
                }
                None => waiter.wake.notify_one(),
            }
            woken += 1;
        }
        if list.is_empty() {
            lists.remove(&key);
        }
        drop(lists);
        for callback in wake {callback();}
        woken
    }

    /// End the cluster: every blocked agent wakes and stops.
    pub(crate) fn close(&self) {
        if self.closed.swap(true,SeqCst) {return;}
        let lists=std::mem::take(&mut *self.waiters.lock().unwrap_or_else(|e|e.into_inner()));
        let mut wakes=Vec::new();
        for waiter in lists.values().flatten() {
            waiter.wake.notify_all();
            if let Some((settled,_))=&waiter.promise {
                let guard=settled.ids.lock().unwrap_or_else(|e|e.into_inner());
                settled.signal.notify_all();
                drop(guard);
                if let Some(wake)=settled.wake.get() {
                    if !wakes.iter().any(|other|Arc::ptr_eq(other,wake)) {wakes.push(wake.clone());}
                }
            }
        }
        // Nonblocking agents must also get a teardown turn. No callback may
        // run under the cluster or per-agent settlement mutex.
        for wake in wakes {wake();}
    }

    /// Remove `waiter` from its list unless a notify did; whether it did.
    fn withdraw(&self, address: u32, waiter: &Arc<Waiter>) -> bool {self.withdraw_on((0,address),waiter)}

    fn withdraw_on(&self, key:WaitKey, waiter: &Arc<Waiter>) -> bool {
        let mut lists = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        if waiter.notified.load(SeqCst) {
            return false;
        }
        if let Some(list) = lists.get_mut(&key) {
            list.retain(|other| !Arc::ptr_eq(other, waiter));
            if list.is_empty() {
                lists.remove(&key);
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
    Duration::try_from_secs_f64(timeout/1000.0).ok().and_then(|d|Instant::now().checked_add(d))
}

/// Per-store shared-memory state, in `Host`.
pub struct State {
    pub(crate) cluster: Option<Arc<Cluster>>,
    /// [[CanBlock]] of this agent.
    pub(crate) can_block: bool,
    memory_global: Option<Global>,
    copy_global: Option<Global>,
    attached: bool,
    joined: bool,
    foreign: Option<Box<ForeignState>>,
    /// Pending waitAsync waiters by promise id, and those settled ("ok").
    pending: HashMap<u32, Pending>,
    next_order: u64,
    clock_origin: Instant,
    clock_epoch_micros: i64,
    // Large queues avoid an O(n) deadline scan for every completion. Small
    // queues keep the allocation-free scan; drop the index below 9 entries.
    deadlines: Option<BTreeSet<(Instant, u64, u32)>>,
    // No queue, condition variable or waker storage until a wait/timer or an
    // explicit event-loop registration needs it. Clocks do not allocate it.
    settled: Option<Arc<Settled>>,
}

struct ForeignState {
    table: Option<wasmtime::Table>,
    slots: HashMap<usize,(Option<i32>,Option<Arc<wasmtime::OffscriptSharedCharge>>)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            cluster: None,
            can_block: true,
            memory_global: None,
            copy_global: None,
            attached: false,
            joined: false,
            foreign: None,
            pending: HashMap::new(),
            next_order: 0,
            clock_origin: Instant::now(),
            clock_epoch_micros: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_micros().min(i64::MAX as u128) as i64),
            deadlines: None,
            settled: None,
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let (true, Some(cluster)) = (self.joined, &self.cluster) {
            cluster.stores.fetch_sub(1, SeqCst);
        }
        // Waiters of this store must not outlive it in the lists.
        if let Some(cluster) = &self.cluster {
            for pending in self.pending.values().filter(|pending| pending.address != NO_CELL) {
                let owner=pending.block.as_ref().map_or(cluster,|b|&b.cluster);
                owner.withdraw_on(pending.block.as_ref().map_or((0,pending.address),|b|b.key(pending.address)), pending.waiter.as_ref().expect("cell waiter"));
            }
        }
    }
}

impl State {
    /// Edge-triggered notification for a window/worker event loop. This callback
    /// posts a task; it runs on the notifying agent, outside queue locks.
    pub fn set_waker(&mut self,wake:Arc<dyn Fn()+Send+Sync>)->Result<()> {
        self.settled.get_or_insert_with(Arc::default).wake.set(wake).map_err(|_|anyhow::anyhow!("shared waker already installed"))
    }
    pub(crate) fn has_pending(&self)->bool {
        !self.pending.is_empty()
    }
    pub fn has_ready_waiters(&self)->bool {
        (!self.pending.is_empty() && self.cluster.as_ref().is_some_and(|c|c.closed.load(SeqCst)))
            || self.settled.as_ref().is_some_and(|s|!s.ids.lock().unwrap_or_else(|e|e.into_inner()).is_empty())
    }
    /// Arm the host's timer after each guest turn, then pump its normal job
    /// checkpoint when due. No background thread is created per waiter.
    pub fn next_wait_deadline(&self)->Option<Instant> {
        match &self.deadlines {Some(index)=>index.first().map(|p|p.0),None=>self.pending.values().filter_map(|p|p.deadline).min()}
    }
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
    fn wait_async(&mut self, block: Option<Arc<Block>>, address: u32, id: u32, expected: i64, wide: bool, timeout: f64) -> Result<i64> {
        let cluster = block.as_ref().map(|b|b.cluster.clone()).or_else(||self.cluster.clone()).context("no shared memory")?;
        let mut lists = cluster.waiters.lock().unwrap_or_else(|e| e.into_inner());
        anyhow::ensure!(!cluster.closed.load(SeqCst),"shared agent cluster is closed");
        if !block.as_ref().map_or_else(||cluster.holds(address,expected,wide),|b|b.holds(address,expected,wide)) {
            return Ok(1);
        }
        if timeout == 0.0 {
            return Ok(2);
        }
        let waiter = Arc::new(Waiter {
            notified: AtomicBool::new(false),
            wake: Condvar::new(),
            promise: Some((self.settled.get_or_insert_with(Arc::default).clone(), id)),
        });
        if self.pending.len() >= MAX_WAITERS || lists.values().map(VecDeque::len).sum::<usize>() >= MAX_WAITERS {anyhow::bail!("shared waiter quota exceeded");}
        lists.entry(block.as_ref().map_or((0,address),|b|b.key(address))).or_default().push_back(waiter.clone());
        drop(lists);
        self.next_order = self.next_order.wrapping_add(1);
        self.insert_pending(id, Pending { block, address, deadline: deadline(timeout), waiter: Some(waiter), order: self.next_order });
        Ok(0)
    }

    /// HOST_POLL: the next settled waitAsync, waiting while one can come.
    fn poll_step(&mut self) -> Result<Poll> {
        let cluster = self.cluster.clone();
        loop {
            let settled_id=self.settled.as_ref().and_then(|s|s.ids.lock().unwrap_or_else(|e|e.into_inner()).pop_front());
            if let Some(id) = settled_id {
                self.remove_pending(id);
                return Ok(Poll::Ready(id as i64 * 4));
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
                    Some(cluster) if pending.address != NO_CELL => {
                        let owner=pending.block.as_ref().map_or(cluster,|b|&b.cluster);
                        owner.withdraw_on(pending.block.as_ref().map_or((0,pending.address),|b|b.key(pending.address)),pending.waiter.as_ref().expect("cell waiter"))
                    },
                    _ => true,
                };
                if withdrawn {
                    return Ok(Poll::Ready(id as i64 * 4 + 2));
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
            if closed {
                while let Some(id)=self.pending.keys().next().copied() {
                    let pending=self.remove_pending(id).unwrap();
                    if let Some(waiter)=pending.waiter.as_ref(){
                        if let Some(block)=&pending.block {block.cluster.withdraw_on(block.key(pending.address),waiter);}
                        else if let Some(cluster)=&cluster {cluster.withdraw(pending.address,waiter);}
                    }
                }
                if let Some(settled)=&self.settled {settled.ids.lock().unwrap_or_else(|e|e.into_inner()).clear();}
                return Ok(Poll::Ready(-2));
            }
            if self.pending.is_empty() || !self.can_block || (earliest.is_none() && !others) {
                return Ok(Poll::Ready(-1));
            }
            return Ok(Poll::Wait(self.settled.get_or_insert_with(Arc::default).clone(),earliest));
        }
    }

    #[cfg(test)]
    fn poll(&mut self) -> Result<i64> {
        loop {match self.poll_step()? {
            Poll::Ready(code)=>return Ok(code),
            Poll::Wait(settled, deadline)=>wait_for_settlement(&settled,deadline),
        }}
    }

}

enum Poll { Ready(i64), Wait(Arc<Settled>,Option<Instant>) }
fn wait_for_settlement(settled:&Settled, deadline:Option<Instant>) {
    let ids=settled.ids.lock().unwrap_or_else(|e|e.into_inner());
    if ids.is_empty() {
        let delay=deadline.map_or(WAIT_TICK,|d|d.saturating_duration_since(Instant::now()).min(WAIT_TICK));
        drop(settled.signal.wait_timeout(ids,delay));
    }
}
fn poll_budget<T:Host>(caller:&mut Caller<'_,T>, last:&mut Instant)->wasmtime::Result<()> {
    let now=Instant::now();let cost=now.duration_since(*last).as_micros().min(u64::MAX as u128) as u64;*last=now;
    caller.data_mut().runtime_charge(0)?;
    caller.as_context_mut().offscript_poll_wait_budget(cost)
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
    for operation in 0..14 {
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
                12 => "local.get $address local.get $a i32.wrap_i64 local.get $b i32.wrap_i64 memory.fill i64.const 0".into(),
                _ => "memory.size i64.extend_i32_u i64.const 65536 i64.mul".into(),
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
  (import "offscript" "shared" (memory 1 {MAX_PAGES} shared))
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
    if let Ok(mut foreign)=FOREIGN_MODULES.try_lock(){
        foreign.retain(|(known,backing,router)|{if Engine::same(known,engine){bytes+=backing.text().len()+router.text().len();false}else{true}});
    }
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
pub(crate) fn cluster<T: Host>(context: &mut impl AsContextMut<Data=T>) -> Result<Arc<Cluster>> {
    let caller=&mut context.as_context_mut();
    if let Some(cluster) = &caller.data_mut().shared_memory_state().cluster {
        return Ok(cluster.clone());
    }
    let cluster = Cluster::new(caller.engine())?;
    caller.data_mut().shared_memory_state().cluster = Some(cluster.clone());
    Ok(cluster)
}

fn join<T:Host>(context:&mut impl AsContextMut<Data=T>,cluster:&Arc<Cluster>)->Result<()> {
    let s=&mut context.as_context_mut();let state=s.data_mut().shared_memory_state();
    if let Some(old)=&state.cluster {anyhow::ensure!(Arc::ptr_eq(old,cluster),"agent already belongs to another cluster");}
    else {state.cluster=Some(cluster.clone());}
    if !state.joined {cluster.stores.fetch_add(1,SeqCst);state.joined=true;}
    Ok(())
}

/// Instantiate the accessor module in this store and point the runtime at it.
fn attach<T: Host>(context: &mut impl AsContextMut<Data=T>, cluster: &Arc<Cluster>) -> Result<()> {
    let caller=&mut context.as_context_mut();
    join(caller,cluster)?;
    if caller.data_mut().shared_memory_state().attached {
        return Ok(());
    }
    let module = accessor_module(caller.engine())?;
    let instance = native(Instance::new(&mut *caller, &module, &[cluster.memory.clone().into()]))?;
    let op = instance.get_func(&mut *caller, "op").context("accessor op")?;
    let copy = instance.get_func(&mut *caller, "copy").context("accessor copy")?;
    let state = &caller.data_mut().shared_memory_state();
    let memory = state.memory_global.context("runtime lacks the shared memory globals")?;
    let copies = state.copy_global.context("runtime lacks the shared memory globals")?;
    native(memory.set(&mut *caller, Val::FuncRef(Some(op))))?;
    native(copies.set(&mut *caller, Val::FuncRef(Some(copy))))?;
    caller.data_mut().shared_memory_state().attached = true;
    Ok(())
}

/// Install the existing service lazily when an embedding host first exposes
/// a Wasm allocation. No new runtime imports or startup registration.
pub(crate) fn enable_globals<T:Host>(context:&mut impl AsContextMut<Data=T>,globals:[Global;4])->Result<()> {
    let s=&mut context.as_context_mut();
    if matches!(globals[0].get(&mut *s),Val::FuncRef(Some(_))) {return Ok(());}
    let state=s.data_mut().shared_memory_state();state.memory_global=Some(globals[2]);state.copy_global=Some(globals[3]);
    let allocate=Func::wrap(&mut *s,alloc::<T>);let host=Func::wrap(&mut *s,host::<T>);
    native(globals[0].set(&mut *s,Val::FuncRef(Some(allocate))))?;
    native(globals[1].set(&mut *s,Val::FuncRef(Some(host))))
}

/// Attach a queue before any author start/function can execute.
pub(crate) fn prepare_native<T:Host>(context:&mut impl AsContextMut<Data=T>,memory:&SharedMemory)->Result<()> {
    let s=&mut context.as_context_mut();
    if let Some(queue)=memory.offscript_wait_queue() {
        let queue=queue.as_any().downcast_ref::<NativeWaitQueue>().context("foreign shared wait queue")?;
        if let Some(cluster)=&s.data_mut().shared_memory_state().cluster {
            anyhow::ensure!(Arc::ptr_eq(cluster,&queue.cluster),"shared memory belongs to another agent cluster");
        }else{s.data_mut().shared_memory_state().cluster=Some(queue.cluster.clone());}
    }else{
        let cluster=cluster(s)?;
        anyhow::ensure!(memory.offscript_identity()!=cluster.memory.offscript_identity(),"allocator memory cannot become an author memory");
        native(memory.offscript_set_wait_queue(Arc::new(NativeWaitQueue{cluster,backing:memory.offscript_identity() as u64})))?;
    }
    let can_block=s.data_mut().shared_memory_state().can_block;s.offscript_set_can_block(can_block);
    let cluster=cluster(s)?;join(s,&cluster)?;
    reserve_foreign(s,memory)?;
    Ok(())
}

pub(crate) fn native_buffer<T:Host>(context:&mut impl AsContextMut<Data=T>,memory:&SharedMemory,growable:bool)->Result<(Option<Rooted<AnyRef>>,u64)> {
    let s=&mut context.as_context_mut();prepare_native(s,memory)?;
    let cluster=cluster(s)?;
    let (length,generation)=memory.offscript_buffer_snapshot();
    let block=Arc::new(Block{cluster,start:0,size:length as u32,
        max:if growable {memory.ty().maximum().context("shared maximum")? as i64*PAGE as i64}else{-1},foreign:Some(memory.clone())});
    Ok((handle(s,block)?,generation))
}

static FOREIGN_MODULES:Mutex<Vec<(Engine,Module,Module)>>=Mutex::new(Vec::new());
fn foreign_modules(engine:&Engine)->Result<(Module,Module)> {
    let mut modules=FOREIGN_MODULES.lock().unwrap_or_else(|e|e.into_inner());
    if let Some((_,backing,router))=modules.iter().find(|(e,_,_)|Engine::same(e,engine)){return Ok((backing.clone(),router.clone()));}
    let backing=native(Module::new(engine,accessor_wat().replace("(memory 1 65536 shared)","(memory 0 65536 shared)")))?;
        let mut wat=accessor_wat();
        wat=wat.replacen("  (type $bytes (array (mut i8)))",r#"  (type $bytes (array (mut i8)))
  (type $op (func (param i32 i32 i64 i64) (result i64)))
  (type $copy (func (param i32 (ref $bytes) i32 i32 i32)))
  (import "offscript" "accessors" (table 2 258 funcref))"#,1);
        wat=wat.replacen("    (block $default",r#"    (if (i32.shr_u (local.get $code) (i32.const 8)) (then
      (return_call_indirect (type $op)
        (i32.and (local.get $code) (i32.const 255)) (local.get $address) (local.get $a) (local.get $b)
        (i32.shr_u (local.get $code) (i32.const 8)))))
    (block $default"#,1);
        wat=wat.replacen("    (local $i i32)",r#"    (local $i i32)
    (if (i32.shr_u (local.get $direction) (i32.const 8)) (then
      (return_call_indirect (type $copy)
        (i32.and (local.get $direction) (i32.const 255)) (local.get $bytes) (local.get $offset) (local.get $address) (local.get $length)
        (i32.add (i32.shr_u (local.get $direction) (i32.const 8)) (i32.const 1)))))"#,1);
    let router=native(Module::new(engine,wat))?;
    if modules.len()>=4 {modules.remove(0);}
    modules.push((engine.clone(),backing.clone(),router.clone()));
    Ok((backing,router))
}

/// Native-only modules need a queue/quota, but no GC byte-array/accessor
/// module. Keep the reservation separate from first JS buffer exposure.
fn reserve_foreign<T:Host>(context:&mut impl AsContextMut<Data=T>,memory:&SharedMemory)->Result<()> {
    let s=&mut context.as_context_mut();let key=memory.offscript_identity();
    if s.data_mut().shared_memory_state().foreign.as_ref().is_some_and(|f|f.slots.contains_key(&key)){return Ok(());}
    let quota=crate::web_assembly::allocation_quota(s);
    let charge=native(memory.offscript_attach_quota(quota))?;
    let foreign=s.data_mut().shared_memory_state().foreign.get_or_insert_with(||Box::new(ForeignState{table:None,slots:HashMap::new()}));
    anyhow::ensure!(foreign.slots.len()<128,"shared backing quota exceeded");
    foreign.slots.insert(key,(None,charge));Ok(())
}

/// Two slots per allocation, bounded by the author memory-count quota. The
/// original accessor remains unchanged until the first foreign allocation.
fn foreign_accessors<T:Host>(context:&mut impl AsContextMut<Data=T>,memory:&SharedMemory)->Result<i32> {
    use wasmtime::{Ref,RefType,Table,TableType};
    let s=&mut context.as_context_mut();let key=memory.offscript_identity();
    reserve_foreign(s,memory)?;
    if let Some(slot)=s.data_mut().shared_memory_state().foreign.as_ref().and_then(|f|f.slots.get(&key)).and_then(|p|p.0){
        anyhow::ensure!(slot>=0,"shared accessor allocation previously failed");return Ok(slot);
    }
    // Wasmtime retains installed definitions until Store teardown. Even an
    // embedding limiter that repeatedly refuses table growth must not make a
    // failing buffer getter retain another helper instance on every attempt.
    // Fail closed for this backing after one unsuccessful exposure attempt.
    s.data_mut().shared_memory_state().foreign.as_mut().unwrap().slots.get_mut(&key).unwrap().0=Some(-1);
    let cluster=cluster(s)?;attach(s,&cluster)?;
    if s.data_mut().shared_memory_state().foreign.as_ref().unwrap().table.is_none() {
        let table=native(Table::new(&mut *s,TableType::new(RefType::FUNCREF,2,Some(258)),Ref::Func(None)))?;
        let (op_global,copy_global)={let state=s.data_mut().shared_memory_state();(state.memory_global.unwrap(),state.copy_global.unwrap())};
        for (i,global) in [(0,op_global),(1,copy_global)] {
            let Val::FuncRef(func)=global.get(&mut *s) else{anyhow::bail!("shared accessor type")};
            native(table.set(&mut *s,i,Ref::Func(func)))?;
        }
        let (_,module)=foreign_modules(s.engine())?;
        let instance=native(Instance::new(&mut *s,&module,&[table.into(),cluster.memory.clone().into()]))?;
        let op=instance.get_func(&mut *s,"op").context("shared router op")?;
        let copy=instance.get_func(&mut *s,"copy").context("shared router copy")?;
        native(op_global.set(&mut *s,Val::FuncRef(Some(op))))?;
        native(copy_global.set(&mut *s,Val::FuncRef(Some(copy))))?;
        s.data_mut().shared_memory_state().foreign.as_mut().unwrap().table=Some(table);
    }
    let table=s.data_mut().shared_memory_state().foreign.as_ref().unwrap().table.unwrap();
    anyhow::ensure!(table.size(&*s)<258,"shared accessor quota exceeded");
    let (module,_)=foreign_modules(s.engine())?;
    let instance=native(Instance::new(&mut *s,&module,&[memory.clone().into()]))?;
    let slot=native(table.grow(&mut *s,2,Ref::Func(None)))?;
    for (i,name) in [(slot,"op"),(slot+1,"copy")] {
        let f=instance.get_func(&mut *s,name).context("shared backing accessor")?;
        native(table.set(&mut *s,i,Ref::Func(Some(f))))?;
    }
    let selector=(slot as i32)<<8;
    s.data_mut().shared_memory_state().foreign.as_mut().unwrap().slots.get_mut(&key).unwrap().0=Some(selector);
    Ok(selector)
}

/// The block behind a buffer object's handle.
pub(crate) fn block<T: Host>(context: &mut impl AsContextMut<Data=T>, handle: Option<Rooted<AnyRef>>) -> Result<Arc<Block>> {
    let caller=&mut context.as_context_mut();
    let handle = handle.context("missing SharedArrayBuffer handle")?;
    let external = native(ExternRef::convert_any(&mut *caller, handle))?;
    let data = native(external.data(&*caller))?.context("SharedArrayBuffer handle without data")?;
    Ok(data.downcast_ref::<Handle>().context("not a SharedArrayBuffer handle")?.0.clone())
}

/// A handle `externref` for `block` in this store, attaching the accessor
/// module first so that the runtime can read the block.
pub(crate) fn handle<T: Host>(context: &mut impl AsContextMut<Data=T>, block: Arc<Block>) -> Result<Option<Rooted<AnyRef>>> {
    let caller=&mut context.as_context_mut();
    let cluster = block.cluster.clone();
    attach(caller, &cluster)?;
    let external = native(ExternRef::new(&mut *caller, Handle(block)))?;
    Ok(Some(native(AnyRef::convert_extern(&mut *caller, external))?))
}

fn alloc<T: Host>(mut caller: Caller<'_, T>, length: i32, max: i32) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    caller.data_mut().runtime_charge(0)?;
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

fn host<T: Host>(mut caller: Caller<'_, T>, op: i32, handle: Option<Rooted<AnyRef>>, a: i64, b: i64, c: f64) -> wasmtime::Result<i64> {
    // Clocks are used by ordinary programs. They need none of the shared wait
    // machinery, including its interruption and allocation/error paths.
    if op==HOST_CLOCK {
        let shared=caller.data_mut().shared_memory_state();
        return Ok(if a==0 {shared.clock_origin.elapsed().as_nanos().min(i64::MAX as u128) as i64}
            else {shared.clock_epoch_micros});
    }
    caller.data_mut().runtime_charge(0)?;
    if op == HOST_WAIT32 || op == HOST_WAIT64 {
        if !caller.data_mut().shared_memory_state().can_block {return Ok(-1);}
        let block=if handle.is_some(){Some(wasm(block(&mut caller,handle))?)}else{None};
        let cluster=block.as_ref().map(|b|b.cluster.clone()).or_else(||caller.data_mut().shared_memory_state().cluster.clone()).ok_or_else(||wasmtime::format_err!("no shared memory"))?;let mut last=Instant::now();
        return cluster.wait_on(block.as_ref().map_or((0,a as u32),|x|x.key(a as u32)),c,
            ||block.as_ref().map_or_else(||cluster.holds(a as u32,b,op==HOST_WAIT64),|x|x.holds(a as u32,b,op==HOST_WAIT64)),
            &mut ||poll_budget(&mut caller,&mut last));
    }
    if op==HOST_GROW {
        let block=wasm(block(&mut caller,handle))?;
        let memory=block.foreign.as_ref().ok_or_else(||wasmtime::format_err!("not a Wasm shared buffer"))?;
        let current=memory.data().len() as i64;
        if a<current || a%PAGE as i64!=0 || a>block.max {return Ok(-1);}
        return Ok(if memory.offscript_grow_to_in_store(&mut caller,a as usize)?{0}else{-1});
    }
    if op == HOST_POLL {
        let mut step=wasm(caller.data_mut().shared_memory_state().poll_step())?;
        if let Poll::Ready(code)=step {return Ok(code);}
        // HTTP drivers select between the next guest deadline and socket
        // progress. They run the same checkpoint again when either wakes.
        #[cfg(feature = "http")]
        if crate::node_compat::http_server::in_event_loop(caller.data_mut()) {
            return Ok(-1);
        }
        let mut last=Instant::now();
        loop {
            poll_budget(&mut caller,&mut last)?;
            match step {
                Poll::Ready(code)=>return Ok(code),
                Poll::Wait(settled,deadline)=>wait_for_settlement(&settled,deadline),
            }
            // Charge the elapsed park before consuming a settlement, including
            // a ready timer, so notification cannot evade the host budget.
            poll_budget(&mut caller,&mut last)?;
            step=wasm(caller.data_mut().shared_memory_state().poll_step())?;
        }
    }
    wasm((|| match op {
        HOST_BASE => {
            let block=block(&mut caller,handle)?;
            let selector=match &block.foreign {Some(memory)=>{anyhow::ensure!(a==1,"recompile runtime for foreign shared buffers");foreign_accessors(&mut caller,memory)?},None=>0};
            Ok(((selector as i64)<<32) | i64::from(block.base()))
        },
        HOST_LENGTH=>Ok(i64::from(block(&mut caller,handle)?.length())),
        HOST_MAX => Ok(block(&mut caller, handle)?.max),
        HOST_NOTIFY => {
            let block=if handle.is_some(){Some(block(&mut caller,handle)?)}else{None};
            let cluster=block.as_ref().map(|b|b.cluster.clone()).or_else(||caller.data_mut().shared_memory_state().cluster.clone()).context("no shared memory")?;
            Ok(cluster.notify_on(block.as_ref().map_or((0,a as u32),|b|b.key(a as u32)),b))
        }
        HOST_WAIT_ASYNC32 | HOST_WAIT_ASYNC64 => {
            let block=if handle.is_some(){Some(block(&mut caller,handle)?)}else{None};
            caller.data_mut().shared_memory_state().wait_async(block,a as u32, (a >> 32) as u32, b, op == HOST_WAIT_ASYNC64, c)
        }
        HOST_TIMER => {
            if b == 1 {
                let shared=&mut caller.data_mut().shared_memory_state();
                if shared.pending.get(&(a as u32)).is_some_and(|p| p.address == NO_CELL) {
                    shared.remove_pending(a as u32);
                }
                return Ok(0);
            }
            let deadline = Instant::now().checked_add(Duration::from_secs_f64(c.clamp(0.0, 1e12) / 1000.0));
            let shared=&mut caller.data_mut().shared_memory_state();
            anyhow::ensure!(shared.pending.len()<MAX_WAITERS,"pending shared-task quota exceeded");
            shared.next_order=shared.next_order.wrapping_add(1);
            shared.insert_pending(a as u32, Pending { block: None, address: NO_CELL, deadline, waiter: None, order: shared.next_order });
            Ok(0)
        }
        _ => anyhow::bail!("unknown shared memory operation {op}"),
    })())
}

/// Expose performance.now and console timers without attaching the allocation,
/// wait or timer queue hooks to a synchronous store.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn enable_clock_only<T: Host>(store: &mut Store<T>, instance: &Instance) -> Result<()> {
    let global = instance.get_cached_global(&mut *store, export_key!(HOST_EXPORT)).context("clock host global")?;
    let clock = Func::wrap(&mut *store,
        |caller: Caller<'_, T>, op: i32, handle: Option<Rooted<AnyRef>>, a: i64, b: i64, c: f64| {
            match op {
                HOST_CLOCK => host(caller, op, handle, a, b, c),
                HOST_POLL => Ok(-1),
                _ => wasmtime::bail!("shared memory and timers unavailable in synchronous sandbox"),
            }
        });
    native(global.set(&mut *store, Val::FuncRef(Some(clock))))
}

/// Give an instantiated module's runtime the host's shared-memory functions.
/// Modules without the globals (older output) are left alone; nothing is
/// allocated until a program creates a SharedArrayBuffer.
pub(crate) fn enable<T: Host>(store: &mut Store<T>, instance: &Instance) -> Result<()> {
    let Some(alloc_global) = instance.get_cached_global(&mut *store, export_key!(ALLOC_EXPORT)) else {
        return Ok(());
    };
    let host_global = instance.get_cached_global(&mut *store, export_key!(HOST_EXPORT)).context("shared host global")?;
    let memory_global = instance.get_cached_global(&mut *store, export_key!(MEMORY_EXPORT));
    let copy_global = instance.get_cached_global(&mut *store, export_key!(COPY_EXPORT));
    let state = &mut store.data_mut().shared_memory_state();
    state.memory_global = memory_global;
    state.copy_global = copy_global;
    let alloc_func = Func::wrap(&mut *store, alloc::<T>);
    native(alloc_global.set(&mut *store, Val::FuncRef(Some(alloc_func))))?;
    let host_func = Func::wrap(&mut *store, host::<T>);
    native(host_global.set(&mut *store, Val::FuncRef(Some(host_func))))?;
    Ok(())
}

/// The strings of the runtime's shared-memory block, by `fs_shared_text`
/// index (property names, results and error texts). They are added when the
/// module is finished, after every prelude and program string: placing them
/// in the `wasm!` data would move the offsets of all later names, which the
/// lookup caches hash.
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
    use wasmtime::{AsContextMut,Engine, Instance, MemoryType, Module, SharedMemory, Store};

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
    fn nonblocking_waiters_wake_the_host_outside_locks_and_coalesce() {
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();let cluster=super::Cluster::new(&engine).unwrap();
        let block=cluster.allocate(16,None).unwrap();let address=block.base();
        let mut state=super::State::default();state.cluster=Some(cluster.clone());state.can_block=false;
        let count=std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));let calls=count.clone();let queue=cluster.clone();
        state.set_waker(std::sync::Arc::new(move || {assert!(queue.waiters.try_lock().is_ok());calls.fetch_add(1,std::sync::atomic::Ordering::Relaxed);})).unwrap();
        for id in 0..2 {assert_eq!(state.wait_async(Some(block.clone()),address,id,0,false,1000.0).unwrap(),0);}
        assert!(state.next_wait_deadline().is_some());assert!(!state.has_ready_waiters());
        assert_eq!(cluster.notify(address,2),2);assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed),1);
        assert!(state.has_ready_waiters());assert_eq!(state.poll().unwrap(),0);assert_eq!(state.poll().unwrap(),4);
        assert!(!state.has_ready_waiters());assert!(state.next_wait_deadline().is_none());
        assert_eq!(state.wait_async(Some(block.clone()),address,2,0,false,f64::INFINITY).unwrap(),0);
        let weak=std::sync::Arc::downgrade(&block);drop(block);
        cluster.close();assert!(cluster.waiters.lock().unwrap().is_empty());
        assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed),2);
        assert!(state.has_ready_waiters());assert_eq!(state.poll().unwrap(),-2);
        assert!(!state.has_ready_waiters());assert!(state.pending.is_empty());
        assert!(weak.upgrade().is_none(),"closed pending wait releases backing");
        cluster.close();assert_eq!(count.load(std::sync::atomic::Ordering::Relaxed),2);
    }

    #[test]
    fn javascript_shared_memory_spine() {
        let out=crate::units::testing::run(include_str!("../tests/js/web-assembly-shared-memory.js"));
        assert_eq!(out,include_str!("../tests/js/web-assembly-shared-memory.stdout"));
    }

    fn text(store:&mut Store<crate::host::Host>,runtime:Instance,text:&str)->wasmtime::Rooted<wasmtime::AnyRef> {
        use wasmtime::{ArrayRef,ArrayRefPre,Val};
        let make=runtime.get_func(&mut *store,"func/fs_string_from_units").unwrap();
        let ty=make.ty(&*store).param(0).unwrap().as_ref().unwrap().heap_type().as_concrete_array().unwrap().clone();
        let pre=ArrayRefPre::new(&mut *store,ty);
        let units=text.encode_utf16().map(|u|Val::I32(u as i32)).collect::<Vec<_>>();
        let units=ArrayRef::new_fixed(&mut *store,&pre,&units).unwrap();let mut result=[Val::AnyRef(None)];
        make.call(&mut *store,&[Val::AnyRef(Some(units.to_anyref()))],&mut result).unwrap();*result[0].unwrap_anyref().unwrap()
    }
    fn global(store:&mut Store<crate::host::Host>,runtime:Instance,name:&str)->wasmtime::Rooted<wasmtime::AnyRef> {
        let name=text(store,runtime,name);let this=runtime.get_global(&mut *store,"global/global_this").unwrap().get(&mut *store);
        let get=runtime.get_func(&mut *store,"func/get_property_value_str").unwrap();let mut result=[wasmtime::Val::AnyRef(None)];
        get.call(&mut *store,&[this,wasmtime::Val::AnyRef(Some(name))],&mut result).unwrap();*result[0].unwrap_anyref().unwrap()
    }
    fn put_global(store:&mut Store<crate::host::Host>,runtime:Instance,name:&str,value:wasmtime::Rooted<wasmtime::AnyRef>) {
        let name=text(store,runtime,name);let this=runtime.get_global(&mut *store,"global/global_this").unwrap().get(&mut *store);
        runtime.get_func(&mut *store,"func/set_property_value_str").unwrap().call(&mut *store,&[this,wasmtime::Val::AnyRef(Some(name)),wasmtime::Val::AnyRef(Some(value))],&mut []).unwrap();
    }
    fn script(store:&mut Store<crate::host::Host>,source:&str) {
        let unit=crate::embedding::compile_script_unit(&mut *store,source).unwrap();
        let module=Module::new(crate::units::testing::engine(),&unit.wasm).unwrap();
        let entry=crate::embedding::link_script_unit(&mut *store,&unit,&module).unwrap();
        entry.call(store,&[],&mut [wasmtime::Val::AnyRef(None)]).unwrap();
    }
    #[test]
    fn transferred_wasm_buffers_alias_across_real_javascript_agents_and_native_waiters() {
        let unit=crate::units::testing::unit("globalThis.m=new WebAssembly.Memory({initial:1,maximum:4,shared:true});globalThis.sab=m.buffer;");
        let (mut owner,runtime,result)=crate::units::testing::start(Default::default(),&unit,true);assert_eq!(result.unwrap(),0);
        let buffer=global(&mut owner,runtime,"sab");
        let token=super::SharedBufferTransfer::from_buffer(&mut owner,runtime,buffer).unwrap();
        let memory=token.wasm_memory().unwrap();let cluster=token.block.cluster.clone();
        let module=Module::new(crate::units::testing::engine(),WAT).unwrap();
        let native=Instance::new(&mut owner,&module,&[memory.into()]).unwrap();
        let notify=native.get_typed_func::<(i32,i32),i32>(&mut owner,"notify").unwrap();
        let empty=crate::units::testing::unit("");
        for mode in 0..3 {
            let token=token.clone();let empty=empty.clone();let module=module.clone();
            let child=crate::host::guest_thread_builder().spawn(move || {
                let (mut store,runtime,result)=crate::units::testing::start(Default::default(),&empty,true);assert_eq!(result.unwrap(),0);
                let buffer=token.to_buffer(&mut store,runtime).unwrap();let rooted=buffer.to_rooted(&mut store);
                put_global(&mut store,runtime,"received",rooted);
                if mode==1 {
                    let native=Instance::new(&mut store,&module,&[token.wasm_memory().unwrap().into()]).unwrap();
                    let f=native.get_typed_func::<(i32,i32,i64),i32>(&mut store,"wait").unwrap();
                    assert_eq!(f.call(&mut store,(0,0,-1)).unwrap(),0);
                    script(&mut store,"if(received.byteLength!==65536)throw Error('transferred fixed length');");
                }else if mode==0 {
                    script(&mut store,"console.log(Atomics.wait(new BigInt64Array(received),0,0n));");
                    assert_eq!(store.data().stdout,b"ok\n");
                }else {
                    script(&mut store,"Atomics.waitAsync(new Int32Array(received),0,0).value.then(v=>console.log(v));__fsDrain();");
                    assert_eq!(store.data().stdout,b"ok\n");
                }
                store.gc(None).unwrap();
                assert!(store.data().shared.pending.is_empty());
            }).unwrap();
            until_queued(&cluster,1);
            if mode==1 {
                script(&mut owner,"m.grow(1);console.log('JS notify',Atomics.notify(new Int32Array(sab),0,1));");
                assert_eq!(owner.data().stdout,b"JS notify 1\n");
            }else {assert_eq!(notify.call(&mut owner,(0,1)).unwrap(),1);}
            child.join().unwrap();
            assert!(cluster.waiters.lock().unwrap().is_empty());
        }
        token.cluster().close();
    }

    #[test]
    fn shared_backing_tables_and_waiters_are_agent_owned_across_realms() {
        let unit=crate::units::testing::unit("globalThis.memory=new WebAssembly.Memory({initial:1,maximum:3,shared:true});globalThis.buffer=memory.buffer;globalThis.parentSAB=SharedArrayBuffer.prototype;");
        let (mut store,runtime,result)=crate::units::testing::start(Default::default(),&unit,true);assert_eq!(result.unwrap(),0);
        let memory=global(&mut store,runtime,"memory");let parent_proto=global(&mut store,runtime,"parentSAB");
        let identity=store.data().shared.foreign.as_ref().unwrap().table.unwrap().offscript_identity(&store);
        let child=crate::embedding::create_realm(&mut store,runtime,222).unwrap().unwrap();
        let object=text(&mut store,runtime,"Object");let mut probe=[wasmtime::Val::AnyRef(None)];
        runtime.get_func(&mut store,"func/get_property_value_str").unwrap().call(&mut store,&[wasmtime::Val::AnyRef(Some(child)),wasmtime::Val::AnyRef(Some(object))],&mut probe).unwrap();
        let mut previous=[wasmtime::Val::AnyRef(None)];
        runtime.get_func(&mut store,"func/fs_realm_enter_probe").unwrap().call(&mut store,&probe,&mut previous).unwrap();
        put_global(&mut store,runtime,"foreignMemory",memory);put_global(&mut store,runtime,"parentSAB",parent_proto);
        script(&mut store,"globalThis.localBuffer=new SharedArrayBuffer(16);globalThis.foreignBuffer=foreignMemory.buffer;if(Object.getPrototypeOf(foreignBuffer)!==parentSAB)throw Error('shared buffer realm');var view=new Int32Array(foreignBuffer);Atomics.store(view,0,41);if(Atomics.wait(view,0,41,0)!=='timed-out')throw Error('cross realm wait');Atomics.waitAsync(view,0,41).value.then(function(v){if(v!=='ok')throw Error('cross realm wake');globalThis.finished=true;});");
        runtime.get_func(&mut store,"func/fs_realm_restore").unwrap().call(&mut store,&previous,&mut []).unwrap();
        script(&mut store,"if(Atomics.load(new Int32Array(buffer),0)!==41)throw Error('shared realm bytes');if(Atomics.notify(new Int32Array(buffer),0,1)!==1)throw Error('shared realm queue');__fsDrain();");
        runtime.get_func(&mut store,"func/fs_realm_enter_probe").unwrap().call(&mut store,&probe,&mut [wasmtime::Val::AnyRef(None)]).unwrap();
        script(&mut store,"if(!finished)throw Error('foreign promise not settled');");
        assert_eq!(identity,store.data().shared.foreign.as_ref().unwrap().table.unwrap().offscript_identity(&store));
        assert!(store.data().shared.pending.is_empty());
        runtime.get_func(&mut store,"func/fs_realm_restore").unwrap().call(&mut store,&previous,&mut []).unwrap();
        script(&mut store,"Atomics.waitAsync(new Int32Array(buffer),0,41);");
        store.data().shared.cluster.as_ref().unwrap().close();
        script(&mut store,"__fsDrain();");
        assert!(store.data().shared.pending.is_empty());
        assert!(runtime.get_global(&mut store,"global/fs_atomics_promises").unwrap().get(&mut store).unwrap_anyref().is_none());
        assert_eq!(runtime.get_global(&mut store,"global/fs_atomics_waiters").unwrap().get(&mut store).unwrap_i32(),0);
    }

    #[test]
    fn pending_timers_keep_deadline_order_and_release_capacity() {
        let mut state=super::State::default();state.can_block=false;
        let now=std::time::Instant::now();
        for order in 0..128u64 {
            state.insert_pending(255-order as u32,super::Pending { block: None,address:super::NO_CELL,
                deadline:Some(now),waiter:None,order});
        }
        state.remove_pending(250); // Cancellation must remove its index entry.
        for order in 0..128u64 {
            let id=255-order as u32;if id==250 {continue;}
            assert_eq!(state.poll().unwrap(),i64::from(id)*4+2);
        }
        assert_eq!(state.poll().unwrap(),-1);
        assert!(state.deadlines.is_none() && state.pending.capacity()<=32);
        state.insert_pending(1,super::Pending { block: None,address:super::NO_CELL,deadline:None,waiter:None,order:0});
        assert_eq!(state.poll().unwrap(),-1);state.remove_pending(1);
        eprintln!("timer host layout: Pending={} deadline-key={} Waiter={} State={}",
            std::mem::size_of::<super::Pending>(),std::mem::size_of::<(std::time::Instant,u64,u32)>(),
            std::mem::size_of::<super::Waiter>(),std::mem::size_of::<super::State>());
    }

    fn queued_memory(engine:&Engine)->(SharedMemory,std::sync::Arc<super::Cluster>) {
        let memory=SharedMemory::new(engine,MemoryType::shared(1,65536)).unwrap();
        let cluster=super::Cluster::new(engine).unwrap();
        memory.offscript_set_wait_queue(std::sync::Arc::new(super::NativeWaitQueue{cluster:cluster.clone(),backing:memory.offscript_identity() as u64})).unwrap();
        (memory,cluster)
    }
    #[test]
    fn unused_shared_state_keeps_queue_and_foreign_accessors_cold() {
        let mut state=super::State::default();
        assert!(!state.has_ready_waiters());
        assert!(state.next_wait_deadline().is_none());
        assert!(matches!(state.poll_step().unwrap(),super::Poll::Ready(-1)));
        assert!(state.cluster.is_none());
        assert!(state.foreign.is_none());
        assert!(state.settled.is_none(),"an idle job checkpoint must not allocate a queue/waker");
    }

    fn until_queued(cluster:&super::Cluster,count:usize) {
        let start=std::time::Instant::now();
        while cluster.waiters.lock().unwrap().values().map(std::collections::VecDeque::len).sum::<usize>()!=count {
            assert!(start.elapsed().as_secs()<5,"waiter never queued");std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    #[test]
    fn native_and_javascript_waiters_share_fifo_and_backing_lifetime() {
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let (memory,cluster)=queued_memory(&engine);
        let module=Module::new(&engine,WAT).unwrap();
        let block=std::sync::Arc::new(super::Block{cluster:cluster.clone(),start:0,size:65536,max:-1,foreign:Some(memory.clone())});
        let weak=std::sync::Arc::downgrade(&block);
        let mut state=super::State::default();state.cluster=Some(cluster.clone());
        assert_eq!(state.wait_async(Some(block.clone()),64,7,0,false,f64::INFINITY).unwrap(),0);
        drop(block);assert!(weak.upgrade().is_some(),"pending promise owns backing");
        let child={let engine=engine.clone();let module=module.clone();let memory=memory.clone();
            crate::host::guest_thread_builder().spawn(move || {
                let mut store=Store::new(&engine,());let i=Instance::new(&mut store,&module,&[memory.into()]).unwrap();
                i.get_typed_func::<(i32,i32,i64),i32>(&mut store,"wait").unwrap().call(&mut store,(64,0,-1))
            }).unwrap()};
        until_queued(&cluster,2);
        let mut store=Store::new(&engine,());let i=Instance::new(&mut store,&module,&[memory.clone().into()]).unwrap();
        let notify=i.get_typed_func::<(i32,i32),i32>(&mut store,"notify").unwrap();
        assert_eq!(notify.call(&mut store,(64,1)).unwrap(),1);
        assert_eq!(state.poll().unwrap(),7*4,"JS waiter entered first");
        assert!(weak.upgrade().is_none(),"completed promise releases backing");
        assert_eq!(cluster.notify_on((memory.offscript_identity() as u64,64),1),1,"JS notify wakes native waiter");
        assert_eq!(child.join().unwrap().unwrap(),0);
        // Store teardown withdraws its async entries, including infinite waits.
        let block=std::sync::Arc::new(super::Block{cluster:cluster.clone(),start:0,size:65536,max:-1,foreign:Some(memory.clone())});
        state.wait_async(Some(block),64,8,0,false,f64::INFINITY).unwrap();drop(state);
        assert_eq!(notify.call(&mut store,(64,1)).unwrap(),0);
        assert!(super::deadline(f64::MAX).is_none());
    }
    #[test]
    fn native_waits_obey_fuel_epoch_can_block_and_cluster_cancellation() {
        for mode in 0..4 {
            let mut config=crate::host::runtime_config();config.consume_fuel(mode==0).epoch_interruption(mode==1);
            let engine=Engine::new(&config).unwrap();let (memory,cluster)=queued_memory(&engine);
            let module=Module::new(&engine,WAT).unwrap();let mut store=Store::new(&engine,());
            if mode==0 {store.set_fuel(30000).unwrap();}
            if mode==1 {store.set_epoch_deadline(1);}
            if mode==2 {store.as_context_mut().offscript_set_can_block(false);}
            let instance=Instance::new(&mut store,&module,&[memory.into()]).unwrap();
            let f=instance.get_typed_func::<(i32,i32,i64),i32>(&mut store,"wait").unwrap();
            let started=std::time::Instant::now();
            let child=if mode==1 || mode==3 {let cluster=cluster.clone();let engine=engine.clone();Some(std::thread::spawn(move || {
                until_queued(&cluster,1);if mode==1 {engine.increment_epoch();}else{cluster.close();}
            }))}else{None};
            let error=f.call(&mut store,(64,0,-1)).unwrap_err();
            if let Some(child)=child {child.join().unwrap();}
            assert!(started.elapsed().as_secs()<2,"native wait defeated budget");
            if mode==0 {assert_eq!(error.downcast_ref::<wasmtime::Trap>(),Some(&wasmtime::Trap::OutOfFuel));}
            else if mode==2 {assert!(error.to_string().contains("error while executing"),"{error:#}");assert!(format!("{error:#}").contains("cannot block"));}
            else {assert_eq!(error.downcast_ref::<wasmtime::Trap>(),Some(&wasmtime::Trap::Interrupt));}
            assert!(cluster.waiters.lock().unwrap().is_empty());
        }
    }
    #[test]
    fn native_wait_epoch_callback_can_notify_while_a_caller_holds_a_gc_value() {
        let mut config=crate::host::runtime_config();config.epoch_interruption(true);
        let engine=Engine::new(&config).unwrap();let (memory,cluster)=queued_memory(&engine);
        let module=Module::new(&engine,r#"(module
            (type $box (struct (field i32)))
            (import "e" "m" (memory 1 65536 shared))
            (func $wait (result i32)
                i32.const 64 i32.const 0 i64.const -1 memory.atomic.wait32)
            (func (export "run") (result i32) (local $b (ref null $box))
                i32.const 42 struct.new $box local.set $b
                call $wait drop local.get $b struct.get $box 0))"#).unwrap();
        let mut store=Store::new(&engine,());store.set_epoch_deadline(1);
        let callbacks=std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));let count=callbacks.clone();
        let queue=cluster.clone();let key=(memory.offscript_identity() as u64,64);
        store.epoch_deadline_callback(move |_context| {
            count.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
            assert_eq!(queue.notify_on(key,1),1,"epoch callback runs outside the wait-list lock");
            Ok(wasmtime::UpdateDeadline::Continue(1))
        });
        let instance=Instance::new(&mut store,&module,&[memory.into()]).unwrap();
        let function=instance.get_typed_func::<(),i32>(&mut store,"run").unwrap();
        let worker={let queue=cluster.clone();let engine=engine.clone();std::thread::spawn(move || {
            until_queued(&queue,1);engine.increment_epoch();
        })};
        let value=function.call(&mut store,());worker.join().unwrap();
        assert_eq!(value.unwrap(),42);assert_eq!(callbacks.load(std::sync::atomic::Ordering::Relaxed),1);
        assert!(cluster.waiters.lock().unwrap().is_empty());
    }
    #[test]
    fn shared_author_grow_honors_current_store_limiter_and_logical_maximum() {
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let limits=wasmtime::StoreLimitsBuilder::new().memory_size(65536).memories(1).build();
        let mut store=Store::new(&engine,limits);store.limiter(|s|s);
        let memory=SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(1,3)).unwrap();
        assert!(memory.offscript_grow_in_store(&mut store,1).unwrap().is_none());
        assert_eq!(memory.offscript_grow_in_store(&mut store,0).unwrap(),Some(1));
        let module=Module::new(&engine,r#"(module (import "e" "m" (memory 1 3 shared))
            (func (export "grow") (param i32) (result i32) local.get 0 memory.grow))"#).unwrap();
        let instance=Instance::new(&mut store,&module,&[memory.clone().into()]).unwrap();
        let grow=instance.get_typed_func::<i32,i32>(&mut store,"grow").unwrap();
        assert_eq!(grow.call(&mut store,1).unwrap(),-1);
        assert_eq!(grow.call(&mut store,0).unwrap(),1);
        assert!(SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(0,0)).is_err(),"embedding memory count limit");
    }

    #[test]
    fn cluster_membership_counts_native_only_agents_and_honors_window_policy() {
        #[derive(Default)]
        struct Window(crate::embedding::State);
        impl crate::embedding::Host for Window {
            fn offscript(&self)->&crate::embedding::State{&self.0}
            fn offscript_mut(&mut self)->&mut crate::embedding::State{&mut self.0}
            fn runtime_charge(&mut self,_:usize)->wasmtime::Result<()>{Ok(())}
        }
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let (memory,cluster)=queued_memory(&engine);let membership=super::SharedMemoryCluster{cluster:cluster.clone()};
        let mut store=Store::new(&engine,Window::default());
        membership.attach(&mut store).unwrap();membership.attach(&mut store).unwrap();
        assert_eq!(cluster.stores.load(std::sync::atomic::Ordering::SeqCst),1);
        let module=Module::new(&engine,WAT).unwrap();let instance=Instance::new(&mut store,&module,&[memory.into()]).unwrap();
        let wait=instance.get_typed_func::<(i32,i32,i64),i32>(&mut store,"wait").unwrap();
        let error=wait.call(&mut store,(64,0,0)).unwrap_err();
        assert!(format!("{error:#}").contains("cannot block"));
        drop(store);assert_eq!(cluster.stores.load(std::sync::atomic::Ordering::SeqCst),0);
    }

    #[test]
    fn recursive_trampoline_domains_keep_general_host_calls() {
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let module=Module::new(&engine,r#"(module
            (rec (type $a (func (param i32) (result i32 i32))) (type (struct (field i32))))
            (rec (type $b (func (param i32) (result i32 i32))) (type (struct (field i64))))
            (func (export "one") (type $a) local.get 0 local.get 0 i32.const 1 i32.add)
            (func (export "two") (type $b) local.get 0 local.get 0 i32.const 2 i32.add))"#).unwrap();
        let mut store=Store::new(&engine,());let instance=Instance::new(&mut store,&module,&[]).unwrap();
        for (name,n) in [("one",1),("two",2)] {
            let f=instance.get_func(&mut store,name).unwrap();let mut values=[wasmtime::Val::I32(0),wasmtime::Val::I32(0)];
            f.call(&mut store,&[wasmtime::Val::I32(7)],&mut values).unwrap();
            assert_eq!(values.map(|v|v.unwrap_i32()),[7,7+n]);
        }
    }

    #[test]
    fn refused_accessor_growth_is_not_retried_with_more_retained_helpers() {
        use crate::embedding::Host;
        #[derive(Default)]
        struct Limited { state:crate::embedding::State, growth_checks:usize }
        impl Host for Limited {
            fn offscript(&self)->&crate::embedding::State{&self.state}
            fn offscript_mut(&mut self)->&mut crate::embedding::State{&mut self.state}
            fn runtime_charge(&mut self,_:usize)->wasmtime::Result<()>{Ok(())}
        }
        impl wasmtime::ResourceLimiter for Limited {
            fn memory_growing(&mut self,_:usize,_:usize,_:Option<usize>)->wasmtime::Result<bool>{Ok(true)}
            fn table_growing(&mut self,_:usize,desired:usize,_:Option<usize>)->wasmtime::Result<bool>{
                self.growth_checks+=1;Ok(desired<=2)
            }
        }
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let mut store=Store::new(&engine,Limited::default());store.limiter(|s|s);
        let membership=super::SharedMemoryCluster::new(&engine).unwrap();membership.attach(&mut store).unwrap();
        let ty=wasmtime::GlobalType::new(wasmtime::ValType::FUNCREF,wasmtime::Mutability::Var);
        let op=wasmtime::Global::new(&mut store,ty.clone(),wasmtime::Val::FuncRef(None)).unwrap();
        let copy=wasmtime::Global::new(&mut store,ty,wasmtime::Val::FuncRef(None)).unwrap();
        let state=store.data_mut().shared_memory_state();state.attached=true;state.memory_global=Some(op);state.copy_global=Some(copy);
        let memory=SharedMemory::new(&engine,MemoryType::shared(1,2)).unwrap();
        assert!(super::foreign_accessors(&mut store,&memory).is_err());
        let checks=store.data().growth_checks;assert!(checks>=2);
        for _ in 0..100 {assert!(super::foreign_accessors(&mut store,&memory).is_err());}
        assert_eq!(store.data().growth_checks,checks,"no further helper/table allocation attempts");
    }

    #[test]
    fn shared_growth_signals_belong_only_to_the_current_live_store() {
        use wasmtime::{Global,GlobalType,Val,ValType,Mutability};
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let memory=SharedMemory::new(&engine,MemoryType::shared(0,2)).unwrap();
        let mut owner=Store::new(&engine,());
        let ty=GlobalType::new(ValType::I32,Mutability::Var);
        let first=Global::new(&mut owner,ty.clone(),Val::I32(1)).unwrap();
        unsafe{first.offscript_shared_growth_signal(&mut owner).unwrap();}
        assert_eq!(memory.offscript_grow_in_store(&mut owner,0).unwrap(),Some(0));
        assert_eq!(first.get(&mut owner).unwrap_i32(),3);
        first.set(&mut owner,Val::I32(1)).unwrap();
        let mut receiver=Store::new(&engine,());
        let second=Global::new(&mut receiver,ty.clone(),Val::I32(1)).unwrap();
        assert_eq!(memory.offscript_grow_in_store(&mut receiver,0).unwrap(),Some(0));
        assert_eq!(first.get(&mut owner).unwrap_i32(),1);
        assert_eq!(second.get(&mut receiver).unwrap_i32(),1);
        unsafe{second.offscript_shared_growth_signal(&mut receiver).unwrap();}
        assert_eq!(memory.offscript_grow_in_store(&mut receiver,0).unwrap(),Some(0));
        assert_eq!(second.get(&mut receiver).unwrap_i32(),3);
        assert_eq!(first.get(&mut owner).unwrap_i32(),1);
        drop(owner);
        for _ in 0..64 {
            let mut next=Store::new(&engine,());
            let signal=Global::new(&mut next,ty.clone(),Val::I32(1)).unwrap();
            unsafe{signal.offscript_shared_growth_signal(&mut next).unwrap();}
            assert_eq!(memory.offscript_grow_in_store(&mut next,0).unwrap(),Some(0));
            assert_eq!(signal.get(&mut next).unwrap_i32(),3);
        }
        assert_eq!(second.get(&mut receiver).unwrap_i32(),3);
    }

    #[test]
    fn fixed_buffer_snapshot_is_coherent_during_concurrent_growth() {
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let memory=SharedMemory::new(&engine,MemoryType::shared(1,128)).unwrap();
        let done=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker={let memory=memory.clone();let done=done.clone();std::thread::spawn(move || {
            for _ in 0..127 {memory.grow(1).unwrap();}
            done.store(true,std::sync::atomic::Ordering::Release);
        })};
        loop {
            let (length,generation)=memory.offscript_buffer_snapshot();
            assert_eq!(length as u64,(generation+1)*65536);
            if done.load(std::sync::atomic::Ordering::Acquire){break;}
            std::thread::yield_now();
        }
        worker.join().unwrap();assert_eq!(memory.offscript_buffer_snapshot(),(128*65536,127));
    }

    #[test]
    fn shared_growth_reports_post_admission_failure_to_the_limiter() {
        struct Limits {failed:usize}
        impl wasmtime::ResourceLimiter for Limits {
            fn memory_growing(&mut self,_:usize,_:usize,_:Option<usize>)->wasmtime::Result<bool>{Ok(true)}
            fn memory_grow_failed(&mut self,_:wasmtime::Error)->wasmtime::Result<()> {self.failed+=1;Ok(())}
            fn table_growing(&mut self,_:usize,_:usize,_:Option<usize>)->wasmtime::Result<bool>{Ok(true)}
        }
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let mut store=Store::new(&engine,Limits{failed:0});store.limiter(|s|s);
        let memory=SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(1,1)).unwrap();
        assert!(memory.offscript_grow_in_store(&mut store,1).unwrap().is_none());
        assert_eq!(store.data().failed,1);
        assert_eq!(memory.offscript_grow_in_store(&mut store,0).unwrap(),Some(1));
        assert_eq!(store.data().failed,1);
    }

    #[test]
    fn failed_shared_instantiation_refunds_only_unallocated_store_counts() {
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let limits=wasmtime::StoreLimitsBuilder::new().memory_size(65536).memories(3).build();
        let mut store=Store::new(&engine,limits);store.limiter(|s|s);
        let module=Module::new(&engine,"(module (memory 1 1 shared) (memory 2 2 shared))").unwrap();
        let mut allocated=false;
        assert!(Instance::offscript_new(&mut store,&module,&[],&mut allocated).is_err());assert!(!allocated);
        for _ in 0..3 {SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(1,1)).unwrap();}
        assert!(SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(0,0)).is_err());
        // A data-segment error happens after installation: its memory still
        // belongs to the Store and must remain charged.
        let limits=wasmtime::StoreLimitsBuilder::new().memories(1).build();
        let mut store=Store::new(&engine,limits);store.limiter(|s|s);
        let module=Module::new(&engine,r#"(module (memory 0 1 shared) (data (i32.const 0) "x"))"#).unwrap();
        assert!(Instance::offscript_new(&mut store,&module,&[],&mut allocated).is_err());
        assert!(SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(0,0)).is_err());
    }

    #[test]
    fn shared_growth_reserves_all_attached_store_quotas_and_rolls_back() {
        let engine=Engine::new(&crate::host::runtime_config()).unwrap();
        let owner=wasmtime::OffscriptResourceQuota::new(3*65536,3*65536,2,0,0,0);
        let receiving=wasmtime::OffscriptResourceQuota::new(65536,3*65536,2,0,0,0);
        let mut store=Store::new(&engine,());
        let memory={let _scope=owner.enter();SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(1,3)).unwrap()};
        assert!(memory.offscript_attach_quota(owner.clone()).unwrap().is_none(),"owner not double charged");
        let attached=memory.offscript_attach_quota(receiving.clone()).unwrap().unwrap();
        assert!(memory.offscript_grow_in_store(&mut store,1).unwrap().is_none());
        let other={let _scope=owner.enter();SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(1,1)).unwrap()};
        assert_eq!(other.size(),1,"failed growth rolled reservations back");
        drop(attached);
        assert_eq!(memory.offscript_grow_in_store(&mut store,1).unwrap(),Some(1));
        assert!(memory.offscript_grow_in_store(&mut store,1).unwrap().is_none(),"cumulative owner quota");
        let _scope=owner.enter();
        assert!(SharedMemory::offscript_new_in_store(&mut store,MemoryType::shared(0,0)).is_err(),"small allocations cannot escape count quota");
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
