//! TypeScript types as checked hints for the generic backend.
//!
//! `--mode js` checks a program with TypeScript and compiles the emitted
//! JavaScript. This module collects the checker's facts about each function
//! and attaches them to the matching functions of the parsed JavaScript, so
//! passes such as `numeric_locals` can speculate on them behind run-time
//! guards. A hint never needs to be right: see docs/typescript-hints.md.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ops::ControlFlow;
use std::rc::Rc;

use boa_ast::{
    function::{ClassElement, FormalParameterList, FunctionBody},
    visitor::{VisitWith, Visitor},
};
use boa_interner::{Interner, ToInternedString};
pub(crate) use jawsm::type_hints::{Fact, FunctionHint};
use tarnik_ast::{
    InstructionsList, InstructionsListWrapped, WasmType, WatFunction, WatInstruction as W,
};
use tsrs_ast::{Kind, Node, SourceFile};
use tsrs_checker::{Checker, TypeFlags};
use tsrs_core::P;

/// The facts for every function with a body, in source order. Programs from
/// several modules list each module's functions in bundle order.
#[derive(Clone, Debug, Default)]
pub struct TypeHints {
    functions: Vec<FunctionHint>,
}

impl TypeHints {
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }

    pub fn len(&self) -> usize {
        self.functions.len()
    }

    pub(crate) fn extend(&mut self, other: TypeHints) {
        self.functions.extend(other.functions);
    }
}

/// A testable fact about a TypeScript type, if there is one. Unions must
/// consist of numbers only (literal unions, numeric enums).
fn fact(t: P<tsrs_checker::Type>) -> Option<Fact> {
    let flags = t.flags();
    if flags.intersects(TypeFlags::Union) {
        let members = t.types();
        return (!members.is_empty() && members.iter().all(|&m| fact(m) == Some(Fact::Number)))
            .then_some(Fact::Number);
    }
    let number = TypeFlags::NumberLike | TypeFlags::EnumLiteral;
    (flags.intersects(TypeFlags::NumberLike) && (flags - number).is_empty()).then_some(Fact::Number)
}

fn is_hinted_function(node: P<Node>) -> bool {
    matches!(
        node.kind(),
        Kind::FunctionDeclaration
            | Kind::FunctionExpression
            | Kind::ArrowFunction
            | Kind::MethodDeclaration
            | Kind::Constructor
            | Kind::GetAccessor
            | Kind::SetAccessor
    ) && node.body().is_some()
}

fn identifier(node: Option<P<Node>>) -> Option<String> {
    node.filter(|n| n.kind() == Kind::Identifier)
        .map(|n| n.text().to_owned())
}

/// The name a call to this function most likely uses: its own name, or the
/// variable, property or class member it initializes.
fn caller_name(node: P<Node>) -> Option<String> {
    if node.kind() != Kind::ArrowFunction
        && let Some(name) = identifier(node.name())
    {
        return Some(name);
    }
    let parent = node.parent()?;
    match parent.kind() {
        Kind::VariableDeclaration | Kind::PropertyAssignment | Kind::PropertyDeclaration => {
            identifier(parent.name())
        }
        _ => None,
    }
}

/// Async functions and generators are rewritten into state machines after
/// lowering; their facts would not reach the code that runs.
fn suspends(node: P<Node>) -> bool {
    let generator = match node.kind() {
        Kind::FunctionDeclaration => node.as_function_declaration().asterisk_token().is_some(),
        Kind::FunctionExpression => node.as_function_expression().asterisk_token().is_some(),
        Kind::MethodDeclaration => node.as_method_declaration().asterisk_token().is_some(),
        _ => false,
    };
    generator
        || node
            .modifiers()
            .is_some_and(|m| m.nodes().iter().any(|m| m.kind() == Kind::AsyncKeyword))
}

