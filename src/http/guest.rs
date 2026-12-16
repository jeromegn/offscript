use anyhow::{Context, Result};
use jawsm::WasmTranslator;
use tarnik_ast::{Global, WasmType as T, WatFunction, WatInstruction as W};

pub const FRAME_CAPACITY: usize = 2 * 1024 * 1024;

/// The runtime scripts every HTTP program starts with, in order; module
/// graphs (src/module_bundle.rs) add theirs after these.
pub(crate) const PRELUDES: [&str; 8] = [
    include_str!("../javascript.js"),
    crate::ecmascript::SOURCE,
    include_str!("guest.js"),
    include_str!("web.js"),
    include_str!("../iterables.js"),
    include_str!("../collections.js"),
    include_str!("url.js"),
    include_str!("timers.js"),
];

pub fn compile(source: &str) -> Result<crate::Artifact> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("http-compiler".into())
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                let sources: Vec<&str> = PRELUDES.iter().copied().chain([source, "__fsDrain();"]).collect();
                let mut translator = crate::backend::start_scripts(&sources, true, true, false)?;
                // Check for-await-of first: any script using async iteration also
                // lowers the runtime's async_generators.js, which itself contains
                // an async generator, so the generic check would misreport it.
                anyhow::ensure!(!translator.has_async_iteration, "HTTP for-await-of is not yet supported; use a body reader with await reader.read()");
                anyhow::ensure!(
                    translator.async_generator_functions.is_empty(),
                    "HTTP async generators are not yet supported"
                );
                crate::javascript::install(&mut translator)?;
                crate::ecmascript::install(&mut translator, true)?;
                install(&mut translator)?;
                crate::backend::finish_javascript(translator, crate::JavascriptOptions::default())
            })?
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}
pub(super) use crate::ecmascript::raw;
pub(crate) fn install(translator: &mut WasmTranslator) -> Result<()> {
    let m = &mut translator.module;
    m.add_type(
        "$fs_http_bytes",
        T::Array {
            mutable: true,
            ty: Box::new(T::I8),
        },
    );
    super::byte_storage::install(m);
    super::bulk::install(m);
    super::codecs::install(m);
    super::url_primitives::install(m);
    super::url_host::install(m);
    super::url_collections::install(m);
    super::packet::install(m);
    for (name, ty) in [
        ("fs_http_in", T::I32),
        ("fs_http_out", T::I32),
        ("fs_http_out_len", T::I32),
        ("fs_http_guest_copies", T::I64),
    ] {
        m.globals.insert(
            format!("${name}"),
            Global {
                name: format!("${name}"),
                ty: ty.clone(),
                mutable: true,
                init: vec![if ty == T::I64 {
                    W::I64Const(0)
                } else {
                    W::i32_const(0)
                }],
            },
        );
        m.add_export(name, "global", format!("${name}"));
    }
    let scope = T::r#ref("$Scope");
    let args = T::r#ref("$JSArgs");
    let mut setup = WatFunction::new("fs_http_install");
    setup.add_local_exact("$object", T::Anyref);
    setup.add_instructions(vec![W::call("$create_object"), W::local_set("$object")]);
    for (name, types, body) in [
        // JS-authored builtin wrappers must see explicit nullish receivers,
        // rather than ordinary sloppy functions' globalThis substitution.
        (
            "builtin",
            vec![T::Anyref],
            "local.get $a0 ref.cast (ref $Function) local.get $a0 ref.cast (ref $Function) struct.get $Function $builtin i32.const 1 i32.or struct.set $Function $builtin ref.null any",
        ),
        (
            "packet_meta",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_bytes_read call $fs_packet_metadata",
        ),
        // A packet in at most four arguments, so that calls take the scalar
        // ABI: `code` is the kind plus (complete + 1) << 8, and `extra` the
        // headers (kinds 1 and 2), error (6) or delay (9). A body and a
        // request's URL and method are staged just before, by the calls below.
        (
            "emit_packet",
            vec![T::I32, T::I32, T::I32, T::Anyref],
            "local.get $n0 local.get $n1 local.get $n2 local.get $a3 call $fs_packet_emit_staged ref.null any",
        ),
        (
            "emit_body",
            vec![T::Anyref, T::I32, T::I32],
            "local.get $a0 global.set $fs_packet_body local.get $n1 global.set $fs_packet_bo local.get $n2 global.set $fs_packet_bl ref.null any",
        ),
        (
            "emit_request",
            vec![T::Anyref, T::Anyref],
            "local.get $a0 global.set $fs_packet_url local.get $a1 global.set $fs_packet_method ref.null any",
        ),
        ("usv", vec![T::Anyref], "local.get $a0 call $fs_http_usv"),
        (
            "url_path",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_url_path",
        ),
        (
            "url_query_parse",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_url_query_parse",
        ),
        (
            "url_query_text",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_url_query_text",
        ),
        (
            "url_host",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_url_host",
        ),
        (
            "url_port",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_url_port f64.convert_i32_s call $new_number",
        ),
        (
            "url_authority_end",
            vec![T::Anyref, T::I32],
            "local.get $a0 local.get $n1 call $fs_http_url_authority_end f64.convert_i32_u call $new_number",
        ),
        (
            "url_last_at",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_url_last_at f64.convert_i32_s call $new_number",
        ),
        (
            "ascii_lower",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_ascii_lower",
        ),
        (
            "url_encode",
            vec![T::Anyref, T::I32],
            "local.get $a0 local.get $n1 call $fs_http_url_encode",
        ),
        (
            "url_decode",
            vec![T::Anyref, T::I32],
            "local.get $a0 local.get $n1 call $fs_http_url_decode",
        ),
        (
            "string_slice",
            vec![T::Anyref, T::I32, T::I32],
            "local.get $a0\nlocal.get $n1\nlocal.get $n2\ncall $fs_http_string_slice\n",
        ),
        (
            "string_slice_builtin",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_http_string_slice_builtin",
        ),
        (
            "string_index_of",
            vec![T::Anyref, T::Anyref, T::Anyref],
            "local.get $a0 local.get $a1 local.get $a2 call $fs_http_string_index_of",
        ),
        (
            "header_name",
            vec![T::Anyref],
            "local.get $a0\ncall $fs_http_header_name\n",
        ),
        (
            "header_value",
            vec![T::Anyref],
            "local.get $a0\ncall $fs_http_header_value\n",
        ),
        (
            "json_quote",
            vec![T::Anyref],
            "local.get $a0\ncall $fs_http_json_quote\n",
        ),
        (
            "json_string",
            vec![T::Anyref, T::I32],
            "local.get $a0\nlocal.get $n1\ncall $fs_http_json_string\n",
        ),
        (
            "bytes_new",
            vec![T::I32],
            "local.get $n0\narray.new_default $fs_http_bytes\ni32.const 0\nstruct.new $fs_http_byte_owner\n",
        ),
        (
            "bytes_wrap",
            vec![T::Anyref],
            "local.get $a0 call $fs_http_bytes_wrap",
        ),
        (
            "utf8_encode",
            vec![T::Anyref],
            "local.get $a0\ncall $fs_http_utf8_encode\n",
        ),
        (
            "utf8_decode",
            vec![T::Anyref, T::I32, T::I32],
            "local.get $a0\ncall $fs_http_bytes_read\nlocal.get $n1\nlocal.get $n2\ncall $fs_http_utf8_decode\n",
        ),
        (
            "bytes_length",
            vec![T::Anyref],
            "local.get $a0\ncall $fs_http_bytes_read\narray.len\nf64.convert_i32_u\ncall $new_number\n",
        ),
        (
            "bytes_get",
            vec![T::Anyref, T::I32],
            "local.get $a0\ncall $fs_http_bytes_read\nlocal.get $n1\narray.get_u $fs_http_bytes\nf64.convert_i32_u\ncall $new_number\n",
        ),
        (
            "bytes_set",
            vec![T::Anyref, T::I32, T::I32],
            "local.get $a0\ncall $fs_http_bytes_write\nlocal.get $n1\nlocal.get $n2\narray.set $fs_http_bytes\nref.null any\n",
        ),
        (
            "bytes_copy",
            vec![T::Anyref, T::I32, T::Anyref, T::I32, T::I32],
            "local.get $a0\ncall $fs_http_bytes_write\nlocal.get $n1\nlocal.get $a2\ncall $fs_http_bytes_read\nlocal.get $n3\nlocal.get $n4\narray.copy $fs_http_bytes $fs_http_bytes\nglobal.get $fs_http_guest_copies\nlocal.get $n4\ni64.extend_i32_u\ni64.add\nglobal.set $fs_http_guest_copies\nref.null any\n",
        ),
        (
            "u32",
            vec![T::Anyref, T::I32],
            "local.get $a0\ncall $fs_http_bytes_read\nlocal.get $n1\ncall $fs_http_read_u32\nf64.convert_i32_u\ncall $new_number\n",
        ),
        (
            "await_jobs",
            vec![],
            "call $process_thenables\nref.null any\n",
        ),
        (
            "promise_prototype",
            vec![T::Anyref],
            "local.get $a0\nref.cast (ref $Object)\nglobal.set $promise_prototype\nref.null any\n",
        ),
        (
            "emit",
            vec![
                T::I32,
                T::I32,
                T::I32,
                T::Anyref,
                T::I32,
                T::I32,
                T::Anyref,
                T::I32,
                T::I32,
            ],
            "local.get $n0\nlocal.get $n1\nlocal.get $n2\nlocal.get $a3\ncall $fs_http_bytes_read\nlocal.get $n4\nlocal.get $n5\nlocal.get $a6\ncall $fs_http_bytes_read\nlocal.get $n7\nlocal.get $n8\ncall $fs_http_emit\nref.null any\n",
        ),
    ] {
        let mut f = WatFunction::new(format!("fs_http_{name}_js"));
        for (n, t) in [
            ("$scope", scope.clone()),
            ("$this", T::Anyref),
            ("$arguments", args.clone()),
            ("$meta", T::Anyref),
        ] {
            f.add_param(n, &t);
        }
        f.add_result(T::Anyref);
        for (i, t) in types.iter().enumerate() {
            let local = format!("${}{}", if *t == T::I32 { "n" } else { "a" }, i);
            f.add_local_exact(&local, t.clone());
            f.add_instructions(vec![
                W::local_get("$arguments"),
                W::i32_const(i as i32),
                W::array_get("$JSArgs"),
            ]);
            if *t == T::I32 {
                f.add_instructions(vec![W::call("$ToInt32")]);
            }
            f.add_instruction(W::local_set(local));
        }
        f.add_instruction(W::Identifier(body.into()));
        m.add_function(f);
        let (key, _) = m.add_data(name.encode_utf16().flat_map(u16::to_le_bytes).collect());
        setup.add_instructions(vec![
            W::local_get("$object"),
            W::i32_const(key as i32),
            W::global_get("$global_scope"),
            W::ref_cast(scope.clone()),
            W::ref_func(format!("$fs_http_{name}_js")),
            W::ref_null_any(),
            W::call("$create_property_function"),
            W::call("$set_property"),
        ]);
    }
    let (key, _) = m.add_data(
        "__native"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    );
    setup.add_instructions(vec![
        W::global_get("$global_scope"),
        W::ref_cast(scope.clone()),
        W::i32_const(key as i32),
        W::local_get("$object"),
        W::i32_const(1),
        W::call("$declare_variable"),
    ]);
    m.add_function(setup);
    // Install before hoisted script declarations, including the replacement Promise.
    // HTTP is driven by explicit events; the CLI's poll loop and exception logger
    // are inappropriate here (the latter also masks the original exception).
    m.get_function_mut("outer_init")
        .context("HTTP initialization")?
        .set_body(vec![
            W::call("$install_globals"),
            W::call("$fs_http_install"),
            W::call("$init"),
            W::i32_const(0),
        ]);
    let m = &mut translator.module;
    raw(
        m,
        "fs_http_read_u32",
        &[("$bytes", T::r#ref("$fs_http_bytes")), ("$at", T::I32)],
        Some(T::I32),
        &[],
        r#"
      local.get $bytes local.get $at array.get_u $fs_http_bytes
      local.get $bytes local.get $at i32.const 1 i32.add array.get_u $fs_http_bytes i32.const 8 i32.shl i32.or
      local.get $bytes local.get $at i32.const 2 i32.add array.get_u $fs_http_bytes i32.const 16 i32.shl i32.or
      local.get $bytes local.get $at i32.const 3 i32.add array.get_u $fs_http_bytes i32.const 24 i32.shl i32.or
    "#,
    );
    install_copy_out(m, "fs_http_copy_out", "$fs_http_bytes");
    install_copy_out(m, "fs_http_copy_out_text", "$StringBytes");
    raw(
        m,
        "fs_http_emit",
        &[
            ("$kind", T::I32),
            ("$id", T::I32),
            ("$aux", T::I32),
            ("$meta", T::r#ref("$fs_http_bytes")),
            ("$mo", T::I32),
            ("$ml", T::I32),
            ("$body", T::r#ref("$fs_http_bytes")),
            ("$bo", T::I32),
            ("$bl", T::I32),
        ],
        None,
        &[("$at", T::I32), ("$end", T::I32)],
        &format!(
            r#"
      local.get $ml i32.const {cap} i32.gt_u if unreachable end
      local.get $bl i32.const {cap} i32.gt_u if unreachable end
      global.get $fs_http_out_len i32.const 20 i32.add local.get $ml i32.add local.get $bl i32.add local.tee $end
      i32.const {cap} i32.gt_u if unreachable end
      global.get $fs_http_out global.get $fs_http_out_len i32.add local.set $at
      local.get $at local.get $kind i32.store
      local.get $at local.get $id i32.store offset=4
      local.get $at local.get $aux i32.store offset=8
      local.get $at local.get $ml i32.store offset=12
      local.get $at local.get $bl i32.store offset=16
      local.get $meta local.get $mo local.get $ml local.get $at i32.const 20 i32.add call $fs_http_copy_out
      local.get $body local.get $bo local.get $bl local.get $at i32.const 20 i32.add local.get $ml i32.add call $fs_http_copy_out
      global.get $fs_http_out_logical i32.const 20 i32.add local.get $ml i32.add local.get $bl i32.add
      local.tee $end i32.const {cap} i32.gt_u if unreachable end
      local.get $end global.set $fs_http_out_logical
      global.get $fs_http_out_len i32.const 20 i32.add local.get $ml i32.add local.get $bl i32.add global.set $fs_http_out_len
    "#,
            cap = FRAME_CAPACITY
        ),
    );
    let (event, _) = m.add_data(
        "__fsEvent"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    );
    raw(
        m,
        "fs_http_dispatch_ref",
        &[("$bytes", T::r#ref("$fs_http_bytes"))],
        Some(T::I32),
        &[],
        &format!(
            r#"
      local.get $bytes array.len i32.const {cap} i32.gt_u if unreachable end
      i32.const 0 global.set $fs_http_out_len
      i32.const 0 global.set $fs_http_out_logical
      i32.const 0 global.set $fs_http_bulk_count
      ref.null $fs_http_bulk_body global.set $fs_http_bulk_head
      global.get $global_scope ref.as_non_null i32.const {event} call $get_variable
      ref.null any local.get $bytes call $create_arguments_1 ref.null any call $call_function drop
      global.get $fs_http_out_len
    "#,
            cap = FRAME_CAPACITY
        ),
    );
    m.add_export(
        "offscript.http.dispatch_ref",
        "func",
        "$fs_http_dispatch_ref",
    );
    raw(
        m,
        "fs_http_dispatch",
        &[("$length", T::I32)],
        Some(T::I32),
        &[("$bytes", T::r#ref("$fs_http_bytes")), ("$i", T::I32), ("$word", T::I64)],
        &format!(
            r#"
      local.get $length i32.const {cap} i32.gt_u if unreachable end
      local.get $length
      array.new_default $fs_http_bytes
      local.set $bytes
      block $wide loop $words
        local.get $i i32.const 8 i32.add local.get $length i32.gt_u br_if $wide
        global.get $fs_http_in local.get $i i32.add i64.load local.set $word
        local.get $bytes local.get $i local.get $word i32.wrap_i64 array.set $fs_http_bytes
        local.get $bytes local.get $i i32.const 1 i32.add local.get $word i64.const 8 i64.shr_u i32.wrap_i64 array.set $fs_http_bytes
        local.get $bytes local.get $i i32.const 2 i32.add local.get $word i64.const 16 i64.shr_u i32.wrap_i64 array.set $fs_http_bytes
        local.get $bytes local.get $i i32.const 3 i32.add local.get $word i64.const 24 i64.shr_u i32.wrap_i64 array.set $fs_http_bytes
        local.get $bytes local.get $i i32.const 4 i32.add local.get $word i64.const 32 i64.shr_u i32.wrap_i64 array.set $fs_http_bytes
        local.get $bytes local.get $i i32.const 5 i32.add local.get $word i64.const 40 i64.shr_u i32.wrap_i64 array.set $fs_http_bytes
        local.get $bytes local.get $i i32.const 6 i32.add local.get $word i64.const 48 i64.shr_u i32.wrap_i64 array.set $fs_http_bytes
        local.get $bytes local.get $i i32.const 7 i32.add local.get $word i64.const 56 i64.shr_u i32.wrap_i64 array.set $fs_http_bytes
        local.get $i i32.const 8 i32.add local.set $i br $words
      end end
      block $done loop $copy
        local.get $i local.get $length i32.ge_u br_if $done
        local.get $bytes local.get $i global.get $fs_http_in local.get $i i32.add i32.load8_u array.set $fs_http_bytes
        local.get $i i32.const 1 i32.add local.set $i br $copy
      end end
      global.get $fs_http_guest_copies local.get $length i64.extend_i32_u i64.add global.set $fs_http_guest_copies
      local.get $bytes call $fs_http_dispatch_ref
    "#,
            cap = FRAME_CAPACITY
        ),
    );
    m.add_export("offscript.http.dispatch", "func", "$fs_http_dispatch");
    Ok(())
}

/// Copy `length` bytes of a GC byte array of type `ty` from `offset` to
/// linear memory at `dest`. Wasm has no bulk GC-array-to-memory copy, so read
/// eight bytes per step and store them as one word; a byte loop finishes.
fn install_copy_out(m: &mut tarnik_ast::WatModule, name: &str, ty: &str) {
    let mut gather = String::new();
    for k in 0..8 {
        gather.push_str(&format!(
            "local.get $bytes local.get $at{plus} array.get_u {ty} i64.extend_i32_u{shift}\n",
            plus = if k == 0 { String::new() } else { format!(" i32.const {k} i32.add") },
            shift = if k == 0 { String::new() } else { format!(" i64.const {} i64.shl i64.or", k * 8) },
        ));
    }
    raw(
        m,
        name,
        &[
            ("$bytes", T::r#ref(ty)),
            ("$offset", T::I32),
            ("$length", T::I32),
            ("$dest", T::I32),
        ],
        None,
        &[("$i", T::I32), ("$at", T::I32)],
        &format!(
            r#"
      block $wide loop $words
        local.get $i i32.const 8 i32.add local.get $length i32.gt_u br_if $wide
        local.get $offset local.get $i i32.add local.set $at
        local.get $dest local.get $i i32.add
        {gather}
        i64.store
        local.get $i i32.const 8 i32.add local.set $i br $words
      end end
      block $done loop $copy
        local.get $i local.get $length i32.ge_u br_if $done
        local.get $dest local.get $i i32.add
        local.get $bytes local.get $offset local.get $i i32.add array.get_u {ty} i32.store8
        local.get $i i32.const 1 i32.add local.set $i br $copy
      end end
      global.get $fs_http_guest_copies local.get $length i64.extend_i32_u i64.add global.set $fs_http_guest_copies
    "#
        ),
    );
}
