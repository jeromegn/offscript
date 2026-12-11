//! Per-compiler-thread, source-free preparation scratch. No AST leaves a lease.
use oxc_allocator::Allocator;
use oxc_semantic::Scoping;
use std::{
    cell::RefCell,
    ops::{Deref, DerefMut},
    sync::{Arc, Condvar, Mutex, Once, OnceLock, Weak},
    time::{Duration, Instant},
};

const LIMIT: usize = 64 << 20;
const IDLE: Duration = Duration::from_secs(2);
// Larger ASTs crowd out semantic/catalog buffers and overlap setup's live
// allocations. A ~24 MiB parse keeps a partly touched 16 MiB chunk through
// setup after reset; the saved AST can otherwise increase the script peak.
// Prefer reusable semantic/catalog storage once parse working sets exceed 16 MiB.
const RESIDENT_ARENA: usize = 16 << 20;

#[derive(Default)]
struct Scratch {
    arena: Option<Allocator>,
    scopes: Option<Scoping>,
    catalog: Option<CatalogBuffers>,
    buffers: Arc<Mutex<offscript_preparation_buffer::Pool>>,
    returned: Option<Instant>,
}
impl Scratch {
    fn bytes(&self) -> usize {
        self.typed_bytes() + self.buffers.lock().unwrap().bytes()
    }
    fn typed_bytes(&self) -> usize {
        self.arena.as_ref().map_or(0, arena_bytes)
            + self
                .scopes
                .as_ref()
                .map_or(0, Scoping::reusable_capacity_bytes)
            + self.catalog.as_ref().map_or(0, CatalogBuffers::bytes)
    }
    fn trim(&mut self, now: Instant) {
        let mut retained = self.typed_bytes();
        self.buffers.lock().unwrap().set_limit(LIMIT.saturating_sub(retained));
        // Favor the parse arena and flat tables. The raw reserve has already
        // yielded its budget, so ordinary checks need no further pool locks.
        if retained > LIMIT {
            if let Some(scopes) = &mut self.scopes {
                scopes.release_reusable_arena();
                retained = self.typed_bytes();
            }
        }
        if retained > LIMIT {
            self.catalog = None;
            retained = self.typed_bytes();
        }
        if retained > LIMIT {
            self.scopes = None;
            retained = self.typed_bytes();
        }
        if retained > LIMIT {
            self.arena = None;
            retained = self.typed_bytes();
        }
        self.buffers.lock().unwrap().set_limit(LIMIT.saturating_sub(retained));
        self.returned = Some(now);
        crate::timings::size(
            "pooled parse arena",
            self.arena.as_ref().map_or(0, arena_bytes),
        );
        crate::timings::size(
            "pooled semantic tables",
            self.scopes
                .as_ref()
                .map_or(0, Scoping::reusable_capacity_bytes),
        );
        crate::timings::size(
            "pooled catalog buffers",
            self.catalog.as_ref().map_or(0, CatalogBuffers::bytes),
        );
        if crate::timings::enabled() {
            crate::timings::size("pooled phase buffers", self.buffers.lock().unwrap().bytes());
        }
        debug_assert!(self.bytes() <= LIMIT);
    }
    fn expire(&mut self, now: Instant) -> bool {
        if self
            .returned
            .is_some_and(|last| now.saturating_duration_since(last) >= IDLE)
        {
            *self = Self::default();
            return true;
        }
        false
    }
}
fn arena_bytes(arena: &Allocator) -> usize {
    // reset() keeps one chunk. Include room for its footer/allocation overhead.
    if arena.capacity() == 0 {
        0
    } else {
        arena.capacity() + 4096
    }
}

#[derive(Default)]
struct Registry {
    states: Mutex<Registered>,
    wake: Condvar,
}
#[derive(Default)]
struct Registered {
    scratch: Vec<Weak<Mutex<Scratch>>>,
    // One coalesced deadline, never one queued job per departed realm.
    reclaim: Option<Instant>,
}

