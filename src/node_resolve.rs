//! Node.js-style module resolution without new dependencies: extension and
//! directory probing for relative specifiers, `package.json` `"exports"`,
//! `"imports"` (`#name`), `"module"`/`"main"`, and bare packages found in
//! ancestor `node_modules` directories.
//!
//! An exact relative or absolute file path resolves first, with no probing,
//! so graphs that name their files exactly cost no extra filesystem checks.
//! Built-ins (`node:*`) are the caller's: this resolver never answers them.
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Largest `package.json` read (larger ones are treated as absent).
const MAX_PACKAGE_JSON: u64 = 4 << 20;

/// A `package.json` value with object keys in document order: condition
/// order decides which target wins.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number,
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl<'de> serde::Deserialize<'de> for Json {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Json;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON")
            }
            fn visit_unit<E>(self) -> Result<Json, E> { Ok(Json::Null) }
            fn visit_none<E>(self) -> Result<Json, E> { Ok(Json::Null) }
            fn visit_bool<E>(self, v: bool) -> Result<Json, E> { Ok(Json::Bool(v)) }
            fn visit_i64<E>(self, _: i64) -> Result<Json, E> { Ok(Json::Number) }
            fn visit_u64<E>(self, _: u64) -> Result<Json, E> { Ok(Json::Number) }
            fn visit_f64<E>(self, _: f64) -> Result<Json, E> { Ok(Json::Number) }
            fn visit_str<E>(self, v: &str) -> Result<Json, E> { Ok(Json::String(v.to_owned())) }
            fn visit_string<E>(self, v: String) -> Result<Json, E> { Ok(Json::String(v)) }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Json::Array(items))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
                let mut entries: Vec<(String, Json)> = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, Json>()? {
                    // A repeated key keeps its first position and last value, as JSON.parse.
                    match entries.iter_mut().find(|(k, _)| *k == key) {
                        Some(entry) => entry.1 = value,
                        None => entries.push((key, value)),
                    }
                }
                Ok(Json::Object(entries))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }
}

/// The fields of a `package.json` that resolution reads.
#[derive(Debug)]
pub(crate) struct Package {
    pub dir: PathBuf,
    pub type_module: Option<bool>,
    main: Option<String>,
    module: Option<String>,
    exports: Option<Json>,
    imports: Option<Json>,
}

impl Package {
    fn manifest(&self) -> PathBuf {
        self.dir.join("package.json")
    }
}

/// `import` (ESM) or `require` (CommonJS) conditions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Import,
    Require,
}

impl Mode {
    fn conditions(self, http: bool) -> &'static [&'static str] {
        match (self, http) {
            (Mode::Import, false) => &["import", "node", "module", "default"],
            (Mode::Require, false) => &["require", "node", "default"],
            (Mode::Import, true) => &["import", "worker", "browser", "production", "module", "default"],
            (Mode::Require, true) => &["require", "worker", "browser", "production", "default"],
        }
    }
}

/// What a resolved file is, from its extension and package `"type"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Format {
    Module,
    CommonJs,
    Json,
    /// `.js` without an explicit package `"type"`: CommonJS unless its
    /// syntax is ESM (inside `node_modules` only; elsewhere an ES module).
    Detect,
}

/// One resolution session; caches each `package.json` it reads.
#[derive(Default)]
pub(crate) struct Resolver {
    packages: RefCell<HashMap<PathBuf, Option<Rc<Package>>>>,
    /// The Fetch runtime selects Web-targeted package entry points.
    pub http: bool,
    /// Probe TypeScript extensions too (`.js` → `.ts`, `./x` → `./x.ts`).
    pub typescript: bool,
}

fn is_relative(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../") || specifier == "." || specifier == ".."
}

