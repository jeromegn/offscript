//! Session-local parse cache for immutable TypeScript library declarations.
//! Only files built into tsrs qualify. User and host files, program state,
//! checker results and diagnostics always belong to the current compilation.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tsrs_ast::{SourceFile, SourceFileParseOptions};
use tsrs_compiler::CompilerHost;
use tsrs_contentmapper::{self as cm, Mapper, Project};
use tsrs_core::{P, arena::Region, tspath::Path};

/// A caller-owned session. Clones share the same library files.
#[derive(Clone, Default)]
pub struct LibraryCache(Arc<Mutex<HashMap<SourceFileParseOptions, Entry>>>);

struct Entry {
    file: P<SourceFile>,
    _region: Region,
}

thread_local! {
    static ACTIVE: RefCell<Option<LibraryCache>> = const { RefCell::new(None) };
}

impl LibraryCache {
    /// Reuse libraries during compilations on this thread. Nested scopes
    /// restore their predecessor even when compilation unwinds.
    pub fn scope<R>(&self, work: impl FnOnce() -> R) -> R {
        struct Restore(Option<LibraryCache>);
        impl Drop for Restore {
            fn drop(&mut self) {
                ACTIVE.replace(self.0.take());
            }
        }
        let _restore = Restore(ACTIVE.replace(Some(self.clone())));
        work()
    }
}

pub(crate) fn wrap(host: Arc<dyn CompilerHost>) -> Arc<dyn CompilerHost> {
    match ACTIVE.with_borrow(Clone::clone) {
        Some(cache) => Arc::new(CachedHost { host, cache }),
        None => host,
    }
}

struct CachedHost {
    host: Arc<dyn CompilerHost>,
    cache: LibraryCache,
}

impl CompilerHost for CachedHost {
    fn get_source_file(&self, opts: SourceFileParseOptions) -> Option<P<SourceFile>> {
        // The ES2024 closure uses 69 files. Exclude large opt-ins such as DOM
        // and bound the number of unique paths and parse option combinations.
        const MAX_FILES: usize = 96;
        let Some(text) = tsrs_vfs::bundled::embedded_file(&opts.file_name).filter(|_| {
            opts.file_name.starts_with("bundled:///libs/lib.es")
                || opts.file_name.starts_with("bundled:///libs/lib.decorators")
        }) else {
            return self.host.get_source_file(opts);
        };
        let mut cache = self.cache.0.lock().unwrap();
        if let Some(entry) = cache.get(&opts) {
            return Some(entry.file);
        }
        if cache.len() == MAX_FILES {
            drop(cache);
            return self.host.get_source_file(opts);
        }
        // Follow tsrs_project::parsecache. Parse AND bind in a registered
        // region before publishing a file. Lazily populated fields use
        // enter_owner, so they cannot point into a previous program's region.
        // Each host holds the cache until its program is released. Sharing a
        // file never shares the program's processed-file set or its mapper.
        // Above 256 KiB tsrs gives the initial chunk its own slab and
        // cannot trim it. Grow on demand for large files such as lib.es5.
        let region = Region::new((text.len() * 10 + 4096).min(256 << 10));
        let file = {
            let _scope = region.enter();
            let file = self.host.get_source_file(opts.clone())?;
            tsrs_binder::bind_source_file(file);
            file
        };
        region.trim();
        cache.insert(
            opts,
            Entry {
                file,
                _region: region,
            },
        );
        Some(file)
    }

    fn fs(&self) -> &dyn tsrs_vfs::FS {
        self.host.fs()
    }
    fn default_library_path(&self) -> &str {
        self.host.default_library_path()
    }
    fn get_current_directory(&self) -> &str {
        self.host.get_current_directory()
    }
    fn trace(&self, msg: &'static tsrs_diagnostics::Message, args: &[&dyn std::fmt::Display]) {
        self.host.trace(msg, args);
    }
    fn get_content_mapped_source_files(
        &self,
        opts: SourceFileParseOptions,
        mapper: &Mapper,
    ) -> Result<cm::SourceFiles, cm::Error> {
        self.host.get_content_mapped_source_files(opts, mapper)
    }
    fn content_mapper_project(&self) -> Option<Arc<dyn Project>> {
        self.host.content_mapper_project()
    }
    fn get_resolved_project_reference(
        &self,
        name: &str,
        path: Path,
    ) -> Option<P<tsrs_tsoptions::ParsedCommandLine>> {
        self.host.get_resolved_project_reference(name, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::check_with_host;
    use crate::target::{SCRIPT_DECLARATIONS, on_compiler_thread};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn program_keeps_the_library_region_alive_until_its_last_use() -> anyhow::Result<()> {
        on_compiler_thread("library-owner", |_| {
            let cache = LibraryCache::default();
            let first =
                cache.scope(|| check_with_host("console.log(1)", SCRIPT_DECLARATIONS, true))?;
            let checked =
                cache.scope(|| check_with_host("console.log(2)", SCRIPT_DECLARATIONS, true))?;
            assert!(ACTIVE.with_borrow(Option::is_none));
            let freed = Arc::new(AtomicBool::new(false));
            let flag = freed.clone();
            let entries = cache.0.lock().unwrap();
            let (opts, entry) = entries
                .iter()
                .find(|(opts, _)| opts.file_name.ends_with("lib.es5.d.ts"))
                .unwrap();
            for checked in [&first, &checked] {
                assert!(checked.program.get_source_file(&opts.file_name) == Some(entry.file));
            }
            entry
                ._region
                .on_free(Box::new(move || flag.store(true, Ordering::Relaxed)));
            drop(entries);
            drop(first);
            drop(cache);
            assert!(!freed.load(Ordering::Relaxed));
            checked.javascript()?;
            drop(checked);
            assert!(freed.load(Ordering::Relaxed));
            Ok(())
        })
    }

    fn check_isolation(name: &str) -> anyhow::Result<()> {
        let source = format!("interface Array<T> {{ {name}: number }} console.log([1].{name});");
        check_with_host(&source, SCRIPT_DECLARATIONS, true)?.javascript()?;
        let conflict = check_with_host(
            "interface Array<T> { index: string }",
            SCRIPT_DECLARATIONS,
            true,
        )
        .err()
        .expect("a global merge still changes lib.es5.d.ts");
        assert!(conflict.to_string().contains("RegExpMatchArray"));
        for script in ["[1].left;", "[1].right;"] {
            assert!(check_with_host(script, SCRIPT_DECLARATIONS, true).is_err());
        }
        let source = "const n: number = fromHost;";
        check_with_host(source, "declare const fromHost: number;", true)?;
        assert!(check_with_host(source, "declare const fromHost: string;", true).is_err());
        Ok(())
    }

    #[test]
    fn concurrent_programs_keep_augmentations_and_host_types_local() {
        let cache = LibraryCache::default();
        std::thread::scope(|threads| {
            for name in ["left", "right"] {
                let cache = cache.clone();
                threads.spawn(move || {
                    for _ in 0..2 {
                        on_compiler_thread("library-isolation", |_| {
                            cache.scope(|| check_isolation(name))
                        })
                        .unwrap();
                    }
                });
            }
        });
    }
}
