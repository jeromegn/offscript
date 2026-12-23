//! The ECMAScript regular expression engine embedded in compiled programs.
//!
//! This crate is built for `wasm32-unknown-unknown` and statically linked
//! into each program's Wasm GC module by `src/regex_engine.rs`, which gives
//! the engine its own linear memory. Generated code exchanges UTF-16 code
//! units and capture offsets with it through the buffers below; see
//! docs/regexp-engine.md for the protocol.
//!
//! The module is single-threaded, so the state lives in one `static`.

use regress::{ExecScratch, Flags, Regex};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;

/// The engine's heap budget: live bytes the allocator hands out (programs,
/// buffers, the backtracker's vectors), checked on every allocation. Wasm
/// memory never shrinks, so this also bounds the memory's high-water mark
/// up to the allocator's fragmentation. The embedder sets both limits with
/// `fs_regex_set_limits` (docs/regexp-engine.md, "Bounds").
const DEFAULT_MEMORY_LIMIT: usize = 1 << 30;
/// The backtrack stack: 1.6 M entries of 20 bytes. V8 allows its own 64 MiB
/// of 4-byte entries; growth by doubling leaves a high-water mark of about
/// twice the limit in the engine's memory (docs/regexp-engine.md).
const DEFAULT_BACKTRACK_LIMIT: usize = 32 << 20;

struct Budget;

static mut LIVE: usize = 0;
static mut LIMIT: usize = DEFAULT_MEMORY_LIMIT;

// SAFETY: wasm32-unknown-unknown without atomics is single-threaded; the
// counters are only touched here.
unsafe impl GlobalAlloc for Budget {
    #[inline(never)]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe {
            if layout.size() > LIMIT.saturating_sub(LIVE) {
                return core::ptr::null_mut();
            }
            let pointer = System.alloc(layout);
            if !pointer.is_null() {
                LIVE += layout.size();
            }
            pointer
        }
    }

    #[inline(never)]
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe {
            System.dealloc(pointer, layout);
            LIVE -= layout.size();
        }
    }

    #[inline(never)]
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        unsafe {
            if size > layout.size() && size - layout.size() > LIMIT.saturating_sub(LIVE) {
                return core::ptr::null_mut();
            }
            let moved = System.realloc(pointer, layout, size);
            if !moved.is_null() {
                LIVE = LIVE - layout.size() + size;
            }
            moved
        }
    }
}

#[global_allocator]
static ALLOCATOR: Budget = Budget;

/// Compiled programs that stay cached, at most CACHE_SLOTS of them and at
/// most CACHE_BYTES of program and pattern. A larger program can stay
/// cached alone until the next miss. A handle whose program was
/// evicted is reported as such, and the caller recompiles from the retained
/// source. Real programs cycle through more than 64 patterns (Octane's
/// RegExp benchmark, marked's lexer rules), which recompiled them on every
/// pass.
const CACHE_SLOTS: u64 = 1024;
const CACHE_BYTES: usize = 2 << 20;
/// Buffers larger than this shrink again once a much smaller input follows,
/// so one long subject does not stay resident for the program's lifetime.
const RETAINED_UNITS: usize = 1 << 16;

/// Subject buffers; `buffer` arguments are taken modulo this.
const SUBJECT_BUFFERS: usize = 4;

const FLAG_IGNORE_CASE: u32 = 1;
const FLAG_MULTILINE: u32 = 2;
const FLAG_DOT_ALL: u32 = 4;
const FLAG_UNICODE: u32 = 8;
const FLAG_UNICODE_SETS: u32 = 16;

struct Entry {
    id: u64,
    hash: u32,
    flags: u32,
    pattern: Box<[u16]>,
    regex: Regex,
    used: u64,
    /// Bytes counted against CACHE_BYTES.
    size: usize,
}

/// A pattern that `fs_regex_validate` parsed: its parse tree, to finish
/// compiling (optimize and emit) on the first `fs_regex_compile` without
/// parsing again. Afterwards only small patterns keep a validation entry.
/// The tree's type is private to regress, so the entry keeps the
/// finishing step as a closure.
struct Parsed {
    hash: u32,
    flags: u32,
    pattern: Box<[u16]>,
    finish: Option<Box<dyn FnOnce() -> Regex>>,
    /// The program's handle once compiled (0 before).
    compiled: u64,
    used: u64,
}

