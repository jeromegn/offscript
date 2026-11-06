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
// Keeping the entire AST resident overlaps it with setup's live allocations.
// Retain the arena's hot suffix; preserve its virtual capacity for reuse.
const RESIDENT_ARENA: usize = 24 << 20;

#[derive(Default)]
struct Scratch {
    arena: Option<Allocator>,
    scopes: Option<Scoping>,
    catalog: Option<CatalogBuffers>,
    returned: Option<Instant>,
}
impl Scratch {
    fn bytes(&self) -> usize {
        self.arena.as_ref().map_or(0, arena_bytes)
            + self
                .scopes
                .as_ref()
                .map_or(0, Scoping::reusable_capacity_bytes)
            + self.catalog.as_ref().map_or(0, CatalogBuffers::bytes)
    }
    fn trim(&mut self, now: Instant) {
        // Favor the parse arena: it accounts for most preparation faults.
        if self.bytes() > LIMIT {
            self.catalog = None;
        }
        if self.bytes() > LIMIT {
            self.scopes = None;
        }
        if self.bytes() > LIMIT {
            self.arena = None;
        }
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
        debug_assert!(self.bytes() <= LIMIT);
    }
    fn expire(&mut self, now: Instant) {
        if self
            .returned
            .is_some_and(|last| now.saturating_duration_since(last) >= IDLE)
        {
            *self = Self::default();
        }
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
    states: Mutex<Vec<Weak<Mutex<Scratch>>>>,
    wake: Condvar,
}
static REGISTRY: OnceLock<Registry> = OnceLock::new();
static REAPER: Once = Once::new();
thread_local! {
    static LOCAL: RefCell<Option<Arc<Mutex<Scratch>>>> = const { RefCell::new(None) };
}
fn local() -> Arc<Mutex<Scratch>> {
    LOCAL.with(|local| {
        local
            .borrow_mut()
            .get_or_insert_with(|| {
                let state = Arc::new(Mutex::new(Scratch::default()));
                let registry = REGISTRY.get_or_init(Registry::default);
                registry.states.lock().unwrap().push(Arc::downgrade(&state));
                REAPER.call_once(|| {
                    std::thread::Builder::new()
                        .name("ferro-preparation-idle".into())
                        .spawn(reap)
                        .expect("preparation idle worker");
                });
                registry.wake.notify_one();
                state
            })
            .clone()
    })
}
fn reap() {
    let registry = REGISTRY.get().unwrap();
    let mut states = registry.states.lock().unwrap();
    loop {
        let now = Instant::now();
        let mut next = None;
        states.retain(|weak| {
            let Some(state) = weak.upgrade() else {
                return false;
            };
            let mut scratch = state.lock().unwrap();
            scratch.expire(now);
            if let Some(last) = scratch.returned {
                let remaining = IDLE.saturating_sub(now.saturating_duration_since(last));
                next = Some(next.map_or(remaining, |old: Duration| old.min(remaining)));
            }
            true
        });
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

/// Release unused preparation buffers on every registered compiler thread.
/// Active leases remain owned by their compilation and are released normally.
pub(crate) fn release() {
    if let Some(registry) = REGISTRY.get() {
        registry.states.lock().unwrap().retain(|weak| {
            let Some(state) = weak.upgrade() else {
                return false;
            };
            *state.lock().unwrap() = Scratch::default();
            true
        });
    }
}

pub(crate) struct Arena {
    value: Option<Allocator>,
    state: Arc<Mutex<Scratch>>,
}
impl Arena {
    pub fn new(source_bytes: usize) -> Self {
        let state = local();
        // Dense minified JS uses ~17 arena bytes/source byte. Bound the
        // reservation; literals/comments touch only the bytes they need.
        let capacity = if source_bytes < 128 << 10 {
            0
        } else {
            source_bytes.saturating_mul(20).min(52 << 20)
        };
        let mut value = state.lock().unwrap().arena.take().unwrap_or_default();
        if value.capacity() < capacity {
            value = Allocator::with_capacity(capacity);
        }
        Self {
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
        let mut arena = self.value.take().unwrap();
        let used = arena.used_bytes();
        arena.reset();
        if used > RESIDENT_ARENA {
            trim_arena_pages(&mut arena);
        }
        returned(&self.state, |scratch| {
            scratch.arena = Some(arena);
        });
    }
}

/// The arena is reset and owns exactly one chunk. Its data region excludes
/// both the global allocator header and oxc's footer. Only whole interior pages
/// may be discarded: no allocator metadata or live Rust values are overwritten.
#[cfg(target_os = "linux")]
fn trim_arena_pages(arena: &mut Allocator) {
    let capacity = arena.capacity();
    if capacity <= RESIDENT_ARENA {
        return;
    }
    let layout = std::alloc::Layout::from_size_align(capacity, 1).unwrap();
    let ptr = arena.alloc_layout(layout).as_ptr() as usize;
    arena.reset();
    unsafe extern "C" {
        fn getpagesize() -> i32;
    }
    static PAGE_SIZE: OnceLock<usize> = OnceLock::new();
    let page = *PAGE_SIZE.get_or_init(|| {
        // SAFETY: getpagesize has no arguments or side effects.
        unsafe { getpagesize() as usize }
    });
    if !page.is_power_of_two() {
        *arena = Allocator::default();
        return;
    }
    let start = (ptr + page - 1) & !(page - 1);
    let end = (ptr + capacity - RESIDENT_ARENA) & !(page - 1);
    if end > start {
        unsafe extern "C" {
            fn madvise(addr: *mut std::ffi::c_void, len: usize, advice: i32) -> i32;
        }
        // SAFETY: This is an unused, page-aligned interior of our allocation.
        // MADV_DONTNEED preserves the mapping and zero-fills on future use.
        let result = unsafe { madvise(start as *mut _, end - start, 4) };
        if result != 0 {
            *arena = Allocator::default();
        }
    }
}
#[cfg(not(target_os = "linux"))]
fn trim_arena_pages(arena: &mut Allocator) {
    *arena = Allocator::default();
}

pub(crate) fn scoping() -> Scoping {
    local().lock().unwrap().scopes.take().unwrap_or_default()
}
pub(crate) struct Scopes(Option<Scoping>);
impl Scopes {
    pub fn new(scopes: Scoping) -> Self {
        Self(Some(scopes))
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
        let mut scopes = self.0.take().unwrap();
        scopes.clear_for_reuse();
        returned(&local(), |scratch| {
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
    fn capacity_is_bounded_after_every_return() {
        let mut scratch = Scratch::default();
        scratch.arena = Some(Allocator::with_capacity(40 << 20));
        let mut scopes = Scoping::default();
        scopes.reserve(0, 2_000_000, 0);
        scopes.clear_for_reuse();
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
        scratch.expire(now + IDLE - Duration::from_nanos(1));
        assert!(scratch.bytes() > 0);
        scratch.expire(now + IDLE);
        assert_eq!(scratch.bytes(), 0);
    }

    #[test]
    fn arena_reuses_storage_without_retaining_values() {
        let _serial = POOL_TESTS.lock().unwrap();
        std::thread::spawn(|| {
            let address = {
                let arena = Arena::new(0);
                arena.alloc(42u64) as *mut u64 as usize
            };
            let arena = Arena::new(0);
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
            drop(Arena::new(0));
            let state = local();
            // Force a real allocation even though this test does not parse.
            {
                let arena = Arena::new(0);
                arena.alloc(42u64);
            }
            assert!(state.lock().unwrap().bytes() > 0);
            state
        })
        .join()
        .unwrap();
        std::thread::sleep(IDLE + Duration::from_secs(1));
        assert_eq!(state.lock().unwrap().bytes(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn decommitting_pages_preserves_arena_metadata_and_reuse() {
        let mut arena = Allocator::with_capacity(32 << 20);
        let capacity = arena.capacity();
        let layout = std::alloc::Layout::from_size_align(capacity, 1).unwrap();
        let ptr = arena.alloc_layout(layout);
        // SAFETY: ptr is writable for the entire requested layout.
        unsafe {
            ptr.as_ptr().write_bytes(0x55, capacity);
        }
        arena.reset();
        trim_arena_pages(&mut arena);
        assert_eq!(arena.used_bytes(), 0);
        assert_eq!(arena.capacity(), capacity);
        let ptr = arena.alloc_layout(layout);
        // SAFETY: Reallocation after the trim owns the same valid data region.
        unsafe {
            ptr.as_ptr().write_bytes(0xaa, capacity);
        }
        arena.reset();
        assert_eq!(*arena.alloc(7u64), 7);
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
                let arena = Arena::new(source.len());
                let parsed =
                    oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script()).parse();
                let result = crate::early_errors::semantics(Default::default())
                    .with_reusable_scoping(scoping())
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
            assert!(state.lock().unwrap().bytes() > 0);
            release();
            assert_eq!(state.lock().unwrap().bytes(), 0);
        })
        .join()
        .unwrap();
    }
}
