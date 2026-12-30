//! Node listeners coalesce hot module functions as worker slots open. That
//! timing varies across processes, and during warm-up it splits a busy module
//! into many units of one or two functions, each with its own mapping, helper
//! copies and instance. Remember which batches compiled together, so that the
//! next launch asks for the same units, which have stored code.
//!
//! Hints never start compilation of a cold function. An existing unit can
//! supply a hot subset along with its siblings, subject to the Store's
//! checks on their ownership, call sites and parameter feedback.
use super::{FileStore, Identity, checked, verified};
use std::sync::{Arc, Mutex, OnceLock, Weak, atomic::{AtomicU32, Ordering}};

const MAGIC: &[u8; 8] = b"fstierG4";
const MAX_BATCHES: usize = 1024;
const MAX_GROUP: usize = 32;
/// Encoded plan: at most 1024 groups of about 5 bytes, as many varint IDs and
/// a 32-byte record name for each of at most 512 groups of two or more.
const MAX_BYTES: u64 = 32 << 10;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct DemandGroup {
    index: u16,
    pub(crate) count: u8,
    /// A stored unit holds exactly this group (`Group::unit`).
    pub(crate) named: bool,
}

/// Marks the index of a group that a Store of this process started. A stored
/// plan has at most `MAX_BATCHES` groups, so its indices never have it.
const LIVE_INDEX: u16 = 1 << 15;

impl DemandGroup {
    /// Claimed in this process, not read from a stored plan.
    pub(crate) fn live(self) -> bool { self.index & LIVE_INDEX != 0 }
}

/// Sorted, immutable and at most 8 KiB per participating namespace.
/// The request thread only probes this on a new hot batch.
#[derive(Default)]
pub(crate) struct DemandGroups(Box<[(u32, DemandGroup)]>);

impl DemandGroups {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn find(&self, batch: u32) -> Option<DemandGroup> {
        let at = self.0.binary_search_by_key(&batch, |&(b, _)| b).ok()?;
        Some(self.0[at].1)
    }

    /// Every batch of a group, sorted. For one dispatch, not a hot entry.
    pub(crate) fn members(&self, group: DemandGroup) -> Vec<u32> {
        let mut batches = Vec::with_capacity(group.count.into());
        batches.extend(self.0.iter().filter(|(_, g)| *g == group).map(|&(batch, _)| batch));
        batches
    }

    pub(crate) fn any_member(&self, group: DemandGroup, test: impl Fn(u32) -> bool) -> bool {
        self.0.iter().any(|&(batch, g)| g == group && test(batch))
    }

    /// The groups with a member that passes `test`.
    pub(crate) fn groups_with(&self, test: impl Fn(u32) -> bool) -> std::collections::HashSet<DemandGroup> {
        self.0.iter().filter(|&&(batch, _)| test(batch)).map(|&(_, group)| group).collect()
    }

    fn from_plan(plan: &Plan, batches: usize) -> Self {
        let mut members = Vec::new();
        for (i, planned) in plan.groups.iter().enumerate() {
            let group = &planned.batches;
            // A batch alone has nothing to wait for, but its hint keeps other
            // functions out of a unit that has stored code.
            if group.iter().any(|&b| b as usize >= batches) {
                continue;
            }
            let hint = DemandGroup {
                index: i as u16,
                count: group.len() as u8,
                named: planned.unit.is_some(),
            };
            members.extend(group.iter().map(|&b| (b, hint)));
        }
        members.sort_unstable_by_key(|&(b, _)| b);
        // Overlapping groups describe no partition.
        if members.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Self::default();
        }
        Self(members.into_boxed_slice())
    }
}

/// Solo workers keep the stored plan without a version counter or a lock.
pub(crate) enum GroupSource {
    Fixed(Arc<DemandGroups>),
    Live(Arc<LiveGroups>),
}

impl Default for GroupSource {
    fn default() -> Self { Self::Fixed(Arc::default()) }
}

impl GroupSource {
    pub(crate) fn version(&self) -> u32 {
        match self {
            Self::Fixed(_) => 0,
            Self::Live(plan) => plan.version(),
        }
    }

    pub(crate) fn current(&self) -> Arc<DemandGroups> {
        match self {
            Self::Fixed(plan) => Arc::clone(plan),
            Self::Live(plan) => plan.current(),
        }
    }
}