static REGISTRY: OnceLock<Registry> = OnceLock::new();
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
static REAPER: Once = Once::new();
thread_local! {
    static LOCAL: RefCell<Option<Arc<Mutex<Scratch>>>> = const { RefCell::new(None) };
}
fn local() -> Arc<Mutex<Scratch>> {
    let state = LOCAL.with(|local| {
        local
            .borrow_mut()
            .get_or_insert_with(|| {
                let state = Arc::new(Mutex::new(Scratch::default()));
                let registry = REGISTRY.get_or_init(Registry::default);
                registry.states.lock().unwrap().scratch.push(Arc::downgrade(&state));
                // `wasm32` (the self-hosted unikernel compiler) has no threads:
                // its pools stay bounded by their own limits.
                #[cfg(not(target_arch = "wasm32"))]
                REAPER.call_once(|| {
                    std::thread::Builder::new()
                        .name("offscript-preparation-idle".into())
                        .spawn(reap)
                        .expect("preparation idle worker");
                });
                registry.wake.notify_one();
                state
            })
            .clone()
    });
    attach_buffers(&state.lock().unwrap().buffers);
    state
}
/// Route Oxc arena chunks through the preparation buffer pool, then make
/// `pool` this thread's pool. Registration is process-wide and idempotent
/// (one atomic load after the first call); chunks only pool while a pool is
/// attached and enabled, so arenas created earlier keep native layouts.
pub(crate) fn attach_buffers(pool: &Arc<Mutex<offscript_preparation_buffer::Pool>>) {
    oxc_allocator::set_chunk_hooks(
        offscript_preparation_buffer::allocate_chunk,
        offscript_preparation_buffer::deallocate_chunk,
    );
    offscript_preparation_buffer::attach(pool);
}
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn reap() {
    let registry = REGISTRY.get().unwrap();
    let mut states = registry.states.lock().unwrap();
    loop {
        let now = Instant::now();
        let mut next = None;
        let mut expired = false;
        let mut last_activity = states.reclaim;
        states.scratch.retain(|weak| {
            let Some(state) = weak.upgrade() else {
                expired = true;
                return false;
            };
            let mut scratch = state.lock().unwrap();
            expired |= scratch.expire(now);
            if let Some(last) = scratch.returned {
                last_activity = Some(last_activity.map_or(last, |old| old.max(last)));
                let remaining = IDLE.saturating_sub(now.saturating_duration_since(last));
                next = Some(next.map_or(remaining, |old: Duration| old.min(remaining)));
            }
            true
        });
        if states.reclaim.is_some() {
            let last = last_activity.unwrap();
            let remaining = IDLE.saturating_sub(now.saturating_duration_since(last));
            if remaining.is_zero() {
                states.reclaim = None;
                expired = true;
            } else {
                states.reclaim = Some(last);
                next = Some(next.map_or(remaining, |old: Duration| old.min(remaining)));
            }
        }
        if expired {
            // Dropping pooled buffers alone can leave their pages resident in
            // glibc arenas. Trim once per idle batch, outside registry/scratch
            // locks, so active compilers can return and acquire leases.
            drop(states);
            crate::native_allocator::release_system_unused_memory();
            states = registry.states.lock().unwrap();
            continue;
        }
        states = if let Some(timeout) = next {
            registry.wake.wait_timeout(states, timeout).unwrap().0
        } else {
            registry.wake.wait(states).unwrap()
        };
    }
}
fn returned(state: &Mutex<Scratch>, put: impl FnOnce(&mut Scratch)) {
    let wake = {
        let mut scratch = state.lock().unwrap();
        let unscheduled = scratch.returned.is_none();
        put(&mut scratch);
        scratch.trim(Instant::now());
        unscheduled && scratch.bytes() != 0
    };
    // An existing deadline will observe the updated return time when it wakes.
    // Synchronize only a new idle deadline with Condvar::wait.
    if wake {
        let registry = REGISTRY.get().unwrap();
        let _states = registry.states.lock().unwrap();
        registry.wake.notify_one();
    }
}