fn function_hint(node: P<Node>, checker: &mut Checker) -> FunctionHint {
    let mut hint = FunctionHint {
        constructor: node.kind() == Kind::Constructor,
        name: caller_name(node),
        ..Default::default()
    };
    let suspends = suspends(node);
    for &parameter in node.parameters() {
        let declaration = parameter.as_parameter_declaration();
        let name = declaration.name();
        let identifier = (name.kind() == Kind::Identifier).then(|| name.text().to_owned());
        // TypeScript's `this` parameter is a type annotation only.
        if identifier.as_deref() == Some("this") {
            continue;
        }
        let fact = (!suspends && identifier.is_some() && declaration.dot_dot_dot_token().is_none())
            .then(|| fact(checker.get_type_at_location(name)))
            .flatten();
        hint.parameters.push(identifier);
        hint.facts.push(fact);
    }
    if !suspends {
        let signature = checker.get_signature_from_declaration_exported(node);
        hint.returns = fact(checker.get_return_type_of_signature_exported(signature));
    }
    hint
}

/// Collect the facts for the functions of one checked TypeScript file.
pub(crate) fn collect(file: P<SourceFile>, checker: &mut Checker) -> TypeHints {
    fn walk(node: P<Node>, checker: &mut Checker, out: &mut Vec<FunctionHint>) {
        if is_hinted_function(node) {
            out.push(function_hint(node, checker));
        }
        node.for_each_child(&mut |child| {
            walk(child, checker, out);
            false
        });
    }
    let mut functions = Vec::new();
    walk(file.as_node(), checker, &mut functions);
    TypeHints { functions }
}

/// Every function body of a parsed script, in visiting order, with its
/// parameter names. Each function visits its parameter list immediately
/// before its body; class static blocks have a body only.
struct Bodies<'a> {
    interner: &'a Interner,
    parameters: Vec<Vec<Option<String>>>,
    bodies: Vec<(usize, Vec<Option<String>>)>,
}

impl<'ast> Visitor<'ast> for Bodies<'_> {
    type BreakTy = ();

    fn visit_formal_parameter_list(
        &mut self,
        node: &'ast FormalParameterList,
    ) -> ControlFlow<Self::BreakTy> {
        let names = node
            .as_ref()
            .iter()
            .map(|parameter| match parameter.variable().binding() {
                boa_ast::declaration::Binding::Identifier(identifier) => {
                    Some(identifier.to_interned_string(self.interner))
                }
                boa_ast::declaration::Binding::Pattern(_) => None,
            })
            .collect();
        self.parameters.push(names);
        node.visit_with(self)
    }

    fn visit_class_element(&mut self, node: &'ast ClassElement) -> ControlFlow<Self::BreakTy> {
        if matches!(node, ClassElement::StaticBlock(_)) {
            self.parameters.push(vec![Some(String::new())]);
        }
        node.visit_with(self)
    }

    fn visit_function_body(&mut self, node: &'ast FunctionBody) -> ControlFlow<Self::BreakTy> {
        // An empty name matches no TypeScript parameter list.
        let parameters = self
            .parameters
            .pop()
            .unwrap_or_else(|| vec![Some(String::new())]);
        self.bodies
            .push((node as *const FunctionBody as usize, parameters));
        node.visit_with(self)
    }
}

/// Match hints to the function bodies of the script compiled from the same
/// TypeScript, by parameter names and order. Emitted JavaScript keeps each
/// function's parameters and source order; functions the emitter adds (enum
/// and namespace wrappers) take no hint, and an unmatched name sequence
/// only loses its hints. The result is keyed by body address.
pub(crate) fn attach(
    script: &boa_ast::Script,
    interner: &Interner,
    hints: &TypeHints,
) -> HashMap<usize, FunctionHint> {
    let mut queues: HashMap<&[Option<String>], VecDeque<&FunctionHint>> = HashMap::new();
    for hint in &hints.functions {
        queues.entry(&hint.parameters).or_default().push_back(hint);
    }
    let mut bodies = Bodies {
        interner,
        parameters: Vec::new(),
        bodies: Vec::new(),
    };
    let _ = bodies.visit_script(script);
    let mut attached = HashMap::new();
    for (body, parameters) in bodies.bodies {
        let Some(hint) = queues
            .get_mut(parameters.as_slice())
            .and_then(VecDeque::pop_front)
        else {
            continue;
        };
        // Every matched function is recorded: typed calls also need to know
        // which callers are (strict) TypeScript code.
        attached.insert(body, hint.clone());
    }
    attached
}

