//! Dominated plain-object propagation, pure-region shape reuse, compact
//! monomorphic read/store ICs, and unit-local method dispatch for large
//! promoted JS bodies (`OFFSCRIPT_COMPACT_IC=0` to disable).
//!
//! Small promoted functions call `$fs_unit_read_at` / `$fs_unit_store_at` /
//! `$fs_unit_method_at`, which Cranelift inlines. Large bodies (`normalizeProps`,
//! React Flight's `serialize`/`eK`, framework SSR renderers) call the imported
//! `$fs_read_named_property_at`, `$set_property_value_at`, and
//! `$fs_read_method_at`, incurring cross-module vmctx switches and indirect calls.
//!
//! This pass exploits a runtime invariant of `wasm.rs`:
//!
//! * Once a JS value passes `br_on_cast (ref $Object)` and `Object.$value ==
//!   null`, it can never later become a Proxy, TypedArray, or String wrapper
//!   (all exotic `$value` slots are assigned only at construction). Its
//!   `$shape` and `$values` can still change across calls or misses, so sites
//!   after arbitrary calls re-read the live `$shape` and compare
//!   `shape.id + 1 == cell[24]`.
//! * A receiver local accessed at multiple sites in a function is decoded once
//!   into a dominated `(ref null $Object)` local (`$fs_po_k`), reusing that
//!   typed reference across branches and arbitrary JS calls.
//! * Within a pure region (no side-effecting calls or writes to the receiver),
//!   consecutive sites on the same receiver also reuse `$fs_cic_shape`
//!   (`shape.id + 1`) and `$fs_cic_values`, reducing a dominated access to
//!   ~7 Wasm ops with zero object/shape/values loads. Any miss resets
//!   `$fs_cic_shape` to `i32::MIN`.
//! * Remaining `$fs_read_method_at` calls in large promoted bodies are routed
//!   to a single non-inlined unit-local `$fs_unit_method_large` helper covering
//!   plain Objects, Collections (Set/Map), WeakCollections, RegExps, Strings,
//!   and Arrays — saving cross-module call overhead with zero inline bloat.
use crate::allocator::flat_body;
use crate::late_cleanup::for_each_list;
use crate::name_collections::{NameMap, NameSet};
use std::collections::{BTreeMap, BTreeSet};
use tarnik_ast::{Name, Signature, WasmType as T, WatFunction, WatInstruction as W, WatModule};

const MAX_FUNC_SITES: usize = 10;
const MAX_FUNC_SITES_TIER2: usize = 40;
const MAX_BATCH_SITES: usize = 20;
const MAX_BATCH_SITES_CAP: usize = 64;
const MAX_BATCH_SITES_TIER2_CAP: usize = 640;
/// Bounds the retained layout of one function (React's `eK` has 400 sites).
const MAX_RECORDED_SITES_PER_FUNC: usize = 512;
/// A harvested site ran in its Tier-1 fragment, however deep it is nested.
const MAX_HARVESTED_DEPTH: usize = 12;
const MAX_PO_LOCALS: usize = 3;
const INVALID_SHAPE: i32 = i32::MIN;
const MIN_LARGE_METHOD_SITES: usize = 6;

fn batch_budget(body_count: usize, harvested: bool) -> usize {
    if harvested {
        (body_count * 8).clamp(96, MAX_BATCH_SITES_TIER2_CAP)
    } else {
        MAX_BATCH_SITES.max((body_count * 5).min(MAX_BATCH_SITES_CAP))
    }
}

fn func_budget(harvested: bool) -> usize {
    if harvested {
        MAX_FUNC_SITES_TIER2
    } else {
        MAX_FUNC_SITES
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HarvestedKind {
    OwnData,
    OwnGetter,
    ProtoData,
    ProtoGetter,
    /// Neither the receiver nor its watched prototype chain has the name.
    Absent,
}

/// Constant-shape property/method/getter fast path harvested from a retiring
/// Tier-1 fragment's live 32-byte linear-memory IC cell for a Tier-2 consolidated
/// unit (`Origin::Consolidate`), verified against `fs_property_shape_hints`
/// whenever loaded from the shared multi-worker `.tier` cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HarvestedOwn {
    pub kind: HarvestedKind,
    pub shape1: i32,
    pub slot1: i32,
    pub shape2: Option<(i32, i32)>,
    pub key_offset: u32,
}

/// What the code of a harvested site bakes in: where the property lies. The
/// shapes that place it there are numbered in the order in which a Store created
/// them, so two workers rarely agree on one. The code compares with globals of
/// its instance instead, which each Store sets when it installs the unit
/// (`HarvestedOwn::words`), and so all workers can share it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SiteForm {
    pub kind: HarvestedKind,
    /// The receiver has no own properties. Every Store numbers that shape alike.
    pub root: bool,
    pub slot1: i32,
    pub slot2: Option<i32>,
}

/// A site's word that no shape equals: not `$key_filter`'s zero, a compact
/// word (up to 61,439) or a dictionary's (from `0x4000_0000`).
pub(crate) const NO_SHAPE: i32 = 0x3fff_ffff;

impl HarvestedOwn {
    pub(crate) fn form(&self) -> SiteForm {
        SiteForm {
            kind: self.kind,
            root: self.shape1 == 1,
            slot1: self.slot1,
            slot2: self.shape2.map(|(_, slot)| slot),
        }
    }

