//! `#![no_std]` zero-copy Slot 0 IANA `TZif` v2/v3 parser, POSIX TZ rule evaluator,
//! and `offscript:temporal` / `offscript:js::local_*` time zone provider.
//!
//! Reads the shared read-only `FSTZ1` time zone table directly from Slot 0
//! (`KVM_MEM_READONLY`, `0` dirty bytes per VM, `0` VMEXITs for bundled zones)
//! and falls back to synchronous `HC_HOST_CALL` (`HOST_OP_TZ_*`) for any rare
//! unbundled IANA zone.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use offscript_unikernel_abi::{
    HOST_CAP_TZ, HOST_OP_TZ_CANDIDATES, HOST_OP_TZ_GET, HOST_OP_TZ_OFFSET, HOST_OP_TZ_TRANSITION,
    HostCallRequest, HostCallResponse, TZ_PACK_MAGIC, TZ_PACK_VERSION,
};

/// 400 Gregorian years in seconds: time zone rules repeat with this period.
const CYCLE: i64 = 12_622_780_800;
const LOW: i64 = -300_000_000_000;
const HIGH: i64 = 200_000_000_000;
const TEMPORAL_LIMIT: i64 = 8_640_000_000_000;

#[inline]
fn fold(seconds: i64) -> (i64, i64) {
    if seconds > HIGH {
        let shift = ((seconds - HIGH) / CYCLE + 1) * CYCLE;
        (seconds - shift, shift)
    } else if seconds < LOW {
        (LOW, 0)
    } else {
        (seconds, 0)
    }
}

#[inline]
fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(off..off + 4)?.try_into().ok()?))
}

#[inline]
fn read_u32_be(bytes: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(off..off + 4)?.try_into().ok()?))
}

#[inline]
fn read_i32_be(bytes: &[u8], off: usize) -> Option<i32> {
    Some(i32::from_be_bytes(bytes.get(off..off + 4)?.try_into().ok()?))
}

#[inline]
fn read_i64_be(bytes: &[u8], off: usize) -> Option<i64> {
    Some(i64::from_be_bytes(bytes.get(off..off + 8)?.try_into().ok()?))
}

// ---------------------------------------------------------------------------
// Zero-Copy Slot 0 `FSTZ1` Pack Reader
// ---------------------------------------------------------------------------

#[derive(Copy, Clone)]
pub struct TzPack<'a> {
    blob: &'a [u8],
    zone_count: usize,
}

#[derive(Copy, Clone)]
pub struct PackedZone<'a> {
    pub index: usize,
    pub name: &'a str,
    pub primary_idx: usize,
    pub tzif_bytes: &'a [u8],
}

impl<'a> TzPack<'a> {
    pub fn parse(blob: &'a [u8]) -> Option<Self> {
        if blob.len() < 16 || blob[..4] != TZ_PACK_MAGIC {
            return None;
        }
        let version = read_u32_le(blob, 4)?;
        if version != TZ_PACK_VERSION {
            return None;
        }
        let zone_count = read_u32_le(blob, 8)? as usize;
        let table_end = 16usize.checked_add(zone_count.checked_mul(24)?)?;
        if table_end > blob.len() {
            return None;
        }
        Some(Self { blob, zone_count })
    }

    pub fn entry(&self, idx: usize) -> Option<PackedZone<'a>> {
        if idx >= self.zone_count {
            return None;
        }
        let at = 16 + idx * 24;
        let name_off = read_u32_le(self.blob, at)? as usize;
        let name_len = read_u32_le(self.blob, at + 4)? as usize;
        let primary_idx = read_u32_le(self.blob, at + 8)? as usize;
        let tzif_off = read_u32_le(self.blob, at + 12)? as usize;
        let tzif_len = read_u32_le(self.blob, at + 16)? as usize;
        let name_bytes = self.blob.get(name_off..name_off.checked_add(name_len)?)?;
        let name = core::str::from_utf8(name_bytes).ok()?;
        let tzif_bytes = self.blob.get(tzif_off..tzif_off.checked_add(tzif_len)?)?;
        Some(PackedZone {
            index: idx,
            name,
            primary_idx,
            tzif_bytes,
        })
    }

    /// Case-insensitive binary search over the sorted ASCII-lowercased zone table.
    pub fn find(&self, name: &str) -> Option<PackedZone<'a>> {
        let mut lo = 0usize;
        let mut hi = self.zone_count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let entry = self.entry(mid)?;
            match cmp_ascii_case_insensitive(entry.name.as_bytes(), name.as_bytes()) {
                core::cmp::Ordering::Equal => return Some(entry),
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }
}