/// A realm can die after its preparation pools have already expired. Arrange
/// another allocator trim at idle, after Store teardown has freed its metadata.
/// Keep engine and entry-template roots intact and reuse the existing worker.
pub(crate) fn realm_dropped() {
    if let Some(registry) = REGISTRY.get() {
        let mut states = registry.states.lock().unwrap();
        states.reclaim = Some(Instant::now());
        registry.wake.notify_one();
    }
}

/// Release unused preparation buffers on every registered compiler thread.
/// Active leases remain owned by their compilation and are released normally.
pub(crate) fn release() {
    if let Some(registry) = REGISTRY.get() {
        let mut states = registry.states.lock().unwrap();
        states.reclaim = None;
        states.scratch.retain(|weak| {
            let Some(state) = weak.upgrade() else {
                return false;
            };
            *state.lock().unwrap() = Scratch::default();
            true
        });
    }
    crate::native_allocator::release_system_unused_memory();
}

pub(crate) struct Arena {
    pause: Option<offscript_preparation_buffer::CachePause>,
    value: Option<Allocator>,
    state: Arc<Mutex<Scratch>>,
}
impl Arena {
    pub fn new() -> Self {
        let state = local();
        let pause = Some(offscript_preparation_buffer::pause_returns());
        // Grow compactly on a cold parse. A large speculative first chunk
        // prevented the system allocator from reusing later phase buffers.
        let value = state.lock().unwrap().arena.take().unwrap_or_default();
        Self {
            pause,
            value: Some(value),
            state,
        }
    }
}
impl Deref for Arena {
    type Target = Allocator;
    fn deref(&self) -> &Allocator {
        self.value.as_ref().unwrap()
    }
}
impl Drop for Arena {
    fn drop(&mut self) {
        // The AST is dead. Its released chunks can now supply setup buffers.
        drop(self.pause.take());
        let mut arena = self.value.take().unwrap();
        let used = arena.used_bytes();
        if used > RESIDENT_ARENA {
            // Lend dead chunks to later phases without retaining an AST.
            drop(arena);
            returned(&self.state, |_| {});
            offscript_preparation_buffer::finished_large_parse();
            return;
        }
        arena.reset();
        returned(&self.state, |scratch| {
            scratch.arena = Some(arena);
        });
    }
}

pub(crate) fn scoping(source_bytes: usize) -> Scoping {
    let mut scopes = local().lock().unwrap().scopes.take().unwrap_or_default();
    // Size the semantic arena before it is filled, so the first warm repeat
    // reuses touched pages rather than an empty replacement allocation.
    if source_bytes >= 128 << 10 {
        scopes.reserve_reusable_arena(source_bytes.saturating_mul(2).min(6 << 20));
    }
    scopes
}

pub(crate) struct Scopes(Option<Scoping>);
impl Scopes {
    pub fn new(scopes: Scoping) -> Self {
        Self(Some(scopes))
    }
    /// Transfer ownership without returning these buffers to the idle pool.
    pub fn into_inner(mut self) -> Scoping {
        self.0.take().unwrap()
    }
}
impl Deref for Scopes {
    type Target = Scoping;
    fn deref(&self) -> &Scoping {
        self.0.as_ref().unwrap()
    }
}
impl Drop for Scopes {
    fn drop(&mut self) {
        let Some(mut scopes) = self.0.take() else { return; };
        let state = local();
        let budget = {
            let scratch = state.lock().unwrap();
            LIMIT.saturating_sub(scratch.typed_bytes())
        };
        scopes.clear_for_reuse(budget);
        returned(&state, |scratch| {
            scratch.scopes = Some(scopes);
        });
    }
}

use crate::function_catalog::{Capture, Kind};
use foldhash::HashMap;
#[derive(Default)]
pub(crate) struct CatalogBuffers {
    pub methods: HashMap<u32, (Kind, u32)>,
    pub references: Vec<(u32, Capture)>,
    pub captures: Vec<(u32, Capture)>,
    pub cursors: Vec<u32>,
    pub positions: Vec<(u32, u32, bool)>,
}
impl CatalogBuffers {
    /// A streaming preparation owns one lease, rather than returning it to the
    /// worker pool after every statement. Retire oversized local capacity now.
    pub(crate) fn clear_streamed(&mut self) {
        self.clear();
        if self.bytes() > 2 << 20 { *self = Self::default(); }
    }

