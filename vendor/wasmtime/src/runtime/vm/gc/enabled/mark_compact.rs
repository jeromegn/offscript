//! The mark-compact collector (Ferroscript).
//!
//! The heap is one space. Objects are bump-allocated from `ALIGN` up to the
//! heap's capacity, exactly as in the copying collector's active semi-space:
//! the object layout (`wasmtime_environ::copying`), the JIT-visible allocation
//! state (`VMCopyingHeapData`) and therefore the compiled code are the copying
//! collector's. There is no reserve semi-space, so the whole capacity holds
//! objects.
//!
//! A collection:
//!
//! 1. marks every object reachable from the roots in a side bitmap that has
//!    one bit per `ALIGN`-byte granule of the heap, setting the bits of every
//!    granule of a live object (a depth-first trace with an explicit stack;
//!    objects without references are never pushed);
//! 2. computes, for each 64-granule block of the bitmap, the address its first
//!    live granule moves to (a prefix sum of the blocks' population counts).
//!    An object's new address is then its block's entry plus the live
//!    granules before it in its block: one load and a population count,
//!    without reading the heap;
//! 3. updates the roots and the list of live `externref`s, and frees the host
//!    data of the dead ones;
//! 4. walks the live objects in address order, updates each one's references
//!    in place and slides it down to its new address. New addresses never
//!    exceed old ones, so an object is moved only after every object below it,
//!    and the objects above it are still intact.
//!
//! Afterwards the live objects are contiguous from `ALIGN`, in allocation
//! order, and allocation continues after them. Collection costs a trace of the
//! live set plus a sequential pass that updates and moves it; the side tables
//! are 1/64 (bitmap) and 1/128 (block table) of the allocated bytes, kept
//! between collections.
//!
//! Like the copying collector, this one needs no read or write barriers, but
//! it moves objects, so compiled code keeps stack maps. The heap's contents
//! are untrusted: every heap access is bounds-checked, and sizes, offsets and
//! references read from the heap are validated before use.

use super::VMArrayRef;
use super::copying::{
    EXTERNREF_FORWARDING_SLOTS, OBJECT_SIZE_OFFSET, TYPE_INDEX_OFFSET, VMCopyingExternRef,
    VMCopyingHeapDataCell, copying_ref, externref_to_copying,
};
use super::trace_infos::TraceInfos;
use crate::runtime::vm::{
    ExternRefHostDataId, GarbageCollection, GcHeap, GcProgress, GcRootsIter, GcRuntime,
    GcStoreTraceState, TraceInfo, VMExternRef, VMGcHeader, VMGcRef, VMMemoryDefinition,
};
use crate::{Engine, bail_bug, prelude::*};
use core::{alloc::Layout, any::Any, mem, num::NonZeroU32, ptr::NonNull, sync::atomic::AtomicUsize};
use wasmtime_environ::copying::{
    ALIGN, ARRAY_LENGTH_OFFSET, CopyingTypeLayouts, HEADER_SIZE, InlineTraceInfo, MIN_OBJECT_SIZE,
};
use wasmtime_environ::{
    GcArrayLayout, GcStructLayout, GcTypeLayouts, POISON, VMGcKind, VMSharedTypeIndex, gc_assert,
};

#[expect(clippy::cast_possible_truncation, reason = "known to not overflow")]
const GC_REF_ARRAY_ELEMS_OFFSET: u32 = ARRAY_LENGTH_OFFSET + (mem::size_of::<u32>() as u32);

/// log2 of the granule, the unit of the mark bitmap: every object starts and
/// ends on an `ALIGN` boundary.
const GRANULE_SHIFT: u32 = ALIGN.trailing_zeros();

/// Granules per bitmap word, and so per block of the forwarding table.
const BLOCK_GRANULES: usize = 64;

/// log2 of the bytes one bitmap word covers.
const BLOCK_SHIFT: u32 = GRANULE_SHIFT + BLOCK_GRANULES.trailing_zeros();

const _: () = {
    assert!(ALIGN.is_power_of_two());
    assert!(MIN_OBJECT_SIZE >= ALIGN);
};

/// Objects marked or moved per collection increment.
const OBJECTS_PER_INCREMENT: usize = 16_384;

/// Mark stacks longer than this many entries are released after a
/// collection rather than kept for the next one.
const RETAINED_MARK_STACK_ENTRIES: usize = 64 * 1024;

/// The mark-compact collector.
#[derive(Default)]
pub struct MarkCompactCollector {
    layouts: CopyingTypeLayouts,
}

unsafe impl GcRuntime for MarkCompactCollector {
    fn layouts(&self) -> &dyn GcTypeLayouts {
        &self.layouts
    }

    fn new_gc_heap(&self, _engine: &Engine) -> Result<Box<dyn GcHeap>> {
        Ok(Box::new(MarkCompactHeap::new()) as _)
    }
}

/// Round a raw GC-heap byte length down to a usable capacity.
fn round_down_heap_capacity(current_length: usize) -> u32 {
    let len = u32::try_from(current_length).unwrap_or(u32::MAX);
    len & !(ALIGN - 1)
}

/// Whether an object whose header word is `word` has references to trace.
#[inline(always)]
fn has_gc_edges(word: u32) -> bool {
    match InlineTraceInfo::decode(word & VMGcKind::UNUSED_MASK) {
        InlineTraceInfo::Struct { gc_ref_bitmap } => gc_ref_bitmap != 0,
        InlineTraceInfo::Array { elems_are_gc_refs } => elems_are_gc_refs,
        InlineTraceInfo::OutOfLine => true,
    }
}

/// A mark-compact heap.
struct MarkCompactHeap {
    /// For every type that we have allocated in this heap, how do we trace it?
    trace_infos: TraceInfos,

    /// Count of how many no-gc scopes we are currently within.
    no_gc_count: u64,

    /// The storage for the GC heap itself.
    memory: Option<crate::vm::Memory>,

    /// The cached `VMMemoryDefinition` for `self.memory`.
    vmmemory: Option<VMMemoryDefinition>,

    /// JIT-accessible allocation state: the bump pointer and the end of the
    /// space (the heap's capacity). Compiled code bumps the pointer.
    vmctx_data: VMCopyingHeapDataCell,

