//! Diagnostic for the embedded Intl guest. Run on the checked-in image or
//! on an earlier revision's image. See docs/intl-cold.md.
use anyhow::{Context, Result, ensure};
use std::convert::Infallible;
use std::path::Path;
use std::time::Instant;
use wasm_encoder::reencode::{self, Reencode, RoundtripReencoder};
use wasm_encoder::{CodeSection, Instruction};
use wasmparser::{Parser, Payload, TypeRef};
use wasmtime::{Caller, Engine, Linker, Memory, Module, Store};

#[allow(dead_code)]
#[path = "../src/intl_partition.rs"]
mod intl_partition;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() >= 2,
        "usage: intl_guest_probe GUEST.wasm compile|trace|decode|split|batch [args]"
    );
    let mut bytes = std::fs::read(&args[0])?;
    let mut config = ferroscript::runtime_config();
    for argument in &args[2..] {
        match argument.as_str() {
            "--serial" => {
                config.parallel_compilation(false);
            }
            "--no-inline" => {
                config.compiler_inlining(wasmtime::Inlining::No);
            }
            "--unoptimized" => {
                config.cranelift_opt_level(wasmtime::OptLevel::None);
            }
            "--size" => {
                config.cranelift_opt_level(wasmtime::OptLevel::SpeedAndSize);
            }
            _ => {}
        }
    }
    if args[1] == "split" {
        let directory = Path::new(args.get(2).context("expected output directory")?);
        std::fs::create_dir_all(directory)?;
        let (owners, calls) = intl_partition::plan(&bytes)?;
        for (part, &name) in intl_partition::NAMES.iter().enumerate() {
            let bytes = intl_partition::module(&bytes, part, &owners, &calls)?;
            std::fs::write(directory.join(format!("{name}.wasm")), bytes)?;
        }
        return Ok(());
    }
    if args[1] == "batch" {
        let parts = u16::from_str_radix(args.get(2).context("expected a hexadecimal part mask")?, 16)?;
        ensure!(parts & !intl_partition::ALL == 0, "unknown Intl part in mask");
        let path = args.get(3).context("expected output file")?;
        let (owners, calls) = intl_partition::plan(&bytes)?;
        std::fs::write(path, intl_partition::fused(&bytes, parts, &owners, &calls)?)?;
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--classes") {
        log::set_logger(&CompilerLogger).map_err(|error| anyhow::anyhow!("{error}"))?;
        log::set_max_level(log::LevelFilter::Debug);
    }
    let engine = Engine::new(&config).map_err(wasm_error)?;
    let functions = function_sizes(&bytes)?;
    println!("{} bytes, {} Wasm bodies", bytes.len(), functions.len());
    if args.iter().any(|arg| arg == "--classes") {
        println!("bodies {functions:?}");
        let imports = Parser::new(0)
            .parse_all(&bytes)
            .find_map(|payload| match payload.ok()? {
                Payload::ImportSection(section) => Some(
                    section
                        .into_imports()
                        .flatten()
                        .filter(|i| matches!(i.ty, TypeRef::Func(_)))
                        .count(),
                ),
                _ => None,
            })
            .unwrap_or(0);
        println!("imported_functions {imports}");
    }
    if args[1] == "trace" {
        let (instrumented, offset) = instrument(&bytes)?;
        bytes = instrumented;
        let module = Module::new(&engine, &bytes).map_err(wasm_error)?;
        return trace_decimal(&engine, &module, &functions, offset);
    }
    if args[1] == "decode" {
        let module = Module::new(&engine, &bytes).map_err(wasm_error)?;
        return trace_decimal(&engine, &module, &functions, 0);
    }
    ensure!(args[1] == "compile", "unknown mode: {}", args[1]);
    let started = Instant::now();
    Module::validate(&engine, &bytes).map_err(wasm_error)?;
    println!("validate_ms {:.6}", elapsed_ms(started));

    let mut builder = wasmtime::CodeBuilder::new(&engine);
    builder
        .wasm_binary(bytes.as_slice(), None)
        .map_err(wasm_error)?;
    let started = Instant::now();
    let native = builder.compile_module_serialized().map_err(wasm_error)?;
    println!("compile_ms {:.6}", elapsed_ms(started));
    println!("native_bytes {}", native.len());
    if let Some(path) = args
        .iter()
        .find_map(|flag| flag.strip_prefix("--native-out="))
    {
        std::fs::write(path, &native)?;
    }
    Ok(())
}

struct CompilerLogger;
impl log::Log for CompilerLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() == log::Level::Debug && metadata.target().ends_with("::compiler")
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("{}", record.args());
        }
    }
    fn flush(&self) {}
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn wasm_error(error: wasmtime::Error) -> anyhow::Error {
    anyhow::anyhow!("{error:#}")
}

