//! Reclaiming the dynamic arena data of released eval and `Function` units.
//!
//! Every compiled dynamic unit writes its data (bytecode, recipes, function
//! descriptors, site cells, string literal text, canonical names) into the
//! dynamic arena, a bump region of the runtime's linear memory. The release
//! pass (`release_units`) frees units nothing can run any more, but their data
//! stayed: names that became canonical are kept by offset in property keys and
//! name tables, and literal strings may have escaped as `StaticString`s that
//! point into the data.
//!
//! A *reclaimable* region is the data of an eval or `Function` unit whose root
//! runs as data (the direct oxc-to-data path, `compile_direct_source`, or a
//! data root of the unit pipeline), that may define no generator or async
//! function (`units::reclaimable_request`: a suspended frame keeps bytecode
//! positions without its Function object) and that registered no new
//! canonical name, or the first-call bytecode of one of its functions that
//! registered none: nothing outside the region can then
//! name an offset inside it except a `StaticString` (literal text) or the
//! unit's own functions, descriptors and active frames, which the release pass
//! already censuses. When the pass releases such a unit, its regions become
//! *pending*. After the pass's collection, every `StaticString` still in the GC
//! heap is censused; a pending region that no live `StaticString` points into
//! is zeroed (fresh arena memory is zero, and units assume it) and *free*.
//!
//! Free regions are coalesced with their neighbours, and a free region that
//! ends at the arena's allocation point lowers that point, so the common loop
//! of distinct evals reuses the same memory after each pass. A region that
//! cannot rejoin the top is reused by a later eval unit whose whole reservation
//! fits in it (`take`, first fit, lowest address): the unit compiles at that
//! address and the rest of the region returns to the free list. Pending regions
//! held by live strings are retried on every pass.
//!
//! Generators and async functions: a suspended interpreter activation keeps
//! its function's record address (`$fs_tier0_frame.record`), not its Function
//! object. Regions of units that define them are freed only when no live
//! frame's record lies inside them (a second census, of frames); native
//! (tiered) suspensions keep their instance, which the release pass cannot
//! release while anything refers to it.
//!
//! A census waits until the regions that need one hold `CENSUS_BYTES`, so
//! released text regions wait for at most that much more data.
//!
//! Canonical names are registered in increasing offset order, so neither a
//! reused region nor a lowered allocation point may lie below the last
//! registered name (the *floor*): freed memory below it is reused only once it
//! rejoins the top above the floor.
//!
//! Bounds: the free and pending lists hold at most one entry per released
//! region that is not adjacent to another (coalescing merges neighbours); the
//! memory they describe is memory the arena already has. Regions that register
//! new canonical names, units with native roots, units that may suspend, the
//! expression cache and run-time names stay permanent, as before (see
//! docs/eval-direct-path.md, "Retention").

use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Regions {
    /// Coalesced free regions, sorted by start.
    free: Vec<(u32, u32)>,
    /// Released regions waiting for no live `StaticString` to point into
    /// them, and whether one could (`Region::strings`).
    pending: Vec<Region>,
    /// First-call bytecode regions of reclaimable namespaces, by namespace base.
    bodies: HashMap<u32, Vec<Region>>,
    pub(super) stats: Stats,
}

/// Counters for the retention report (`retention_report`).
#[derive(Default, Clone, Copy)]
pub(super) struct Stats {
    pub(super) direct_units: u64,
    pub(super) direct_bytes: u64,
    pub(super) direct_name_bytes: u64,
    pub(super) unit_units: u64,
    pub(super) unit_bytes: u64,
    pub(super) unit_name_bytes: u64,
    pub(super) body_regions: u64,
    pub(super) body_bytes: u64,
    pub(super) body_name_bytes: u64,
    pub(super) reclaimable_bytes: u64,
    pub(super) reclaimed_bytes: u64,
    pub(super) reused_regions: u64,
    pub(super) top_returns: u64,
    pub(super) censuses: u64,
    pub(super) segment_bytes: u64,
    pub(super) segment_overflows: u64,
    pub(super) inline_retries: u64,
}

/// Pending text-holding bytes that start a census: a walk of the GC heap's
/// StaticStrings costs about as much as compiling a few hundred small evals,
/// so it waits until it can free this much. Bounds what waits for it.
const CENSUS_BYTES: u64 = 256 << 10;