    /// The `externref`s in the heap, an intrusive list through their
    /// `next_extern_ref` fields.
    extern_ref_head: Option<VMExternRef>,

    /// The mark bitmap of the collection in progress or the last one: bit `i`
    /// of word `w` is the granule at byte `(64 w + i) * ALIGN`.
    live: Vec<u64>,

    /// For each bitmap word, the address its first live granule moves to.
    block_base: Vec<u32>,

    /// Marked objects whose references are not traced yet.
    mark_stack: Vec<u32>,
}

impl MarkCompactHeap {
    fn new() -> Self {
        log::trace!("allocating new mark-compact heap");
        Self {
            trace_infos: TraceInfos::new(),
            no_gc_count: 0,
            memory: None,
            vmmemory: None,
            vmctx_data: VMCopyingHeapDataCell::default(),
            extern_ref_head: None,
            live: Vec::new(),
            block_base: Vec::new(),
            mark_stack: Vec::new(),
        }
    }

    fn bump_ptr(&self) -> u32 {
        self.vmctx_data.bump_ptr()
    }

    fn set_bump_ptr(&mut self, val: u32) {
        self.vmctx_data.set_bump_ptr(val);
    }

    fn space_end(&self) -> u32 {
        self.vmctx_data.active_space_end()
    }

    fn capacity(&self) -> u32 {
        round_down_heap_capacity(self.vmmemory.as_ref().unwrap().current_length())
    }

    /// Extend the space to the heap's capacity, and start allocating after
    /// the reserved null index if nothing has been allocated yet.
    fn resize_space(&mut self) {
        let capacity = self.capacity();
        debug_assert!(self.bump_ptr() <= capacity);
        self.vmctx_data.set_active_space_end(capacity);
        if self.bump_ptr() == 0 && capacity >= ALIGN {
            // `VMGcRef` is a `NonZeroU32`: index 0 is never an object.
            self.set_bump_ptr(ALIGN);
        }
    }

    /// The heap's bytes for one collection increment: the memory's base and
    /// length (which cannot change while the collector runs) and the end of
    /// the objects being collected.
    fn raw_heap(&self, end: u32) -> RawHeap {
        let vmmemory = self.vmmemory.as_ref().unwrap();
        let len = vmmemory.current_length();
        // Objects end at or below the bump pointer, which is inside the heap
        // and aligned. `RawHeap`'s unchecked accesses rely on this.
        assert!(end as usize <= len && end.is_multiple_of(ALIGN));
        RawHeap {
            base: vmmemory.base.as_ptr(),
            len,
            end,
        }
    }

    /// Allocate `size` bytes from the bump pointer, if they fit.
    fn allocate(&mut self, size: u32) -> Option<u32> {
        debug_assert!(size.is_multiple_of(ALIGN));
        let result = self.bump_ptr();
        let new_bump_ptr = result.checked_add(size)?;
        if new_bump_ptr > self.space_end() {
            return None;
        }
        self.set_bump_ptr(new_bump_ptr);
        Some(result)
    }
}

/// A raw view of the GC heap: every read and write is bounds-checked against
/// `len`. `end` is the end of the objects of the collection (the bump pointer
/// when it started).
#[derive(Clone, Copy)]
struct RawHeap {
    base: *mut u8,
    len: usize,
    end: u32,
}

impl RawHeap {
    /// `at` as an offset, if `at .. at + n` is inside the heap.
    #[inline(always)]
    fn check(&self, at: u32, n: u32) -> Result<usize> {
        let start = at as usize;
        if start + n as usize > self.len {
            bail_bug!("GC heap access at {at:#x} out of bounds");
        }
        Ok(start)
    }

    #[inline(always)]
    fn read_u32(&self, at: u32) -> Result<u32> {
        let at = self.check(at, 4)?;
        // Safety: in bounds (checked); the heap is valid for reads.
        Ok(u32::from_le(unsafe {
            self.base.add(at).cast::<u32>().read_unaligned()
        }))
    }

    #[inline(always)]
    fn write_u32(&self, at: u32, value: u32) -> Result<()> {
        let at = self.check(at, 4)?;
        // Safety: in bounds (checked); the collector has exclusive access to
        // the heap while it runs.
        unsafe { self.base.add(at).cast::<u32>().write_unaligned(value.to_le()) };
        Ok(())
    }

    /// Read the `u32` at `at`, inside an object whose extent `object` has
    /// validated.
    ///
    /// # Safety
    ///
    /// `at + 4` must not exceed `end`, which does not exceed `len`.
    #[inline(always)]
    unsafe fn read_in_object(&self, at: u32) -> u32 {
        debug_assert!(at as usize + 4 <= self.end as usize);
        u32::from_le(unsafe { self.base.add(at as usize).cast::<u32>().read_unaligned() })
    }

    /// Write the `u32` at `at`, inside an object whose extent `object` has
    /// validated.
    ///
    /// # Safety
    ///
    /// As for `read_in_object`.
    #[inline(always)]
    unsafe fn write_in_object(&self, at: u32, value: u32) {
        debug_assert!(at as usize + 4 <= self.end as usize);
        unsafe {
            self.base
                .add(at as usize)
                .cast::<u32>()
                .write_unaligned(value.to_le())
        };
    }

    /// The header word and size of the object at `at`, checking that its
    /// header and its whole extent are inside the collected objects. Every
    /// field access within `at .. at + size` is then in bounds.
    #[inline(always)]
    fn object(&self, at: u32) -> Result<(u32, u32)> {
        // The header's first 8 bytes (kind and type, size) are below `end`.
        if at as u64 + 8 > u64::from(self.end) {
            bail_bug!("GC object {at:#x} outside the heap's objects");
        }
        // Safety: checked just above.
        let (word, size) = unsafe {
            (
                self.read_in_object(at),
                self.read_in_object(at + OBJECT_SIZE_OFFSET),
            )
        };
        if size < MIN_OBJECT_SIZE || !size.is_multiple_of(ALIGN) || size > self.end - at {
            bail_bug!("corrupt GC object size {size:#x} at {at:#x}");
        }
        Ok((word, size))
    }
}

