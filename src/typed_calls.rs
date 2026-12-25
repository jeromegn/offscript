//! Typed calls.
//!
//! `numeric_locals` rewrites a strict hinted caller's `fs_call_scalar` sites
//! whose callee name belongs to a function with a typed entry: each argument
//! becomes a tagged `(f64, anyref)` pair (a Number travels unboxed, marked by
//! the tag object), and the call becomes `fs_call_typed` (or
//! `fs_call_typed_tagged`, whose consumer takes the tagged result). Those
//! first make the ordinary call. Once code indices are assigned
//! (`function_tables`, `call_arguments`), this pass adds the direct path,
//! inlined at each call site: a JS function's code index selects its entry
//! in a table parallel to the JS code table. A typed entry receives the
//! pairs and returns one, skipping the execution-context protocol, which its
//! body provably does not observe; any other callee gets exactly the call it
//! got before, after one test.
use std::collections::HashMap;

use anyhow::Result;
use tarnik_ast::{
    Signature, StaticFunctionTable, TypeDefinition, WasmType as T, WatFunction,
    WatInstruction as W, WatModule,
};

use crate::numeric_locals::{TAGGED_VALUE, TYPED_RESULT, TYPED_RESULT_TAGGED, parse_typed_call};
use crate::type_hints::{TYPED_COUNT, TYPED_FUNCTION, TYPED_SLOTS, slot_number, slot_value};

const TABLE: &str = "$fs_typed_code_table";
const SIGNATURE: &str = "$fs_typed_signature";
const FALLBACK: &str = "$fs_typed_fallback";

#[derive(Debug, Default)]
pub(crate) struct Stats {
    /// Typed entries reachable from typed calls.
    pub entries: usize,
    /// Functions whose typed call sites were inlined.
    pub functions: usize,
}

