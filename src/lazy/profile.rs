//! Source-bound promotion hints. These affect selection only, never bindings.
use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Serializable hints for the next visit's initial unit. Indexes refer to the
/// original ordered script slice; changing/reordering a script ignores its
/// hints. Byte ranges include nested bodies and use exact UTF-8 source offsets.
/// Hosts own persistence, origin partitioning and size/entry/age limits.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EagerProfile {
    scripts: BTreeMap<usize, Script>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Script {
    source: [u8; 32],
    ranges: BTreeMap<u32, u32>,
}

impl EagerProfile {
    pub(crate) fn at_script(&self, from: usize, to: usize) -> Self {
        Self { scripts: self.scripts.get(&from).map(|script| BTreeMap::from([(to, script.clone())])).unwrap_or_default() }
    }
    pub fn is_empty(&self) -> bool { self.scripts.is_empty() }

    /// Union visits from the same source. A different source at an index
    /// replaces that index's old hints rather than retaining obsolete versions.
    pub fn merge(&mut self, other: &Self) {
        for (&index, script) in &other.scripts {
            match self.scripts.entry(index) {
                std::collections::btree_map::Entry::Vacant(entry) => { entry.insert(script.clone()); }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if entry.get().source != script.source { *entry.get_mut() = script.clone(); }
                    else {
                        for (&start, &end) in &script.ranges { insert_range(&mut entry.get_mut().ranges, start, end); }
                    }
                }
            }
        }
    }

    pub(super) fn record(&mut self, index: usize, source: &str, start: u32, end: u32) {
        let script = self.scripts.entry(index).or_insert_with(|| Script {
            source: Sha256::digest(source.as_bytes()).into(), ranges: BTreeMap::new(),
        });
        insert_range(&mut script.ranges, start, end);
    }

    pub(super) fn ranges(&self, index: usize, source: &str) -> Option<&BTreeMap<u32, u32>> {
        let script = self.scripts.get(&index)?;
        let digest: [u8; 32] = Sha256::digest(source.as_bytes()).into();
        (digest == script.source).then_some(&script.ranges)
    }

    pub(crate) fn hash(&self, digest: &mut Sha256) {
        if self.is_empty() { return; }
        digest.update(b" indexed-eager-profile-v1\0");
        digest.update((self.scripts.len() as u64).to_le_bytes());
        for (&index, script) in &self.scripts {
            digest.update((index as u64).to_le_bytes());
            digest.update(script.source);
            digest.update((script.ranges.len() as u64).to_le_bytes());
            for (&start, &end) in &script.ranges {
                digest.update(start.to_le_bytes());
                digest.update(end.to_le_bytes());
            }
        }
    }
}

fn insert_range(ranges: &mut BTreeMap<u32, u32>, mut start: u32, mut end: u32) {
    if start >= end { return; }
    if let Some((&left, &right)) = ranges.range(..=start).next_back() {
        if right >= end { return; }
        if right >= start { start = left; end = end.max(right); ranges.remove(&left); }
    }
    while let Some((&left, &right)) = ranges.range(start..=end).next() {
        end = end.max(right);
        ranges.remove(&left);
    }
    ranges.insert(start, end);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_merge_nested_overlaps_and_replace_changed_sources() {
        let mut ranges = BTreeMap::new();
        for (start, end) in [(10, 20), (30, 40), (15, 35), (12, 18), (40, 50), (1, 2), (9, 9), (40, 30)] {
            insert_range(&mut ranges, start, end);
        }
        assert_eq!(ranges, BTreeMap::from([(1, 2), (10, 50)]));
        let mut first = EagerProfile::default();
        first.record(1, "source v1", 1, 2);
        let mut later = EagerProfile::default();
        later.record(1, "source v1", 3, 4);
        first.merge(&later);
        assert_eq!(first.ranges(1, "source v1").unwrap().len(), 2);
        later = EagerProfile::default();
        later.record(1, "source v2", 5, 6);
        first.merge(&later);
        assert!(first.ranges(1, "source v1").is_none());
        assert!(first.ranges(0, "source v2").is_none());
        assert_eq!(first.ranges(1, "source v2").unwrap(), &BTreeMap::from([(5, 6)]));
    }
}
