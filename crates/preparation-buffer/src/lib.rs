//! Source-free buffers lent between preparation phases. The host owns the
//! per-thread pool, its aggregate budget, and its idle lifetime.
use std::{
    alloc::{self, Layout},
    cell::RefCell,
    ptr::NonNull,
    sync::{Arc, Mutex, Weak, atomic::{AtomicBool, Ordering}},
};

const MIN: usize = 128 << 10;
// Preserve an output-sized chunk plus smaller table-sized chunks. Individual
// blocks remain capped at 8 MiB; the host shares this reserve's aggregate
// budget with the existing typed scratch and owns its idle lifetime.
const RESERVE: usize = 10 << 20;
const SMALL_BUFFER: usize = 1 << 20;
static POOL_TABLES: AtomicBool = AtomicBool::new(true);
fn reserve_limit() -> usize {
    if POOL_TABLES.load(Ordering::Relaxed) { RESERVE } else { MAX_BUFFER }
}
/// Hosts whose native allocator already reuses medium blocks can keep its
/// table path. This thread-safe hint affects new tables; each live table keeps
/// its allocator mode, so changing the hint cannot change its deallocation.
/// The standalone jemalloc CLI selects this at startup, before compiler work.
pub fn prefer_native_tables() { POOL_TABLES.store(false, Ordering::Relaxed); }
const MAX_BUFFER: usize = 8 << 20;
pub struct Pool {
    buffers: Vec<Vec<u8>>,
    bytes: usize,
    limit: usize,
    pauses: usize,
    finished_large_parse: bool,
    enabled: bool,
}
impl Default for Pool {
    fn default() -> Self {
        Self {
            buffers: Vec::new(),
            bytes: 0,
            limit: reserve_limit(),
            pauses: 0,
            finished_large_parse: false,
            enabled: true,
        }
    }
}
impl Pool {
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit.min(reserve_limit());
        while self.bytes > self.limit {
            let buffer = self.buffers.pop().unwrap();
            self.bytes -= buffer.capacity();
        }
    }
    fn take(&mut self, size: usize) -> Option<Vec<u8>> {
        if !self.enabled {
            return None;
        }
        let index = self
            .buffers
            .iter()
            .enumerate()
            .filter(|(_, b)| b.capacity() >= size && b.capacity() <= size.saturating_mul(2))
            .min_by_key(|(_, b)| b.capacity())
            .map(|(i, _)| i);
        let Some(index) = index else {
            // A larger live allocation cannot use this reserve. Keeping it
            // through arena growth only raises the preparation peak.
            if size > self.limit.min(MAX_BUFFER) {
                self.buffers.clear();
                self.bytes = 0;
            }
            return None;
        };
        let buffer = self.buffers.swap_remove(index);
        self.bytes -= buffer.capacity();
        Some(buffer)
    }
    fn put(&mut self, mut buffer: Vec<u8>) {
        let capacity = buffer.capacity();
        if !self.enabled || self.pauses != 0 || capacity < MIN || capacity > self.limit.min(MAX_BUFFER) {
            return;
        }
        // One output-sized block is enough. Keeping intermediate 2/4 MiB
        // chunks crowds out the table-sized reserve and the native allocator's
        // other setup allocations, even though placement cannot use them.
        if capacity > SMALL_BUFFER {
            if self.buffers.iter().any(|old| old.capacity() > SMALL_BUFFER && old.capacity() >= capacity) {
                return;
            }
            let mut index = 0;
            while index < self.buffers.len() {
                if self.buffers[index].capacity() > SMALL_BUFFER {
                    let old = self.buffers.swap_remove(index);
                    self.bytes -= old.capacity();
                } else { index += 1; }
            }
        }
        // A few small early returns must not exclude the later arena chunk
        // that can supply setup's contiguous payload. Prefer larger reusable
        // blocks; never evict a larger block just to cache a small one.
        while capacity > self.limit.saturating_sub(self.bytes) {
            let Some(index) = self
                .buffers
                .iter()
                .enumerate()
                .filter(|(_, old)| old.capacity() < capacity)
                .min_by_key(|(_, old)| old.capacity())
                .map(|(i, _)| i)
            else {
                return;
            };
            let old = self.buffers.swap_remove(index);
            self.bytes -= old.capacity();
        }
        buffer.clear();
        self.bytes += capacity;
        self.buffers.push(buffer);
    }
}
thread_local! {
    static LOCAL: RefCell<Weak<Mutex<Pool>>> = const { RefCell::new(Weak::new()) };
}
pub fn attach(pool: &Arc<Mutex<Pool>>) {
    LOCAL.with(|local| *local.borrow_mut() = Arc::downgrade(pool));
}
fn local() -> Option<Arc<Mutex<Pool>>> {
    LOCAL
        .try_with(|local| local.borrow().upgrade())
        .ok()
        .flatten()
}
/// Suppress new cache returns while a parse arena is live. Existing buffers
/// can still be borrowed; dead parse chunks are lent only after its lease ends.
/// A weak handle lets explicit release/idle expiry reclaim the reserve even
/// while a long parse is active, and permits arenas to move between threads.
pub struct CachePause(Weak<Mutex<Pool>>);
pub fn pause_returns() -> CachePause {
    let Some(pool) = local() else {
        return CachePause(Weak::new());
    };
    {
        let mut state = pool.lock().unwrap();
        // Native allocators already reuse a warm compiler's pages. Keeping a
        // separate reserve after the first large parse perturbs that reuse.
        if state.pauses == 0 && state.finished_large_parse {
            state.enabled = false;
            state.buffers.clear();
            state.bytes = 0;
        }
        state.pauses += 1;
    }
    CachePause(Arc::downgrade(&pool))
}
impl Drop for CachePause {
    fn drop(&mut self) {
        if let Some(pool) = self.0.upgrade() {
            pool.lock().unwrap().pauses -= 1;
        }
    }
}
/// Mark the completed large parse, after its chunks have been returned. Its
/// setup can still borrow them; the next parse uses the normal warm allocator.
/// Idle expiry creates a fresh pool and restores the cold fast path.
pub fn finished_large_parse() {
    if let Some(pool) = local() {
        pool.lock().unwrap().finished_large_parse = true;
    }
}
/// Empty storage; no initialized values or source bytes are exposed on reuse.
pub fn take(size: usize) -> Vec<u8> {
    if size >= MIN {
        if let Some(pool) = local() {
            if let Some(buffer) = pool.lock().unwrap().take(size) {
                return buffer;
            }
        }
    }
    Vec::with_capacity(size)
}
/// Final packing knows the complete payload size. Release any reserve that
/// cannot supply it, rather than retaining large chunks behind a small output.
pub fn take_packed(size: usize) -> Vec<u8> {
    let reused = local().and_then(|pool| {
        let mut state = pool.lock().unwrap();
        let reused = if size >= MIN { state.take(size) } else { None };
        // Placement is the last bulk acquisition. Release other dead chunks
        // before the returned payload overlaps the remaining live unit.
        state.buffers.clear();
        state.bytes = 0;
        reused
    });
    reused.unwrap_or_else(|| Vec::with_capacity(size))
}
pub fn recycle(buffer: Vec<u8>) {
    if buffer.capacity() >= MIN {
        if let Some(pool) = local() {
            pool.lock().unwrap().put(buffer);
        }
    }
}
/// Allocate an aligned arena region and report its true backing allocation.
/// Large regions use byte allocations so later byte buffers can own the same
/// storage with the correct allocator layout, including on non-malloc hosts.
pub fn allocate_chunk(layout: Layout) -> Option<(NonNull<u8>, NonNull<u8>, Layout)> {
    if layout.size() == 0 {
        return None;
    }
    // AST chunks need at most 16-byte alignment. Keep highly aligned native
    // callers on their original allocator path instead of reserving align-1
    // extra bytes, which could greatly inflate their virtual allocation.
    if layout.align() > 16 {
        let ptr = NonNull::new(unsafe { alloc::alloc(layout) })?;
        return Some((ptr, ptr, layout));
    }
    let pool = if layout.size() >= MIN { local() } else { None };
    let mut state = pool.as_ref().map(|pool| pool.lock().unwrap());
    if state.as_ref().is_none_or(|state| !state.enabled) {
        // Keep the native allocator's exact layout on ordinary warm paths.
        let ptr = NonNull::new(unsafe { alloc::alloc(layout) })?;
        return Some((ptr, ptr, layout));
    }
    let size = layout.size().checked_add(layout.align() - 1)?;
    Layout::array::<u8>(size).ok()?;
    let reused = state.as_mut().unwrap().take(size);
    drop(state);
    let mut buffer = if let Some(buffer) = reused {
        buffer
    } else {
        let mut buffer = Vec::new();
        buffer.try_reserve_exact(size).ok()?;
        buffer
    };
    let backing_layout = Layout::array::<u8>(buffer.capacity()).ok()?;
    let base = NonNull::new(buffer.as_mut_ptr())?;
    let offset = base.as_ptr().align_offset(layout.align());
    // SAFETY: the extra align-1 bytes cover any alignment padding. No live
    // values occupy the empty vector; the arena assumes exclusive ownership.
    let start = unsafe { base.add(offset) };
    std::mem::forget(buffer);
    Some((start, base, backing_layout))
}
/// # Safety
/// `ptr` exclusively owns the global allocation described by `layout`.
pub unsafe fn deallocate_chunk(ptr: *mut u8, layout: Layout) {
    if layout.align() == 1 && layout.size() >= MIN {
        // SAFETY: u8's alignment matches the actual allocation layout. No
        // elements are read or dropped, even if the arena contained padding.
        recycle(unsafe { Vec::from_raw_parts(ptr, 0, layout.size()) });
    } else {
        unsafe { alloc::dealloc(ptr, layout) };
    }
}

