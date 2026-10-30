//! Time zones for the engine: UTC and its aliases are built in, every other
//! named zone comes from the host through the `ferroscript:temporal` imports
//! (docs/temporal.md, "Time zones"). Offset time zones never reach here;
//! temporal_rs handles them itself.
//!
//! A [`TimeZoneId`] names a zone by two numbers. Built-in aliases use their
//! index in [`UTC_ALIASES`] as the normalized id and [`UTC_DATA`] as the
//! resolved id; host zones add [`HOST_BASE`] to the host's own id for both.
//! Host ids are stable for the life of one store (instance), and so is every
//! record that holds one.

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;
use timezone_provider::TimeZoneProviderError;
use timezone_provider::epoch_nanoseconds::EpochNanoseconds;
use timezone_provider::provider::{
    CandidateEpochNanoseconds, EpochNanosecondsAndOffset, GapEntryOffsets, IsoDateTime,
    NormalizedId, ResolvedId, TimeZoneId, TimeZoneProvider, TransitionDirection,
    UtcOffsetSeconds,
};

type Result<T> = core::result::Result<T, TimeZoneProviderError>;

/// The IANA names whose primary identifier is "UTC" (ECMA-262 and ECMA-402:
/// links to Etc/UTC and Etc/GMT, and those two themselves), in their
/// case-normalized spelling. They work without host data.
pub(crate) const UTC_ALIASES: [&str; 18] = [
    "UTC", "Etc/UTC", "Etc/GMT", "GMT", "Etc/UCT", "Etc/Universal", "Etc/Zulu", "UCT",
    "Universal", "Zulu", "Etc/GMT+0", "Etc/GMT-0", "Etc/GMT0", "Etc/Greenwich", "GMT+0", "GMT-0",
    "GMT0", "Greenwich",
];
/// The resolved id of every UTC alias: a zone that is always at offset zero.
const UTC_DATA: usize = 0;
/// Host zone ids start here in both halves of a [`TimeZoneId`].
const HOST_BASE: usize = 1 << 20;

#[cfg(target_arch = "wasm32")]
mod host {
    #[link(wasm_import_module = "ferroscript:temporal")]
    unsafe extern "C" {
        /// The host's id of the named zone `name` (UTF-8, matched ASCII
        /// case-insensitively), or -1 if the host knows no such zone.
        pub fn tz_get(name: *const u8, length: u32) -> i32;
        /// Write the zone's case-normalized identifier (UTF-8) to `out` if it
        /// fits in `capacity` bytes; return its length.
        pub fn tz_name(id: i32, out: *mut u8, capacity: u32) -> i32;
        /// The id of the zone's primary identifier.
        pub fn tz_primary(id: i32) -> i32;
        /// The zone's UTC offset in seconds at `epoch_seconds`.
        pub fn tz_offset(id: i32, epoch_seconds: i64) -> i32;
        /// The UTC offsets in effect for the wall-clock time `local_seconds`
        /// (seconds since 1970-01-01T00:00 local time): returns 1 or 2 and
        /// writes the offsets to `out[0..count]`, earlier instant first, or
        /// returns 0 in a gap and writes the offsets before and after it and
        /// the transition's epoch seconds to `out[0..3]`.
        pub fn tz_candidates(id: i32, local_seconds: i64, out: *mut i64) -> i32;
        /// The first transition after (direction 0) or the last before
        /// (direction 1) `epoch_seconds` that changes the UTC offset: returns
        /// 1 and writes its epoch seconds to `out[0]`, or 0 if there is none.
        pub fn tz_transition(id: i32, epoch_seconds: i64, direction: i32, out: *mut i64) -> i32;
        /// The current time in nanoseconds since the epoch.
        pub fn now_ns() -> i64;
        /// Write the host's current time zone identifier (UTF-8) to `out` if
        /// it fits in `capacity` bytes; return its length (0 for UTC).
        pub fn system_time_zone(out: *mut u8, capacity: u32) -> i32;
    }
}