/// Validated patterns kept: a page's dynamic constructions, and the
/// repeated `new RegExp(p)` of one pattern, validate once.
const PARSED_SLOTS: usize = 32;

struct State {
    parsed: Vec<Option<Parsed>>,
    input: Vec<u16>,
    /// Four subject buffers, so that matches can alternate between long
    /// subjects (a tokenizer's source text) and short ones without copying
    /// the long ones again; the runtime chooses which to replace.
    subjects: [Vec<u16>; SUBJECT_BUFFERS],
    output: Vec<u16>,
    captures: Vec<i32>,
    /// The backtracker's vectors, reused by every match.
    scratch: ExecScratch,
    slots: Vec<Option<Entry>>,
    /// The sum of the cached entries' sizes.
    bytes: usize,
    serial: u64,
    clock: u64,
}

struct Global(UnsafeCell<Option<State>>);
// SAFETY: wasm32-unknown-unknown without the atomics feature is single-threaded.
unsafe impl Sync for Global {}
static STATE: Global = Global(UnsafeCell::new(None));

/// The engine's state; the first call creates it out of line, so that every
/// export's common path is one load and test.
#[inline(always)]
fn state() -> &'static mut State {
    // SAFETY: single-threaded, and no exported function re-enters another.
    let state = unsafe { &mut *STATE.0.get() };
    match state {
        Some(state) => state,
        None => create_state(),
    }
}

#[cold]
#[inline(never)]
fn create_state() -> &'static mut State {
    // SAFETY: as in `state`.
    let state = unsafe { &mut *STATE.0.get() };
    regress::set_backtrack_limit(DEFAULT_BACKTRACK_LIMIT);
    state.get_or_insert_with(|| State {
        parsed: (0..PARSED_SLOTS).map(|_| None).collect(),
        input: Vec::new(),
        subjects: [const { Vec::new() }; SUBJECT_BUFFERS],
        output: Vec::new(),
        captures: Vec::new(),
        scratch: ExecScratch::default(),
        slots: (0..CACHE_SLOTS).map(|_| None).collect(),
        bytes: 0,
        serial: 0,
        clock: 0,
    })
}

/// Size `buffer` to `units` code units without initializing them; the caller
/// overwrites every unit before use. Null when the budget cannot hold them
/// (the buffer is then empty).
fn prepare(buffer: &mut Vec<u16>, units: usize) -> *mut u16 {
    if buffer.capacity() > RETAINED_UNITS && units.saturating_mul(4) < buffer.capacity() {
        *buffer = Vec::new();
    }
    buffer.clear();
    if buffer.try_reserve_exact(units).is_err() {
        *buffer = Vec::new();
        return core::ptr::null_mut();
    }
    // SAFETY: u16 has no invalid representations and the capacity suffices.
    unsafe { buffer.set_len(units) };
    buffer.as_mut_ptr()
}

/// The slot of a live handle, marked as recently used.
#[inline(always)]
fn lookup(state: &mut State, id: i64) -> Option<usize> {
    let id = u64::try_from(id).ok().filter(|&id| id != 0)?;
    let slot = ((id - 1) % CACHE_SLOTS) as usize;
    state.clock += 1;
    let clock = state.clock;
    match &mut state.slots[slot] {
        Some(entry) if entry.id == id => {
            entry.used = clock;
            Some(slot)
        }
        _ => None,
    }
}

fn write_output(output: &mut Vec<u16>, text: &str) {
    output.clear();
    output.extend(text.encode_utf16());
}

/// Set the heap budget and the backtrack stack's limit, in bytes; 0 keeps
/// a limit. A budget below what is already allocated only refuses further
/// allocations.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_set_limits(memory: u32, backtrack: u32) {
    // Creating the state sets the default backtrack limit first.
    state();
    if memory != 0 {
        // SAFETY: as in Budget.
        unsafe { LIMIT = (memory as usize).max(1 << 20) };
    }
    if backtrack != 0 {
        regress::set_backtrack_limit(backtrack as usize);
    }
}