/// One namespace's plan while workers of one server use it: the stored groups,
/// then each new batch that a compiler worker starts. Stores heat the same
/// functions at different times. Without this each Store cuts them into units
/// of its own, and no two of those share code.
///
/// Only a hint. A Store still checks every fact of a unit before using it, and
/// a claim whose compile fails merely groups the functions that it named.
#[derive(Default)]
pub(crate) struct LiveGroups {
    /// Grows with each claim. A Store reads it before taking the lock.
    version: AtomicU32,
    current: Mutex<Arc<DemandGroups>>,
}

/// One server's live namespaces. A reference here pins neither the unit
/// nor its plan. A worker holds at most 128 plans, each with 1,024 entries.
#[derive(Default)]
pub(crate) struct BatchPlans {
    groups: Mutex<std::collections::HashMap<String, Weak<LiveGroups>>>,
    observations: Mutex<std::collections::HashMap<String, Arc<Observations>>>,
    pub(crate) chunks: super::chunks::SharedChunks,
}

/// The hints that a unit was compiled with. Its code checks each of them.
#[derive(Default)]
pub(crate) struct Observations {
    pub harvested: Arc<crate::lookups::compact_ic::HarvestedSnapshots>,
    pub reads: crate::tier0::read_feedback::Snapshot,
    pub params: crate::param_feedback::Snapshot,
}

/// Units whose observations a server keeps, some 1 KiB each and up to 30 KiB
/// for a large consolidated one.
const MAX_OBSERVED: usize = 512;

impl BatchPlans {
    /// The observations to compile `unit` with: a sibling's if they hold most
    /// of `own`, or else `own`, which later siblings then find. `unit` names
    /// everything else that its code depends on.
    pub(crate) fn observations(&self, unit: String, own: Observations) -> Arc<Observations> {
        let mut known = self.observations.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(sibling) = known.get(&unit)
            && sibling.cover(&own)
        {
            return sibling.clone();
        }
        if known.len() == MAX_OBSERVED && !known.contains_key(&unit) { known.clear(); }
        let own = Arc::new(own);
        known.insert(unit, own.clone());
        own
    }
}

impl Observations {
    /// Whether at least 7 in 8 of the facts of each kind in `other` are here.
    fn cover(&self, other: &Self) -> bool {
        let most = |same: usize, all: usize| same * 8 >= all * 7;
        // Names that were linked late have other addresses in other Stores.
        let kinds = |reads: &[(i32, crate::tier0::read_feedback::Hint)]| {
            let mut kinds: Vec<u8> = reads.iter().map(|&(_, hint)| hint as u8).collect();
            kinds.sort_unstable();
            kinds
        };
        let harvested = other.harvested.iter().flat_map(|(id, sites)| {
            let here = self.harvested.get(id);
            sites.iter().map(move |(site, own)| here.and_then(|here| here.get(site)).is_some_and(|h| h.form() == own.form()))
        });
        let reads = other.reads.iter()
            .filter(|&(id, reads)| self.reads.get(id).is_some_and(|here| kinds(here) == kinds(reads))).count();
        let tags = |params: &crate::param_feedback::Snapshot, id| params.get(id).map_or(0, |params| crate::param_feedback::hint_tags(params));
        let hinted = || other.params.keys().filter(|id| tags(&other.params, id) != 0);
        let params = hinted().filter(|id| tags(&self.params, id) == tags(&other.params, id)).count();
        let (same, all) = harvested.fold((0, 0), |(same, all), here| (same + usize::from(here), all + 1));
        most(same, all) && most(reads, other.reads.len()) && most(params, hinted().count())
    }
}

impl LiveGroups {
    fn new(groups: DemandGroups) -> Self {
        Self { version: AtomicU32::new(0), current: Mutex::new(Arc::new(groups)) }
    }

    pub(crate) fn version(&self) -> u32 { self.version.load(Ordering::Acquire) }

    /// Copies one pointer under the lock.
    pub(crate) fn current(&self) -> Arc<DemandGroups> { self.lock().clone() }

