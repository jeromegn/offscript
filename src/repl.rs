//! Incremental synchronous JavaScript evaluation in one Wasmtime store.
//! Cells share GC globals, exception tags and canonical literal addresses.
use anyhow::{Context, Result, ensure};
use jawsm::WasmTranslator;
use std::collections::{BTreeSet, HashMap};
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};
use wasmtime::{Engine, Extern, Instance, Module, Store, Val};

/// Globals of jawsm's constructor field-run caches (`oxc_cached_run`), named
/// `$fs_field_{what}_{cell namespace}_{n}`. Each cell owns its own.
const FIELD_RUN_CACHES: [&str; 6] = [
    "$fs_field_initial_",
    "$fs_field_final_",
    "$fs_field_prototype_",
    "$fs_field_epoch_",
    "$fs_field_state_",
    "$fs_field_misses_",
];

pub struct Repl {
    engine: Engine,
    store: Store<crate::host::Host>,
    shared: HashMap<String, Extern>,
    literals: Vec<(usize, Vec<u8>)>,
    raw_data: BTreeSet<usize>,
    next_data: usize,
    cells: usize,
}

fn options() -> crate::JavascriptOptions {
    crate::JavascriptOptions {
        text_codecs: true,
        web_exceptions: true,
        web_base64: true,
        web_events: None,
        web_abort: None,
        web_clone: true,
        web_url: true,
        web_url_pattern: true,
        web_streams: true,
        web_global_events: None,
        web_timers: None,
        web_performance: None,
        web_navigator: None,
        web_messaging: None,
        web_headers: None,
        web_blob: None,
        web_form_data: None,
        web_fetch: None,
        web_crypto: true,
        web_fetch_browser_rules: false,
        host_fetch: false,
        web_compression: None,
        web_linking: crate::WebLinking::Names,
        web_assembly: None,
        node_compat: false,
        http_guest: false,
        optimize_bindings: false,
        optimize_numbers: false,
        optimize_additions: false,
        optimize_lookups: false,
        optimize_forwarding: false,
        optimize_constants: false,
        optimize_empty_arguments: false,
        optimize_strings: false,
        optimize_function_tables: false,
        optimize_call_arguments: false,
        optimize_properties: false,
        // Later cells share the first cell's engine and are not known yet.
        regexp_engine: crate::RegExpEngine::Always,
        normalizer: crate::Normalizer::Always,
    }
}

impl Repl {
    /// Number of cells whose execution began, including cells that threw.
    pub fn evaluated_cells(&self) -> usize {
        self.cells.saturating_sub(1)
    }

    pub fn new(initial_heap_bytes: Option<u64>) -> Result<Self> {
        let mut config = crate::runtime_config();
        config.consume_fuel(true);
        if let Some(bytes) = initial_heap_bytes {
            config.gc_heap_initial_size(bytes);
        }
        let engine = Engine::new(&config).map_err(wasm_error)?;
        let mut store = Store::new(&engine, crate::host::Host::default());
        crate::host::configure_gc_heap(&mut store);
        let mut repl = Self {
            engine,
            store,
            shared: HashMap::new(),
            literals: vec![],
            raw_data: BTreeSet::new(),
            next_data: 0,
            cells: 0,
        };
        repl.evaluate_inner("")?;
        Ok(repl)
    }

    pub fn evaluate(&mut self, source: &str) -> Result<String> {
        let result = self.evaluate_inner(source);
        let output = String::from_utf8(std::mem::take(&mut self.store.data_mut().stdout))?;
        result.with_context(|| {
            format!(
                "REPL cell failed{}",
                if output.is_empty() {
                    String::new()
                } else {
                    format!("; output: {output}")
                }
            )
        })?;
        Ok(output)
    }

