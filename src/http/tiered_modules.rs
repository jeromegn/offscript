//! A closed, read-only HTTP graph, shared by all workers. Module records,
//! evaluation state and optimized code still belong to each worker's store.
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
}

impl Modules {
    pub(crate) fn new(
        entry: String,
        modules: impl Iterator<Item = (String, String)>,
        edges: BTreeMap<String, String>,
        base: String,
        meta: bool,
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
        Ok(Some(Self { entry, files, file_base: meta.then_some(base) }))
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
        assert_ne!(modules.entry, entry);
        assert_eq!(modules.resolve(&modules.entry, entry, js).unwrap().0, entry);
        assert_eq!(modules.resolve(entry, "pkg", js), Some((dep, source)));
        assert_eq!(modules.resolve("nested/a.mjs", "../lib/./dép #1?.mjs", js), Some((dep, source)));
        assert_eq!(modules.url(dep, source), "file:///a%20b/lib/d%C3%A9p%20%231%3F.mjs");
        assert_eq!(modules.resolve(entry, "pkg", ModuleKind::Text), None);
        assert_eq!(modules.resolve(entry, "./not-bundled.js", js), None);
    }
}
