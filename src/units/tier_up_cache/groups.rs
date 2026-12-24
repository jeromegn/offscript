//! Node listeners coalesce hot module functions as worker slots open. That
//! timing varies across processes, and during warm-up it splits a busy module
//! into many units of one or two functions, each with its own mapping, helper
//! copies and instance. Remember which batches compiled together, and in what
//! order: the next launch joins neighboring small units into fewer full ones.
//!
//! These are only hints. They never queue a function that is not already hot,
//! and are independent of the exact probes that decide whether code is
//! reusable. A joined group has no stored code until its first compile.
use super::{FileStore, Identity, checked, verified};
use std::sync::{Mutex, OnceLock};

const MAGIC: &[u8; 8] = b"fstierG2";
const MAX_BATCHES: usize = 1024;
const MAX_GROUP: usize = 32;
/// Encoded plan: at most 1024 groups of about 5 bytes and as many varint IDs.
const MAX_BYTES: u64 = 16 << 10;
/// Units joined for a later launch. Smaller than a full compile window: stored
/// code matches only if every member's feedback does, and members wait for
/// each other.
const JOINED_BATCHES: usize = 16;
/// Stay inside the source budget at which the queue closes a batch.
const JOINED_BYTES: u32 = 32 << 10;
/// Functions this large need extra heat, so nothing should wait for them.
const LARGE_BYTES: u32 = 12 << 10;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DemandGroup {
    index: u16,
    pub(crate) count: u16,
}

/// Sorted, immutable and at most 8 KiB per participating namespace.
/// The request thread only probes this on a new hot batch.
#[derive(Default)]
pub(crate) struct DemandGroups(Box<[(u32, DemandGroup)]>);

impl DemandGroups {
    pub(crate) fn find(&self, batch: u32) -> Option<DemandGroup> {
        let at = self.0.binary_search_by_key(&batch, |&(b, _)| b).ok()?;
        Some(self.0[at].1)
    }

    fn from_plan(plan: &Plan, batches: usize) -> Self {
        let mut members = Vec::new();
        for (i, group) in plan.groups.iter().enumerate() {
            let group = &group.batches;
            // A batch alone has nothing to wait for.
            if group.len() < 2 || group.iter().any(|&b| b as usize >= batches) {
                continue;
            }
            let hint = DemandGroup {
                index: i as u16,
                count: group.len() as u16,
            };
            members.extend(group.iter().map(|&b| (b, hint)));
        }
        members.sort_unstable_by_key(|&(b, _)| b);
        if members.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Self::default();
        }
        Self(members.into_boxed_slice())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Group {
    batches: Vec<u32>,
    /// Source bytes, or `JOINED_BYTES` for a unit that must not be joined.
    bytes: u32,
    /// Planned by an earlier launch. Such a group can split but never grows,
    /// so that repeated launches converge on units with stored code.
    settled: bool,
}

/// Disjoint groups, newest first.
#[derive(Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Plan {
    /// The process that recorded the unsettled groups. Its own workers use
    /// the units as compiled, whose code they share; only others join them.
    launch: u32,
    groups: Vec<Group>,
}

impl Plan {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let plan: Self = postcard::from_bytes(verified(bytes)?.strip_prefix(MAGIC)?).ok()?;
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

    /// Join the small units of a finished launch, in compile order: functions
    /// that became hot at about the same time should not wait long for each
    /// other the next time.
    fn settle(&mut self) {
        let mut settled = Vec::with_capacity(self.groups.len());
        let mut open: Option<Group> = None;
        for mut group in std::mem::take(&mut self.groups).into_iter().rev() {
            let joinable = !group.settled
                && group.batches.len() < JOINED_BATCHES
                && group.bytes < JOINED_BYTES;
            group.settled = true;
            if !joinable {
                settled.push(group);
                continue;
            }
            let fits = open.as_ref().is_some_and(|open| {
                open.batches.len() + group.batches.len() <= JOINED_BATCHES
                    && open.bytes + group.bytes < JOINED_BYTES
            });
            if fits && let Some(open) = &mut open {
                open.batches.extend(group.batches);
                open.bytes += group.bytes;
            } else {
                settled.extend(open.replace(group));
            }
        }
        settled.extend(open);
        settled.reverse();
        self.groups = settled;
    }

    /// Record one compiled unit. Returns whether the plan changed.
    fn record(&mut self, launch: u32, batches: &[u32], bytes: u32) -> bool {
        if self.launch != launch {
            self.settle();
            self.launch = launch;
        }
        // Recompilation after a feedback change can visit the same set in a
        // different order, and another worker can compile part of a unit this
        // launch already recorded. Neither improves the partition.
        if self.groups.iter().any(|g| {
            (!g.settled || g.batches.len() == batches.len())
                && batches.iter().all(|batch| g.batches.contains(batch))
        }) {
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
                bytes,
                settled: split,
            },
        );
        true
    }
}

/// Tells this process's records from an earlier one's. A collision only
/// postpones joining units until another launch.
fn launch() -> u32 {
    use std::hash::{BuildHasher, Hasher};
    static LAUNCH: OnceLock<u32> = OnceLock::new();
    *LAUNCH.get_or_init(|| {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish() as u32
    })
}

