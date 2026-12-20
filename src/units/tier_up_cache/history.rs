//! Process-local compiled batches. The embedder controls sharing by cloning
//! the handle, for example once per browser profile. No instance or Store
//! handle is retained, including when the originating visit is gone.
use super::Entry;
use crate::dynamic::ScriptUnit;
use crate::call_feedback::script::{self, Observations, ScriptTable as CallTable};
use crate::param_feedback::{ParamKind, ScriptTable};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use wasmtime::{Engine, Module};

const BYTES: usize = 32 << 20;
const BATCHES: usize = 1024;
const FEEDBACK_BYTES: usize = crate::param_feedback::MAX_FEEDBACK_BYTES;
const FEEDBACK_SCRIPTS: usize = 64;

#[derive(Clone, Default)]
pub struct TierUpHistory(Arc<Mutex<History>>);

#[derive(Default)]
struct History {
    batches: VecDeque<Batch>,
    bytes: usize,
    feedback: VecDeque<ScriptFeedback>,
    feedback_bytes: usize,
    script_calls: VecDeque<ScriptCalls>,
    script_call_bytes: usize,
}

struct ScriptCalls {
    source_hash: [u8; 32],
    observations: Arc<Observations>,
}

impl ScriptCalls {
    fn bytes(&self) -> usize {
        size_of::<Self>() + size_of::<Observations>() + 2 * size_of::<usize>()
            + self.observations.allocated_bytes()
    }
}

struct ScriptFeedback {
    source_hash: [u8; 32],
    functions: ScriptTable,
    bytes: usize,
}

fn feedback_entry_bytes(functions: &ScriptTable) -> usize {
    size_of::<ScriptFeedback>() + crate::param_feedback::table_bytes(functions)
}

struct Batch {
    stem: String,
    source: (u64, u32),
    full: bool,
    param_digest: [u8; 32],
    entry: Entry,
    unit: Arc<ScriptUnit>,
    module: Module,
    bytes: usize,
}

impl TierUpHistory {
    /// Accounted link data and native images, and number of retained batches.
    pub fn usage(&self) -> (usize, usize) {
        let history = self.0.lock().unwrap();
        (history.bytes, history.batches.len())
    }

    // Negative filter only. A match always proceeds through the complete
    // SHA-256 program/layout key and the installer's canonical-name check.
    pub(crate) fn may_contain(&self, source: (u64, u32)) -> bool {
        self.0
            .lock()
            .unwrap()
            .batches
            .iter()
            .any(|b| b.source == source)
    }

    pub(super) fn index(&self, stem: &str, engine: &Engine) -> Vec<Entry> {
        self.0
            .lock()
            .unwrap()
            .batches
            .iter()
            .filter(|b| b.stem == stem && Engine::same(b.module.engine(), engine))
            .map(|b| b.entry.clone())
            .collect()
    }

