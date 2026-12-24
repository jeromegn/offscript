//! Node listeners coalesce hot module functions as worker slots open. That
//! timing varies across processes. Remember compact hints about prior groups,
//! independent of the exact probes that determine whether code is reusable.
use super::{FileStore, Identity, checked, verified};
use std::sync::Mutex;

const MAGIC: &[u8; 8] = b"fstierG1";
const MAX_BATCHES: usize = 1024;
const MAX_GROUP: usize = 32;
const MAX_BYTES: u64 = 8192;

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

    fn from_groups(groups: &[Vec<u32>], batches: usize) -> Self {
        let mut members = Vec::new();
        for (i, group) in groups.iter().enumerate() {
            if group.iter().any(|&b| b as usize >= batches) {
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

fn decode(bytes: &[u8]) -> Option<Vec<Vec<u32>>> {
    let groups: Vec<Vec<u32>> = postcard::from_bytes(verified(bytes)?.strip_prefix(MAGIC)?).ok()?;
    let mut room = MAX_BATCHES;
    for group in &groups {
        if !(2..=MAX_GROUP).contains(&group.len()) {
            return None;
        }
        room = room.checked_sub(group.len())?;
    }
    Some(groups)
}

fn encode(groups: &[Vec<u32>]) -> Option<Vec<u8>> {
    let mut bytes = MAGIC.to_vec();
    bytes.extend(postcard::to_allocvec(groups).ok()?);
    Some(checked(bytes))
}

fn record(groups: &mut Vec<Vec<u32>>, batches: &[u32]) {
    // Keep disjoint groups, newest first. A changed workload supersedes
    // an overlapping group instead of accumulating alternate partitions.
    let mut room = MAX_BATCHES - batches.len();
    groups.retain(|g| {
        if g.len() > room || g.iter().any(|b| batches.contains(b)) {
            return false;
        }
        room -= g.len();
        true
    });
    groups.insert(0, batches.to_vec());
}

impl Identity {
    fn group_name(&self) -> String {
        format!("{}.tiergroups", self.stem)
    }

    pub(crate) fn demand_groups(&self, batches: usize) -> DemandGroups {
        self.files
            .as_ref()
            .and_then(|files| files.read(&self.group_name(), MAX_BYTES))
            .and_then(|bytes| decode(&bytes))
            .map(|groups| DemandGroups::from_groups(&groups, batches))
            .unwrap_or_default()
    }

    pub(super) fn remember_group(
        &self,
        files: &FileStore,
        batches: &[u32],
        publish: impl FnOnce(&str, &[u8]),
    ) {
        if !(2..=MAX_GROUP).contains(&batches.len()) {
            return;
        }
        // Serialize updates to one namespace across compiler workers. Other
        // processes can race the atomic publication, losing a hint at worst.
        static WRITERS: [Mutex<()>; 16] = [const { Mutex::new(()) }; 16];
        let name = self.group_name();
        let Ok(_writer) = WRITERS[self.source.0 as usize % WRITERS.len()].lock() else {
            return;
        };
        let mut groups = files
            .read(&name, MAX_BYTES)
            .and_then(|bytes| decode(&bytes))
            .unwrap_or_default();
        // Recompilation after a feedback change can visit the same set
        // in a different order. Avoid rewriting an unchanged partition.
        if groups
            .iter()
            .any(|g| g.len() == batches.len() && g.iter().all(|batch| batches.contains(batch)))
        {
            return;
        }
        record(&mut groups, batches);
        if let Some(bytes) = encode(&groups) {
            publish(&name, &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_demand_groups_are_disjoint_bounded_and_checked() {
        let mut groups = Vec::new();
        for i in 0..=MAX_BATCHES as u32 / 2 {
            record(&mut groups, &[2 * i, 2 * i + 1]);
        }
        assert_eq!(groups.len(), MAX_BATCHES / 2);
        record(&mut groups, &[2, 5, 8]);
        let mut bytes = encode(&groups).unwrap();
        assert!(bytes.len() as u64 <= MAX_BYTES);
        let plan = DemandGroups::from_groups(&decode(&bytes).unwrap(), MAX_BATCHES);
        assert_eq!(plan.find(2).unwrap().count, 3);
        assert!(plan.find(2) == plan.find(5));
        for gone in [0, 3, 4, 9, MAX_BATCHES as u32] {
            assert!(plan.find(gone).is_none());
        }
        bytes[8] ^= 1;
        assert!(decode(&bytes).is_none());
        assert!(decode(&encode(&[vec![1; MAX_GROUP + 1]]).unwrap()).is_none());
        assert!(
            DemandGroups::from_groups(&[vec![1, 2], vec![2, 3]], 4)
                .find(1)
                .is_none()
        );
    }
}