/// A typed entry for a function's hinted Number parameters.
pub(crate) struct TypedEntry {
    /// For an inline entry, the function's new body: the prologue, a guard
    /// on the hinted parameters, the typed copy of the rest of the body
    /// (which always returns), then the original rest. For a typed
    /// function, its body: the prologue reading the arguments from tagged
    /// slots, then the rest of the body.
    pub body: InstructionsList,
    /// An inline entry's renamed locals, or a typed function's own.
    pub locals: Vec<(String, WasmType)>,
    /// Hinted parameters of an inline entry that are never reassigned: they
    /// keep the caller's Number box.
    pub boxed: BTreeSet<String>,
    /// Instructions copied into the typed entry.
    pub copied: usize,
    /// What reading the hinted parameters alone adds to the numeric pass's
    /// score (an unboxed local and a removed box each, in a typed
    /// function): no gain by itself.
    pub setup_score: usize,
    /// For a typed function, which typed calls reach without the
    /// execution-context protocol.
    pub separate: Option<Separate>,
}

/// A separate typed function in the typed-call ABI.
pub(crate) struct Separate {
    pub params: Vec<(Option<String>, WasmType)>,
    /// The argument slots its hinted parameters read: a typed call takes
    /// this function only when those slots hold Numbers (tagged or boxed).
    pub required: u8,
    /// For the original function's body after its prologue: a test whether
    /// the hinted arguments are Number boxes, and the arguments of a call
    /// to the typed function with their values.
    pub guard: InstructionsList,
    pub arguments: InstructionsList,
}

/// Bodies above this size are not copied (code growth stays proportional
/// to the hinted functions that are small enough to profit).
const MAX_COPIED_INSTRUCTIONS: usize = 4096;

/// Argument slots of the typed-call ABI (docs/typescript-hints.md): as many
/// as the scalar argument ABI passes in Wasm parameters.
pub(crate) const TYPED_SLOTS: usize = 4;
pub(crate) const TYPED_FUNCTION: &str = "$fs_typed_function";
pub(crate) const TYPED_COUNT: &str = "$fs_typed_count";

pub(crate) fn slot_number(index: usize) -> String {
    format!("$fs_typed_f{index}")
}

pub(crate) fn slot_value(index: usize) -> String {
    format!("$fs_typed_r{index}")
}

/// The globals the execution-context protocol (`fs_call_scalar_explicit`)
/// sets for its callee. Strictness is the fourth, and equal for strict
/// callers and strict callees.
pub(crate) const PROTOCOL_GLOBALS: [&str; 3] = [
    "$current_function",
    "$current_home_object",
    "$current_generator_function",
];

/// Functions that observe the protocol's state for the code that called
/// them: they read one of its globals without first setting it (the
/// protocol itself saves and sets them), directly or through a call.
pub(crate) fn protocol_readers(module: &tarnik_ast::WatModule) -> BTreeSet<String> {
    let mut readers = BTreeSet::new();
    let mut callers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for function in module.all_functions() {
        let name = format!("${}", function.name);
        let body = function.body.borrow();
        let reads = any(
            &body,
            &|w| matches!(w, W::GlobalGet(g) if PROTOCOL_GLOBALS.contains(&g.as_str())),
        );
        let sets = any(
            &body,
            &|w| matches!(w, W::GlobalSet(g) if PROTOCOL_GLOBALS.contains(&g.as_str())),
        );
        if reads && !sets {
            readers.insert(name.clone());
        }
        if sets {
            continue;
        }
        let mut callees = BTreeSet::new();
        calls(&body, &mut callees);
        for callee in callees {
            callers.entry(callee).or_default().insert(name.clone());
        }
    }
    let mut pending: Vec<String> = readers.iter().cloned().collect();
    while let Some(reader) = pending.pop() {
        for caller in callers.get(&reader).into_iter().flatten() {
            if readers.insert(caller.clone()) {
                pending.push(caller.clone());
            }
        }
    }
    readers
}

