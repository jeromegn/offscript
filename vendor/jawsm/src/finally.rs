//! Turn abrupt completion into explicit state before executing a finalizer.
//! A finalizer's own return/throw/branch overrides the saved completion.
use tarnik_ast::{InstructionsList, Signature, WasmType as T, WatFunction, WatInstruction as W};

pub fn lower(
    function: &mut WatFunction,
    body: InstructionsList,
    cleanup: InstructionsList,
) -> InstructionsList {
    lower_with_completion(function, body, |_| cleanup)
}

/// Whether a branch in `body` targets a label defined outside it, leaving the
/// construct without reaching its normal exit. Raw text that may branch counts.
pub fn branches_out(body: &[W]) -> bool {
    fn visit(body: &[W], labels: &mut Vec<tarnik_ast::Name>) -> bool {
        body.iter().any(|instruction| match instruction {
            W::Br(label) | W::BrIf(label) => !labels.contains(label),
            W::Identifier(text) => text.contains("br"),
            W::Block {
                label,
                instructions,
                ..
            }
            | W::Loop {
                label,
                instructions,
            } => {
                labels.push(label.clone());
                let escapes = visit(&instructions.borrow(), labels);
                labels.pop();
                escapes
            }
            W::If { then, r#else } => {
                visit(&then.borrow(), labels)
                    || r#else.as_ref().is_some_and(|b| visit(&b.borrow(), labels))
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                visit(&try_block.borrow(), labels)
                    || catches.iter().any(|(_, b)| visit(&b.borrow(), labels))
                    || catch_all
                        .as_ref()
                        .is_some_and(|b| visit(&b.borrow(), labels))
            }
            _ => false,
        })
    }
    visit(body, &mut Vec::new())
}

// Some finalizers (notably IteratorClose) must preserve a pre-existing throw
// over errors raised by cleanup. Expose the saved completion kind to them.
pub fn lower_with_completion(
    function: &mut WatFunction,
    body: InstructionsList,
    cleanup: impl FnOnce(&str) -> InstructionsList,
) -> InstructionsList {
    lower_with_completion_and_value(function, body, |_, kind, _| cleanup(kind))
}

pub fn lower_with_completion_and_value(
    function: &mut WatFunction,
    body: InstructionsList,
    cleanup: impl FnOnce(&mut WatFunction, &str, &str) -> InstructionsList,
) -> InstructionsList {
    let kind = function.add_local("$completion", T::I32);
    let value = function.add_local("$completion_value", T::Anyref);
    let done = format!("$finally{}", kind);
    let mut branches = Vec::new();
    let body = rewrite(&body, &kind, &value, &done, &mut Vec::new(), &mut branches);
    let generator_context = function.local_exists("$__generator_context");
    let mut catches = vec![(
        "$JSException".into(),
        vec![W::local_set(&value), W::i32_const(2), W::local_set(&kind)],
    )];
    if generator_context {
        catches.push((
            "$GeneratorReturn".into(),
            vec![W::local_set(&value), W::i32_const(-1), W::local_set(&kind)],
        ));
    }
    let mut result = vec![
        W::i32_const(0),
        W::local_set(&kind),
        W::block(
            &done,
            Signature::default(),
            vec![W::r#try(body, catches, None)],
        ),
    ];
    result.extend(cleanup(function, &kind, &value));
    for (code, action) in [
        (1, vec![W::local_get(&value), W::Return]),
        (2, vec![W::local_get(&value), W::throw("$JSException")]),
    ] {
        result.extend([
            W::local_get(&kind),
            W::i32_const(code),
            W::I32Eq,
            W::r#if(action, None),
        ]);
    }
    if generator_context {
        result.extend([
            W::local_get(&kind),
            W::i32_const(-1),
            W::I32Eq,
            W::r#if(
                vec![W::local_get(&value), W::throw("$GeneratorReturn")],
                None,
            ),
        ]);
    }
    for (index, label) in branches.iter().enumerate() {
        result.extend([
            W::local_get(&kind),
            W::i32_const(index as i32 + 3),
            W::I32Eq,
            W::r#if(vec![W::br(label)], None),
        ]);
    }
    result
}

fn rewrite(
    body: &[W],
    kind: &str,
    value: &str,
    done: &str,
    labels: &mut Vec<tarnik_ast::Name>,
    branches: &mut Vec<tarnik_ast::Name>,
) -> InstructionsList {
    let mut result = Vec::new();
    for instruction in body {
        match instruction {
            W::Return => result.extend([
                W::local_set(value),
                W::i32_const(1),
                W::local_set(kind),
                W::br(done),
            ]),
            W::Br(label) | W::BrIf(label) if !labels.contains(label) => {
                let index = branches.iter().position(|b| b == label).unwrap_or_else(|| {
                    branches.push(label.clone());
                    branches.len() - 1
                });
                let action = vec![
                    W::i32_const(index as i32 + 3),
                    W::local_set(kind),
                    W::br(done),
                ];
                if matches!(instruction, W::BrIf(_)) {
                    result.push(W::r#if(action, None));
                } else {
                    result.extend(action);
                }
            }
            W::Block {
                label,
                signature,
                instructions,
            } => {
                labels.push(label.clone());
                let inner = rewrite(&instructions.borrow(), kind, value, done, labels, branches);
                labels.pop();
                result.push(W::block(label, signature.as_ref().clone(), inner));
            }
            W::Loop {
                label,
                instructions,
            } => {
                labels.push(label.clone());
                let inner = rewrite(&instructions.borrow(), kind, value, done, labels, branches);
                labels.pop();
                result.push(W::r#loop(label, inner));
            }
            W::If { then, r#else } => {
                let yes = rewrite(&then.borrow(), kind, value, done, labels, branches);
                let no = r#else
                    .as_ref()
                    .map(|b| rewrite(&b.borrow(), kind, value, done, labels, branches));
                result.push(W::r#if(yes, no));
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                let inner = rewrite(&try_block.borrow(), kind, value, done, labels, branches);
                let catches = catches
                    .iter()
                    .map(|(tag, b)| {
                        (
                            tag.clone(),
                            rewrite(&b.borrow(), kind, value, done, labels, branches),
                        )
                    })
                    .collect();
                let all = catch_all
                    .as_ref()
                    .map(|b| rewrite(&b.borrow(), kind, value, done, labels, branches));
                result.push(W::r#try(inner, catches, all));
            }
            other => result.push(other.clone()),
        }
    }
    result
}
