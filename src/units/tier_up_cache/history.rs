//! Process-local compiled batches. The embedder controls sharing by cloning
//! the handle, for example once per browser profile. No instance or Store
//! handle is retained, including when the originating visit is gone.
use super::Entry;
use crate::dynamic::ScriptUnit;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use wasmtime::{Engine, Module};

const BYTES: usize = 32 << 20;
const BATCHES: usize = 128;

#[derive(Clone, Default)]
pub struct TierUpHistory(Arc<Mutex<History>>);

#[derive(Default)]
struct History {
    batches: VecDeque<Batch>,
    bytes: usize,
}

struct Batch {
    stem: String,
    source: (u64, u32),
    full: bool,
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
        engine: &Engine,
    ) -> Option<(Arc<ScriptUnit>, Module)> {
        let history = self.0.lock().unwrap();
        let b = history.batches.iter().rev().find(|b| {
            b.stem == stem
                && b.full == full
                && b.entry.ids == ids
                && Engine::same(b.module.engine(), engine)
        })?;
        Some((b.unit.clone(), b.module.clone()))
    }

    pub(super) fn insert(
        &self,
        stem: &str,
        source: (u64, u32),
        entry: &Entry,
        full: bool,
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
            unit: unit.clone(),
            module: module.clone(),
            bytes,
        });
    }
}