/// Set the bitmap bits of `count` granules from granule `first`.
#[inline(always)]
fn set_granules(live: &mut [u64], first: usize, count: usize) {
    let mut word = first / BLOCK_GRANULES;
    let bit = first % BLOCK_GRANULES;
    if bit + count <= BLOCK_GRANULES {
        let mask = if count == BLOCK_GRANULES {
            !0
        } else {
            ((1u64 << count) - 1) << bit
        };
        live[word] |= mask;
        return;
    }
    live[word] |= !0u64 << bit;
    let mut remaining = count - (BLOCK_GRANULES - bit);
    word += 1;
    while remaining >= BLOCK_GRANULES {
        live[word] = !0;
        word += 1;
        remaining -= BLOCK_GRANULES;
    }
    if remaining != 0 {
        live[word] |= (1u64 << remaining) - 1;
    }
}

/// The marking state of one collection.
struct Marker<'h> {
    heap: RawHeap,
    live: &'h mut [u64],
    stack: &'h mut Vec<u32>,
}

impl<'h> Marker<'h> {
    fn new(heap: RawHeap, live: &'h mut [u64], stack: &'h mut Vec<u32>) -> Self {
        // The bitmap covers the collected objects (`mark`'s unchecked reads).
        assert_eq!(live.len(), (heap.end as usize).div_ceil(1 << BLOCK_SHIFT));
        Marker { heap, live, stack }
    }

    /// Mark the object `r` refers to (a non-null, non-`i31` reference) and
    /// push it if it has references of its own.
    #[inline(always)]
    fn mark(&mut self, r: u32) -> Result<()> {
        if r < ALIGN || r >= self.heap.end || !r.is_multiple_of(ALIGN) {
            bail_bug!("GC reference {r:#x} outside the heap's objects");
        }
        let granule = (r >> GRANULE_SHIFT) as usize;
        debug_assert!(granule / BLOCK_GRANULES < self.live.len());
        // Safety: `r` is below `end`, and the bitmap covers `end`.
        let bits = unsafe { *self.live.get_unchecked(granule / BLOCK_GRANULES) };
        if bits >> (granule % BLOCK_GRANULES) & 1 != 0 {
            return Ok(());
        }
        let (word, size) = self.heap.object(r)?;
        set_granules(self.live, granule, (size >> GRANULE_SHIFT) as usize);
        if has_gc_edges(word) {
            self.stack.push(r);
        }
        Ok(())
    }

    /// Mark the referent of the reference stored at heap offset `field`.
    #[inline(always)]
    fn mark_slot(&mut self, field: u32) -> Result<()> {
        // Safety: `for_each_gc_ref_slot` visits fields inside the object's
        // validated extent.
        let raw = unsafe { self.heap.read_in_object(field) };
        if raw == 0 || raw & VMGcRef::I31_REF_DISCRIMINANT != 0 {
            return Ok(());
        }
        self.mark(raw)
    }

    /// Trace up to `budget` objects from the mark stack. Returns whether
    /// objects remain.
    fn drain(
        &mut self,
        budget: usize,
        trace_infos: &mut TraceInfos,
        trace_state: &mut GcStoreTraceState<'_>,
    ) -> Result<bool> {
        for _ in 0..budget {
            let Some(at) = self.stack.pop() else {
                return Ok(false);
            };
            let heap = self.heap;
            let object = heap.object(at)?;
            for_each_gc_ref_slot(&heap, at, object, trace_infos, trace_state, self)?;
        }
        Ok(!self.stack.is_empty())
    }
}

/// What a pass does with each reference field of an object: a trait rather
/// than a closure, so that the visit inlines into the field loops.
trait SlotVisitor {
    /// Visit the reference field at heap offset `field`.
    fn visit(&mut self, field: u32) -> Result<()>;
}

impl SlotVisitor for Marker<'_> {
    #[inline(always)]
    fn visit(&mut self, field: u32) -> Result<()> {
        self.mark_slot(field)
    }
}

/// Updates references to their new addresses.
struct Updater<'h> {
    heap: RawHeap,
    forwarding: Forwarding<'h>,
}

impl SlotVisitor for Updater<'_> {
    #[inline(always)]
    fn visit(&mut self, field: u32) -> Result<()> {
        self.forwarding.update_slot(&self.heap, field)
    }
}

/// Visit the heap offset of each reference field of the object at `at`,
/// whose header word and validated size are `word` and `size`.
#[inline(always)]
fn for_each_gc_ref_slot<V: SlotVisitor>(
    heap: &RawHeap,
    at: u32,
    (word, size): (u32, u32),
    trace_infos: &mut TraceInfos,
    trace_state: &mut GcStoreTraceState<'_>,
    visitor: &mut V,
) -> Result<()> {
    let mut f = |field| visitor.visit(field);
    match InlineTraceInfo::decode(word & VMGcKind::UNUSED_MASK) {
        InlineTraceInfo::Struct { gc_ref_bitmap } => {
            let mut remaining = gc_ref_bitmap;
            while remaining != 0 {
                let offset = HEADER_SIZE + remaining.trailing_zeros() * 4;
                if offset + 4 > size {
                    bail_bug!("GC reference field outside its object");
                }
                f(at + offset)?;
                remaining &= remaining - 1;
            }
        }
        InlineTraceInfo::Array { elems_are_gc_refs } => {
            if elems_are_gc_refs {
                // Safety: the length is inside the minimum object size.
                let len = unsafe { heap.read_in_object(at + ARRAY_LENGTH_OFFSET) };
                let bytes = u64::from(len) * 4 + u64::from(GC_REF_ARRAY_ELEMS_OFFSET);
                if bytes > u64::from(size) {
                    bail_bug!("array elements outside the array");
                }
                let mut field = at + GC_REF_ARRAY_ELEMS_OFFSET;
                let end = at + u32::try_from(bytes)?;
                while field < end {
                    f(field)?;
                    field += 4;
                }
            }
        }
        InlineTraceInfo::OutOfLine => {
            // Safety: the type index is inside the header.
            let ty = unsafe { heap.read_in_object(at + TYPE_INDEX_OFFSET) };
            if ty == u32::MAX {
                bail_bug!("out-of-line trace info but no type index");
            }
            let ty = VMSharedTypeIndex::new(ty);
            match trace_infos.trace_info(&ty, trace_state)? {
                TraceInfo::Struct { gc_ref_offsets } => {
                    for &offset in gc_ref_offsets {
                        if offset + 4 > size {
                            bail_bug!("GC reference field outside its object");
                        }
                        f(at + offset)?;
                    }
                }
                TraceInfo::Array { .. } => {
                    bail_bug!("arrays should always have inline trace info");
                }
            }
        }
    }
    Ok(())
}