/// The source bytes of a unit, capped at `JOINED_BYTES`, which also stands
/// for a unit with a large function.
fn joined_bytes(program: &crate::lazy::Program, batches: &[u32]) -> u32 {
    let mut total = 0u32;
    for &batch in batches {
        let Some(ids) = program.batch(batch as usize) else {
            return JOINED_BYTES;
        };
        let bytes = ids
            .iter()
            .filter_map(|id| program.function_span(id as usize))
            .fold(0u32, |sum, (start, end)| {
                sum.saturating_add(end.saturating_sub(start))
            });
        if bytes >= LARGE_BYTES {
            return JOINED_BYTES;
        }
        total = total.saturating_add(bytes);
    }
    total.min(JOINED_BYTES)
}

impl Identity {
    fn group_name(&self) -> String {
        format!("{}.tiergroups", self.stem)
    }

    fn read_plan(&self, files: &FileStore) -> Option<Plan> {
        Plan::decode(&files.read(&self.group_name(), MAX_BYTES)?)
    }

    pub(crate) fn demand_groups(&self, batches: usize) -> DemandGroups {
        let Some(mut plan) = self.files.as_ref().and_then(|files| self.read_plan(files)) else {
            return DemandGroups::default();
        };
        if plan.launch != launch() {
            plan.settle();
        }
        DemandGroups::from_plan(&plan, batches)
    }

    pub(super) fn remember_group(
        &self,
        files: &FileStore,
        batches: &[u32],
        publish: impl FnOnce(&str, &[u8]),
    ) {
        if !(1..=MAX_GROUP).contains(&batches.len()) {
            return;
        }
        let Some(program) = &self.program else { return };
        let bytes = joined_bytes(program, batches);
        // Serialize updates to one namespace across compiler workers. Other
        // processes can race the atomic publication, losing a hint at worst.
        static WRITERS: [Mutex<()>; 16] = [const { Mutex::new(()) }; 16];
        let Ok(_writer) = WRITERS[self.source.0 as usize % WRITERS.len()].lock() else {
            return;
        };
        let mut plan = self.read_plan(files).unwrap_or_default();
        if plan.record(launch(), batches, bytes)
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
            assert!(plan.record(1, &[2 * i, 2 * i + 1], 100));
        }
        assert_eq!(plan.groups.len(), MAX_BATCHES / 2);
        assert!(plan.record(1, &[2, 5, 8], 100));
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
                    bytes: 1,
                    settled: false,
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
            wide.record(u32::MAX, &[u32::MAX - i], JOINED_BYTES);
        }
        assert_eq!(wide.groups.len(), MAX_BATCHES);
        assert!(wide.encode().unwrap().len() as u64 <= MAX_BYTES);
    }

    #[test]
    fn small_module_units_join_only_for_a_later_launch() {
        let mut plan = Plan::default();
        for i in 0..20 {
            assert!(plan.record(1, &[i], 100));
        }
        assert!(plan.record(1, &[40], JOINED_BYTES));
        // This launch's other workers keep the units that have code.
        assert!(DemandGroups::from_plan(&plan, 64).find(0).is_none());
        assert!(plan.record(1, &[20, 21], 100));
        assert!(!plan.record(1, &[21], 100), "part of a recorded unit");
        assert_eq!(
            DemandGroups::from_plan(&plan, 64).find(21).unwrap().count,
            2
        );

        plan.settle();
        let joined: Vec<Vec<u32>> = vec![(16..22).collect(), vec![40], (0..16).collect()];
        assert_eq!(sets(&plan), joined, "compile order; a large function alone");
        let once = sets(&plan);
        plan.settle();
        assert_eq!(sets(&plan), once);

        let mut heavy = Plan::default();
        for i in 0..4 {
            heavy.record(1, &[i], JOINED_BYTES / 2 - 1);
        }
        heavy.settle();
        assert_eq!(sets(&heavy), [vec![2, 3], vec![0, 1]]);
    }

    #[test]
    fn planned_module_groups_split_and_never_grow() {
        let mut plan = Plan::default();
        for i in 0..6 {
            plan.record(1, &[i], 100);
        }
        // The next launch compiles the joined unit: nothing to rewrite.
        assert!(!plan.record(2, &[5, 4, 3, 2, 1, 0], 600));
        // Two members did not become hot in time.
        assert!(plan.record(2, &[0, 1, 2, 3], 400));
        assert_eq!(sets(&plan), [vec![0, 1, 2, 3], vec![4, 5]]);
        // New functions join each other, not units that have stored code.
        plan.record(2, &[8], 100);
        plan.record(2, &[9], 100);
        plan.settle();
        let mut groups = sets(&plan);
        groups.sort();
        assert_eq!(groups, [vec![0, 1, 2, 3], vec![4, 5], vec![8, 9]]);
        for launch in 3..6 {
            for group in &groups {
                assert!(!plan.record(launch, group, 100), "converged");
            }
        }
    }
}