    fn evaluate_inner(&mut self, source: &str) -> Result<()> {
        crate::early_errors::script(source)?;
        let first = self.shared.is_empty();
        let literals = self.literals.clone();
        let raw_data = self.raw_data.clone();
        let next_data = self.next_data;
        let cell_number = self.cells;
        let Cell {
            artifact,
            strings,
            raw_data: next_raw_data,
            minimum,
            scratch,
            index,
            global_types,
            tags,
        } = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("repl-compiler".into())
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, move || {
                    compile_cell(source, first, literals, raw_data, next_data, cell_number)
                })?
                .join()
                .map_err(|panic| {
                    let message = panic
                        .downcast_ref::<String>()
                        .map(String::as_str)
                        .or_else(|| panic.downcast_ref::<&str>().copied())
                        .unwrap_or("unknown compiler panic");
                    anyhow::anyhow!("REPL compilation failed: {message}")
                })?
        })?;
        let mut wat = artifact.wat;
        if !first {
            // Global initializers can span lines. Replace entire declarations with imports;
            // literal data remains active in the common memory at stable addresses.
            let mut lines = vec![];
            let mut skipped_depth = 0i32;
            for line in wat.lines() {
                let depth = line.bytes().fold(0i32, |depth, byte| {
                    depth
                        + match byte {
                            b'(' => 1,
                            b')' => -1,
                            _ => 0,
                        }
                });
                if skipped_depth > 0 {
                    skipped_depth += depth;
                    continue;
                }
                let trim = line.trim();
                if trim.starts_with("(global $") {
                    let name = trim.split_whitespace().nth(1).unwrap();
                    if (name.starts_with("$fs_template_site_")
                        || name.starts_with("$fs_regexp_site_")
                        || name.starts_with("$fs_new_site_")
                        || name.starts_with(jawsm::CLASS_SELF_PREFIX)
                        || name.starts_with("$fs_field_shape_")
                        // Constructor field-run caches (jawsm `oxc_cached_run`),
                        // named per cell; not the runtime's shared `$fs_field_caches`.
                        || FIELD_RUN_CACHES.iter().any(|prefix| name.starts_with(prefix))
                        || name.starts_with(crate::global_records::RECORD_PREFIX))
                        && !self.shared.contains_key(name)
                    {
                        // Each new cell owns its fresh literal/construction
                        // caches and the global records of names it reads first.
                        // Older closures retain their defining instance's caches.
                        lines.push(line.to_owned());
                    } else {
                        skipped_depth = depth;
                        let ty = global_types.get(name).context("unrecognized REPL global")?;
                        lines.push(format!("(import \"repl\" \"{name}\" (global {name} {ty}))"));
                    }
                } else if trim.starts_with("(memory $memory ") {
                    lines.push("(import \"repl\" \"memory\" (memory $memory 1))".into());
                } else if let Some(engine) = crate::regex_engine::ENGINES
                    .iter()
                    .find(|engine| trim.starts_with(&format!("(memory ${} ", engine.memory_name)))
                {
                    // Every cell matches and normalizes with the first cell's engines.
                    lines.push(format!(
                        "(import \"repl\" \"{}\" (memory ${} 0))",
                        engine.memory_export, engine.memory_name
                    ));
                } else if let Some((name, ty)) = tags
                    .iter()
                    .find(|(name, _)| trim.starts_with(&format!("(tag {name} ")))
                {
                    lines.push(format!(
                        "(import \"repl\" \"{name}\" (tag {name} (type {ty})))"
                    ));
                } else {
                    lines.push(line.to_owned());
                }
            }
            ensure!(skipped_depth == 0, "unclosed REPL global declaration");
            // WAT requires imports before function/global definitions.
            let mut imports = vec![];
            let mut rest = vec![];
            for line in lines {
                if line.starts_with("(import \"repl\"") {
                    imports.push(line);
                } else {
                    rest.push(line);
                }
            }
            let at = rest
                .iter()
                .position(|l| l.trim() == "(module")
                .context("missing module")?
                + 1;
            rest.splice(at..at, imports);
            wat = rest.join("\n");
        }
        let module = if first {
            let linked = crate::regex_engine::link_shared(wat::parse_str(&wat)?)?;
            Module::new(&self.engine, linked).map_err(wasm_error)?
        } else {
            Module::new(&self.engine, wat).map_err(wasm_error)?
        };
        let mut linker = crate::host::linker(&self.engine).map_err(wasm_error)?;
        if !first {
            let memory = self.shared["memory"].clone().into_memory().unwrap();
            let size = memory.size(&self.store);
            if size < minimum as u64 {
                memory
                    .grow(&mut self.store, minimum as u64 - size)
                    .map_err(wasm_error)?;
            }
            for (name, value) in &self.shared {
                linker
                    .define(&self.store, "repl", name, value.clone())
                    .map_err(wasm_error)?;
            }
        }
        self.store
            .set_fuel(crate::host::FUEL_LIMIT)
            .map_err(wasm_error)?;
        let instance = linker
            .instantiate(&mut self.store, &module)
            .map_err(wasm_error)?;
        if first {
            self.capture(&instance);
        }
        for (name, value) in [
            ("$free_memory_offset", scratch),
            ("$data_offsets_offset", index),
        ] {
            self.shared[name]
                .clone()
                .into_global()
                .unwrap()
                .set(&mut self.store, Val::I32(value))
                .map_err(wasm_error)?;
        }
        self.literals = strings;
        self.raw_data = next_raw_data;
        self.next_data = minimum as usize * 65536;
        self.cells += 1;
        let run = instance
            .get_typed_func::<(), i32>(&mut self.store, "wasi:cli/run@0.2.1#run")
            .map_err(wasm_error)?;
        ensure!(
            run.call(&mut self.store, ()).map_err(wasm_error)? == 0,
            "REPL guest failed"
        );
        Ok(())
    }
    fn capture(&mut self, instance: &Instance) {
        for export in instance.exports(&mut self.store) {
            if export.name() == "memory" || crate::regex_engine::is_engine_export(export.name()) {
                self.shared.insert(export.name().into(), export.into_extern());
            } else if let Some(name) = export.name().strip_prefix("repl:") {
                self.shared.insert(name.into(), export.into_extern());
            }
        }
    }
}