/// New addresses, from the mark bitmap and the block table.
#[derive(Clone, Copy)]
struct Forwarding<'h> {
    live: &'h [u64],
    block_base: &'h [u32],
    end: u32,
    /// The end of the dense prefix: every granule from `ALIGN` up to here is
    /// live, so the objects there keep their addresses.
    dense_end: u32,
}

impl<'h> Forwarding<'h> {
    /// The tables of a collection of the objects below `end`.
    fn new(live: &'h [u64], block_base: &'h [u32], end: u32) -> Self {
        let words = (end as usize).div_ceil(1 << BLOCK_SHIFT);
        assert!(live.len() == words && block_base.len() == words);
        Forwarding {
            live,
            block_base,
            end,
            dense_end: dense_end(live, end),
        }
    }

    /// The new address of the live object at `r`.
    #[inline(always)]
    fn forward(&self, r: u32) -> Result<u32> {
        if r < ALIGN || r >= self.end || !r.is_multiple_of(ALIGN) {
            bail_bug!("GC reference {r:#x} outside the heap's objects");
        }
        let granule = (r >> GRANULE_SHIFT) as usize;
        let word = granule / BLOCK_GRANULES;
        let bit = granule % BLOCK_GRANULES;
        debug_assert!(word < self.live.len() && word < self.block_base.len());
        // Safety: `r` is below `end`, and both tables cover `end`
        // (`Forwarding::new`).
        let (bits, base) = unsafe {
            (
                *self.live.get_unchecked(word),
                *self.block_base.get_unchecked(word),
            )
        };
        if bits >> bit & 1 == 0 {
            bail_bug!("GC reference {r:#x} to an object that is not live");
        }
        let before = (bits & ((1u64 << bit) - 1)).count_ones();
        Ok(base + (before << GRANULE_SHIFT))
    }

    /// Update the reference stored at heap offset `field`, inside an object
    /// whose extent is validated, if it is one.
    #[inline(always)]
    fn update_slot(&self, heap: &RawHeap, field: u32) -> Result<()> {
        // Safety: `for_each_gc_ref_slot` visits fields inside the object's
        // validated extent.
        let raw = unsafe { heap.read_in_object(field) };
        // Null, `i31`, or an object of the dense prefix, which stays put.
        if raw < self.dense_end || raw & VMGcRef::I31_REF_DISCRIMINANT != 0 {
            return Ok(());
        }
        let new = self.forward(raw)?;
        // Safety: as above.
        unsafe { heap.write_in_object(field, new) };
        Ok(())
    }
}

/// The end of the live granules that start at `ALIGN` without a gap (granule
/// 0 is the null index, never an object), at most `end`.
fn dense_end(live: &[u64], end: u32) -> u32 {
    let first = (ALIGN >> GRANULE_SHIFT) as usize;
    for (index, &bits) in live.iter().enumerate() {
        let start = index * BLOCK_GRANULES;
        // Treat the granules before `first` as live.
        let bits = if start < first {
            bits | ((1u64 << (first - start)) - 1)
        } else {
            bits
        };
        if bits != !0 {
            let granule = start + (!bits).trailing_zeros() as usize;
            return u32::try_from(granule << GRANULE_SHIFT).map_or(end, |at| at.min(end));
        }
    }
    end
}

/// Fill `block_base` with the address each bitmap word's first live granule
/// moves to, a prefix sum of the words' population counts from `ALIGN`, and
/// return the end of the live objects after the collection.
fn block_bases(live: &[u64], block_base: &mut Vec<u32>) -> u32 {
    #[inline(always)]
    fn sum(live: &[u64], block_base: &mut Vec<u32>) -> u32 {
        block_base.clear();
        block_base.reserve(live.len());
        let mut next = ALIGN;
        for &bits in live {
            block_base.push(next);
            // At most `end` bytes are live, and `end` fits in a `u32`.
            next += bits.count_ones() << GRANULE_SHIFT;
        }
        next
    }
    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    #[target_feature(enable = "popcnt")]
    unsafe fn sum_popcnt(live: &[u64], block_base: &mut Vec<u32>) -> u32 {
        sum(live, block_base)
    }
    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("popcnt") {
        // Safety: the CPU has `popcnt`.
        return unsafe { sum_popcnt(live, block_base) };
    }
    sum(live, block_base)
}

/// Move `size` bytes (a multiple of `ALIGN`, at least 8) from `source` down
/// to `destination`. The ranges may overlap. Small objects, most of the heap,
/// move in 16-byte chunks and an 8-byte tail, in ascending order: each chunk
/// is read before it is written, and a write below the source only reaches
/// bytes already read. Larger ones call `memmove`.
///
/// # Safety
///
/// Both ranges must be valid for reads and writes, and `destination` must
/// not be above `source`.
#[inline(always)]
unsafe fn move_down(source: *const u8, destination: *mut u8, size: usize) {
    debug_assert!(destination.cast_const() <= source);
    debug_assert!(size.is_multiple_of(8));
    unsafe {
        if size <= 64 {
            let mut offset = 0;
            while offset + 16 <= size {
                let chunk = source.add(offset).cast::<u128>().read_unaligned();
                destination.add(offset).cast::<u128>().write_unaligned(chunk);
                offset += 16;
            }
            if offset < size {
                let tail = source.add(offset).cast::<u64>().read_unaligned();
                destination.add(offset).cast::<u64>().write_unaligned(tail);
            }
        } else {
            core::ptr::copy(source, destination, size);
        }
    }
}

