use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};
pub(crate) fn raw(
    module: &mut tarnik_ast::WatModule,
    name: &str,
    params: &[(&str, T)],
    result: Option<T>,
    locals: &[(&str, T)],
    body: &str,
) {
    let mut function = WatFunction::new(name);
    for (name, ty) in params {
        function.add_param(*name, ty);
    }
    if let Some(ty) = result {
        function.add_result(ty);
    }
    if !tarnik_ast::keep_body(name) {
        module.add_function(function);
        return;
    }
    for (name, ty) in locals {
        function.add_local_exact(*name, ty.clone());
    }
    function.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
    module.add_function(function);
}
