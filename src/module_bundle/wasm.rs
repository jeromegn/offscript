//! A bundled core module is an ES module in the same graph as its callers.
//! Export the instance's objects themselves so aliases retain identity and
//! Wasm functions can use the runtime's typed call_ref paths.
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    collections::HashSet,
    fmt::Write as _,
    path::{Path, PathBuf},
};

use crate::web_assembly::MAX_MODULE_BYTES as LIMIT;

/// A compilation's runtime dependencies. Capture the same bytes the
/// checker and portable bundle saw, even if files change during codegen.
#[derive(Default)]
pub struct WasmImports {
    pub(crate) files: Vec<(PathBuf, Vec<u8>)>,
    pub(crate) compact: super::compact::Check,
}

pub(crate) struct Library {
    pub bytes: Vec<u8>,
    pub exports: Vec<String>,
}

pub(crate) fn read(path: &Path) -> Result<Vec<u8>> {
    let bytes = crate::host::bounded_file_read(path, (LIMIT + 1) as u64)
        .with_context(|| format!("reading {}", path.display()))?;
    ensure!(
        bytes.len() <= LIMIT,
        "{}: WebAssembly module exceeds 8 MiB",
        path.display()
    );
    Ok(bytes)
}

pub(super) fn source(path: &Path, checked: Option<Library>, capture: Option<&mut WasmImports>) -> Result<String> {
    let Library { bytes, exports } = match checked {
        Some(library) => library,
        None => {
            let bytes = read(path)?;
            let exports = crate::modules::wasm_exports(&bytes)?;
            Library { bytes, exports }
        }
    };
    let mut source = String::new();
    let mut imports = String::new();
    for payload in wasmparser_runtime::Parser::new(0).parse_all(&bytes) {
        match payload? {
            wasmparser_runtime::Payload::ImportSection(section) => {
                let mut seen = HashSet::new();
                for item in section.into_imports() {
                    let name = item?.module;
                    if seen.insert(name) {
                        let index = seen.len();
                        let specifier = serde_json::to_string(name)?;
                        writeln!(source, "import * as m{index} from {specifier};")?;
                        write!(imports, "[{specifier}]:m{index},")?;
                    }
                }
                break;
            }
            wasmparser_runtime::Payload::CodeSectionStart { .. } => break,
            _ => {}
        }
    }
    // Portable bundles and the fallback in a standalone executable must
    // also work after the source files have been removed.
    source.push_str("const instance = new WebAssembly.Instance(new WebAssembly.Module(Uint8Array.fromBase64(\"");
    STANDARD.encode_string(&bytes, &mut source);
    writeln!(source, "\")), {{{imports}}});")?;
    for (index, name) in exports.iter().enumerate() {
        let name = serde_json::to_string(name)?;
        writeln!(
            source,
            "const e{index} = instance.exports[{name}]; export {{ e{index} as {name} }};"
        )?;
    }
    if exports.is_empty() {
        source.push_str("export {};");
    }
    if let Some(imports) = capture {
        imports.files.push((path.to_owned(), bytes));
    }
    Ok(source)
}
