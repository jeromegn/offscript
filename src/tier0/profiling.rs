//! Source labels for the incoming profile argument of an interpreter frame.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tarnik_ast::{WasmType as T, WatModule};

fn directory() -> Option<&'static Path> {
    static DIRECTORY: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIRECTORY
        .get_or_init(|| {
            if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
                return None;
            }
            std::env::var_os("FERROSCRIPT_TIER0_PROFILE_DIR")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
        })
        .as_deref()
}

pub(crate) fn enabled() -> bool {
    directory().is_some()
}

const ACTIVATION_PAGES: u32 = 17;
const CACHE_ENTRIES: u32 = 2048;
const CACHE_ENTRY_BYTES: u32 = 24;

// The activation table occupies 17 pages (including its unused index zero).
// A profile adds one page to the existing first growth. Only its first 48 KiB
// can be touched: 2048 direct-mapped cache entries of 24 bytes each.
pub(super) fn side_pages() -> u32 {
    ACTIVATION_PAGES + u32::from(enabled())
}

pub(super) fn argument(descriptor: &str) -> String {
    if enabled() {
        format!("{descriptor} call $fs_tier0_profile_token ")
    } else {
        String::new()
    }
}

pub(super) fn install(module: &mut WatModule) {
    if !enabled() {
        return;
    }
    module.add_import(
        "ferroscript:js",
        "tier0_profile_source",
        T::Func {
            name: Some("$fs_tier0_profile_source".into()),
            signature: Box::new(tarnik_ast::Signature {
                params: vec![(None, T::I64); 2],
                result: Some(T::I64),
            }),
        },
    );
    // Key by script hash, length and function start, as dynamic units can
    // release their memory and subsequent units can reuse descriptor addresses.
    // The nonzero token also distinguishes an empty cache entry.
    crate::ecmascript::raw(
        module,
        "fs_tier0_profile_token",
        &[("$descriptor", T::I32)],
        Some(T::I64),
        &[
            ("$header", T::I32),
            ("$entry", T::I32),
            ("$hash", T::I64),
            ("$position", T::I64),
            ("$token", T::I64),
        ],
        &format!("local.get $descriptor i32.const 0 i32.le_s if i64.const 0 return end
         local.get $descriptor local.get $descriptor i32.load offset=8 i32.sub local.set $header
         local.get $header i64.load local.set $hash
         local.get $header i32.load offset=8 i64.extend_i32_u i64.const 32 i64.shl
         local.get $descriptor i32.load i64.extend_i32_u i64.or local.set $position
         global.get $fs_tier0_side i32.const {cache_offset} i32.add
         local.get $descriptor i32.const 2 i32.shr_u i32.const {cache_mask} i32.and i32.const {CACHE_ENTRY_BYTES} i32.mul
         i32.add local.tee $entry i64.load offset=16 local.tee $token
         i64.eqz i32.eqz if
           local.get $entry i64.load local.get $hash i64.eq
           local.get $entry i64.load offset=8 local.get $position i64.eq i32.and
           if local.get $token return end
         end
         local.get $hash local.get $position call $fs_tier0_profile_source local.set $token
         local.get $entry local.get $hash i64.store
         local.get $entry local.get $position i64.store offset=8
         local.get $entry local.get $token i64.store offset=16
         local.get $token",
            cache_offset = ACTIVATION_PAGES << 16,
            cache_mask = CACHE_ENTRIES - 1,
        ),
    );
}

// High word identifies a token in the native frame. Zero ID means the source
// could not be recorded and can still be cached on the guest side.
const TOKEN_TAG: i64 = 0x4653_5430_0000_0000;
const MAX_SOURCES: usize = 65_536;

struct Catalog {
    file: File,
    ids: HashMap<(u64, u32, u32), u32>,
    failed: bool,
}

impl Catalog {
    fn open(directory: &Path) -> std::io::Result<Self> {
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let path = directory.join(format!("tier0-{}.jsonl", std::process::id()));
        let file = options.write(true).create_new(true).open(path)?;
        Ok(Self {
            file,
            ids: HashMap::new(),
            failed: false,
        })
    }

    fn token(&mut self, hash: u64, length: u32, start: u32) -> i64 {
        let key = (hash, length, start);
        if let Some(&id) = self.ids.get(&key) {
            return TOKEN_TAG | i64::from(id);
        }
        if self.failed || self.ids.len() >= MAX_SOURCES {
            return TOKEN_TAG;
        }
        let id = self.ids.len() as u32 + 1;
        let located = crate::script_sources::locate((hash, length), start);
        let (line, column) = located.position.unzip();
        let row = serde_json::json!({
            "id": id, "hash": format!("{hash:016x}"), "length": length, "start": start,
            "url": located.script.as_deref(), "name": located.function,
            "line": line, "column": column,
        });
        let mut bytes = row.to_string();
        bytes.push('\n');
        if let Err(error) = self.file.write_all(bytes.as_bytes()) {
            eprintln!("Tier 0 profile catalog: {error}");
            self.failed = true;
            return TOKEN_TAG;
        }
        self.ids.insert(key, id);
        TOKEN_TAG | i64::from(id)
    }
}

pub(crate) fn link<T: crate::embedding::Host>(
    linker: &mut wasmtime::Linker<T>,
) -> wasmtime::Result<()> {
    let Some(directory) = directory() else {
        return Ok(());
    };
    static CATALOG: OnceLock<Option<Mutex<Catalog>>> = OnceLock::new();
    let catalog = CATALOG.get_or_init(|| match Catalog::open(directory) {
        Ok(catalog) => Some(Mutex::new(catalog)),
        Err(error) => {
            eprintln!("Tier 0 profile catalog in {}: {error}", directory.display());
            None
        }
    });
    linker.func_wrap(
        "ferroscript:js",
        "tier0_profile_source",
        move |hash: i64, position: i64| {
            catalog.as_ref().map_or(TOKEN_TAG, |catalog| {
                let mut catalog = catalog.lock().unwrap_or_else(|error| error.into_inner());
                catalog.token(hash as u64, (position as u64 >> 32) as u32, position as u32)
            })
        },
    )?;
    Ok(())
}
