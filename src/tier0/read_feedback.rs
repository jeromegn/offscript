//! Property paths observed by the interpreter. The compiler never bakes a
//! Store's shapes, slots or watch epochs into shared code. A hint selects a
//! guard for a *promoted* site's own live cache, so even a completely wrong
//! prediction (another worker, or another use of the same name) is safe.
use super::{Body, Op};
use std::collections::BTreeMap;

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(feature = "adaptive-codegen")
        && *ON.get_or_init(|| std::env::var_os("OFFSCRIPT_READ_FEEDBACK").is_none_or(|v| v != "0"))
}

// The directory follows the final return and precedes the optional call
// table. No extra work on an interpreted read and no extra GC roots.
const MAGIC: u32 = u32::from_le_bytes(*b"rdP1");
const MAX_SITES: usize = 64;
const BATCH_LIMIT: usize = 512;
const GET_LEN: usize = 5 + crate::lookups::SITE_BYTES;

pub(super) fn append(body: &mut Body) {
    if !enabled() || body.no_tierup || body.fixups.is_empty() {
        return;
    }
    let end = body.code.len();
    let mut count = 0u16;
    for &at in &body.fixups {
        let Some(pc) = at.checked_sub(1).and_then(|pc| u16::try_from(pc).ok()) else {
            continue;
        };
        let pos = usize::from(pc);
        if pos < 36 || pos + GET_LEN > end || body.code[pos] != Op::Get.primary() {
            continue;
        }
        body.code.extend(pc.to_le_bytes());
        count += 1;
        if usize::from(count) == MAX_SITES {
            break;
        }
    }
    if count != 0 {
        body.code.extend(count.to_le_bytes());
        body.code.extend(MAGIC.to_le_bytes());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hint {
    Own,
    Inherited,
    Missing,
    Accessor,
    InheritedAccessor,
}

pub(crate) type Snapshot = BTreeMap<u32, Vec<(i32, Hint)>>;

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(at..)?.get(..4)?.try_into().ok()?,
    ))
}

fn indexed(data: &[u8], record: usize) -> Option<(&[u8], &[u8])> {
    let end = word(data, record.checked_add(24)?)? as usize;
    let mut code = data.get(record..end)?;
    if word(code, code.len().checked_sub(4)?)? == super::CALL_SITES_MAGIC {
        let n = word(code, code.len().checked_sub(8)?)? as usize;
        code = code.get(..code.len().checked_sub(n.checked_mul(8)?.checked_add(12)?)?)?;
    }
    split_directory(code)
}

pub(super) fn split_directory(code: &[u8]) -> Option<(&[u8], &[u8])> {
    let len = code.len().checked_sub(6)?;
    if word(code, len + 2)? != MAGIC {
        return None;
    }
    let count = usize::from(u16::from_le_bytes([code[len], code[len + 1]]));
    if !(1..=MAX_SITES).contains(&count) {
        return None;
    }
    let start = len.checked_sub(count * 2)?;
    Some((&code[..start], &code[start..len]))
}

pub(crate) fn hint_from_cell(cell: &[u8]) -> Option<Hint> {
    if cell.len() < crate::lookups::SITE_BYTES {
        return None;
    }
    let tag = word(cell, 24)? as i32;
    Some(match tag {
        1..=61439 => Hint::Own,
        -61439..=-1 => Hint::Accessor,
        0 if (512..1024).contains(&word(cell, 20)?) && (word(cell, 8)? as i32) > 0 => Hint::Missing,
        0 if word(cell, 20)? == 1 && (1..=61439).contains(&(word(cell, 8)? as i32)) => {
            match word(cell, 16)? as i32 {
                2..=61439 => Hint::Inherited,
                -61439..=-2 => Hint::InheritedAccessor,
                _ => return None,
            }
        }
        65536.. if (1..61440).contains(&(tag & 65535)) => Hint::Inherited,
        _ => return None,
    })
}

fn observation(code: &[u8], pc: usize) -> Option<(i32, Hint)> {
    if pc < 36 || code.get(pc)? != &Op::Get.primary() {
        return None;
    }
    let name = word(code, pc + 1)? as i32;
    if name <= 0 {
        return None;
    }
    let cell = code.get(pc + 5..pc + GET_LEN)?;
    Some((name, hint_from_cell(cell)?))
}

// Every worker with the same prediction should share a compile even if
// different numbers of sites with the same name ran during training.
pub(crate) fn canonicalize(sites: &mut Vec<(i32, Hint)>) {
    sites.sort_unstable_by_key(|s| s.0);
    let (mut start, mut kept) = (0, 0);
    while start < sites.len() {
        let (name, hint) = sites[start];
        let mut end = start + 1;
        let mut agrees = true;
        while end < sites.len() && sites[end].0 == name {
            agrees &= sites[end].1 == hint;
            end += 1;
        }
        if agrees {
            sites[kept] = (name, hint);
            kept += 1;
        }
        start = end;
    }
    sites.truncate(kept);
}

