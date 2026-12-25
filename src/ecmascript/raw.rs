use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W};
pub(crate) fn raw(
    module: &mut tarnik_ast::WatModule,
    name: &str,
    params: &[(&str, T)],
    result: Option<T>,
    locals: &[(&str, T)],
    body: &str,
) {
    // A runtime stub of the same name (vendor/jawsm/src/wasm.rs declares
    // one so its code can call this function) takes this body.
    if let Some(function) = module.get_function_mut(name) {
        function.locals.clear();
        function.body.borrow_mut().clear();
        if tarnik_ast::keep_body(name) {
            for (name, ty) in locals {
                function.add_local_exact(*name, ty.clone());
            }
            function.add_instruction(W::Identifier(crate::allocator::flat_body(body)));
        }
        return;
    }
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

// flat_body tokenizes instructions on whitespace. Remove WAT line comments
// before flattening, only for bodies retained in this runtime.
pub(super) fn raw_with_comments(
    module: &mut tarnik_ast::WatModule,
    name: &str,
    params: &[(&str, T)],
    result: Option<T>,
    locals: &[(&str, T)],
    body: &str,
) {
    let mut code = String::new();
    if tarnik_ast::keep_body(name) {
        code.reserve(body.len());
        for line in body.lines() {
            code.push_str(line.split_once(";;").map_or(line, |(prefix, _)| prefix));
            code.push('\n');
        }
    }
    raw(module, name, params, result, locals, &code);
}
