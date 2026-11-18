//! The ECMA-402 engine linked into programs that can reach Intl
//! (docs/intl.md).
//!
//! It is built for `wasm32-unknown-unknown` (scripts/build-intl.sh) and
//! linked by `src/regex_engine.rs` into the placeholder memory and stubs that
//! src/intl.rs declares. The runtime's JavaScript layer (src/intl.js) does
//! everything a program can observe in the specification's order (option
//! reading, conversions, object creation) and enters the engine with
//! `call(op, ...operands)`:
//!
//! - operands are 64-bit slots in the I/O area: numbers as themselves,
//!   strings as the index of a UTF-16 text slot (`fs_intl_text`), booleans as
//!   0 or 1, undefined as NaN;
//! - `fs_intl_call(op, count)` returns a code: 0 undefined, 1 a number in the
//!   first result slot, 2 the output text, 3 a boolean in the first result
//!   slot, -1 a RangeError and -2 a TypeError whose message is the output.
//!
//! The engine links no locale data: every ICU4X payload comes from the host
//! (`provider.rs`), and so do the locale services (`host.rs`).

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

mod collator;
mod datetime;
mod displaynames;
mod host;
mod list;
mod locale;
mod number;
mod parts;
mod provider;
mod relative;
mod segmenter;

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

// icu_plurals' public packed-category decoding API currently requires its
// export feature (and std). The release profile aborts on panic; no OS APIs
// or data are imported by the pruned guest. See intl-number-styles.md.


/// Single-threaded global state (wasm32 without atomics).
pub(crate) struct Global<T>(pub(crate) UnsafeCell<T>);
// SAFETY: wasm32-unknown-unknown without the atomics feature is single-threaded,
// and no export re-enters another.
unsafe impl<T> Sync for Global<T> {}

impl<T> Global<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }
    #[allow(clippy::mut_from_ref)]
    pub(crate) fn get(&self) -> &mut T {
        // SAFETY: see above; callers never hold two references at once.
        unsafe { &mut *self.0.get() }
    }
}

/// Operand and result slots.
const SLOTS: usize = 64;
/// The I/O area: operands, then results (the runtime reads results at +512).
#[repr(C)]
struct Io {
    operands: [f64; SLOTS],
    results: [f64; SLOTS],
}

static IO: Global<Io> = Global::new(Io { operands: [0.0; SLOTS], results: [0.0; SLOTS] });
static TEXTS: Global<Vec<Vec<u16>>> = Global::new(Vec::new());
static OUTPUT: Global<Vec<u16>> = Global::new(Vec::new());

/// Text buffers larger than this shrink again when a smaller one follows.
const RETAINED_UNITS: usize = 1 << 16;

/// The I/O area's address; results start 512 bytes after it.
#[unsafe(no_mangle)]
pub extern "C" fn fs_intl_io() -> *mut f64 {
    IO.get().operands.as_mut_ptr()
}