#[inline]
fn cmp_ascii_case_insensitive(a: &[u8], b: &[u8]) -> core::cmp::Ordering {
    let n = a.len().min(b.len());
    for i in 0..n {
        let ca = a[i].to_ascii_lowercase();
        let cb = b[i].to_ascii_lowercase();
        if ca != cb {
            return ca.cmp(&cb);
        }
    }
    a.len().cmp(&b.len())
}

// ---------------------------------------------------------------------------
// Zero-Copy RFC 8536 TZif v2/v3 Parser + POSIX TZ Evaluator
// ---------------------------------------------------------------------------

#[derive(Copy, Clone)]
pub struct TzifView<'a> {
    transitions: &'a [u8], // timecnt * 8 bytes (BE i64)
    timecnt: usize,
    type_indices: &'a [u8], // timecnt bytes
    ttinfos: &'a [u8],      // typecnt * 6 bytes
    typecnt: usize,
    abbrevs: &'a [u8], // charcnt bytes
    posix: Option<PosixTz<'a>>,
}

#[derive(Copy, Clone)]
struct PosixTz<'a> {
    std_abbr: &'a str,
    std_offset: i32, // ISO sign: seconds EAST of UTC (e.g. EST = -18000)
    dst: Option<PosixDst<'a>>,
}

#[derive(Copy, Clone)]
struct PosixDst<'a> {
    abbr: &'a str,
    offset: i32, // ISO sign: seconds EAST of UTC (e.g. EDT = -14400)
    start: PosixRule,
    end: PosixRule,
}

#[derive(Copy, Clone)]
enum PosixRuleKind {
    MonthWeekDay { month: u8, week: u8, weekday: u8 },
    JulianNoLeap(u16), // 1..=365
    JulianZero(u16),   // 0..=365
}

#[derive(Copy, Clone)]
struct PosixRule {
    kind: PosixRuleKind,
    /// Transition time in seconds relative to 00:00:00 local wall time before transition.
    time_secs: i32,
}

impl<'a> TzifView<'a> {
    pub const fn utc() -> Self {
        Self {
            transitions: &[],
            timecnt: 0,
            type_indices: &[],
            ttinfos: &[],
            typecnt: 0,
            abbrevs: b"UTC\0",
            posix: Some(PosixTz {
                std_abbr: "UTC",
                std_offset: 0,
                dst: None,
            }),
        }
    }

    pub fn parse(data: &'a [u8]) -> Option<Self> {
        if data.len() < 44 || &data[..4] != b"TZif" {
            return None;
        }
        let ver = data[4];
        let v1_isut = read_u32_be(data, 20)? as usize;
        let v1_isstd = read_u32_be(data, 24)? as usize;
        let v1_leap = read_u32_be(data, 28)? as usize;
        let v1_time = read_u32_be(data, 32)? as usize;
        let v1_type = read_u32_be(data, 36)? as usize;
        let v1_char = read_u32_be(data, 40)? as usize;

        if ver == 0 {
            // Legacy v1-only TZif: not expected on modern Linux tzdata, fail over to host.
            return None;
        }

        // Skip v1 data block to locate v2/v3 header.
        let v1_body = v1_time
            .checked_mul(5)?
            .checked_add(v1_type.checked_mul(6)?)?
            .checked_add(v1_char)?
            .checked_add(v1_leap.checked_mul(8)?)?
            .checked_add(v1_isstd)?
            .checked_add(v1_isut)?;
        let h2 = 44usize.checked_add(v1_body)?;
        if h2.checked_add(44)? > data.len() || &data[h2..h2 + 4] != b"TZif" {
            return None;
        }

        let isut = read_u32_be(data, h2 + 20)? as usize;
        let isstd = read_u32_be(data, h2 + 24)? as usize;
        let leap = read_u32_be(data, h2 + 28)? as usize;
        let timecnt = read_u32_be(data, h2 + 32)? as usize;
        let typecnt = read_u32_be(data, h2 + 36)? as usize;
        let charcnt = read_u32_be(data, h2 + 40)? as usize;

        let mut cur = h2 + 44;
        let trans_bytes = timecnt.checked_mul(8)?;
        let transitions = data.get(cur..cur.checked_add(trans_bytes)?)?;
        cur += trans_bytes;

        let type_indices = data.get(cur..cur.checked_add(timecnt)?)?;
        cur += timecnt;

        let ttinfo_bytes = typecnt.checked_mul(6)?;
        let ttinfos = data.get(cur..cur.checked_add(ttinfo_bytes)?)?;
        cur += ttinfo_bytes;

        let abbrevs = data.get(cur..cur.checked_add(charcnt)?)?;
        cur += charcnt;

        // Skip v2/v3 leap seconds (12 bytes each), isstd, isut.
        cur = cur
            .checked_add(leap.checked_mul(12)?)?
            .checked_add(isstd)?
            .checked_add(isut)?;

        let footer = data.get(cur..)?;
        let posix = parse_tzif_footer(footer);

        Some(Self {
            transitions,
            timecnt,
            type_indices,
            ttinfos,
            typecnt,
            abbrevs,
            posix,
        })
    }