fn function_sizes(bytes: &[u8]) -> Result<Vec<usize>> {
    Parser::new(0)
        .parse_all(bytes)
        .filter_map(|payload| match payload {
            Ok(Payload::CodeSectionEntry(body)) => Some(Ok(body.as_bytes().len())),
            Err(err) => Some(Err(err.into())),
            _ => None,
        })
        .collect()
}

// The profile image reports function entry through an existing ABI import.
// No counters or additional branches are present in the shipping guest.
const TRACE_OP: i32 = 99;
struct Coverage {
    locale_import: u32,
    next: u32,
}
impl Reencode for Coverage {
    type Error = Infallible;
    fn parse_function_body(
        &mut self,
        section: &mut CodeSection,
        body: wasmparser::FunctionBody<'_>,
    ) -> Result<(), reencode::Error<Self::Error>> {
        let mut function = RoundtripReencoder.new_function_with_parsed_locals(&body)?;
        for value in [TRACE_OP, self.next as i32, 0, 0, 0] {
            function.instruction(&Instruction::I32Const(value));
        }
        function.instruction(&Instruction::Call(self.locale_import));
        function.instruction(&Instruction::Drop);
        self.next += 1;
        let mut ops = body.get_operators_reader()?;
        while !ops.eof() {
            function.instruction(&RoundtripReencoder.parse_instruction(&mut ops)?);
        }
        section.function(&function);
        Ok(())
    }
}

fn instrument(bytes: &[u8]) -> Result<(Vec<u8>, usize)> {
    let mut locale_import = None;
    let mut imported = 0;
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::ImportSection(section) = payload? {
            for import in section.into_imports() {
                let import = import?;
                if matches!(import.ty, TypeRef::Func(_)) {
                    if import.module == "ferroscript:intl" && import.name == "locale_op" {
                        locale_import = Some(imported);
                    }
                    imported += 1;
                }
            }
        }
    }
    let mut encoder = Coverage {
        locale_import: locale_import.context("Intl locale_op import")?,
        next: 0,
    };
    let mut module = wasm_encoder::Module::new();
    encoder.parse_core_module(&mut module, Parser::new(0), bytes)?;
    Ok((module.finish(), imported as usize))
}

struct Trace {
    entries: Vec<usize>,
    payload: Option<ferroscript_intl_host::Payload>,
    requests: Vec<(u32, String, usize)>,
    decode_begin: Option<(u32, Instant)>,
    decodes: Vec<(u32, u128)>,
}
const IMPORT: &str = "ferroscript:intl";
fn memory(caller: &mut Caller<'_, Trace>) -> Memory {
    caller
        .get_export("ferroscript.intl.memory")
        .unwrap()
        .into_memory()
        .unwrap()
}

