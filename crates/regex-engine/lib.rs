//! The ECMAScript regular expression engine embedded in compiled programs.
//!
//! This crate is built for `wasm32-unknown-unknown` and statically linked
//! into each program's Wasm GC module by `src/regex_engine.rs`, which gives
//! the engine its own linear memory. Generated code exchanges UTF-16 code
//! units and capture offsets with it through the buffers below; see
//! docs/regexp-engine.md for the protocol.
//!
//! The module is single-threaded, so the state lives in one `static`.

use regress::{Flags, Regex};
use std::cell::UnsafeCell;

/// Compiled programs that stay cached. A handle whose program was evicted is
/// reported as such, and the caller recompiles from the retained source.
const CACHE_SLOTS: u64 = 64;
/// Buffers larger than this shrink again once a much smaller input follows,
/// so one long subject does not stay resident for the program's lifetime.
const RETAINED_UNITS: usize = 1 << 16;

const FLAG_IGNORE_CASE: u32 = 1;
const FLAG_MULTILINE: u32 = 2;
const FLAG_DOT_ALL: u32 = 4;
const FLAG_UNICODE: u32 = 8;
const FLAG_UNICODE_SETS: u32 = 16;

struct Entry {
    id: u64,
    flags: u32,
    pattern: Box<[u16]>,
    regex: Regex,
    used: u64,
}

struct State {
    input: Vec<u16>,
    /// Two subject buffers, so that matches can alternate between a long
    /// subject (a tokenizer's source text) and short ones without copying
    /// the long one again.
    subjects: [Vec<u16>; 2],
    output: Vec<u16>,
    captures: Vec<i32>,
    slots: Vec<Option<Entry>>,
    serial: u64,
    clock: u64,
}

struct Global(UnsafeCell<Option<State>>);
// SAFETY: wasm32-unknown-unknown without the atomics feature is single-threaded.
unsafe impl Sync for Global {}
static STATE: Global = Global(UnsafeCell::new(None));

fn state() -> &'static mut State {
    // SAFETY: single-threaded, and no exported function re-enters another.
    let state = unsafe { &mut *STATE.0.get() };
    state.get_or_insert_with(|| State {
        input: Vec::new(),
        subjects: [Vec::new(), Vec::new()],
        output: Vec::new(),
        captures: Vec::new(),
        slots: (0..CACHE_SLOTS).map(|_| None).collect(),
        serial: 0,
        clock: 0,
    })
}

/// Size `buffer` to `units` code units without initializing them; the caller
/// overwrites every unit before use.
fn prepare(buffer: &mut Vec<u16>, units: usize) -> *mut u16 {
    if buffer.capacity() > RETAINED_UNITS && units.saturating_mul(4) < buffer.capacity() {
        *buffer = Vec::new();
    }
    buffer.clear();
    buffer.reserve_exact(units);
    // SAFETY: u16 has no invalid representations and the capacity suffices.
    unsafe { buffer.set_len(units) };
    buffer.as_mut_ptr()
}

/// The slot of a live handle, marked as recently used.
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

/// The scratch buffer for a pattern or other input of `units` code units.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_input(units: u32) -> *mut u16 {
    let state = state();
    prepare(&mut state.input, units as usize)
}

/// Subject buffer `buffer` (0 or 1), sized for a subject string of `units`
/// code units. It keeps its contents until the next call for the same
/// buffer, so repeated matches against one subject need not copy it again.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_subject(buffer: u32, units: u32) -> *mut u16 {
    let state = state();
    prepare(&mut state.subjects[(buffer & 1) as usize], units as usize)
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

/// Compile the pattern in the input buffer. Returns a positive handle, or 0
/// with the SyntaxError message in the output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn fs_regex_compile(units: u32, flags: u32) -> i64 {
    let state = state();
    let pattern = &state.input[..units as usize];
    state.clock += 1;
    let clock = state.clock;
    for entry in state.slots.iter_mut().flatten() {
        if entry.flags == flags && *entry.pattern == *pattern {
            entry.used = clock;
            return entry.id as i64;
        }
    }
    let unicode = flags & (FLAG_UNICODE | FLAG_UNICODE_SETS) != 0;
    let options = Flags {
        icase: flags & FLAG_IGNORE_CASE != 0,
        multiline: flags & FLAG_MULTILINE != 0,
        dot_all: flags & FLAG_DOT_ALL != 0,
        unicode: flags & FLAG_UNICODE != 0,
        unicode_sets: flags & FLAG_UNICODE_SETS != 0,
        no_opt: false,
    };
    // Without u or v, a pattern is a sequence of code units; surrogate pairs
    // form one character only in Unicode mode. One iterator type keeps a
    // single instance of the generic parser in the module.
    let points: Vec<u32> = if unicode {
        char::decode_utf16(pattern.iter().copied())
            .map(|unit| unit.map_or_else(|lone| u32::from(lone.unpaired_surrogate()), u32::from))
            .collect()
    } else {
        pattern.iter().map(|&unit| u32::from(unit)).collect()
    };
    let compiled = Regex::from_unicode(points.iter().copied(), options);
    let regex = match compiled {
        Ok(regex) => regex,
        Err(error) => {
            write_output(&mut state.output, &format!("Invalid regular expression: {error}"));
            return 0;
        }
    };
    let slot = match state.slots.iter().position(Option::is_none) {
        Some(slot) => slot,
        None => {
            let mut oldest = 0;
            for (index, entry) in state.slots.iter().enumerate() {
                if entry.as_ref().unwrap().used < state.slots[oldest].as_ref().unwrap().used {
                    oldest = index;
                }
            }
            oldest
        }
    };
    state.serial += 1;
    let id = state.serial * CACHE_SLOTS + slot as u64 + 1;
    let pattern = pattern.into();
    state.slots[slot] = Some(Entry { id, flags, pattern, regex, used: clock });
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

/// Match the `units` code units of subject buffer `buffer` (0 or 1) that
/// begin at unit `base`, from `start`: a subject that is a slice of the one
/// copied. Returns 1 with the offsets (relative to `base`) in the capture
/// buffer, 0 for no match, and -1 when the handle was evicted.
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
    let subject = &state.subjects[(buffer & 1) as usize][base as usize..(base + units) as usize];
    i32::from(entry.regex.exec_utf16(subject, start as usize, sticky != 0, &mut captures[..count]))
}