    fn lock(&self) -> std::sync::MutexGuard<'_, Arc<DemandGroups>> {
        self.current.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Group those of `batches` that no group has yet. The first claim wins and
    /// no group ever changes, so hints that a Store already took stay valid.
    /// Runs on a compiler worker, at most once per dispatched unit.
    pub(crate) fn claim(&self, batches: &[u32]) {
        let mut current = self.lock();
        if current.0.len() == MAX_BATCHES { return; }
        let mut fresh = [0; MAX_GROUP];
        let mut n = 0;
        for &batch in batches {
            if current.find(batch).is_some() || fresh[..n].contains(&batch) { continue; }
            if n == MAX_GROUP || current.0.len() + n == MAX_BATCHES { return; }
            fresh[n] = batch;
            n += 1;
        }
        if n == 0 { return; }
        let new = &fresh[..n];
        // One monotonically increasing version per live group. Stored groups
        // never have LIVE_INDEX set, and there are at most MAX_BATCHES claims.
        let index = LIVE_INDEX | self.version.load(Ordering::Relaxed) as u16;
        // The unit is usually stored by the time another Store has only part of
        // it hot. If it is not, looking for it costs that worker one plan read.
        let hint = DemandGroup { index, count: new.len() as u8, named: new.len() > 1 };
        let mut members = Vec::with_capacity(current.0.len() + new.len());
        members.extend_from_slice(&current.0);
        members.extend(new.iter().map(|&b| (b, hint)));
        members.sort_unstable_by_key(|&(b, _)| b);
        *current = Arc::new(DemandGroups(members.into_boxed_slice()));
        self.version.fetch_add(1, Ordering::Release);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Group {
    batches: Vec<u32>,
    /// Planned by an earlier launch. Such a group can split but never grows,
    /// so that repeated launches converge on units with stored code.
    settled: bool,
    /// The record with the code of exactly this group, if a launch that has
    /// only part of the group hot may load it (`Profile`).
    unit: Option<[u8; 32]>,
}

/// Disjoint groups, newest first.
#[derive(Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Plan {
    /// Siblings in the same process can share an already compiled unit even
    /// if one of them asks to compile only part of it.
    launch: u32,
    groups: Vec<Group>,
}

impl Plan {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let (plan, rest) = postcard::take_from_bytes::<Self>(verified(bytes)?.strip_prefix(MAGIC)?).ok()?;
        if !rest.is_empty() { return None; }
        let mut room = MAX_BATCHES;
        for group in &plan.groups {
            if !(1..=MAX_GROUP).contains(&group.batches.len()) {
                return None;
            }
            room = room.checked_sub(group.batches.len())?;
        }
        Some(plan)
    }

    fn encode(&self) -> Option<Vec<u8>> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(postcard::to_allocvec(self).ok()?);
        Some(checked(bytes))
    }

    /// Later workloads can split a unit when only part of it gets hot.
    /// Keep the exact partition until that happens so stored code is reusable.
    fn settle(&mut self) {
        for group in &mut self.groups {
            group.settled = true;
        }
    }

    /// Record one compiled unit. Returns whether the plan changed.
    fn record(&mut self, launch: u32, batches: &[u32], unit: Option<[u8; 32]>) -> bool {
        if self.launch != launch {
            self.settle();
            self.launch = launch;
        }
        // The same functions, compiled for other feedback and maybe in another
        // order: name the newest code. Code that no other launch may load has
        // no name, and leaves the name of older code that still exists.
        if let Some(same) = self.groups.iter_mut().find(|g| {
            g.batches.len() == batches.len() && batches.iter().all(|b| g.batches.contains(b))
        }) {
            let renamed = unit.is_some() && same.unit != unit;
            if renamed {
                same.unit = unit;
            }
            return renamed;
        }
        // Another worker can compile part of a unit this launch already
        // recorded. That does not improve the partition.
        if self
            .groups
            .iter()
            .any(|g| !g.settled && batches.iter().all(|batch| g.batches.contains(batch)))
        {
            return false;
        }
        // Keep the newest groups. A changed workload supersedes a unit of this
        // launch. A planned group whose members did not all become hot in
        // time splits into this unit and the rest.
        let mut split = false;
        let mut room = MAX_BATCHES - batches.len();
        self.groups.retain_mut(|g| {
            if g.batches.iter().any(|b| batches.contains(b)) {
                if !g.settled {
                    return false;
                }
                split = true;
                g.batches.retain(|b| !batches.contains(b));
                g.unit = None;
            }
            if g.batches.is_empty() || g.batches.len() > room {
                return false;
            }
            room -= g.batches.len();
            true
        });
        self.groups.insert(
            0,
            Group {
                batches: batches.to_vec(),
                settled: split,
                unit,
            },
        );
        true
    }
}

