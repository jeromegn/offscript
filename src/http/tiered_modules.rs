//! A closed, read-only HTTP graph, shared by all workers. Module records,
//! evaluation state and mutable globals belong to each worker's store.
use crate::embedding::{self, ModuleEntry, ModuleKind};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

struct File {
    source: String,
    imports: HashMap<String, String>,
}

pub(crate) struct Modules {
    entry: String,
    files: HashMap<String, File>,
    file_base: Option<String>,
    static_graph: bool,
}

impl Modules {
    pub(crate) fn new(
        entry: String,
        modules: impl Iterator<Item = (String, String)>,
        edges: BTreeMap<String, String>,
        base: String,
        meta: bool,
        static_graph: bool,
    ) -> anyhow::Result<Option<Self>> {
        let mut files: HashMap<_, _> = modules.map(|(key, source)| {
            (key, File { source, imports: HashMap::new() })
        }).collect();
        // Split the bundle's compound keys once so repeated import() calls
        // can look up both parts by reference, without rebuilding a key.
        for (edge, target) in edges {
            // Typed JSON/text entries are already JavaScript wrappers. The
            // typed host loader expects raw input, so let these compile whole.
            let Some((referrer, specifier)) = edge.strip_suffix("\0\x30")
                .and_then(|name| name.split_once('\0'))
            else { return Ok(None) };
            let Some(file) = files.get_mut(referrer) else {
                anyhow::bail!("unknown HTTP module referrer {referrer}");
            };
            file.imports.insert(specifier.to_owned(), target);
        }
        Ok(Some(Self { entry, files, file_base: meta.then_some(base), static_graph }))
    }