/// Allocator for request-local flat tables. Large allocations carry their true
/// backing layout in a private prefix so arena pages can safely supply typed
/// storage; ordinary small allocations retain the native realloc path.
#[derive(Clone, Copy, Debug)]
pub struct Reuse { pooled: bool }
impl Default for Reuse {
    fn default() -> Self {
        // Snapshot the lease policy once. Unregistered/warm preparations use
        // exact native layouts, including native realloc, throughout a table's
        // lifetime; a later pool/hint change cannot reinterpret its allocation.
        let pooled = POOL_TABLES.load(Ordering::Relaxed)
            && local().is_some_and(|pool| pool.lock().unwrap().enabled);
        Self { pooled }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table<T>(allocator_api2::vec::Vec<T, Reuse>);
impl<T> Default for Table<T> {
    fn default() -> Self { Self(allocator_api2::vec::Vec::new_in(Reuse::default())) }
}
impl<T> Table<T> {
    /// Explicit native storage, without a pool lease or a private prefix.
    pub fn native() -> Self { Self(allocator_api2::vec::Vec::new_in(Reuse { pooled: false })) }
}
impl<T> std::ops::Deref for Table<T> {
    type Target = allocator_api2::vec::Vec<T, Reuse>;
    fn deref(&self) -> &Self::Target { &self.0 }
}
impl<T> std::ops::DerefMut for Table<T> {
    fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}
impl<'a, T> IntoIterator for &'a Table<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter { self.0.iter() }
}
pub fn table<T>() -> Table<T> { Table::default() }

#[derive(Clone, Copy)]
struct Header { base: NonNull<u8>, layout: Layout }
fn prefix(layout: Layout) -> usize {
    std::mem::size_of::<Header>().next_multiple_of(layout.align())
}
impl Reuse {
    fn prefixed(self, layout: Layout) -> bool { self.pooled && layout.size() >= MIN && layout.align() <= 16 }
}

// SAFETY: every returned block covers the requested layout, with its alignment.
// The private prefix preserves the original allocation's base and layout for
// deallocation even after the pool expires or ownership crosses threads.
unsafe impl allocator_api2::alloc::Allocator for Reuse {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, allocator_api2::alloc::AllocError> {
        use allocator_api2::alloc::{Global, AllocError};
        if !self.prefixed(layout) { return Global.allocate(layout); }
        let size = layout.size().checked_add(prefix(layout)).ok_or(AllocError)?;
        let region = Layout::from_size_align(size, layout.align().max(std::mem::align_of::<Header>())).map_err(|_| AllocError)?;
        let (start, base, backing) = allocate_chunk(region).ok_or(AllocError)?;
        // SAFETY: region reserves a Header-sized aligned prefix plus the caller's
        // entire region. The caller sees only the latter, never old source bytes.
        unsafe {
            start.cast::<Header>().as_ptr().write(Header { base, layout: backing });
            Ok(NonNull::slice_from_raw_parts(start.add(prefix(layout)), layout.size()))
        }
    }
    unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
        use allocator_api2::alloc::Global;
        if !self.prefixed(layout) { unsafe { Global.deallocate(ptr, layout) }; return; }
        // SAFETY: allocate stored this prefix and the caller has dropped all
        // initialized elements before relinquishing exclusive storage ownership.
        let header = unsafe { ptr.sub(prefix(layout)).cast::<Header>().as_ptr().read() };
        unsafe { deallocate_chunk(header.base.as_ptr(), header.layout) };
    }
    unsafe fn shrink(&self, ptr: NonNull<u8>, old: Layout, new: Layout) -> Result<NonNull<[u8]>, allocator_api2::alloc::AllocError> {
        use allocator_api2::alloc::Global;
        if !self.prefixed(old) && !self.prefixed(new) { return unsafe { Global.shrink(ptr, old, new) }; }
        let out = self.allocate(new)?;
        unsafe {
            std::ptr::copy_nonoverlapping(ptr.as_ptr(), out.as_ptr().cast::<u8>(), new.size());
            self.deallocate(ptr, old);
        }
        Ok(out)
    }
    unsafe fn grow(&self, ptr: NonNull<u8>, old: Layout, new: Layout) -> Result<NonNull<[u8]>, allocator_api2::alloc::AllocError> {
        use allocator_api2::alloc::Global;
        if !self.prefixed(old) && !self.prefixed(new) { return unsafe { Global.grow(ptr, old, new) }; }
        let out = self.allocate(new)?;
        unsafe {
            std::ptr::copy_nonoverlapping(ptr.as_ptr(), out.as_ptr().cast::<u8>(), old.size());
            self.deallocate(ptr, old);
        }
        Ok(out)
    }
}
