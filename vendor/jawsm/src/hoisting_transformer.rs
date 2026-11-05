use tarnik_ast::{
    rewrite::{nested_lists, rewrite_list},
    InstructionsList, InstructionsListWrapped, WasmType, WatFunction, WatInstruction, WatModule,
};

use crate::{VarType, VAR_WITHOUT_INITIALIZER};
use std::collections::HashSet;

// This is a WAT code transformer that will rewrite `$declare_variable` calls for `var` type
// variables and function declarations to handle hoisting.
//
// In JavaScript hoisting means a `var` variable will be available in the entire function scope.
// Function declaration hoisting means that function definitions will be moved to the beginning of
// the scope. An example for vars:
//
//     console.log(foo);
//     if (false) {
//       while (false) {
//          var foo = 1;
//       }
//     }
//
//  `console.log` call will output `undefined` rather than throwing a ReferenceError, cause any var
//  declaration will be moved to the beginning of a function (or a global) scope. The code above
//  essentially becomes an equivalent of:
//
//     var foo;
//     console.log(foo);
//     if (false) {
//         while (false) {
//             foo = 1;
//         }
//     }
//
// Function hoisting mostly means moving declarations to the beginning, for example this code will
// properly call the `foo()` function:
//
//      foo();
//
//      function foo() {
//          console.log("It works!");
//      }
//
//  The HoistingTransformer works with the following principle:
//
//  1. Inspect each of the functions in the module
//  2. Traverse the function body and all of the blocks (loops, ifs etc)
//  3. Find calls to `$declare_variable` that are preceeded by i32 value equal to
//     `VarType::Var.to_i32()`, `VAR_WITHOUT_INITIALIZER`, or `VarType::Function.to_i32()`
//  4. For declarations of type `Var` it will:
//     a. grab the arguments of the `$declare_variable` call
//     b. replace the `$declare_variable` call with an equivalent `$assign_variable` call (the only
//        thing that differs in the signature is that `$assign_variable doesn't need the 4th
//        argument, ie variable type)
//        A bare declaration has no assignment at its source position.
//     c. replace the value in original `$declare_variable` arguments with `ref.null any`, which
//        means `undefined`
//     d. add the modified declaration call and arguments to the list of declarations to be hoisted
//  5. For declaration of type `Function` it will:
//     a. remove the function declaration and arguments from the code
//     b. add the declaration to the list of declarations to be hoisted
//  6. Deduplicate var bindings and initialize them at function-scope entry.
//     Initialize function declarations after parameters, preserving source order.
pub struct HoistingTransformer<'a> {
    module: &'a mut WatModule,
}

impl<'a> HoistingTransformer<'a> {
    pub fn new(module: &'a mut WatModule) -> Self {
        Self { module }
    }

    pub fn transform(mut self) {
        self._transform();
    }

    fn _transform(&mut self) {
        let keys = self.module.function_keys();
        for key in keys {
            let body = self.module.get_function_by_key_unchecked(key).body.clone();
            let declarations = gather_declarations(self.module, &body);
            if !declarations.is_empty() {
                let (mut variables, functions) = partition_declarations(declarations);
                let mut body = body.borrow_mut();
                let scope = body.iter().position(|i| *i == WatInstruction::local_set("$scope"))
                    .expect("hoisted declarations need a function scope") + 1;
                if let Some(arguments) = body.iter().position(|i| *i == WatInstruction::call("$arguments_declared")) {
                    // A module wrapper's functions belong to its environment's
                    // initialization, which a generator's prologue performs:
                    // keep them before the marker that starts the body.
                    let module = body.contains(&WatInstruction::call("$fs_module_environment"));
                    let at = if module { arguments } else { arguments + 1 };
                    body.splice(at..at, functions);
                    if let Some(body_scope) = body.iter().position(|i| *i == WatInstruction::call("$fs_body_variable_scope")) {
                        // Parameters have already been initialized in their own
                        // environment. Initialize each body var separately,
                        // copying a same-named parameter when necessary.
                        let mut body_vars = Vec::new();
                        for declaration in variables.chunks(5) {
                            assert_eq!(declaration.len(), 5, "unexpected hoisted var shape");
                            assert_eq!(declaration[0], WatInstruction::local_get("$scope"));
                            // Independent units carry canonical-name addresses
                            // as immutable imports. Keep that symbolic operand:
                            // its identity is for analysis, its address is bound
                            // only when this unit links into a realm.
                            assert!(declaration[1].i32_identity().is_some());
                            body_vars.extend([
                                declaration[0].clone(), declaration[1].clone(),
                                WatInstruction::call("$fs_declare_body_var"),
                            ]);
                        }
                        body.splice(body_scope + 1..body_scope + 1, body_vars);
                    } else {
                        // Simple parameter lists share their variable scope.
                        body.splice(scope..scope, variables);
                    }
                } else {
                    variables.extend(functions);
                    body.splice(scope..scope, variables);
                }
            }
        }
    }
}