    /// The words that a site of this form compares with.
    pub(crate) fn words(&self) -> [i32; 2] {
        [self.shape1, self.shape2.map_or(NO_SHAPE, |(shape, _)| shape)]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum IcSiteKind {
    Read,
    Store,
    Method,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecordedIcSite {
    /// Byte offset of the 32-byte IC cell relative to the unit's `data_start`.
    pub rel_offset: u32,
    pub kind: IcSiteKind,
    pub name_bytes: Vec<u8>,
    /// Where the unit's data has this site's two shape words, if its code has
    /// a constant path.
    pub constant: Option<(u32, SiteForm)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FunctionIcLayout {
    pub local_id: u32,
    pub sites: Vec<RecordedIcSite>,
}

/// Per-function harvested `(kind, name_bytes, occurrence) -> HarvestedOwn`.
pub(crate) type HarvestedSnapshots = BTreeMap<u32, BTreeMap<(IcSiteKind, Vec<u8>, u16), HarvestedOwn>>;

/// Extract a compile-time constant monomorphic or 2-way bimorphic own-property
/// `(shape_word, slot)` specialization from a live 32-byte Tier-1 read IC cell.
pub(crate) fn harvest_own_cell(cell: &[u8]) -> Option<HarvestedOwn> {
    if cell.len() < super::SITE_BYTES {
        return None;
    }
    let word = |at: usize| -> i32 { i32::from_le_bytes(cell[at..at + 4].try_into().unwrap()) };
    let shape1 = word(24);
    let slot1 = word(28);
    if !(1..=61439).contains(&shape1) || !(0..64).contains(&slot1) {
        return None;
    }
    let mode = word(8);
    if mode == -16 {
        // 4-way compact PIC: word 4 = 2nd shape/slot, word 12 = 3rd, word 16 = 4th.
        // Only bake a 2-way constant IC when at most 2 shapes were observed (`word(12) == 0`).
        if word(12) != 0 {
            return None;
        }
        let packed2 = word(4);
        if packed2 == 0 {
            return Some(HarvestedOwn {
                kind: HarvestedKind::OwnData,
                shape1,
                slot1,
                shape2: None,
                key_offset: 0,
            });
        }
        let shape2 = ((packed2 as u32) >> 6) as i32;
        let slot2 = packed2 & 63;
        if (1..=61439).contains(&shape2) && shape2 != shape1 {
            return Some(HarvestedOwn {
                kind: HarvestedKind::OwnData,
                shape1,
                slot1,
                shape2: Some((shape2, slot2)),
                key_offset: 0,
            });
        }
        return None;
    }
    if mode >= 0 {
        return Some(HarvestedOwn {
            kind: HarvestedKind::OwnData,
            shape1,
            slot1,
            shape2: None,
            key_offset: 0,
        });
    }
    None
}

/// Extract a compile-time constant monomorphic/bimorphic own-data, monomorphic
/// own-getter, or monomorphic depth-1 compact prototype data/method/getter
/// specialization from a live 32-byte Tier-1 read or method IC cell.
pub(crate) fn harvest_read_or_method_cell(cell: &[u8], is_method: bool) -> Option<HarvestedOwn> {
    if cell.len() < super::SITE_BYTES {
        return None;
    }
    let word = |at: usize| -> i32 { i32::from_le_bytes(cell[at..at + 4].try_into().unwrap()) };
    if !is_method {
        if let Some(own) = harvest_own_cell(cell) {
            return Some(own);
        }
    } else {
        let shape1 = word(24);
        let slot1 = word(28);
        if (2..=61439).contains(&shape1) && (0..64).contains(&slot1) && word(8) == 0 {
            return Some(HarvestedOwn {
                kind: HarvestedKind::OwnData,
                shape1,
                slot1,
                shape2: None,
                key_offset: 0,
            });
        }
    }
    let primary = word(24);
    let primary_slot = word(28);
    if (-61439..=-2).contains(&primary) && (0..64).contains(&primary_slot) && word(8) == 0 {
        return Some(HarvestedOwn {
            kind: HarvestedKind::OwnGetter,
            shape1: -primary,
            slot1: primary_slot,
            shape2: None,
            key_offset: 0,
        });
    }
    if !is_method
        && primary == 0
        && (512..1024).contains(&word(20))
        && (1..=61439).contains(&word(8))
    {
        return Some(HarvestedOwn {
            kind: HarvestedKind::Absent,
            shape1: word(8),
            slot1: 0,
            shape2: None,
            key_offset: 0,
        });
    }
    if word(20) == 1 {
        let recv_shape = word(8);
        let proto_slot = word(4);
        let proto_tag = word(16);
        if (1..=61439).contains(&recv_shape) && (0..64).contains(&proto_slot) {
            if (2..=61439).contains(&proto_tag)
                && (primary == 0 || (primary >= 65536 && (primary & 65535) == recv_shape))
            {
                return Some(HarvestedOwn {
                    kind: HarvestedKind::ProtoData,
                    shape1: recv_shape,
                    slot1: proto_slot,
                    shape2: Some((proto_tag, proto_slot)),
                    key_offset: 0,
                });
            }
            if (-61439..=-2).contains(&proto_tag) && primary == 0 {
                return Some(HarvestedOwn {
                    kind: HarvestedKind::ProtoGetter,
                    shape1: recv_shape,
                    slot1: proto_slot,
                    shape2: Some((-proto_tag, proto_slot)),
                    key_offset: 0,
                });
            }
        }
    }
    None
}

/// Extract a compile-time constant monomorphic or 2-way bimorphic own-data overwrite
/// `(shape_word, slot)` specialization from a live 32-byte Tier-1 store IC cell.
pub(crate) fn harvest_store_cell(cell: &[u8]) -> Option<HarvestedOwn> {
    if cell.len() < super::SITE_BYTES {
        return None;
    }
    let word = |at: usize| -> i32 { i32::from_le_bytes(cell[at..at + 4].try_into().unwrap()) };
    let shape1 = word(24);
    let slot1 = word(28);
    if !(1..=61439).contains(&shape1) || !(0..64).contains(&slot1) || word(8) != 0 {
        return None;
    }
    let p0 = word(0) as u32;
    let p1 = word(4) as u32;
    if p0 == 0 && p1 == 0 {
        return Some(HarvestedOwn {
            kind: HarvestedKind::OwnData,
            shape1,
            slot1,
            shape2: None,
            key_offset: 0,
        });
    }
    if p1 == 0 && (p0 >> 6) > 33554432 {
        let shape2 = ((p0 >> 6) - 33554432) as i32;
        let slot2 = (p0 & 63) as i32;
        if (1..=61439).contains(&shape2) && shape2 != shape1 {
            return Some(HarvestedOwn {
                kind: HarvestedKind::OwnData,
                shape1,
                slot1,
                shape2: Some((shape2, slot2)),
                key_offset: 0,
            });
        }
    }
    None
}

/// Copy epoch-independent scalar own-shape / 4-way compact PIC / own-accessor /
/// depth-1 direct-prototype words from an active Tier-1 32-byte IC cell into a
/// newly placed consolidated super-unit cell.
pub(crate) fn preseed_scalar_cell(src: &[u8], dst: &mut [u8]) -> bool {
    if src.len() < super::SITE_BYTES || dst.len() < super::SITE_BYTES {
        return false;
    }
    let word = |at: usize| -> i32 { i32::from_le_bytes(src[at..at + 4].try_into().unwrap()) };
    let shape1 = word(24);
    let slot1 = word(28);
    let mode = word(8);
    if (1..=61439).contains(&shape1) && (0..64).contains(&slot1) {
        if mode == -16 {
            dst[..32].copy_from_slice(&src[..32]);
            return true;
        }
        if mode == 0 && word(16) == 0 && word(20) == 0 {
            dst[..8].copy_from_slice(&src[..8]);
            dst[24..32].copy_from_slice(&src[24..32]);
            return true;
        }
    }
    if (-61439..=-2).contains(&shape1)
        && (0..64).contains(&slot1)
        && mode == 0
        && word(16) == 0
        && word(20) == 0
    {
        dst[24..32].copy_from_slice(&src[24..32]);
        return true;
    }
    // Only preseed depth-1 prototype accessor getters (`word(16) <= -2`).
    // Prototype data/method sites (`word(16) >= 2`) rely on `site[24..32]`
    // in `$fs_unit_method_at` / `$fs_pair_function`, so leaving them zeroed
    // lets their first read populate both `site[4..24]` and `site[24..32]`
    // at the current `$fs_watch_epoch`.
    if word(20) == 1
        && (1..=61439).contains(&mode)
        && (0..64).contains(&word(4))
        && (-61439..=-2).contains(&word(16))
    {
        dst[4..12].copy_from_slice(&src[4..12]);
        dst[16..24].copy_from_slice(&src[16..24]);
        return true;
    }
    false
}

/// Record placed 32-byte property IC cells of `function` right after `place_read_sites`
/// in deterministic AST pre-order so a later Tier-2 consolidation can harvest live
/// observations from linear memory and bind them to the consolidated unit's cells.
pub(crate) fn collect_function_ic_sites(
    function: &WatFunction,
    data_start: usize,
    mut resolve_name: impl FnMut(i32) -> Option<Vec<u8>>,
) -> Vec<RecordedIcSite> {
    fn walk(
        list: &[W],
        data_start: usize,
        resolve_name: &mut dyn FnMut(i32) -> Option<Vec<u8>>,
        out: &mut Vec<RecordedIcSite>,
    ) {
        for i in 0..list.len() {
            if out.len() >= MAX_RECORDED_SITES_PER_FUNC {
                return;
            }
            if let W::Call(callee) = &list[i] {
                let matched = match callee.as_str() {
                    READ_AT | crate::element_reads::PROPERTY_SPLIT_AT => {
                        i.checked_sub(2).map(|na| (IcSiteKind::Read, na, i - 1))
                    }
                    METHOD_AT => i.checked_sub(2).map(|na| (IcSiteKind::Method, na, i - 1)),
                    STORE_AT => {
                        if let Some(vals) = store_val_ops(list, i.saturating_sub(1)) {
                            (i - 1).checked_sub(vals.len() + 1).map(|na| (IcSiteKind::Store, na, i - 1))
                        } else if i >= 3 && !matches!(list[i - 2], W::RefI31 | W::StructNew(_)) {
                            Some((IcSiteKind::Store, i - 3, i - 1))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some((kind, name_at, site_at)) = matched
                    && let Some(site_addr) = list[site_at].data_identity()
                    && let Ok(site_usize) = usize::try_from(site_addr)
                    && let Some(rel) = site_usize.checked_sub(data_start)
                    && let Ok(rel_offset) = u32::try_from(rel)
                    && let Some(name_off) = list[name_at].data_identity()
                    && let Some(name_bytes) = resolve_name(name_off)
                {
                    out.push(RecordedIcSite { rel_offset, kind, name_bytes, constant: None });
                }
            }
            for_each_list(&list[i], |child| walk(child, data_start, resolve_name, out));
        }
    }
    let mut out = Vec::new();
    walk(&function.body.borrow(), data_start, &mut resolve_name, &mut out);
    out
}

/// Bind harvested `(kind, name_bytes, occurrence)` entries for `local_id` to
/// this unit's placed 32-byte cell addresses (`data_start + site.rel_offset`).
pub(crate) fn bind_harvested_function_cells(
    data_start: usize,
    sites: &[RecordedIcSite],
    harvested: &BTreeMap<(IcSiteKind, Vec<u8>, u16), HarvestedOwn>,
    out: &mut BTreeMap<i32, HarvestedOwn>,
) {
    let mut counts: BTreeMap<(IcSiteKind, &[u8]), u16> = BTreeMap::new();
    for site in sites {
        let occ = {
            let entry = counts.entry((site.kind, site.name_bytes.as_slice())).or_insert(0);
            let cur = *entry;
            *entry = entry.saturating_add(1);
            cur
        };
        if let Some(&own) = harvested.get(&(site.kind, site.name_bytes.clone(), occ))
            && let Some(addr) = data_start.checked_add(site.rel_offset as usize)
            && let Ok(addr_i32) = i32::try_from(addr)
        {
            out.insert(addr_i32, own);
        }
    }
}

pub(super) const DONE: &str = "$fs_cic_done";
const MISS: &str = "$fs_cic_miss";
const CAST: &str = "$fs_cic_cast";
const OBJ: &str = "$fs_cic_obj";
/// A receiver that the site had on the stack only.
const RECV: &str = "$fs_cic_recv";
const PROTO: &str = "$fs_cic_proto";
const SITE: &str = "$fs_cic_site";
const SHAPE: &str = "$fs_cic_shape";
const VALUES: &str = "$fs_cic_values";
const SPLIT_NUM: &str = "$fs_cic_f64";
const SPLIT_VAL: &str = "$fs_cic_sval";

const READ_AT: &str = "$fs_read_named_property_at";
const STORE_AT: &str = "$set_property_value_at";
const METHOD_AT: &str = "$fs_read_method_at";
const LOCAL_SPLIT_AT: &str = "$fs_unit_split_at";
const UNIT_METHOD_LARGE: &str = "$fs_unit_method_large";

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OFFSCRIPT_COMPACT_IC").is_none_or(|v| v != "0"))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stats {
    pub functions: usize,
    pub reads: usize,
    pub stores: usize,
    pub dominated: usize,
    pub shape_reused: usize,
    pub methods: usize,
    pub const_specialized: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SiteKind {
    Read,
    SplitRead,
    Method,
    Store,
}

impl SiteKind {
    fn is_read_like(self) -> bool {
        matches!(self, Self::Read | Self::SplitRead | Self::Method)
    }
}

struct Candidate {
    /// Range `start..end` in the enclosing instruction list.
    start: usize,
    end: usize,
    kind: SiteKind,
    /// Original receiver local read by the site (used on fallback).
    orig_recv: Name,
    /// Canonical receiver local tracked for plain-object propagation (equals
    /// `orig_recv`, or the source local of a `$receiver-N` snapshot copy).
    canonical: Name,
    /// Optional prefix instruction (e.g. `local.set $copy` when receiver was `local.tee $copy`).
    prefix: Option<W>,
    name_op: W,
    val_ops: Vec<W>,
    cell_op: W,
    call_op: W,
    in_loop: bool,
    branch_depth: usize,
    harvested: Option<HarvestedOwn>,
}

fn po_local(slot: usize) -> String {
    format!("$fs_po_{slot}")
}

fn body_name(function: &str) -> Option<&str> {
    function
        .strip_prefix("fs_scalar_body_")
        .or_else(|| function.strip_prefix("fs_wide_body_"))
}

fn is_anyref(function: &WatFunction, name: &Name) -> bool {
    function.locals.get(name) == Some(&T::Anyref)
        || function
            .params
            .iter()
            .any(|(param, ty)| param.as_ref() == Some(name) && *ty == T::Anyref)
}

/// Calls that cannot mutate any JS `$Object`'s `$shape` or `$values` and
/// cannot invoke JS user code (getters, proxies, valueOf/toString).
fn is_shape_pure_call(callee: &str) -> bool {
    matches!(
        callee,
        "$fs_local_fs_equal_literal"
            | "$fs_equal_literal"
            | "$fs_local_strict_equal"
            | "$strict_equal"
            | "$fs_branch_fs_local_strict_equal"
            | "$fs_branch_strict_equal"
            | "$fs_local_fs_is_immediate"
            | "$fs_is_immediate"
            | "$fs_local_fs_loose_nullish"
            | "$fs_loose_nullish"
            | "$fs_local_fs_typeof_is_object"
            | "$fs_typeof_is_object"
            | "$fs_local_fs_typeof_is_function"
            | "$fs_typeof_is_function"
            | "$fs_local_fs_typeof_is_undefined"
            | "$fs_typeof_is_undefined"
            | "$fs_local_cast_ref_to_i32_bool"
            | "$cast_ref_to_i32_bool"
            | "$is_null_or_undefined"
            | "$logical_not"
            | "$is_string"
            | "$is_boolean"
            | "$fs_box_number"
            | "$new_number"
    )
}

fn count_writes(list: &[W], counts: &mut NameMap<usize>, unknown: &mut bool) {
    for w in list {
        match w {
            W::LocalSet(n) | W::LocalTee(n) => {
                *counts.entry(n.clone()).or_default() += 1;
            }
            W::Identifier(raw) => {
                let mut words = raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'));
                while let Some(word) = words.next() {
                    if matches!(word, "local.set" | "local.tee") {
                        match words.next() {
                            Some(target) if target.starts_with('$') => {
                                *counts.entry(target.into()).or_default() += 1;
                            }
                            _ => *unknown = true,
                        }
                    }
                }
            }
            _ => {}
        }
        for_each_list(w, |child| count_writes(child, counts, unknown));
    }
}

fn has_branch_or_opaque(list: &[W], label: &str) -> bool {
    list.iter().any(|w| {
        let hit = match w {
            W::Br(l) | W::BrIf(l) => l == label,
            W::Identifier(raw) => {
                raw.contains("br ")
                    || raw.contains("br_if")
                    || raw.contains("br_on_")
                    || raw.contains("br_table")
            }
            _ => false,
        };
        if hit {
            return true;
        }
        let mut nested = false;
        for_each_list(w, |child| nested |= has_branch_or_opaque(child, label));
        nested
    })
}

fn is_pure_val(w: &W) -> bool {
    matches!(w, W::LocalGet(_) | W::GlobalGet(_) | W::RefNull(_))
}

/// Unobservable 1- or 2-instruction `anyref` value operand preceding `list[site_at]`
/// in `set_property_value_at(target, name, value, site)`. Evaluated at most once
/// (either on the inline own-data store hit path or on the miss fallback).
fn store_val_ops(list: &[W], site_at: usize) -> Option<&[W]> {
    if site_at >= 1 && is_pure_val(&list[site_at - 1]) {
        return Some(&list[site_at - 1..site_at]);
    }
    if site_at >= 2 {
        let pair = &list[site_at - 2..site_at];
        let ok = match pair {
            [W::I32Const(_), W::RefI31] => true,
            [W::F64Const(_) | W::LocalGet(_), W::StructNew(ty)] => ty == "$Number",
            [W::F64Const(_) | W::LocalGet(_), W::Call(callee)] => {
                matches!(callee.as_str(), "$new_number" | "$fs_box_number")
            }
            _ => false,
        };
        if ok {
            return Some(pair);
        }
    }
    None
}

/// Resolve a `$receiver-N` snapshot back to its source local in the same list,
/// provided the source was not written between the snapshot and `at`.
fn resolve_snapshot(list: &[W], at: usize, recv: &Name, function: &WatFunction) -> Name {
    if !recv.starts_with("$receiver-") {
        return recv.clone();
    }
    for i in (1..at).rev().take(48) {
        match &list[i] {
            W::LocalSet(name) if name == recv => {
                if let W::LocalGet(source) = &list[i - 1]
                    && is_anyref(function, source)
                {
                    let mut written = NameMap::default();
                    let mut unknown = false;
                    count_writes(&list[i + 1..at], &mut written, &mut unknown);
                    if !unknown && !written.contains_key(source) {
                        return source.clone();
                    }
                }
                break;
            }
            W::LocalTee(name) if name == recv => break,
            _ => {}
        }
    }
    recv.clone()
}

fn candidate_at(
    list: &[W],
    call: usize,
    in_loop: bool,
    branch_depth: usize,
    function: &WatFunction,
    harvested_cells: Option<&BTreeMap<i32, HarvestedOwn>>,
    has_call_getter: bool,
) -> Option<Candidate> {
    let W::Call(helper) = &list[call] else { return None };
    let filter_harvested = |cell_addr: i32| -> Option<HarvestedOwn> {
        let h = harvested_cells.and_then(|map| map.get(&cell_addr).copied())?;
        if matches!(h.kind, HarvestedKind::OwnGetter | HarvestedKind::ProtoGetter) && !has_call_getter {
            return None;
        }
        Some(h)
    };
    match helper.as_str() {
        READ_AT
        | super::LOCAL_READ
        | crate::element_reads::PROPERTY_SPLIT_AT
        | LOCAL_SPLIT_AT => {
            let is_split = matches!(
                helper.as_str(),
                crate::element_reads::PROPERTY_SPLIT_AT | LOCAL_SPLIT_AT
            );
            let is_local = matches!(helper.as_str(), super::LOCAL_READ | LOCAL_SPLIT_AT);
            let name_at = call.checked_sub(2)?;
            let cell_addr = list[call - 1].data_identity()?;
            if list[name_at].data_identity().is_none() {
                return None;
            }
            let harvested = filter_harvested(cell_addr);
            // Small bodies keep Cranelift-inlined unit-local 4-way adaptive PIC helpers
            // outside loops for plain own-data reads; loop sites and Tier-2 non-own
            // harvested specializations (getters / depth-1 prototype properties) expand inline.
            if is_local
                && !((in_loop && harvested.is_some())
                    || harvested.is_some_and(|h| h.kind != HarvestedKind::OwnData))
            {
                return None;
            }
            let recv_at = name_at.checked_sub(1)?;
            let (start, orig_recv, canonical, prefix) = match &list[recv_at] {
                W::LocalGet(local) if is_anyref(function, local) => {
                    let canon = resolve_snapshot(list, recv_at, local, function);
                    (recv_at, local.clone(), canon, None)
                }
                W::LocalTee(copy) if is_anyref(function, copy) => {
                    (recv_at, copy.clone(), copy.clone(), Some(W::LocalSet(copy.clone())))
                }
                // Whatever pushed it, the receiver is on top of the stack
                // where the name is pushed. Only a site that ran gets a copy.
                _ if harvested.is_some() => {
                    (name_at, RECV.into(), RECV.into(), Some(W::local_set(RECV)))
                }
                _ => return None,
            };
            let call_op = if is_local {
                W::call(if is_split {
                    crate::element_reads::PROPERTY_SPLIT_AT
                } else {
                    READ_AT
                })
            } else {
                list[call].clone()
            };
            Some(Candidate {
                start,
                end: call + 1,
                kind: if is_split { SiteKind::SplitRead } else { SiteKind::Read },
                orig_recv,
                canonical,
                prefix,
                name_op: list[name_at].clone(),
                val_ops: Vec::new(),
                cell_op: list[call - 1].clone(),
                call_op,
                in_loop,
                branch_depth,
                harvested,
            })
        }
        METHOD_AT
        | super::LOCAL_METHOD
        | super::LOCAL_ARRAY_METHOD
        | super::LOCAL_STRING_METHOD => {
            let name_at = call.checked_sub(2)?;
            let cell_addr = list[call - 1].data_identity()?;
            if list[name_at].data_identity().is_none() {
                return None;
            }
            let harvested = filter_harvested(cell_addr)?;
            let recv_at = name_at.checked_sub(1)?;
            let (start, orig_recv, canonical, prefix) = match &list[recv_at] {
                W::LocalGet(local) if is_anyref(function, local) => {
                    let canon = resolve_snapshot(list, recv_at, local, function);
                    (recv_at, local.clone(), canon, None)
                }
                W::LocalTee(copy) if is_anyref(function, copy) => {
                    (recv_at, copy.clone(), copy.clone(), Some(W::LocalSet(copy.clone())))
                }
                _ => return None,
            };
            Some(Candidate {
                start,
                end: call + 1,
                kind: SiteKind::Method,
                orig_recv,
                canonical,
                prefix,
                name_op: list[name_at].clone(),
                val_ops: Vec::new(),
                cell_op: list[call - 1].clone(),
                call_op: W::call(METHOD_AT),
                in_loop,
                branch_depth,
                harvested: Some(harvested),
            })
        }
        STORE_AT | super::LOCAL_STORE => {
            // `local.get $recv; <name>; <pure val (1-2 ops)>; <cell>; call $set_property_value_at`
            let is_local = helper.as_str() == super::LOCAL_STORE;
            let site_at = call.checked_sub(1)?;
            let cell_addr = list[site_at].data_identity()?;
            let harvested = harvested_cells
                .and_then(|map| map.get(&cell_addr).copied())
                .filter(|h| h.kind == HarvestedKind::OwnData);
            if is_local && !(in_loop && harvested.is_some()) {
                return None;
            }
            let vals = store_val_ops(list, site_at)?;
            let name_at = site_at.checked_sub(vals.len() + 1)?;
            let recv_at = name_at.checked_sub(1)?;
            let W::LocalGet(local) = &list[recv_at] else { return None };
            if !is_anyref(function, local) {
                return None;
            }
            let name_op = &list[name_at];
            let cell_op = &list[site_at];
            if name_op.data_identity().is_none() {
                return None;
            }
            let canonical = resolve_snapshot(list, recv_at, local, function);
            let call_op = if is_local { W::call(STORE_AT) } else { list[call].clone() };
            Some(Candidate {
                start: recv_at,
                end: call + 1,
                kind: SiteKind::Store,
                orig_recv: local.clone(),
                canonical,
                prefix: None,
                name_op: name_op.clone(),
                val_ops: vals.to_vec(),
                cell_op: cell_op.clone(),
                call_op,
                in_loop,
                branch_depth,
                harvested,
            })
        }
        _ => None,
    }
}

fn visit_nested(instruction: &W, mut f: impl FnMut(&mut Vec<W>, bool, usize)) {
    match instruction {
        W::Block { label, .. }
            if super::hot_reads::GUARDED.iter().any(|g| label == *g) || label == DONE => {}
        // Never expand ICs inside exception handlers.
        W::Try { try_block, .. } => f(&mut try_block.borrow_mut(), false, 0),
        W::Loop { .. } => for_each_list(instruction, |list| f(list, true, 0)),
        W::If { .. } => for_each_list(instruction, |list| f(list, false, 1)),
        _ => for_each_list(instruction, |list| f(list, false, 0)),
    }
}

struct Surveyed {
    receiver: Name,
    in_loop: bool,
    branch_depth: usize,
    kind: SiteKind,
    harvested: bool,
    non_own_harvested: bool,
}

fn survey(
    list: &[W],
    in_loop: bool,
    branch_depth: usize,
    function: &WatFunction,
    harvested_cells: Option<&BTreeMap<i32, HarvestedOwn>>,
    has_call_getter: bool,
    out: &mut Vec<Surveyed>,
) {
    for i in 0..list.len() {
        if let Some(c) = candidate_at(list, i, in_loop, branch_depth, function, harvested_cells, has_call_getter) {
            out.push(Surveyed {
                receiver: c.canonical,
                in_loop: c.in_loop,
                branch_depth: c.branch_depth,
                kind: c.kind,
                harvested: c.harvested.is_some(),
                non_own_harvested: c.harvested.is_some_and(|h| h.kind != HarvestedKind::OwnData),
            });
        }
        visit_nested(&list[i], |child, inner_loop, depth_inc| {
            survey(child, in_loop || inner_loop, branch_depth + depth_inc, function, harvested_cells, has_call_getter, out);
        });
    }
}

fn raw(text: &str) -> W {
    W::Identifier(flat_body(text))
}

#[derive(Clone, Copy)]
enum EmitMode {
    /// Reuse `$fs_cic_shape` + `$fs_cic_values` from an earlier dominating site
    /// in the same pure region (zero object/shape/values loads!).
    ReuseShape,
    /// Reuse dominated `(ref null $Object)` in `$fs_po_{slot}`, re-reading live
    /// `$shape` and `$values` (and saving them into `$fs_cic_shape`/`$fs_cic_values`).
    Dominated { slot: usize, save_shape: bool },
    /// First decode of a repeated receiver into `$fs_po_{slot}` (also saves
    /// `$fs_cic_shape`/`$fs_cic_values` when `save_shape`).
    DecodeAndSave { slot: usize, multi_write: bool, save_shape: bool },
    /// Standalone single-use loop site without `$fs_po_k`.
    Standalone { save_shape: bool },
}

/// The internal values of an Object that reads properties its own way:
/// everything `fs_plain_object_value` rejects, and all typed arrays.
const EXOTIC_VALUES: [&str; 4] = ["$ProxyRecord", "$Uint8ArrayRecord", "$String", "$StaticString"];
const INNER: &str = "$fs_cic_inner";

fn emit_special_harvested_site(
    cand: &Candidate,
    mode: EmitMode,
    h: HarvestedOwn,
    words: &[String; 2],
    anyref_array: bool,
    ordinary_values: bool,
    invalidate_shape_on_miss: bool,
) -> Vec<W> {
    let [s1, s2] = words;
    let mut hit = Vec::new();
    match mode {
        EmitMode::Dominated { slot, .. } => {
            let po = po_local(slot);
            hit.push(raw(&format!(
                "local.get {po} br_on_null {MISS} local.set {OBJ}"
            )));
        }
        EmitMode::DecodeAndSave { slot, multi_write, .. } => {
            let po = po_local(slot);
            let reset = if multi_write {
                format!("ref.null $Object local.set {po} ")
            } else {
                String::new()
            };
            hit.push(raw(&format!(
                "(block {CAST} (result (ref $Object))
                   local.get {src} br_on_cast {CAST} anyref (ref $Object)
                   drop {reset}br {MISS})
                 local.tee {OBJ} local.set {po}",
                src = cand.orig_recv,
            )));
        }
        EmitMode::Standalone { .. } | EmitMode::ReuseShape => {
            hit.push(raw(&format!(
                "(block {CAST} (result (ref $Object))
                   local.get {src} br_on_cast {CAST} anyref (ref $Object)
                   drop br {MISS})
                 local.set {OBJ}",
                src = cand.orig_recv,
            )));
        }
    }
    // As the runtime's method entry: a Map, a Set, a RegExp or a TextEncoder
    // reads like a plain object. The other internal values do not.
    let val_ok = if ordinary_values && cand.kind == SiteKind::Method && h.kind == HarvestedKind::ProtoData {
        format!(
            "local.get {OBJ} struct.get $Object $value
             (block $fs_cic_ord (param anyref)
               br_on_null $fs_cic_ord
               local.tee $fs_cic_inner ref.test (ref $CollectionTable) br_if $fs_cic_ord
               {others})",
            others = EXOTIC_VALUES
                .map(|ty| format!("local.get $fs_cic_inner ref.test (ref {ty}) br_if {MISS}"))
                .join(" "),
        )
    } else if anyref_array {
        format!(
            "local.get {OBJ} struct.get $Object $value
             (block $fs_cic_ord (param anyref)
               br_on_null $fs_cic_ord
               ref.test (ref $AnyrefArray) i32.eqz br_if {MISS})"
        )
    } else {
        format!("local.get {OBJ} struct.get $Object $value ref.is_null i32.eqz br_if {MISS}")
    };
    let recv_check = if h.shape1 > 1 {
        format!(
            "local.get {OBJ} struct.get $Object $key_filter global.get {s1} i32.ne
             if
               {val_ok}
               local.get {OBJ} struct.get $PropertyMap $shape br_on_null {MISS}
               struct.get $PropertyShape $id i32.const 1 i32.add global.get {s1} i32.ne br_if {MISS}
             end",
        )
    } else {
        format!(
            "{val_ok}
             local.get {OBJ} struct.get $PropertyMap $shape br_on_null {MISS}
             struct.get $PropertyShape $id br_if {MISS}"
        )
    };
    match h.kind {
        HarvestedKind::OwnGetter => {
            hit.push(raw(&format!(
                "local.get {OBJ} struct.get $Object $value ref.is_null i32.eqz br_if {MISS}
                 local.get {OBJ} struct.get $PropertyMap $shape br_on_null {MISS}
                 struct.get $PropertyShape $id i32.const 1 i32.add global.get {s1} i32.ne br_if {MISS}
                 (block $fs_cic_acc (result (ref $AccessorMethod))
                   local.get {OBJ} struct.get $PropertyMap $values
                   i32.const {slot} array.get $PropertyValuesArray
                   br_on_cast $fs_cic_acc anyref (ref $AccessorMethod) drop br {MISS})
                 struct.get $AccessorMethod $get
                 (block $fs_cic_val_ready (param (ref null $Function)) (result anyref)
                   (block $fs_cic_get (param (ref null $Function)) (result (ref $Function))
                     br_on_non_null $fs_cic_get
                     ref.null any br $fs_cic_val_ready)
                   local.get {src} call $fs_call_getter)",
                slot = h.slot1,
                src = cand.orig_recv,
            )));
        }
        HarvestedKind::ProtoData => {
            let (_, pslot) = h.shape2.unwrap();
            hit.push(raw(&format!(
                "{recv_check}
                 (block $fs_cic_pcast (result (ref $Object))
                   local.get {OBJ} struct.get $Object $own_prototype
                   br_on_cast $fs_cic_pcast anyref (ref $Object) drop br {MISS})
                 local.tee {PROTO} struct.get $Object $key_filter global.get {s2} i32.ne
                 if
                   local.get {PROTO} struct.get $Object $value ref.is_null i32.eqz br_if {MISS}
                   local.get {PROTO} struct.get $PropertyMap $shape br_on_null {MISS}
                   struct.get $PropertyShape $id i32.const 1 i32.add global.get {s2} i32.ne br_if {MISS}
                 end
                 local.get {PROTO} struct.get $PropertyMap $values
                 i32.const {pslot} array.get $PropertyValuesArray",
            )));
        }
        HarvestedKind::ProtoGetter => {
            let (_, pslot) = h.shape2.unwrap();
            hit.push(raw(&format!(
                "{recv_check}
                 (block $fs_cic_pcast (result (ref $Object))
                   local.get {OBJ} struct.get $Object $own_prototype
                   br_on_cast $fs_cic_pcast anyref (ref $Object) drop br {MISS})
                 local.tee {PROTO} struct.get $Object $value ref.is_null i32.eqz br_if {MISS}
                 local.get {PROTO} struct.get $PropertyMap $shape br_on_null {MISS}
                 struct.get $PropertyShape $id i32.const 1 i32.add global.get {s2} i32.ne br_if {MISS}
                 (block $fs_cic_acc (result (ref $AccessorMethod))
                   local.get {PROTO} struct.get $PropertyMap $values
                   i32.const {pslot} array.get $PropertyValuesArray
                   br_on_cast $fs_cic_acc anyref (ref $AccessorMethod) drop br {MISS})
                 struct.get $AccessorMethod $get
                 (block $fs_cic_val_ready (param (ref null $Function)) (result anyref)
                   (block $fs_cic_get (param (ref null $Function)) (result (ref $Function))
                     br_on_non_null $fs_cic_get
                     ref.null any br $fs_cic_val_ready)
                   local.get {src} call $fs_call_getter)",
                src = cand.orig_recv,
            )));
        }
        HarvestedKind::Absent => {
            hit.push(raw(&recv_check));
            hit.push(cand.cell_op.clone());
            hit.push(raw(&format!(
                "local.tee {SITE} i32.load offset=16 global.get $fs_watch_epoch i32.ne br_if {MISS}
                 local.get {SITE} i32.load offset=20 i32.const 512 i32.sub i32.const 512 i32.ge_u br_if {MISS}
                 (block $fs_cic_pcast (result (ref $Object))
                   local.get {OBJ} struct.get $Object $own_prototype
                   br_on_cast $fs_cic_pcast anyref (ref $Object) drop br {MISS})
                 struct.get $PropertyMap $identity i32.const 1610612735 i32.and
                 local.get {SITE} i32.load offset=12 i32.const 1073741824 i32.or
                 i32.ne br_if {MISS}
                 ref.null any"
            )));
        }
        HarvestedKind::OwnData => unreachable!(),
    }
    match cand.kind {
        SiteKind::Read | SiteKind::Method => {
            hit.push(raw(&format!("br {DONE}")));
        }
        SiteKind::SplitRead => {
            hit.push(raw(&format!(
                "(block $fs_cic_num (param anyref) (result (ref $Number))
                   br_on_cast $fs_cic_num anyref (ref $Number)
                   local.set {SPLIT_VAL}
                   f64.const 0 local.set {SPLIT_NUM}
                   i32.const 7300731 ref.i31 local.get {SPLIT_VAL} local.get {SPLIT_VAL} ref.is_null
                   select (result anyref) local.set {SPLIT_VAL}
                   br {DONE})
                 struct.get $Number $value local.set {SPLIT_NUM}
                 ref.null any local.set {SPLIT_VAL}
                 br {DONE}"
            )));
        }
        SiteKind::Store => unreachable!(),
    }
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    if invalidate_shape_on_miss {
        body.push(W::I32Const(INVALID_SHAPE));
        body.push(W::local_set(SHAPE));
    }
    body.push(W::LocalGet(cand.orig_recv.clone()));
    body.push(cand.name_op.clone());
    body.push(cand.cell_op.clone());
    body.push(cand.call_op.clone());
    if cand.kind == SiteKind::SplitRead {
        body.push(W::local_set(SPLIT_VAL));
        body.push(W::local_set(SPLIT_NUM));
    }
    let mut out = Vec::new();
    if let Some(prefix) = &cand.prefix {
        out.push(prefix.clone());
    }
    let sig = if matches!(cand.kind, SiteKind::Read | SiteKind::Method) {
        Signature { params: Vec::new(), result: Some(T::Anyref) }
    } else {
        Signature::default()
    };
    out.push(W::block(DONE, sig, body));
    if cand.kind == SiteKind::SplitRead {
        out.push(W::local_get(SPLIT_NUM));
        out.push(W::local_get(SPLIT_VAL));
    }
    out
}

/// `words` names the globals of a harvested site.
fn emit_site(
    cand: &Candidate,
    mode: EmitMode,
    words: &[String; 2],
    multi_recv: bool,
    anyref_array: bool,
    ordinary_values: bool,
    had_live_shape: bool,
) -> Vec<W> {
    if let Some(h) = cand.harvested
        && h.kind != HarvestedKind::OwnData
    {
        return emit_special_harvested_site(cand, mode, h, words, anyref_array, ordinary_values, had_live_shape);
    }
    let [s1, s2] = words;
    let mut hit = Vec::new();
    let invalidate_shape_on_miss;
    let is_read = cand.kind.is_read_like();
    let const_own = cand.harvested;
    // Inline bimorphic 2nd-shape check for hot loop read sites and record-style
    // receivers accessed `>= 4` times so bimodal helpers keep `$fs_cic_shape` live.
    let bimorphic = is_read && (cand.in_loop || multi_recv) && const_own.is_none();
    let needs_shape_local = bimorphic || const_own.is_some();
    let read_slot_check = format!(
        "local.tee {SITE} i32.load offset=24 i32.eq
         (block $fs_cic_slot (param i32) (result i32)
           if local.get {SITE} i32.load offset=28 br $fs_cic_slot end
           local.get {SITE} i32.load offset=8 i32.const -16 i32.eq
           if
             local.get {SITE} i32.load offset=4 local.tee {SITE} i32.const 6 i32.shr_u
             local.get {SHAPE} i32.eq
             if local.get {SITE} i32.const 63 i32.and br $fs_cic_slot end
           end
           br {MISS})"
    );
    let emit_const_slot_check = |h: HarvestedOwn, range_check_kf: bool| -> W {
        let mut slot_block = vec![raw(&format!(
            "local.get {SHAPE} global.get {s1} i32.eq
             if i32.const {sl1} br $fs_cic_slot end",
            sl1 = h.slot1,
        ))];
        if let Some((_, sl2)) = h.shape2 {
            slot_block.push(raw(&format!(
                "local.get {SHAPE} global.get {s2} i32.eq
                 if i32.const {sl2} br $fs_cic_slot end",
            )));
        }
        // Multi-route adaptive fallback: if a new route exercises this site after
        // Tier-2 consolidation with a different compact shape, match the live
        // 32-byte IC cell (`offset=24` -> `offset=28`) inline without calling out
        // or invalidating `$fs_cic_shape` across downstream `ReuseShape` sites.
        if range_check_kf {
            slot_block.push(raw(&format!(
                "local.get {SHAPE} i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if {MISS}"
            )));
        }
        slot_block.push(W::local_get(SHAPE));
        slot_block.push(cand.cell_op.clone());
        slot_block.push(raw(&format!(
            "local.tee {SITE} i32.load offset=24 i32.eq
             if local.get {SITE} i32.load offset=28 br $fs_cic_slot end
             br {MISS}"
        )));
        W::block(
            "$fs_cic_slot",
            Signature { params: Vec::new(), result: Some(T::I32) },
            slot_block,
        )
    };
    // Push the flat `$Object.$key_filter` header load:
    // - When `const_own.is_some()`, store `key_filter` into `SHAPE` with zero
    //   range checks on the primary `s1`/`s2` constant hit path; the range check
    //   runs only if `s1`/`s2` miss before probing the adaptive cell fallback.
    // - Otherwise, `(kf - 1) >=u 0x3fff_ffff` rejects `0` (empty/exotic/attributed)
    //   and all dictionaries (`>= 0x4000_0000` or `< 0`) in one unsigned compare,
    //   guaranteeing any `ReuseShape` site downstream only sees valid compact words.
    let load_flat_shape_word = |save_shape: bool| -> String {
        let keep = save_shape || needs_shape_local;
        if const_own.is_some() {
            format!("struct.get $Object $key_filter local.set {SHAPE}")
        } else {
            let scratch = if keep { SHAPE } else { SITE };
            format!(
                "struct.get $Object $key_filter local.tee {scratch}
                 i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if {MISS}
                 local.get {scratch}"
            )
        }
    };
    match mode {
        EmitMode::ReuseShape => {
            invalidate_shape_on_miss = true;
            if let Some(h) = const_own {
                hit.push(W::local_get(VALUES));
                hit.push(emit_const_slot_check(h, false));
            } else if bimorphic {
                hit.push(W::local_get(VALUES));
                hit.push(W::local_get(SHAPE));
                hit.push(cand.cell_op.clone());
                hit.push(raw(&read_slot_check));
            } else {
                hit.push(W::local_get(SHAPE));
                hit.push(cand.cell_op.clone());
                hit.push(raw(&format!(
                    "local.tee {SITE} i32.load offset=24 i32.ne br_if {MISS}
                     local.get {VALUES} local.get {SITE} i32.load offset=28"
                )));
            }
        }
        EmitMode::Dominated { slot, save_shape } => {
            invalidate_shape_on_miss = save_shape;
            let po = po_local(slot);
            let load_kf = load_flat_shape_word(save_shape);
            let tee_vals = if save_shape { format!(" local.tee {VALUES}") } else { String::new() };
            hit.push(raw(&format!(
                "local.get {po} br_on_null {MISS}
                 local.tee {OBJ} {load_kf}"
            )));
            if let Some(h) = const_own {
                hit.push(emit_const_slot_check(h, true));
                hit.push(raw(&format!(
                    "local.set {SITE}
                     local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                     local.get {SITE}"
                )));
            } else {
                hit.push(cand.cell_op.clone());
                if bimorphic {
                    hit.push(raw(&format!(
                        "{read_slot_check} local.set {SITE}
                         local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                         local.get {SITE}"
                    )));
                } else {
                    hit.push(raw(&format!(
                        "local.tee {SITE} i32.load offset=24 i32.ne br_if {MISS}
                         local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                         local.get {SITE} i32.load offset=28"
                    )));
                }
            }
        }
        EmitMode::DecodeAndSave { slot, multi_write, save_shape } => {
            invalidate_shape_on_miss = save_shape;
            let po = po_local(slot);
            let reset = if multi_write {
                format!("ref.null $Object local.set {po} ")
            } else {
                String::new()
            };
            let load_kf = load_flat_shape_word(save_shape);
            let tee_vals = if save_shape { format!(" local.tee {VALUES}") } else { String::new() };
            hit.push(raw(&format!(
                "(block {CAST} (result (ref $Object))
                   local.get {src} br_on_cast {CAST} anyref (ref $Object)
                   drop {reset}br {MISS})
                 local.tee {OBJ} local.set {po}
                 local.get {OBJ} {load_kf}",
                src = cand.orig_recv,
            )));
            if let Some(h) = const_own {
                hit.push(emit_const_slot_check(h, true));
                hit.push(raw(&format!(
                    "local.set {SITE}
                     local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                     local.get {SITE}"
                )));
            } else {
                hit.push(cand.cell_op.clone());
                if bimorphic {
                    hit.push(raw(&format!(
                        "{read_slot_check} local.set {SITE}
                         local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                         local.get {SITE}"
                    )));
                } else {
                    hit.push(raw(&format!(
                        "local.tee {SITE} i32.load offset=24 i32.ne br_if {MISS}
                         local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                         local.get {SITE} i32.load offset=28"
                    )));
                }
            }
        }
        EmitMode::Standalone { save_shape } => {
            invalidate_shape_on_miss = save_shape;
            let load_kf = load_flat_shape_word(save_shape);
            let tee_vals = if save_shape { format!(" local.tee {VALUES}") } else { String::new() };
            hit.push(raw(&format!(
                "(block {CAST} (result (ref $Object))
                   local.get {src} br_on_cast {CAST} anyref (ref $Object)
                   drop br {MISS})
                 local.tee {OBJ} {load_kf}",
                src = cand.orig_recv,
            )));
            if let Some(h) = const_own {
                hit.push(emit_const_slot_check(h, true));
                hit.push(raw(&format!(
                    "local.set {SITE}
                     local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                     local.get {SITE}"
                )));
            } else {
                hit.push(cand.cell_op.clone());
                if bimorphic {
                    hit.push(raw(&format!(
                        "{read_slot_check} local.set {SITE}
                         local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                         local.get {SITE}"
                    )));
                } else {
                    hit.push(raw(&format!(
                        "local.tee {SITE} i32.load offset=24 i32.ne br_if {MISS}
                         local.get {OBJ} struct.get $PropertyMap $values{tee_vals}
                         local.get {SITE} i32.load offset=28"
                    )));
                }
            }
        }
    }
    match cand.kind {
        SiteKind::Read | SiteKind::Method => {
            hit.push(raw(&format!("array.get $PropertyValuesArray br {DONE}")));
        }
        SiteKind::SplitRead => {
            hit.push(raw(&format!(
                "array.get $PropertyValuesArray
                 (block $fs_cic_num (param anyref) (result (ref $Number))
                   br_on_cast $fs_cic_num anyref (ref $Number)
                   local.set {SPLIT_VAL}
                   f64.const 0 local.set {SPLIT_NUM}
                   i32.const 7300731 ref.i31 local.get {SPLIT_VAL} local.get {SPLIT_VAL} ref.is_null
                   select (result anyref) local.set {SPLIT_VAL}
                   br {DONE})
                 struct.get $Number $value local.set {SPLIT_NUM}
                 ref.null any local.set {SPLIT_VAL}
                 br {DONE}"
            )));
        }
        SiteKind::Store => {
            hit.extend(cand.val_ops.iter().cloned());
            hit.push(raw(&format!("array.set $PropertyValuesArray br {DONE}")));
        }
    }
    let mut body = vec![W::block(MISS, Signature::default(), hit)];
    if invalidate_shape_on_miss {
        body.push(W::I32Const(INVALID_SHAPE));
        body.push(W::local_set(SHAPE));
    }
    body.push(W::LocalGet(cand.orig_recv.clone()));
    body.push(cand.name_op.clone());
    body.extend(cand.val_ops.iter().cloned());
    body.push(cand.cell_op.clone());
    body.push(cand.call_op.clone());
    if cand.kind == SiteKind::SplitRead {
        body.push(W::local_set(SPLIT_VAL));
        body.push(W::local_set(SPLIT_NUM));
    }
    let mut out = Vec::new();
    if let Some(prefix) = &cand.prefix {
        out.push(prefix.clone());
    }
    let sig = if matches!(cand.kind, SiteKind::Read | SiteKind::Method) {
        Signature { params: Vec::new(), result: Some(T::Anyref) }
    } else {
        Signature::default()
    };
    out.push(W::block(DONE, sig, body));
    if cand.kind == SiteKind::SplitRead {
        out.push(W::local_get(SPLIT_NUM));
        out.push(W::local_get(SPLIT_VAL));
    }
    out
}

struct Rewriter<'a> {
    function: &'a WatFunction,
    harvested_cells: Option<&'a BTreeMap<i32, HarvestedOwn>>,
    has_call_getter: bool,
    anyref_array: bool,
    /// The unit can name every type that `EXOTIC_VALUES` tests for.
    ordinary_values: bool,
    chosen: BTreeSet<usize>,
    /// Canonical receiver local -> `(po_slot_index, needs_reset, count >= 4)`.
    po_map: NameMap<(usize, bool, bool)>,
    /// The cells of the sites with a constant path, over all functions.
    constants: &'a mut Vec<(i32, SiteForm)>,
    used_po: [bool; MAX_PO_LOCALS],
    used_shape: bool,
    used_split: bool,
    used_proto: bool,
    used_recv: bool,
    next: usize,
    stats: Stats,
}

impl Rewriter<'_> {
    fn rewrite(
        &mut self,
        list: &mut Vec<W>,
        in_loop: bool,
        branch_depth: usize,
        decoded: &mut NameSet,
        live_shape: &mut Option<Name>,
    ) -> bool {
        let mut falls_through = true;
        let mut i = 0;
        while i < list.len() {
            // Check if this instruction is a candidate read/store/method call.
            if let Some(cand) = candidate_at(
                list,
                i,
                in_loop,
                branch_depth,
                self.function,
                self.harvested_cells,
                self.has_call_getter,
            ) {
                let idx = self.next;
                self.next += 1;
                if self.chosen.contains(&idx) {
                    let is_special = cand
                        .harvested
                        .is_some_and(|h| h.kind != HarvestedKind::OwnData);
                    if cand
                        .harvested
                        .is_some_and(|h| matches!(h.kind, HarvestedKind::ProtoData | HarvestedKind::ProtoGetter))
                    {
                        self.used_proto = true;
                    }
                    self.used_recv |= cand.canonical.as_str() == RECV;
                    let po_slot = self.po_map.get(&cand.canonical).copied();
                    let multi_recv = po_slot.is_some_and(|(_, _, m)| m);
                    let can_reuse_shape = !is_special
                        && cand.prefix.is_none()
                        && live_shape.as_ref() == Some(&cand.canonical);
                    let already_decoded = po_slot.is_some()
                        && decoded.contains(&cand.canonical)
                        && cand.prefix.is_none();
                    let save_shape = !is_special && po_slot.is_some();
                    let had_live_shape = live_shape.is_some();
                    if is_special && had_live_shape {
                        self.used_shape = true;
                    }
                    if !is_special
                        && ((cand.kind.is_read_like() && (cand.in_loop || multi_recv) && cand.harvested.is_none())
                            || cand.harvested.is_some())
                    {
                        self.used_shape = true;
                    }
                    if cand.kind == SiteKind::SplitRead {
                        self.used_split = true;
                    }
                    let mode = if can_reuse_shape {
                        self.stats.shape_reused += 1;
                        self.stats.dominated += 1;
                        self.used_shape = true;
                        EmitMode::ReuseShape
                    } else if let Some((slot, multi_write, _)) = po_slot {
                        self.used_po[slot] = true;
                        if save_shape {
                            self.used_shape = true;
                        }
                        if already_decoded {
                            self.stats.dominated += 1;
                            EmitMode::Dominated { slot, save_shape }
                        } else {
                            EmitMode::DecodeAndSave { slot, multi_write, save_shape }
                        }
                    } else {
                        EmitMode::Standalone { save_shape: false }
                    };
                    let words = match (cand.harvested, cand.cell_op.data_identity()) {
                        (Some(h), Some(cell)) => {
                            // Inlining can copy a site. Its copies share the cell.
                            let at = self.constants.iter().position(|&(c, _)| c == cell).unwrap_or_else(|| {
                                self.constants.push((cell, h.form()));
                                self.constants.len() - 1
                            });
                            shape_globals(at)
                        }
                        _ => Default::default(),
                    };
                    let replacement =
                        emit_site(&cand, mode, &words, multi_recv, self.anyref_array, self.ordinary_values, had_live_shape);
                    if cand.kind.is_read_like() {
                        self.stats.reads += 1;
                    } else {
                        self.stats.stores += 1;
                    }
                    if cand.harvested.is_some() {
                        self.stats.const_specialized += 1;
                    }
                    if let Some(W::LocalSet(copy)) = &cand.prefix {
                        decoded.remove(copy);
                        if live_shape.as_ref() == Some(copy) {
                            *live_shape = None;
                        }
                    }
                    if po_slot.is_some() && !already_decoded {
                        decoded.insert(cand.canonical.clone());
                    }
                    if save_shape {
                        *live_shape = Some(cand.canonical.clone());
                    } else {
                        *live_shape = None;
                    }
                    let rep_len = replacement.len();
                    list.splice(cand.start..cand.end, replacement);
                    i = cand.start + rep_len;
                    continue;
                }
            }

            // Advance dominator & pure-region shape state across ops and control flow.
            match &list[i] {
                W::LocalSet(n) | W::LocalTee(n) => {
                    decoded.remove(n);
                    if live_shape.as_ref() == Some(n) {
                        *live_shape = None;
                    }
                }
                W::Call(callee) => {
                    if !is_shape_pure_call(callee) {
                        *live_shape = None;
                    }
                }
                W::CallIndirect { .. } | W::CallRef(..) => {
                    *live_shape = None;
                }
                W::Identifier(raw) => {
                    let mut words = raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'));
                    while let Some(word) = words.next() {
                        if matches!(word, "local.set" | "local.tee") {
                            match words.next() {
                                Some(target) if target.starts_with('$') => {
                                    decoded.remove(tarnik_ast::NameText::new(target));
                                    if live_shape.as_deref() == Some(target) {
                                        *live_shape = None;
                                    }
                                }
                                _ => {
                                    decoded.clear();
                                    *live_shape = None;
                                }
                            }
                        } else if matches!(
                            word,
                            "call" | "call_indirect" | "call_ref" | "return_call"
                                | "struct.set" | "array.set" | "throw"
                        ) {
                            *live_shape = None;
                        }
                    }
                }
                W::Br(_) | W::Return | W::Throw(_) | W::ReturnCall(_) => {
                    decoded.clear();
                    *live_shape = None;
                    falls_through = false;
                }
                W::If { then, r#else } => {
                    let mut then_dec = decoded.clone();
                    let mut then_shape = live_shape.clone();
                    let then_falls = self.rewrite(
                        &mut then.borrow_mut(),
                        in_loop,
                        branch_depth + 1,
                        &mut then_dec,
                        &mut then_shape,
                    );
                    if let Some(arm) = r#else {
                        let mut else_dec = decoded.clone();
                        let mut else_shape = live_shape.clone();
                        let else_falls = self.rewrite(
                            &mut arm.borrow_mut(),
                            in_loop,
                            branch_depth + 1,
                            &mut else_dec,
                            &mut else_shape,
                        );
                        match (then_falls, else_falls) {
                            (true, true) => {
                                decoded.retain(|n| then_dec.contains(n) && else_dec.contains(n));
                                for n in &then_dec {
                                    if else_dec.contains(n) {
                                        decoded.insert(n.clone());
                                    }
                                }
                                *live_shape = if then_shape == else_shape { then_shape } else { None };
                            }
                            (true, false) => {
                                *decoded = then_dec;
                                *live_shape = then_shape;
                            }
                            (false, true) => {
                                *decoded = else_dec;
                                *live_shape = else_shape;
                            }
                            (false, false) => {
                                decoded.clear();
                                *live_shape = None;
                                falls_through = false;
                            }
                        }
                    } else if then_falls {
                        decoded.retain(|n| then_dec.contains(n));
                        if *live_shape != then_shape {
                            *live_shape = None;
                        }
                    }
                }
                W::Loop { instructions, .. } => {
                    let mut written = NameMap::default();
                    let mut unknown = false;
                    count_writes(&instructions.borrow(), &mut written, &mut unknown);
                    if unknown {
                        decoded.clear();
                    } else {
                        for k in written.keys() {
                            decoded.remove(k);
                        }
                    }
                    let saved = decoded.clone();
                    let mut loop_shape = None;
                    self.rewrite(&mut instructions.borrow_mut(), true, branch_depth, decoded, &mut loop_shape);
                    *decoded = saved;
                    *live_shape = None;
                }
                W::Block { label, instructions, .. } => {
                    if !super::hot_reads::GUARDED.iter().any(|g| label == *g) && label != DONE {
                        let before = decoded.clone();
                        let branches = has_branch_or_opaque(&instructions.borrow(), label);
                        let mut written = NameMap::default();
                        let mut unknown = false;
                        if branches {
                            count_writes(&instructions.borrow(), &mut written, &mut unknown);
                        }
                        let body_falls = self.rewrite(
                            &mut instructions.borrow_mut(),
                            in_loop,
                            branch_depth,
                            decoded,
                            live_shape,
                        );
                        if branches {
                            *decoded = before;
                            if unknown {
                                decoded.clear();
                            } else {
                                for k in written.keys() {
                                    decoded.remove(k);
                                }
                            }
                            *live_shape = None;
                        } else if !body_falls {
                            decoded.clear();
                            *live_shape = None;
                            falls_through = false;
                        }
                    }
                }
                W::Try { try_block, .. } => {
                    let before = decoded.clone();
                    let mut written = NameMap::default();
                    let mut unknown = false;
                    count_writes(&try_block.borrow(), &mut written, &mut unknown);
                    let _ = self.rewrite(
                        &mut try_block.borrow_mut(),
                        in_loop,
                        branch_depth,
                        decoded,
                        live_shape,
                    );
                    *decoded = before;
                    if unknown {
                        decoded.clear();
                    } else {
                        for k in written.keys() {
                            decoded.remove(k);
                        }
                    }
                    *live_shape = None;
                }
                _ => {}
            }
            i += 1;
        }
        falls_through
    }
}