unsafe impl GcHeap for MarkCompactHeap {
    fn is_attached(&self) -> bool {
        debug_assert_eq!(self.memory.is_some(), self.vmmemory.is_some());
        self.memory.is_some()
    }

    fn attach(&mut self, memory: crate::vm::Memory) {
        assert!(!self.is_attached());
        assert!(!memory.is_shared_memory());
        self.vmmemory = Some(memory.vmmemory());
        self.memory = Some(memory);
        debug_assert_eq!(self.bump_ptr(), 0);
        self.resize_space();

        if cfg!(gc_zeal) {
            self.heap_slice_mut().fill(POISON);
        }
    }

    fn detach(&mut self) -> crate::vm::Memory {
        assert!(self.is_attached());

        self.set_bump_ptr(0);
        self.vmctx_data.set_active_space_end(0);

        let MarkCompactHeap {
            no_gc_count,
            memory,
            vmmemory,
            vmctx_data: _,
            extern_ref_head,
            trace_infos,
            live,
            block_base,
            mark_stack,
        } = self;

        *no_gc_count = 0;
        *vmmemory = None;
        *extern_ref_head = None;
        trace_infos.clear();
        *live = Vec::new();
        *block_base = Vec::new();
        *mark_stack = Vec::new();

        memory.take().unwrap()
    }

    fn as_any(&self) -> &dyn Any {
        self as _
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self as _
    }

    fn enter_no_gc_scope(&mut self) {
        self.no_gc_count += 1;
    }

    fn exit_no_gc_scope(&mut self) {
        self.no_gc_count -= 1;
    }

    fn clone_gc_ref(&mut self, gc_ref: &VMGcRef) -> VMGcRef {
        gc_ref.unchecked_copy()
    }

    fn write_gc_ref(
        &mut self,
        destination: &mut Option<VMGcRef>,
        source: Option<&VMGcRef>,
    ) -> Result<()> {
        *destination = source.map(|s| s.unchecked_copy());
        Ok(())
    }

    fn expose_gc_ref_to_wasm(&mut self, _gc_ref: VMGcRef) -> Result<()> {
        Ok(())
    }

    fn alloc_externref(
        &mut self,
        host_data: ExternRefHostDataId,
    ) -> Result<Result<VMExternRef, u64>> {
        let align = usize::try_from(ALIGN).unwrap();
        let size = core::mem::size_of::<VMCopyingExternRef>();
        let size = (size + align - 1) & !(align - 1);
        let mut header = VMGcHeader::externref();
        header.set_reserved_u26(InlineTraceInfo::NO_GC_EDGES.encode());
        let gc_ref = match self.alloc_raw(header, Layout::from_size_align(size, align)?)? {
            Err(n) => return Ok(Err(n)),
            Ok(gc_ref) => gc_ref,
        };
        let old_head = self.extern_ref_head.take();
        let externref_obj = self.index_mut::<VMCopyingExternRef>(gc_ref.as_typed_unchecked())?;
        externref_obj.forwarding_ref = [0; EXTERNREF_FORWARDING_SLOTS];
        externref_obj.host_data = host_data.into_raw();
        externref_obj.next_extern_ref = old_head;
        let externref = gc_ref.into_externref_unchecked();
        self.extern_ref_head = Some(externref.unchecked_copy());
        Ok(Ok(externref))
    }

    fn externref_host_data(&self, externref: &VMExternRef) -> Result<ExternRefHostDataId> {
        let typed_ref = externref_to_copying(externref);
        match ExternRefHostDataId::from_raw(self.index(typed_ref)?.host_data) {
            Some(id) => Ok(id),
            None => bail_bug!("invalid `ExternRefHostDataId`"),
        }
    }

    fn header(&self, gc_ref: &VMGcRef) -> Result<&VMGcHeader> {
        let header: &VMGcHeader = self.index(gc_ref.as_typed_unchecked())?;
        debug_assert!(
            header.kind().is_some(),
            "header: invalid VMGcKind at gc_ref {gc_ref:#p}",
        );
        Ok(header)
    }

    fn header_mut(&mut self, gc_ref: &VMGcRef) -> Result<&mut VMGcHeader> {
        let header: &mut VMGcHeader = self.index_mut(gc_ref.as_typed_unchecked())?;
        debug_assert!(
            header.kind().is_some(),
            "header_mut: invalid VMGcKind at gc_ref {gc_ref:#p}",
        );
        Ok(header)
    }

    fn object_size(&self, gc_ref: &VMGcRef) -> Result<usize> {
        Ok(usize::try_from(self.index(copying_ref(gc_ref))?.object_size)?)
    }

    fn alloc_raw(&mut self, header: VMGcHeader, layout: Layout) -> Result<Result<VMGcRef, u64>> {
        let align = u32::try_from(layout.align()).unwrap();
        ensure!(
            align == ALIGN,
            "mark-compact collector requires all allocations to have alignment {ALIGN}, \
             but got alignment {align}",
        );
        let size = u32::try_from(layout.size()).unwrap();
        let size = size
            .checked_next_multiple_of(ALIGN)
            .ok_or_else(|| crate::Trap::AllocationTooLarge)?;

        let gc_ref = match self.allocate(size) {
            // No reserve: an object needs only its own size.
            None => return Ok(Err(u64::try_from(layout.size()).unwrap())),
            Some(index) => {
                debug_assert_ne!(index, 0, "index 0 is reserved; bump_ptr should skip it");
                VMGcRef::from_heap_index(NonZeroU32::new(index).unwrap()).unwrap()
            }
        };

        if cfg!(gc_zeal) {
            let start = usize::try_from(gc_ref.heap_index()?.get()).unwrap();
            let slice = &self.heap_slice()[start..][..layout.size()];
            gc_assert!(
                slice.iter().all(|&b| b == POISON),
                "newly allocated GC object at index {start} is not fully poisoned; \
                 freed memory was corrupted",
            );
        }

        // Write the header's fields, not the whole Rust struct, whose padding
        // can be the object's first field (see `HEADER_SIZE`).
        let object = self.index_mut(copying_ref(&gc_ref))?;
        object.header = header;
        object.object_size = size;
        Ok(Ok(gc_ref))
    }