/// Tells this process's records from an earlier one's. A collision only
/// delays updating hints until another launch.
fn launch() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    static LAUNCH: OnceLock<u32> = OnceLock::new();
    *LAUNCH.get_or_init(|| {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish() as u32
    })
}

impl Identity {
    fn group_name(&self) -> String {
        format!("{}.tiergroups", self.stem)
    }

    fn read_plan(&self, files: &FileStore) -> Option<Plan> {
        Plan::decode(&files.read(&self.group_name(), MAX_BYTES)?)
    }

    pub(crate) fn demand_groups(&self, batches: usize) -> DemandGroups {
        let Some(plan) = self.files.as_ref().and_then(|files| self.read_plan(files)) else {
            return DemandGroups::default();
        };
        DemandGroups::from_plan(&plan, batches)
    }

    pub(crate) fn live_groups(&self, batches: usize, shared: Option<&BatchPlans>) -> GroupSource {
        let Some(shared) = shared else { return GroupSource::Fixed(Arc::new(self.demand_groups(batches))) };
        let plans = || shared.groups.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(live) = plans().get(&self.stem).and_then(Weak::upgrade) { return GroupSource::Live(live); }
        // Read the disk without the lock. If workers race, use the first result.
        let live = Arc::new(LiveGroups::new(self.demand_groups(batches)));
        let mut plans = plans();
        if let Some(other) = plans.get(&self.stem).and_then(Weak::upgrade) { return GroupSource::Live(other); }
        const LIMIT: usize = 1024;
        if plans.len() >= LIMIT { plans.retain(|_, plan| plan.strong_count() != 0); }
        if plans.len() < LIMIT { plans.insert(self.stem.clone(), Arc::downgrade(&live)); }
        GroupSource::Live(live)
    }

    /// The record with the code of exactly `batches`, in any order.
    pub(super) fn group_unit(&self, files: &FileStore, batches: &[u32]) -> Option<[u8; 32]> {
        let plan = self.read_plan(files)?;
        let group = plan.groups.iter().find(|g| {
            g.batches.len() == batches.len() && batches.iter().all(|b| g.batches.contains(b))
        })?;
        group.unit
    }

