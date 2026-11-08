//! Diagnostic-only allocation-site counters for the pinned flat WAT emitter.
//! Byte counts follow the vendored copying-GC headers and alignment.
//! These measure allocation traffic, not the surviving live set or RSS.
use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeMap;
use std::fmt::Write;
use wasmtime_environ::copying::{ALIGN, HEADER_SIZE, MIN_OBJECT_SIZE};

#[derive(Debug)]
enum Expr {
    Atom(String),
    List(Vec<Expr>),
}
impl Expr {
    fn atom(&self) -> Option<&str> {
        if let Self::Atom(s) = self {
            Some(s)
        } else {
            None
        }
    }
    fn list(&self) -> Option<&[Expr]> {
        if let Self::List(v) = self {
            Some(v)
        } else {
            None
        }
    }
}
fn expr(tokens: &[&str], at: &mut usize) -> Result<Expr> {
    let token = *tokens.get(*at).context("incomplete type")?;
    *at += 1;
    if token != "(" {
        return Ok(Expr::Atom(token.into()));
    }
    let mut values = Vec::new();
    while tokens.get(*at) != Some(&")") {
        values.push(expr(tokens, at)?);
    }
    *at += 1;
    Ok(Expr::List(values))
}
fn storage(expr: &Expr) -> Result<u64> {
    Ok(match expr {
        Expr::Atom(s) => match s.as_str() {
            "i8" => 1,
            "i16" => 2,
            "i32" | "f32" => 4,
            "i64" | "f64" => 8,
            "v128" => 16,
            s if s.ends_with("ref") => 4,
            _ => bail!("unsupported GC storage {s}"),
        },
        Expr::List(v) => match v.first().and_then(Expr::atom) {
            Some("ref") => 4,
            Some("mut") => storage(v.get(1).context("mutable field type")?)?,
            _ => bail!("unsupported storage {expr:?}"),
        },
    })
}
#[derive(Clone, Copy)]
enum Layout {
    Struct(u64),
    Array { base: u64, element: u64 },
}
fn align(n: u64, a: u64) -> u64 {
    (n + a - 1) & !(a - 1)
}
fn layouts(wat: &str) -> Result<BTreeMap<String, Layout>> {
    let mut result = BTreeMap::new();
    for (start, _) in wat.match_indices("(type $") {
        let mut depth = 0;
        let mut end = None;
        for (i, c) in wat[start..].char_indices() {
            if c == '(' {
                depth += 1;
            } else if c == ')' {
                depth -= 1;
                if depth == 0 {
                    end = Some(start + i + 1);
                    break;
                }
            }
        }
        let text = wat[start..end.context("unclosed type")?]
            .replace('(', " ( ")
            .replace(')', " ) ");
        let tokens: Vec<_> = text.split_whitespace().collect();
        let tree = expr(&tokens, &mut 0)?;
        let top = tree.list().context("type list")?;
        // Function signatures also contain `(type $name)` uses.
        if top.len() == 2 {
            continue;
        }
        let name = top[1].atom().context("type name")?;
        let mut def = top[2].list().context("type definition")?;
        if def.first().and_then(Expr::atom) == Some("sub") {
            def = def
                .last()
                .and_then(Expr::list)
                .context("subtype definition")?;
        }
        let layout = match def.first().and_then(Expr::atom) {
            Some("struct") => {
                let mut size = u64::from(HEADER_SIZE);
                let mut alignment = u64::from(ALIGN);
                for field in &def[1..] {
                    let field = field.list().context("struct field")?;
                    ensure!(
                        field.first().and_then(Expr::atom) == Some("field"),
                        "not a field"
                    );
                    for ty in &field[1..] {
                        if ty.atom().is_some_and(|s| s.starts_with('$')) {
                            continue;
                        }
                        let bytes = storage(ty)?;
                        alignment = alignment.max(bytes);
                        size = align(size, bytes) + bytes;
                    }
                }
                Layout::Struct(align(size, alignment).max(u64::from(MIN_OBJECT_SIZE)))
            }
            Some("array") => {
                let element = storage(&def[1])?;
                Layout::Array {
                    base: align(u64::from(HEADER_SIZE) + 4, element),
                    element,
                }
            }
            Some("func") => continue,
            _ => bail!("unsupported type {name}"),
        };
        result.insert(name.into(), layout);
    }
    Ok(result)
}