    fn alloc_uninit_struct_or_exn(
        &mut self,
        ty: VMSharedTypeIndex,
        layout: &GcStructLayout,
    ) -> Result<Result<VMGcRef, u64>> {
        let kind = if layout.is_exception {
            VMGcKind::ExnRef
        } else {
            VMGcKind::StructRef
        };
        let mut header = VMGcHeader::from_kind_and_index(kind, ty);
        header.set_reserved_u26(InlineTraceInfo::r#struct(layout).encode());
        self.alloc_raw(header, layout.layout())
    }

    fn dealloc_uninit_struct_or_exn(&mut self, _gcref: VMGcRef) -> Result<()> {
        Ok(())
    }

    fn alloc_uninit_array(
        &mut self,
        ty: VMSharedTypeIndex,
        length: u32,
        layout: &GcArrayLayout,
    ) -> Result<Result<VMArrayRef, u64>> {
        let mut header = VMGcHeader::from_kind_and_index(VMGcKind::ArrayRef, ty);
        header.set_reserved_u26(InlineTraceInfo::array(layout).encode());
        let layout = layout
            .layout(length)
            .ok_or_else(|| crate::Trap::AllocationTooLarge)?;
        let gc_ref = match self.alloc_raw(header, layout)? {
            Err(n) => return Ok(Err(n)),
            Ok(gc_ref) => gc_ref,
        };
        let at = gc_ref.heap_index()?.get() + ARRAY_LENGTH_OFFSET;
        self.raw_heap(self.bump_ptr()).write_u32(at, length)?;
        Ok(Ok(gc_ref.into_arrayref_unchecked()))
    }

    fn dealloc_uninit_array(&mut self, _arrayref: VMArrayRef) -> Result<()> {
        Ok(())
    }

    fn array_len(&self, arrayref: &VMArrayRef) -> Result<u32> {
        let at = arrayref.as_gc_ref().heap_index()?.get() + ARRAY_LENGTH_OFFSET;
        self.raw_heap(self.bump_ptr()).read_u32(at)
    }

    fn allocated_bytes(&self) -> usize {
        usize::try_from(self.bump_ptr()).unwrap()
    }

    fn space_ranges(&self) -> Option<[(usize, usize); 2]> {
        // One space and no reserve.
        let end = self.space_end() as usize;
        Some([(0, end), (end, 0)])
    }

    fn object_statistics(&self) -> Result<Vec<(u32, u64, u64)>> {
        let mut counts = crate::hash_map::HashMap::<u32, (u64, u64)>::new();
        if !self.is_attached() {
            return Ok(Vec::new());
        }
        let end = self.bump_ptr();
        let mut at = ALIGN;
        while at < end {
            let index =
                NonZeroU32::new(at).ok_or_else(|| crate::format_err!("null census cursor"))?;
            let reference = VMGcRef::from_heap_index(index)
                .ok_or_else(|| crate::format_err!("invalid census cursor"))?;
            let header = self.index(copying_ref(&reference))?;
            let size = header.object_size;
            if size == 0 || !size.is_multiple_of(ALIGN) || size > end - at {
                bail_bug!("corrupt census object size");
            }
            let ty = header.header.ty().map_or(u32::MAX, |ty| ty.bits());
            let entry = counts.entry(ty).or_default();
            entry.0 += 1;
            entry.1 += u64::from(size);
            at += size;
        }
        let mut result: Vec<_> = counts
            .into_iter()
            .map(|(ty, (count, bytes))| (ty, count, bytes))
            .collect();
        result.sort_unstable();
        Ok(result)
    }

    fn reclaim_unused_pages(&mut self, keep_bytes: usize) -> Result<usize> {
        assert_eq!(self.no_gc_count, 0);
        if cfg!(gc_zeal) {
            return Ok(0);
        }
        let end = self.space_end() as usize;
        let unused = (self.bump_ptr() as usize).saturating_add(keep_bytes).min(end)..end;
        let Some(memory) = &mut self.memory else {
            return Ok(0);
        };
        memory.discard_unused_pages(unused)
    }

    fn gc<'a, 'b>(
        &'a mut self,
        roots: GcRootsIter<'a>,
        trace_state: &'a mut GcStoreTraceState<'b>,
    ) -> Box<dyn GarbageCollection + 'a>
    where
        'b: 'a,
    {
        assert_eq!(self.no_gc_count, 0, "Cannot GC inside a no-GC scope!");
        Box::new(MarkCompactCollection {
            roots,
            trace_state,
            heap: self,
            phase: Phase::MarkRoots,
            end: 0,
            new_end: 0,
            cursor: 0,
            destination: 0,
        })
    }

    unsafe fn vmctx_gc_heap_data(&self) -> NonNull<u8> {
        NonNull::from(&self.vmctx_data).cast::<u8>()
    }

    fn take_memory(&mut self) -> crate::vm::Memory {
        debug_assert!(self.is_attached());
        self.vmmemory.take();
        self.memory.take().unwrap()
    }

    unsafe fn replace_memory(&mut self, memory: crate::vm::Memory, delta_bytes_grown: u64) {
        debug_assert!(self.memory.is_none());
        debug_assert!(!memory.is_shared_memory());
        self.vmmemory = Some(memory.vmmemory());
        self.memory = Some(memory);
        self.resize_space();

        if cfg!(gc_zeal) && delta_bytes_grown > 0 {
            let slice = self.heap_slice_mut();
            let len = slice.len();
            let delta_bytes_grown = usize::try_from(delta_bytes_grown).unwrap();
            slice[len - delta_bytes_grown..].fill(POISON);
        }
    }

    #[inline]
    fn vmmemory(&self) -> VMMemoryDefinition {
        debug_assert!(self.is_attached());
        let vmmemory = self.vmmemory.as_ref().unwrap();
        VMMemoryDefinition {
            base: vmmemory.base,
            current_length: AtomicUsize::new(vmmemory.current_length()),
        }
    }
}

struct MarkCompactCollection<'a, 'b> {
    roots: GcRootsIter<'a>,
    trace_state: &'a mut GcStoreTraceState<'b>,
    heap: &'a mut MarkCompactHeap,
    phase: Phase,
    /// The bump pointer when the collection started: the end of the objects.
    end: u32,
    /// The bump pointer after the collection: the end of the live objects.
    new_end: u32,
    /// Where the slide continues: the end of the last object it moved.
    cursor: u32,
    /// Where the slide moves the next object.
    destination: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    MarkRoots,
    Mark,
    Forward,
    Slide,
    Done,
}

impl MarkCompactCollection<'_, '_> {
    /// Clear the bitmap and mark the roots.
    fn mark_roots(&mut self) -> Result<GcProgress> {
        log::trace!("Begin mark-compact collection: marking roots");
        let end = self.heap.bump_ptr();
        assert!(end <= self.heap.space_end());
        self.end = end;
        let words = (end as usize).div_ceil(1 << BLOCK_SHIFT);
        self.heap.live.clear();
        self.heap.live.resize(words, 0);
        self.heap.mark_stack.clear();

        let mut marker = Marker::new(
            self.heap.raw_heap(end),
            &mut self.heap.live,
            &mut self.heap.mark_stack,
        );
        for root in self.roots.by_ref() {
            let gc_ref = root.get()?;
            if gc_ref.is_i31() {
                continue;
            }
            marker.mark(gc_ref.as_raw_u32())?;
        }
        self.phase = Phase::Mark;
        Ok(GcProgress::Continue)
    }