pub(super) fn align(bytes: usize) -> u32 { ((bytes as u32) + 3) & !3 }

/// A reclaimable region and whether a `StaticString` could point into it.
/// One cannot when its source text has no quote, backtick or slash (no
/// string, template or RegExp literal) and it placed no name: then its data
/// holds no text at all, and it needs no census.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Region {
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) strings: bool,
    /// Its unit defines generators or async functions: an interpreter frame
    /// (`$fs_tier0_frame`) may still point at a function record inside it.
    pub(super) frames: bool,
}

impl Region {
    pub(super) fn new(start: u32, end: u32, source: &str, placed_names: bool) -> Self {
        Region { start, end, strings: placed_names || source.contains(['"', '\'', '`', '/']), frames: false }
    }

    fn needs_census(&self) -> bool { self.strings || self.frames }
}

impl Regions {
    /// A reclaimable namespace's functions will add first-call regions.
    pub(super) fn track_namespace(&mut self, base: u32) { self.bodies.entry(base).or_default(); }

    pub(super) fn tracks(&self, base: u32) -> bool { self.bodies.contains_key(&base) }

    pub(super) fn add_body(&mut self, base: u32, region: Region) {
        if let Some(regions) = self.bodies.get_mut(&base) { regions.push(region); }
    }

    /// The unit owning `namespace` (if any) and `region` were released.
    pub(super) fn released(&mut self, region: Option<Region>, namespace: Option<u32>) {
        let frames = region.is_some_and(|region| region.frames);
        if let Some(region) = region { self.pending.push(region); }
        if let Some(bodies) = namespace.and_then(|base| self.bodies.remove(&base)) {
            self.pending.extend(bodies.into_iter().map(|body| Region { frames: body.frames || frames, ..body }));
        }
    }

    pub(super) fn has_pending(&self) -> bool { !self.pending.is_empty() }

    /// Whether the regions that need a census hold enough to pay for walking
    /// the heap now (`CENSUS_BYTES`); otherwise they wait for a later pass.
    pub(super) fn census_due(&self) -> bool {
        self.pending.iter().filter(|r| r.needs_census()).map(|r| u64::from(r.end - r.start)).sum::<u64>() >= CENSUS_BYTES
    }

    /// The span of pending regions that need a census, for it to keep only
    /// offsets inside; `None` when none does.
    pub(super) fn census_span(&self) -> Option<(u32, u32)> {
        let start = self.pending.iter().filter(|r| r.needs_census()).map(|r| r.start).min()?;
        Some((start, self.pending.iter().filter(|r| r.needs_census()).map(|r| r.end).max()?))
    }

    /// The span of pending regions that wait for no live frame record.
    pub(super) fn frame_span(&self) -> Option<(u32, u32)> {
        let start = self.pending.iter().filter(|r| r.frames).map(|r| r.start).min()?;
        Some((start, self.pending.iter().filter(|r| r.frames).map(|r| r.end).max()?))
    }

    /// Split pending regions by the sorted live `StaticString` offsets and
    /// live interpreter frames' record offsets (`None`: that census could not
    /// be made): regions no offset falls into, and those that need none, are
    /// returned (to be zeroed and freed); the rest stay.
    pub(super) fn census(&mut self, live: Option<&[u32]>, frames: Option<&[u32]>) -> Vec<(u32, u32)> {
        if live.is_some() { self.stats.censuses += 1; }
        let mut freed = Vec::new();
        let inside = |offsets: &[u32], region: &Region| {
            let at = offsets.partition_point(|&offset| offset < region.start);
            offsets.get(at).is_some_and(|&offset| offset < region.end)
        };
        self.pending.retain(|region| {
            let held = region.strings && live.is_none_or(|live| inside(live, region))
                || region.frames && frames.is_none_or(|frames| inside(frames, region));
            if !held { freed.push((region.start, region.end)); }
            held
        });
        freed
    }

    /// Add a zeroed region to the free list, coalescing with neighbours.
    pub(super) fn free(&mut self, region: (u32, u32)) {
        if region.0 >= region.1 { return; }
        let at = self.free.partition_point(|r| r.0 < region.0);
        self.free.insert(at, region);
        // Merge with the following, then the preceding, region.
        if at + 1 < self.free.len() && self.free[at].1 == self.free[at + 1].0 {
            self.free[at].1 = self.free[at + 1].1;
            self.free.remove(at + 1);
        }
        if at > 0 && self.free[at - 1].1 == self.free[at].0 {
            self.free[at - 1].1 = self.free[at].1;
            self.free.remove(at);
        }
    }