    #[inline]
    fn transition_at(&self, i: usize) -> i64 {
        read_i64_be(self.transitions, i * 8).unwrap_or(0)
    }

    #[inline]
    fn ttinfo(&self, idx: usize) -> (i32, bool, &'a str) {
        if idx >= self.typecnt {
            return (0, false, "UTC");
        }
        let off = idx * 6;
        let utoff = read_i32_be(self.ttinfos, off).unwrap_or(0);
        let isdst = self.ttinfos[off + 4] != 0;
        let desig = self.ttinfos[off + 5] as usize;
        let abbr = cstr_at(self.abbrevs, desig);
        (utoff, isdst, abbr)
    }

    #[inline]
    fn transition_info(&self, i: usize) -> (i32, bool, &'a str) {
        let tidx = *self.type_indices.get(i).unwrap_or(&0) as usize;
        self.ttinfo(tidx)
    }

    /// Returns `(offset_seconds, abbreviation)` at folded epoch `seconds`.
    pub fn offset_info(&self, seconds: i64) -> (i32, &'a str) {
        let (sec, _) = fold(seconds);
        self.offset_info_unfolded(sec)
    }

    fn offset_info_unfolded(&self, sec: i64) -> (i32, &'a str) {
        if self.timecnt == 0 {
            if let Some(posix) = self.posix {
                return posix.offset_info(sec);
            }
            let (off, _, abbr) = self.ttinfo(0);
            return (off, abbr);
        }
        let last = self.transition_at(self.timecnt - 1);
        if sec >= last {
            if let Some(posix) = self.posix {
                return posix.offset_info(sec);
            }
            let (off, _, abbr) = self.transition_info(self.timecnt - 1);
            return (off, abbr);
        }
        let first = self.transition_at(0);
        if sec < first {
            let (off, _, abbr) = self.ttinfo(0);
            return (off, abbr);
        }
        // Binary search for largest i with transition_at(i) <= sec.
        let mut lo = 0usize;
        let mut hi = self.timecnt;
        while lo + 1 < hi {
            let mid = lo + (hi - lo) / 2;
            if self.transition_at(mid) <= sec {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let (off, _, abbr) = self.transition_info(lo);
        (off, abbr)
    }

    #[inline]
    pub fn offset(&self, seconds: i64) -> i32 {
        self.offset_info(seconds).0
    }

    /// First offset-changing transition strictly after (`next == true`) or strictly
    /// before (`next == false`) `seconds`, within Temporal's range.
    pub fn transition(&self, seconds: i64, next: bool) -> Option<i64> {
        let (folded, shift) = fold(seconds);
        if seconds < LOW && !next {
            return None;
        }
        let found = if next {
            let start = if seconds < LOW { LOW } else { folded };
            self.next_transition_unfolded(start)? + shift
        } else {
            self.prev_transition_unfolded(folded)? + shift
        };
        (-TEMPORAL_LIMIT..=TEMPORAL_LIMIT)
            .contains(&found)
            .then_some(found)
    }

    fn next_transition_unfolded(&self, start: i64) -> Option<i64> {
        if self.timecnt > 0 {
            // Find smallest index with transition_at(i) > start.
            let mut lo = 0usize;
            let mut hi = self.timecnt;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if self.transition_at(mid) <= start {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            for i in lo..self.timecnt {
                let t = self.transition_at(i);
                let before = self.offset_info_unfolded(t - 1).0;
                let after = self.offset_info_unfolded(t).0;
                if before != after {
                    return Some(t);
                }
            }
        }
        // Beyond last explicit TZif transition: query POSIX rule.
        let posix = self.posix?;
        let min_search = if self.timecnt > 0 {
            start.max(self.transition_at(self.timecnt - 1))
        } else {
            start
        };
        posix.next_transition(min_search)
    }

    fn prev_transition_unfolded(&self, start: i64) -> Option<i64> {
        // First check POSIX transitions strictly before `start` and after last TZif transition.
        if let Some(posix) = self.posix {
            let floor = if self.timecnt > 0 {
                self.transition_at(self.timecnt - 1)
            } else {
                i64::MIN / 2
            };
            if start > floor {
                if let Some(t) = posix.prev_transition(start) {
                    if t > floor && t < start {
                        return Some(t);
                    }
                }
            }
        }
        if self.timecnt == 0 {
            return None;
        }
        // Find smallest index with transition_at(i) >= start.
        let mut lo = 0usize;
        let mut hi = self.timecnt;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.transition_at(mid) < start {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut i = lo;
        while i > 0 {
            i -= 1;
            let t = self.transition_at(i);
            let before = self.offset_info_unfolded(t - 1).0;
            let after = self.offset_info_unfolded(t).0;
            if before != after {
                return Some(t);
            }
        }
        None
    }

    /// Ambiguous timestamp resolution for wall-clock `local` seconds, matching `src/temporal.rs`.
    pub fn candidates(&self, local: i64) -> (i32, [i64; 3]) {
        if local < LOW {
            return (1, [i64::from(self.offset_info_unfolded(LOW).0), 0, 0]);
        }
        let (folded, shift) = fold(local);
        // Any offset is within ±18 hours (±64800 s). Search transitions in [folded - 90000, folded + 90000].
        let window_start = folded - 90_000;
        let window_end = folded + 90_000;
        let mut cursor = window_start;
        while let Some(t) = self.next_transition_unfolded(cursor) {
            if t > window_end {
                break;
            }
            let before = i64::from(self.offset_info_unfolded(t - 1).0);
            let after = i64::from(self.offset_info_unfolded(t).0);
            if after > before {
                // Spring-forward gap: local wall times in [t + before, t + after) do not exist.
                if folded >= t + before && folded < t + after {
                    return (0, [before, after, t + shift]);
                }
            } else if after < before {
                // Fall-back fold: local wall times in [t + after, t + before) occur twice.
                if folded >= t + after && folded < t + before {
                    return (2, [before, after, 0]);
                }
            }
            cursor = t;
        }
        // Unambiguous: find offset whose epoch `folded - off` maps back to `off`.
        let guess1 = self.offset_info_unfolded(folded).0;
        let utc1 = folded - i64::from(guess1);
        let check1 = self.offset_info_unfolded(utc1).0;
        if check1 == guess1 {
            return (1, [i64::from(guess1), 0, 0]);
        }
        let utc2 = folded - i64::from(check1);
        let check2 = self.offset_info_unfolded(utc2).0;
        (1, [i64::from(check2), 0, 0])
    }
}

fn cstr_at(bytes: &[u8], off: usize) -> &str {
    let Some(tail) = bytes.get(off..) else {
        return "";
    };
    let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
    core::str::from_utf8(&tail[..end]).unwrap_or("")
}

// ---------------------------------------------------------------------------
// POSIX TZ String Parser & Calendar Math (Howard Hinnant civil algorithm)
// ---------------------------------------------------------------------------

fn parse_tzif_footer(footer: &[u8]) -> Option<PosixTz<'_>> {
    let text = core::str::from_utf8(footer).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    parse_posix_tz(trimmed)
}

fn parse_posix_tz(s: &str) -> Option<PosixTz<'_>> {
    let mut rest = s;
    let (std_abbr, r) = parse_posix_abbr(rest)?;
    rest = r;
    let (std_west, r) = parse_posix_offset(rest)?;
    rest = r;
    let std_offset = -std_west;

    if rest.is_empty() {
        return Some(PosixTz {
            std_abbr,
            std_offset,
            dst: None,
        });
    }

    let (dst_abbr, r) = parse_posix_abbr(rest)?;
    rest = r;
    let dst_offset = if rest.starts_with(',') {
        std_offset + 3600
    } else {
        let (dst_west, r2) = parse_posix_offset(rest)?;
        rest = r2;
        -dst_west
    };

    let rest = rest.strip_prefix(',')?;
    let (start_str, end_str) = rest.split_once(',')?;
    let start = parse_posix_rule(start_str)?;
    let end = parse_posix_rule(end_str)?;

    Some(PosixTz {
        std_abbr,
        std_offset,
        dst: Some(PosixDst {
            abbr: dst_abbr,
            offset: dst_offset,
            start,
            end,
        }),
    })
}

fn parse_posix_abbr(s: &str) -> Option<(&str, &str)> {
    if let Some(after_lt) = s.strip_prefix('<') {
        let close = after_lt.find('>')?;
        Some((&after_lt[..close], &after_lt[close + 1..]))
    } else {
        let end = s
            .bytes()
            .position(|b| !b.is_ascii_alphabetic())
            .unwrap_or(s.len());
        if end == 0 {
            return None;
        }
        Some((&s[..end], &s[end..]))
    }
}

/// Parses POSIX offset `[+|-]hh[:mm[:ss]]` in seconds WEST of UTC.
fn parse_posix_offset(s: &str) -> Option<(i32, &str)> {
    let (sign, mut rest) = if let Some(r) = s.strip_prefix('-') {
        (-1i32, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (1i32, r)
    } else {
        (1i32, s)
    };
    let (h, r) = parse_uint_prefix(rest)?;
    rest = r;
    let mut secs = (h as i32) * 3600;
    if let Some(r) = rest.strip_prefix(':') {
        let (m, r2) = parse_uint_prefix(r)?;
        secs += (m as i32) * 60;
        rest = r2;
        if let Some(r3) = rest.strip_prefix(':') {
            let (sc, r4) = parse_uint_prefix(r3)?;
            secs += sc as i32;
            rest = r4;
        }
    }
    Some((sign * secs, rest))
}

fn parse_uint_prefix(s: &str) -> Option<(u32, &str)> {
    let end = s
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(s.len());
    if end == 0 {
        return None;
    }
    let val = s[..end].parse::<u32>().ok()?;
    Some((val, &s[end..]))
}

fn parse_posix_rule(s: &str) -> Option<PosixRule> {
    let (date_part, time_secs) = match s.split_once('/') {
        Some((d, t)) => {
            let (secs, rem) = parse_posix_offset(t)?;
            if !rem.is_empty() {
                return None;
            }
            (d, secs)
        }
        None => (s, 2 * 3600),
    };
    let kind = if let Some(m_rest) = date_part.strip_prefix('M') {
        let (month, r) = parse_uint_prefix(m_rest)?;
        let r = r.strip_prefix('.')?;
        let (week, r) = parse_uint_prefix(r)?;
        let r = r.strip_prefix('.')?;
        let (weekday, r) = parse_uint_prefix(r)?;
        if !r.is_empty() || !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
            return None;
        }
        PosixRuleKind::MonthWeekDay {
            month: month as u8,
            week: week as u8,
            weekday: weekday as u8,
        }
    } else if let Some(j_rest) = date_part.strip_prefix('J') {
        let (day, r) = parse_uint_prefix(j_rest)?;
        if !r.is_empty() || !(1..=365).contains(&day) {
            return None;
        }
        PosixRuleKind::JulianNoLeap(day as u16)
    } else {
        let (day, r) = parse_uint_prefix(date_part)?;
        if !r.is_empty() || day > 365 {
            return None;
        }
        PosixRuleKind::JulianZero(day as u16)
    };
    Some(PosixRule { kind, time_secs })
}

#[inline]
fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i64, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Days since 1970-01-01 from civil `(year, month 1..=12, day 1..=31)`.
fn days_from_civil(year: i64, month: u8, day: u8) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Gregorian year from days since 1970-01-01.
fn year_from_days(z: i64) -> i64 {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    y + i64::from(m <= 2)
}

/// Weekday (0=Sunday..6=Saturday) from days since 1970-01-01 (1970-01-01 was Thursday = 4).
#[inline]
fn weekday_from_days(days: i64) -> u8 {
    (days + 4).rem_euclid(7) as u8
}

impl PosixRule {
    /// Epoch seconds (UTC) of this rule in `year`, given the offset active BEFORE this transition.
    fn transition_utc(&self, year: i64, offset_before: i32) -> i64 {
        let day_epoch = match self.kind {
            PosixRuleKind::MonthWeekDay {
                month,
                week,
                weekday,
            } => {
                let first_day = days_from_civil(year, month, 1);
                let first_wd = weekday_from_days(first_day);
                let delta = ((weekday as i32 - first_wd as i32).rem_euclid(7)) as i64;
                let mut d = first_day + delta + i64::from(week - 1) * 7;
                let dim = i64::from(days_in_month(year, month));
                if d >= first_day + dim {
                    d -= 7;
                }
                d
            }
            PosixRuleKind::JulianNoLeap(n) => {
                let jan1 = days_from_civil(year, 1, 1);
                let extra = if is_leap_year(year) && n >= 60 { 1 } else { 0 };
                jan1 + i64::from(n - 1) + extra
            }
            PosixRuleKind::JulianZero(n) => {
                let jan1 = days_from_civil(year, 1, 1);
                jan1 + i64::from(n)
            }
        };
        day_epoch * 86_400 + i64::from(self.time_secs) - i64::from(offset_before)
    }
}

impl<'a> PosixTz<'a> {
    fn year_transitions(&self, year: i64) -> Option<(i64, i64)> {
        let dst = self.dst?;
        let start = dst.start.transition_utc(year, self.std_offset);
        let end = dst.end.transition_utc(year, dst.offset);
        Some((start, end))
    }

    fn offset_info(&self, sec: i64) -> (i32, &'a str) {
        let Some(dst) = self.dst else {
            return (self.std_offset, self.std_abbr);
        };
        if dst.offset == self.std_offset {
            return (self.std_offset, self.std_abbr);
        }
        // Determine year using local std time, then check neighboring years cleanly.
        let approx_year = year_from_days((sec + i64::from(self.std_offset)).div_euclid(86_400));
        // Find the most recent transition <= sec across [approx_year - 1, approx_year + 1].
        let mut best_t = i64::MIN;
        let mut best_is_dst = false;
        for y in (approx_year - 1)..=(approx_year + 1) {
            let (start, end) = self.year_transitions(y).unwrap();
            if start <= sec && start >= best_t {
                best_t = start;
                best_is_dst = true;
            }
            if end <= sec && end >= best_t {
                best_t = end;
                best_is_dst = false;
            }
        }
        if best_is_dst {
            (dst.offset, dst.abbr)
        } else {
            (self.std_offset, self.std_abbr)
        }
    }

    fn next_transition(&self, start: i64) -> Option<i64> {
        let dst = self.dst?;
        if dst.offset == self.std_offset {
            return None;
        }
        let approx_year = year_from_days((start + i64::from(self.std_offset)).div_euclid(86_400));
        let mut best: Option<i64> = None;
        for y in (approx_year - 1)..=(approx_year + 2) {
            let (s, e) = self.year_transitions(y)?;
            for t in [s, e] {
                if t > start && best.is_none_or(|b| t < b) {
                    best = Some(t);
                }
            }
        }
        best
    }

    fn prev_transition(&self, start: i64) -> Option<i64> {
        let dst = self.dst?;
        if dst.offset == self.std_offset {
            return None;
        }
        let approx_year = year_from_days((start + i64::from(self.std_offset)).div_euclid(86_400));
        let mut best: Option<i64> = None;
        for y in (approx_year - 2)..=(approx_year + 1) {
            let (s, e) = self.year_transitions(y)?;
            for t in [s, e] {
                if t < start && best.is_none_or(|b| t > b) {
                    best = Some(t);
                }
            }
        }
        best
    }
}

// ---------------------------------------------------------------------------
// Per-Store Time Zone Table (Slot 0 Zero-Exit + Host Fallback)
// ---------------------------------------------------------------------------

enum ZoneBackend {
    Utc,
    Slot0(TzifView<'static>),
    HostFallback { host_id: i32 },
}

struct ZoneRecord {
    name: String,
    primary_id: i32,
    backend: ZoneBackend,
}

pub type HostCallFn = fn(&HostCallRequest) -> (HostCallResponse, &'static [u8]);

pub struct ZoneStore {
    pack: Option<TzPack<'static>>,
    host_cap_flags: u32,
    host_call: HostCallFn,
    zones: Vec<ZoneRecord>,
    ids: BTreeMap<String, i32>,
    /// Store-local zone ID for `Date` & `Temporal.Now.timeZoneId()` (defaults to UTC).
    local_id: Option<i32>,
    pub pending_local_name: String,
}

impl ZoneStore {
    pub fn new(
        tz_data_gpa: u64,
        tz_data_len: u64,
        host_cap_flags: u32,
        host_call: HostCallFn,
    ) -> Self {
        let pack = if tz_data_gpa != 0 && tz_data_len >= 16 {
            let slice =
                unsafe { core::slice::from_raw_parts(tz_data_gpa as *const u8, tz_data_len as usize) };
            TzPack::parse(slice)
        } else {
            None
        };
        Self {
            pack,
            host_cap_flags,
            host_call,
            zones: Vec::new(),
            ids: BTreeMap::new(),
            local_id: None,
            pending_local_name: String::new(),
        }
    }

    fn ensure_utc(&mut self) -> i32 {
        if let Some(&id) = self.ids.get("utc") {
            return id;
        }
        let id = self.zones.len() as i32;
        self.zones.push(ZoneRecord {
            name: String::from("UTC"),
            primary_id: id,
            backend: ZoneBackend::Utc,
        });
        self.ids.insert(String::from("utc"), id);
        id
    }

    pub fn local_id(&mut self) -> i32 {
        if let Some(id) = self.local_id {
            return id;
        }
        let utc = self.ensure_utc();
        self.local_id = Some(utc);
        utc
    }

    pub fn select_local(&mut self, name: &str) -> bool {
        if name.eq_ignore_ascii_case("UTC") {
            let id = self.ensure_utc();
            self.local_id = Some(id);
            return true;
        }
        if let Some(id) = self.get(name) {
            self.local_id = Some(id);
            true
        } else {
            false
        }
    }

    pub fn get(&mut self, name: &str) -> Option<i32> {
        if name.is_empty()
            || name.len() > 256
            || !name.bytes().all(|b| b.is_ascii_graphic())
            || name.starts_with('/')
            || name.contains("..")
        {
            return None;
        }
        let key = name.to_ascii_lowercase();
        if let Some(&id) = self.ids.get(&key) {
            return Some(id);
        }
        if key == "utc" {
            return Some(self.ensure_utc());
        }

        // Fast path: zero-VMEXIT lookup in read-only Slot 0 `FSTZ1` pack.
        if let Some(pack) = self.pack {
            if let Some(packed) = pack.find(name) {
                if let Some(view) = TzifView::parse(packed.tzif_bytes) {
                    let id = self.zones.len() as i32;
                    let canonical = String::from(packed.name);
                    self.ids.insert(key, id);
                    self.zones.push(ZoneRecord {
                        name: canonical,
                        primary_id: id,
                        backend: ZoneBackend::Slot0(view),
                    });
                    if packed.primary_idx != packed.index {
                        if let Some(primary_entry) = pack.entry(packed.primary_idx) {
                            if let Some(pid) = self.get(primary_entry.name) {
                                self.zones[id as usize].primary_id = pid;
                            }
                        }
                    }
                    return Some(id);
                }
            }
        }

        // General fallback: synchronous host `jiff` lookup via `HC_HOST_CALL`.
        if (self.host_cap_flags & HOST_CAP_TZ) == 0 {
            return None;
        }
        let name_bytes = name.as_bytes();
        let req = HostCallRequest {
            op: HOST_OP_TZ_GET,
            req_gpa: name_bytes.as_ptr() as u64,
            req_len: name_bytes.len() as u32,
            ..Default::default()
        };
        let (resp, payload) = (self.host_call)(&req);
        if resp.status < 0 {
            return None;
        }
        let host_id = resp.status;
        let primary_host_id = resp.out0 as i32;
        // Payload format: [norm_len: u16][norm_name][primary_name]
        let (norm_name, primary_name) = if payload.len() >= 2 {
            let nlen = u16::from_le_bytes([payload[0], payload[1]]) as usize;
            if 2 + nlen <= payload.len() {
                let n = core::str::from_utf8(&payload[2..2 + nlen]).unwrap_or(name);
                let p = core::str::from_utf8(&payload[2 + nlen..]).unwrap_or(n);
                (String::from(n), String::from(p))
            } else {
                (String::from(name), String::from(name))
            }
        } else {
            (String::from(name), String::from(name))
        };
        let id = self.zones.len() as i32;
        self.ids.insert(key, id);
        self.zones.push(ZoneRecord {
            name: norm_name,
            primary_id: id,
            backend: ZoneBackend::HostFallback { host_id },
        });
        if primary_host_id != host_id && !primary_name.eq_ignore_ascii_case(name) {
            if let Some(pid) = self.get(&primary_name) {
                self.zones[id as usize].primary_id = pid;
            }
        }
        Some(id)
    }

    pub fn name(&self, id: i32) -> Option<&str> {
        let idx = usize::try_from(id).ok()?;
        Some(self.zones.get(idx)?.name.as_str())
    }

    pub fn primary(&self, id: i32) -> Option<i32> {
        let idx = usize::try_from(id).ok()?;
        Some(self.zones.get(idx)?.primary_id)
    }

    pub fn offset(&self, id: i32, seconds: i64) -> Option<i32> {
        let idx = usize::try_from(id).ok()?;
        let rec = self.zones.get(idx)?;
        match rec.backend {
            ZoneBackend::Utc => Some(0),
            ZoneBackend::Slot0(view) => Some(view.offset(seconds)),
            ZoneBackend::HostFallback { host_id } => {
                let req = HostCallRequest {
                    op: HOST_OP_TZ_OFFSET,
                    arg0: host_id as u64,
                    arg1: seconds as u64,
                    ..Default::default()
                };
                let (resp, _) = (self.host_call)(&req);
                if resp.status == i32::MIN {
                    None
                } else {
                    Some(resp.status)
                }
            }
        }
    }

    pub fn abbreviation_packed(&self, id: i32, seconds: i64) -> i64 {
        let Some(idx) = usize::try_from(id).ok() else {
            return 0;
        };
        let Some(rec) = self.zones.get(idx) else {
            return 0;
        };
        let text: &[u8] = match rec.backend {
            ZoneBackend::Utc => b"UTC",
            ZoneBackend::Slot0(view) => view.offset_info(seconds).1.as_bytes(),
            ZoneBackend::HostFallback { host_id } => {
                let req = HostCallRequest {
                    op: HOST_OP_TZ_OFFSET,
                    arg0: host_id as u64,
                    arg1: seconds as u64,
                    ..Default::default()
                };
                let (_resp, payload) = (self.host_call)(&req);
                payload
            }
        };
        if text.is_empty() || text.len() > 7 || !text.is_ascii() {
            return 0;
        }
        let mut packed = (text.len() as i64) << 56;
        for (i, &b) in text.iter().enumerate() {
            packed |= i64::from(b) << (i * 8);
        }
        packed
    }

    pub fn candidates(&self, id: i32, local: i64) -> Option<(i32, [i64; 3])> {
        let idx = usize::try_from(id).ok()?;
        let rec = self.zones.get(idx)?;
        match rec.backend {
            ZoneBackend::Utc => Some((1, [0, 0, 0])),
            ZoneBackend::Slot0(view) => Some(view.candidates(local)),
            ZoneBackend::HostFallback { host_id } => {
                let req = HostCallRequest {
                    op: HOST_OP_TZ_CANDIDATES,
                    arg0: host_id as u64,
                    arg1: local as u64,
                    ..Default::default()
                };
                let (resp, _) = (self.host_call)(&req);
                if resp.status < 0 {
                    None
                } else {
                    Some((resp.status, [resp.out0 as i64, resp.out1 as i64, resp.out2 as i64]))
                }
            }
        }
    }

    pub fn transition(&self, id: i32, seconds: i64, next: bool) -> Option<i64> {
        let idx = usize::try_from(id).ok()?;
        let rec = self.zones.get(idx)?;
        match rec.backend {
            ZoneBackend::Utc => None,
            ZoneBackend::Slot0(view) => view.transition(seconds, next),
            ZoneBackend::HostFallback { host_id } => {
                let req = HostCallRequest {
                    op: HOST_OP_TZ_TRANSITION,
                    flags: u32::from(next),
                    arg0: host_id as u64,
                    arg1: seconds as u64,
                    ..Default::default()
                };
                let (resp, _) = (self.host_call)(&req);
                if resp.status > 0 {
                    Some(resp.out0 as i64)
                } else {
                    None
                }
            }
        }
    }

    /// Local zone's offset at `time_ms` and period `[start_ms, end_ms)`.
    pub fn local_period(&mut self, time_ms: f64) -> (f64, f64, f64) {
        if !time_ms.is_finite() {
            return (0.0, f64::NEG_INFINITY, f64::INFINITY);
        }
        let id = self.local_id();
        let seconds = libm::floor(time_ms / 1000.0) as i64;
        let offset = self.offset(id, seconds).unwrap_or(0);
        let end = self
            .transition(id, seconds, true)
            .map_or(f64::INFINITY, |s| (s as f64) * 1000.0);
        let start = match self.transition(id, seconds, false) {
            Some(s) if self.offset(id, s).unwrap_or(0) == offset => (s as f64) * 1000.0,
            Some(_) => (seconds as f64) * 1000.0,
            None => f64::NEG_INFINITY,
        };
        (f64::from(offset) * 1000.0, start, end)
    }

    /// Zero-exit lookup helper for `offscript:intl::locale_op(5)` (`time_zone`).
    pub fn intl_time_zone_name(&self, name: &str) -> Option<&'static str> {
        if name.eq_ignore_ascii_case("UTC") {
            return Some("UTC");
        }
        let pack = self.pack?;
        Some(pack.find(name)?.name)
    }

    /// Zero-exit lookup helper for `offscript:intl::locale_op(6)` (`time_zone_offset`).
    pub fn intl_time_zone_offset(&self, name: &str, epoch_ms: f64) -> Option<i32> {
        let secs = libm::floor(epoch_ms / 1000.0) as i64;
        if name == "UTC" {
            return Some(0);
        }
        let pack = self.pack?;
        let packed = pack.find(name)?;
        let view = TzifView::parse(packed.tzif_bytes)?;
        Some(view.offset(secs))
    }
}