    /// Trace up to `OBJECTS_PER_INCREMENT` objects of the mark stack.
    fn mark_increment(&mut self) -> Result<GcProgress> {
        let mut trace_infos = mem::take(&mut self.heap.trace_infos);
        let mut marker = Marker::new(
            self.heap.raw_heap(self.end),
            &mut self.heap.live,
            &mut self.heap.mark_stack,
        );
        let result = marker.drain(OBJECTS_PER_INCREMENT, &mut trace_infos, self.trace_state);
        self.heap.trace_infos = trace_infos;
        if !result? {
            self.phase = Phase::Forward;
        }
        Ok(GcProgress::Continue)
    }

    /// Compute the block table, then update the roots and the `externref`
    /// list, and free the host data of dead `externref`s.
    fn forward(&mut self) -> Result<GcProgress> {
        log::trace!("Mark-compact collection: computing new addresses");
        if self.heap.mark_stack.capacity() > RETAINED_MARK_STACK_ENTRIES {
            self.heap.mark_stack = Vec::new();
        }
        let heap = &mut *self.heap;
        self.new_end = block_bases(&heap.live, &mut heap.block_base);
        let forwarding = Forwarding::new(&heap.live, &heap.block_base, self.end);

        self.roots.rewind();
        for mut root in self.roots.by_ref() {
            let gc_ref = root.get()?;
            if gc_ref.is_i31() {
                continue;
            }
            let new = forwarding.forward(gc_ref.as_raw_u32())?;
            match NonZeroU32::new(new).and_then(VMGcRef::from_heap_index) {
                Some(r) => root.set(r),
                None => bail_bug!("invalid forwarded root"),
            }
        }

        // Free the dead `externref`s' host data; relink the live ones with
        // their new addresses (written at their old ones, which the slide
        // then moves).
        let raw = RawHeap {
            base: heap.vmmemory.as_ref().unwrap().base.as_ptr(),
            len: heap.vmmemory.as_ref().unwrap().current_length(),
            end: self.end,
        };
        let next_offset = u32::try_from(mem::offset_of!(VMCopyingExternRef, next_extern_ref))?;
        let host_data_offset = u32::try_from(mem::offset_of!(VMCopyingExternRef, host_data))?;
        let mut link = heap.extern_ref_head.take().map(|e| e.as_gc_ref().as_raw_u32());
        let mut previous: Option<u32> = None;
        let mut head: Option<u32> = None;
        while let Some(at) = link {
            if at < ALIGN || at >= self.end || !at.is_multiple_of(ALIGN) {
                bail_bug!("externref {at:#x} outside the heap's objects");
            }
            let next = raw.read_u32(at + next_offset)?;
            let granule = (at >> GRANULE_SHIFT) as usize;
            if forwarding.live[granule / BLOCK_GRANULES] >> (granule % BLOCK_GRANULES) & 1 != 0 {
                let new = forwarding.forward(at)?;
                match previous {
                    Some(previous) => raw.write_u32(previous + next_offset, new)?,
                    None => head = Some(new),
                }
                previous = Some(at);
            } else {
                match ExternRefHostDataId::from_raw(raw.read_u32(at + host_data_offset)?) {
                    Some(id) => {
                        self.trace_state.host_data_table.dealloc(id)?;
                    }
                    None => bail_bug!("invalid `ExternRefHostDataId`"),
                }
            }
            link = (next != 0).then_some(next);
        }
        if let Some(previous) = previous {
            raw.write_u32(previous + next_offset, 0)?;
        }
        heap.extern_ref_head = match head {
            None => None,
            Some(head) => match NonZeroU32::new(head).and_then(VMGcRef::from_heap_index) {
                Some(r) => Some(r.into_externref_unchecked()),
                None => bail_bug!("invalid externref list head"),
            },
        };

        self.cursor = ALIGN;
        self.destination = ALIGN;
        self.phase = Phase::Slide;
        Ok(GcProgress::Continue)
    }

    /// Update and move up to `OBJECTS_PER_INCREMENT` live objects, in
    /// address order from `cursor`.
    fn slide_increment(&mut self) -> Result<GcProgress> {
        let mut trace_infos = mem::take(&mut self.heap.trace_infos);
        let result = self.slide(&mut trace_infos);
        self.heap.trace_infos = trace_infos;
        if !result? {
            self.finish();
            return Ok(GcProgress::Complete);
        }
        Ok(GcProgress::Continue)
    }

    /// Returns whether live objects remain. New addresses of references
    /// take a population count each, which baseline x86-64 lacks: use the
    /// `popcnt` instruction where the CPU has it.
    fn slide(&mut self, trace_infos: &mut TraceInfos) -> Result<bool> {
        #[cfg(all(feature = "std", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("popcnt") {
            // Safety: the CPU has `popcnt`.
            return unsafe { self.slide_popcnt(trace_infos) };
        }
        self.slide_objects(trace_infos)
    }

    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    #[target_feature(enable = "popcnt")]
    unsafe fn slide_popcnt(&mut self, trace_infos: &mut TraceInfos) -> Result<bool> {
        self.slide_objects(trace_infos)
    }