    pub(super) fn load(
        &self,
        stem: &str,
        ids: &[u32],
        full: bool,
        param_digest: [u8; 32],
        engine: &Engine,
    ) -> Option<(Arc<ScriptUnit>, Module)> {
        let mut history = self.0.lock().unwrap();
        let at = history.batches.iter().rposition(|b| {
            b.stem == stem
                && b.full == full
                && b.param_digest == param_digest
                && b.entry.ids == ids
                && Engine::same(b.module.engine(), engine)
        })?;
        let batch = history.batches.remove(at).unwrap();
        let artifact = (batch.unit.clone(), batch.module.clone());
        history.batches.push_back(batch);
        Some(artifact)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert(
        &self,
        stem: &str,
        source: (u64, u32),
        entry: &Entry,
        full: bool,
        param_digest: [u8; 32],
        unit: &Arc<ScriptUnit>,
        module: &Module,
    ) {
        let image = module.image_range();
        let bytes = image.end.addr() - image.start.addr()
            + unit.wasm.capacity()
            + unit.data.capacity()
            + (unit.names.capacity() + unit.dependencies.capacity()) * size_of::<(u32, Vec<u8>)>()
            + unit
                .names
                .iter()
                .chain(&unit.dependencies)
                .map(|(_, v)| v.capacity())
                .sum::<usize>()
            + (entry.ids.len() + entry.batches.len()) * 4
            + size_of_val(entry.param_tags.as_ref())
            + stem.len()
            + size_of::<Batch>()
            + size_of::<ScriptUnit>();
        if bytes > BYTES {
            return;
        }
        let mut history = self.0.lock().unwrap();
        if let Some(at) = history.batches.iter().position(|b| {
            b.stem == stem
                && b.entry.ids == entry.ids
                && b.full == full
                && b.param_digest == param_digest
                && Engine::same(b.module.engine(), module.engine())
        }) {
            history.bytes -= history.batches.remove(at).unwrap().bytes;
        }
        while history.bytes + bytes > BYTES || history.batches.len() >= BATCHES {
            history.bytes -= history.batches.pop_front().unwrap().bytes;
        }
        history.bytes += bytes;
        history.batches.push_back(Batch {
            stem: stem.to_owned(),
            source,
            entry: entry.clone(),
            full,
            param_digest,
            unit: unit.clone(),
            module: module.clone(),
            bytes,
        });
    }

    /// Monomorphic call sites, in canonical source-position order.
    pub(crate) fn script_calls(&self, source_hash: [u8; 32]) -> CallTable {
        let history = self.0.lock().unwrap();
        history.script_calls.iter().find(|entry| entry.source_hash == source_hash)
            .map(|entry| entry.observations.iter().filter_map(|&(site, target)| {
                Some(script::Site { site, target: target? })
            }).collect())
            .unwrap_or_default()
    }

    /// Count source feedback without cloning a table or hashing the source.
    pub fn script_feedback_summary(&self, source_hash: [u8; 32]) -> crate::dynamic::ScriptFeedbackSummary {
        let history = self.0.lock().unwrap();
        let call_sites = if script::enabled() {
            history.script_calls.iter().find(|entry| entry.source_hash == source_hash)
                .map_or(0, |entry| entry.observations.iter().filter(|(_, target)| target.is_some()).count() as u32)
        } else { 0 };
        let numeric_parameters = history.feedback.iter().find(|entry| entry.source_hash == source_hash)
            .map_or(0, |entry| crate::param_feedback::numeric_hint_count(&entry.functions));
        crate::dynamic::ScriptFeedbackSummary { call_sites, numeric_parameters }
    }

    /// Borrow the tracked site set for an unlocked guest-memory capture.
    pub(crate) fn tracked_script_calls(&self, source_hash: [u8; 32]) -> Option<Arc<Observations>> {
        let history = self.0.lock().unwrap();
        history.script_calls.iter().find(|entry| entry.source_hash == source_hash)
            .map(|entry| entry.observations.clone())
    }

    pub(crate) fn merge_script_calls(&self, source_hash: [u8; 32], observations: script::Captured) {
        if observations.is_empty() { return; }
        self.record_script_calls(source_hash, |tracked| {
            observations.merge_into(tracked);
        });
    }

    /// Merge straight into the retained table. Even when it is full, the
    /// reader must see every known site's new observation.
    pub(crate) fn record_script_calls<T>(
        &self,
        source_hash: [u8; 32],
        read: impl FnOnce(&mut Observations) -> T,
    ) -> T {
        const CALL_BYTES: usize = 512 << 10;
        let mut history = self.0.lock().unwrap();
        let pos = history.script_calls.iter().position(|entry| entry.source_hash == source_hash);
        let mut entry = if let Some(at) = pos {
            let entry = history.script_calls.remove(at).unwrap();
            history.script_call_bytes -= entry.bytes();
            entry
        } else {
            ScriptCalls { source_hash, observations: Arc::new(Observations::new()) }
        };
        let snapshot = read(Arc::make_mut(&mut entry.observations));
        if !entry.observations.is_empty() {
            let bytes = entry.bytes();
            while history.script_call_bytes + bytes > CALL_BYTES || history.script_calls.len() >= FEEDBACK_SCRIPTS {
                history.script_call_bytes -= history.script_calls.pop_front().unwrap().bytes();
            }
            history.script_call_bytes += bytes;
            history.script_calls.push_back(entry);
        }
        snapshot
    }

    /// Accounted parameter-feedback bytes and script count in this history.
    pub fn feedback_usage(&self) -> (usize, usize) {
        let history = self.0.lock().unwrap();
        (history.feedback_bytes, history.feedback.len())
    }

    /// Read recorded parameter feedback for `source_hash` from this history.
    pub(crate) fn param_feedback(&self, source_hash: [u8; 32]) -> ScriptTable {
        let history = self.0.lock().unwrap();
        history
            .feedback
            .iter()
            .rev()
            .find(|entry| entry.source_hash == source_hash)
            .map(|entry| entry.functions.clone())
            .unwrap_or_default()
    }

    /// Monotonically merge observed parameter kinds for `source_hash`.
    /// Never wipes an existing entry when incoming spans exceed `FEEDBACK_BYTES`;
    /// updates to already-recorded spans always merge while new spans past the
    /// byte budget are skipped.
    pub(crate) fn record_param_feedback(
        &self,
        source_hash: [u8; 32],
        entries: impl IntoIterator<Item = ((u32, u32), Vec<ParamKind>)>,
    ) {
        let mut incoming = entries.into_iter().peekable();
        if incoming.peek().is_none() {
            return;
        }
        let mut history = self.0.lock().unwrap();
        let existing_pos = history
            .feedback
            .iter()
            .position(|entry| entry.source_hash == source_hash);
        let mut functions = existing_pos
            .map(|at| history.feedback[at].functions.clone())
            .unwrap_or_default();
        let mut cur_bytes = feedback_entry_bytes(&functions);
        for (span, params) in incoming {
            if let Some(existing) = functions.get_mut(&span) {
                let extra = params.len().saturating_sub(existing.len()) * size_of::<ParamKind>();
                if cur_bytes + extra <= FEEDBACK_BYTES && existing.len() < params.len() {
                    existing.resize(params.len(), ParamKind::default());
                    cur_bytes += extra;
                }
                for (slot, observed) in existing.iter_mut().zip(params.iter().copied()) {
                    slot.merge(observed);
                }
            } else {
                let entry_cost = 32 + params.len() * size_of::<ParamKind>();
                if cur_bytes + entry_cost <= FEEDBACK_BYTES {
                    functions.insert(span, params);
                    cur_bytes += entry_cost;
                }
            }
        }
        if functions.is_empty() {
            return;
        }
        let bytes = feedback_entry_bytes(&functions);
        if bytes > FEEDBACK_BYTES {
            return;
        }
        if let Some(at) = existing_pos {
            let removed = history.feedback.remove(at).unwrap();
            history.feedback_bytes -= removed.bytes;
        }
        while history.feedback_bytes + bytes > FEEDBACK_BYTES
            || history.feedback.len() >= FEEDBACK_SCRIPTS
        {
            if let Some(evicted) = history.feedback.pop_front() {
                history.feedback_bytes -= evicted.bytes;
            } else {
                break;
            }
        }
        history.feedback_bytes += bytes;
        history.feedback.push_back(ScriptFeedback {
            source_hash,
            functions,
            bytes,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::param_feedback::{
        KIND_NULL, KIND_NUMBER, KIND_OBJECT, KIND_SMALL_INT, KIND_STRING, SHAPE_MULTI, SHAPE_NONE,
    };

    #[test]
    fn replay_refreshes_recency_at_both_batch_limits() {
        let engine = crate::units::testing::engine();
        let module = Module::new(engine, b"\0asm\x01\0\0\0").unwrap();
        let entry = Entry {
            heat: 1,
            ids: vec![0],
            batches: vec![0],
            param_digest: [0; 32],
            param_tags: Box::default(),
        };
        for (wasm_capacity, expected_count) in [(0, BATCHES), (BYTES / 3, 2)] {
            let history = TierUpHistory::default();
            let unit = Arc::new(ScriptUnit {
                cache_ownership: None,
                position_independent: true,
                wasm: Vec::with_capacity(wasm_capacity),
                data: vec![],
                names: vec![],
                data_start: 0,
                table_length: 0,
                names_digest: [0; 32],
                dependencies: vec![],
            });
            let insert = |id: usize| {
                history.insert(&id.to_string(), (id as u64, 1), &entry, true, [0; 32], &unit, &module);
            };
            let load = |id: usize| history.load(&id.to_string(), &entry.ids, true, [0; 32], engine);
            for id in 0..expected_count {
                insert(id);
            }
            let filled = history.usage();
            assert_eq!(filled.1, expected_count);
            assert!(filled.0 <= BYTES);
            assert_eq!(history.index("1", engine), vec![entry.clone()]);
            assert!(load(0).is_some());
            assert_eq!(history.usage(), filled);
            insert(expected_count);
            assert!(load(1).is_none(), "enumeration does not refresh recency");
            assert!(load(0).is_some(), "replay refreshes recency");
            assert!(load(expected_count).is_some());
            assert!(history.usage().0 <= BYTES);
            assert_eq!(history.usage().1, expected_count);
        }
    }

    #[test]
    fn param_feedback_merges_monotonically_and_evicts_lru() {
        let history = TierUpHistory::default();
        let hash = [7u8; 32];
        history.record_param_feedback(
            hash,
            [((10, 40), vec![
                ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE },
                ParamKind { kinds: KIND_OBJECT, shape: 42 },
            ])],
        );
        history.record_param_feedback(
            hash,
            [((10, 40), vec![
                ParamKind { kinds: KIND_NUMBER, shape: SHAPE_NONE },
                ParamKind { kinds: KIND_NULL, shape: SHAPE_NONE },
            ])],
        );
        let merged = history.param_feedback(hash);
        assert_eq!(
            merged[&(10, 40)],
            vec![
                ParamKind { kinds: KIND_SMALL_INT | KIND_NUMBER, shape: SHAPE_NONE },
                ParamKind { kinds: KIND_OBJECT | KIND_NULL, shape: 42 },
            ]
        );
        // Second object shape transitions to SHAPE_MULTI, never shrinks back.
        history.record_param_feedback(
            hash,
            [((10, 40), vec![
                ParamKind { kinds: KIND_STRING, shape: SHAPE_NONE },
                ParamKind { kinds: KIND_OBJECT, shape: 99 },
            ])],
        );
        let merged = history.param_feedback(hash);
        assert_eq!(
            merged[&(10, 40)],
            vec![
                ParamKind { kinds: KIND_SMALL_INT | KIND_NUMBER | KIND_STRING, shape: SHAPE_NONE },
                ParamKind { kinds: KIND_OBJECT | KIND_NULL, shape: SHAPE_MULTI },
            ]
        );
        let (bytes, scripts) = history.feedback_usage();
        assert_eq!(scripts, 1);
        assert!(bytes > 0);

        // Eviction respects FEEDBACK_SCRIPTS cap.
        for i in 0..(FEEDBACK_SCRIPTS + 5) {
            let mut h = [0u8; 32];
            h[..8].copy_from_slice(&(i as u64 + 100).to_le_bytes());
            history.record_param_feedback(
                h,
                [((0, 10), vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }])],
            );
        }
        let (_, scripts) = history.feedback_usage();
        assert_eq!(scripts, FEEDBACK_SCRIPTS);
        assert!(history.param_feedback(hash).is_empty(), "oldest script evicted");
    }

    #[test]
    fn param_feedback_byte_cap_preserves_existing_and_merges_known_spans() {
        let history = TierUpHistory::default();
        let hash = [9u8; 32];
        // Seed one span cleanly under the cap.
        history.record_param_feedback(
            hash,
            [((0, 10), vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }])],
        );
        assert_eq!(history.param_feedback(hash).len(), 1);