pub(super) fn instrument(wat: &str) -> Result<String> {
    let types = layouts(wat)?;
    let mut out = String::with_capacity(wat.len());
    let mut declarations = String::from("(global $fs_site_length (mut i32) (i32.const 0))\n");
    for (index, name) in types.keys().enumerate() {
        let export = serde_json::to_string(&format!("ferroscript.alloctype|{name}"))?;
        writeln!(
            declarations,
            "(global $fs_alloctype_{index} (export {export}) (ref null {name}) (ref.null {name}))"
        )?;
    }
    let mut function = None;
    let mut sites = BTreeMap::new();
    let mut factory_calls = BTreeMap::new();
    for line in wat.lines() {
        let indent = line.len() - line.trim_start().len();
        let words: Vec<_> = line.split_whitespace().collect();
        if words.first() == Some(&"(func") {
            function = Some((indent, words[1].to_owned()));
        } else if line.trim() == ")" && function.as_ref().is_some_and(|(i, _)| *i == indent) {
            function = None;
        }
        let op = words.first().copied().unwrap_or("");
        // Allocation totals alone hide callers of shared runtime constructors.
        // Count those calls separately: a pooled or lazy constructor can return
        // without allocating, so these must never be added to allocation bytes.
        if let Some((_, name)) = &function
            && op == "call"
            && let Some(&callee) = words.get(1)
            && matches!(
                callee,
                "$fs_arguments_object"
                    | "$fs_arguments_properties"
                    | "$create_propertymap"
                    | "$create_property"
                    | "$create_object"
                    | "$create_array"
                    | "$new_scope"
                    | "$new_function"
                    | "$new_number"
                    | "$fs_box_number"
                    | "$convert_static_string_to_string"
            )
        {
            let key = format!("{name}|{callee}");
            let next = factory_calls.len();
            let id = *factory_calls.entry(key.clone()).or_insert(next);
            if id == next {
                let export = serde_json::to_string(&format!("ferroscript.factorycall|{key}"))?;
                writeln!(
                    declarations,
                    "(global $fs_factory_call_{id} (export {export}) (mut i64) (i64.const 0))"
                )?;
            }
            writeln!(
                out,
                "global.get $fs_factory_call_{id}\ni64.const 1\ni64.add\nglobal.set $fs_factory_call_{id}"
            )?;
        }
        if let Some((_, name)) = &function
            && matches!(
                op,
                "struct.new"
                    | "struct.new_default"
                    | "array.new"
                    | "array.new_default"
                    | "array.new_fixed"
                    | "array.new_data"
                    | "array.new_elem"
            )
        {
            let ty = words.get(1).context("allocation type")?;
            let key = format!("{name}|{ty}|{op}");
            let next = sites.len();
            let id = *sites.entry(key.clone()).or_insert(next);
            if id == next {
                for kind in ["count", "bytes"] {
                    let export =
                        serde_json::to_string(&format!("ferroscript.allocsite|{key}|{kind}"))?;
                    writeln!(
                        declarations,
                        "(global $fs_site_{id}_{kind} (export {export}) (mut i64) (i64.const 0))"
                    )?;
                }
            }
            writeln!(
                out,
                "global.get $fs_site_{id}_count\ni64.const 1\ni64.add\nglobal.set $fs_site_{id}_count"
            )?;
            let layout = types.get(*ty).with_context(|| format!("layout of {ty}"))?;
            let dynamic = op.starts_with("array.") && op != "array.new_fixed";
            if dynamic {
                writeln!(out, "global.set $fs_site_length")?;
            }
            writeln!(out, "global.get $fs_site_{id}_bytes")?;
            match layout {
                Layout::Struct(size) => writeln!(out, "i64.const {size}")?,
                Layout::Array { base, element } => {
                    if dynamic {
                        writeln!(out, "global.get $fs_site_length\ni64.extend_i32_u")?;
                    } else {
                        let len: u64 = words.get(2).context("fixed array length")?.parse()?;
                        writeln!(out, "i64.const {len}")?;
                    }
                    writeln!(
                        out,
                        "i64.const {element}\ni64.mul\ni64.const {}\ni64.add\ni64.const -{}\ni64.and",
                        base + u64::from(ALIGN) - 1,
                        ALIGN
                    )?;
                }
            }
            writeln!(out, "i64.add\nglobal.set $fs_site_{id}_bytes")?;
            if dynamic {
                writeln!(out, "global.get $fs_site_length")?;
            }
        }
        writeln!(out, "{line}")?;
    }
    let end = out.rfind(')').context("module end")?;
    out.insert_str(end, &declarations);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn instruments_the_complete_http_runtime() {
        let compiled = crate::http::prepared::compile_application(
            include_str!("../../tests/js/http-log-arguments.js"),
            true,
        )
        .unwrap();
        let mut session = crate::http::session::Session::new(&compiled.module).unwrap();
        let packet = crate::http::protocol::Packet::new(
            1,
            2,
            1,
            serde_json::json!({"method":"GET","url":"http://localhost/","headers":[]}),
            vec![],
        );
        assert!(!session.dispatch(&packet).unwrap().is_empty());
    }
    #[test]
    fn byte_counters_match_the_copying_heap_for_structs_and_arrays() {
        let wat = "(module\n(type $S (struct (field i8) (field f64) (field (ref null $S))))\n(type $B (array (mut i8)))\n(type $R (array (mut anyref)))\n(func $run (export \"run\")\ni32.const 1\nf64.const 2\nref.null $S\nstruct.new $S\ndrop\ni32.const 17\narray.new_default $B\ndrop\nref.null any\nref.null any\narray.new_fixed $R 2\ndrop\ni32.const 0\narray.new_default $B\ndrop\n)\n)";
        let engine = crate::runtime_config();
        let engine = wasmtime::Engine::new(&engine).unwrap();
        let module = wasmtime::Module::new(&engine, instrument(wat).unwrap()).unwrap();
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        let before = store.gc_heap_allocated_bytes();
        instance
            .get_typed_func::<(), ()>(&mut store, "run")
            .unwrap()
            .call(&mut store, ())
            .unwrap();
        let used = store.gc_heap_allocated_bytes() - before;
        let names: Vec<_> = module
            .exports()
            .filter(|e| e.name().ends_with("|bytes"))
            .map(|e| e.name().to_owned())
            .collect();
        let total: i64 = names
            .iter()
            .map(|n| {
                instance
                    .get_global(&mut store, n)
                    .unwrap()
                    .get(&mut store)
                    .i64()
                    .unwrap()
            })
            .sum();
        assert_eq!(total, 112);
        let census = store.gc_heap_object_statistics().unwrap();
        assert_eq!(census.iter().map(|(_, _, bytes)| bytes).sum::<u64>(), total as u64);
        assert_eq!(census.iter().map(|(_, count, _)| count).sum::<u64>(), 4);
        store.gc(None).unwrap();
        assert!(store.gc_heap_object_statistics().unwrap().is_empty());
        // The collector may initialize its null guard on first allocation.
        assert!(
            used >= total as usize && used <= total as usize + 32,
            "{used} vs {total}"
        );
        assert_eq!(
            instance
                .get_global(
                    &mut store,
                    "ferroscript.allocsite|$run|$B|array.new_default|count"
                )
                .unwrap()
                .get(&mut store)
                .i64(),
            Some(2)
        );
    }
}