fn localize_methods_only(list: &mut [W]) -> usize {
    let mut count = 0;
    for w in list.iter_mut() {
        match w {
            W::Call(callee) if callee == METHOD_AT => {
                *w = W::call(UNIT_METHOD_LARGE);
                count += 1;
            }
            W::Block { label, .. }
                if super::hot_reads::GUARDED.iter().any(|g| label == *g) || label == DONE => {}
            W::Try { try_block, .. } => {
                count += localize_methods_only(&mut try_block.borrow_mut());
            }
            other => {
                for_each_list(other, |child| count += localize_methods_only(child));
            }
        }
    }
    count
}

fn count_residual_calls(list: &[W], target: &str, in_loop: bool) -> (usize, bool) {
    let mut count = 0;
    let mut looped = false;
    for w in list {
        match w {
            W::Call(callee) if callee == target => {
                count += 1;
                looped |= in_loop;
            }
            W::Block { label, .. }
                if super::hot_reads::GUARDED.iter().any(|g| label == *g) || label == DONE => {}
            W::Loop { .. } => {
                for_each_list(w, |child| {
                    let (c, l) = count_residual_calls(child, target, true);
                    count += c;
                    looped |= l;
                });
            }
            W::Try { try_block, .. } => {
                let (c, l) = count_residual_calls(&try_block.borrow(), target, in_loop);
                count += c;
                looped |= l;
            }
            other => {
                for_each_list(other, |child| {
                    let (c, l) = count_residual_calls(child, target, in_loop);
                    count += c;
                    looped |= l;
                });
            }
        }
    }
    (count, looped)
}

