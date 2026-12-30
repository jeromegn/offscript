//! Which functions the workers of one server compile together, and what those
//! functions were seen to call.
//!
//! Each Store warms up on its own requests, so when a module's hot functions
//! are compiled one has a few that another has not. Large units cut from either
//! set would all differ, and every worker would compile the whole module for
//! itself, a second or more for each large chunk, on the processors that serve.
//! Instead the first Store to compile a function decides which others go with
//! it. `groups` does the same for small units, for which a Store can wait until
//! exactly the same functions are hot.
//!
//! Only hints, like a stored plan. A function that this Store has not promoted
//! yet is compiled with the rest, like any cold member of a batch. Call sites
//! guard their targets, and a target without native code is called the slow way
//! until late binding finds it.
use crate::call_feedback::{CrossModuleTarget, Snapshot, xm_slot};
use std::sync::{Arc, Mutex};

/// A module in every Store that has loaded it under the same IDs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Namespace {
    pub source: (u64, u32),
    pub base: u32,
    /// Consolidated units, or the first units of hot functions.
    pub consolidated: bool,
}

/// Chunks remembered per server. Each keeps some 2 KiB of IDs and up to about
/// 30 KiB of call sites.
const MAX_CHUNKS: usize = 256;

#[derive(Default)]
pub(crate) struct SharedChunks(Mutex<Vec<Chunk>>);

struct Chunk {
    namespace: Namespace,
    /// Sorted. A batch is in at most one consolidated chunk of its namespace.
    batches: Vec<u32>,
    calls: Option<Arc<Calls>>,
}

/// The call sites that a chunk was compiled for.
#[derive(Clone, Default)]
pub(crate) struct Calls {
    pub sites: Snapshot,
    /// What the cross-module slots in `sites` refer to.
    pub targets: Vec<CrossModuleTarget>,
    /// Callees whose sites are there only to inline through them.
    pub clones: Vec<u32>,
}

impl SharedChunks {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Chunk>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Cut the sorted `own` batches into chunks: first those of other Stores
    /// that `own` covers at least 7/8 of, then what `cut` makes of the rest.
    /// Leaves out a rest of less than an eighth of `own`, which stays in the
    /// units that hold it now. Only takes chunks whose batches all pass `fits`.
    pub(crate) fn plan(
        &self, namespace: Namespace, own: &[u32], fits: impl Fn(u32) -> bool,
        cut: impl FnOnce(&[u32]) -> Vec<Vec<u32>>,
    ) -> Vec<Vec<u32>> {
        let mut known = self.lock();
        let mut rest = own.to_vec();
        let mut chunks = Vec::new();
        for chunk in known.iter().filter(|chunk| chunk.namespace == namespace) {
            let shared = chunk.batches.iter().filter(|batch| own.binary_search(batch).is_ok()).count();
            if shared < 2 || shared * 8 < chunk.batches.len() * 7 || !chunk.batches.iter().all(|&batch| fits(batch)) { continue; }
            rest.retain(|batch| chunk.batches.binary_search(batch).is_err());
            chunks.push(chunk.batches.clone());
        }
        if rest.is_empty() || !chunks.is_empty() && rest.len() * 8 < own.len() { return chunks; }
        let fresh = cut(&rest);
        for batches in &fresh {
            // Chunks that a later one overlaps no longer describe anyone's
            // units. Forget them, or the oldest.
            known.retain(|chunk| chunk.namespace != namespace
                || chunk.batches.iter().all(|batch| batches.binary_search(batch).is_err()));
            if known.len() == MAX_CHUNKS { known.remove(0); }
            known.push(Chunk { namespace, batches: batches.clone(), calls: None });
        }
        chunks.extend(fresh);
        chunks
    }

    /// The functions of a sibling's first unit to compile instead of the sorted
    /// `own`, which has most of them and little else that is hot. The others
    /// must all pass `fits`. Without such a unit, later siblings find `own`.
    pub(crate) fn join(&self, namespace: Namespace, own: &[u32], fits: impl Fn(u32) -> bool) -> Option<Vec<u32>> {
        let mut known = self.lock();
        let has = |batch: &&u32| own.binary_search(batch).is_ok();
        let best = known.iter().filter(|chunk| chunk.namespace == namespace)
            .map(|chunk| (chunk.batches.iter().filter(has).count(), chunk))
            .filter(|(shared, chunk)| shared * 8 >= chunk.batches.len() * 7 && shared * 2 >= own.len()
                && chunk.batches.iter().all(|batch| has(&batch) || fits(*batch)))
            .max_by_key(|(shared, _)| *shared);
        if let Some((_, chunk)) = best { return Some(chunk.batches.clone()); }
        if known.len() == MAX_CHUNKS { known.remove(0); }
        known.push(Chunk { namespace, batches: own.to_vec(), calls: None });
        None
    }

    /// The calls to compile the chunk with these `batches` for: a sibling's if
    /// they hold most of `own`, or else `own`, which later siblings then find.
    pub(crate) fn calls(&self, namespace: Namespace, batches: &[u32], own: Calls) -> Arc<Calls> {
        let mut known = self.lock();
        let chunk = known.iter_mut().find(|chunk| chunk.namespace == namespace && chunk.batches == batches);
        if let Some(sibling) = chunk.as_ref().and_then(|chunk| chunk.calls.as_ref())
            && sibling.cover(&own)
        {
            return sibling.clone();
        }
        let own = Arc::new(own);
        if let Some(chunk) = chunk { chunk.calls = Some(own.clone()); }
        own
    }
}