    pub(super) fn remember_group(
        &self,
        files: &FileStore,
        batches: &[u32],
        unit: Option<[u8; 32]>,
        publish: impl FnOnce(&str, &[u8]),
    ) {
        if !(1..=MAX_GROUP).contains(&batches.len()) {
            return;
        }
        // Serialize updates to one namespace across compiler workers. Other
        // processes can race the atomic publication, losing a hint at worst.
        static WRITERS: [Mutex<()>; 16] = [const { Mutex::new(()) }; 16];
        let Ok(_writer) = WRITERS[self.source.0 as usize % WRITERS.len()].lock() else {
            return;
        };
        let mut plan = self.read_plan(files).unwrap_or_default();
        if plan.record(launch(), batches, unit)
            && let Some(bytes) = plan.encode()
        {
            publish(&self.group_name(), &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sets(plan: &Plan) -> Vec<Vec<u32>> {
        plan.groups.iter().map(|g| g.batches.clone()).collect()
    }

    #[test]
    fn module_demand_groups_are_disjoint_bounded_and_checked() {
        let mut plan = Plan::default();
        for i in 0..=MAX_BATCHES as u32 / 2 {
            assert!(plan.record(1, &[2 * i, 2 * i + 1], None));
        }
        assert_eq!(plan.groups.len(), MAX_BATCHES / 2);
        assert!(plan.record(1, &[2, 5, 8], None));
        let mut bytes = plan.encode().unwrap();
        assert!(bytes.len() as u64 <= MAX_BYTES);
        let decoded = Plan::decode(&bytes).unwrap();
        assert_eq!(decoded, plan);
        let hints = DemandGroups::from_plan(&decoded, MAX_BATCHES);
        assert_eq!(hints.find(2).unwrap().count, 3);
        assert!(hints.find(2) == hints.find(5));
        for gone in [0, 3, 4, 9, MAX_BATCHES as u32] {
            assert!(hints.find(gone).is_none());
        }
        bytes[8] ^= 1;
        assert!(Plan::decode(&bytes).is_none());

        let invalid = |groups: &[Vec<u32>]| Plan {
            launch: 1,
            groups: groups
                .iter()
                .map(|batches| Group {
                    batches: batches.clone(),
                    settled: false,
                    unit: None,
                })
                .collect(),
        };
        for groups in [vec![vec![1; MAX_GROUP + 1]], vec![vec![]]] {
            assert!(Plan::decode(&invalid(&groups).encode().unwrap()).is_none());
        }
        let overlapping = invalid(&[vec![1, 2], vec![2, 3]]);
        assert!(DemandGroups::from_plan(&overlapping, 4).find(1).is_none());

        // The largest plan, all single batches with wide IDs, still fits.
        let mut wide = Plan::default();
        for i in 0..MAX_BATCHES as u32 + 9 {
            wide.record(u32::MAX, &[u32::MAX - i], None);
        }
        assert_eq!(wide.groups.len(), MAX_BATCHES);
        assert!(wide.encode().unwrap().len() as u64 <= MAX_BYTES);
    }

    #[test]
    fn siblings_take_hints_that_cover_most_of_their_own() {
        use crate::lookups::compact_ic::{HarvestedKind, HarvestedOwn, IcSiteKind};
        use crate::tier0::read_feedback::Hint;
        let observed = |sites: std::ops::Range<u16>, shape1: i32, slot1: i32, address: i32| Observations {
            harvested: Arc::new([(3, sites.map(|at| ((IcSiteKind::Read, b"a\0".to_vec(), at),
                HarvestedOwn { kind: HarvestedKind::OwnData, shape1, slot1, shape2: None, key_offset: 8 })).collect())].into()),
            reads: [(3, vec![(address, Hint::Own), (address + 8, Hint::Missing)])].into(),
            params: Default::default(),
        };
        let plans = BatchPlans::default();
        let first = plans.observations("unit".into(), observed(0..16, 40, 2, 100));
        let same = |other: &Arc<Observations>| Arc::ptr_eq(&first, other);
        // Other shapes, another address of a name, and fewer or a few more sites.
        assert!(same(&plans.observations("unit".into(), observed(0..16, 90, 2, 500))));
        assert!(same(&plans.observations("unit".into(), observed(0..5, 90, 2, 500))));
        assert!(same(&plans.observations("unit".into(), observed(0..18, 90, 2, 500))));
        assert!(!same(&plans.observations("other".into(), observed(0..16, 40, 2, 100))));
        // Another slot is another place, so nothing here would work for it.
        assert!(!first.cover(&observed(0..16, 40, 3, 100)));
        // Better hints replace the first ones for everyone after.
        let better = plans.observations("unit".into(), observed(0..40, 90, 2, 500));
        assert!(!same(&better));
        assert!(Arc::ptr_eq(&better, &plans.observations("unit".into(), observed(0..16, 40, 2, 100))));
        // A function that has observed something its sibling has not.
        let mut more = observed(0..16, 40, 2, 100);
        more.reads.insert(4, vec![(100, Hint::Accessor)]);
        assert!(!better.cover(&more) && more.cover(&observed(0..16, 40, 2, 100)));
        for unit in 0..2 * MAX_OBSERVED { plans.observations(unit.to_string(), Observations::default()); }
        assert!(plans.observations.lock().unwrap().len() <= MAX_OBSERVED);
    }

    #[test]
    fn stores_share_the_first_claim_of_each_batch() {
        let live = LiveGroups::new(DemandGroups::from_plan(&Plan {
            launch: 1,
            groups: vec![Group { batches: vec![1, 2], settled: true, unit: None }],
        }, 64));
        let stored = live.current().find(1).unwrap();
        live.claim(&[7, 5, 2]);
        assert_eq!(live.version(), 1);
        let first = live.current().find(5).unwrap();
        assert_eq!(live.current().members(first), [5, 7], "2 keeps its stored group");
        assert!(live.current().find(1) == Some(stored) && live.current().find(2) == Some(stored));
        // Another Store dispatched part of it, or all of it with one more.
        live.claim(&[5]);
        live.claim(&[7, 5]);
        assert_eq!(live.version(), 1, "nothing new");
        live.claim(&[5, 7, 9]);
        assert_eq!(live.version(), 2);
        let rest = live.current().find(9).unwrap();
        assert!(rest != first && rest.count == 1 && !rest.named);
        assert!(live.current().find(5) == Some(first), "a hint already taken stays valid");
        // Full: later batches stay ungrouped.
        for b in 0..2 * MAX_BATCHES as u32 { live.claim(&[100 + b]); }
        assert_eq!(live.current().0.len(), MAX_BATCHES);
        assert!(live.current().find(99 + 2 * MAX_BATCHES as u32).is_none());
    }

    #[test]
    fn a_later_launch_plans_the_units_that_have_code() {
        let mut plan = Plan::default();
        for i in 0..20 {
            assert!(plan.record(1, &[i], None));
        }
        assert!(plan.record(1, &[40], None));
        assert_eq!(DemandGroups::from_plan(&plan, 64).find(0).unwrap().count, 1);
        assert!(plan.record(1, &[20, 21], None));
        assert!(!plan.record(1, &[21], None), "part of a recorded unit");
        assert_eq!(
            DemandGroups::from_plan(&plan, 64).find(21).unwrap().count,
            2
        );

        let compiled = sets(&plan);
        for _ in 0..2 {
            plan.settle();
            assert_eq!(sets(&plan), compiled);
        }
    }

    #[test]
    fn planned_module_groups_split_and_never_grow() {
        let mut plan = Plan::default();
        plan.record(1, &[0, 1, 2, 3, 4, 5], None);
        // The next launch loads the same unit: nothing to rewrite.
        assert!(!plan.record(2, &[5, 4, 3, 2, 1, 0], None));
        // Two members did not become hot in time.
        assert!(plan.record(2, &[0, 1, 2, 3], None));
        assert_eq!(sets(&plan), [vec![0, 1, 2, 3], vec![4, 5]]);
        // New functions keep their own units.
        plan.record(2, &[8], None);
        plan.record(2, &[9], None);
        plan.settle();
        let mut groups = sets(&plan);
        groups.sort();
        assert_eq!(groups, [vec![0, 1, 2, 3], vec![4, 5], vec![8], vec![9]]);
        for launch in 3..6 {
            for group in &groups {
                assert!(!plan.record(launch, group, None), "converged");
            }
        }
    }

    #[test]
    fn a_group_names_only_code_for_all_of_it() {
        let unit = |plan: &Plan, batches: &[u32]| {
            plan.groups
                .iter()
                .find(|g| g.batches == batches)
                .map(|g| g.unit)
        };
        let mut plan = Plan::default();
        assert!(plan.record(1, &[0, 1, 2], Some([7; 32])));
        assert!(!plan.record(1, &[2, 1, 0], Some([7; 32])));
        assert!(plan.record(1, &[2, 1, 0], Some([8; 32])), "newer code");
        assert!(
            !plan.record(1, &[1], Some([9; 32])),
            "part of a recorded unit"
        );
        // Code with resume points has no name, now or in a later launch.
        assert!(!plan.record(1, &[0, 1, 2], None));
        assert!(!plan.record(2, &[0, 1, 2], None));
        assert_eq!(unit(&plan, &[0, 1, 2]), Some(Some([8; 32])));
        assert_eq!(Plan::decode(&plan.encode().unwrap()).unwrap(), plan);
        assert!(DemandGroups::from_plan(&plan, 8).find(1).unwrap().named);
        assert!(plan.record(2, &[1], None));
        assert_eq!(
            unit(&plan, &[0, 2]),
            Some(None),
            "a split leaves no code for the rest"
        );
        let hints = DemandGroups::from_plan(&plan, 8);
        let rest = hints.find(2).unwrap();
        assert!(!rest.named);
        assert_eq!(hints.members(rest), [0, 2]);

        // The largest plan with names still fits, and hints stay compact.
        let mut wide = Plan::default();
        for i in 0..MAX_BATCHES as u32 / 2 {
            let pair = [u32::MAX - 2 * i, u32::MAX - 2 * i - 1];
            wide.record(u32::MAX, &pair, Some([255; 32]));
        }
        assert_eq!(wide.groups.len(), MAX_BATCHES / 2);
        assert!(wide.encode().unwrap().len() as u64 <= MAX_BYTES);
        assert_eq!(std::mem::size_of::<(u32, DemandGroup)>(), 8);
    }
}
