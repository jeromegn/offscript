//! One-shot eval frontend inside the metered compiler guest. The response
//! contains interpreter data only. No Wasm module or native fallback crosses
//! back into the host.
use super::*;
use std::io::Write;
use std::sync::Arc;

pub(super) fn emit(names: Names, input: &[u8], mut out: impl Write) -> Result<()> {
    let (request, base): (DynamicRequest, u32) = postcard::from_bytes(input)?;
    ensure!(
        request.data_start >= names.start && request.data_start.is_multiple_of(4),
        "invalid eval placement"
    );
    let compiled = compile(names, request, base);
    let (header, entries, data, source) = match compiled {
        Ok(record) => record,
        Err(error) => {
            let status = if error.is::<direct::Syntax>() {
                1u32
            } else {
                2
            };
            out.write_all(&status.to_le_bytes())?;
            return Ok(());
        }
    };
    out.write_all(header.map(u32::to_le_bytes).as_flattened())?;
    out.write_all(entries.as_flattened())?;
    out.write_all(&data)?;
    out.write_all(source.as_bytes())?;
    Ok(())
}

// Each name is a range in the returned data segment. Write its address
// and byte length together, without sending another copy of the spelling.
type Record = ([u32; 6], Vec<[u8; 4]>, Vec<u8>, String);

fn compile(names: Names, request: DynamicRequest, base: u32) -> Result<Record> {
    use DynamicKind::*;
    use direct::EvalCode;
    let (source, display, mode) = match request.kind {
        Eval | DirectEval => {
            let direct = request.kind == DirectEval;
            let mode = EvalCode::Sandbox {
                direct,
                function: direct && request.in_function,
                parameters: direct && request.in_parameter_expressions,
                private_names: &request.parameters,
            };
            (request.body, None, mode)
        }
        kind @ (Function | Generator | AsyncFunction | AsyncGenerator) => {
            let prefix = kind.prefix();
            let params = request.parameters.as_str();
            let body = request.body.as_str();
            // As in CreateDynamicFunction, parsing the combined expression
            // alone would let one argument close another's syntax.
            crate::early_errors::function(&format!("({prefix} ({params}\n) {{\n}})"), kind)
                .map_err(direct::Syntax)?;
            crate::early_errors::function(&format!("({prefix} () {{\n{body}\n}})"), kind)
                .map_err(direct::Syntax)?;
            let parsed = format!("({prefix} ({params}\n) {{\n{body}\n}})");
            let shown = format!("({prefix} anonymous({params}\n) {{\n{body}\n}})");
            (parsed, Some(shown), EvalCode::SandboxConstructor)
        }
        _ => bail!("unsupported sandbox request"),
    };

    let prepared = if let EvalCode::Sandbox { direct, .. } = mode {
        let private_names: Vec<_> = request
            .parameters
            .lines()
            .filter(|s| !s.is_empty())
            .collect();
        let context = if direct {
            crate::early_errors::Context {
                strict: request.strict_caller,
                new_target: request.has_new_target,
                super_property: request.in_method,
                super_call: request.in_derived_constructor,
                no_arguments: request.in_field_initializer,
                forbid_arguments_var: request.in_parameters,
                private_names: &private_names,
            }
        } else {
            Default::default()
        };
        direct::prepare_sandbox_eval(&source, context, direct && request.in_with)?
    } else {
        direct::prepare_standalone(&source)?
    };
    let mut module = WatModule::new();
    module.shared_data_lookups.push(Arc::new(names));
    // The guest owns this deserialized list and is discarded after one
    // request. Move keys directly instead of retaining a compiler cache.
    if !request.names.is_empty() {
        let offsets: tarnik_ast::DataOffsets = Arc::unwrap_or_clone(request.names)
            .into_iter()
            .map(|(offset, spelling)| (spelling, offset as usize))
            .collect();
        module.shared_data_offsets.push(Arc::new(offsets));
    }
    module.data_offset = request.data_start as usize;
    module.stage_compact_packed_data();
    module.unit_lazy_sites = Some(Vec::new());
    let mut translator = WasmTranslator::new(Interner::default(), module);
    let shown = display.as_deref().map(|text| jawsm::ShownSource {
        text,
        at: (2 + request.kind.prefix().len()) as u32,
        inserted: "anonymous".len() as u32,
    });
    let record = direct::emit_showing(
        prepared,
        &mut translator,
        &source,
        jawsm::script_identity(&source),
        u32::MAX,
        base,
        0,
        shown,
        mode,
    )?
    .context("eval requires a native compiler")?;
    let (data, names) = translator.module.take_packed_data();
    let header = [
        0,
        record.root,
        record.directory.try_into()?,
        record.count.try_into()?,
        data.len().try_into()?,
        names.len().try_into()?,
    ];
    let mut entries = Vec::with_capacity(names.len() * 2);
    for (address, text) in names {
        entries.push(u32::try_from(address)?.to_le_bytes());
        entries.push(u32::try_from(text.len())?.to_le_bytes());
    }
    Ok((header, entries, data, display.unwrap_or(source)))
}