/// The scratch buffer for a pattern or other input of `units` code units.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_input(units: u32) -> *mut u16 {
    let state = state();
    prepare(&mut state.input, units as usize)
}

/// Subject buffer `buffer` (0 to 3), sized for a subject string of `units`
/// code units. It keeps its contents until the next call for the same
/// buffer, so repeated matches against one subject need not copy it again.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_subject(buffer: u32, units: u32) -> *mut u16 {
    let state = state();
    prepare(&mut state.subjects[buffer as usize % SUBJECT_BUFFERS], units as usize)
}

/// The text produced by the last call that reports one.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_output() -> *const u16 {
    state().output.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_output_length() -> u32 {
    state().output.len() as u32
}

/// Capture offsets of the last successful match: start and end of the whole
/// match, then of each group, with -1 for groups that did not participate.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_captures() -> *const i32 {
    state().captures.as_ptr()
}

/// FNV-1a of a pattern and its flags, compared before the patterns.
fn pattern_hash(pattern: &[u16], flags: u32) -> u32 {
    let mut hash = 0x811c_9dc5u32 ^ flags;
    for &unit in pattern {
        hash = (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193);
    }
    hash
}

/// Look up a compiled program by source and mark it recently used.
fn cached_program(slots: &mut [Option<Entry>], pattern: &[u16], hash: u32, flags: u32, clock: u64) -> Option<i64> {
    for entry in slots.iter_mut().flatten() {
        if entry.hash == hash && entry.flags == flags && *entry.pattern == *pattern {
            entry.used = clock;
            return Some(entry.id as i64);
        }
    }
    None
}

/// The least recently used entry's slot, if any.
fn oldest(slots: &[Option<Entry>]) -> Option<usize> {
    let mut found: Option<(usize, u64)> = None;
    for (index, entry) in slots.iter().enumerate() {
        if let Some(entry) = entry {
            if found.is_none_or(|(_, used)| entry.used < used) {
                found = Some((index, entry.used));
            }
        }
    }
    found.map(|(index, _)| index)
}

fn parse_options(flags: u32) -> Flags {
    Flags {
        icase: flags & FLAG_IGNORE_CASE != 0,
        multiline: flags & FLAG_MULTILINE != 0,
        dot_all: flags & FLAG_DOT_ALL != 0,
        unicode: flags & FLAG_UNICODE != 0,
        unicode_sets: flags & FLAG_UNICODE_SETS != 0,
        no_opt: false,
    }
}

/// Without u or v, a pattern is a sequence of code units; surrogate pairs
/// form one character only in Unicode mode. One iterator type keeps a
/// single instance of the generic parser in the module.
fn code_points(pattern: &[u16], flags: u32) -> Vec<u32> {
    if flags & (FLAG_UNICODE | FLAG_UNICODE_SETS) != 0 {
        char::decode_utf16(pattern.iter().copied())
            .map(|unit| unit.map_or_else(|lone| u32::from(lone.unpaired_surrogate()), u32::from))
            .collect()
    } else {
        pattern.iter().map(|&unit| u32::from(unit)).collect()
    }
}

