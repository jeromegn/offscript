//! `#![no_std]` zero-copy Slot 0 `FSI1` ICU4X Intl payload reader and
//! `offscript:intl` host bridge.
//!
//! Serves `(marker, id)` payloads and `BestAvailableLocale` directly from the
//! shared read-only Slot 0 `FSI1` blob (`0` dirty bytes per VM, `0` VMEXITs).
//! With the Slot 0 `FSIC` locale index (precomputed by the VMM from the same
//! blob), misses on the exact key follow the ICU4X fallback chain of the
//! available locale, unit marker groups are searched together, and canonical
//! available tags canonicalize to themselves — exactly as the host's
//! `offscript_intl_host::{serve, canonicalize}` do — so ordinary `Intl`
//! constructors take 0 VMEXITs. Tags outside the index and the remaining locale
//! services (maximize/minimize, collations, ...) use synchronous `HC_HOST_CALL`
//! (`HOST_OP_INTL_*`).

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use offscript_unikernel_abi::{
    HOST_CAP_INTL, HOST_OP_INTL_DATA_LEN, HOST_OP_INTL_LOCALE_OP, HostCallRequest,
};

use crate::tz::{HostCallFn, ZoneStore};

pub const UNKNOWN_MARKER: i32 = -1;
pub const NOT_FOUND: i32 = -2;

#[derive(Copy, Clone)]
struct Fsi1Tables {
    blob: &'static [u8],
    markers: usize,
    marker_count: usize,
    entries: usize,
    payloads: usize,
    checksums: usize,
    checksum_count: usize,
    available: usize,
    available_count: usize,
}

#[derive(Copy, Clone)]
struct Marker {
    priority: u32,
    first: usize,
    count: usize,
}

/// Slot 0 `FSIC` locale index (`offscript_intl_host::pack_slot0_locale_index`).
#[derive(Copy, Clone)]
struct LocaleIndex {
    blob: &'static [u8],
    flags: u32,
    canonical: usize,
    chains: usize,
    group_count: usize,
    groups: usize,
}

impl LocaleIndex {
    fn parse(blob: &'static [u8], available_count: usize) -> Option<Self> {
        let word = |at: usize| Fsi1Tables::u32_at_raw(blob, at).map(|v| v as usize);
        if blob.get(..4)? != b"FSIC" || word(4)? != 1 || word(8)? != available_count {
            return None;
        }
        let index = Self {
            blob,
            flags: word(12)? as u32,
            canonical: word(16)?,
            chains: word(20)?,
            group_count: word(24)?,
            groups: word(28)?,
        };
        let ends = [
            index.canonical.checked_add(available_count.div_ceil(8))?,
            index.chains.checked_add(available_count.checked_mul(24)?)?,
            index
                .groups
                .checked_add(index.group_count.checked_mul(12)?)?,
        ];
        ends.iter().all(|&end| end <= blob.len()).then_some(index)
    }

    #[inline]
    fn word(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.blob[at..at + 4].try_into().unwrap())
    }

    fn is_canonical(&self, available: usize) -> bool {
        self.blob[self.canonical + available / 8] & (1 << (available % 8)) != 0
    }

    /// `NUL`-separated fallback chain of an available tag (`priority`: the
    /// `FSI1` marker's, `1` = script, `2` = region, else language).
    fn chain(&self, available: usize, priority: u32) -> Option<&'static [u8]> {
        let slot = available * 3
            + if matches!(priority, 1 | 2) {
                priority as usize
            } else {
                0
            };
        let at = self.chains + slot * 8;
        let (off, len) = (self.word(at) as usize, self.word(at + 4));
        if len == u32::MAX {
            return None;
        }
        self.blob.get(off..off + len as usize)
    }

    /// The unit marker group containing `hash`, in the host's search order.
    fn group(&self, hash: u32) -> Option<[u32; 3]> {
        (0..self.group_count).find_map(|g| {
            let at = self.groups + g * 12;
            let group = [self.word(at), self.word(at + 4), self.word(at + 8)];
            group.contains(&hash).then_some(group)
        })
    }
}

/// Outcome of resolving a payload against Slot 0 alone.
enum Resolved {
    Entry(usize),
    Code(i32),
    /// Outside the precomputed index: ask the host.
    Host,
}

/// Longest fallback key (`locale` + `\x1E` + attributes) built on the stack.
const MAX_KEY: usize = 128;

#[derive(Copy, Clone)]
struct Slot0Payload {
    bytes: &'static [u8],
    checksum: Option<u64>,
}

