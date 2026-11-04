//! Dense, append-only collections. Only the initialized prefix is iterable;
//! source programs cannot index, delete, resize, or mutate during iteration.
use crate::{ir::Program, lower::wasm_type};
use jawsm::WasmTranslator;
use tarnik_ast::{Nullable, StructField, WasmType, WatFunction, WatInstruction as W};

pub fn name(id: usize) -> String {
    format!("$fs_array_{id}")
}
pub fn data_name(id: usize) -> String {
    format!("$fs_array_data_{id}")
}
pub fn new_name(id: usize) -> String {
    format!("$fs_array_new_{id}")
}
pub fn push_name(id: usize) -> String {
    format!("$fs_array_push_{id}")
}

pub fn emit_types_and_helpers(program: &Program, translator: &mut WasmTranslator) {
    for (id, array) in program.arrays.iter().enumerate() {
        if array.group != id {
            continue;
        }
        let element = wasm_type(&array.element, program);
        let storage = match &element {
            WasmType::Ref(name, _) => WasmType::Ref(name.clone(), Nullable::True),
            _ => element.clone(),
        };
        let default = if storage == WasmType::F64 {
            W::f64_const(0.0)
        } else {
            W::ref_null(storage.clone())
        };
        let data_ref = WasmType::Ref(data_name(id).into(), Nullable::False);
        let array_ref = WasmType::Ref(name(id).into(), Nullable::False);
        translator.module.add_type(
            data_name(id),
            WasmType::Array {
                mutable: true,
                ty: Box::new(storage),
            },
        );
        translator.module.add_type(
            name(id),
            WasmType::Struct(vec![
                StructField {
                    name: Some("$data".into()),
                    ty: data_ref.clone(),
                    mutable: true,
                },
                StructField {
                    name: Some("$length".into()),
                    ty: WasmType::I32,
                    mutable: true,
                },
            ]),
        );
        let mut new = WatFunction::new(new_name(id).trim_start_matches('$'));
        new.add_result(array_ref.clone());
        new.add_instructions(vec![
            default.clone(),
            W::i32_const(8),
            W::ArrayNew(data_name(id).into()),
            W::i32_const(0),
            W::StructNew(name(id).into()),
        ]);
        translator.module.add_function(new);
        let mut push = WatFunction::new(push_name(id).trim_start_matches('$'));
        push.add_param("$array", &array_ref);
        push.add_param("$value", &element);
        push.add_local_exact("$data", data_ref.clone());
        push.add_local_exact("$grown", data_ref);
        push.add_local_exact("$length", WasmType::I32);
        push.add_local_exact("$capacity", WasmType::I32);
        push.add_instructions(vec![
            W::local_get("$array"),
            W::struct_get(name(id), "$data"),
            W::local_set("$data"),
            W::local_get("$array"),
            W::struct_get(name(id), "$length"),
            W::local_set("$length"),
            W::local_get("$data"),
            W::ArrayLen,
            W::local_set("$capacity"),
            W::local_get("$length"),
            W::local_get("$capacity"),
            W::I32Eq,
            W::r#if(
                vec![
                    // Resource limit, not a type/bounds check. Avoid wrapping the
                    // capacity on doubling even if the VM can allocate huge arrays.
                    W::local_get("$capacity"),
                    W::i32_const(1 << 30),
                    W::I32GeU,
                    W::r#if(vec![W::Identifier("unreachable\n".into())], None),
                    default,
                    W::local_get("$capacity"),
                    W::i32_const(2),
                    W::I32Mul,
                    W::ArrayNew(data_name(id).into()),
                    W::local_set("$grown"),
                    W::local_get("$grown"),
                    W::i32_const(0),
                    W::local_get("$data"),
                    W::i32_const(0),
                    W::local_get("$length"),
                    W::ArrayCopy(data_name(id).into(), data_name(id).into()),
                    W::local_get("$array"),
                    W::local_get("$grown"),
                    W::struct_set(name(id), "$data"),
                    W::local_get("$grown"),
                    W::local_set("$data"),
                ],
                None,
            ),
            W::local_get("$data"),
            W::local_get("$length"),
            W::local_get("$value"),
            W::ArraySet(data_name(id).into()),
            W::local_get("$array"),
            W::local_get("$length"),
            W::i32_const(1),
            W::I32Add,
            W::struct_set(name(id), "$length"),
        ]);
        translator.module.add_function(push);
    }
}