#[cfg(test)]
pub(crate) fn run(module: &mut WatModule) -> Stats {
    let mut stats = run_sites(module, None, &mut Vec::new());
    stats.methods = localize_residual_methods(module);
    stats
}

/// Upgrade unit-local inlinable read/store leaves (`$fs_unit_read_at`,
/// `$fs_unit_store_at`) in promoted units to replace `$Object.$value` +
/// `$PropertyMap.$shape -> $PropertyShape.$id` with the single flat
/// `$Object.$key_filter` header load on 1st, 2nd, 3rd, and 4th shapes while
/// shrinking both leaves well below Wasmtime's 250-CLIF-value inlining ceiling.
fn upgrade_unit_local_leaves(module: &mut WatModule) {
    let has_cold_read_miss = module.get_function("fs_unit_read_compact_miss").is_some();
    let patched_cold_read = if has_cold_read_miss
        && let Some(read_fn) = module.get_function_mut("fs_unit_read_at")
    {
        let is_compact_leaf = {
            let body = read_fn.body.borrow();
            body.first().is_some_and(|w| {
                matches!(w, W::Identifier(t) if t.contains("$fs_cold_read_miss_ref") && !t.contains("$key_filter"))
            })
        };
        if is_compact_leaf {
            read_fn.add_local_exact("$kf", T::I32);
            let mut body = read_fn.body.borrow_mut();
            body[0] = raw(
                "(block $miss
                   (block $object_case (result (ref $Object))
                     local.get $target
                     br_on_cast $object_case anyref (ref $Object)
                     drop br $miss)
                   local.tee $object struct.get $Object $key_filter local.tee $kf
                   i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if $miss
                   local.get $kf local.get $site i32.load offset=24 i32.eq
                   if
                     local.get $object struct.get $PropertyMap $values
                     local.get $site i32.load offset=28 array.get $PropertyValuesArray return
                   end
                   local.get $object local.get $kf local.get $name local.get $site
                   global.get $fs_cold_read_kf_ref return_call_ref $fs_cold_read_kf_type)",
            );
            true
        } else {
            false
        }
    } else {
        false
    };
    if patched_cold_read {
        if module.get_function("fs_unit_read_pic_kf").is_none() {
            let mut f = WatFunction::new("fs_unit_read_pic_kf");
            f.add_param("$object", &T::Ref("$Object".into(), tarnik_ast::Nullable::False));
            f.add_param("$kf", &T::I32);
            f.add_param("$name", &T::I32);
            f.add_param("$site", &T::I32);
            f.add_result(T::Anyref);
            f.add_local_exact("$slot", T::I32);
            f.add_instruction(raw(
                "local.get $site i32.load offset=8 i32.const -16 i32.eq
                 if
                   (block $pic_miss
                     (block $pic_hit (result i32)
                       local.get $site i32.load offset=4 local.tee $slot i32.const 6 i32.shr_u
                       local.get $kf i32.eq
                       if local.get $slot br $pic_hit end
                       local.get $site i32.load offset=12 local.tee $slot i32.const 6 i32.shr_u
                       local.get $kf i32.eq
                       if local.get $slot br $pic_hit end
                       local.get $site i32.load offset=16 local.tee $slot i32.const 6 i32.shr_u
                       local.get $kf i32.eq
                       if local.get $slot br $pic_hit end
                       br $pic_miss)
                     i32.const 63 i32.and local.set $slot
                     local.get $object struct.get $PropertyMap $values local.get $slot
                     array.get $PropertyValuesArray return)
                 end",
            ));
            for op in [
                W::local_get("$object"),
                W::local_get("$object"),
                W::struct_get("$PropertyMap", "$shape"),
                W::RefAsNonNull,
                W::local_get("$name"),
                W::local_get("$site"),
                W::return_call("$fs_read_compact_miss"),
            ] {
                f.add_instruction(op);
            }
            module.add_function(f);
        }
        if module.get_type_by_name("$fs_cold_read_kf_type").is_none() {
            module.add_type(
                "$fs_cold_read_kf_type",
                T::Func {
                    name: None,
                    signature: Box::new(Signature {
                        params: vec![
                            (None, T::Ref("$Object".into(), tarnik_ast::Nullable::False)),
                            (None, T::I32),
                            (None, T::I32),
                            (None, T::I32),
                        ],
                        result: Some(T::Anyref),
                    }),
                },
            );
        }
        if !module.globals.contains_key("$fs_cold_read_kf_ref") {
            module.globals.insert(
                "$fs_cold_read_kf_ref".into(),
                tarnik_ast::Global {
                    name: "$fs_cold_read_kf_ref".into(),
                    ty: T::r#ref("$fs_cold_read_kf_type"),
                    mutable: false,
                    init: vec![W::ref_func("$fs_unit_read_pic_kf")],
                },
            );
        }
    } else if let Some(read_fn) = module.get_function_mut("fs_unit_read_at") {
        let is_direct_leaf = {
            let body = read_fn.body.borrow();
            body.first().is_some_and(|w| {
                matches!(w, W::Identifier(t) if t.contains("return_call $fs_read_compact_miss") && !t.contains("$key_filter"))
            })
        };
        if is_direct_leaf {
            read_fn.add_local_exact("$kf", T::I32);
            let mut body = read_fn.body.borrow_mut();
            body[0] = raw(
                "(block $miss
                   (block $object_case (result (ref $Object))
                     local.get $target
                     br_on_cast $object_case anyref (ref $Object)
                     drop br $miss)
                   local.tee $object struct.get $Object $key_filter local.tee $kf
                   i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if $miss
                   local.get $kf local.get $site i32.load offset=24 i32.eq
                   if
                     local.get $object struct.get $PropertyMap $values
                     local.get $site i32.load offset=28 array.get $PropertyValuesArray return
                   end
                   local.get $object
                   local.get $object struct.get $PropertyMap $shape ref.as_non_null
                   local.get $name local.get $site
                   return_call $fs_read_compact_miss)",
            );
        }
    }
    let has_store_other_shape = module.get_function("fs_unit_store_other_shape").is_some();
    if has_store_other_shape
        && let Some(store_fn) = module.get_function_mut("fs_unit_store_at")
    {
        let can_patch = {
            let body = store_fn.body.borrow();
            body.first().is_some_and(|w| {
                matches!(w, W::Identifier(t) if t.contains("return_call $fs_unit_store_other_shape") && !t.contains("$key_filter"))
            })
        };
        if can_patch {
            store_fn.add_local_exact("$kf", T::I32);
            store_fn.add_local_exact("$tag", T::I32);
            store_fn.add_local_exact("$packed", T::I32);
            let mut body = store_fn.body.borrow_mut();
            body[0] = raw(
                "(block $miss
                   (block $object_case (result (ref $Object))
                     local.get $target
                     br_on_cast $object_case anyref (ref $Object)
                     drop br $miss)
                   local.tee $object struct.get $Object $key_filter local.tee $kf
                   i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if $miss
                   local.get $kf local.get $site i32.load offset=24 i32.eq
                   if
                     local.get $object struct.get $PropertyMap $values
                     local.get $site i32.load offset=28 local.get $value array.set $PropertyValuesArray return
                   end
                   (block $add
                     local.get $kf i32.const 33554432 i32.add local.set $tag
                     (block $packed_slot (result i32)
                       local.get $site i32.load local.tee $packed i32.const 6 i32.shr_u
                       local.get $tag i32.eq
                       if local.get $packed br $packed_slot end
                       local.get $site i32.load offset=4 local.tee $packed i32.const 6 i32.shr_u
                       local.get $tag i32.ne br_if $add
                       local.get $packed)
                     i32.const 63 i32.and local.set $packed
                     local.get $object struct.get $PropertyMap $values local.get $packed local.get $value
                     array.set $PropertyValuesArray return)
                   local.get $object
                   local.get $object struct.get $PropertyMap $shape ref.as_non_null
                   local.get $name local.get $value local.get $site
                   return_call $fs_set_property_add_at)",
            );
        }
    }
}