pub(crate) fn snapshot(data: &[u8], directory: usize, base: u32, ids: &[u32]) -> Snapshot {
    let mut result = Snapshot::new();
    let mut budget = BATCH_LIMIT;
    for &id in ids {
        let Some(at) = base
            .checked_add(id)
            .and_then(|i| (i as usize).checked_mul(4))
            .and_then(|at| directory.checked_add(at))
        else {
            continue;
        };
        let Some((code, offsets)) = word(data, at)
            .filter(|&p| p != 0)
            .and_then(|p| indexed(data, p as usize))
        else {
            continue;
        };
        let mut sites = Vec::new();
        for pair in offsets.chunks_exact(2).take(budget) {
            let pc = usize::from(u16::from_le_bytes([pair[0], pair[1]]));
            if let Some(site) = observation(code, pc) {
                sites.push(site);
            }
        }
        canonicalize(&mut sites);
        budget -= sites.len();
        if !sites.is_empty() {
            result.insert(id, sites);
        }
        if budget == 0 {
            break;
        }
    }
    result
}

/// Clamp the remaining Tier-0 countdown of an already-entered waiting call
/// target (`record` in linear memory) to at most `max_remaining` calls, opening
/// its parameter and call-site feedback window in place if `count + 64` would
/// otherwise have missed the exact `count + 64 == threshold` trigger in
/// `fs_tier0_cold`. Never mutates shared `deferred::FLAG` placeholder headers.
pub(crate) fn accelerate_waiting_record(
    data: &mut [u8],
    record: usize,
    max_remaining: u32,
    function_tables: bool,
) -> bool {
    if record < 36 || record.checked_add(36).is_none_or(|end| end > data.len()) {
        return false;
    }
    let (Some(count), Some(threshold), Some(flags), Some(end_u32)) = (
        word(data, record + 8),
        word(data, record + 12),
        word(data, record + 20),
        word(data, record + 24),
    ) else {
        return false;
    };
    if flags & super::deferred::FLAG != 0
        || threshold == 0
        || threshold == u32::MAX
        || count >= threshold
    {
        return false;
    }
    let target_threshold = count.saturating_add(max_remaining.max(1));
    if threshold <= target_threshold {
        return false;
    }
    let end = end_u32 as usize;
    // If the 64-call feedback window has not opened yet (`count + 64 < threshold`)
    // and the new threshold brings `count` inside the 64-call window, open the
    // param and call-site feedback window now just like `fs_tier0_feedback_window(record, 0)`.
    if count.saturating_add(64) < threshold
        && count.saturating_add(64) >= target_threshold
        && end >= record + 36
        && end <= data.len()
    {
        if function_tables
            && crate::param_feedback::collecting()
            && (flags & (super::HAS_PARAM_FEEDBACK | super::deferred::FLAG)) == super::HAS_PARAM_FEEDBACK
            && (flags & super::PARAM_FEEDBACK_OPEN) == 0
        {
            let opened = flags | super::PARAM_FEEDBACK_OPEN | super::PARAM_FEEDBACK_SECOND;
            data[record + 20..record + 24].copy_from_slice(&opened.to_le_bytes());
        }
        if function_tables
            && crate::call_feedback::collecting()
            && !crate::call_feedback::full_recording()
            && end >= record + 44
            && word(data, end - 4) == Some(super::CALL_SITES_MAGIC)
        {
            let table_end = end - 8;
            if let Some(n) = word(data, table_end)
                && let Some(table_bytes) = (n as usize).checked_mul(8)
                && let Some(at) = table_end.checked_sub(table_bytes)
                && at >= record + 40
                && word(data, at - 4).is_some_and(|hdr| (hdr & 0x8000_0000) == 0)
            {
                let mut cur = at;
                while cur < table_end {
                    if let Some(rel) = word(data, cur)
                        && let Some(pc) = record.checked_add(rel as usize)
                        && pc >= record + 36
                        && pc < at - 4
                    {
                        let op = data[pc];
                        if let Some(idx) = super::CALL_OPS.iter().position(|&c| c == op) {
                            data[pc] = super::FEEDBACK_CALL + idx as u8;
                        }
                    }
                    cur += 8;
                }
            }
        }
    }
    data[record + 12..record + 16].copy_from_slice(&target_threshold.to_le_bytes());
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tier0::deferred;
    use jawsm::lazy::LazyKind;

    #[test]
    fn read_directory_survives_placement_and_optional_call_table() {
        let record = 4096;
        for source in [
            "function f(p) { return p.x; }",
            "function f(p, g) { return g(p.x); }",
        ] {
            let body = deferred::emit(source, LazyKind::Declaration, false).unwrap();
            let mut header = [0; 36];
            header[12..16].copy_from_slice(&100u32.to_le_bytes());
            let unit = deferred::place(
                &body,
                record as u32,
                &header,
                &[],
                |_| Ok(Some(200)),
                |_| None,
            )
            .unwrap();
            let mut data = vec![0; record];
            data[..4].copy_from_slice(&(record as u32).to_le_bytes());
            data.extend(unit.data);
            assert!(snapshot(&data, 0, 0, &[0]).is_empty());
            if !enabled() {
                assert!(indexed(&data, record).is_none());
                continue;
            }
            let (_, offsets) = indexed(&data, record).expect("named read");
            assert_eq!(offsets.len(), 2);
            let pc = record + usize::from(u16::from_le_bytes(offsets.try_into().unwrap()));
            assert_eq!(data[pc], Op::Get.primary());
            for (tag, mode, held, kind) in [
                (5i32, 0i32, 0i32, Hint::Own),
                (-8, 0, 0, Hint::Accessor),
                (0x10002, 0, 0, Hint::Inherited),
                (0, 1, 9, Hint::Inherited),
                (0, 1, -9, Hint::InheritedAccessor),
                (0, 513, 0, Hint::Missing),
            ] {
                data[pc + 13..pc + 17].copy_from_slice(&1i32.to_le_bytes());
                data[pc + 21..pc + 25].copy_from_slice(&held.to_le_bytes());
                data[pc + 25..pc + 29].copy_from_slice(&mode.to_le_bytes());
                data[pc + 29..pc + 33].copy_from_slice(&tag.to_le_bytes());
                assert_eq!(snapshot(&data, 0, 0, &[0])[&0], [(200, kind)]);
            }
            // Corruption, underflow or a deferred header cannot yield a profile.
            data[record + 24..record + 28].fill(0xff);
            assert!(snapshot(&data, 0, 0, &[0]).is_empty());
            assert!(snapshot(&data, usize::MAX, 2, &[0]).is_empty());
        }
    }

    #[test]
    fn conflicting_reads_are_ignored_and_same_path_reads_share_a_key() {
        use Hint::*;
        let mut rows = vec![
            (2, Own),
            (1, Inherited),
            (2, Missing),
            (3, Accessor),
            (2, Own),
            (1, Inherited),
        ];
        canonicalize(&mut rows);
        assert_eq!(rows, [(1, Inherited), (3, Accessor)]);
    }

    #[test]
    fn feedback_is_bounded_and_does_not_keep_shape_ids() {
        assert_eq!(observation(&[], usize::MAX), None);
        let mut code = vec![0; 36 + GET_LEN];
        code[36] = Op::Get.primary();
        code[37..41].copy_from_slice(&456u32.to_le_bytes());
        for (tag, hint) in [
            (32, Some(Hint::Own)),
            (211, Some(Hint::Own)),
            (0, None),
            (61440, None),
            (65536, None),
            (i32::MIN, None),
        ] {
            code[65..69].copy_from_slice(&tag.to_le_bytes());
            assert_eq!(observation(&code, 36), hint.map(|h| (456, h)));
        }
    }

    #[test]
    fn accelerate_waiting_record_clamps_threshold_opens_window_and_skips_deferred() {
        let record = 64usize;
        let body = deferred::emit("function f(p, g) { return g(p.x); }", LazyKind::Declaration, false).unwrap();
        let mut header = [0u8; 36];
        header[12..16].copy_from_slice(&1000u32.to_le_bytes()); // threshold = 1000
        let unit = deferred::place(
            &body,
            record as u32,
            &header,
            &[],
            |_| Ok(Some(200)),
            |_| None,
        )
        .unwrap();
        let mut data = vec![0u8; record];
        data.extend(unit.data);
        // Simulate an active record after 5 calls whose 64-call feedback window is still closed.
        data[record + 8..record + 12].copy_from_slice(&5u32.to_le_bytes());
        let closed_flags = word(&data, record + 20).unwrap()
            & !(super::super::PARAM_FEEDBACK_OPEN | super::super::PARAM_FEEDBACK_SECOND);
        data[record + 20..record + 24].copy_from_slice(&closed_flags.to_le_bytes());

        // Deferred headers are never mutated.
        let mut deferred_data = data.clone();
        deferred_data[record + 20..record + 24]
            .copy_from_slice(&(closed_flags | deferred::FLAG).to_le_bytes());
        assert!(!accelerate_waiting_record(&mut deferred_data, record, 24, true));
        assert_eq!(word(&deferred_data, record + 12), Some(1000));

        // Active waiting record clamps threshold from 1000 -> 5 + 24 = 29 and opens feedback window.
        assert!(accelerate_waiting_record(&mut data, record, 24, true));
        assert_eq!(word(&data, record + 12), Some(29));
        let flags = word(&data, record + 20).unwrap();
        assert_ne!(flags & super::super::PARAM_FEEDBACK_OPEN, 0);
        // Second clamp is a no-op once threshold <= count + 24.
        assert!(!accelerate_waiting_record(&mut data, record, 24, true));
    }
}