impl Calls {
    /// Whether at least 7 in 8 of the call sites in `other` are here.
    fn cover(&self, other: &Self) -> bool {
        let target = |calls: &Self, target: u32| match xm_slot(target) {
            Some(slot) => Err(calls.targets.get(slot).copied()),
            None => Ok(target),
        };
        let (mut same, mut all) = (0, 0);
        for (id, sites) in &other.sites {
            let here = self.sites.get(id).map_or(&[][..], |sites| sites);
            all += sites.len();
            same += sites.iter().filter(|site| here.iter().any(|h| {
                h.offset == site.offset && h.construct == site.construct && target(self, h.target) == target(other, site.target)
            })).count();
        }
        same * 8 >= all * 7
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Namespace = Namespace { source: (7, 1), base: 100, consolidated: true };

    fn halves(batches: &[u32]) -> Vec<Vec<u32>> {
        batches.chunks(batches.len().div_ceil(2)).map(<[u32]>::to_vec).collect()
    }

    fn even(n: u32) -> Vec<u32> { (0..n).map(|batch| batch * 2).collect() }

    #[test]
    fn stores_with_slightly_different_functions_cut_the_same_chunks() {
        let chunks = SharedChunks::default();
        let own = even(64);
        let first = chunks.plan(HERE, &own, |_| true, halves);
        assert_eq!(first, halves(&own));
        // Another Store lacks some of them and has two more.
        let mut other: Vec<_> = own.iter().copied().filter(|batch| ![6, 40, 90].contains(batch)).chain([1, 77]).collect();
        other.sort_unstable();
        assert_eq!(chunks.plan(HERE, &other, |_| true, |_| panic!("nothing to cut")), first);
        // One that cannot run a function of the first chunk cuts its own.
        let mixed = chunks.plan(HERE, &own, |batch| batch != 6, halves);
        assert_eq!(mixed[0], first[1]);
        assert_eq!(mixed[1..], halves(&first[0]));
        // Neither another module nor the same one elsewhere takes part.
        for namespace in [Namespace { source: (8, 1), ..HERE }, Namespace { base: 101, ..HERE }, Namespace { consolidated: false, ..HERE }] {
            assert_eq!(chunks.plan(namespace, &other, |_| true, |rest| vec![rest.to_vec()]), [other.clone()]);
        }
    }

    #[test]
    fn a_store_with_other_work_cuts_that_itself() {
        let chunks = SharedChunks::default();
        let own = even(64);
        let first = chunks.plan(HERE, &own, |_| true, halves);
        // Half of the first chunk is not enough to take all of it.
        let part: Vec<_> = own[16..].to_vec();
        let second = chunks.plan(HERE, &part, |_| true, |rest| vec![rest.to_vec()]);
        assert_eq!(second, [first[1].clone(), own[16..32].to_vec()]);
        // The first chunk is gone, since part of it is in a newer one.
        assert_eq!(chunks.plan(HERE, &own[..32], |_| true, |rest| vec![rest.to_vec()]), [own[16..32].to_vec(), own[..16].to_vec()]);
    }

    #[test]
    fn a_first_unit_follows_a_similar_one() {
        let chunks = SharedChunks::default();
        let demand = Namespace { consolidated: false, ..HERE };
        let first = even(16);
        assert_eq!(chunks.join(demand, &first, |_| panic!("nothing to add")), None);
        // Two of the sixteen are not hot in this Store, and it has another one.
        let mut other = first[2..].to_vec();
        other.push(99);
        assert_eq!(chunks.join(demand, &other, |batch| batch < 4), Some(first.clone()));
        assert_eq!(chunks.join(HERE, &other, |_| true), None, "a consolidated unit of its own");
        // Not if one of them cannot be compiled here, or if too much differs.
        assert_eq!(chunks.join(demand, &other, |batch| batch != 0), None);
        assert_eq!(chunks.join(demand, &first[2..], |batch| batch != 0), Some(other.clone()));
        let large: Vec<_> = first.iter().copied().chain(100..120).collect();
        assert_eq!(chunks.join(demand, &large, |_| true), None);
    }

    #[test]
    fn remembers_a_bounded_number_of_chunks() {
        let chunks = SharedChunks::default();
        for base in 0..2 * MAX_CHUNKS as u32 {
            chunks.plan(Namespace { base, ..HERE }, &[1, 2], |_| true, |rest| vec![rest.to_vec()]);
        }
        assert_eq!(chunks.lock().len(), MAX_CHUNKS);
    }

    #[test]
    fn calls_are_shared_when_most_sites_agree() {
        use crate::call_feedback::Site;
        let site = |offset, target| Site { offset, target, construct: false };
        let chunks = SharedChunks::default();
        let batches = chunks.plan(HERE, &[1, 2], |_| true, |rest| vec![rest.to_vec()]).remove(0);
        let calls = |sites: Vec<Site>| Calls { sites: [(1, sites)].into(), ..Default::default() };
        let first = chunks.calls(HERE, &batches, calls((0..8).map(|n| site(n, n)).collect()));
        let mut near: Vec<_> = (0..8).map(|n| site(n, n)).collect();
        near[3].target = 9;
        assert!(Arc::ptr_eq(&first, &chunks.calls(HERE, &batches, calls(near.clone()))));
        near[4].target = 9;
        let second = chunks.calls(HERE, &batches, calls(near));
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(second.sites[&1][4].target, 9);
    }
}