        // Push a huge batch that would exceed FEEDBACK_BYTES (256 KiB), plus an
        // update to the already-recorded span (0, 10) widening it with KIND_STRING.
        let mut huge: Vec<((u32, u32), Vec<ParamKind>)> = Vec::with_capacity(4000);
        huge.push(((0, 10), vec![ParamKind { kinds: KIND_STRING, shape: SHAPE_NONE }]));
        for i in 1..4000u32 {
            huge.push((
                (i * 10, i * 10 + 5),
                vec![ParamKind { kinds: KIND_SMALL_INT, shape: SHAPE_NONE }; 8],
            ));
        }
        history.record_param_feedback(hash, huge);

        let stored = history.param_feedback(hash);
        assert!(!stored.is_empty(), "existing script feedback must not be wiped at cap");
        assert_eq!(
            stored.get(&(0, 10)),
            Some(&vec![ParamKind {
                kinds: KIND_SMALL_INT | KIND_STRING,
                shape: SHAPE_NONE,
            }]),
            "existing span must still merge monotonically at byte cap"
        );
        let (bytes, scripts) = history.feedback_usage();
        assert_eq!(scripts, 1);
        assert!(bytes <= FEEDBACK_BYTES, "usage {bytes} exceeded cap {FEEDBACK_BYTES}");
    }
}