impl Fsi1Tables {
    #[inline]
    fn u32_at_raw(blob: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(blob.get(at..at + 4)?.try_into().ok()?))
    }

    fn parse(blob: &'static [u8]) -> Option<Self> {
        if blob.len() < 24 || &blob[..4] != b"FSI1" {
            return None;
        }
        let marker_count = Self::u32_at_raw(blob, 4)? as usize;
        let markers = 8usize;
        let entries = markers.checked_add(marker_count.checked_mul(16)?)?.checked_add(4)?;
        let entry_count = Self::u32_at_raw(blob, entries - 4)? as usize;
        let payloads = entries.checked_add(entry_count.checked_mul(12)?)?.checked_add(4)?;
        let payload_count = Self::u32_at_raw(blob, payloads - 4)? as usize;
        let checksums = payloads.checked_add(payload_count.checked_mul(8)?)?.checked_add(4)?;
        let checksum_count = Self::u32_at_raw(blob, checksums - 4)? as usize;
        let available = checksums.checked_add(checksum_count.checked_mul(12)?)?.checked_add(4)?;
        let available_count = Self::u32_at_raw(blob, available - 4)? as usize;
        let end = available.checked_add(available_count.checked_mul(8)?)?;
        if end > blob.len() {
            return None;
        }
        Some(Self {
            blob,
            markers,
            marker_count,
            entries,
            payloads,
            checksums,
            checksum_count,
            available,
            available_count,
        })
    }

    #[inline]
    fn u32_at(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.blob[at..at + 4].try_into().unwrap())
    }

    fn marker(&self, hash: u32) -> Option<Marker> {
        let (mut lo, mut hi) = (0usize, self.marker_count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let at = self.markers + mid * 16;
            let found = self.u32_at(at);
            if found == hash {
                return Some(Marker {
                    priority: self.u32_at(at + 4),
                    first: self.u32_at(at + 8) as usize,
                    count: self.u32_at(at + 12) as usize,
                });
            }
            if found < hash {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        None
    }

    #[inline]
    fn key(&self, entry: usize) -> &'static [u8] {
        let at = self.entries + entry * 12;
        let off = self.u32_at(at) as usize;
        let len = self.u32_at(at + 4) as usize;
        &self.blob[off..off + len]
    }

    fn payload(&self, entry: usize) -> Slot0Payload {
        let index = self.u32_at(self.entries + entry * 12 + 8);
        let at = self.payloads + index as usize * 8;
        let off = self.u32_at(at) as usize;
        let len = self.u32_at(at + 4) as usize;
        let bytes = &self.blob[off..off + len];

        let (mut lo, mut hi) = (0usize, self.checksum_count);
        let mut checksum = None;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let cat = self.checksums + mid * 12;
            let found = self.u32_at(cat);
            if found == index {
                checksum = Some(
                    u64::from(self.u32_at(cat + 4)) | (u64::from(self.u32_at(cat + 8)) << 32),
                );
                break;
            }
            if found < index {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Slot0Payload { bytes, checksum }
    }

    fn find(&self, marker: &Marker, wanted: &[u8], prefix: bool) -> Option<usize> {
        let (mut lo, mut hi) = (marker.first, marker.first + marker.count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.key(mid) < wanted {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo < marker.first + marker.count {
            let found = self.key(lo);
            if found == wanted || (prefix && found.starts_with(wanted)) {
                return Some(lo);
            }
        }
        None
    }

    fn available_index(&self, tag: &str) -> Option<usize> {
        let (mut lo, mut hi) = (0usize, self.available_count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let at = self.available + mid * 8;
            let off = self.u32_at(at) as usize;
            let len = self.u32_at(at + 4) as usize;
            let found = &self.blob[off..off + len];
            match found.cmp(tag.as_bytes()) {
                core::cmp::Ordering::Equal => return Some(mid),
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }

    fn best_available(&self, tag: &str) -> Option<String> {
        let mut candidate = tag;
        loop {
            if self.available_index(candidate).is_some() {
                return Some(String::from(candidate));
            }
            let mut pos = candidate.rfind('-')?;
            if pos >= 2 && candidate.as_bytes()[pos - 2] == b'-' {
                pos -= 2;
            }
            candidate = &candidate[..pos];
        }
    }
}

enum StagedPayload {
    Slot0(&'static [u8]),
    Host(Vec<u8>),
}

impl StagedPayload {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Slot0(s) => s,
            Self::Host(v) => v.as_slice(),
        }
    }
}

pub struct IntlStore {
    tables: Option<Fsi1Tables>,
    index: Option<LocaleIndex>,
    host_cap_flags: u32,
    host_call: HostCallFn,
    staged_bytes: Option<StagedPayload>,
    staged_checksum: Option<u64>,
    pub slot0_hits: u32,
    pub host_fallbacks: u32,
}

impl IntlStore {
    pub fn new(
        intl_data_gpa: u64,
        intl_data_len: u64,
        intl_index_gpa: u64,
        intl_index_len: u64,
        host_cap_flags: u32,
        host_call: HostCallFn,
    ) -> Self {
        let tables = if intl_data_gpa != 0 && intl_data_len >= 24 {
            let slice = unsafe {
                core::slice::from_raw_parts(intl_data_gpa as *const u8, intl_data_len as usize)
            };
            Fsi1Tables::parse(slice)
        } else {
            None
        };
        let index = match tables {
            Some(t) if intl_index_gpa != 0 && intl_index_len >= 32 => {
                let slice = unsafe {
                    core::slice::from_raw_parts(
                        intl_index_gpa as *const u8,
                        intl_index_len as usize,
                    )
                };
                LocaleIndex::parse(slice, t.available_count)
            }
            _ => None,
        };
        Self {
            tables,
            index,
            host_cap_flags,
            host_call,
            staged_bytes: None,
            staged_checksum: None,
            slot0_hits: 0,
            host_fallbacks: 0,
        }
    }

    /// `offscript:intl::data_len(marker, id, flags)`
    pub fn data_len(&mut self, marker: u32, id: &str, prefix: bool) -> i32 {
        self.staged_bytes = None;
        self.staged_checksum = None;

        // Full resolution against Slot 0 `FSI1` + `FSIC` (0 VMEXITs).
        if let (Some(tables), Some(index)) = (self.tables, self.index) {
            match resolve(&tables, &index, marker, id, prefix) {
                Resolved::Entry(entry) => {
                    let p = tables.payload(entry);
                    self.staged_bytes = Some(StagedPayload::Slot0(p.bytes));
                    self.staged_checksum = p.checksum;
                    self.slot0_hits = self.slot0_hits.wrapping_add(1);
                    return p.bytes.len() as i32;
                }
                Resolved::Code(code) => return code,
                Resolved::Host => {}
            }
        } else if let Some(tables) = self.tables {
            // Without the index: zero-VMEXIT exact match in the `FSI1` blob.
            if let Some(m) = tables.marker(marker) {
                let (locale, attrs) = id.split_once('\x1e').unwrap_or((id, ""));
                let requested = if attrs.is_empty() { locale } else { id };
                if let Some(entry) = tables.find(&m, requested.as_bytes(), prefix) {
                    let p = tables.payload(entry);
                    let len = p.bytes.len() as i32;
                    self.staged_bytes = Some(StagedPayload::Slot0(p.bytes));
                    self.staged_checksum = p.checksum;
                    self.slot0_hits = self.slot0_hits.wrapping_add(1);
                    return len;
                }
            }
        }

        // General fallback: synchronous host `offscript_intl_host::serve` via `HC_HOST_CALL`
        // (handles full ICU4X LocaleFallbacker + unit_marker_group siblings).
        if (self.host_cap_flags & HOST_CAP_INTL) != 0 {
            self.host_fallbacks = self.host_fallbacks.wrapping_add(1);
            let id_bytes = id.as_bytes();
            let req = HostCallRequest {
                op: HOST_OP_INTL_DATA_LEN,
                flags: u32::from(prefix),
                arg0: u64::from(marker),
                req_gpa: id_bytes.as_ptr() as u64,
                req_len: id_bytes.len() as u32,
                ..Default::default()
            };
            let (resp, payload) = (self.host_call)(&req);
            if resp.status < 0 {
                return resp.status;
            }
            let len = payload.len() as i32;
            self.staged_bytes = Some(StagedPayload::Host(payload.to_vec()));
            self.staged_checksum = if resp.out1 != 0 {
                Some(resp.out0)
            } else {
                None
            };
            return len;
        }

        // Pure Slot 0 fallback without host RPC: simple BCP-47 hyphen stripping to `und`.
        if let Some(tables) = self.tables {
            let Some(m) = tables.marker(marker) else {
                return UNKNOWN_MARKER;
            };
            let (mut candidate, attrs) = id.split_once('\x1e').unwrap_or((id, ""));
            let mut key_buf = String::new();
            loop {
                key_buf.clear();
                key_buf.push_str(candidate);
                if !attrs.is_empty() {
                    key_buf.push('\x1e');
                    key_buf.push_str(attrs);
                }
                if let Some(entry) = tables.find(&m, key_buf.as_bytes(), prefix) {
                    let p = tables.payload(entry);
                    let len = p.bytes.len() as i32;
                    self.staged_bytes = Some(StagedPayload::Slot0(p.bytes));
                    self.staged_checksum = p.checksum;
                    return len;
                }
                if candidate == "und" {
                    return NOT_FOUND;
                }
                candidate = match candidate.rfind('-') {
                    Some(pos) => &candidate[..pos],
                    None => "und",
                };
            }
        }

        UNKNOWN_MARKER
    }

    pub fn staged_bytes(&self) -> Option<&[u8]> {
        self.staged_bytes.as_ref().map(StagedPayload::as_slice)
    }

    pub fn clear_staged_bytes(&mut self) {
        self.staged_bytes = None;
    }

    pub fn take_checksum(&mut self) -> Option<u64> {
        self.staged_bytes = None;
        self.staged_checksum.take()
    }

    /// `offscript:intl::locale_op(op, input)`
    pub fn locale_op(&mut self, op: i32, input: &str, zones: &ZoneStore) -> Option<String> {
        // Fast paths (0 VMEXITs!) using Slot 0 `FSI1`, `FSIC` and `FSTZ1`:
        match op {
            0 => {
                // `canonicalize`: build-validated canonical tags are identities.
                if let (Some(tables), Some(index)) = (self.tables, self.index) {
                    if let Some(i) = tables.available_index(input) {
                        if index.is_canonical(i) {
                            return Some(String::from(input));
                        }
                    }
                }
            }
            1 => return Some(String::from("en-US")),
            2 => {
                if let Some(tables) = self.tables {
                    return tables.best_available(input);
                }
            }
            5 => {
                if let Some(name) = zones.intl_time_zone_name(input) {
                    return Some(String::from(name));
                }
            }
            6 => {
                if let Some((name, epoch_str)) = input.split_once('\x1e') {
                    if let Ok(epoch_ms) = epoch_str.parse::<f64>() {
                        if let Some(off) = zones.intl_time_zone_offset(name, epoch_ms) {
                            return Some(off.to_string());
                        }
                    }
                }
            }
            11 => {
                if let Some(index) = self.index {
                    return Some((index.flags & 1 != 0).to_string());
                }
            }
            _ => {}
        }

        if (self.host_cap_flags & HOST_CAP_INTL) == 0 {
            return None;
        }
        let in_bytes = input.as_bytes();
        let req = HostCallRequest {
            op: HOST_OP_INTL_LOCALE_OP,
            arg0: op as u32 as u64,
            req_gpa: in_bytes.as_ptr() as u64,
            req_len: in_bytes.len() as u32,
            ..Default::default()
        };
        let (resp, payload) = (self.host_call)(&req);
        if resp.status < 0 {
            return None;
        }
        core::str::from_utf8(payload).ok().map(String::from)
    }
}

/// `offscript_intl_host::serve`'s lookup over Slot 0: the exact key, then the
/// locale's ICU4X fallback chain (each with the request's attributes),
/// searching every marker of a unit group at each step.
fn resolve(
    tables: &Fsi1Tables,
    index: &LocaleIndex,
    hash: u32,
    id: &str,
    prefix: bool,
) -> Resolved {
    let Some(requested_marker) = tables.marker(hash) else {
        return Resolved::Code(UNKNOWN_MARKER);
    };
    let group = index.group(hash);
    let find_here = |wanted: &[u8]| match group {
        Some(hashes) => hashes
            .iter()
            .filter_map(|&h| tables.marker(h))
            .find_map(|m| tables.find(&m, wanted, prefix)),
        None => tables.find(&requested_marker, wanted, prefix),
    };
    let (locale, attributes) = id.split_once('\x1e').unwrap_or((id, ""));
    let requested = if attributes.is_empty() { locale } else { id };
    if let Some(entry) = find_here(requested.as_bytes()) {
        return Resolved::Entry(entry);
    }
    let Some(chain) = tables
        .available_index(locale)
        .and_then(|i| index.chain(i, requested_marker.priority))
    else {
        return Resolved::Host;
    };
    let mut key = [0u8; MAX_KEY];
    for candidate in chain.split(|&b| b == 0) {
        let mut len = candidate.len();
        if len > MAX_KEY || (!attributes.is_empty() && len + 1 + attributes.len() > MAX_KEY) {
            return Resolved::Host;
        }
        key[..len].copy_from_slice(candidate);
        if !attributes.is_empty() {
            key[len] = 0x1e;
            key[len + 1..len + 1 + attributes.len()].copy_from_slice(attributes.as_bytes());
            len += 1 + attributes.len();
        }
        if let Some(entry) = find_here(&key[..len]) {
            return Resolved::Entry(entry);
        }
    }
    Resolved::Code(NOT_FOUND)
}