/// Upgrade straight-line `object_cse::decode` and `object_cse::plain_receiver`
/// guards (emitted during `cleanup_unit` right before `run_sites`) from the
/// 3-load `$Object.$value` + `$PropertyMap.$shape -> $PropertyShape.$id` chase
/// to the 1-load flat `$Object.$key_filter` header check.
fn upgrade_object_cse_guards(module: &mut WatModule) {
    let old_decode = flat_body(
        "local.tee $fs_cse_object struct.get $Object $value ref.is_null i32.eqz br_if $fs_cse_decode_miss
         local.get $fs_cse_object struct.get $PropertyMap $shape br_on_null $fs_cse_decode_miss
         struct.get $PropertyShape $id i32.const 1 i32.add local.set $fs_cse_shape",
    );
    let new_decode = flat_body(
        "local.tee $fs_cse_object struct.get $Object $key_filter local.tee $fs_cse_shape
         i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if $fs_cse_decode_miss",
    );
    let old_plain = flat_body(
        "local.tee $fs_cse_object struct.get $Object $value ref.is_null i32.eqz br_if $fs_cse_miss
         local.get $fs_cse_object struct.get $PropertyMap $shape br_on_null $fs_cse_miss
         struct.get $PropertyShape $id i32.const 1 i32.add local.set $fs_cse_shape",
    );
    let new_plain = flat_body(
        "local.tee $fs_cse_object struct.get $Object $key_filter local.tee $fs_cse_shape
         i32.const 1 i32.sub i32.const 1073741823 i32.ge_u br_if $fs_cse_miss",
    );
    fn rewrite_list(
        list: &mut Vec<W>,
        old_decode: &str,
        new_decode: &str,
        old_plain: &str,
        new_plain: &str,
    ) {
        for w in list.iter_mut() {
            if let W::Identifier(text) = w {
                if text.contains(old_decode) {
                    *text = text.replace(old_decode, new_decode);
                }
                if text.contains(old_plain) {
                    *text = text.replace(old_plain, new_plain);
                }
            }
            for_each_list(w, |child| rewrite_list(child, old_decode, new_decode, old_plain, new_plain));
        }
    }
    for function in module.functions_mut() {
        if !function.locals.iter().any(|(name, _)| name.as_str() == "$fs_cse_object") {
            continue;
        }
        let mut body = function.body.borrow_mut();
        rewrite_list(&mut body, &old_decode, &new_decode, &old_plain, &new_plain);
    }
}