fn calls(list: &[W], out: &mut BTreeSet<String>) {
    for w in list {
        match w {
            W::Call(name) | W::ReturnCall(name) => {
                out.insert(name.clone());
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                calls(&instructions.borrow(), out)
            }
            W::If { then, r#else } => {
                calls(&then.borrow(), out);
                if let Some(e) = r#else {
                    calls(&e.borrow(), out);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                calls(&try_block.borrow(), out);
                for (_, c) in catches {
                    calls(&c.borrow(), out);
                }
                if let Some(c) = catch_all {
                    calls(&c.borrow(), out);
                }
            }
            _ => {}
        }
    }
}

/// Whether a body has a loop, at any depth.
pub(crate) fn contains_loop(list: &[W]) -> bool {
    any(list, &|w| matches!(w, W::Loop { .. }))
}

fn count(list: &[W]) -> usize {
    list.iter()
        .map(|w| {
            1 + match w {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    count(&instructions.borrow())
                }
                W::If { then, r#else } => {
                    count(&then.borrow()) + r#else.as_ref().map_or(0, |e| count(&e.borrow()))
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    count(&try_block.borrow())
                        + catches
                            .iter()
                            .map(|(_, c)| count(&c.borrow()))
                            .sum::<usize>()
                        + catch_all.as_ref().map_or(0, |c| count(&c.borrow()))
                }
                _ => 0,
            }
        })
        .sum()
}

/// Whether any instruction, at any depth, satisfies `test`.
fn any(list: &[W], test: &impl Fn(&W) -> bool) -> bool {
    list.iter().any(|w| {
        test(w)
            || match w {
                W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                    any(&instructions.borrow(), test)
                }
                W::If { then, r#else } => {
                    any(&then.borrow(), test)
                        || r#else.as_ref().is_some_and(|e| any(&e.borrow(), test))
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    any(&try_block.borrow(), test)
                        || catches.iter().any(|(_, c)| any(&c.borrow(), test))
                        || catch_all.as_ref().is_some_and(|c| any(&c.borrow(), test))
                }
                _ => false,
            }
    })
}

fn count_writes(list: &[W], local: &str, count: &mut usize) {
    for w in list {
        if matches!(w, W::LocalSet(n) | W::LocalTee(n) if n == local) {
            *count += 1;
        }
        match w {
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                count_writes(&instructions.borrow(), local, count)
            }
            W::If { then, r#else } => {
                count_writes(&then.borrow(), local, count);
                if let Some(e) = r#else {
                    count_writes(&e.borrow(), local, count);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                count_writes(&try_block.borrow(), local, count);
                for (_, c) in catches {
                    count_writes(&c.borrow(), local, count);
                }
                if let Some(c) = catch_all {
                    count_writes(&c.borrow(), local, count);
                }
            }
            _ => {}
        }
    }
}

fn written(list: &[W], out: &mut BTreeSet<String>) {
    for w in list {
        match w {
            W::LocalSet(name) | W::LocalTee(name) => {
                out.insert(name.clone());
            }
            W::Block { instructions, .. } | W::Loop { instructions, .. } => {
                written(&instructions.borrow(), out)
            }
            W::If { then, r#else } => {
                written(&then.borrow(), out);
                if let Some(e) = r#else {
                    written(&e.borrow(), out);
                }
            }
            W::Try {
                try_block,
                catches,
                catch_all,
            } => {
                written(&try_block.borrow(), out);
                for (_, c) in catches {
                    written(&c.borrow(), out);
                }
                if let Some(c) = catch_all {
                    written(&c.borrow(), out);
                }
            }
            _ => {}
        }
    }
}