    #[inline(always)]
    fn slide_objects(&mut self, trace_infos: &mut TraceInfos) -> Result<bool> {
        let heap = &*self.heap;
        let raw = heap.raw_heap(self.end);
        let mut updater = Updater {
            heap: raw,
            forwarding: Forwarding::new(&heap.live, &heap.block_base, self.end),
        };
        let live = updater.forwarding.live;
        let mut at = self.cursor;
        // Live objects are contiguous after the collection, in address order:
        // each one moves to the end of the one before.
        let mut to = self.destination;
        for _ in 0..OBJECTS_PER_INCREMENT {
            // The next live object starts at the next set bit.
            let granule = (at >> GRANULE_SHIFT) as usize;
            let mut word = granule / BLOCK_GRANULES;
            if word >= live.len() {
                self.cursor = at;
                self.destination = to;
                return Ok(false);
            }
            let mut bits = live[word] & (!0u64 << (granule % BLOCK_GRANULES));
            while bits == 0 {
                word += 1;
                if word >= live.len() {
                    self.cursor = self.end;
                    self.destination = to;
                    return Ok(false);
                }
                bits = live[word];
            }
            let object = u32::try_from(
                (word * BLOCK_GRANULES + bits.trailing_zeros() as usize) << GRANULE_SHIFT,
            )?;
            let header = raw.object(object)?;
            let size = header.1;
            for_each_gc_ref_slot(&raw, object, header, trace_infos, self.trace_state, &mut updater)?;
            debug_assert_eq!(updater.forwarding.forward(object).ok(), Some(to));
            // The objects walked so far are disjoint and below `object`, so
            // `to` is not above it.
            if to != object {
                let source = raw.check(object, size)?;
                let destination = raw.check(to, size)?;
                // Safety: both ranges are in bounds (checked above), and the
                // destination is below the source.
                unsafe {
                    move_down(
                        raw.base.add(source),
                        raw.base.add(destination),
                        size as usize,
                    )
                };
            }
            to += size;
            at = object + size;
        }
        self.cursor = at;
        self.destination = to;
        Ok(true)
    }

    fn finish(&mut self) {
        log::trace!("End mark-compact collection");
        let old_end = self.end;
        let new_end = self.new_end;
        debug_assert!(new_end <= old_end);
        self.heap.set_bump_ptr(new_end.max(ALIGN));
        if cfg!(gc_zeal) && new_end < old_end {
            self.heap.heap_slice_mut()[new_end as usize..old_end as usize].fill(POISON);
        }
        self.phase = Phase::Done;
    }
}

impl GarbageCollection for MarkCompactCollection<'_, '_> {
    fn collect_increment(&mut self) -> Result<GcProgress> {
        match self.phase {
            Phase::MarkRoots => self.mark_roots(),
            Phase::Mark => self.mark_increment(),
            Phase::Forward => self.forward(),
            Phase::Slide => self.slide_increment(),
            Phase::Done => Ok(GcProgress::Complete),
        }
    }
}

impl Drop for MarkCompactCollection<'_, '_> {
    fn drop(&mut self) {
        // A collection is atomic with respect to the mutator; finish one whose
        // future was dropped between increments (see the copying collector).
        match self.phase {
            Phase::Mark | Phase::Forward | Phase::Slide => {
                if let Err(e) = self.collect() {
                    log::error!("error finishing an interrupted mark-compact collection: {e:?}");
                }
            }
            Phase::MarkRoots | Phase::Done => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn granule_ranges() {
        for first in [0usize, 1, 5, 63, 64, 100, 127, 128] {
            for count in [1usize, 2, 3, 63, 64, 65, 127, 128, 129, 200] {
                let mut live = vec![0u64; 8];
                set_granules(&mut live, first, count);
                for g in 0..live.len() * 64 {
                    let set = live[g / 64] >> (g % 64) & 1 != 0;
                    assert_eq!(set, g >= first && g < first + count, "{first} {count} {g}");
                }
            }
        }
    }

    #[test]
    fn move_down_overlapping() {
        for size in (8..=96).step_by(8) {
            for distance in (0..=40).step_by(8) {
                let mut bytes: Vec<u8> = (0..200u8).collect();
                let expected: Vec<u8> = bytes[48..48 + size].to_vec();
                let base = bytes.as_mut_ptr();
                unsafe { move_down(base.add(48), base.add(48 - distance), size) };
                assert_eq!(&bytes[48 - distance..48 - distance + size], &expected[..]);
            }
        }
    }

    #[test]
    fn forwarding_counts_live_granules() {
        // Objects of 3 granules at granule 1, 2 granules at 10, 70 granules
        // at 60 (spanning two words), 1 granule at 140.
        let mut live = vec![0u64; 3];
        set_granules(&mut live, 1, 3);
        set_granules(&mut live, 10, 2);
        set_granules(&mut live, 60, 70);
        set_granules(&mut live, 140, 2);
        let mut block_base = Vec::new();
        let mut next = ALIGN;
        for &bits in &live {
            block_base.push(next);
            next += bits.count_ones() << GRANULE_SHIFT;
        }
        let forwarding = Forwarding::new(&live, &block_base, 3 * 64 * ALIGN);
        assert_eq!(forwarding.dense_end, 4 * ALIGN);
        let address = |granule: u32| granule << GRANULE_SHIFT;
        assert_eq!(forwarding.forward(address(1)).unwrap(), ALIGN);
        assert_eq!(forwarding.forward(address(10)).unwrap(), ALIGN + 3 * ALIGN);
        assert_eq!(forwarding.forward(address(60)).unwrap(), ALIGN + 5 * ALIGN);
        assert_eq!(forwarding.forward(address(140)).unwrap(), ALIGN + 75 * ALIGN);
        assert_eq!(next, ALIGN + 77 * ALIGN);
        assert!(forwarding.forward(address(5)).is_err());
    }
}