/// Check the pattern in the input buffer without compiling it: the parse
/// that `fs_regex_compile` starts with, whose errors are the only ones it
/// reports. Returns the handle of the pattern's program when it is already
/// compiled (as `fs_regex_compile` would), -1 for a valid pattern not yet
/// compiled, or 0 with the same SyntaxError message in the output buffer.
/// The runtime compiles a validated pattern on its first run (lazy RegExp
/// compilation, docs/regexp-engine.md).
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_validate(units: u32, flags: u32) -> i64 {
    let state = state();
    let pattern = &state.input[..units as usize];
    let hash = pattern_hash(pattern, flags);
    state.clock += 1;
    let clock = state.clock;
    // Large patterns transfer their source to the program cache when
    // compiled. For ordinary patterns keep validation in the small cache:
    // a scan of 1024 slots would cost a new pattern as much as its parse.
    if pattern.len() > RETAINED_UNITS
        && let Some(id) = cached_program(&mut state.slots, pattern, hash, flags, clock)
    {
        return id;
    }
    let mut known = None;
    for entry in state.parsed.iter_mut().flatten() {
        if entry.hash == hash && entry.flags == flags && *entry.pattern == *pattern {
            entry.used = clock;
            known = Some(entry.compiled);
            break;
        }
    }
    if let Some(compiled) = known {
        // Its program, while the cache still holds it; else compile again
        // on first use.
        if compiled != 0 && lookup(state, compiled as i64).is_some() {
            return compiled as i64;
        }
        return -1;
    }
    let points = code_points(pattern, flags);
    let options = parse_options(flags);
    match regress::backends::try_parse(points.iter().copied(), options) {
        Ok(mut tree) => {
            let finish: Box<dyn FnOnce() -> Regex> = Box::new(move || {
                if !options.no_opt {
                    regress::backends::optimize(&mut tree);
                }
                Regex::from(regress::backends::emit(&tree))
            });
            let slot = match state.parsed.iter().position(Option::is_none) {
                Some(slot) => slot,
                None => {
                    let mut oldest = 0;
                    for (index, entry) in state.parsed.iter().enumerate() {
                        if entry.as_ref().map_or(0, |e| e.used) < state.parsed[oldest].as_ref().map_or(0, |e| e.used) {
                            oldest = index;
                        }
                    }
                    oldest
                }
            };
            let pattern = pattern.into();
            state.parsed[slot] = Some(Parsed { hash, flags, pattern, finish: Some(finish), compiled: 0, used: clock });
            -1
        }
        Err(error) => {
            write_output(&mut state.output, &format!("Invalid regular expression: {error}"));
            0
        }
    }
}

/// Compile the pattern in the input buffer. Returns a positive handle, or 0
/// with the SyntaxError message in the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_compile(units: u32, flags: u32) -> i64 {
    let state = state();
    let pattern = &state.input[..units as usize];
    let hash = pattern_hash(pattern, flags);
    state.clock += 1;
    let clock = state.clock;
    if let Some(id) = cached_program(&mut state.slots, pattern, hash, flags, clock) {
        return id;
    }
    // A program over budget occupies the cache alone. After a miss we
    // must evict it anyway, so release it before allocating the next
    // program's parse tree and instructions.
    if state.bytes > CACHE_BYTES && let Some(slot) = oldest(&state.slots) {
        state.bytes -= state.slots[slot].take().unwrap().size;
    }
    // A validated pattern's parse tree, if it is still kept.
    let mut finish = None;
    let mut parsed_slot = None;
    for (index, entry) in state.parsed.iter_mut().enumerate() {
        if let Some(entry) = entry {
            if entry.hash == hash && entry.flags == flags && *entry.pattern == *pattern {
                finish = entry.finish.take();
                parsed_slot = Some(index);
                break;
            }
        }
    }
    let compiled = match finish {
        Some(finish) => Ok(finish()),
        None => {
            let points = code_points(pattern, flags);
            Regex::from_unicode(points.iter().copied(), parse_options(flags))
        }
    };
    let regex = match compiled {
        Ok(regex) => regex,
        Err(error) => {
            write_output(&mut state.output, &format!("Invalid regular expression: {error}"));
            return 0;
        }
    };
    let size = regex.program_size() + 2 * pattern.len() + core::mem::size_of::<Entry>();
    // Evict least recently used programs while the new one would exceed the
    // byte budget; one program alone may exceed it.
    while state.bytes + size > CACHE_BYTES {
        let Some(slot) = oldest(&state.slots) else { break };
        state.bytes -= state.slots[slot].take().unwrap().size;
    }
    let slot = match state.slots.iter().position(Option::is_none) {
        Some(slot) => slot,
        None => {
            let slot = oldest(&state.slots).unwrap();
            state.bytes -= state.slots[slot].take().unwrap().size;
            slot
        }
    };
    state.serial += 1;
    let id = state.serial * CACHE_SLOTS + slot as u64 + 1;
    // Move large sources out of the validation cache so a second copy
    // cannot outlive the compiled program.
    let pattern = if pattern.len() > RETAINED_UNITS && let Some(index) = parsed_slot.take() {
        state.parsed[index].take().unwrap().pattern
    } else {
        pattern.into()
    };
    state.bytes += size;
    state.slots[slot] = Some(Entry { id, hash, flags, pattern, regex, used: clock, size });
    if let Some(index) = parsed_slot {
        if let Some(entry) = &mut state.parsed[index] {
            entry.compiled = id;
        }
    }
    id as i64
}