    /// The free region ending at `top`, if any: the arena's allocation point
    /// can move down to its start.
    pub(super) fn take_ending_at(&mut self, top: u32, floor: u32) -> Option<u32> {
        let last = self.free.last()?;
        if last.1 != top || last.0 < floor { return None; }
        self.stats.top_returns += 1;
        Some(self.free.pop().unwrap().0)
    }

    /// The lowest free region of at least `bytes` that starts at or above
    /// `floor`, removed from the list. Canonical names must be registered in
    /// increasing offset order, so a unit that may register some cannot be
    /// placed below the last registered one (`floor`).
    pub(super) fn take(&mut self, bytes: usize, floor: u32) -> Option<(u32, u32)> {
        let at = self.free.iter().position(|r| r.0 >= floor && (r.1 - r.0) as usize >= bytes)?;
        self.stats.reused_regions += 1;
        Some(self.free.remove(at))
    }

    pub(super) fn take_free(&mut self) -> Vec<(u32, u32)> { std::mem::take(&mut self.free) }
    pub(super) fn restore_free(&mut self, free: Vec<(u32, u32)>) { debug_assert!(self.free.is_empty()); self.free = free; }

    pub(super) fn free_bytes(&self) -> u64 { self.free.iter().map(|r| u64::from(r.1 - r.0)).sum() }
    pub(super) fn pending_bytes(&self) -> u64 { self.pending.iter().map(|r| u64::from(r.end - r.start)).sum() }
    pub(super) fn free_regions(&self) -> usize { self.free.len() }
    pub(super) fn pending_regions(&self) -> usize { self.pending.len() }
    pub(super) fn tracked_namespaces(&self) -> usize { self.bodies.len() }
}

#[cfg(test)]
mod tests {
    use super::Regions;

    #[test]
    fn free_regions_coalesce_and_census_keeps_held_regions() {
        let mut regions = Regions::default();
        regions.free((100, 200));
        regions.free((300, 400));
        regions.free((200, 300));
        assert_eq!(regions.free, vec![(100, 400)]);
        regions.free((500, 600));
        assert_eq!(regions.take_ending_at(600, 550), None);
        assert_eq!(regions.take_ending_at(600, 0), Some(500));
        assert_eq!(regions.take_ending_at(400, 0), Some(100));
        assert!(regions.free.is_empty());
        let region = |start, end, strings| super::Region { start, end, strings, frames: false };
        regions.released(Some(region(1000, 1100, true)), None);
        regions.released(Some(region(1100, 1200, true)), None);
        regions.released(Some(region(1200, 1300, true)), None);
        regions.released(Some(region(1300, 1400, false)), None);
        assert_eq!(regions.census_span(), Some((1000, 1300)));
        assert_eq!(regions.census(None, None), vec![(1300, 1400)]);
        let freed = regions.census(Some(&[1150, 1299]), None);
        assert_eq!(freed, vec![(1000, 1100)]);
        assert_eq!(regions.pending, vec![region(1100, 1200, true), region(1200, 1300, true)]);
        assert_eq!(regions.census(Some(&[]), None), vec![(1100, 1200), (1200, 1300)]);
        // A region whose unit may suspend waits for no frame record inside it.
        let suspending = super::Region { start: 2000, end: 2100, strings: false, frames: true };
        regions.released(Some(suspending), None);
        assert_eq!(regions.census(Some(&[]), None), vec![]);
        assert_eq!(regions.census(Some(&[]), Some(&[2050])), vec![]);
        assert_eq!(regions.census(Some(&[]), Some(&[1990, 2100])), vec![(2000, 2100)]);
        assert!(super::Region::new(0, 4, "1 + 2", false) == region(0, 4, false));
        assert!(super::Region::new(0, 4, "f('x')", false).strings && super::Region::new(0, 4, "x", true).strings);
        regions.free((10, 20));
        regions.free((40, 100));
        regions.free((200, 260));
        assert_eq!(regions.take(50, 150), Some((200, 260)));
        assert_eq!(regions.take(50, 0), Some((40, 100)));
        assert_eq!(regions.take(50, 0), None);
    }
}
