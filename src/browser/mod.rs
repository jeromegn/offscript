//! Browser embedding: page scripts (`page`, `trusted_types`) and the
//! linear-memory host boundary they share with standalone targets. The Bowser
//! app target (`app`) is built on the public `target` API and is to move into
//! Bowser (docs/custom-targets.md).
use anyhow::Result;
use jawsm::WasmTranslator;
use tarnik_ast::{Global, WasmType as T, WatInstruction as W};
mod guest {
    pub(crate) use crate::ecmascript::raw;
}
mod app;
#[path = "../http/codecs.rs"]
mod codecs;
pub mod page;
mod trusted_types;
pub use app::{Compilation, Mode, checked_typescript, compile, compile_app};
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
    // Reuse two bounded staging slots. Encode UTF-16 directly into linear memory:
    // no temporary GC byte array or per-character JS calls on the DOM path.
    raw(
        m,
        "br_encode",
        &[("$value", T::Anyref), ("$ptr", T::I32)],
        Some(T::I32),
        &[
            ("$text", T::r#ref("$String")),
            ("$i", T::I32),
            ("$n", T::I32),
            ("$len", T::I32),
            ("$cp", T::I32),
            ("$low", T::I32),
            ("$need", T::I32),
        ],
        r#"
      local.get $value call $ToString local.set $text
      local.get $text struct.get $String $length local.set $len
      block $done loop $chars
        local.get $i local.get $len i32.ge_u br_if $done
        local.get $text local.get $i call $fs_string_code local.set $cp
        local.get $i i32.const 1 i32.add local.set $i
        local.get $cp i32.const 55296 i32.ge_u local.get $cp i32.const 56319 i32.le_u i32.and
        if
          i32.const 0 local.set $low
          local.get $i local.get $len i32.lt_u if local.get $text local.get $i call $fs_string_code local.set $low end
          local.get $low i32.const 56320 i32.ge_u local.get $low i32.const 57343 i32.le_u i32.and
          if local.get $cp i32.const 55296 i32.sub i32.const 10 i32.shl local.get $low i32.const 56320 i32.sub i32.add i32.const 65536 i32.add local.set $cp
             local.get $i i32.const 1 i32.add local.set $i
          else i32.const 65533 local.set $cp end
        else local.get $cp i32.const 56320 i32.ge_u local.get $cp i32.const 57343 i32.le_u i32.and if i32.const 65533 local.set $cp end end
        i32.const 1 local.set $need
        local.get $cp i32.const 128 i32.ge_u if i32.const 2 local.set $need end
        local.get $cp i32.const 2048 i32.ge_u if i32.const 3 local.set $need end
        local.get $cp i32.const 65536 i32.ge_u if i32.const 4 local.set $need end
        local.get $n local.get $need i32.add i32.const 65536 i32.gt_u if i32.const 7 call $br_check end
        local.get $ptr local.get $n i32.add
        local.get $need i32.const 1 i32.eq if (result i32) local.get $cp else
          local.get $cp local.get $need i32.const 1 i32.sub i32.const 6 i32.mul i32.shr_u
          local.get $need i32.const 2 i32.eq if (result i32) i32.const 192 else local.get $need i32.const 3 i32.eq if (result i32) i32.const 224 else i32.const 240 end end i32.or
        end i32.store8
        local.get $need i32.const 4 i32.eq if local.get $ptr local.get $n i32.add i32.const 1 i32.add local.get $cp i32.const 12 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or i32.store8 end
        local.get $need i32.const 3 i32.ge_u if local.get $ptr local.get $n i32.add local.get $need i32.add i32.const 2 i32.sub local.get $cp i32.const 6 i32.shr_u i32.const 63 i32.and i32.const 128 i32.or i32.store8 end
        local.get $need i32.const 2 i32.ge_u if local.get $ptr local.get $n i32.add local.get $need i32.add i32.const 1 i32.sub local.get $cp i32.const 63 i32.and i32.const 128 i32.or i32.store8 end
        local.get $n local.get $need i32.add local.set $n br $chars
      end end local.get $n
    "#,
    );
    raw(
        m,
        "br_decode",
        &[("$ptr", T::I32), ("$len", T::I32)],
        Some(T::Anyref),
        &[("$bytes", T::r#ref("$fs_http_bytes")), ("$i", T::I32)],
        r#"
      local.get $len array.new_default $fs_http_bytes local.set $bytes
      block $done loop $copy local.get $i local.get $len i32.ge_u br_if $done
      local.get $bytes local.get $i local.get $ptr local.get $i i32.add i32.load8_u array.set $fs_http_bytes
      local.get $i i32.const 1 i32.add local.set $i br $copy end end
      local.get $bytes i32.const 0 local.get $len call $fs_http_utf8_decode
    "#,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    /// The app target is to move into Bowser, so it uses only what an
    /// out-of-tree crate can (examples/app_target.rs builds it as one).
    #[test]
    fn app_target_uses_only_the_public_api() {
        const PUBLIC: &[&str] = &["target", "timings", "Artifact", "TypeHints", "{Artifact"];
        for (file, text) in [
            ("app.rs", include_str!("app.rs")),
            ("native.rs", include_str!("native.rs")),
            ("native_runtime.rs", include_str!("native_runtime.rs")),
        ] {
            for internal in ["crate::", "jawsm", "tarnik", "tsrs_"] {
                assert!(!text.contains(internal), "{file} names {internal}");
            }
            for (at, _) in text.match_indices("ferroscript::") {
                let path = &text[at + "ferroscript::".len()..];
                assert!(
                    PUBLIC.iter().any(|item| path.starts_with(item)),
                    "{file} names ferroscript::{}",
                    path.lines().next().unwrap_or_default()
                );
            }
        }
    }
}