    fn clear(&mut self) {
        self.methods.clear();
        self.references.clear();
        self.captures.clear();
        self.cursors.clear();
        self.positions.clear();
    }
    fn bytes(&self) -> usize {
        // Conservative bucket/control-byte bound for std HashMap's capacity.
        let map = if self.methods.capacity() == 0 {
            0
        } else {
            self.methods.capacity().next_power_of_two()
                * (std::mem::size_of::<(u32, (Kind, u32))>() + 1)
                + 64
        };
        map + (self.references.capacity() + self.captures.capacity())
            * std::mem::size_of::<(u32, Capture)>()
            + self.cursors.capacity() * std::mem::size_of::<u32>()
            + self.positions.capacity() * std::mem::size_of::<(u32, u32, bool)>()
    }
}
pub(crate) struct Catalog {
    value: Option<CatalogBuffers>,
    state: Arc<Mutex<Scratch>>,
}
impl Catalog {
    pub fn new() -> Self {
        let state = local();
        let value = state.lock().unwrap().catalog.take().unwrap_or_default();
        Self {
            value: Some(value),
            state,
        }
    }
}
impl Deref for Catalog {
    type Target = CatalogBuffers;
    fn deref(&self) -> &CatalogBuffers {
        self.value.as_ref().unwrap()
    }
}
impl DerefMut for Catalog {
    fn deref_mut(&mut self) -> &mut CatalogBuffers {
        self.value.as_mut().unwrap()
    }
}
impl Drop for Catalog {
    fn drop(&mut self) {
        let mut buffers = self.value.take().unwrap();
        buffers.clear();
        returned(&self.state, |scratch| {
            scratch.catalog = Some(buffers);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    static POOL_TESTS: Mutex<()> = Mutex::new(());

    #[test]
    fn chunks_lend_pages_to_bytes_and_preserve_alignment() {
        std::thread::spawn(|| {
            use offscript_preparation_buffer as buffers;
            let pool = Arc::new(Mutex::new(buffers::Pool::default()));
            super::attach_buffers(&pool);
            for align in [1, 16, 4096, 262144] {
                let layout = std::alloc::Layout::from_size_align(256 << 10, align).unwrap();
                let (start, base, backing) = buffers::allocate_chunk(layout).unwrap();
                assert_eq!(start.as_ptr().addr() % align, 0);
                // Touch every byte; the prefix and trailing alignment slack
                // remain uninitialized and must never be read on byte reuse.
                unsafe { start.as_ptr().write_bytes(0xa5, layout.size()); }
                let address = base.as_ptr();
                unsafe { buffers::deallocate_chunk(base.as_ptr(), backing); }
                if align > 16 {
                    assert_eq!(backing, layout);
                    continue;
                }
                assert!(pool.lock().unwrap().bytes() >= layout.size());
                let mut bytes = buffers::take(backing.size());
                assert!(bytes.is_empty());
                assert_eq!(bytes.as_mut_ptr(), address);
                bytes.resize(layout.size(), 0);
                assert!(bytes.iter().all(|&byte| byte == 0));
                buffers::recycle(bytes);
                pool.lock().unwrap().set_limit(64 << 20);
            }
            pool.lock().unwrap().set_limit(0);
            assert_eq!(pool.lock().unwrap().bytes(), 0);
        }).join().unwrap();
    }

    #[test]
    fn early_packed_placement_borrows_dead_pages_and_clears_padding() {
        std::thread::spawn(|| {
            use offscript_preparation_buffer as buffers;
            for compact in [false, true] {
                let pool = Arc::new(Mutex::new(buffers::Pool::default()));
                super::attach_buffers(&pool);
                // Fill the returned backing so a missed zero-fill is visible.
                let mut backing = vec![0xa5; 512 << 10];
                let address = backing.as_mut_ptr();
                buffers::recycle(backing);
                let mut module = tarnik_ast::WatModule::new();
                let base = module.data_offset;
                if compact { module.stage_compact_packed_data(); }
                else { module.stage_packed_data(); }
                let (name, _) = module.add_data(vec![1, 2, 3]);
                let raw = module.add_raw_data(vec![7; (128 << 10) + 1]);
                module.reserve_packed_placement(128 << 10);
                let (_, bytes) = module.packed_data().unwrap();
                assert_eq!(bytes.as_ptr(), address.cast_const());
                assert_eq!(pool.lock().unwrap().bytes(), 0);
                assert_eq!(&bytes[name - base..name - base + 4], &[1, 2, 3, 0]);
                assert!(bytes[raw - base..raw - base + (128 << 10) + 1].iter().all(|&b| b == 7));
                assert!(bytes[raw - base + (128 << 10) + 1..].iter().all(|&b| b == 0));
                // Late placement must also initialize recycled storage before
                // invoking a writer and keep canonical names at their addresses.
                let tail = module.add_raw_data_with(9, |bytes| {
                    assert_eq!(bytes, &[0; 9]);
                    bytes[8] = 42;
                });
                assert_eq!(module.add_data(vec![1, 2, 3]), (name, 3));
                let (bytes, names) = module.take_packed_data();
                assert_eq!(names, vec![(name, vec![1, 2, 3])]);
                assert_eq!(bytes[tail - base + 8], 42);
                assert_eq!(&bytes[tail - base + 9..], &[0; 3]);
                assert_eq!(bytes.capacity(), bytes.len());
            }
        }).join().unwrap();
    }

    #[test]
    fn payload_sized_chunks_coexist_with_smaller_table_reserves() {
        std::thread::spawn(|| {
            use offscript_preparation_buffer as buffers;
            let pool = Arc::new(Mutex::new(buffers::Pool::default()));
            super::attach_buffers(&pool);
            buffers::recycle(vec![1; 1 << 20]);
            let mut large = vec![2; (8 << 20) - 1];
            let address = large.as_mut_ptr();
            buffers::recycle(large);
            assert_eq!(pool.lock().unwrap().bytes(), (9 << 20) - 1);
            // A smaller late return cannot displace the payload-sized chunk.
            buffers::recycle(vec![3; 2 << 20]);
            let mut payload = buffers::take_packed(5 << 20);
            assert_eq!(payload.as_mut_ptr(), address);
            assert!(payload.is_empty());
            assert_eq!(pool.lock().unwrap().bytes(), 0);
        }).join().unwrap();
    }

    #[test]
    fn oversized_misses_release_an_unusable_reserve() {
        std::thread::spawn(|| {
            use offscript_preparation_buffer as buffers;
            let pool = Arc::new(Mutex::new(buffers::Pool::default()));
            super::attach_buffers(&pool);
            buffers::recycle(vec![1; 4 << 20]);
            let fresh = buffers::take(9 << 20);
            assert!(fresh.is_empty());
            assert_eq!(pool.lock().unwrap().bytes(), 0);
        }).join().unwrap();
    }

    #[test]
    fn live_ast_can_borrow_without_accumulating_dead_scratch() {
        std::thread::spawn(|| {
            use offscript_preparation_buffer as buffers;
            let pool = Arc::new(Mutex::new(buffers::Pool::default()));
            super::attach_buffers(&pool);
            let mut existing = vec![1; 512 << 10];
            let address = existing.as_mut_ptr();
            buffers::recycle(existing);
            let outer = buffers::pause_returns();
            let inner = buffers::pause_returns();
            let mut borrowed = buffers::take(512 << 10);
            assert_eq!(borrowed.as_mut_ptr(), address);
            buffers::recycle(borrowed);
            assert_eq!(pool.lock().unwrap().bytes(), 0);
            drop(inner);
            buffers::recycle(vec![2; 512 << 10]);
            assert_eq!(pool.lock().unwrap().bytes(), 0);
            drop(outer);
            buffers::recycle(vec![3; 512 << 10]);
            assert_eq!(pool.lock().unwrap().bytes(), 512 << 10);
        }).join().unwrap();
    }

    #[test]
    fn warm_preparations_keep_the_native_allocation_layout() {
        std::thread::spawn(|| {
            use offscript_preparation_buffer as buffers;
            let pool = Arc::new(Mutex::new(buffers::Pool::default()));
            super::attach_buffers(&pool);
            let layout = std::alloc::Layout::from_size_align(256 << 10, 16).unwrap();
            let (_, base, backing) = buffers::allocate_chunk(layout).unwrap();
            assert_eq!(backing.align(), 1);
            unsafe { buffers::deallocate_chunk(base.as_ptr(), backing); }
            buffers::finished_large_parse();
            // Setup still consumes the dead cold parse's storage.
            let setup = buffers::take(backing.size());
            buffers::recycle(setup);
            let _warm = buffers::pause_returns();
            assert_eq!(pool.lock().unwrap().bytes(), 0);
            let (start, base, backing) = buffers::allocate_chunk(layout).unwrap();
            assert_eq!(backing, layout);
            assert_eq!(start, base);
            unsafe { buffers::deallocate_chunk(base.as_ptr(), backing); }
            assert_eq!(pool.lock().unwrap().bytes(), 0);
        }).join().unwrap();
    }

    #[test]
    fn packing_misses_release_chunks_that_cannot_supply_the_payload() {
        std::thread::spawn(|| {
            use offscript_preparation_buffer as buffers;
            let pool = Arc::new(Mutex::new(buffers::Pool::default()));
            super::attach_buffers(&pool);
            buffers::recycle(vec![1; 4 << 20]);
            let payload = buffers::take_packed(512 << 10);
            assert!(payload.is_empty());
            assert_eq!(payload.capacity(), 512 << 10);
            assert_eq!(pool.lock().unwrap().bytes(), 0);
        }).join().unwrap();
    }

    #[test]
    fn shared_budget_and_idle_release_include_dead_chunks() {
        let mut scratch = Scratch::default();
        scratch.buffers.lock().unwrap().set_limit(LIMIT);
        attach_buffers(&scratch.buffers);
        offscript_preparation_buffer::recycle(vec![7; 4 << 20]);
        assert_eq!(scratch.bytes(), 4 << 20);
        let now = Instant::now();
        scratch.trim(now);
        scratch.expire(now + IDLE);
        assert_eq!(scratch.bytes(), 0);
        attach_buffers(&scratch.buffers);
        offscript_preparation_buffer::recycle(vec![7; 4 << 20]);
        scratch.arena = Some(Allocator::with_capacity(LIMIT - (2 << 20)));
        scratch.trim(now);
        assert!(scratch.bytes() <= LIMIT);
        assert_eq!(scratch.buffers.lock().unwrap().bytes(), 0);
    }

    #[test]
    fn capacity_is_bounded_after_every_return() {
        let mut scratch = Scratch::default();
        scratch.arena = Some(Allocator::with_capacity(40 << 20));
        let mut scopes = Scoping::default();
        scopes.reserve(0, 2_000_000, 0);
        scopes.clear_for_reuse(LIMIT);
        scratch.scopes = Some(scopes);
        assert!(scratch.bytes() > LIMIT);
        scratch.trim(Instant::now());
        assert!(scratch.bytes() <= LIMIT);
        assert!(scratch.arena.is_some());
        assert!(scratch.scopes.is_none());
        scratch.arena = Some(Allocator::with_capacity(LIMIT + 1));
        scratch.trim(Instant::now());
        assert_eq!(scratch.bytes(), 0);
    }

    #[test]
    fn idle_expiration_drops_all_capacity() {
        let now = Instant::now();
        let mut scratch = Scratch {
            arena: Some(Allocator::with_capacity(1 << 20)),
            ..Default::default()
        };
        scratch.trim(now);
        assert!(!scratch.expire(now + IDLE - Duration::from_nanos(1)));
        assert!(scratch.bytes() > 0);
        assert!(scratch.expire(now + IDLE));
        assert_eq!(scratch.bytes(), 0);
        assert!(!scratch.expire(now + IDLE + IDLE));
    }

    #[test]
    fn arena_reuses_storage_without_retaining_values() {
        let _serial = POOL_TESTS.lock().unwrap();
        std::thread::spawn(|| {
            let _registered = local();
            // Isolate this reuse check from concurrent hosts explicitly
            // releasing registered pools in the full library suite.
            let state = Arc::new(Mutex::new(Scratch::default()));
            let address = {
                let arena = Arena {
                    pause: None,
                    value: Some(Allocator::default()),
                    state: state.clone(),
                };
                arena.alloc(42u64) as *mut u64 as usize
            };
            let value = state.lock().unwrap().arena.take();
            let arena = Arena { pause: None, value, state };
            assert_eq!(arena.used_bytes(), 0);
            assert_eq!(arena.alloc(7u64) as *mut u64 as usize, address);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn background_reaper_releases_an_idle_worker() {
        let _serial = POOL_TESTS.lock().unwrap();
        let state = std::thread::spawn(|| {
            drop(Arena::new());
            let state = local();
            // Force a real allocation even though this test does not parse.
            {
                let arena = Arena::new();
                arena.alloc(42u64);
            }
            // A concurrent host release is also permitted to empty this pool.
            state
        })
        .join()
        .unwrap();
        std::thread::sleep(IDLE + Duration::from_secs(1));
        assert_eq!(state.lock().unwrap().bytes(), 0);
    }

    #[test]
    fn oversized_parse_working_sets_are_released() {
        let _registered = local();
        let state = Arc::new(Mutex::new(Scratch::default()));
        {
            let arena = Arena {
                pause: None,
                value: Some(Allocator::with_capacity(20 << 20)),
                state: state.clone(),
            };
            let layout = std::alloc::Layout::from_size_align(20 << 20, 1).unwrap();
            arena.alloc_layout(layout);
        }
        assert!(state.lock().unwrap().arena.is_none());
    }

    #[test]
    fn semantic_binding_headers_retain_their_allocation() {
        let mut scopes = Scoping::default();
        scopes.reserve(0, 0, 10_000);
        let capacity = scopes.reusable_capacity_bytes();
        scopes.clear_for_reuse(LIMIT);
        assert_eq!(scopes.reusable_capacity_bytes(), capacity);
    }

    #[test]
    fn repeated_semantic_builds_do_not_grow_retained_capacity() {
        let mut source = String::new();
        for i in 0..8000 {
            source.push_str(&format!("let value{i} = {i};\n"));
        }
        let mut scopes = Scoping::default();
        let mut first = 0;
        for pass in 0..4 {
            let arena = Allocator::default();
            let parsed =
                oxc_parser::Parser::new(&arena, &source, oxc_span::SourceType::script()).parse();
            let checked = crate::early_errors::semantics(Default::default())
                .with_reusable_scoping(scopes)
                .with_stats(crate::early_errors::capacity_stats(&source, &arena, parsed.semantic_identifiers))
                .build(&parsed.program);
            assert!(checked.diagnostics.is_empty());
            scopes = checked.semantic.into_scoping();
            scopes.clear_for_reuse(LIMIT);
            let capacity = scopes.reusable_capacity_bytes();
            if pass == 0 {
                first = capacity;
            } else {
                assert!(
                    capacity <= first + 4096,
                    "semantic capacity grew: {first} -> {capacity}"
                );
            }
        }
    }

    #[test]
    fn semantic_reuse_preserves_early_errors_and_captures() {
        let _serial = POOL_TESTS.lock().unwrap();
        std::thread::spawn(|| {
            for source in [
                "function outer(x) { return () => x; }",
                "let x; let x;",
                "let other = 1; other++;",
            ] {
                let arena = Arena::new();
                let parsed =
                    oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script()).parse();
                let result = crate::early_errors::semantics(Default::default())
                    .with_reusable_scoping(scoping(source.len()))
                    .build(&parsed.program);
                if source == "let x; let x;" {
                    assert!(!result.diagnostics.is_empty());
                } else {
                    assert!(result.diagnostics.is_empty());
                }
                let scopes = Scopes::new(result.semantic.into_scoping());
                if source.starts_with("function") {
                    assert_eq!(scopes.symbols_len(), 2);
                }
                if source.starts_with("let other") {
                    assert_eq!(scopes.symbols_len(), 1);
                    assert_eq!(scopes.symbol_names().collect::<Vec<_>>(), ["other"]);
                }
            }
            let state = local();
            release();
            assert_eq!(state.lock().unwrap().bytes(), 0);
        })
        .join()
        .unwrap();
    }
}

#[cfg(test)]
mod table_tests {
    use super::*;
    use offscript_preparation_buffer::{Pool, recycle, take, table};
    use super::attach_buffers as attach;
    #[test]
    fn typed_tables_borrow_byte_pages_and_return_the_true_layout() {
        std::thread::spawn(|| {
            let pool = Arc::new(Mutex::new(Pool::default()));
            attach(&pool);
            let mut bytes = vec![0xa5; 512 << 10];
            let base = bytes.as_mut_ptr().addr();
            recycle(bytes);
            let mut words = table::<u64>();
            words.reserve_exact(40_000);
            assert!(words.is_empty());
            assert!(words.as_ptr().addr() >= base && words.as_ptr().addr() < base + 64);
            assert_eq!(words.as_ptr().addr() % 8, 0);
            words.extend(0..40_000);
            assert_eq!(words.iter().copied().sum::<u64>(), 799_980_000);
            drop(words);
            assert_eq!(pool.lock().unwrap().bytes(), 512 << 10);
            let bytes = take(512 << 10);
            assert!(bytes.is_empty());
            assert_eq!(bytes.as_ptr().addr(), base);
        }).join().unwrap();
    }
    #[test]
    fn typed_growth_shrink_clone_and_cross_thread_drop_preserve_values() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        #[derive(Clone)]
        struct Count(Arc<AtomicUsize>, u64);
        impl Drop for Count { fn drop(&mut self) { self.0.fetch_add(1, Ordering::Relaxed); } }
        std::thread::spawn(|| {
            let pool = Arc::new(Mutex::new(Pool::default()));
            attach(&pool);
            recycle(vec![0xa5; 1 << 20]);
            let drops = Arc::new(AtomicUsize::new(0));
            let mut values = table();
            for i in 0..40_000 { values.push(Count(drops.clone(), i)); }
            assert_eq!(values.iter().map(|v| v.1).sum::<u64>(), 799_980_000);
            let clone = values.clone();
            values.truncate(10);
            values.shrink_to_fit();
            assert_eq!(values.iter().map(|v| v.1).sum::<u64>(), 45);
            pool.lock().unwrap().set_limit(0);
            drop(values);
            std::thread::spawn(move || drop(clone)).join().unwrap();
            assert_eq!(drops.load(Ordering::Relaxed), 80_000);
        }).join().unwrap();
    }
    #[test]
    fn highly_aligned_tables_keep_the_native_path() {
        #[repr(align(4096))]
        #[derive(Clone)]
        struct Aligned(u8);
        let mut values = table();
        values.resize(64, Aligned(17));
        assert_eq!(values.as_ptr().addr() % 4096, 0);
        assert!(values.iter().all(|v| v.0 == 17));
        values.truncate(1);
        values.shrink_to_fit();
        assert_eq!(values[0].0, 17);
    }
}

#[cfg(test)]
mod native_table_tests {
    #[test]
    fn native_tables_leave_the_pool_and_allocation_layout_alone() {
        std::thread::spawn(|| {
            use offscript_preparation_buffer as buffers;
            let pool = std::sync::Arc::new(std::sync::Mutex::new(buffers::Pool::default()));
            super::attach_buffers(&pool);
            buffers::recycle(vec![0xa5; 1 << 20]);
            let mut values = buffers::Table::native();
            values.reserve_exact(40_000);
            values.extend(0_u64..40_000);
            assert_eq!(values.iter().copied().sum::<u64>(), 799_980_000);
            assert_eq!(pool.lock().unwrap().bytes(), 1 << 20);
            values.truncate(10);
            values.shrink_to_fit();
            std::thread::spawn(move || drop(values)).join().unwrap();
            assert_eq!(pool.lock().unwrap().bytes(), 1 << 20);
        }).join().unwrap();
    }
}
