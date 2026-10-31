//! Incremental synchronous JavaScript evaluation in one Wasmtime store.
//! Cells share GC globals, exception tags and canonical literal addresses.
use anyhow::{Context, Result, ensure};
use boa_ast::scope::Scope;
use boa_interner::Interner;
use boa_parser::{Parser, Source};
use jawsm::WasmTranslator;
use std::collections::HashMap;
use tarnik_ast::{WasmType as T, WatInstruction as W, WatModule};
use wasmtime::{Engine, Extern, Instance, Module, Store, Val};

pub struct Repl {
    engine: Engine,
    store: Store<crate::host::Host>,
    shared: HashMap<String, Extern>,
    literals: Vec<(usize, Vec<u8>)>,
    next_data: usize,
    cells: usize,
}

fn options() -> crate::JavascriptOptions {
    crate::JavascriptOptions {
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
        let first = self.shared.is_empty();
        let literals = self.literals.clone();
        let next_data = self.next_data;
        let cell_number = self.cells;
        let Cell {
            artifact,
            strings,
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
                    compile_cell(source, first, literals, next_data, cell_number)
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
                        || name.starts_with("$fs_field_shape_")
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
    minimum: i32,
    scratch: i32,
    index: i32,
    global_types: HashMap<String, String>,
    tags: Vec<(String, String)>,
}

fn compile_cell(
    source: &str,
    first: bool,
    literals: Vec<(usize, Vec<u8>)>,
    next_data: usize,
    cell_number: usize,
) -> Result<Cell> {
    let mut module = jawsm::wasm::generate_module();
    if !first {
        ensure!(
            module.data.iter().all(|entry| literals.contains(entry)),
            "REPL runtime literal layout changed"
        );
        module.data = literals;
        module.data_offsets = module
            .data
            .iter()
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
            include_str!("../vendor/jawsm/prepend.js"),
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
    let mut interner = Interner::default();
    let mut scripts = Vec::new();
    for source in &sources {
        scripts.push(
            Parser::new(Source::from_bytes(*source))
                .parse_script(&Scope::default(), &mut interner)
                .map_err(|e| anyhow::anyhow!("JavaScript parse: {e}"))?,
        );
    }
    let mut translator = WasmTranslator::new(interner, module);
    translator.tagged_template_namespace = format!("repl_{cell_number}");
    for (script, source) in scripts.iter().zip(&sources) {
        crate::syntax_support::check(script, &translator.interner)?;
        // Functions defined in a cell print their own text later, from the
        // text registered here.
        crate::backend::translate_script(
            &mut translator,
            script,
            source,
            !crate::backend::is_runtime_source(source),
        )?;
    }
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
    let mut minimum = 0;
    let mut scratch = 0;
    let mut index = 0;
    let mut global_types = HashMap::new();
    let mut tags = vec![];
    let artifact =
        crate::backend::finish_with_module(translator, options(), |module: &mut WatModule| {
            minimum = module.memories["$memory"].0;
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
                let stubs: Vec<(String, String)> = module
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
                            name: Some(import),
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
        strings,
        minimum,
        scratch,
        index,
        global_types,
        tags,
    })
}