/// The globals of the `at`th site with a constant path.
fn shape_globals(at: usize) -> [String; 2] {
    [format!("$fs_unit_shape_{at}"), format!("$fs_unit_shape_{at}b")]
}

/// Give the unit the globals that `constants` compare with. Their values come
/// from two words per site at `address`, once the installer has filled them.
/// Returns the code that reads them, for the start of the unit's entry.
pub(crate) fn place_shape_globals(module: &mut WatModule, constants: &[(i32, SiteForm)], address: usize) -> anyhow::Result<Vec<W>> {
    let mut load = Vec::new();
    for (at, (_, form)) in constants.iter().enumerate() {
        for (word, name) in shape_globals(at).into_iter().enumerate() {
            // A root's word and an absent second one are never compared.
            if if word == 0 { form.root } else { form.slot2.is_none() } { continue; }
            let word = i32::try_from(address + 8 * at + 4 * word)?;
            load.extend([module.data_address(word), W::I32Load(None), W::global_set(name.as_str())]);
            module.globals.insert(name.as_str().into(), tarnik_ast::Global {
                name: name.as_str().into(), ty: T::I32, mutable: true, init: vec![W::I32Const(NO_SHAPE)],
            });
        }
    }
    Ok(load)
}

fn unwrap_harvested_loop_methods(
    list: &mut Vec<W>,
    harvested_cells: &BTreeMap<i32, HarvestedOwn>,
    has_call_getter: bool,
) {
    let mut i = 0;
    while i < list.len() {
        let replacement = if i + 1 < list.len()
            && let W::Block { label, signature, instructions } = &list[i]
            && label.as_str() == "$fs_method_result"
            && signature.params.is_empty()
            && signature.result.is_none()
            && matches!(&list[i + 1], W::LocalGet(v) if v.as_str() == "$fs_method_value")
        {
            let insns = instructions.borrow();
            if insns.len() == 6
                && matches!(&insns[0], W::Block { label: ml, .. } if ml.as_str() == "$miss")
                && matches!(&insns[1], W::LocalGet(_))
                && insns[2].data_identity().is_some()
                && let Some(cell_addr) = insns[3].data_identity()
                && matches!(&insns[4], W::Call(c) if c == super::LOCAL_METHOD)
                && matches!(&insns[5], W::LocalSet(v) if v.as_str() == "$fs_method_value")
                && harvested_cells.get(&cell_addr).is_some_and(|h| {
                    !matches!(h.kind, HarvestedKind::OwnGetter | HarvestedKind::ProtoGetter)
                        || has_call_getter
                })
            {
                Some(vec![
                    insns[1].clone(),
                    insns[2].clone(),
                    insns[3].clone(),
                    insns[4].clone(),
                ])
            } else {
                None
            }
        } else {
            None
        };
        if let Some(rep) = replacement {
            list.splice(i..i + 2, rep);
            i += 4;
            continue;
        }
        for_each_list(&list[i], |child| {
            unwrap_harvested_loop_methods(child, harvested_cells, has_call_getter);
        });
        i += 1;
    }
}