/// Native builds (the crate's tests) have no host: only UTC exists.
#[cfg(not(target_arch = "wasm32"))]
mod host {
    pub unsafe fn tz_get(_: *const u8, _: u32) -> i32 { -1 }
    pub unsafe fn tz_name(_: i32, _: *mut u8, _: u32) -> i32 { 0 }
    pub unsafe fn tz_primary(id: i32) -> i32 { id }
    pub unsafe fn tz_offset(_: i32, _: i64) -> i32 { 0 }
    pub unsafe fn tz_candidates(_: i32, _: i64, out: *mut i64) -> i32 {
        unsafe { *out = 0 };
        1
    }
    pub unsafe fn tz_transition(_: i32, _: i64, _: i32, _: *mut i64) -> i32 { 0 }
    pub unsafe fn now_ns() -> i64 { 0 }
    pub unsafe fn system_time_zone(_: *mut u8, _: u32) -> i32 { 0 }
}

fn unknown() -> TimeZoneProviderError {
    TimeZoneProviderError::Range("Unknown time zone identifier")
}

fn host_id(id: usize) -> Result<i32> {
    id.checked_sub(HOST_BASE).and_then(|id| i32::try_from(id).ok()).ok_or(unknown())
}

/// The UTC alias spelled `name` in any ASCII case.
fn utc_alias(name: &[u8]) -> Option<usize> {
    UTC_ALIASES.iter().position(|alias| alias.as_bytes().eq_ignore_ascii_case(name))
}

/// The current time from the host.
pub(crate) fn now_ns() -> i128 {
    // SAFETY: a scalar host call.
    i128::from(unsafe { host::now_ns() })
}

/// The host's current time zone identifier; empty for UTC or no host.
pub(crate) fn system_time_zone() -> String {
    let mut buffer: Vec<u8> = Vec::with_capacity(64);
    loop {
        let capacity = buffer.capacity();
        // SAFETY: the host writes at most `capacity` bytes.
        let length = unsafe { host::system_time_zone(buffer.as_mut_ptr(), capacity as u32) };
        let length = usize::try_from(length).unwrap_or(0);
        if length <= capacity {
            // SAFETY: the host initialized `length` bytes.
            unsafe { buffer.set_len(length) };
            return String::from_utf8(buffer).unwrap_or_default();
        }
        buffer.reserve(length);
    }
}

fn seconds_to_ns(seconds: i64) -> EpochNanoseconds {
    EpochNanoseconds::from(i128::from(seconds) * 1_000_000_000)
}

/// The engine's [`TimeZoneProvider`]: built-in UTC aliases, host zones.
pub(crate) struct HostZones;

impl TimeZoneProvider for HostZones {
    fn get(&self, ident: &[u8]) -> Result<TimeZoneId> {
        if let Some(index) = utc_alias(ident) {
            return Ok(TimeZoneId { normalized: NormalizedId(index), resolved: ResolvedId(UTC_DATA) });
        }
        // SAFETY: the host reads `ident.len()` bytes of the slice.
        let id = unsafe { host::tz_get(ident.as_ptr(), ident.len() as u32) };
        let id = usize::try_from(id).map_err(|_| unknown())?;
        Ok(TimeZoneId { normalized: NormalizedId(HOST_BASE + id), resolved: ResolvedId(HOST_BASE + id) })
    }