fn trace_decimal(engine: &Engine, module: &Module, sizes: &[usize], offset: usize) -> Result<()> {
    let mut linker = Linker::new(engine);
    linker
        .func_wrap(intl_partition::LATE_IMPORT, "dispatch", |op: i32, _: i32| -> wasmtime::Result<i32> {
            Err(wasmtime::format_err!("decimal probe unexpectedly loaded a late operation: {op}"))
        })
        .map_err(wasm_error)?;
    linker
        .func_wrap(
            IMPORT,
            "locale_op",
            |mut caller: Caller<'_, Trace>, op: i32, index: i32, start: i32, _: i32, _: i32| {
                let state = caller.data_mut();
                match op {
                    TRACE_OP => state.entries[index as usize] += 1,
                    98 if start != 0 => state.decode_begin = Some((index as u32, Instant::now())),
                    98 => {
                        let (marker, started) = state.decode_begin.take().unwrap();
                        assert_eq!(marker, index as u32);
                        state.decodes.push((marker, started.elapsed().as_nanos()));
                    }
                    _ => panic!("unexpected locale operation in decimal probe: {op}"),
                }
                0i32
            },
        )
        .map_err(wasm_error)?;
    linker
        .func_wrap(
            IMPORT,
            "data_len",
            |mut caller: Caller<'_, Trace>, marker: i32, ptr: i32, len: i32, flags: i32| {
                let mem = memory(&mut caller);
                let bytes = &mem.data(&caller)[ptr as usize..(ptr + len) as usize];
                let id = std::str::from_utf8(bytes).unwrap().to_owned();
                match ferroscript_intl_host::serve(marker as u32, &id, flags & 1 != 0) {
                    Ok(payload) => {
                        let len = payload.bytes.len();
                        caller.data_mut().payload = Some(payload);
                        caller.data_mut().requests.push((marker as u32, id, len));
                        len as i32
                    }
                    Err(err) => {
                        caller.data_mut().payload = None;
                        err
                    }
                }
            },
        )
        .map_err(wasm_error)?;
    linker
        .func_wrap(
            IMPORT,
            "data_read",
            |mut caller: Caller<'_, Trace>, ptr: i32| {
                if let Some(payload) = caller.data().payload {
                    memory(&mut caller)
                        .write(&mut caller, ptr as usize, payload.bytes)
                        .unwrap();
                }
            },
        )
        .map_err(wasm_error)?;
    linker
        .func_wrap(
            IMPORT,
            "data_checksum",
            |mut caller: Caller<'_, Trace>, ptr: i32| {
                let Some(checksum) = caller.data_mut().payload.take().and_then(|p| p.checksum)
                else {
                    return 0i32;
                };
                memory(&mut caller)
                    .write(&mut caller, ptr as usize, &checksum.to_le_bytes())
                    .unwrap();
                1i32
            },
        )
        .map_err(wasm_error)?;

    let mut store = Store::new(
        engine,
        Trace {
            entries: vec![0; sizes.len()],
            payload: None,
            requests: Vec::new(),
            decode_begin: None,
            decodes: Vec::new(),
        },
    );
    let required = module
        .imports()
        .find_map(|i| match i.ty() {
            wasmtime::ExternType::Memory(ty) => Some(ty),
            _ => None,
        })
        .context("Intl memory import")?;
    let mem = Memory::new(&mut store, required).map_err(wasm_error)?;
    linker
        .define(&mut store, "env", "memory", mem)
        .map_err(wasm_error)?;
    let instance = linker.instantiate(&mut store, module).map_err(wasm_error)?;
    let io = instance
        .get_typed_func::<(), u32>(&mut store, "fs_intl_io")
        .map_err(wasm_error)?;
    let text = instance
        .get_typed_func::<(u32, u32), u32>(&mut store, "fs_intl_text")
        .map_err(wasm_error)?;
    let call = instance
        .get_typed_func::<(u32, u32), i32>(&mut store, "fs_intl_call")
        .map_err(wasm_error)?;
    let output = instance
        .get_typed_func::<(), u32>(&mut store, "fs_intl_output")
        .map_err(wasm_error)?;
    let length = instance
        .get_typed_func::<(), u32>(&mut store, "fs_intl_output_length")
        .map_err(wasm_error)?;
    let base = io.call(&mut store, ()).map_err(wasm_error)? as usize;
    let put = |store: &mut Store<Trace>, slot, value: &str| -> Result<()> {
        let units: Vec<_> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let address = text
            .call(&mut *store, (slot, (units.len() / 2) as u32))
            .map_err(wasm_error)?;
        mem.write(&mut *store, address as usize, &units)?;
        Ok(())
    };
    let count = |store: &Store<Trace>, tag: &str| {
        let entries = &store.data().entries;
        let distinct: Vec<_> = entries
            .iter()
            .enumerate()
            .filter(|&(_, &n)| n != 0)
            .map(|(i, _)| i)
            .collect();
        let bytes: usize = distinct.iter().map(|&i| sizes[i]).sum();
        let calls = entries.iter().sum::<usize>();
        println!(
            "{tag} functions={} bytes={bytes} entries={calls}",
            distinct.len()
        );
        println!(
            "ids {:?}",
            distinct.into_iter().map(|i| i + offset).collect::<Vec<_>>()
        );
        println!("payloads {:?}", store.data().requests);
        if !store.data().decodes.is_empty() {
            println!("decodes_ns {:?}", store.data().decodes);
        }
    };
    put(&mut store, 0, "en-US")?;
    mem.write(&mut store, base, &0f64.to_le_bytes())?;
    store.data_mut().entries.fill(0);
    ensure!(call.call(&mut store, (5, 1)).map_err(wasm_error)? == 2);
    count(&store, "numbering-system");

    for tag in ["decimal-first", "decimal-repeat"] {
        store.data_mut().entries.fill(0);
        store.data_mut().requests.clear();
        store.data_mut().decodes.clear();
        put(&mut store, 0, "en-US-u-nu-latn")?;
        put(&mut store, 1, "1234.5")?;
        // NumberFormat's default standard decimal options (numberCall).
        let operands = [
            0.,
            0.,
            1.,
            0.,
            3.,
            f64::NAN,
            f64::NAN,
            0.,
            1.,
            6.,
            0.,
            0.,
            0.,
            2.,
            0.,
            1.,
            f64::NAN,
            f64::NAN,
        ];
        for (i, value) in operands.iter().enumerate() {
            mem.write(&mut store, base + 8 * i, &f64::to_le_bytes(*value))?;
        }
        ensure!(
            call.call(&mut store, (100, operands.len() as u32))
                .map_err(wasm_error)?
                == 2
        );
        let pointer = output.call(&mut store, ()).map_err(wasm_error)? as usize;
        let units = length.call(&mut store, ()).map_err(wasm_error)? as usize;
        let bytes = &mem.data(&store)[pointer..pointer + 2 * units];
        let text = String::from_utf16(
            &bytes
                .chunks_exact(2)
                .map(|x| u16::from_le_bytes(x.try_into().unwrap()))
                .collect::<Vec<_>>(),
        )?;
        ensure!(text == "1,234.5", "unexpected guest output {text}");
        count(&store, tag);
    }
    Ok(())
}