/// Specialize dominated plain-object reads/stores, 2-way loop bimorphic reads,
/// and (on Tier-2 consolidated super-units) harvested constant-shape reads/stores
/// before `hot_reads` and `method_pair` run.
///
/// Lists the cells of the sites with a constant path in `constants`, for
/// `place_shape_globals`.
pub(crate) fn run_sites(
    module: &mut WatModule,
    harvested_cells: Option<&BTreeMap<i32, HarvestedOwn>>,
    constants: &mut Vec<(i32, SiteForm)>,
) -> Stats {
    upgrade_unit_local_leaves(module);
    upgrade_object_cse_guards(module);
    let has_call_getter = module.is_frozen("fs_call_getter")
        || module.get_function("fs_call_getter").is_some();
    let anyref_array = module.get_type_by_name("$AnyrefArray").is_some();
    let ordinary_values = EXOTIC_VALUES
        .iter()
        .chain(&["$CollectionTable"])
        .all(|ty| module.get_type_by_name(ty).is_some());
    let body_count = module
        .own_function_values()
        .filter(|f| body_name(&f.name).is_some())
        .count();
    let harvested_cells = harvested_cells.filter(|m| !m.is_empty());
    let has_harvested = harvested_cells.is_some();
    let mut remaining = batch_budget(body_count, has_harvested);
    let mut unharvested_remaining = MAX_BATCH_SITES.max((body_count * 5).min(MAX_BATCH_SITES_CAP));
    let per_func_limit = func_budget(has_harvested);
    let mut stats = Stats::default();
    for function in module.functions_mut() {
        if body_name(&function.name).is_none() {
            continue;
        }
        if let Some(hc) = harvested_cells {
            unwrap_harvested_loop_methods(&mut function.body.borrow_mut(), hc, has_call_getter);
        }
        let mut surveyed = Vec::new();
        if remaining > 0 {
            survey(&function.body.borrow(), false, 0, function, harvested_cells, has_call_getter, &mut surveyed);
        }
        let mut recv_counts: NameMap<usize> = NameMap::default();
        for s in surveyed.iter().filter(|s| s.receiver.as_str() != RECV) {
            *recv_counts.entry(s.receiver.clone()).or_default() += 1;
        }
        let fn_has_harvested = surveyed.iter().any(|s| s.harvested || s.non_own_harvested);
        if has_harvested && !fn_has_harvested && unharvested_remaining == 0 {
            continue;
        }
        // Score candidates: keep loop sites, harvested Tier-2 constant-shape sites,
        // and shallow repeated receivers; drop deep cold branches to keep `.text` compact.
        let mut scored: Vec<(usize, usize)> = surveyed
            .iter()
            .enumerate()
            .filter_map(|(idx, s)| {
                let n = recv_counts.get(&s.receiver).copied().unwrap_or(0);
                let any_harvested = s.harvested || s.non_own_harvested;
                if has_harvested && !any_harvested && unharvested_remaining == 0 {
                    return None;
                }
                let eligible = if any_harvested {
                    s.branch_depth <= MAX_HARVESTED_DEPTH
                } else if s.in_loop {
                    s.branch_depth <= 2
                } else {
                    (n >= 2 && s.branch_depth <= 1) || (n >= 4 && s.branch_depth <= 2)
                };
                if !eligible {
                    return None;
                }
                let score = 24 * usize::from(s.in_loop)
                    + 20 * usize::from(s.harvested)
                    + 6 * usize::from(s.non_own_harvested)
                    + 3 * n.min(8)
                    + 2 * usize::from(s.kind == SiteKind::Store)
                    + 12usize.saturating_sub(3 * s.branch_depth);
                Some((idx, score))
            })
            .collect();
        if scored.is_empty() {
            continue;
        }
        scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let fn_cap = if fn_has_harvested {
            per_func_limit
        } else {
            MAX_FUNC_SITES.min(unharvested_remaining)
        };
        let limit = fn_cap.min(remaining);
        let chosen: BTreeSet<usize> = scored.into_iter().take(limit).map(|(idx, _)| idx).collect();
        if chosen.is_empty() {
            continue;
        }
        let mut chosen_counts: NameMap<usize> = NameMap::default();
        for &idx in chosen.iter().filter(|&&idx| surveyed[idx].receiver.as_str() != RECV) {
            *chosen_counts.entry(surveyed[idx].receiver.clone()).or_default() += 1;
        }
        let mut writes: NameMap<usize> = NameMap::default();
        let mut unknown_writes = false;
        count_writes(&function.body.borrow(), &mut writes, &mut unknown_writes);

        let mut repeated: Vec<(Name, usize)> = chosen_counts
            .into_iter()
            .filter(|(_, count)| *count >= 2)
            .collect();
        repeated.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.as_str().cmp(b.0.as_str())));
        let body_ref = function.body.borrow();
        let mut po_map = NameMap::default();
        for (slot, (name, count)) in repeated.into_iter().take(MAX_PO_LOCALS).enumerate() {
            let w = writes.get(&name).copied().unwrap_or(0);
            let immutable = !unknown_writes
                && (w == 0
                    || (w == 1
                        && body_ref
                            .iter()
                            .take(24)
                            .take_while(|ins| !matches!(ins, W::Call(_) | W::Loop { .. } | W::If { .. }))
                            .any(|ins| matches!(ins, W::LocalSet(n) if n == &name))));
            po_map.insert(name, (slot, !immutable, count >= 4));
        }
        drop(body_ref);

        let mut body = tarnik_ast::deep_clone_instructions(&function.body.borrow());
        let mut rewriter = Rewriter {
            function,
            harvested_cells,
            has_call_getter,
            anyref_array,
            ordinary_values,
            chosen,
            po_map,
            constants: &mut *constants,
            used_po: [false; MAX_PO_LOCALS],
            used_shape: false,
            used_split: false,
            used_proto: false,
            used_recv: false,
            next: 0,
            stats: Stats::default(),
        };
        let mut decoded = NameSet::default();
        let mut live_shape = None;
        rewriter.rewrite(&mut body, false, 0, &mut decoded, &mut live_shape);
        let done = rewriter.stats;
        let used_po = rewriter.used_po;
        let used_shape = rewriter.used_shape;
        let used_split = rewriter.used_split;
        let used_proto = rewriter.used_proto;
        let used_recv = rewriter.used_recv;
        if done.reads + done.stores == 0 {
            continue;
        }
        function.set_body(body);
        let spent = done.reads + done.stores;
        remaining = remaining.saturating_sub(spent);
        let unharvested_spent = spent.saturating_sub(done.const_specialized);
        unharvested_remaining = unharvested_remaining.saturating_sub(unharvested_spent);
        function.add_local_exact(OBJ, T::ref_null("$Object"));
        function.add_local_exact(SITE, T::I32);
        if used_proto {
            function.add_local_exact(PROTO, T::ref_null("$Object"));
        }
        if used_recv {
            function.add_local_exact(RECV, T::Anyref);
        }
        if used_proto && ordinary_values {
            function.add_local_exact(INNER, T::Anyref);
        }
        if used_shape {
            function.add_local_exact(SHAPE, T::I32);
            function.add_local_exact(VALUES, T::ref_null("$PropertyValuesArray"));
        }
        if used_split {
            function.add_local_exact(SPLIT_NUM, T::F64);
            function.add_local_exact(SPLIT_VAL, T::Anyref);
        }
        for (slot, used) in used_po.into_iter().enumerate() {
            if used {
                function.add_local_exact(po_local(slot), T::ref_null("$Object"));
            }
        }
        stats.functions += 1;
        stats.reads += done.reads;
        stats.stores += done.stores;
        stats.dominated += done.dominated;
        stats.shape_reused += done.shape_reused;
        stats.const_specialized += done.const_specialized;
    }
    if stats.functions != 0 && std::env::var_os("OFFSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "offscript-compact-ic: functions {} reads {} stores {} dominated {} shape_reused {} const_specialized {}",
            stats.functions,
            stats.reads,
            stats.stores,
            stats.dominated,
            stats.shape_reused,
            stats.const_specialized,
        );
    }
    stats
}

