//! Browser embedding: page scripts (`page`, `trusted_types`) and the
//! linear-memory host boundary they share with standalone targets
//! (`target::Translation::install_host_boundary`, docs/custom-targets.md).
use anyhow::Result;
use jawsm::WasmTranslator;
use tarnik_ast::{Global, WasmType as T, WatInstruction as W};
mod guest {
    pub(crate) use crate::ecmascript::raw;
}
#[path = "../http/codecs.rs"]
mod codecs;
pub mod page;
mod entry;
pub mod typed;
mod trusted_types;
use guest::raw;

fn data(m: &mut tarnik_ast::WatModule, s: &str) -> usize {
    m.add_data(s.encode_utf16().flat_map(u16::to_le_bytes).collect())
        .0
}
fn plumbing(m: &mut tarnik_ast::WatModule, console_module: &str) {
    let mut stubs = vec![];
    m.imports.retain_mut(|(ns, name, ty)| {
        if ns == "wasi_snapshot_preview1" && name == "fd_write" {
            *ns = console_module.into();
            return true;
        }
        if ns.starts_with("wasi") {
            if let T::Func {
                name: Some(n),
                signature,
            } = ty
            {
                stubs.push((n.clone(), signature.clone()));
            }
            return false;
        }
        true
    });
    for (name, sig) in stubs {
        let args: Vec<_> = sig
            .params
            .iter()
            .enumerate()
            .map(|(i, (_, t))| (format!("$a{i}"), t.clone()))
            .collect();
        let refs: Vec<_> = args.iter().map(|(n, t)| (n.as_str(), t.clone())).collect();
        raw(
            m,
            name.trim_start_matches('$'),
            &refs,
            sig.result.clone(),
            &[],
            "unreachable",
        );
    }
    m.exports.retain(|(name, _, _)| {
        !matches!(
            name.as_str(),
            "_start" | "main_loop" | "wasi:cli/run@0.2.1#run"
        )
    });
}
/// The linear-memory host boundary shared by page support and standalone
/// targets (`target::Translation::install_host_boundary` documents it).
pub(crate) fn install_boundary(translator: &mut WasmTranslator, console_module: &str) -> Result<()> {
    let m = &mut translator.module;
    plumbing(m, console_module);
    for (name, ty) in [("br_root", T::I64), ("br_memory", T::I32)] {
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
    }
    m.add_type(
        "$fs_http_bytes",
        T::Array {
            mutable: true,
            ty: Box::new(T::I8),
        },
    );
    raw(
        m,
        "fs_http_copy_out",
        &[
            ("$bytes", T::r#ref("$fs_http_bytes")),
            ("$offset", T::I32),
            ("$len", T::I32),
            ("$ptr", T::I32),
        ],
        None,
        &[("$i", T::I32)],
        r#"
        block $done loop $copy local.get $i local.get $len i32.ge_u br_if $done
        local.get $ptr local.get $i i32.add local.get $bytes local.get $offset local.get $i i32.add array.get_u $fs_http_bytes i32.store8
        local.get $i i32.const 1 i32.add local.set $i br $copy end end
    "#,
    );
    // The current runtime logger no longer declares the legacy loop locals.
    let log = m.get_function_mut("log").expect("runtime logger");
    log.add_local_exact("$len", T::I32);
    log.add_local_exact("$i", T::I32);
    codecs::install(m);
    let err = data(m, "Error");
    let msg = data(
        m,
        "Browser operation failed (invalid handle, argument, unsupported operation or quota)",
    );
    raw(
        m,
        "br_check",
        &[("$status", T::I32)],
        None,
        &[],
        &format!(
            "local.get $status if i32.const {err} i32.const {msg} i32.const 83 call $new_static_string call $ToString call $create_error throw $JSException end"
        ),
    );
    crate::text_codec::ensure_bridge_kernels(m);
    // Reuse two bounded staging slots. Encode UTF-16 directly into linear memory:
    // no temporary GC byte array or per-character JS calls on the DOM path.
    encoder(m, "br_encode", 65536);
    // ASCII, the common case, is one checked scan and one bulk copy into a
    // one-byte string. Other text keeps the shared replacement decoder.
    raw(
        m,
        "br_decode",
        &[("$ptr", T::I32), ("$len", T::I32)],
        Some(T::Anyref),
        &[("$bytes", T::r#ref("$fs_http_bytes")), ("$ascii", T::r#ref("$StringBytes"))],
        r#"
      local.get $ptr local.get $len call $fs_codec_ascii_memory local.get $len i32.eq
      if
        local.get $len array.new_default $StringBytes local.tee $ascii
        i32.const 0 local.get $ptr local.get $len call $fs_codec_copy_from_memory
        local.get $ascii local.get $len i32.const 1 call $fs_string_wrap return
      end
      local.get $len array.new_default $fs_http_bytes local.tee $bytes
      ref.cast (ref $StringBytes) i32.const 0 local.get $ptr local.get $len call $fs_codec_copy_from_memory
      local.get $bytes i32.const 0 local.get $len call $fs_http_utf8_decode
    "#,
    );
    Ok(())
}

/// `$name (value anyref, ptr i32) -> i32` writes ToString(value) as UTF-8 at
/// `ptr` and returns its length; a result over `limit` bytes throws (after
/// writing at most `limit` bytes). Lone surrogates become U+FFFD.
///
/// Runs of ASCII units take the bulk kernels: one scan and one copy (or
/// narrowing copy) per run, instead of a call and four width tests per unit.
/// Each other unit is encoded singly and the next run starts after it. A
/// one-byte string found to be all ASCII keeps that fact (FS_STRING_ASCII).
pub(crate) fn encoder(m: &mut tarnik_ast::WatModule, name: &str, limit: u32) {
    raw(
        m,
        name,
        &[("$value", T::Anyref), ("$ptr", T::I32)],
        Some(T::I32),
        &[
            ("$text", T::r#ref("$String")),
            ("$flat", T::Anyref),
            ("$bytes", T::r#ref("$StringBytes")),
            ("$scan", T::r#ref("$ArrayBufferBytes")),
            ("$chars", T::r#ref("$StringChars")),
            ("$start", T::I32),
            ("$i", T::I32),
            ("$n", T::I32),
            ("$len", T::I32),
            ("$run", T::I32),
            ("$cp", T::I32),
            ("$low", T::I32),
            ("$need", T::I32),
        ],
        &format!(r#"
      local.get $value call $ToString local.tee $text struct.get $String $length local.tee $len
      i32.eqz if i32.const 0 return end
      local.get $text call $fs_string_flat local.set $flat
      local.get $text call $fs_string_start local.set $start
      local.get $flat ref.test (ref $StringBytes)
      if
        local.get $flat ref.cast (ref $StringBytes) local.tee $bytes
        ref.cast (ref $ArrayBufferBytes) local.set $scan
        block $done loop $runs
          local.get $len local.get $i i32.sub local.set $run
          local.get $text struct.get $String $info i32.const 536870912 i32.and i32.eqz
          if
            local.get $scan local.get $start local.get $i i32.add i32.const 0 local.get $run call $fs_codec_ascii_gc local.set $run
            local.get $i i32.eqz local.get $run local.get $len i32.eq i32.and
            if local.get $text local.get $text struct.get $String $info i32.const 536870912 i32.or struct.set $String $info end
          end
          local.get $n local.get $run i32.add i32.const {limit} i32.gt_u if i32.const 7 call $br_check end
          local.get $bytes local.get $start local.get $i i32.add local.get $ptr local.get $n i32.add local.get $run call $fs_codec_copy_to_memory
          local.get $i local.get $run i32.add local.tee $i local.get $len i32.ge_u br_if $done
          local.get $n local.get $run i32.add local.tee $n i32.const 2 i32.add i32.const {limit} i32.gt_u if i32.const 7 call $br_check end
          local.get $bytes local.get $start local.get $i i32.add array.get_u $StringBytes local.set $cp
          local.get $ptr local.get $n i32.add local.get $cp i32.const 6 i32.shr_u i32.const 192 i32.or i32.store8
          local.get $ptr local.get $n i32.add local.get $cp i32.const 63 i32.and i32.const 128 i32.or i32.store8 offset=1
          local.get $n i32.const 2 i32.add local.set $n
          local.get $i i32.const 1 i32.add local.set $i
          br $runs
        end end
        local.get $n local.get $run i32.add return
      end
      local.get $flat ref.cast (ref $StringChars) local.set $chars
      block $done loop $wide
        i32.const 0 local.set $run
        local.get $chars local.get $start local.get $i i32.add array.get_u $StringChars local.tee $cp i32.const 128 i32.lt_u
        if
          local.get $chars local.get $start local.get $i i32.add i32.const 0 local.get $len local.get $i i32.sub call $fs_codec_ascii_chars local.set $run
          local.get $n local.get $run i32.add i32.const {limit} i32.gt_u if i32.const 7 call $br_check end
          local.get $chars local.get $start local.get $i i32.add local.get $ptr local.get $n i32.add local.get $run call $fs_codec_narrow_memory
          local.get $n local.get $run i32.add local.set $n
          local.get $i local.get $run i32.add local.tee $i local.get $len i32.ge_u br_if $done
          local.get $chars local.get $start local.get $i i32.add array.get_u $StringChars local.set $cp
        end
        local.get $i i32.const 1 i32.add local.set $i
        local.get $cp i32.const 55296 i32.ge_u local.get $cp i32.const 56319 i32.le_u i32.and
        if
          i32.const 0 local.set $low
          local.get $i local.get $len i32.lt_u if local.get $chars local.get $start local.get $i i32.add array.get_u $StringChars local.set $low end
          local.get $low i32.const 56320 i32.ge_u local.get $low i32.const 57343 i32.le_u i32.and
          if local.get $cp i32.const 55296 i32.sub i32.const 10 i32.shl local.get $low i32.const 56320 i32.sub i32.add i32.const 65536 i32.add local.set $cp
             local.get $i i32.const 1 i32.add local.set $i
          else i32.const 65533 local.set $cp end
        else local.get $cp i32.const 56320 i32.ge_u local.get $cp i32.const 57343 i32.le_u i32.and if i32.const 65533 local.set $cp end end
        i32.const 2 local.set $need
        local.get $cp i32.const 2048 i32.ge_u if i32.const 3 local.set $need end
        local.get $cp i32.const 65536 i32.ge_u if i32.const 4 local.set $need end
        local.get $n local.get $need i32.add i32.const {limit} i32.gt_u if i32.const 7 call $br_check end
        local.get $ptr local.get $n i32.add
        local.get $cp local.get $need i32.const 1 i32.sub i32.const 6 i32.mul i32.shr_u
        local.get $need i32.const 2 i32.eq if (result i32) i32.const 192 else local.get $need i32.const 3 i32.eq if (result i32) i32.const 224 else i32.const 240 end end i32.or
        i32.store8
        local.get $need i32.const 4 i32.eq if local.get $ptr local.get $n i32.add i32.const 1 i32.add local.get $cp i32.const 12 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or i32.store8 end
        local.get $need i32.const 3 i32.ge_u if local.get $ptr local.get $n i32.add local.get $need i32.add i32.const 2 i32.sub local.get $cp i32.const 6 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or i32.store8 end
        local.get $ptr local.get $n i32.add local.get $need i32.add i32.const 1 i32.sub local.get $cp i32.const 63 i32.and i32.const 128 i32.or i32.store8
        local.get $n local.get $need i32.add local.set $n
        local.get $i local.get $len i32.lt_u br_if $wide
      end end
      local.get $n
    "#),
    );
}
