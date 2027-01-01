//! Data-only indirect-eval expressions. Unsupported contexts keep the dynamic
//! compiler's general path; no parser tree or secondary module is retained.
use super::*;

pub(crate) struct Unit {
    pub data: Vec<u8>,
    pub names: Vec<(u32, Vec<u8>)>,
    pub record: u32,
}

pub(crate) fn emit(source: &str) -> Option<Body> {
    let arena = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&arena, source, oxc_span::SourceType::script())
        .with_options(crate::early_errors::options(Default::default())).parse();
    if !parsed.diagnostics.is_empty() || !parsed.program.directives.is_empty() { return None; }
    let mut statements = parsed.program.body.iter().filter(|s| !matches!(s, Statement::EmptyStatement(_)));
    let Statement::ExpressionStatement(statement) = statements.next()? else { return None; };
    if statements.next().is_some() { return None; }
    let semantic = oxc_semantic::SemanticBuilder::new_compiler().with_stats(crate::early_errors::capacity_stats(source, &arena, parsed.semantic_identifiers)).build(&parsed.program);
    if !semantic.diagnostics.is_empty() { return None; }
    let scopes = semantic.semantic.scoping();
    // Successful expression units have no declarations or closure/native
    // islands. Avoid constructing a script stencil on this frequent eval fast
    // path; any symbol requires the general compiler, as do creations below.
    if !scopes.symbols_is_empty() { return None; }
    let fields = crate::function_catalog::FunctionCatalog::default();
    let builder = oxc_ast::builder::AstBuilder::new(&arena);
    let params = FormalParameters::boxed(Default::default(), FormalParameterKind::FormalParameter,
        oxc_allocator::Vec::new_in(&builder), None, &builder);
    let mut reason = "eval expression";
    let body = emit_body(FunctionInput { statements: None,
        params: &params, body: None, expression: Some(&statement.expression),
        span: statement.span, scope_id: None, private_name: None,
        // Eval has no implicit arguments binding. Read it from the supplied
        // environment, just as an arrow does; this does not create an arrow.
        arrow: true, suspension: 0, constructor: 0, completion: true, plan: false, script: false,
    }, scopes, &fields, &mut reason)?;
    if body.own_scope || !body.creations.is_empty() || !body.islands.is_empty()
        || !body.layouts.is_empty() || !body.templates.is_empty()
        || !body.private_fixups.is_empty() || !body.scope_keys.is_empty()
    { return None; }
    Some(body)
}

pub(crate) fn storage_bound(body: &Body) -> usize {
    body.code.len().next_multiple_of(4)
        + body.names.iter().map(|name| (name.encode_utf16().count() * 2).max(1).next_multiple_of(4)).sum::<usize>()
        + body.strings.iter().map(|text| (text.len() * 2).max(1).next_multiple_of(4)).sum::<usize>()
}

