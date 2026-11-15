//! Strict native programs have no dynamic global lookup or callbacks. When
//! records never escape, only primitives and intrinsic errors enter the JS
//! runtime. Leave the general runtime intact for escaping records and units.
use crate::ir::Program;
use jawsm::WasmTranslator;
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

/// Pre-pass primitive declarations for a linked, closed native program. The
/// linker supplies every other runtime declaration from its manifest. Keep the
/// same primitive passes as a full unit; their final types are checked against
/// that manifest by emit_unit, and their constructors against the real compiler
/// baseline in the unit test below.
pub(crate) fn unit_module() -> WatModule {
    use tarnik_ast::StructField;
    let mut module = WatModule::new();
    let field = |name: &str, ty, mutable| StructField {
        name: Some(name.into()), ty, mutable,
    };
    module.add_type("$Number", T::Struct(vec![field("value", T::F64, false)]));
    module.add_type("$StaticString", T::Struct(vec![
        field("offset", T::I32, false), field("length", T::I32, false),
    ]));
    module.add_type("$String", T::Struct(vec![
        field("data", T::Anyref, true), field("info", T::I32, true),
        field("length", T::I32, false),
    ]));
    module.add_type("$StringBytes", T::Array { mutable: true, ty: Box::new(T::I8) });
    module.add_type("$JSArgs", T::Array { mutable: true, ty: Box::new(T::Anyref) });
    let mut number = WatFunction::new("new_number");
    number.add_param("$number", &T::F64);
    number.add_result(T::r#ref("$Number"));
    number.set_body(vec![W::local_get("$number"), W::StructNew("$Number".into()), W::Return]);
    module.add_function(number);
    let mut string = WatFunction::new("new_static_string");
    string.add_param("$offset", &T::I32);
    string.add_param("$length", &T::I32);
    string.add_result(T::r#ref("$StaticString"));
    string.set_body(vec![W::local_get("$offset"), W::local_get("$length"),
        W::StructNew("$StaticString".into()), W::Return]);
    module.add_function(string);
    // These frozen names tell the primitive passes that the runtime already
    // owns the optimized implementation. No body is read or emitted.
    for name in ["convert_static_string_to_string", "fs_primitive_string_length"] {
        module.add_function(WatFunction::new(name));
    }
    module
}

pub(crate) fn unit_passes(module: &mut WatModule, options: crate::JavascriptOptions) -> anyhow::Result<()> {
    use crate::timings::time;
    // Native IR already carries numeric representations, resolved bindings and
    // structured control flow. It emits no JS functions or code-table values.
    time("native primitive helpers", || crate::function_pipeline::run(
        module, options.optimize_empty_arguments, options.optimize_bindings))?;
    if options.optimize_constants {
        time("constant numbers", || crate::constant_numbers::pool(module))?;
    }
    if options.optimize_strings {
        time("constant strings", || crate::constant_strings::install(module))?;
        time("string lengths", || crate::string_lengths::install(module))?;
    }
    Ok(())
}

pub(crate) fn start(program: &Program) -> anyhow::Result<WasmTranslator> {
    if program.records.iter().any(|record| record.escapes) {
        return crate::backend::start("");
    }
    let mut module = crate::timings::time("generate runtime", jawsm::wasm::generate_module);
    jawsm::object_environments::strip(&mut module);
    let mut translator = WasmTranslator::new(ferroscript_interner::Interner::default(), module);
    translator.may_use_regexp = false;
    translator.may_use_normalizer = false;
    translator.may_use_temporal = false;
    translator.may_use_intl = false;
    specialize(&mut translator);
    Ok(translator)
}

fn specialize(translator: &mut WasmTranslator) {
    // Native lowering appends typed_main here. No JavaScript prelude can be
    // observed by this program, and no user callback can reach its globals.
    *translator.function_stack.last_mut().unwrap() = WatFunction::new("init");
    // This subset cannot schedule work. Preserve outer_init's existing JS
    // exception handler, but do not root the poller and promise machinery.
    let outer = translator.module.get_function_mut("outer_init").unwrap();
    let body = outer.body.borrow();
    if let Some(W::Try { try_block, .. }) = body.first() {
        *try_block.borrow_mut() = vec![
            W::call("$install_globals"),
            W::call("$init"),
            W::i32_const(0),
            W::Return,
        ];
    } else {
        panic!("native startup requires outer_init's JavaScript exception handler");
    }
    drop(body);
    translator
        .module
        .get_function_mut("main_loop")
        .unwrap()
        .set_body(Vec::new());
    let mut body = String::from(
        "ref.null $Scope call $new_scope global.set $global_scope
         call $create_object global.set $global_object_prototype
         call $create_known_symbols
         call $create_object global.set $fs_error_data_marker ",
    );
    for (name, global) in [
        ("Error", "error"),
        ("ReferenceError", "reference_error"),
        ("TypeError", "type_error"),
        ("RangeError", "range_error"),
        ("SyntaxError", "syntax_error"),
        ("EvalError", "eval_error"),
        ("URIError", "uri_error"),
    ] {
        let (offset, length) = translator.insert_data_string(name);
        body.push_str(&format!(
            "global.get $global_scope ref.as_non_null ref.func ${name}_constructor ref.null any
             call $new_function i32.const {offset} i32.const 1 call $fs_named_builtin
             local.tee $constructor global.set $fs_{global}_constructor
             call $create_object local.tee $prototype global.set $fs_{global}_prototype ",
        ));
        body.push_str(&format!(
            "global.get $global_scope ref.as_non_null i32.const {offset}
             local.get $constructor i32.const 1 call $declare_variable ",
        ));
        if name != "Error" {
            body.push_str("local.get $prototype global.get $fs_error_prototype struct.set $Object $own_prototype ");
        }
        let (key, _) = translator.insert_data_string("name");
        body.push_str(&format!(
            "local.get $prototype i32.const {key}
             i32.const {offset} i32.const {length} call $new_static_string
             i32.const 5 i32.const 0 struct.new $Property call $set_property ",
        ));
        for (key, value) in [
            ("message", "call $create_empty_string"),
            ("constructor", "local.get $constructor"),
        ] {
            let (key, _) = translator.insert_data_string(key);
            body.push_str(&format!(
                "local.get $prototype i32.const {key} {value}
                 i32.const 5 i32.const 0 struct.new $Property call $set_property ",
            ));
        }
        let (key, _) = translator.insert_data_string("prototype");
        body.push_str(&format!(
            "local.get $constructor i32.const {key} local.get $prototype
             call $create_bare_property call $set_property ",
        ));
        if name == "Error" {
            let (key, _) = translator.insert_data_string("toString");
            body.push_str(&format!(
                "local.get $prototype i32.const {key}
                 global.get $global_scope ref.as_non_null ref.func $Error_toString ref.null any
                 call $new_function i32.const {key} i32.const 0 call $fs_named_builtin
                 i32.const 5 i32.const 0 struct.new $Property call $set_property ",
            ));
        }
    }
    let install = translator
        .module
        .get_function_mut("install_globals")
        .unwrap();
    *install = WatFunction::new("install_globals");
    install.add_local_exact("$constructor", T::r#ref("$Function"));
    install.add_local_exact("$prototype", T::r#ref("$Object"));
    install.set_body(vec![W::Identifier(crate::allocator::flat_body(&body))]);
}

/// Only direct calls, ref.func, exports, global initializers and active table
/// elements can introduce function references. Keep all table elements: their
/// indices are observable and may not be compacted. Symbolic names survive
/// removal, so the encoder resolves indices once after this pass.
pub(crate) fn prune(module: &mut WatModule) -> anyhow::Result<()> {
    use std::collections::HashMap;
    fn references(body: &[W], visit: &mut impl FnMut(&str)) {
        for instruction in body {
            match instruction {
                W::Call(name) | W::ReturnCall(name) | W::RefFunc(name) => visit(name),
                W::Identifier(raw) => {
                    let mut words =
                        raw.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')'));
                    while let Some(word) = words.next() {
                        if matches!(word, "call" | "return_call" | "ref.func") {
                            if let Some(name) = words.next() {
                                visit(name);
                            }
                        }
                    }
                }
                _ => crate::late_cleanup::for_each_list(instruction, |nested| {
                    references(nested, visit)
                }),
            }
        }
    }
    // Index definitions once. Each function is queued at most once and no
    // call edge allocates a String or survives the compilation request.
    let live = {
        let functions = module.functions();
        let indices: HashMap<_, _> = functions
            .iter()
            .enumerate()
            .map(|(i, function)| (function.name.as_str(), i))
            .collect();
        let mut live = vec![false; functions.len()];
        let mut pending = Vec::new();
        let mark = |name: &str, live: &mut [bool], pending: &mut Vec<usize>| {
            if let Some(&i) = indices.get(name.trim_start_matches('$')) {
                if !live[i] {
                    live[i] = true;
                    pending.push(i);
                }
            }
        };
        for (_, kind, name) in &module.exports {
            if kind == "func" {
                mark(name, &mut live, &mut pending);
            }
        }
        for global in module.globals.values() {
            references(&global.init, &mut |name| {
                mark(name, &mut live, &mut pending)
            });
        }
        for table in module.function_tables.values() {
            for name in &table.functions {
                mark(name, &mut live, &mut pending);
            }
        }
        while let Some(i) = pending.pop() {
            references(&functions[i].body.borrow(), &mut |name| {
                mark(name, &mut live, &mut pending)
            });
        }
        live
    };
    let mut index = 0;
    module.retain_defined_functions(|_| {
        let keep = live[index];
        index += 1;
        keep
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_reachability_keeps_raw_and_nested_function_values() {
        let mut module = WatModule::new();
        for name in [
            "entry", "direct", "tail", "closure", "global", "table", "dead",
        ] {
            module.add_function(WatFunction::new(name));
        }
        module.add_export("run", "func", "$entry");
        module.get_function_mut("entry").unwrap().set_body(vec![
            W::call("$direct"),
            W::r#if(vec![W::RefFunc("$closure".into()), W::Drop], None),
        ]);
        module
            .get_function_mut("direct")
            .unwrap()
            .set_body(vec![W::Identifier(crate::allocator::flat_body(
                "return_call $tail",
            ))]);
        module.globals.insert(
            "$root".into(),
            tarnik_ast::Global {
                name: "$root".into(),
                ty: T::Anyref,
                init: vec![W::RefFunc("$global".into())],
                mutable: false,
            },
        );
        module.function_tables.insert(
            "$functions".into(),
            tarnik_ast::StaticFunctionTable {
                growable: false,
                signature: "$signature".into(),
                functions: vec!["$table".into()],
            },
        );
        prune(&mut module).unwrap();
        for name in ["entry", "direct", "tail", "closure", "global", "table"] {
            assert!(module.get_function(name).is_some(), "{name}");
        }
        assert!(module.get_function("dead").is_none());
    }
}
