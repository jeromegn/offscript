//! Temporal for compiled programs.
//!
//! This crate wraps [temporal_rs] for `wasm32-unknown-unknown`. It is
//! statically linked into a program's Wasm GC module by `src/regex_engine.rs`
//! when the program can reach `Temporal` (docs/temporal.md). It has its own
//! linear memory; the runtime calls [`fs_temporal_call`] with an operation
//! number after writing the operands to the I/O area ([`fs_temporal_io`]) and
//! text slots ([`fs_temporal_text`]).
//!
//! Operands are `f64`s. A Temporal object is written by the runtime as its
//! kind followed by its fields ([`Kind`]); a string as the index of the text
//! slot it was copied to; `undefined` as NaN. Each operation reads its
//! operands in order with an [`Args`] cursor and leaves one result, described
//! by the return value of `fs_temporal_call`:
//!
//! | Code | Result |
//! | ---: | --- |
//! | -1, -2 | a RangeError or TypeError whose message is the output text |
//! | 0 | undefined |
//! | 1 | the number `io[RESULTS]` |
//! | 2 | the output text, as a string |
//! | 3 | the boolean `io[RESULTS] != 0` |
//! | 4 | null |
//! | 5 + 16n | a Temporal object: kind `io[RESULTS]`, its n fields after it |
//! | 6 + 16n | an array of the n numbers from `io[RESULTS]` |
//!
//! The JavaScript layer (src/temporal.js) performs every observable step
//! (argument conversion, property bags, options) and passes plain values;
//! this crate does the calendar and time arithmetic, parsing and formatting.
//! The module is single-threaded, so the state lives in one `static`.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod ops;
mod zones;

use alloc::string::String;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use temporal_rs::error::ErrorKind;
use temporal_rs::TemporalError;

#[cfg(target_arch = "wasm32")]
#[global_allocator]
static ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[cfg(all(target_arch = "wasm32", not(test)))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

/// Operands occupy `io[0..RESULTS]`, results `io[RESULTS..]`.
pub const RESULTS: usize = 64;
const IO_SLOTS: usize = 96;
/// Text slots for string operands.
const TEXT_SLOTS: usize = 4;
/// Text buffers larger than this shrink again once a smaller input follows.
const RETAINED_UNITS: usize = 1 << 12;

/// The kinds of Temporal objects and the number of fields each record has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Kind {
    /// Epoch milliseconds (floored) and the nanoseconds within them.
    Instant = 1,
    /// Years through nanoseconds.
    Duration = 2,
    /// ISO year, month, day, calendar.
    PlainDate = 3,
    /// Hour through nanosecond.
    PlainTime = 4,
    /// ISO year through nanosecond, calendar.
    PlainDateTime = 5,
    /// ISO year, month, reference day, calendar.
    PlainYearMonth = 6,
    /// Reference ISO year, month, day, calendar.
    PlainMonthDay = 7,
    /// Epoch milliseconds and nanoseconds, time zone (kind, two ids),
    /// calendar.
    ZonedDateTime = 8,
}

impl Kind {
    pub const fn fields(self) -> usize {
        match self {
            Self::Instant => 2,
            Self::Duration => 10,
            Self::PlainDate | Self::PlainYearMonth | Self::PlainMonthDay => 4,
            Self::PlainTime => 6,
            Self::PlainDateTime => 10,
            Self::ZonedDateTime => 6,
        }
    }

    fn from_f64(value: f64) -> Option<Self> {
        Some(match value as i32 {
            1 => Self::Instant,
            2 => Self::Duration,
            3 => Self::PlainDate,
            4 => Self::PlainTime,
            5 => Self::PlainDateTime,
            6 => Self::PlainYearMonth,
            7 => Self::PlainMonthDay,
            8 => Self::ZonedDateTime,
            _ => return None,
        })
    }
}

struct State {
    io: [f64; IO_SLOTS],
    text: [Vec<u16>; TEXT_SLOTS],
    output: Vec<u16>,
}

struct Global(UnsafeCell<State>);
// SAFETY: wasm32-unknown-unknown without the atomics feature is single-threaded.
unsafe impl Sync for Global {}
static STATE: Global = Global(UnsafeCell::new(State {
    io: [0.0; IO_SLOTS],
    text: [const { Vec::new() }; TEXT_SLOTS],
    output: Vec::new(),
}));

fn state() -> &'static mut State {
    // SAFETY: single-threaded, and no export re-enters another.
    unsafe { &mut *STATE.0.get() }
}