/// The number of capture groups, or -1 when the handle was evicted.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_group_count(id: i64) -> i32 {
    let state = state();
    match lookup(state, id) {
        Some(slot) => state.slots[slot].as_ref().unwrap().regex.capture_group_count() as i32,
        None => -1,
    }
}

/// Write each group's name to the output buffer as a length followed by its
/// code units. Returns 1 when the pattern has named groups, 0 when it has
/// none, and -1 when the handle was evicted.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_group_names(id: i64) -> i32 {
    let state = state();
    let Some(slot) = lookup(state, id) else {
        return -1;
    };
    let names = state.slots[slot].as_ref().unwrap().regex.capture_group_names();
    if names.is_empty() {
        return 0;
    }
    let output = &mut state.output;
    output.clear();
    for name in names {
        let start = output.len();
        output.push(0);
        output.extend(name.encode_utf16());
        output[start] = (output.len() - start - 1) as u16;
    }
    1
}

/// Match the `units` code units of subject buffer `buffer` (0 to 3) that
/// begin at unit `base`, from `start`: a subject that is a slice of the one
/// copied. Returns 1 with the offsets (relative to `base`) in the capture
/// buffer, 0 for no match, -1 when the handle was evicted, and -2 when the
/// backtrack stack reached its limit (or the budget could not hold it).
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_exec(id: i64, buffer: u32, base: u32, units: u32, start: u32, sticky: u32) -> i32 {
    let state = state();
    let Some(slot) = lookup(state, id) else {
        return -1;
    };
    let entry = state.slots[slot].as_ref().unwrap();
    let count = 2 * (entry.regex.capture_group_count() + 1);
    let captures = &mut state.captures;
    if captures.len() < count {
        captures.resize(count, -1);
    }
    let subject = &state.subjects[buffer as usize % SUBJECT_BUFFERS][base as usize..(base + units) as usize];
    match entry.regex.exec_utf16_with(&mut state.scratch, subject, start as usize, sticky != 0, &mut captures[..count]) {
        Some(found) => i32::from(found),
        None => -2,
    }
}

/// Matches written by one `fs_regex_exec_all` call at most.
const BATCH_LIMIT: u32 = 1024;

/// The matches of a global loop over subject buffer `buffer`'s `units`
/// units from `base`, from `start`, in one call (`Regex::exec_utf16_all`):
/// up to `max` (at most 1,024) matches' offsets, a stride of
/// `2 * (groups + 1)` each, in the capture buffer. `flags`: 1 sticky,
/// 2 advance past empty matches by code point, 4 [@@split]'s loop. Returns
/// the count (fewer than `max` when the loop ended), -1 when the handle
/// was evicted, -2 when the backtrack stack reached its limit.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_exec_all(id: i64, buffer: u32, base: u32, units: u32, start: u32, flags: u32, max: u32) -> i32 {
    let state = state();
    let Some(slot) = lookup(state, id) else {
        return -1;
    };
    let entry = state.slots[slot].as_ref().unwrap();
    let stride = 2 * (entry.regex.capture_group_count() + 1);
    let room = max.clamp(1, BATCH_LIMIT) as usize * stride;
    let captures = &mut state.captures;
    if captures.len() < room {
        if captures.try_reserve(room - captures.len()).is_err() {
            return -2;
        }
        captures.resize(room, -1);
    }
    let subject = &state.subjects[buffer as usize % SUBJECT_BUFFERS][base as usize..(base + units) as usize];
    match entry.regex.exec_utf16_all(
        &mut state.scratch,
        subject,
        start as usize,
        flags & 1 != 0,
        flags & 2 != 0,
        flags & 4 != 0,
        &mut captures[..room],
    ) {
        Some(count) => count as i32,
        None => -2,
    }
}
