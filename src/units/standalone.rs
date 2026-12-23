//! Source-independent Tier 0 for hosts without Wasmtime or a dynamic compiler.
//! A fresh instance runs one classic script. Runtime names keep their canonical
//! addresses, so the complete script can be placed once without relocations.
use super::*;
use crate::tier0::direct;
mod bridge;
mod evaluation;
mod project;

/// A sorted index into one buffer, instead of a separate allocation for every
/// runtime string on every visit. Each entry stores a range and Wasm address.
#[derive(Debug, Serialize, Deserialize)]
struct Names {
    start: u32,
    entries: Vec<(u32, u32, u32)>,
    bytes: Vec<u8>,
}

impl tarnik_ast::SharedDataLookup for Names {
    fn offset(&self, key: &[u8]) -> Option<usize> {
        let at = self
            .entries
            .binary_search_by(|&(lo, hi, _)| self.bytes[lo as usize..hi as usize].cmp(key))
            .ok()?;
        Some(self.entries[at].2 as usize)
    }
}

/// Build a fixed interpreter with just the entry points used by the worker.
/// Unlike a linkable runtime, it never needs to export all its functions
/// and globals to future units.
pub fn interpreter(options: crate::JavascriptOptions) -> Result<Vec<u8>> {
    build_interpreter(options, false, false)
}

/// Projects pass request bodies, command-line arguments and initial files
/// separately from the bundle. Changing a request only needs a new instance.
pub fn project_interpreter(options: crate::JavascriptOptions) -> Result<Vec<u8>> {
    build_interpreter(options, true, false)
}

/// The restricted SDK only needs a few additional exports for repeated
/// synchronous calls into the same script instance.
pub fn sandbox_interpreter(options: crate::JavascriptOptions) -> Result<Vec<u8>> {
    build_interpreter(options, false, true)
}

fn build_interpreter(
    options: crate::JavascriptOptions,
    project: bool,
    sandbox: bool,
) -> Result<Vec<u8>> {
    let mut state = crate::backend::RuntimeState {
        link_portable_engines: true,
        ..Default::default()
    };
    let mut start = 0;
    let mut translator = baseline(Variant::Script, options)?;
    if project {
        bridge::install(&mut translator)?;
    }
    let runtime = crate::backend::finish_with_partition(
        translator,
        options,
        crate::backend::Partition::Runtime(&mut state),
        |module| {
            // Install the same startup routine, table layout and ABI as the
            // CLI, then trim the linker's exports before encoding.
            start = describe(module, Variant::Script, options, &HashSet::new())?.data_end;
            module.exports.retain(|(name, _, _)| {
                crate::regex_engine::is_engine_export(name)
                    || (project && name == "func/main_loop")
                    || (sandbox
                        && matches!(
                            name.as_str(),
                            "offscript.max_call_depth"
                                | "offscript.microtask_budget"
                                | "global/global_this"
                                | "func/get_property_value_str"
                                | "func/fs_memory_utf16_string"
                                | "func/create_arguments_2"
                                | "func/call_function"
                                | "func/ToString"
                                | "func/fs_dynamic_length"
                                | "func/fs_dynamic_store"
                        ))
                    || matches!(
                        name.as_str(),
                        "memory"
                            | "tag/JSException"
                            | "func/fs_runtime_start"
                            | "func/fs_project_input"
                            | "func/fs_project_bytes"
                            | "func/fs_tier0_script_record"
                            | "func/fs_promise_drain"
                            | "func/fs_script_report_failure"
                            | "global/free_memory_offset"
                            | "global/fs_scratch_end"
                            | "global/fs_unit_data_start"
                            | "global/fs_unit_names"
                            | "global/fs_unit_index_offset"
                            | "global/fs_unit_index_size"
                            | "global/fs_unit_index_count"
                            | "global/fs_tier0_policy_threshold"
                            | "global/fs_tier0_directory"
                            | "global/fs_tier0_count"
                            | "global/fs_tier0_entries"
                    )
            });
            if project && module.get_function("fs_project_bytes").is_some() {
                for name in ["fs_codec_copy_from_memory", "fs_codec_copy_to_memory"] {
                    module.add_export(format!("func/{name}"), "func", format!("${name}"));
                }
            }
            runtime_layout::pack(module);
            Ok(())
        },
    )?;
    Ok(crate::script_sources::custom_section(
        runtime.wasm,
        "offscript.tier0.names",
        &encode_names(start, state.names)?,
    ))
}