fn partition_declarations(declarations: Vec<InstructionsList>) -> (InstructionsList, InstructionsList) {
    let mut seen = HashSet::new();
    let mut variables = Vec::new();
    let mut functions = Vec::new();
    for declaration in declarations {
        if declaration[declaration.len() - 2] == WatInstruction::I32Const(4) {
            if let Some(id) = declaration[1].i32_identity() {
                if !seen.insert(id) { continue; }
            }
            variables.extend(declaration);
        } else {
            functions.extend(declaration);
        }
    }
    (variables, functions)
}

/// Declarations in a block-type instruction's lists: moved to `result`, or,
/// for a class static block or a script's entry, to the block's start.
fn gather_block(module: &WatModule, instr: &WatInstruction, result: &mut Vec<InstructionsList>) {
    if let WatInstruction::Block { label, instructions, .. } = instr {
        // A class static block is its own var scope: its declarations are
        // hoisted to the start of the block, which already holds the block's
        // scope, rather than to the enclosing function's scope.
        if label == "$fs_static_block_boundary" {
            let declarations = gather_declarations(module, instructions);
            let (mut variables, functions) = partition_declarations(declarations);
            variables.extend(functions);
            instructions.borrow_mut().splice(0..0, variables);
            return;
        }
        if label == "$fs_script_boundary" {
            // Script entry owns its var/function declarations. Process the
            // block separately, retaining the caller's phase hook and the
            // initial strict-mode assignment before instantiation.
            let declarations = gather_declarations(module, instructions);
            let (mut variables, mut functions) = partition_declarations(declarations);
            let mut block = instructions.borrow_mut();
            if let Some(lexical) = block.iter().position(|i| *i == WatInstruction::local_set("$fs_eval_lexical_scope")) {
                // Only the declaration target changes. Function creation must
                // keep the eval's lexical Scope, including uninitialized cells.
                let mut start = 0;
                for at in 0..functions.len() {
                    if functions[at] == WatInstruction::call("$declare_variable") {
                        assert_eq!(functions[start], WatInstruction::local_get("$scope"));
                        functions[start] = WatInstruction::local_get("$fs_eval_var_environment");
                        start = at + 1;
                    }
                }
                block.splice(lexical + 1..lexical + 1, functions);
            } else {
                variables.extend(functions);
            }
            let insertion = block.iter()
                .position(|i| *i == WatInstruction::call("$fs_script_lexicals_instantiated"))
                .map_or(2, |index| index + 1);
            block.splice(insertion..insertion, variables);
            return;
        }
    }
    for nested in nested_lists(instr) {
        result.append(&mut gather_declarations(module, &nested));
    }
}

/// Rewrite `list` and the lists nested in it, moving declarations out (into
/// the result) as described above. A list with declarations is rebuilt once
/// (`tarnik_ast::rewrite`), so removing many from a long list does not move
/// the rest of it each time; a list without stays as it is.
fn gather_declarations(module: &WatModule, list: &InstructionsListWrapped) -> Vec<InstructionsList> {
    let mut result = Vec::new();
    let declares = |instr: &WatInstruction| matches!(instr, WatInstruction::Call(name) if name == "$declare_variable");
    if !list.borrow().iter().any(declares) {
        let blocks: Vec<_> = list.borrow().iter().filter(|instr| instr.is_block_type()).cloned().collect();
        for block in &blocks {
            gather_block(module, block, &mut result);
        }
        return result;
    }
    rewrite_list(module, list, &mut |rewriter, instr| {
        if instr.is_block_type() {
            gather_block(module, &instr, &mut result);
            return Some(instr);
        }
        if matches!(&instr, WatInstruction::Call(name) if name == "$declare_variable") {
            let args = rewriter.arguments(&instr);
            // Some generated `$declare_variable` calls are not source
            // variable declarations (for example, calls produced by
            // special lowering paths). Only rewrite the canonical
            // four-argument form with an explicit variable kind.
            if let Some(WatInstruction::I32Const(var_type)) =
                args.get(3).and_then(|argument| argument.first()).cloned()
            {
                if var_type == VarType::Var.to_i32() || var_type == VAR_WITHOUT_INITIALIZER {
                    // it's a variable. First, let's change the instruction to assign
                    // variable
                    let new_instructions = if var_type == VAR_WITHOUT_INITIALIZER {
                        vec![WatInstruction::Nop]
                    } else { [
                        &args[0],
                        &args[1],
                        &args[2],
                        vec![WatInstruction::call("$assign_variable")].as_slice(),
                    ]
                    .concat() };

                    let replaced = rewriter.replace_call_with_arguments(&instr, new_instructions);

                    // then push the declaration to the list of declarations
                    result.push(
                        [
                            &args[0],
                            &args[1],
                            vec![WatInstruction::ref_null_any()].as_slice(),
                            &[WatInstruction::I32Const(VarType::Var.to_i32())],
                            vec![WatInstruction::call("$declare_variable")].as_slice(),
                        ]
                        .concat(),
                    );
                    return if replaced.is_some() { None } else { Some(instr) };
                } else if var_type == VarType::Function.to_i32() {
                    // it's a function declaration, we need to get it to the beginning
                    // of the current function, so just remove it from here and add to
                    // the rest of hoisted declarations
                    let old = rewriter.replace_call_with_arguments(&instr, Vec::new());

                    result.push(old.unwrap());
                    return None;
                }
            }
        }
        Some(instr)
    });

    result
}
