//! Unicode normalization for compiled programs.
//!
//! This crate is built for `wasm32-unknown-unknown` and statically linked
//! into a program's Wasm GC module by `src/regex_engine.rs` when the program
//! can reach `String.prototype.normalize` or `localeCompare`
//! (docs/string-normalize.md). It has its own linear memory; generated code
//! copies UTF-16 code units in and out through the buffers below. The data is
//! ICU4X's compiled normalizer data (Unicode 17), borrowed in place: nothing
//! is decoded at start-up.
//!
//! The module is single-threaded, so the state lives in one `static`.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::vec::Vec;
use core::cell::UnsafeCell;
use icu_normalizer::{ComposingNormalizer, DecomposingNormalizer};

// The standard library's panic and formatting machinery cost 18 KB of the
// module; dlmalloc, the allocator std uses on this target, is all it needs.
#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[cfg(all(target_arch = "wasm32", not(test)))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

pub const NFC: u32 = 0;
pub const NFD: u32 = 1;
pub const NFKC: u32 = 2;
pub const NFKD: u32 = 3;

/// Buffers larger than this shrink again once a much smaller input follows,
/// so one long string does not stay resident for the program's lifetime.
const RETAINED_UNITS: usize = 1 << 16;
/// The longest string the runtime can represent.
const MAX_UNITS: usize = (1 << 30) - 1;

struct State {
    input: Vec<u16>,
    output: Vec<u16>,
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
        output: Vec::new(),
    })
}

/// Size `buffer` to `units` code units without initializing them; the caller
/// overwrites every unit before use.
fn prepare(buffer: &mut Vec<u16>, units: usize) -> *mut u16 {
    shrink(buffer, units);
    buffer.clear();
    buffer.reserve_exact(units);
    // SAFETY: u16 has no invalid representations and the capacity suffices.
    unsafe { buffer.set_len(units) };
    buffer.as_mut_ptr()
}

fn shrink(buffer: &mut Vec<u16>, units: usize) {
    if buffer.capacity() > RETAINED_UNITS && units.saturating_mul(4) < buffer.capacity() {
        *buffer = Vec::new();
    }
}

/// The characters of well-formed UTF-16 up to the next unpaired surrogate,
/// which stays unconsumed.
struct Run<'a> {
    units: &'a [u16],
    position: usize,
}

impl Iterator for Run<'_> {
    type Item = char;

    #[inline]
    fn next(&mut self) -> Option<char> {
        let unit = *self.units.get(self.position)?;
        if !(0xD800..0xE000).contains(&unit) {
            self.position += 1;
            // SAFETY: not a surrogate, so a Unicode scalar value.
            return Some(unsafe { char::from_u32_unchecked(u32::from(unit)) });
        }
        if unit < 0xDC00 {
            if let Some(&low) = self.units.get(self.position + 1) {
                if (0xDC00..0xE000).contains(&low) {
                    self.position += 2;
                    let point =
                        0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                    // SAFETY: a surrogate pair encodes a scalar value up to U+10FFFF.
                    return Some(unsafe { char::from_u32_unchecked(point) });
                }
            }
        }
        None
    }
}

/// Receives normalized text as UTF-16. While the text equals a prefix of the
/// source nothing is stored, so text that is already normalized allocates
/// nothing; the first difference copies the matching prefix into `out`.
struct Sink<'a> {
    source: &'a [u16],
    out: &'a mut Vec<u16>,
    matched: usize,
    diverged: bool,
    overflow: bool,
}

impl Sink<'_> {
    #[inline]
    fn unit(&mut self, unit: u16) {
        if !self.diverged {
            if self.source.get(self.matched) == Some(&unit) {
                self.matched += 1;
                return;
            }
            self.diverged = true;
            self.out.clear();
            self.out.extend_from_slice(&self.source[..self.matched]);
        }
        if self.out.len() == self.out.capacity() {
            let grow = self.out.len().max(64);
            if self.out.len() >= MAX_UNITS || self.out.try_reserve(grow).is_err() {
                self.overflow = true;
                return;
            }
        }
        self.out.push(unit);
    }

    #[inline]
    fn character(&mut self, c: char) {
        let mut units = [0u16; 2];
        for &unit in c.encode_utf16(&mut units).iter() {
            self.unit(unit);
        }
    }

    fn characters(&mut self, text: impl Iterator<Item = char>) {
        for c in text {
            self.character(c);
            if self.overflow {
                return;
            }
        }
    }
}