/// Reserve text slot `slot` for `length` UTF-16 units and return its address.
#[unsafe(no_mangle)]
pub extern "C" fn fs_intl_text(slot: u32, length: u32) -> *mut u16 {
    let texts = TEXTS.get();
    let slot = slot as usize;
    if texts.len() <= slot {
        texts.resize_with(slot + 1, Vec::new);
    }
    let text = &mut texts[slot];
    if text.capacity() > RETAINED_UNITS && (length as usize) * 4 < text.capacity() {
        *text = Vec::new();
    }
    text.clear();
    text.resize(length as usize, 0);
    text.as_mut_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn fs_intl_output() -> *const u16 {
    OUTPUT.get().as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn fs_intl_output_length() -> u32 {
    OUTPUT.get().len() as u32
}

/// An operation's result.
#[allow(dead_code)]
pub(crate) enum Value {
    Undefined,
    Number(f64),
    Text(String),
    Boolean(bool),
}

/// An operation's failure: the error type and message.
pub(crate) enum Error {
    Range(&'static str),
    Type(&'static str),
}

pub(crate) type Result<T> = core::result::Result<T, Error>;

/// The operands of one call.
pub(crate) struct Args {
    count: usize,
}

impl Args {
    fn slot(&self, index: usize) -> f64 {
        if index < self.count { IO.get().operands[index] } else { f64::NAN }
    }

    /// Operand `index` as a number (NaN for undefined).
    #[allow(dead_code)]
    pub(crate) fn number(&self, index: usize) -> f64 {
        self.slot(index)
    }

    /// Operand `index` as a small integer; undefined is `default`.
    pub(crate) fn int(&self, index: usize, default: i32) -> i32 {
        let value = self.slot(index);
        if value.is_nan() { default } else { value as i32 }
    }

    /// Operand `index` as a string, or `None` for undefined.
    pub(crate) fn text(&self, index: usize) -> Option<String> {
        let value = self.slot(index);
        if value.is_nan() {
            return None;
        }
        let units = TEXTS.get().get(value as usize)?;
        Some(char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or('\u{FFFD}')).collect())
    }

    /// Operand `index` as a string; undefined is empty.
    pub(crate) fn string(&self, index: usize) -> String {
        self.text(index).unwrap_or_default()
    }

    /// Operand `index`'s UTF-16 code units, unpaired surrogates included
    /// (empty for undefined).
    pub(crate) fn units(&self, index: usize) -> &'static [u16] {
        let value = self.slot(index);
        if value.is_nan() {
            return &[];
        }
        TEXTS.get().get(value as usize).map_or(&[], |units| units.as_slice())
    }
}

fn write_output(text: &str) {
    let output = OUTPUT.get();
    output.clear();
    output.extend(text.encode_utf16());
}

// These entry points are the roots for the loader's independently compiled
// modules. The whole-module linker still calls the same dispatcher.
macro_rules! component {
    ($name:ident, $operations:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(op: u32, count: u32) -> i32 {
            let args = Args { count: (count as usize).min(SLOTS) };
            return_result($operations(op, &args))
        }
    };
}

component!(fs_intl_locale_basic, locale::basic);
component!(fs_intl_number, number::call);
component!(fs_intl_datetime, datetime::call);
component!(fs_intl_collator, collator::call);
component!(fs_intl_list, list::call);
component!(fs_intl_relative, relative::call);
component!(fs_intl_displaynames, displaynames::call);
component!(fs_intl_segmenter, segmenter::call);
component!(fs_intl_locale_info, locale::information);
component!(fs_intl_values, locale::values);
component!(fs_intl_duration, locale::duration);

#[unsafe(no_mangle)]
pub extern "C" fn fs_intl_call(op: u32, count: u32) -> i32 {
    match op {
        100..=199 => fs_intl_number(op, count),
        200..=299 => fs_intl_datetime(op, count),
        300..=399 => fs_intl_collator(op, count),
        400..=499 => fs_intl_list(op, count),
        500..=599 => fs_intl_relative(op, count),
        600..=699 => fs_intl_displaynames(op, count),
        700..=799 => fs_intl_segmenter(op, count),
        12..=16 | 18 => fs_intl_locale_info(op, count),
        19 => fs_intl_values(op, count),
        20 => fs_intl_duration(op, count),
        _ => fs_intl_locale_basic(op, count),
    }
}

fn return_result(result: Result<Value>) -> i32 {
    match result {
        Ok(Value::Undefined) => 0,
        Ok(Value::Number(value)) => {
            IO.get().results[0] = value;
            1
        }
        Ok(Value::Text(text)) => {
            write_output(&text);
            2
        }
        Ok(Value::Boolean(value)) => {
            IO.get().results[0] = if value { 1.0 } else { 0.0 };
            3
        }
        Err(Error::Range(message)) => {
            write_output(message);
            -1
        }
        Err(Error::Type(message)) => {
            write_output(message);
            -2
        }
    }
}