pub(super) fn encode_names(start: u32, mut names: Vec<(usize, Vec<u8>)>) -> Result<Vec<u8>> {
    // Match the runtime lookup's last-wins policy for duplicate strings.
    names.reverse();
    names.sort_by(|a, b| a.1.cmp(&b.1));
    names.dedup_by(|a, b| a.1 == b.1);
    let mut entries = Vec::with_capacity(names.len());
    let mut bytes = Vec::new();
    for (address, name) in names {
        let lo = bytes.len().try_into()?;
        bytes.extend_from_slice(&name);
        entries.push((lo, bytes.len().try_into()?, address.try_into()?));
    }
    let names = Names {
        start,
        entries,
        bytes,
    };
    Ok(postcard::to_allocvec(&names)?)
}

/// Stdin consists of the interpreter's trusted name section followed by the
/// UTF-8 editor text or a NUL-prefixed project. Both paths produce a single
/// classic script. No script-supplied bytes are executed by the host.
pub fn prepare(
    input: &[u8],
    compiler: &crate::target::Compiler,
    out: impl std::io::Write,
) -> Result<()> {
    let (names, source) = postcard::take_from_bytes::<Names>(input)?;
    let js = if let Some(payload) = source.strip_prefix(&[0]) {
        project::check(payload)?
    } else {
        compiler
            .check_typescript(
                std::str::from_utf8(source)?,
                crate::target::SCRIPT_DECLARATIONS,
            )?
            .javascript()?
    };
    emit_record(names, js, out)
}

/// The Rust SDK passes a language byte followed by a single script. Type
/// checking and bytecode emission both happen inside the compiler instance.
/// The dispatch helper is ordinary guest code with no host privileges.
pub fn prepare_sandbox(
    input: &[u8],
    compiler: &crate::target::Compiler,
    out: impl std::io::Write,
) -> Result<()> {
    let (names, payload) = postcard::take_from_bytes::<Names>(input)?;
    let (language, source) = payload.split_first().context("missing script language")?;
    let source = std::str::from_utf8(source)?;
    let mut js = match language {
        0 => source.to_owned(),
        1 => compiler
            .check_typescript(source, crate::target::SCRIPT_DECLARATIONS)?
            .javascript()?,
        _ => anyhow::bail!("unknown script language"),
    };
    js.push_str(concat!("\n;\n", include_str!("../sandbox/dispatch.js")));
    emit_record(names, js, out)
}

/// Only published apps use dynamic JavaScript. A separate entry point lets
/// the Wasm linker omit the TypeScript checker and its bundled libraries.
pub fn prepare_sandbox_eval(input: &[u8], out: impl std::io::Write) -> Result<()> {
    let (names, payload) = postcard::take_from_bytes::<Names>(input)?;
    let request = payload
        .strip_prefix(&[2])
        .context("expected eval request")?;
    evaluation::emit(names, request, out)
}

fn emit_record(names: Names, js: String, mut out: impl std::io::Write) -> Result<()> {
    let prepared = direct::prepare_standalone(&js)?;
    let start = names.start;
    let mut module = WatModule::new();
    module.shared_data_lookups.push(std::sync::Arc::new(names));
    module.data_offset = start as usize;
    module.stage_compact_packed_data();
    module.unit_lazy_sites = Some(Vec::new());
    let mut translator = WasmTranslator::new(Interner::default(), module);
    let identity = jawsm::script_identity(&js);
    let record = direct::emit(prepared, &mut translator, &js, identity, u32::MAX, 0, 0)?
        .context("This script requires the Offscript CLI.")?;
    let (data, names) = translator.module.take_packed_data();
    // Compact objects store property names by address. Object.keys and
    // JSON.stringify use this reverse index to recover their UTF-16 lengths.
    // take_packed_data already sorts these entries in address order.
    let table = jawsm::generate_data_string(&names);
    // Computed keys also need to map the UTF-16 spelling to the same address.
    let index = crate::lookups::string_index(&names)?;
    let names_start = start + u32::try_from(data.len())?;
    // The worker writes the data segment before initializing the runtime.
    let header = [
        start,
        record.root,
        record.directory.try_into()?,
        record.count.try_into()?,
        (data.len() + table.len() + index.len()).try_into()?,
        SCRATCH_BYTES as u32,
        names_start,
        names_start + u32::try_from(table.len())?,
        (index.len() / 8).try_into()?,
        names.len().try_into()?,
        identity.0 as u32,
        (identity.0 >> 32) as u32,
    ]
    .map(u32::to_le_bytes);
    out.write_all(header.as_flattened())?;
    out.write_all(&data)?;
    out.write_all(&table)?;
    out.write_all(&index)?;
    out.write_all(js.as_bytes())?;
    Ok(())
}
