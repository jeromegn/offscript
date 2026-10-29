//! Ferroscript: compact Unicode tables, decoded on first use.
//!
//! `scripts/pack-regress-tables.py` encodes the generated range and emoji
//! sequence tables as byte strings. A table is decoded into a leaked
//! allocation the first time a pattern uses it, so programs carry only the
//! compact form and pay for the tables they use, once.
use crate::codepointset::Interval;
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};
#[cfg(not(feature = "std"))]
use alloc::{boxed::Box, vec::Vec};

fn read(bytes: &[u8], position: &mut usize) -> u32 {
    let mut value = 0u32;
    let mut shift = 0;
    loop {
        let byte = bytes[*position];
        *position += 1;
        value |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return value;
        }
        shift += 7;
    }
}

/// Install a decoded table, or adopt one another thread installed first.
fn install<T>(cell: &AtomicPtr<T>, decoded: Box<[T]>) -> *mut T {
    let pointer = Box::into_raw(decoded) as *mut T;
    match cell.compare_exchange(ptr::null_mut(), pointer, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => pointer,
        Err(existing) => existing,
    }
}

pub(crate) struct PackedIntervals {
    bytes: &'static [u8],
    count: usize,
    decoded: AtomicPtr<Interval>,
}

impl PackedIntervals {
    pub(crate) const fn new(bytes: &'static [u8], count: usize) -> Self {
        Self { bytes, count, decoded: AtomicPtr::new(ptr::null_mut()) }
    }

    pub(crate) fn get(&'static self) -> &'static [Interval] {
        let mut pointer = self.decoded.load(Ordering::Acquire);
        if pointer.is_null() {
            let mut ranges = Vec::with_capacity(self.count);
            let mut position = 0;
            let mut last = 0;
            for _ in 0..self.count {
                let first = last + read(self.bytes, &mut position);
                last = first + read(self.bytes, &mut position);
                ranges.push(Interval::new(first, last));
            }
            pointer = install(&self.decoded, ranges.into_boxed_slice());
        }
        // SAFETY: the pointer refers to a leaked, never-mutated allocation of
        // `count` intervals.
        unsafe { core::slice::from_raw_parts(pointer, self.count) }
    }
}

pub(crate) struct PackedSequences {
    bytes: &'static [u8],
    /// A table that is the union of other tables stores no sequences itself.
    parts: &'static [&'static PackedSequences],
    count: usize,
    decoded: AtomicPtr<&'static [u32]>,
}

impl PackedSequences {
    pub(crate) const fn new(bytes: &'static [u8], count: usize) -> Self {
        Self { bytes, parts: &[], count, decoded: AtomicPtr::new(ptr::null_mut()) }
    }

    pub(crate) const fn union(parts: &'static [&'static PackedSequences], count: usize) -> Self {
        Self { bytes: &[], parts, count, decoded: AtomicPtr::new(ptr::null_mut()) }
    }

    pub(crate) fn get(&'static self) -> &'static [&'static [u32]] {
        let mut pointer = self.decoded.load(Ordering::Acquire);
        if pointer.is_null() && !self.parts.is_empty() {
            let mut sequences = Vec::with_capacity(self.count);
            for part in self.parts {
                sequences.extend_from_slice(part.get());
            }
            debug_assert_eq!(sequences.len(), self.count);
            pointer = install(&self.decoded, sequences.into_boxed_slice());
        }
        if pointer.is_null() {
            let mut bounds = Vec::with_capacity(self.count);
            let mut points: Vec<u32> = Vec::new();
            let mut position = 0;
            let mut previous = 0..0;
            for _ in 0..self.count {
                let shared = read(self.bytes, &mut position) as usize;
                let suffix = read(self.bytes, &mut position) as usize;
                let start = points.len();
                points.extend_from_within(previous.start..previous.start + shared);
                for index in shared..shared + suffix {
                    let base = if index < previous.len() { points[previous.start + index] } else { 0 };
                    let delta = read(self.bytes, &mut position);
                    let delta = if delta & 1 == 0 { (delta >> 1) as i64 } else { -((delta >> 1) as i64) - 1 };
                    points.push((i64::from(base) + delta) as u32);
                }
                previous = start..points.len();
                bounds.push(previous.clone());
            }
            let points: &'static [u32] = Box::leak(points.into_boxed_slice());
            let sequences: Vec<&'static [u32]> = bounds.into_iter().map(|range| &points[range]).collect();
            pointer = install(&self.decoded, sequences.into_boxed_slice());
        }
        // SAFETY: as for PackedIntervals.
        unsafe { core::slice::from_raw_parts(pointer, self.count) }
    }
}