/// `pkg/sub` → (`pkg`, `./sub`); `@scope/pkg` → (`@scope/pkg`, `.`).
pub(crate) fn split_package(specifier: &str) -> Option<(&str, String)> {
    if specifier.is_empty() || specifier.starts_with('.') || specifier.starts_with('/') || specifier.contains('\\') {
        return None;
    }
    let name_end = if specifier.starts_with('@') {
        let slash = specifier.find('/').filter(|&slash| slash > 1)?;
        specifier[slash + 1..].find('/').map_or(specifier.len(), |i| slash + 1 + i)
    } else {
        specifier.find('/').unwrap_or(specifier.len())
    };
    let name = &specifier[..name_end];
    if name.is_empty() || name.ends_with('/') || name.contains('%') || name == "@" {
        return None;
    }
    Some((name, format!(".{}", &specifier[name_end..])))
}

/// Whether `path` lies inside some `node_modules` directory.
pub(crate) fn in_node_modules(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "node_modules")
}

/// A target subpath must not climb out or into nested `node_modules`.
fn valid_segments(path: &str) -> bool {
    path.split(['/', '\\']).all(|segment| {
        !matches!(segment, "" | "." | "..") && !segment.eq_ignore_ascii_case("node_modules") && !segment.contains('%')
    })
}

impl Resolver {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn for_runtime(http: bool) -> Self {
        Self { http, ..Default::default() }
    }

    /// The `package.json` directly in `dir`, if any.
    pub(crate) fn package(&self, dir: &Path) -> Option<Rc<Package>> {
        if let Some(cached) = self.packages.borrow().get(dir) {
            return cached.clone();
        }
        let manifest = dir.join("package.json");
        let parsed = std::fs::metadata(&manifest)
            .ok()
            .filter(|m| m.is_file() && m.len() <= MAX_PACKAGE_JSON)
            .and_then(|_| std::fs::read(&manifest).ok())
            .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
            .map(|json| {
                let text = |key: &str| json.get(key).and_then(Json::as_str).map(str::to_owned);
                Rc::new(Package {
                    dir: dir.to_path_buf(),
                    type_module: text("type").map(|t| t == "module"),
                    main: text("main"),
                    module: text("module"),
                    exports: json.get("exports").cloned(),
                    imports: json.get("imports").cloned(),
                })
            });
        self.packages.borrow_mut().insert(dir.to_path_buf(), parsed.clone());
        parsed
    }

    /// The nearest `package.json` at or above `dir`, stopping at a
    /// `node_modules` directory (a package's boundary).
    pub(crate) fn nearest_package(&self, dir: &Path) -> Option<Rc<Package>> {
        for ancestor in dir.ancestors() {
            if ancestor.file_name().is_some_and(|n| n == "node_modules") {
                return None;
            }
            if let Some(package) = self.package(ancestor) {
                return Some(package);
            }
        }
        None
    }

    pub(crate) fn format(&self, path: &Path) -> Format {
        match path.extension().and_then(|e| e.to_str()) {
            Some("mjs" | "mts") => Format::Module,
            Some("cjs" | "cts") => Format::CommonJs,
            Some("json") => Format::Json,
            _ => match path.parent().and_then(|dir| self.nearest_package(dir)).and_then(|p| p.type_module) {
                Some(true) => Format::Module,
                Some(false) => Format::CommonJs,
                None => Format::Detect,
            },
        }
    }

    /// Resolve `specifier` from the file `referrer`. `Ok(None)`: not found
    /// (or a form this resolver does not answer, such as a URL); `Err`: a
    /// package was found but refuses the request (unexported subpath, an
    /// invalid target).
    pub(crate) fn resolve(&self, referrer: &Path, specifier: &str, mode: Mode) -> Result<Option<PathBuf>, String> {
        let base = referrer.parent().unwrap_or(Path::new("/"));
        if is_relative(specifier) || specifier.starts_with('/') {
            if specifier.contains('\0') {
                return Ok(None);
            }
            return Ok(self.file_or_directory(&base.join(specifier), mode));
        }
        if specifier.starts_with('#') {
            return self.package_import(base, specifier, mode);
        }
        if specifier.contains(':') && !specifier.starts_with('@') {
            return Ok(None); // URLs and node: built-ins are the caller's.
        }
        let Some((name, subpath)) = split_package(specifier) else { return Ok(None) };
        for dir in base.ancestors() {
            if dir.file_name().is_some_and(|n| n == "node_modules") {
                continue;
            }
            let candidate = dir.join("node_modules").join(name);
            if candidate.is_dir() {
                return self.package_resolve(&candidate, &subpath, mode);
            }
        }
        Ok(None)
    }

