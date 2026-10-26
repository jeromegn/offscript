use jawsm::WasmTranslator;
use tarnik_ast::{WasmType, WatFunction, WatInstruction as W};

pub fn emit(translator: &mut WasmTranslator, has_buffers: bool) {
    if has_buffers {
        translator.module.add_type(
            "$fs_buffer",
            WasmType::Array {
                mutable: true,
                ty: Box::new(WasmType::F64),
            },
        );
    }
    // ECMAScript ToInt32: truncate and reduce modulo 2^32, including NaN and
    // infinities. Above 2^84 every finite binary64 value is a multiple of 2^32.
    // Dividing/multiplying by 2^32 is exact; the remaining subtraction is exact
    // for large operands (Sterbenz) and leaves a value safely inside i64 range.
    let mut function = WatFunction::new("fs_to_int32");
    function.add_param("$value", &WasmType::F64);
    function.add_result(WasmType::F64);
    function.add_local_exact("$result", WasmType::F64);
    function.add_instructions(vec![
        W::local_get("$value"),
        W::Identifier("f64.abs\n".into()),
        W::f64_const(19342813113834066795298816.0),
        W::F64Lt,
        W::r#if(
            vec![
                W::local_get("$value"),
                W::local_get("$value"),
                W::f64_const(4294967296.0),
                W::F64Div,
                W::F64Trunc,
                W::f64_const(4294967296.0),
                W::F64Mul,
                W::F64Sub,
                W::I64TruncF64S,
                W::I32WrapI64,
                W::F64ConvertI32S,
                W::local_set("$result"),
            ],
            None,
        ),
        W::local_get("$result"),
    ]);
    translator.module.add_function(function);
}