/// Where a normalization ended up.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The text is already in the requested form.
    Unchanged,
    /// The normalized text is in the output vector.
    Changed,
    /// The result would exceed the longest representable string.
    TooLong,
}

/// Normalize `source` to `form`, writing the result to `out` unless the text
/// is already normalized. An unpaired surrogate is its own starter and
/// passes through unchanged, so the text is normalized in runs between them.
pub fn normalize(source: &[u16], form: u32, out: &mut Vec<u16>) -> Outcome {
    let mut sink = Sink {
        source,
        out,
        matched: 0,
        diverged: false,
        overflow: false,
    };
    let mut run = Run {
        units: source,
        position: 0,
    };
    loop {
        match form {
            NFC => sink.characters(ComposingNormalizer::new_nfc().normalize_iter(&mut run)),
            NFKC => sink.characters(ComposingNormalizer::new_nfkc().normalize_iter(&mut run)),
            NFD => sink.characters(DecomposingNormalizer::new_nfd().normalize_iter(&mut run)),
            _ => sink.characters(DecomposingNormalizer::new_nfkd().normalize_iter(&mut run)),
        }
        if sink.overflow {
            return Outcome::TooLong;
        }
        let Some(&lone) = source.get(run.position) else {
            break;
        };
        sink.unit(lone);
        run.position += 1;
    }
    if sink.overflow {
        Outcome::TooLong
    } else if !sink.diverged && sink.matched == source.len() {
        Outcome::Unchanged
    } else {
        if !sink.diverged {
            // The normalized text is a proper prefix of the source.
            sink.out.clear();
            sink.out.extend_from_slice(&source[..sink.matched]);
        }
        Outcome::Changed
    }
}

/// The first `units` input units, to be filled by the caller.
#[unsafe(no_mangle)]
pub extern "C" fn fs_norm_input(units: u32) -> *mut u16 {
    prepare(&mut state().input, units as usize)
}

/// The normalized text of the last `fs_norm_normalize` that changed it.
#[unsafe(no_mangle)]
pub extern "C" fn fs_norm_output() -> *const u16 {
    state().output.as_ptr()
}

/// Normalize the first `units` input units. Returns -1 when they are already
/// in `form`, the length of the normalized text in the output buffer
/// otherwise, and -2 when that text would be too long to represent.
#[unsafe(no_mangle)]
pub extern "C" fn fs_norm_normalize(units: u32, form: u32) -> i32 {
    let state = state();
    shrink(&mut state.output, units as usize);
    match normalize(&state.input[..units as usize], form, &mut state.output) {
        Outcome::Unchanged => -1,
        Outcome::Changed => state.output.len() as i32,
        Outcome::TooLong => -2,
    }
}

/// Compare the canonical decompositions (NFD) of the two strings that make up
/// the first `total` input units, the first `first` units and the rest, by
/// code unit. Returns -1, 0 or 1, and -2 when a decomposition would be too
/// long to represent.
#[unsafe(no_mangle)]
pub extern "C" fn fs_norm_compare(first: u32, total: u32) -> i32 {
    let state = state();
    let (left, right) = state.input[..total as usize].split_at(first as usize);
    let mut scratch = Vec::new();
    let output = &mut state.output;
    shrink(output, total as usize);
    let left = match normalize(left, NFD, output) {
        Outcome::Unchanged => left,
        Outcome::Changed => &output[..],
        Outcome::TooLong => return -2,
    };
    let right = match normalize(right, NFD, &mut scratch) {
        Outcome::Unchanged => right,
        Outcome::Changed => &scratch[..],
        Outcome::TooLong => return -2,
    };
    match left.cmp(right) {
        core::cmp::Ordering::Less => -1,
        core::cmp::Ordering::Equal => 0,
        core::cmp::Ordering::Greater => 1,
    }
}

#[cfg(test)]
mod tests;