/// An error for the runtime to throw.
pub enum Error {
    Range(&'static str),
    Type(&'static str),
}

impl From<TemporalError> for Error {
    fn from(error: TemporalError) -> Self {
        let kind = error.kind();
        let message = error.into_message();
        match kind {
            ErrorKind::Type => Self::Type(message),
            _ => Self::Range(message),
        }
    }
}

impl From<timezone_provider::TimeZoneProviderError> for Error {
    fn from(error: timezone_provider::TimeZoneProviderError) -> Self {
        match error {
            timezone_provider::TimeZoneProviderError::Range(message) => Self::Range(message),
            _ => Self::Range("Time zone data unavailable"),
        }
    }
}

pub type Result<T> = core::result::Result<T, Error>;

pub fn range<T>(message: &'static str) -> Result<T> {
    Err(Error::Range(message))
}

pub fn type_error<T>(message: &'static str) -> Result<T> {
    Err(Error::Type(message))
}

/// The operand cursor.
pub struct Args {
    position: usize,
    count: usize,
}

impl Args {
    /// The next operand.
    pub fn number(&mut self) -> f64 {
        let value = if self.position < self.count.min(RESULTS) {
            state().io[self.position]
        } else {
            f64::NAN
        };
        self.position += 1;
        value
    }

    /// Whether the next operand is present (not NaN), without consuming it.
    pub fn peek_present(&self) -> bool {
        self.position < self.count.min(RESULTS) && !state().io[self.position].is_nan()
    }

    /// The kind of the next operand if it is a Temporal object, without
    /// consuming it.
    pub fn peek_kind(&self) -> Option<Kind> {
        if self.position < self.count.min(RESULTS) {
            Kind::from_f64(state().io[self.position])
        } else {
            None
        }
    }

    /// The next operand, if it is not undefined (NaN).
    pub fn optional(&mut self) -> Option<f64> {
        let value = self.number();
        (!value.is_nan()).then_some(value)
    }

    /// The next operand as an integer code; `None` if undefined.
    pub fn code(&mut self) -> Option<i32> {
        self.optional().map(|value| value as i32)
    }

    /// The next operand, a text slot, as a string. Unpaired surrogates make
    /// the text invalid, since no Temporal grammar accepts them.
    pub fn text(&mut self) -> Result<String> {
        let slot = self.number();
        let units = state().text.get(slot as usize).map(|units| &units[..]).unwrap_or(&[]);
        char::decode_utf16(units.iter().copied())
            .collect::<core::result::Result<String, _>>()
            .or_else(|_| range("Invalid string: unpaired surrogate"))
    }

    /// The fields of the next operand, a Temporal object of `kind`.
    pub fn record(&mut self, kind: Kind) -> Result<[f64; 10]> {
        let tag = self.number();
        if Kind::from_f64(tag) != Some(kind) {
            return type_error("Wrong Temporal object");
        }
        Ok(self.fields(kind))
    }

    /// The kind of the next operand if it is a Temporal object, after which
    /// its fields follow; `None` if it is undefined.
    pub fn kind(&mut self) -> Option<Kind> {
        Kind::from_f64(self.number())
    }

    pub fn fields(&mut self, kind: Kind) -> [f64; 10] {
        let mut fields = [0.0; 10];
        for field in fields.iter_mut().take(kind.fields()) {
            *field = self.number();
        }
        fields
    }
}

/// The result of an operation.
pub enum Value {
    Undefined,
    Number(f64),
    Text(String),
    Boolean(bool),
    Null,
    Object(Kind, [f64; 10]),
    Numbers(Vec<f64>),
}

fn write_output(text: &str) {
    let output = &mut state().output;
    if output.capacity() > RETAINED_UNITS && text.len() * 4 < output.capacity() {
        *output = Vec::new();
    }
    output.clear();
    output.extend(text.encode_utf16());
}

/// Reserve `units` code units of text slot `slot`; the runtime fills them.
#[unsafe(no_mangle)]
pub extern "C" fn fs_temporal_text(slot: u32, units: u32) -> *mut u16 {
    let Some(buffer) = state().text.get_mut(slot as usize) else {
        return core::ptr::null_mut();
    };
    let units = units as usize;
    if buffer.capacity() > RETAINED_UNITS && units * 4 < buffer.capacity() {
        *buffer = Vec::new();
    }
    buffer.clear();
    buffer.reserve_exact(units);
    // SAFETY: u16 has no invalid representations and the capacity suffices;
    // the runtime overwrites every unit before the call that reads them.
    unsafe { buffer.set_len(units) };
    buffer.as_mut_ptr()
}

/// The operand and result area.
#[unsafe(no_mangle)]
pub extern "C" fn fs_temporal_io() -> *mut f64 {
    state().io.as_mut_ptr()
}

/// The output text of the last call: its units and their count.
#[unsafe(no_mangle)]
pub extern "C" fn fs_temporal_output() -> *const u16 {
    state().output.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn fs_temporal_output_length() -> u32 {
    state().output.len() as u32
}

/// Run operation `op` on the first `count` operands; see the module
/// documentation for the result.
#[unsafe(no_mangle)]
pub extern "C" fn fs_temporal_call(op: u32, count: u32) -> i32 {
    let mut args = Args { position: 0, count: count as usize };
    match ops::run(op, &mut args) {
        Ok(value) => {
            let io = &mut state().io;
            match value {
                Value::Undefined => 0,
                Value::Number(number) => {
                    io[RESULTS] = number;
                    1
                }
                Value::Text(text) => {
                    write_output(&text);
                    2
                }
                Value::Boolean(boolean) => {
                    io[RESULTS] = f64::from(u8::from(boolean));
                    3
                }
                Value::Null => 4,
                Value::Object(kind, fields) => {
                    io[RESULTS] = f64::from(kind as u8);
                    io[RESULTS + 1..RESULTS + 1 + kind.fields()].copy_from_slice(&fields[..kind.fields()]);
                    5 + 16 * kind.fields() as i32
                }
                Value::Numbers(numbers) => {
                    let count = numbers.len().min(IO_SLOTS - RESULTS);
                    io[RESULTS..RESULTS + count].copy_from_slice(&numbers[..count]);
                    6 + 16 * count as i32
                }
            }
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