fn wasm_error(error: wasmtime::Error) -> anyhow::Error {
    anyhow::anyhow!("{error:#}")
}

struct Cell {
    artifact: crate::Artifact,
    strings: Vec<(usize, Vec<u8>)>,
    raw_data: BTreeSet<usize>,
    minimum: i32,
    scratch: i32,
    index: i32,
    global_types: HashMap<String, String>,
    tags: Vec<(tarnik_ast::Name, tarnik_ast::Name)>,
}

fn compile_cell(
    source: &str,
    first: bool,
    literals: Vec<(usize, Vec<u8>)>,
    raw_data: BTreeSet<usize>,
    next_data: usize,
    cell_number: usize,
) -> Result<Cell> {
    let mut module = jawsm::wasm::generate_module();
    // REPL cells never enable Node compatibility (see `node_compat: false`
    // above). Strip its natives before `ecmascript::install` so it does not
    // emit `__es` aliases that call them.
    crate::node_compat::configure(&mut module, false)?;
    if !first {
        ensure!(
            module.data.iter().all(|entry| literals.contains(entry)),
            "REPL runtime literal layout changed"
        );
        module.data = literals.into();
        module.raw_data = raw_data;
        module.data_offsets = module
            .data
            .iter()
            .filter(|(offset, _)| module.is_name(*offset))
            .map(|(offset, data)| (data.clone(), *offset))
            .collect();
        module.data_offset = next_data;
    }
    // Hoisting emits `var name = undefined` at scope entry. A subsequent
    // script shares its global scope, so that declaration must leave an
    // existing var/function value intact (its explicit initializer still runs).
    module
        .get_function_mut("declare_variable")
        .unwrap()
        .add_local_exact("$existing", T::I32);
    module
        .get_function_mut("declare_variable")
        .unwrap()
        .prepend_instructions(vec![
            W::local_get("$var_flag"),
            W::i32_const(4),
            W::I32Eq,
            W::r#if(
                vec![
                    W::local_get("$scope"),
                    W::local_get("$name"),
                    W::call("$variablemap_get"),
                    W::local_set("$existing"),
                    W::local_get("$existing"),
                    W::i32_const(0),
                    W::I32GeS,
                    W::r#if(
                        vec![
                            W::local_get("$scope"),
                            W::local_get("$existing"),
                            W::call("$fs_scope_flags"),
                            W::i32_const(4 | 8 | 16),
                            W::I32And,
                            W::r#if(vec![W::r#return()], None),
                        ],
                        None,
                    ),
                ],
                None,
            ),
        ]);
    let mut sources = Vec::new();
    if first {
        sources.extend([
            include_str!("../crates/wasm-runtime/prepend.js"),
            include_str!("javascript.js"),
            crate::ecmascript::SOURCE,
            include_str!("iterables.js"),
            include_str!("collections.js"),
            // Later cells are not known yet, so the REPL always has Temporal
            // (docs/temporal.md); they share the first cell's engine.
            crate::temporal::SOURCE,
        ]);
    }
    sources.extend([source, "__fsDrain();"]);
    let arena = oxc_allocator::Allocator::default();
    // Validate every cell/prelude before emitting IR; syntax stays compile-local.
    let mut scripts = sources.iter().map(|source| {
        let runtime = crate::backend::is_runtime_source(source);
        let script = if runtime {
            crate::oxc_native::Script::prepare_runtime(&arena, source)
        } else {
            crate::oxc_native::Script::prepare(&arena, source)
        }?;
        script.ok_or_else(|| anyhow::anyhow!("JavaScript parse: unsupported REPL syntax"))
    }).collect::<Result<Vec<_>>>()?;
    let mut translator = WasmTranslator::new(Default::default(), module);
    translator.data_literal_text_keys = true;
    translator.tagged_template_namespace = format!("repl_{cell_number}");
    for script in &mut scripts {
        // User functions retain their cell's original source for reflection.
        script.translate(&mut translator, &arena)?;
    }
    drop(scripts);
    drop(arena);
    ensure!(
        translator.async_functions.is_empty()
            && translator.generator_functions.is_empty()
            && translator.async_generator_functions.is_empty(),
        "REPL cells currently support synchronous functions; async functions and generators are unsupported"
    );
    crate::javascript::install(&mut translator)?;
    crate::ecmascript::install(&mut translator, false)?;
    if !first {
        // Define helpers to retain a consistent canonical GC type group, but
        // keep existing library closures and objects installed in the shared scope.
        translator.function_stack.last_mut().unwrap().body.borrow_mut()
            .retain(|i| !matches!(i, W::Call(name) if name == "$fs_js_install" || name == "$fs_collection_install"));
        let run = translator.module.get_function_mut("outer_init").unwrap();
        for instruction in run.body.borrow_mut().iter_mut() {
            if let W::Try { try_block, .. } = instruction {
                try_block
                    .borrow_mut()
                    .retain(|i| !matches!(i, W::Call(name) if name == "$install_globals"));
            }
        }
    }
    // Keep literal addresses canonical, excluding the metadata/scratch storage
    // appended during finalization. Future cells start after this one's memory.
    let strings = translator.module.data.clone();
    let raw_data = translator.module.raw_data.clone();
    let mut minimum = 0;
    let mut scratch = 0;
    let mut index = 0;
    let mut global_types = HashMap::new();
    let mut tags = vec![];
    let artifact =
        crate::backend::finish_with_module(translator, options(), |module: &mut WatModule| {
            minimum = module.memories[tarnik_ast::NameText::new("$memory")].0;
            for (name, out) in [
                ("$free_memory_offset", &mut scratch),
                ("$data_offsets_offset", &mut index),
            ] {
                let global = module
                    .globals
                    .get_mut(name)
                    .context("missing REPL metadata")?;
                let W::I32Const(n) = global.init[0] else {
                    anyhow::bail!("unexpected REPL metadata")
                };
                *out = n;
                global.mutable = true;
            }
            for (name, global) in &module.globals {
                let ty = if global.mutable {
                    format!("(mut {})", global.ty)
                } else {
                    global.ty.to_string()
                };
                global_types.insert(name.clone(), ty);
            }
            for name in module.globals.keys().cloned().collect::<Vec<_>>() {
                module.add_export(format!("repl:{name}"), "global", name);
            }
            tags = module
                .tags
                .iter()
                .map(|(name, ty)| (name.clone(), ty.clone()))
                .collect();
            for (name, _) in &tags {
                module.add_export(format!("repl:{name}"), "tag", name);
            }
            if !first {
                // Later cells call the first cell's linked engine: each stub
                // forwards to an import of the first cell's stub export.
                let stubs: Vec<(String, tarnik_ast::Name)> = module
                    .exports
                    .iter()
                    .filter(|(name, kind, _)| {
                        kind == "func" && crate::regex_engine::is_engine_export(name)
                    })
                    .map(|(name, _, internal)| (name.clone(), internal.clone()))
                    .collect();
                for (export, internal) in stubs {
                    let import = format!("{internal}_shared");
                    let function = module.get_function_mut(&internal).context("regex engine stub")?;
                    let params = function.params.clone();
                    let result = function.results.first().cloned();
                    let mut body: Vec<W> = params
                        .iter()
                        .map(|(name, _)| W::local_get(name.clone().unwrap()))
                        .collect();
                    body.push(W::call(import.clone()));
                    *function.body.borrow_mut() = body;
                    module.add_import(
                        "repl",
                        export,
                        T::Func {
                            name: Some(import.into()),
                            signature: Box::new(tarnik_ast::Signature {
                                params: params.into_iter().map(|(_, ty)| (None, ty)).collect(),
                                result,
                            }),
                        },
                    );
                }
            }
            Ok(())
        })?;
    Ok(Cell {
        artifact,
        strings: strings.into_iter().collect(),
        raw_data,
        minimum,
        scratch,
        index,
        global_types,
        tags,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A later cell keeps old data segments to preserve their addresses, but
    /// only UTF-16 strings belong in its reverse-lookup name table.
    #[test]
    fn encoded_literals_remain_raw_across_cells() {
        fn check_names(cell: &Cell) {
            let index = cell.index as usize;
            for payload in wasmparser::Parser::new(0).parse_all(&cell.artifact.wasm) {
                let wasmparser::Payload::DataSection(section) = payload.unwrap() else { continue };
                for segment in section {
                    let segment = segment.unwrap();
                    let wasmparser::DataKind::Active { offset_expr, .. } = segment.kind else { continue };
                    let wasmparser::Operator::I32Const { value } = offset_expr.get_operators_reader().read().unwrap() else { continue };
                    let start = value as usize;
                    if index < start || index >= start + segment.data.len() { continue; }
                    let table = &segment.data[index - start..];
                    let count = u32::from_le_bytes(table[..4].try_into().unwrap()) as usize;
                    for entry in table[4..4 + count * 8].chunks_exact(8) {
                        let offset = u32::from_le_bytes(entry[..4].try_into().unwrap()) as usize;
                        assert!(!cell.raw_data.contains(&offset), "raw encoding registered as a name");
                    }
                    return;
                }
            }
            panic!("missing REPL name table");
        }

        let values = (0..300).map(|value| value.to_string()).collect::<Vec<_>>().join(",");
        let source = format!("var encoded = {{ text: 'retained-é', list: [{values}] }};");
        let mut cell = compile_cell(&source, true, vec![], BTreeSet::new(), 0, 0).unwrap();
        assert!(!cell.raw_data.is_empty());
        check_names(&cell);
        let first_raw = cell.raw_data.clone();
        for (number, source) in [(1, "console.log(encoded.text, encoded.list[299]);"), (2, source.as_str())] {
            cell = compile_cell(source, false, cell.strings, cell.raw_data, cell.minimum as usize * 65536, number).unwrap();
            assert!(first_raw.is_subset(&cell.raw_data));
            check_names(&cell);
        }
    }
}
