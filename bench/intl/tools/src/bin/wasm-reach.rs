//! How much of a module's code a subset of its exports can reach.
//!
//! `wasm-reach MODULE.wasm EXPORT...` prints JSON with the code bytes of the
//! functions reachable from the named exports: the closure over direct calls
//! (`call`, `return_call`) and `ref.func`, plus, once any reachable function
//! makes an indirect call, every function in an element segment (a
//! conservative bound, as a link-time pruning pass would need). This is what
//! linking one prebuilt engine that contains every Intl component, pruned to
//! the components a program can reach, would keep (docs/intl.md).

use std::collections::BTreeSet;
use wasmparser::{ElementItems, ExternalKind, Operator, Parser, Payload, TypeRef};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: wasm-reach MODULE.wasm EXPORT...");
    let roots_named: Vec<String> = args.collect();
    let bytes = std::fs::read(&path).expect("read module");
    let mut imported = 0u32;
    let mut exports = Vec::new();
    let mut table_functions = BTreeSet::new();
    let mut bodies: Vec<(u64, Vec<u32>, bool)> = Vec::new();
    let mut global_refs = BTreeSet::new();
    let mut start = None;
    for payload in Parser::new(0).parse_all(&bytes) {
        match payload.expect("parse") {
            Payload::ImportSection(r) => {
                for import in r.into_imports() {
                    if matches!(import.expect("import").ty, TypeRef::Func(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::ExportSection(r) => {
                for export in r {
                    let export = export.expect("export");
                    if export.kind == ExternalKind::Func {
                        exports.push((export.name.to_string(), export.index));
                    }
                }
            }
            Payload::StartSection { func, .. } => start = Some(func),
            Payload::GlobalSection(r) => {
                for global in r {
                    let global = global.expect("global");
                    for op in global.init_expr.get_operators_reader() {
                        if let Ok(Operator::RefFunc { function_index }) = op {
                            global_refs.insert(function_index);
                        }
                    }
                }
            }
            Payload::ElementSection(r) => {
                for element in r {
                    match element.expect("element").items {
                        ElementItems::Functions(indices) => {
                            for index in indices {
                                table_functions.insert(index.expect("index"));
                            }
                        }
                        ElementItems::Expressions(_, exprs) => {
                            for expr in exprs {
                                for op in expr.expect("expr").get_operators_reader() {
                                    if let Ok(Operator::RefFunc { function_index }) = op {
                                        table_functions.insert(function_index);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let range = body.range();
                let mut callees = Vec::new();
                let mut indirect = false;
                for op in body.get_operators_reader().expect("operators") {
                    match op.expect("operator") {
                        Operator::Call { function_index }
                        | Operator::ReturnCall { function_index }
                        | Operator::RefFunc { function_index } => callees.push(function_index),
                        Operator::CallIndirect { .. }
                        | Operator::ReturnCallIndirect { .. }
                        | Operator::CallRef { .. }
                        | Operator::ReturnCallRef { .. } => indirect = true,
                        _ => {}
                    }
                }
                bodies.push((range.end - range.start, callees, indirect));
            }
            _ => {}
        }
    }
    let total: u64 = bodies.iter().map(|b| b.0).sum();
    let mut roots: Vec<u32> = global_refs.into_iter().chain(start).collect();
    for name in &roots_named {
        let (_, index) = exports
            .iter()
            .find(|(export, _)| export == name)
            .unwrap_or_else(|| panic!("no export {name}"));
        roots.push(*index);
    }
    let mut seen = BTreeSet::new();
    let mut table_added = false;
    let mut stack = roots;
    while let Some(index) = stack.pop() {
        if !seen.insert(index) || index < imported {
            continue;
        }
        let (_, callees, indirect) = &bodies[(index - imported) as usize];
        stack.extend(callees.iter().copied());
        if *indirect && !table_added {
            table_added = true;
            stack.extend(table_functions.iter().copied());
        }
    }
    let reachable: u64 = seen
        .iter()
        .filter(|&&i| i >= imported)
        .map(|&i| bodies[(i - imported) as usize].0)
        .sum();
    let table_bytes: u64 = table_functions
        .iter()
        .filter(|&&i| i >= imported)
        .map(|&i| bodies[(i - imported) as usize].0)
        .sum();
    let report = serde_json::json!({
        "file": path,
        "exports": roots_named,
        "code_bytes": total,
        "reachable_code_bytes": reachable,
        "reachable_functions": seen.iter().filter(|&&i| i >= imported).count(),
        "functions": bodies.len(),
        "table_functions": table_functions.len(),
        "table_code_bytes": table_bytes,
        "indirect_reached": table_added,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