    /// A file inside the package directory `dir` named by `subpath` (`.` or `./...`).
    pub(crate) fn package_resolve(&self, dir: &Path, subpath: &str, mode: Mode) -> Result<Option<PathBuf>, String> {
        let package = self.package(dir);
        if let Some(package) = &package
            && let Some(exports) = &package.exports
        {
            return self.exports_resolve(package, exports, subpath, mode).map(Some);
        }
        if subpath == "." {
            if let Some(package) = &package {
                let fields = match mode {
                    Mode::Import => [package.module.as_deref(), package.main.as_deref()],
                    Mode::Require => [package.main.as_deref(), None],
                };
                for field in fields.into_iter().flatten() {
                    if let Some(found) = self.file_or_directory_without_package(&dir.join(field), mode) {
                        return Ok(Some(found));
                    }
                }
            }
            return Ok(self.index(dir, mode));
        }
        Ok(self.file_or_directory(&dir.join(&subpath[2..]), mode))
    }

    fn extensions(&self, mode: Mode) -> &'static [&'static str] {
        match (self.typescript, mode) {
            (true, Mode::Import) => &["ts", "mts", "js", "mjs", "cjs"],
            (true, Mode::Require) => &["ts", "cts", "js", "cjs", "mjs", "json"],
            (false, Mode::Import) => &["js", "mjs", "cjs"],
            (false, Mode::Require) => &["js", "cjs", "mjs", "json"],
        }
    }

    fn canonical_file(path: &Path) -> Option<PathBuf> {
        if !path.is_file() {
            return None;
        }
        std::fs::canonicalize(path).ok()
    }

    /// `path` as a file (exact, TypeScript remapped, extensions appended),
    /// then as a directory (`package.json` main fields, then `index`).
    fn file_or_directory(&self, path: &Path, mode: Mode) -> Option<PathBuf> {
        if let Some(found) = Self::canonical_file(path) {
            return Some(found);
        }
        if let Some(found) = self.probe_file(path, mode) {
            return Some(found);
        }
        if path.is_dir() {
            if let Some(package) = self.package(path) {
                let fields = match mode {
                    Mode::Import => [package.module.as_deref(), package.main.as_deref()],
                    Mode::Require => [package.main.as_deref(), None],
                };
                for field in fields.into_iter().flatten() {
                    if let Some(found) = self.file_or_directory_without_package(&path.join(field), mode) {
                        return Some(found);
                    }
                }
            }
            return self.index(path, mode);
        }
        None
    }

    /// A main field's target: a file or a directory's index, never another
    /// `package.json` (which could loop).
    fn file_or_directory_without_package(&self, path: &Path, mode: Mode) -> Option<PathBuf> {
        Self::canonical_file(path)
            .or_else(|| self.probe_file(path, mode))
            .or_else(|| path.is_dir().then(|| self.index(path, mode)).flatten())
    }

    fn probe_file(&self, path: &Path, mode: Mode) -> Option<PathBuf> {
        let name = path.file_name()?.to_str()?;
        if self.typescript {
            // TypeScript sources spell imports with their emitted extension.
            for (from, to) in [(".js", "ts"), (".mjs", "mts"), (".cjs", "cts")] {
                if let Some(stem) = name.strip_suffix(from)
                    && let Some(found) = Self::canonical_file(&path.with_file_name(format!("{stem}.{to}")))
                {
                    return Some(found);
                }
            }
        }
        self.extensions(mode)
            .iter()
            .find_map(|extension| Self::canonical_file(&path.with_file_name(format!("{name}.{extension}"))))
    }

    fn index(&self, dir: &Path, mode: Mode) -> Option<PathBuf> {
        self.extensions(mode).iter().find_map(|extension| Self::canonical_file(&dir.join(format!("index.{extension}"))))
    }

    /// PACKAGE_EXPORTS_RESOLVE.
    fn exports_resolve(&self, package: &Package, exports: &Json, subpath: &str, mode: Mode) -> Result<PathBuf, String> {
        let not_exported = || {
            format!(
                "Package subpath '{subpath}' is not defined by \"exports\" in {}",
                package.manifest().display()
            )
        };
        let sugar;
        let map: &[(String, Json)] = match exports {
            Json::Object(entries) if entries.iter().any(|(k, _)| k.starts_with('.')) => {
                if entries.iter().any(|(k, _)| !k.starts_with('.')) {
                    return Err(format!("{}: \"exports\" cannot mix subpaths and conditions", package.manifest().display()));
                }
                entries
            }
            Json::Object(_) | Json::String(_) | Json::Array(_) => {
                sugar = [(".".to_owned(), exports.clone())];
                &sugar
            }
            _ => return Err(not_exported()),
        };
        let (target, capture) = Self::match_key(map, subpath).ok_or_else(not_exported)?;
        match self.target(package, target, capture, mode, false)? {
            Some(found) => Self::canonical_file(&found).ok_or_else(|| format!("Cannot find module '{}'", found.display())),
            None => Err(not_exported()),
        }
    }

    /// The exact key, else the best `*` pattern key (longest prefix first).
    fn match_key<'a>(map: &'a [(String, Json)], subpath: &'a str) -> Option<(&'a Json, Option<&'a str>)> {
        if let Some((_, target)) = map.iter().find(|(k, _)| k == subpath && !k.contains('*')) {
            return Some((target, None));
        }
        let mut best: Option<(&str, &Json, &str)> = None;
        for (key, target) in map {
            let Some((prefix, suffix)) = key.split_once('*') else { continue };
            if suffix.contains('*') || !subpath.starts_with(prefix) || subpath == prefix {
                continue;
            }
            if !(subpath.len() >= key.len() && subpath.ends_with(suffix)) {
                continue;
            }
            let better = best.is_none_or(|(best_key, _, _)| {
                let best_prefix = best_key.find('*').unwrap_or(best_key.len());
                prefix.len() > best_prefix || (prefix.len() == best_prefix && key.len() > best_key.len())
            });
            if better {
                best = Some((key, target, &subpath[prefix.len()..subpath.len() - suffix.len()]));
            }
        }
        best.map(|(_, target, capture)| (target, Some(capture)))
    }

    /// PACKAGE_TARGET_RESOLVE. `imports` allows bare package targets.
    fn target(
        &self,
        package: &Package,
        target: &Json,
        capture: Option<&str>,
        mode: Mode,
        imports: bool,
    ) -> Result<Option<PathBuf>, String> {
        let invalid = |t: &str| format!("Invalid package target \"{t}\" in {}", package.manifest().display());
        match target {
            Json::String(text) => {
                // The substituted path is checked as a whole below.
                let text = match capture {
                    Some(capture) => text.replace('*', capture),
                    None => text.clone(),
                };
                let Some(relative) = text.strip_prefix("./") else {
                    if imports && !text.starts_with("../") && !text.starts_with('/') && !text.contains(':') {
                        return self.resolve(&package.manifest(), &text, mode);
                    }
                    return Err(invalid(&text));
                };
                if !valid_segments(relative) {
                    return Err(invalid(&text));
                }
                Ok(Some(package.dir.join(relative)))
            }
            Json::Array(items) => {
                let mut last = Ok(None);
                for item in items {
                    match self.target(package, item, capture, mode, imports) {
                        Ok(Some(found)) if found.is_file() => return Ok(Some(found)),
                        Ok(Some(found)) => last = Ok(Some(found)),
                        Ok(None) => {}
                        Err(error) => last = Err(error),
                    }
                }
                last
            }
            Json::Object(conditions) => {
                let active = mode.conditions(self.http);
                // Preserve package order among matching conditions. Packages
                // with only a node entry used to work in the HTTP runtime too.
                let mut node_only = None;
                let mut matched = false;
                for (condition, value) in conditions {
                    if self.http && condition == "node" {
                        node_only = Some(value);
                    } else if active.contains(&condition.as_str()) {
                        matched = true;
                        match self.target(package, value, capture, mode, imports)? {
                            Some(found) => return Ok(Some(found)),
                            None => continue,
                        }
                    }
                }
                if !matched && let Some(value) = node_only {
                    return self.target(package, value, capture, mode, imports);
                }
                Ok(None)
            }
            Json::Null => Ok(None),
            _ => Err(invalid("<non-string>")),
        }
    }

    /// PACKAGE_IMPORTS_RESOLVE (`#name` from the nearest package.json).
    fn package_import(&self, base: &Path, specifier: &str, mode: Mode) -> Result<Option<PathBuf>, String> {
        if specifier == "#" || specifier.starts_with("#/") {
            return Err(format!("Invalid module specifier {specifier:?}"));
        }
        let Some(package) = self.nearest_package(base) else { return Ok(None) };
        let not_defined = || format!("Package import specifier \"{specifier}\" is not defined in {}", package.manifest().display());
        let Some(Json::Object(map)) = &package.imports else { return Err(not_defined()) };
        let (target, capture) = Self::match_key(map, specifier).ok_or_else(not_defined)?;
        match self.target(&package, target, capture, mode, true)? {
            Some(found) => Self::canonical_file(&found)
                .map(Some)
                .ok_or_else(|| format!("Cannot find module '{}'", found.display())),
            None => Err(not_defined()),
        }
    }
}