pub(super) fn install(module: &mut WatModule) -> Result<()> {
    module.globals.insert("$fs_tier0_eval_record".into(), tarnik_ast::Global {
        name: "$fs_tier0_eval_record".into(), ty: T::I32, mutable: true, init: vec![W::i32_const(0)],
    });
    crate::ecmascript::raw(module, "fs_tier0_eval", &[], Some(T::Anyref),
        &[("$record", T::I32), ("$strict", T::I32), ("$result", T::Anyref)],
        "global.get $fs_tier0_eval_record local.set $record
         i32.const 0 global.set $fs_tier0_eval_record
         global.get $global_strict_mode local.set $strict
         i32.const 0 global.set $global_strict_mode");
    let entry = module.get_function_mut("fs_tier0_eval").unwrap();
    entry.add_instruction(W::r#try(vec![W::Identifier(crate::allocator::flat_body(
        "local.get $record global.get $global_scope ref.cast (ref $Scope)
         global.get $global_this global.get $fs_empty_js_args i32.const -1 ref.null any
         call $fs_tier0_run local.set $result"))],
        vec![("$JSException".into(), vec![W::local_set("$result"),
            W::local_get("$strict"), W::global_set("$global_strict_mode"),
            W::local_get("$result"), W::throw("$JSException")])], None));
    entry.add_instruction(W::local_get("$strict"));
    entry.add_instruction(W::global_set("$global_strict_mode"));
    entry.add_instruction(W::local_get("$result"));
    module.globals.insert("$fs_tier0_completion".into(), tarnik_ast::Global {
        name: "$fs_tier0_completion".into(), ty: T::Anyref, mutable: true, init: vec![W::ref_null_any()],
    });
    crate::ecmascript::raw(module, "fs_tier0_eval_root", &[("$record", T::I32)], Some(T::Anyref),
        &[("$strict", T::I32), ("$completion", T::Anyref), ("$result", T::Anyref)],
        "global.get $global_strict_mode local.set $strict
         global.get $fs_tier0_completion local.set $completion
         ref.null any global.set $fs_tier0_completion");
    for suffix in ["scope", "var_scope", "this", "new_target"] {
        let name = format!("$fs_tier0_eval_{suffix}");
        module.globals.insert(name.clone(), tarnik_ast::Global {
            name, ty: T::Anyref, mutable: true, init: vec![W::ref_null_any()],
        });
    }
    for name in ["$fs_tier0_root_record", "$fs_tier0_eval_active"] {
        module.globals.insert(name.into(), tarnik_ast::Global {
            name: name.into(), ty: T::I32, mutable: true, init: vec![W::i32_const(0)],
        });
    }
    let root = module.get_function_mut("fs_tier0_eval_root").unwrap();
    root.add_local_exact("$base", T::I32);
    root.add_local_exact("$previous", T::I32);
    root.add_instruction(W::Identifier(crate::allocator::flat_body(
        "i32.const 2 i32.const 0 local.get $record call $fs_tier0_push local.set $base
         global.get $fs_tier0_eval_active local.set $previous
         local.get $base local.get $previous ref.i31 table.set $fs_tier0_registers
         local.get $base i32.const 1 i32.add local.get $record ref.i31 table.set $fs_tier0_registers
         local.get $base i32.const 1 i32.add global.set $fs_tier0_eval_active")));
    let mut restore = String::from("local.get $strict global.set $global_strict_mode local.get $completion global.set $fs_tier0_completion i32.const 0 global.set $fs_eval_configurable");
    for suffix in ["scope", "var_scope", "this", "new_target"] {
        root.add_local_exact(format!("$saved_{suffix}"), T::Anyref);
        root.add_instruction(W::Identifier(crate::allocator::flat_body(&format!(
            "global.get $fs_tier0_eval_{suffix} local.set $saved_{suffix} global.get $fs_direct_eval_{suffix} global.set $fs_tier0_eval_{suffix} ref.null any global.set $fs_direct_eval_{suffix}"))));
        restore.push_str(&format!(" local.get $saved_{suffix} global.set $fs_tier0_eval_{suffix}"));
    }
    restore.push_str(" local.get $previous global.set $fs_tier0_eval_active local.get $base i32.const 2 call $fs_tier0_pop");
    root.add_instruction(W::r#try(vec![W::Identifier(crate::allocator::flat_body(
        "global.get $global_scope ref.cast (ref $Scope) global.get $global_this
         global.get $fs_empty_js_args ref.null any local.get $record call $fs_tier0_recipe local.set $result"))],
        vec![("$JSException".into(), vec![W::Identifier(crate::allocator::flat_body(&format!(
            "local.set $result {restore} local.get $result throw $JSException")))])], None));
    root.add_instruction(W::Identifier(crate::allocator::flat_body(&format!("{restore} local.get $result"))));
    crate::ecmascript::raw(module, "fs_tier0_eval_data", &[], Some(T::Anyref), &[("$record", T::I32)],
        "global.get $fs_tier0_root_record local.set $record i32.const 0 global.set $fs_tier0_root_record local.get $record call $fs_tier0_eval_root");
    Ok(())
}

/// Reuse the runtime's name interning and dynamic arena representation. The
/// bytecode's addresses are patched once, before it is copied into the Store.
pub(crate) fn place(mut body: Body, module: &mut WatModule, start: u32,
    runtime_name: impl Fn(&[u8]) -> Option<usize>,
) -> Result<Unit> {
    let record = start;
    module.data_offset = (start as usize).checked_add(body.code.len().next_multiple_of(4))
        .context("eval code exceeds address space")?;
    let keys = body.names.iter().map(|name| {
        let bytes: Vec<_> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let at = runtime_name(&bytes).or_else(|| module.data_offset_of(&bytes))
            .unwrap_or_else(|| module.add_data(bytes).0);
        u32::try_from(at).context("eval name exceeds address space")
    }).collect::<Result<Vec<_>>>()?;
    let literals: Vec<_> = body.strings.into_iter().map(|units| {
        if units.is_empty() { -1 } else {
            // Literal values need no canonical property key. Keep their data
            // raw so map-local string interning cannot make the unit fail.
            module.add_raw_data(units.into_iter().flat_map(u16::to_le_bytes).collect()) as i32
        }
    }).collect();
    for offset in body.string_fixups {
        let (at, index) = Body::operand(&body.code, offset);
        body.code[at..at + 4].copy_from_slice(&literals[index].to_le_bytes());
    }
    for offset in body.fixups {
        let (at, index) = Body::operand(&body.code, offset);
        body.code[at..at + 4].copy_from_slice(&keys[index as usize].to_le_bytes());
    }
    body.code[..4].copy_from_slice(&u32::from(body.registers.max(1)).to_le_bytes());
    body.code[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    for at in body.jumps {
        let at = at as usize;
        let target = u32::from_le_bytes(body.code[at..at + 4].try_into()?);
        body.code[at..at + 4].copy_from_slice(&target.checked_add(record).context("eval jump overflow")?.to_le_bytes());
    }
    // Transfer the bytecode buffer into the final payload instead of retaining
    // a code segment plus a separately allocated flattened copy.
    let mut data = body.code;
    data.resize(module.data_offset - start as usize, 0);
    let mut names = Vec::new();
    for (at, bytes) in module.data.iter().filter(|(at, _)| *at >= start as usize) {
        let offset = *at - start as usize;
        data[offset..offset + bytes.len()].copy_from_slice(bytes);
        if module.is_name(*at) { names.push((u32::try_from(*at)?, bytes.clone())); }
    }
    Ok(Unit { data, names, record })
}