    /// Prepare independent units only. Registration, linking and evaluation
    /// still happen in import order, in each worker. The compact edge table
    /// does not distinguish import() edges, so leave mixed graphs on demand.
    pub(crate) fn prepare_startup(&self, engine: &wasmtime::Engine, policy: &crate::lazy::LazyOptions) {
        if !self.static_graph || !(4..=128).contains(&self.files.len())
            || !crate::dynamic::tiered_modules() || !crate::units::module_cache::enabled()
        {
            return;
        }
        // Two frontends overlap independent work without multiplying the
        // thread-local runtime views. Native codegen has its own worker pool.
        let workers = crate::parallel::threads().min(2);
        if workers <= 1 { return; }

        // Keep speculative scratch bounded and stay within the small-unit
        // cache's intended working set. In-memory graphs can have unused files.
        let mut pending = vec![self.entry.as_str()];
        let mut seen = std::collections::HashSet::new();
        let mut sources = Vec::new();
        let mut bytes = 0;
        while let Some(key) = pending.pop() {
            if !seen.insert(key) { continue; }
            let Some(file) = self.files.get(key) else { return };
            bytes += file.source.len();
            if bytes > 1 << 20 { return; }
            sources.push(file.source.as_str());
            pending.extend(file.imports.values().map(String::as_str));
        }
        if sources.len() < 4 { return; }
        // Start expensive fallback units first. The same text at multiple
        // URLs shares code but is instantiated separately with each key.
        sources.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        sources.dedup();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let _ = crate::parallel::map((0..workers.min(sources.len())).collect(), |_| {
            while let Some(source) = sources.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                // A miss or failure goes through the regular loader, which
                // reports diagnostics at the correct point in evaluation.
                let _ = crate::dynamic::prepare_http_module(engine, source, policy);
            }
        });
    }

    /// Exactly the bundle's edge table, including its lexical fallback for
    /// computed import(). Never probe the filesystem from a running worker.
    pub(crate) fn resolve(
        &self,
        referrer: &str,
        specifier: &str,
        kind: ModuleKind,
    ) -> Option<(&str, &str)> {
        if kind != ModuleKind::JavaScript {
            return None;
        }
        let lookup = |name: &str| self.files.get_key_value(name)
            .map(|(key, file)| (key.as_str(), file.source.as_str()));
        if let Some(key) = self.files.get(referrer).and_then(|file| file.imports.get(specifier)) {
            return lookup(key);
        }
        if let Some(file) = lookup(specifier) {
            return Some(file);
        }
        if !specifier.starts_with("./") && !specifier.starts_with("../") {
            return None;
        }
        let mut parts: Vec<_> = referrer.split('/').collect();
        parts.pop();
        for part in specifier.split('/') {
            match part {
                "" | "." => (),
                ".." if parts.last().is_some_and(|last| *last != "..") => { parts.pop(); }
                name => parts.push(name),
            }
        }
        lookup(&parts.join("/"))
    }

    /// Match the module prelude's encodeURI plus escaping '#' and '?'.
    /// Preserve lexical ../ segments, as in a whole HTTP bundle.
    pub(crate) fn url(&self, key: &str, source: &str) -> String {
        let Some(base) = &self.file_base else { return String::new() };
        if key.contains(':') || !source.contains("meta") {
            return String::new();
        }
        let base = if key.starts_with('/') { "" } else { base.as_str() };
        let mut url = String::with_capacity(7 + base.len() + key.len());
        url.push_str("file://");
        for byte in base.bytes().chain(key.bytes()) {
            if byte.is_ascii_alphanumeric() || b";,/:@&=+$-_.!~*'()".contains(&byte) {
                url.push(char::from(byte));
            } else {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                url.push('%');
                url.push(char::from(HEX[(byte >> 4) as usize]));
                url.push(char::from(HEX[(byte & 15) as usize]));
            }
        }
        url
    }

    pub(crate) fn evaluate(
        self: &Arc<Self>,
        store: &mut wasmtime::Store<crate::host::Host>,
        runtime: wasmtime::Instance,
    ) -> wasmtime::Result<()> {
        let state = store.data_mut().embedded.dynamic.as_mut()
            .ok_or_else(|| wasmtime::format_err!("HTTP module loader requires a linked runtime"))?;
        state.http_modules = Some(Arc::clone(self));
        let mut scope = wasmtime::RootScope::new(store);
        // import_module runs its own microtask checkpoint. No event loop is
        // started here and no initialization is repeated after promotion.
        match embedding::import_module(&mut scope, runtime, &self.entry)
            .map_err(|error| wasmtime::format_err!("{error:#}"))?
        {
            ModuleEntry::Evaluated => Ok(()),
            ModuleEntry::Pending => wasmtime::bail!("HTTP entry did not settle during startup"),
            ModuleEntry::Threw(error) => wasmtime::bail!("HTTP module initialization failed: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module_bundle::Graph;

    #[test]
    fn dynamic_edges_keep_module_preparation_on_demand() {
        let modules = Modules::from_graph(Graph {
            modules: vec![
                ("main.mjs".into(), "export function load() { return import('./cold.mjs') }".into()),
                ("cold.mjs".into(), "export const x = 1;".into()),
            ],
            edges: BTreeMap::from([(("main.mjs".into(), "./cold.mjs".into()), "cold.mjs".into())]),
            base: None,
        }).unwrap().unwrap();
        assert!(!modules.static_graph);
        assert!(modules.resolve("main.mjs", "./cold.mjs", ModuleKind::JavaScript).is_some());
    }

    #[test]
    fn closed_graph_preserves_entry_exports_imports_and_file_urls() {
        let entry = "app.mjs";
        let dep = "lib/dép #1?.mjs";
        let source = "export const path = import.meta.url;";
        let graph = Graph {
            modules: vec![
                (entry.into(), "import { path } from 'pkg'; export default { fetch() { return path; } };".into()),
                (dep.into(), source.into()),
            ],
            edges: BTreeMap::from([((entry.into(), "pkg".into()), dep.into())]),
            base: Some("/a b/".into()),
        };
        let modules = Modules::from_graph(graph).unwrap().unwrap();
        let js = ModuleKind::JavaScript;
        assert!(modules.static_graph);
        assert_ne!(modules.entry, entry);
        assert_eq!(modules.resolve(&modules.entry, entry, js).unwrap().0, entry);
        assert_eq!(modules.resolve(entry, "pkg", js), Some((dep, source)));
        assert_eq!(modules.resolve("nested/a.mjs", "../lib/./dép #1?.mjs", js), Some((dep, source)));
        assert_eq!(modules.url(dep, source), "file:///a%20b/lib/d%C3%A9p%20%231%3F.mjs");
        assert_eq!(modules.resolve(entry, "pkg", ModuleKind::Text), None);
        assert_eq!(modules.resolve(entry, "./not-bundled.js", js), None);
    }
}