/// Route remaining imported `$fs_read_method_at` calls in large bodies (those not
/// already promoted inline by `hot_reads` or fused by `method_pair`) to the
/// shared unit-local `$fs_unit_method_large` helper.
pub(crate) fn localize_residual_methods(module: &mut WatModule) -> usize {
    let can_large_read = module.is_frozen("fs_read_compact_miss");
    let (method_calls, loop_methods) = module
        .own_function_values()
        .filter(|f| body_name(&f.name).is_some())
        .fold((0usize, false), |(tot, lp), f| {
            let (c, l) = count_residual_calls(&f.body.borrow(), METHOD_AT, false);
            (tot + c, lp || l)
        });
    // Amortize the ~808 B non-inlined `$fs_unit_method_large` helper across
    // >= 6 large-body method sites or any loop-hot method site in real units
    // (always enabled in bare unit tests where runtime helpers are not frozen).
    if can_large_read && !loop_methods && method_calls < MIN_LARGE_METHOD_SITES {
        return 0;
    }
    let mut methods = 0usize;
    for function in module.functions_mut() {
        if body_name(&function.name).is_none() {
            continue;
        }
        methods += localize_methods_only(&mut function.body.borrow_mut());
    }
    if methods != 0 && module.get_function(&UNIT_METHOD_LARGE[1..]).is_none() {
        module.add_function(super::method_sites::unit_method_large_entry(
            &UNIT_METHOD_LARGE[1..],
            METHOD_AT,
        ));
    }
    methods
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(recv: &str, name: i32, site: i32) -> Vec<W> {
        vec![W::local_get(recv), W::I32Const(name), W::I32Const(site), W::call(READ_AT)]
    }

    fn store(recv: &str, name: i32, val: &str, site: i32) -> Vec<W> {
        vec![W::local_get(recv), W::I32Const(name), W::local_get(val), W::I32Const(site), W::call(STORE_AT)]
    }

    fn module(body: Vec<W>) -> WatModule {
        let mut f = WatFunction::new("fs_scalar_body_f-1");
        f.add_param("$fs_scalar_arg0", &T::Anyref);
        for local in ["$a", "$b", "$v", "$receiver-1"] {
            f.add_local_exact(local, T::Anyref);
        }
        f.set_body(body);
        let mut m = WatModule::new();
        m.add_function(f);
        m
    }

    #[test]
    fn dominated_receiver_reuses_plain_object_across_calls_and_shape_across_pure_ops() {
        let mut body = vec![W::local_get("$fs_scalar_arg0"), W::local_set("$a")];
        body.extend([W::local_get("$a"), W::local_set("$receiver-1")]);
        body.extend(store("$receiver-1", 10, "$v", 32));
        body.push(W::call("$some_js_call"));
        body.push(W::Drop);
        body.extend(read("$a", 20, 64));
        body.push(W::call("$fs_local_fs_equal_literal"));
        body.push(W::Drop);
        body.extend(read("$a", 30, 96));
        body.push(W::Drop);
        let mut m = module(body);
        let stats = run(&mut m);
        assert_eq!(
            stats,
            Stats { functions: 1, reads: 2, stores: 1, dominated: 2, shape_reused: 1, methods: 0, const_specialized: 0 }
        );
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        assert_eq!(text.matches("br_on_cast").count(), 1, "{text}");
        assert_eq!(text.matches("local.set $fs_po_0").count(), 1, "{text}");
        assert_eq!(text.matches("local.get $fs_po_0").count(), 1, "{text}");
        assert_eq!(text.matches("local.get $fs_cic_values").count(), 1, "{text}");
        assert_eq!(text.matches("struct.get $Object $key_filter").count(), 2, "{text}");
        assert_eq!(text.matches("local.tee $fs_cic_shape").count(), 2, "{text}");
        assert_eq!(text.matches("local.get $fs_cic_shape").count(), 3, "{text}");
        assert!(!text.contains("$PropertyShape"), "{text}");
        assert!(!text.contains("struct.get $Object $value"), "{text}");
        assert!(!text.contains("(local $fs_cic_val "), "{text}");
    }

    #[test]
    fn loop_repeated_read_emits_bimorphic_slot_check() {
        let mut inner = read("$a", 10, 32);
        inner.push(W::Drop);
        inner.extend(read("$a", 20, 64));
        inner.push(W::Drop);
        let mut m = module(vec![W::r#loop("$l", inner)]);
        let stats = run(&mut m);
        assert_eq!(
            stats,
            Stats { functions: 1, reads: 2, stores: 0, dominated: 1, shape_reused: 1, methods: 0, const_specialized: 0 }
        );
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        assert_eq!(text.matches("i32.const -16").count(), 2, "{text}");
    }

    #[test]
    fn reassigned_receiver_invalidates_and_resets_po_local() {
        let mut body = read("$a", 10, 32);
        body.push(W::local_set("$a")); // overwrites $a!
        body.extend(read("$a", 20, 64));
        body.push(W::Drop);
        let mut m = module(body);
        let stats = run(&mut m);
        assert_eq!(
            stats,
            Stats { functions: 1, reads: 2, stores: 0, dominated: 0, shape_reused: 0, methods: 0, const_specialized: 0 }
        );
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        assert_eq!(text.matches("br_on_cast").count(), 2, "{text}");
        assert!(text.contains("ref.null $Object local.set $fs_po_0"), "{text}");
    }

    #[test]
    fn single_flat_read_outside_loop_is_not_expanded() {
        let mut body = read("$a", 10, 32);
        body.push(W::Drop);
        let mut m = module(body);
        assert_eq!(run(&mut m), Stats::default());
    }

    #[test]
    fn single_read_inside_loop_is_expanded() {
        let mut inner = read("$a", 10, 32);
        inner.push(W::Drop);
        let mut m = module(vec![W::r#loop("$l", inner)]);
        assert_eq!(
            run(&mut m),
            Stats { functions: 1, reads: 1, stores: 0, dominated: 0, shape_reused: 0, methods: 0, const_specialized: 0 }
        );
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        // Standalone loop read also gets the 2-way inline bimorphic PIC check and declares `$fs_cic_shape`.
        assert!(text.contains("i32.const -16") && text.contains("(local $fs_cic_shape i32)"), "{text}");
    }

    #[test]
    fn harvested_sites_compare_with_their_instance_shapes_first() {
        let mut cell_mono = [0u8; 32];
        cell_mono[24..28].copy_from_slice(&42i32.to_le_bytes());
        cell_mono[28..32].copy_from_slice(&3i32.to_le_bytes());
        let h_mono = harvest_own_cell(&cell_mono).unwrap();
        assert_eq!(
            h_mono,
            HarvestedOwn { kind: HarvestedKind::OwnData, shape1: 42, slot1: 3, shape2: None, key_offset: 0 }
        );
        assert_eq!(
            harvest_store_cell(&cell_mono).unwrap(),
            HarvestedOwn { kind: HarvestedKind::OwnData, shape1: 42, slot1: 3, shape2: None, key_offset: 0 }
        );

        let mut cell_bi = [0u8; 32];
        cell_bi[4..8].copy_from_slice(&((77i32 << 6) | 5).to_le_bytes());
        cell_bi[8..12].copy_from_slice(&(-16i32).to_le_bytes());
        cell_bi[24..28].copy_from_slice(&42i32.to_le_bytes());
        cell_bi[28..32].copy_from_slice(&3i32.to_le_bytes());
        let h_bi = harvest_own_cell(&cell_bi).unwrap();
        assert_eq!(
            h_bi,
            HarvestedOwn {
                kind: HarvestedKind::OwnData,
                shape1: 42,
                slot1: 3,
                shape2: Some((77, 5)),
                key_offset: 0,
            }
        );

        // Small-body non-loop unit-local calls stay compact Cranelift-inlined PIC helpers.
        let mut small_non_loop = vec![
            W::local_get("$a"), W::I32Const(10), W::I32Const(32), W::call(super::super::LOCAL_READ), W::Drop,
            W::local_get("$a"), W::I32Const(20), W::I32Const(64), W::call(super::super::LOCAL_READ), W::Drop,
        ];
        let mut m_small = module(std::mem::take(&mut small_non_loop));
        let harvested = BTreeMap::from([(32, h_mono), (64, h_bi), (96, h_mono)]);
        assert_eq!(run_sites(&mut m_small, Some(&harvested), &mut Vec::new()), Stats::default());

        // Eligible multi-access / loop sites compare with the instance's shapes
        // first (`$fs_unit_shape_*`) and bake in the slots, followed by the adaptive
        // live cell fallback (`offset=24` -> `offset=28`) for post-consolidation routes.
        let mut body = vec![W::local_get("$a"), W::I32Const(10), W::I32Const(32), W::call(READ_AT), W::Drop];
        body.extend([W::local_get("$a"), W::I32Const(20), W::I32Const(64), W::call(READ_AT), W::Drop]);
        body.extend([
            W::local_get("$a"),
            W::I32Const(30),
            W::I32Const(1),
            W::RefI31,
            W::I32Const(96),
            W::call(STORE_AT),
        ]);
        let mut m = module(body);
        let mut constants = Vec::new();
        let stats = run_sites(&mut m, Some(&harvested), &mut constants);
        assert_eq!(constants, [(32, h_mono.form()), (64, h_bi.form()), (96, h_mono.form())]);
        assert_eq!(stats.const_specialized, 3);
        assert_eq!(stats.stores, 1);
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        assert!(!text.contains("$PropertyShape"), "flat key_filter IC must not chase $PropertyShape:\n{text}");
        assert!(!text.contains("i32.const 42") && !text.contains("i32.const 77"), "a Store's shape in shared code:\n{text}");
        let pos_c42 = text.find("global.get $fs_unit_shape_0").expect("missing first shape");
        let pos_c77 = text.find("global.get $fs_unit_shape_1b").expect("missing second shape");
        let pos_adaptive = text.find("offset=24").expect("missing multi-route adaptive fallback");
        assert!(pos_c42 < pos_adaptive && pos_c77 < text.rfind("offset=24").unwrap(), "{text}");
        // Each global that the code compares with starts out unlike any shape
        // and takes its value from the site's words.
        let load = place_shape_globals(&mut m, &constants, 128).unwrap();
        assert_eq!(load.len(), 3 * 4);
        for (name, address) in [("$fs_unit_shape_0", 128), ("$fs_unit_shape_1", 136), ("$fs_unit_shape_1b", 140), ("$fs_unit_shape_2", 144)] {
            assert_eq!(m.globals[name].init, [W::I32Const(NO_SHAPE)]);
            assert!(load.windows(3).any(|w| w[0] == W::I32Const(address) && w[2] == W::global_set(name)));
        }
    }

    #[test]
    fn deep_cold_branch_reads_are_skipped() {
        let mut inner = read("$a", 10, 32);
        inner.push(W::Drop);
        inner.extend(read("$a", 20, 64));
        inner.push(W::Drop);
        let mut nested = inner;
        for _ in 0..4 {
            nested = vec![W::I32Const(1), W::r#if(nested, None)];
        }
        let mut m = module(nested);
        assert_eq!(run(&mut m), Stats::default());
    }

    #[test]
    fn large_body_methods_route_to_unit_method_large() {
        let body = vec![
            W::local_get("$a"),
            W::I32Const(10),
            W::I32Const(32),
            W::call(METHOD_AT),
            W::Drop,
        ];
        let mut m = module(body);
        let stats = run(&mut m);
        assert_eq!(stats.methods, 1);
        assert!(m.get_function("fs_unit_method_large").is_some());
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        assert!(text.contains("call $fs_unit_method_large"), "{text}");
    }

    #[test]
    fn harvested_own_getter_and_proto_data_and_proto_getter_specialize_inline() {
        // 1. OwnGetter: `word(24) == -shape_word` (`-15`) and `word(28) == slot` (`2`).
        let mut cell_own_get = [0u8; 32];
        cell_own_get[24..28].copy_from_slice(&(-15i32).to_le_bytes());
        cell_own_get[28..32].copy_from_slice(&2i32.to_le_bytes());
        let h_own_get = harvest_read_or_method_cell(&cell_own_get, false).unwrap();
        assert_eq!(
            h_own_get,
            HarvestedOwn {
                kind: HarvestedKind::OwnGetter,
                shape1: 15,
                slot1: 2,
                shape2: None,
                key_offset: 0,
            }
        );

        // 2. Depth-1 ProtoData: `word(20) == 1`, `word(8) == recv_shape`, `word(4) == proto_slot`,
        //    `word(16) == proto_shape_word`.
        let mut cell_proto_data = [0u8; 32];
        cell_proto_data[4..8].copy_from_slice(&4i32.to_le_bytes());
        cell_proto_data[8..12].copy_from_slice(&20i32.to_le_bytes());
        cell_proto_data[16..20].copy_from_slice(&30i32.to_le_bytes());
        cell_proto_data[20..24].copy_from_slice(&1i32.to_le_bytes());
        let h_proto_data = harvest_read_or_method_cell(&cell_proto_data, true).unwrap();
        assert_eq!(
            h_proto_data,
            HarvestedOwn {
                kind: HarvestedKind::ProtoData,
                shape1: 20,
                slot1: 4,
                shape2: Some((30, 4)),
                key_offset: 0,
            }
        );

        // 3. Depth-1 ProtoGetter: `word(20) == 1`, `word(16) == -proto_shape_word`.
        let mut cell_proto_get = cell_proto_data;
        cell_proto_get[4..8].copy_from_slice(&3i32.to_le_bytes());
        cell_proto_get[16..20].copy_from_slice(&(-30i32).to_le_bytes());
        let h_proto_get = harvest_read_or_method_cell(&cell_proto_get, false).unwrap();
        assert_eq!(
            h_proto_get,
            HarvestedOwn {
                kind: HarvestedKind::ProtoGetter,
                shape1: 20,
                slot1: 3,
                shape2: Some((30, 3)),
                key_offset: 0,
            }
        );

        let body = vec![
            W::local_get("$a"), W::I32Const(10), W::I32Const(32), W::call(super::super::LOCAL_READ), W::Drop,
            W::local_get("$a"), W::I32Const(20), W::I32Const(64), W::call(METHOD_AT), W::Drop,
            W::local_get("$b"), W::I32Const(30), W::I32Const(96), W::call(READ_AT), W::Drop,
        ];
        let mut m = module(body);
        m.add_function(WatFunction::new("fs_call_getter"));
        let harvested = BTreeMap::from([
            (32, h_own_get),
            (64, h_proto_data),
            (96, h_proto_get),
        ]);
        let stats = run_sites(&mut m, Some(&harvested), &mut Vec::new());
        assert_eq!(stats.const_specialized, 3);
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        assert!(text.contains("$AccessorMethod"), "{text}");
        assert!(text.contains("call $fs_call_getter"), "{text}");
        assert!(text.contains("struct.get $Object $own_prototype"), "{text}");
        assert!(text.contains("(local $fs_cic_proto (ref null $Object))"), "{text}");
    }

    #[test]
    fn harvested_absences_and_stack_receivers_specialize_inline() {
        // A watched chain that lacks the name: `word(20) >= 512`, no own slot.
        let mut cell = [0u8; 32];
        cell[8..12].copy_from_slice(&20i32.to_le_bytes());
        cell[20..24].copy_from_slice(&514i32.to_le_bytes());
        let absent = harvest_read_or_method_cell(&cell, false).unwrap();
        assert_eq!(
            absent,
            HarvestedOwn { kind: HarvestedKind::Absent, shape1: 20, slot1: 0, shape2: None, key_offset: 0 }
        );
        // Not for a call, a dictionary's record, or a site with an own shape too.
        assert_eq!(harvest_read_or_method_cell(&cell, true), None);
        let mut other = cell;
        other[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(harvest_read_or_method_cell(&other, false), None);
        other = cell;
        other[24..28].copy_from_slice(&7i32.to_le_bytes());
        assert_ne!(harvest_read_or_method_cell(&other, false).map(|own| own.kind), Some(HarvestedKind::Absent));

        // `f().a` and `f().b`: the receiver is on the stack only.
        let site = |name, cell| {
            vec![W::call("$fs_scalar_body_g-1"), W::I32Const(name), W::I32Const(cell), W::call(READ_AT), W::Drop]
        };
        let own = HarvestedOwn { kind: HarvestedKind::OwnData, shape1: 42, slot1: 3, shape2: None, key_offset: 0 };
        let mut m = module([site(10, 32), site(20, 64), site(30, 96)].concat());
        let stats = run_sites(&mut m, Some(&BTreeMap::from([(32, own), (64, absent)])), &mut Vec::new());
        assert_eq!((stats.const_specialized, stats.dominated), (2, 0));
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        assert_eq!(text.matches("(local $fs_cic_recv anyref)").count(), 1, "{text}");
        // The absence holds for the watch epoch, the count of levels and the prototype.
        for part in ["offset=16 global.get $fs_watch_epoch", "i32.const 512 i32.ge_u", "struct.get $PropertyMap $identity"] {
            assert_eq!(text.matches(part).count(), 1, "{part}:\n{text}");
        }
        // Every site keeps its general read, the one that never ran as it was.
        assert_eq!(text.matches("call $fs_read_named_property_at").count(), 3, "{text}");
    }

    #[test]
    fn harvested_methods_accept_collections_where_the_types_exist() {
        let method = HarvestedOwn { kind: HarvestedKind::ProtoData, shape1: 20, slot1: 4, shape2: Some((30, 4)), key_offset: 0 };
        let body = || vec![W::local_get("$a"), W::I32Const(10), W::I32Const(32), W::call(METHOD_AT), W::Drop];
        let harvested = BTreeMap::from([(32, method)]);
        let mut plain = module(body());
        assert_eq!(run_sites(&mut plain, Some(&harvested), &mut Vec::new()).const_specialized, 1);
        let text = plain.get_function("fs_scalar_body_f-1").unwrap().to_string();
        assert!(!text.contains("$CollectionTable"), "{text}");

        let mut m = module(body());
        for ty in EXOTIC_VALUES.iter().chain(&["$CollectionTable"]) {
            m.add_type(*ty, T::Struct(Vec::new()));
        }
        assert_eq!(run_sites(&mut m, Some(&harvested), &mut Vec::new()).const_specialized, 1);
        let text = m.get_function("fs_scalar_body_f-1").unwrap().to_string();
        for ty in EXOTIC_VALUES {
            assert!(text.contains(&format!("ref.test (ref {ty}) br_if $fs_cic_miss")), "{ty}:\n{text}");
        }
        assert!(text.contains("ref.test (ref $CollectionTable) br_if $fs_cic_ord"), "{text}");
    }
}