    fn identifier(&self, id: TimeZoneId) -> Result<Cow<'_, str>> {
        if let Some(alias) = UTC_ALIASES.get(id.normalized.0) {
            return Ok(Cow::Borrowed(alias));
        }
        let host = host_id(id.normalized.0)?;
        let mut buffer: Vec<u8> = Vec::with_capacity(64);
        loop {
            let capacity = buffer.capacity();
            // SAFETY: the host writes at most `capacity` bytes.
            let length = unsafe { host::tz_name(host, buffer.as_mut_ptr(), capacity as u32) };
            let length = usize::try_from(length).map_err(|_| unknown())?;
            if length <= capacity {
                // SAFETY: the host initialized `length` bytes.
                unsafe { buffer.set_len(length) };
                return String::from_utf8(buffer).map(Cow::Owned).map_err(|_| unknown());
            }
            buffer.reserve(length);
        }
    }

    fn canonicalized(&self, id: TimeZoneId) -> Result<TimeZoneId> {
        if id.normalized.0 < UTC_ALIASES.len() {
            return Ok(TimeZoneId { normalized: NormalizedId(0), resolved: id.resolved });
        }
        let host = host_id(id.normalized.0)?;
        // SAFETY: a scalar host call.
        let primary = unsafe { host::tz_primary(host) };
        let primary = usize::try_from(primary).map_err(|_| unknown())?;
        Ok(TimeZoneId { normalized: NormalizedId(HOST_BASE + primary), resolved: id.resolved })
    }

    fn candidate_nanoseconds_for_local_epoch_nanoseconds(
        &self,
        id: TimeZoneId,
        local: IsoDateTime,
    ) -> Result<CandidateEpochNanoseconds> {
        let local_ns = local.as_nanoseconds().0;
        if id.resolved.0 == UTC_DATA {
            return Ok(CandidateEpochNanoseconds::One(EpochNanosecondsAndOffset {
                ns: EpochNanoseconds::from(local_ns),
                offset: UtcOffsetSeconds(0),
            }));
        }
        let host = host_id(id.resolved.0)?;
        // Transitions fall on whole seconds, so the second containing the
        // local time decides; the sub-second part carries over.
        let local_seconds = local_ns.div_euclid(1_000_000_000) as i64;
        let mut out = [0i64; 3];
        // SAFETY: the host writes at most three values.
        let count = unsafe { host::tz_candidates(host, local_seconds, out.as_mut_ptr()) };
        let candidate = |offset: i64| EpochNanosecondsAndOffset {
            ns: EpochNanoseconds::from(local_ns - i128::from(offset) * 1_000_000_000),
            offset: UtcOffsetSeconds(offset),
        };
        Ok(match count {
            0 => CandidateEpochNanoseconds::Zero(GapEntryOffsets {
                offset_before: UtcOffsetSeconds(out[0]),
                offset_after: UtcOffsetSeconds(out[1]),
                transition_epoch: seconds_to_ns(out[2]),
            }),
            1 => CandidateEpochNanoseconds::One(candidate(out[0])),
            2 => CandidateEpochNanoseconds::Two([candidate(out[0]), candidate(out[1])]),
            _ => return Err(unknown()),
        })
    }

    fn transition_nanoseconds_for_utc_epoch_nanoseconds(
        &self,
        id: TimeZoneId,
        epoch_nanoseconds: i128,
    ) -> Result<UtcOffsetSeconds> {
        if id.resolved.0 == UTC_DATA {
            return Ok(UtcOffsetSeconds(0));
        }
        let host = host_id(id.resolved.0)?;
        let seconds = epoch_nanoseconds.div_euclid(1_000_000_000) as i64;
        // SAFETY: a scalar host call.
        let offset = unsafe { host::tz_offset(host, seconds) };
        if offset == i32::MIN {
            return Err(unknown());
        }
        Ok(UtcOffsetSeconds(i64::from(offset)))
    }

    fn get_time_zone_transition(
        &self,
        id: TimeZoneId,
        epoch_nanoseconds: i128,
        direction: TransitionDirection,
    ) -> Result<Option<EpochNanoseconds>> {
        if id.resolved.0 == UTC_DATA {
            return Ok(None);
        }
        let host = host_id(id.resolved.0)?;
        // Transitions are whole seconds: the next one after t is the next
        // after floor(t), the previous one before t the previous before
        // ceil(t).
        let (seconds, direction) = match direction {
            TransitionDirection::Next => (epoch_nanoseconds.div_euclid(1_000_000_000), 0),
            TransitionDirection::Previous => (-(-epoch_nanoseconds).div_euclid(1_000_000_000), 1),
        };
        let mut out = [0i64; 1];
        // SAFETY: the host writes at most one value.
        let found = unsafe { host::tz_transition(host, seconds as i64, direction, out.as_mut_ptr()) };
        Ok((found == 1).then(|| seconds_to_ns(out[0])))
    }
}