fn signature_params() -> Vec<(Option<tarnik_ast::Name>, T)> {
    let mut params = vec![
        (Some(TYPED_FUNCTION.into()), T::ref_null("$Function")),
        (Some("$parentScope".into()), T::r#ref("$Scope")),
        (Some("$this".into()), T::Anyref),
    ];
    for index in 0..TYPED_SLOTS {
        params.push((Some(slot_number(index).into()), T::F64));
        params.push((Some(slot_value(index).into()), T::Anyref));
    }
    params.push((Some(TYPED_COUNT.into()), T::I32));
    params.push((Some("$meta".into()), T::Anyref));
    params
}

fn code_is_index(module: &WatModule) -> bool {
    module.types.iter().any(|definition| {
        let types: Vec<_> = match definition {
            TypeDefinition::Type(name, ty) => vec![(name, ty)],
            TypeDefinition::Rec(types) => types.iter().map(|(n, t)| (n, t)).collect(),
        };
        types.into_iter().any(|(name, ty)| {
            name == "$Function"
                && matches!(ty, T::Struct(fields) if fields.iter().any(|field| {
                    field.name.as_deref() == Some("func") && field.ty == T::I32
                }))
        })
    })
}

pub(crate) fn install(
    module: &mut WatModule,
    typed: &[(String, String, u8)],
) -> Result<Option<Stats>> {
    if !module
        .all_functions()
        .iter()
        .any(|f| parse_typed_call(&format!("${}", f.name)).is_some())
    {
        return Ok(None);
    }
    let Some(code) = module.function_tables.get(tarnik_ast::NameText::new("$fs_js_code_table")) else {
        return Ok(None);
    };
    if !code_is_index(module) {
        return Ok(None);
    }
    let params = signature_params();
    let results = vec![T::Anyref];
    let typed: HashMap<&str, (&str, u8)> = typed
        .iter()
        .filter(|(_, entry, _)| {
            module
                .get_function(entry.trim_start_matches('$'))
                .is_some_and(|f| {
                    f.params
                        .iter()
                        .map(|(_, ty)| ty)
                        .eq(params.iter().map(|(_, ty)| ty))
                        && f.results == results
                })
        })
        .map(|(callee, entry, required)| (callee.as_str(), (entry.as_str(), *required)))
        .collect();
    let mut stats = Stats::default();
    let mut table = Vec::new();
    // One byte per code index: the argument slots that must hold tagged
    // Numbers for its typed entry, or 0 without one. Any other call keeps
    // its ordinary path, without entering the table.
    let mut flags = Vec::new();
    for name in &code.functions {
        match typed.get(name.as_str()) {
            Some((entry, required)) => {
                stats.entries += 1;
                table.push((*entry).to_owned().into());
                flags.push(*required);
            }
            None => {
                table.push(FALLBACK.to_owned());
                flags.push(0);
            }
        }
    }
    if stats.entries == 0 {
        // Nothing to reach directly: typed calls keep their ordinary path.
        return Ok(Some(stats));
    }
    let mut fallback = WatFunction::new(FALLBACK.trim_start_matches('$'));
    fallback.params = params;
    fallback.results = results;
    module.add_type(
        SIGNATURE,
        T::Func {
            name: None,
            signature: Box::new(Signature {
                params: fallback.params.clone(),
                result: Some(T::Anyref),
            }),
        },
    );
    // Only reached through the table for a code index whose flag is clear,
    // which no dispatch does; kept so that every table entry is valid.
    let mut body = vec![W::local_get(TYPED_FUNCTION), W::local_get("$this")];
    for index in 0..TYPED_SLOTS {
        body.extend([
            W::local_get(slot_number(index)),
            W::local_get(slot_value(index)),
            W::call(TAGGED_VALUE),
        ]);
    }
    body.extend([
        W::local_get(TYPED_COUNT),
        W::local_get("$meta"),
        W::call("$fs_call_scalar"),
    ]);
    fallback.set_body(body);
    module.add_function(fallback);
    module.function_tables.insert(
        TABLE.into(),
        StaticFunctionTable {
            growable: false,
            signature: SIGNATURE.into(),
            functions: table.into_iter().map(Into::into).collect(),
        },
    );
    let (flags, _) = module.add_data(flags);
    for function in module.all_functions_mut() {
        if !any_call(&function.body.borrow()) {
            continue;
        }
        let body = inline(&function.body.borrow(), flags);
        function.set_body(body);
        for (name, ty) in temporaries() {
            function.add_local_exact(name, ty);
        }
        stats.functions += 1;
    }
    Ok(Some(stats))
}

fn is_typed_call(name: &str) -> bool {
    parse_typed_call(name).is_some()
}

fn any_call(list: &[W]) -> bool {
    list.iter().any(|w| match w {
        W::Call(name) => is_typed_call(name),
        W::Block { instructions, .. } | W::Loop { instructions, .. } => {
            any_call(&instructions.borrow())
        }
        W::If { then, r#else } => {
            any_call(&then.borrow()) || r#else.as_ref().is_some_and(|e| any_call(&e.borrow()))
        }
        W::Try {
            try_block,
            catches,
            catch_all,
        } => {
            any_call(&try_block.borrow())
                || catches.iter().any(|(_, c)| any_call(&c.borrow()))
                || catch_all.as_ref().is_some_and(|c| any_call(&c.borrow()))
        }
        _ => false,
    })
}

fn temporary(name: &str) -> String {
    format!("$fs_typed_call_{}", name.trim_start_matches('$'))
}

fn temporaries() -> Vec<(String, T)> {
    let mut locals = vec![
        (temporary("func"), T::Anyref),
        (temporary("this"), T::Anyref),
        (temporary("count"), T::I32),
        (temporary("meta"), T::Anyref),
        (temporary("function"), T::ref_null("$Function")),
        (temporary("receiver"), T::Anyref),
        (temporary("result_number"), T::F64),
        (temporary("result"), T::Anyref),
        (temporary("done"), T::I32),
        (temporary("required"), T::I32),
        (temporary("ok"), T::I32),
    ];
    for index in 0..TYPED_SLOTS {
        locals.push((temporary(&format!("f{index}")), T::F64));
        locals.push((temporary(&format!("r{index}")), T::Anyref));
    }
    locals
}

/// One typed call, its operands already on the stack. They move to locals
/// (in reverse), so both paths can use them; the result is left on the
/// stack as the call's was: a value, or with `tagged` the tagged pair.
/// `mask` marks the slots known to hold tagged Numbers.
fn dispatch(tagged: bool, mask: u8, flags: usize) -> Vec<W> {
    let get = |name: &str| W::local_get(temporary(name));
    let set = |name: &str| W::local_set(temporary(name));
    let mut code = vec![set("meta"), set("count")];
    for index in (0..TYPED_SLOTS).rev() {
        code.extend([set(&format!("r{index}")), set(&format!("f{index}"))]);
    }
    code.extend([set("this"), set("func"), W::i32_const(0), set("done")]);
    // As the protocol does for a strict callee: an arrow function's `this`
    // is the one it captured.
    let mut direct = vec![
        get("this"),
        set("receiver"),
        get("function"),
        W::struct_get("$Function", "$builtin"),
        W::i32_const(i32::MIN),
        W::I32And,
        W::r#if(
            vec![
                get("function"),
                W::struct_get("$Function", "$this"),
                set("receiver"),
            ],
            None,
        ),
        get("function"),
        get("function"),
        W::struct_get("$Function", "$scope"),
        get("receiver"),
    ];
    for index in 0..TYPED_SLOTS {
        direct.extend([get(&format!("f{index}")), get(&format!("r{index}"))]);
    }
    direct.extend([
        get("count"),
        get("meta"),
        get("function"),
        W::struct_get("$Function", "$func"),
        W::CallIndirect {
            table: TABLE.into(),
            signature: SIGNATURE.into(),
        },
        W::call(if tagged {
            TYPED_RESULT_TAGGED
        } else {
            TYPED_RESULT
        }),
    ]);
    if tagged {
        direct.extend([set("result"), set("result_number")]);
    } else {
        direct.push(set("result"));
    }
    direct.extend([W::i32_const(1), set("done")]);
    // The typed entry runs when every slot it requires holds a Number,
    // tagged or boxed (it reads either). Slots known to be tagged need no
    // test, and the slots are not rewritten: values the call reads after
    // it stay as they were.
    // 0 or 1, so that it combines with other tests by `i32.and`.
    let required = |index: usize| {
        vec![
            get("required"),
            W::i32_const(index as i32),
            W::I32ShrU,
            W::i32_const(1),
            W::I32And,
        ]
    };
    let is = |index: usize, ty: &str| vec![get(&format!("r{index}")), W::ref_test(T::r#ref(ty))];
    let mut tests = Vec::new();
    for index in (0..TYPED_SLOTS).filter(|i| mask & (1 << i) == 0) {
        let mut number = is(index, crate::addition_pairs::NUMBER_TAG_TYPE);
        number.extend(is(index, "$Number"));
        number.extend([W::I32Or, W::I32Eqz]);
        number.push(W::r#if(vec![W::i32_const(0), set("ok")], None));
        tests.extend(required(index));
        tests.push(W::r#if(number, None));
    }
    // Only a callee requiring a slot not known to be tagged needs them.
    let mut check = vec![
        W::i32_const(1),
        set("ok"),
        get("required"),
        W::i32_const(!i32::from(mask)),
        W::I32And,
        W::r#if(tests, None),
    ];
    check.extend([get("ok"), W::r#if(direct, None)]);
    code.extend([
        get("func"),
        W::ref_test(T::r#ref("$Function")),
        W::r#if(
            vec![
                get("func"),
                W::ref_cast(T::r#ref("$Function")),
                W::local_tee(temporary("function")),
                W::struct_get("$Function", "$func"),
                W::I32Load8U(Some(format!("offset={flags}").into())),
                W::local_tee(temporary("required")),
                W::r#if(check, None),
            ],
            None,
        ),
    ]);
    let mut ordinary = crate::numeric_locals::ordinary_call(get);
    ordinary.push(set("result"));
    if tagged {
        ordinary.extend([W::F64Const(0.0), set("result_number")]);
    }
    code.extend([get("done"), W::I32Eqz, W::r#if(ordinary, None)]);
    if tagged {
        code.push(get("result_number"));
    }
    code.push(get("result"));
    code
}

fn inline(list: &[W], flags: usize) -> Vec<W> {
    use std::{cell::RefCell, rc::Rc};
    let wrap = |list: &tarnik_ast::InstructionsListWrapped| {
        Rc::new(RefCell::new(inline(&list.borrow(), flags)))
    };
    let mut out = Vec::with_capacity(list.len());
    for w in list {
        match w {
            W::Call(name) if is_typed_call(name) => {
                let (tagged, mask) = parse_typed_call(name).unwrap();
                out.extend(dispatch(tagged, mask, flags));
            }
            W::Block {
                label,
                signature,
                instructions,
            } => out.push(W::Block {
                label: label.clone(),
                signature: signature.clone(),
                instructions: wrap(instructions),
            }),
            W::Loop {
                label,
                instructions,
            } => out.push(W::Loop {
                label: label.clone(),
                instructions: wrap(instructions),
            }),
            W::If { then, r#else } => out.push(W::If {
                then: wrap(then),
                r#else: r#else.as_ref().map(wrap),
            }),
            W::Try {
                try_block,
                catches,
                catch_all,
            } => out.push(W::Try {
                try_block: wrap(try_block),
                catches: catches
                    .iter()
                    .map(|(tag, c)| (tag.clone(), wrap(c)))
                    .collect(),
                catch_all: catch_all.as_ref().map(wrap),
            }),
            other => out.push(other.clone()),
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    // Typed dispatch adds its argument masks after the source table.
    // Formatting a number into scratch must leave those masks intact.
    fn check_scratch(artifact: &crate::Artifact) {
        use wasmparser::{DataKind, Operator, Parser, Payload};

        let scratch: usize = artifact.wat.lines()
            .find_map(|line| line.trim_start().strip_prefix("(global $free_memory_offset "))
            .unwrap()
            .split_once("i32.const ").unwrap().1
            .trim_end_matches(')').parse().unwrap();
        for payload in Parser::new(0).parse_all(&artifact.wasm) {
            let Payload::DataSection(section) = payload.unwrap() else { continue };
            for segment in section {
                let segment = segment.unwrap();
                let DataKind::Active { memory_index: 0, offset_expr } = segment.kind else { continue };
                let Operator::I32Const { value } = offset_expr.get_operators_reader().read().unwrap() else {
                    panic!("expected a constant data offset");
                };
                let end = value as usize + segment.data.len();
                assert!(end <= scratch, "static data ends at {end}, scratch starts at {scratch}");
            }
        }
    }

    /// Allocations while running a checked TypeScript program, compiled with
    /// or without its type hints.
    pub(crate) fn allocations(source: &str, hints: bool) -> (String, i64) {
        let (javascript, facts) = crate::checked_javascript_with_hints(source, false).unwrap();
        let facts = if hints { facts } else { Default::default() };
        let artifact =
            crate::compile_javascript_with_hints(&javascript, Default::default(), &facts).unwrap();
        let hinted_functions: usize = artifact
            .wat
            .split("hinted_functions: ")
            .nth(1)
            .and_then(|rest| rest.split([',', ' ']).next()?.parse().ok())
            .unwrap();
        assert_eq!(hinted_functions != 0, hints);
        check_scratch(&artifact);
        let wasm = crate::regex_engine::link(
            wat::parse_str(crate::benchmark::instrument_allocations(&artifact.wat)).unwrap(),
        )
        .unwrap();
        let engine = crate::host::engine(false).unwrap();
        let module = wasmtime::Module::new(&engine, wasm).unwrap();
        let (mut store, instance) = crate::host::initialize(&engine, &module, false).unwrap();
        let counter = instance
            .get_global(&mut store, "offscript.allocations")
            .unwrap();
        let count = counter.get(&mut store).i64().unwrap();
        (String::from_utf8(store.into_data().stdout).unwrap(), count)
    }

    #[test]
    fn typed_calls_pass_computed_numbers_unboxed() {
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                // `mix` has a loop so that guarded leaf inlining leaves the
                // call in place; inlined, the plain call boxes no argument either.
                let source = |n: usize| {
                    format!(
                        "function mix(a: number, b: number): number {{ for (var once = 0; once < 1; once++); return a * b + 1; }}\n\
                         function run(n: number): number {{ var t = 0; for (var i = 0; i < n; i++) {{ t = mix(i, 0.5); }} return t; }}\n\
                         console.log(run({n}));"
                    )
                };
                let (plain_small, plain_small_count) = allocations(&source(1000), false);
                let (plain, plain_count) = allocations(&source(3000), false);
                let (hinted_small, hinted_small_count) = allocations(&source(1000), true);
                let (hinted, hinted_count) = allocations(&source(3000), true);
                assert_eq!((plain_small.as_str(), plain.as_str()), ("500.5\n", "1500.5\n"));
                assert_eq!((hinted_small, hinted), (plain_small, plain));
                // Per call: the argument box and the result box, then only
                // the result box (`i` travels as an f64).
                let plain_per_call = (plain_count - plain_small_count) / 2000;
                let hinted_per_call = (hinted_count - hinted_small_count) / 2000;
                assert_eq!((plain_per_call, hinted_per_call), (2, 1));
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