/// One resolution of `specifier` from `referrer` (both host paths) for ES
/// module imports, without a cache. Errors resolve to `None`.
pub(crate) fn resolve_import(referrer: &Path, specifier: &str) -> Option<PathBuf> {
    Resolver::new().resolve(referrer, specifier, Mode::Import).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tree(PathBuf);
    impl Tree {
        fn new(files: &[(&str, &str)]) -> Self {
            static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let root = std::env::temp_dir().join(format!(
                "offscript-resolve-{}-{}",
                std::process::id(),
                ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&root);
            for (name, text) in files {
                let path = root.join(name);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
            std::fs::create_dir_all(&root).unwrap();
            Self(std::fs::canonicalize(root).unwrap())
        }
        fn resolve(&self, from: &str, specifier: &str, mode: Mode) -> Result<Option<String>, String> {
            let resolver = Resolver::new();
            resolver.resolve(&self.0.join(from), specifier, mode).map(|found| {
                found.map(|p| p.strip_prefix(&self.0).unwrap().to_string_lossy().into_owned())
            })
        }
        fn import(&self, from: &str, specifier: &str) -> Option<String> {
            self.resolve(from, specifier, Mode::Import).unwrap()
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn package_names_split_into_name_and_subpath() {
        assert_eq!(split_package("pkg"), Some(("pkg", ".".into())));
        assert_eq!(split_package("pkg/a/b.js"), Some(("pkg", "./a/b.js".into())));
        assert_eq!(split_package("@s/pkg"), Some(("@s/pkg", ".".into())));
        assert_eq!(split_package("@s/pkg/x"), Some(("@s/pkg", "./x".into())));
        for bad in ["", "./x", "/x", "@s", "@/x", "a\\b", "%41"] {
            assert_eq!(split_package(bad), None, "{bad}");
        }
    }

    #[test]
    fn relative_paths_probe_extensions_and_directories() {
        let t = Tree::new(&[
            ("main.js", ""),
            ("exact.js", ""),
            ("noext.mjs", ""),
            ("dir/index.js", ""),
            ("pkgdir/package.json", r#"{"main":"lib/entry"}"#),
            ("pkgdir/lib/entry.js", ""),
            ("data.json", "{}"),
            ("ts/a.ts", ""),
            ("ts/b.mts", ""),
        ]);
        assert_eq!(t.import("main.js", "./exact.js").as_deref(), Some("exact.js"));
        assert_eq!(t.import("main.js", "./exact").as_deref(), Some("exact.js"));
        assert_eq!(t.import("main.js", "./noext").as_deref(), Some("noext.mjs"));
        assert_eq!(t.import("main.js", "./dir").as_deref(), Some("dir/index.js"));
        assert_eq!(t.import("main.js", "./pkgdir").as_deref(), Some("pkgdir/lib/entry.js"));
        assert_eq!(t.import("main.js", "./data").as_deref(), None);
        assert_eq!(t.resolve("main.js", "./data", Mode::Require).unwrap().as_deref(), Some("data.json"));
        assert_eq!(t.import("main.js", "./missing"), None);
        // TypeScript remaps the emitted extension only when asked to.
        assert_eq!(t.import("main.js", "./ts/a.js"), None);
        let typescript = Resolver { typescript: true, ..Default::default() };
        let found = |s: &str| typescript.resolve(&t.0.join("main.ts"), s, Mode::Import).unwrap().map(|p| p.strip_prefix(&t.0).unwrap().to_string_lossy().into_owned());
        assert_eq!(found("./ts/a.js").as_deref(), Some("ts/a.ts"));
        assert_eq!(found("./ts/a").as_deref(), Some("ts/a.ts"));
        assert_eq!(found("./ts/b.mjs").as_deref(), Some("ts/b.mts"));
    }

    #[test]
    fn packages_resolve_exports_conditions_patterns_and_main_fields() {
        let t = Tree::new(&[
            ("app/src/main.js", ""),
            ("app/node_modules/plain/package.json", r#"{"main":"lib/main.js","module":"esm/index.js"}"#),
            ("app/node_modules/plain/lib/main.js", ""),
            ("app/node_modules/plain/esm/index.js", ""),
            ("app/node_modules/plain/extra/thing.js", ""),
            ("app/node_modules/noman/index.js", ""),
            ("app/node_modules/@scope/pkg/package.json", r#"{
                "exports": {
                    ".": {"types": "./index.d.ts", "require": "./cjs/index.cjs", "import": "./esm/index.mjs", "default": "./esm/index.mjs"},
                    "./feature/*.js": {"import": "./esm/features/*.mjs", "default": "./cjs/features/*.cjs"},
                    "./feature/internal/*": null,
                    "./package.json": "./package.json",
                    "./fallback": ["./missing.js", "./esm/index.mjs"]
                }
            }"#),
            ("app/node_modules/@scope/pkg/cjs/index.cjs", ""),
            ("app/node_modules/@scope/pkg/esm/index.mjs", ""),
            ("app/node_modules/@scope/pkg/esm/features/a.mjs", ""),
            ("app/node_modules/@scope/pkg/esm/features/internal/x.mjs", ""),
            ("app/node_modules/@scope/pkg/cjs/features/a.cjs", ""),
            ("app/node_modules/sugar/package.json", r#"{"exports": {"default": "./d.js", "import": "./i.js"}}"#),
            ("app/node_modules/sugar/d.js", ""),
            ("app/node_modules/sugar/i.js", ""),
            ("app/node_modules/escape/package.json", r#"{"exports": {"./x": "./../plain/lib/main.js", "./y": "../y.js", "./z": "./node_modules/q.js"}}"#),
            ("node_modules/outer/index.js", ""),
            ("app/package.json", r##"{"imports": {"#internal/*": "./src/internal/*.js", "#dep": "plain", "#cond": {"node": "./src/n.js", "default": "./src/d.js"}}}"##),
            ("app/src/internal/util.js", ""),
            ("app/src/n.js", ""),
        ]);
        let m = "app/src/main.js";
        assert_eq!(t.import(m, "plain").as_deref(), Some("app/node_modules/plain/esm/index.js"));
        assert_eq!(t.resolve(m, "plain", Mode::Require).unwrap().as_deref(), Some("app/node_modules/plain/lib/main.js"));
        assert_eq!(t.import(m, "plain/extra/thing").as_deref(), Some("app/node_modules/plain/extra/thing.js"));
        assert_eq!(t.import(m, "noman").as_deref(), Some("app/node_modules/noman/index.js"));
        assert_eq!(t.import(m, "outer").as_deref(), Some("node_modules/outer/index.js"));
        assert_eq!(t.import(m, "absent"), None);
        // Conditions in document order.
        assert_eq!(t.import(m, "@scope/pkg").as_deref(), Some("app/node_modules/@scope/pkg/esm/index.mjs"));
        assert_eq!(t.resolve(m, "@scope/pkg", Mode::Require).unwrap().as_deref(), Some("app/node_modules/@scope/pkg/cjs/index.cjs"));
        assert_eq!(t.import(m, "sugar").as_deref(), Some("app/node_modules/sugar/d.js"));
        // Patterns, null exclusions, arrays, unexported subpaths.
        assert_eq!(t.import(m, "@scope/pkg/feature/a.js").as_deref(), Some("app/node_modules/@scope/pkg/esm/features/a.mjs"));
        assert_eq!(t.resolve(m, "@scope/pkg/feature/a.js", Mode::Require).unwrap().as_deref(), Some("app/node_modules/@scope/pkg/cjs/features/a.cjs"));
        assert!(t.resolve(m, "@scope/pkg/feature/internal/x", Mode::Import).unwrap_err().contains("not defined by \"exports\""));
        assert_eq!(t.import(m, "@scope/pkg/fallback").as_deref(), Some("app/node_modules/@scope/pkg/esm/index.mjs"));
        assert_eq!(t.import(m, "@scope/pkg/package.json").as_deref(), Some("app/node_modules/@scope/pkg/package.json"));
        assert!(t.resolve(m, "@scope/pkg/cjs/index.cjs", Mode::Import).unwrap_err().contains("not defined"));
        // Targets stay inside the package.
        for sub in ["escape/x", "escape/y", "escape/z"] {
            assert!(t.resolve(m, sub, Mode::Import).unwrap_err().contains("Invalid package target"), "{sub}");
        }
        // Subpath imports.
        assert_eq!(t.import(m, "#internal/util").as_deref(), Some("app/src/internal/util.js"));
        assert_eq!(t.import(m, "#dep").as_deref(), Some("app/node_modules/plain/esm/index.js"));
        assert_eq!(t.import(m, "#cond").as_deref(), Some("app/src/n.js"));
        assert!(t.resolve(m, "#nope", Mode::Import).is_err());
        // URLs and built-ins are the caller's.
        assert_eq!(t.import(m, "node:fs"), None);
        assert_eq!(t.import(m, "https://example.com/x.js"), None);
    }

    #[test]
    fn formats_follow_extension_and_package_type() {
        let t = Tree::new(&[
            ("esm/package.json", r#"{"type":"module"}"#),
            ("esm/a.js", ""),
            ("cjs/package.json", r#"{"type":"commonjs"}"#),
            ("cjs/a.js", ""),
            ("none/a.js", ""),
        ]);
        let r = Resolver::new();
        assert_eq!(r.format(&t.0.join("esm/a.js")), Format::Module);
        assert_eq!(r.format(&t.0.join("cjs/a.js")), Format::CommonJs);
        assert_eq!(r.format(&t.0.join("cjs/a.mjs")), Format::Module);
        assert_eq!(r.format(&t.0.join("esm/a.cjs")), Format::CommonJs);
        assert_eq!(r.format(&t.0.join("esm/a.json")), Format::Json);
        // The probe of `none` may meet a package.json above the temp dir;
        // only the explicit answers are asserted.
        assert!(in_node_modules(Path::new("/a/node_modules/b/c.js")) && !in_node_modules(Path::new("/a/b.js")));
    }
}