/// Copy instructions with fresh nested lists, renaming locals.
fn rename(list: &[W], names: &BTreeMap<String, String>) -> InstructionsList {
    let wrap =
        |list: &InstructionsListWrapped| Rc::new(RefCell::new(rename(&list.borrow(), names)));
    let local = |name: &String| names.get(name).unwrap_or(name).clone();
    list.iter()
        .map(|w| match w {
            W::LocalGet(name) => W::LocalGet(local(name)),
            W::LocalSet(name) => W::LocalSet(local(name)),
            W::LocalTee(name) => W::LocalTee(local(name)),
            W::Block {
                label,
                signature,
                instructions,
            } => W::Block {
                label: label.clone(),
                signature: signature.clone(),
                instructions: wrap(instructions),
            },
            W::Loop {
                label,
                instructions,
            } => W::Loop {
                label: label.clone(),
                instructions: wrap(instructions),
            },
            W::If { then, r#else } => W::If {
                then: wrap(then),
                r#else: r#else.as_ref().map(wrap),
            },
            W::Try {
                try_block,
                catches,
                catch_all,
            } => W::Try {
                try_block: wrap(try_block),
                catches: catches
                    .iter()
                    .map(|(tag, c)| (tag.clone(), wrap(c)))
                    .collect(),
                catch_all: catch_all.as_ref().map(wrap),
            },
            other => other.clone(),
        })
        .collect()
}

/// A prologue read of parameter `index` into `local`.
fn parameter_read(window: &[W]) -> Option<(usize, &String)> {
    if let [
        W::LocalGet(arguments),
        W::I32Const(index),
        W::Call(read),
        W::LocalSet(local),
    ] = window
        && arguments == "$arguments"
        && read == "$get_arguments_element"
    {
        return Some((usize::try_from(*index).ok()?, local));
    }
    None
}

fn slot(index: usize, read: &str) -> [W; 3] {
    [
        W::local_get(slot_number(index)),
        W::local_get(slot_value(index)),
        W::call(read),
    ]
}

