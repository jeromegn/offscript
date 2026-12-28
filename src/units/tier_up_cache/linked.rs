//! Tiered modules linked to a server's runtime, shared by its workers.
//!
//! Linking makes code pages private, so a mapping per worker would multiply
//! both that memory and its charge to the engine's budget. Only the Stores and
//! compile results that use a module keep it alive: this table holds neither
//! code nor an Engine.
use std::sync::Mutex;
use wasmtime::{Engine, Module, OffscriptWeakModule};

const LIMIT: usize = 1024;

pub(super) static SHARED: Table = Table(Mutex::new(Vec::new()));

pub(super) struct Table(Mutex<Vec<Linked>>);

struct Linked {
    key: Key,
    module: OffscriptWeakModule,
}

struct Key {
    /// Of the serialized image, before linking.
    hash: [u8; 32],
    len: usize,
    /// Also decides the engine, which is the runtime's own.
    runtime: OffscriptWeakModule,
}

impl Key {
    fn same(&self, other: &Self) -> bool {
        self.hash == other.hash && self.len == other.len && self.runtime.ptr_eq(&other.runtime)
    }
}

fn find(entries: &[Linked], key: &Key) -> Option<Module> {
    // Upgrade only a match, and return it, so that no module can be dropped
    // while the caller holds the lock. An entry can expire at any time.
    entries.iter().filter(|entry| entry.key.same(key)).find_map(|entry| entry.module.upgrade())
}

impl Table {
    /// `load` links the image with this verified `hash` and `len` to `runtime`.
    /// It runs without the lock. If two workers load the same image at once,
    /// both get the module that was entered first.
    pub(super) fn get_or_load(
        &self,
        engine: &Engine,
        runtime: &Module,
        hash: &[u8; 32],
        len: usize,
        load: impl FnOnce() -> Option<Module>,
    ) -> Option<Module> {
        if !engine.offscript_links_imports() || !Engine::same(engine, runtime.engine()) {
            return load();
        }
        let key = Key { hash: *hash, len, runtime: runtime.offscript_weak() };
        let shared = find(&self.0.lock().unwrap(), &key);
        if shared.is_some() { return shared; }
        let module = load()?;
        // Each worker's counts belong to its own mapping.
        if module.offscript_block_counters().is_some() { return Some(module); }
        Some(self.insert(key, module))
    }

    fn insert(&self, key: Key, module: Module) -> Module {
        let earlier = {
            let mut entries = self.0.lock().unwrap();
            entries.retain(|entry| !entry.module.is_expired());
            let earlier = find(&entries, &key);
            if earlier.is_none() && entries.len() < LIMIT {
                entries.push(Linked { key, module: module.offscript_weak() });
            }
            earlier
        };
        // Drops a duplicate, and so its mapping, after unlocking.
        earlier.unwrap_or(module)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(link: bool) -> Engine {
        let mut config = crate::runtime_config();
        config.offscript_accept_block_counters(true);
        if link { config.offscript_link_imports(crate::units::IMPORT_NAMESPACE, 1 << 20); }
        Engine::new(&config).unwrap()
    }

    fn module(engine: &Engine) -> Module { Module::new(engine, b"\0asm\x01\0\0\0").unwrap() }

    fn table() -> Table { Table(Mutex::new(Vec::new())) }

    #[test]
    fn every_part_of_the_key_counts_and_expired_modules_leave() {
        let engine = engine(true);
        if !engine.offscript_links_imports() { return; }
        let (runtime, other) = (module(&engine), module(&engine));
        let table = table();
        let get = |runtime: &Module, hash: u8, len| table.get_or_load(&engine, runtime, &[hash; 32], len, || {
            assert!(table.0.try_lock().is_ok(), "loading holds no lock");
            Some(module(&engine))
        }).unwrap();
        let first = get(&runtime, 1, 10);
        assert!(Module::same(&first, &get(&runtime, 1, 10)));
        for module in [get(&other, 1, 10), get(&runtime, 2, 10), get(&runtime, 1, 11)] {
            assert!(!Module::same(&first, &module));
        }
        let weak = first.offscript_weak();
        drop(first);
        assert!(weak.is_expired());
        let _next = get(&runtime, 1, 10);
        assert_eq!(table.0.lock().unwrap().len(), 1, "expired entries were removed");
        assert!(table.get_or_load(&engine, &runtime, &[3; 32], 10, || None).is_none());
        assert_eq!(table.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_engine_without_links_shares_nothing() {
        let engine = engine(false);
        let runtime = module(&engine);
        let table = table();
        let get = || table.get_or_load(&engine, &runtime, &[1; 32], 10, || Some(module(&engine))).unwrap();
        let (first, second) = (get(), get());
        assert!(!Module::same(&first, &second) && table.0.lock().unwrap().is_empty());
    }

    #[test]
    fn simultaneous_loads_end_with_one_module() {
        let engine = engine(true);
        if !engine.offscript_links_imports() { return; }
        let runtime = module(&engine);
        let table = table();
        let loading = std::sync::Barrier::new(2);
        let get = || table.get_or_load(&engine, &runtime, &[1; 32], 10, || {
            let module = module(&engine);
            // Both have missed before either can enter its module.
            loading.wait();
            Some(module)
        }).unwrap();
        let (first, second) = std::thread::scope(|scope| {
            let other = scope.spawn(get);
            (get(), other.join().unwrap())
        });
        assert!(Module::same(&first, &second));
        assert_eq!(table.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_full_table_still_finds_and_loads() {
        let engine = engine(true);
        if !engine.offscript_links_imports() { return; }
        let (runtime, live) = (module(&engine), module(&engine));
        let table = table();
        let get = |len| table.get_or_load(&engine, &runtime, &[1; 32], len, || Some(live.clone())).unwrap();
        for len in 0..=LIMIT { assert!(Module::same(&get(len), &live)); }
        assert_eq!(table.0.lock().unwrap().len(), LIMIT);
        let unshared = || table.get_or_load(&engine, &runtime, &[1; 32], LIMIT, || Some(module(&engine))).unwrap();
        assert!(!Module::same(&unshared(), &unshared()));
        let found = table.get_or_load(&engine, &runtime, &[1; 32], 0, || unreachable!()).unwrap();
        assert!(Module::same(&found, &live));
    }
}