/// Build a typed entry for a translated function whose hint names Number
/// parameters. The generic prologue reads the arguments as before.
///
/// With `callable`, a strict non-constructor whose body does not observe
/// the execution-context protocol (no call reaches `readers`) becomes a
/// separate typed function: the same body, its prologue reading arguments
/// from tagged slots, the hinted ones as proven Numbers. Typed calls reach
/// it with those arguments already unboxed; the original function keeps
/// its body and can forward Number boxes to it.
///
/// Otherwise the entry is inline: a guard tests each hinted parameter, and
/// when all are Numbers a copy of the rest of the body runs in which those
/// parameters are proven Numbers; any other argument runs the original
/// body. Both copies start from the same state.
pub(crate) fn specialize(
    function: &WatFunction,
    hint: &FunctionHint,
    callable: bool,
    readers: &BTreeSet<String>,
) -> Option<TypedEntry> {
    let body = function.body.borrow();
    let split = body
        .iter()
        .position(|w| *w == W::call("$arguments_declared"))?
        + 1;
    let (prologue, rest) = body.split_at(split);
    let mut parameters = Vec::new();
    let mut reads = Vec::new();
    for window in prologue.windows(4) {
        if let Some((index, local)) = parameter_read(window) {
            reads.push((index, local.clone()));
            if hint.facts.get(index) == Some(&Some(Fact::Number))
                && function.locals.get(local) == Some(&WasmType::Anyref)
                && !parameters.iter().any(|(_, p)| p == local)
            {
                parameters.push((index, local.clone()));
            }
        }
    }
    if parameters.is_empty() {
        return None;
    }
    // A default or a pattern reads the argument in the prologue and writes
    // the parameter's binding again; keep those generic. A hinted local is
    // written once, by its read, and read only after the prologue.
    if any(prologue, &|w| {
        matches!(w, W::Block { .. } | W::Loop { .. } | W::Try { .. })
    }) {
        return None;
    }
    for (_, parameter) in &parameters {
        let mut writes = 0;
        count_writes(prologue, parameter, &mut writes);
        if writes != 1 || any(prologue, &|w| matches!(w, W::LocalGet(n) if n == parameter)) {
            return None;
        }
    }
    // An arguments object aliases the parameters; raw fragments may name
    // locals the renaming cannot see.
    if any(rest, &|w| {
        matches!(w, W::Identifier(_) | W::Local { .. }) || *w == W::local_get("$arguments")
    }) {
        return None;
    }
    let copied = count(rest);
    if copied > MAX_COPIED_INSTRUCTIONS {
        return None;
    }
    let arguments_reads = prologue
        .iter()
        .filter(|w| **w == W::local_get("$arguments"))
        .count();
    let separate = callable
        && !hint.constructor
        && arguments_reads == reads.len()
        && reads.iter().all(|(index, _)| *index < TYPED_SLOTS)
        && function.params.len() == 4
        && !any(&body, &|w| match w {
            W::GlobalGet(g) | W::GlobalSet(g) => PROTOCOL_GLOBALS.contains(&g.as_str()),
            W::Call(name) | W::ReturnCall(name) => readers.contains(name),
            _ => false,
        });
    let hinted = |local: &String| parameters.iter().any(|(_, p)| p == local);
    if separate {
        return Some(typed_function(
            function,
            prologue,
            rest,
            &parameters,
            &reads,
            copied,
        ));
    }
    // Only anyref locals can change representation. Only one of the two
    // copies runs, so they can share every other local.
    let mut names = BTreeMap::new();
    let mut locals = Vec::new();
    for (name, ty) in &function.locals {
        if *ty != WasmType::Anyref {
            continue;
        }
        let mut renamed = format!("{name}_typed");
        while function.locals.contains_key(&renamed) {
            renamed.push('_');
        }
        names.insert(name.clone(), renamed.clone());
        locals.push((renamed, ty.clone()));
    }
    let mut initialized = BTreeSet::new();
    written(prologue, &mut initialized);
    let mut typed = Vec::new();
    for (_, parameter) in &parameters {
        typed.extend([
            W::local_get(parameter),
            W::ref_cast(WasmType::r#ref("$Number")),
            W::local_set(&names[parameter]),
        ]);
    }
    for name in initialized
        .iter()
        .filter(|n| names.contains_key(*n) && !hinted(n))
    {
        typed.extend([W::local_get(name), W::local_set(&names[name])]);
    }
    let copy = rename(rest, &names);
    let mut reassigned = BTreeSet::new();
    written(&copy, &mut reassigned);
    let boxed: BTreeSet<String> = parameters
        .iter()
        .map(|(_, p)| names[p].clone())
        .filter(|p| !reassigned.contains(p))
        .collect();
    // Only the cast at the start of the typed copy writes these; it
    // dominates every use, so they can be non-nullable Number references.
    for (name, ty) in &mut locals {
        if boxed.contains(name) {
            *ty = WasmType::r#ref("$Number");
        }
    }
    typed.extend(copy);
    let mut out = prologue.to_vec();
    out.extend(number_guard(&parameters));
    out.push(W::r#if(typed, None));
    out.extend(rest.iter().cloned());
    Some(TypedEntry {
        body: out,
        locals,
        boxed,
        copied,
        setup_score: 0,
        separate: None,
    })
}

/// One test per hinted parameter local: whether it holds a Number box.
fn number_guard(parameters: &[(usize, String)]) -> Vec<W> {
    let mut guard = Vec::new();
    for (i, (_, parameter)) in parameters.iter().enumerate() {
        guard.extend([
            W::local_get(parameter),
            W::ref_test(WasmType::r#ref("$Number")),
        ]);
        if i > 0 {
            guard.push(W::I32And);
        }
    }
    guard
}

fn typed_function(
    function: &WatFunction,
    prologue: &[W],
    rest: &[W],
    parameters: &[(usize, String)],
    reads: &[(usize, String)],
    copied: usize,
) -> TypedEntry {
    let hinted = |local: &String| parameters.iter().any(|(_, p)| p == local);
    // The prologue as it runs, reading each argument from its slot: the
    // hinted ones are tagged Numbers, which the numeric pass keeps unboxed.
    let mut head = Vec::new();
    let mut numbers = Vec::new();
    let mut at = 0;
    while at < prologue.len() {
        if let Some((index, local)) = prologue.get(at..at + 4).and_then(parameter_read) {
            if hinted(local) {
                // A tagged Number or a Number box, which the call checked.
                // Inline: this runs on every typed call.
                let number = format!("$fs_typed_number{index}");
                head.extend([
                    W::local_get(slot_number(index)),
                    W::local_set(&number),
                    W::local_get(slot_value(index)),
                    W::ref_test(WasmType::r#ref(crate::addition_pairs::NUMBER_TAG_TYPE)),
                    W::I32Eqz,
                    W::r#if(
                        vec![
                            W::local_get(slot_value(index)),
                            W::ref_cast(WasmType::r#ref("$Number")),
                            W::struct_get("$Number", "$value"),
                            W::local_set(&number),
                        ],
                        None,
                    ),
                    W::local_get(&number),
                    W::call("$new_number"),
                ]);
                numbers.push((number, WasmType::F64));
            } else {
                head.extend(slot(index, crate::numeric_locals::TAGGED_VALUE));
            }
            head.push(W::local_set(local));
            at += 4;
            continue;
        }
        head.push(prologue[at].clone());
        at += 1;
    }
    head.extend(rest.iter().cloned());
    let name = |i: usize| function.params[i].0.clone();
    let mut params = vec![
        (
            Some(TYPED_FUNCTION.to_owned()),
            WasmType::ref_null("$Function"),
        ),
        (name(0), function.params[0].1.clone()),
        (name(1), function.params[1].1.clone()),
    ];
    for i in 0..TYPED_SLOTS {
        params.push((Some(slot_number(i)), WasmType::F64));
        params.push((Some(slot_value(i)), WasmType::Anyref));
    }
    params.push((Some(TYPED_COUNT.to_owned()), WasmType::I32));
    params.push((name(3), function.params[3].1.clone()));
    // The original function's guarded forward: hinted arguments as their
    // unboxed values, the others as themselves, and the same count.
    let get = |i: usize| W::local_get(function.params[i].0.clone().unwrap());
    let mut call = vec![W::ref_null(WasmType::ref_null("$Function")), get(0), get(1)];
    for i in 0..TYPED_SLOTS {
        match reads.iter().find(|(index, _)| *index == i) {
            Some((_, local)) if hinted(local) => call.extend([
                W::local_get(local),
                W::ref_cast(WasmType::r#ref("$Number")),
                W::struct_get("$Number", "$value"),
                W::global_get(crate::addition_pairs::NUMBER_TAG),
            ]),
            Some((_, local)) => call.extend([W::F64Const(0.0), W::local_get(local)]),
            None => call.extend([W::F64Const(0.0), W::ref_null_any()]),
        }
    }
    call.extend([get(2), W::ArrayLen, get(3)]);
    let required = parameters
        .iter()
        .fold(0u8, |mask, (index, _)| mask | (1 << index));
    TypedEntry {
        body: head,
        locals: numbers,
        boxed: BTreeSet::new(),
        copied,
        setup_score: 2 * parameters.len(),
        separate: Some(Separate {
            params,
            required,
            guard: number_guard(parameters),
            arguments: call,
        }),
    }
}
