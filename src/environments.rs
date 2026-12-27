//! Static environments of functions with lexical, catch and block scopes.
//!
//! The translator keeps every binding in a runtime `Scope` and names it by
//! its key. A function whose body creates environments of its own (blocks
//! with captured `let`/`const`/`class`, catch clauses, per-iteration loop
//! copies, class and function-name scopes, a parameter environment) cannot
//! take the binding optimizer's full rewrite, which assumes one environment.
//! This pass models those environments instead. Each `new_scope` site is a
//! static environment (a node) whose parent is the environment its operand
//! holds; an abstract interpretation follows `$scope` and the locals that
//! save and restore it through the structured control flow, so every binding
//! operation knows which nodes its scope operand can be.
//!
//! A node's *prologue* is the straight-line code after its creation that
//! runs no user code: the declarations there (parameters, hoisted vars and
//! functions, the `arguments` object, predeclared lexicals) are allocated
//! with the environment, in the order the runtime would have appended them,
//! the lexical ones holding the uninitialized marker. So are declarations
//! later in the same straight line, after user code but before any closure
//! is created or the scope changes: nothing can see the environment yet.
//! Their slots are fixed,
//! so a reference resolves to the nearest node declaring the key, counting
//! the environments in between, and then through the enclosing functions'
//! environments (`bindings::resolve_outer`). Declarations outside a prologue
//! still append at run time; references to those keys stay name-keyed,
//! starting at the node that may hold them. Function-level bindings no
//! closure needs become Wasm locals, as the full rewrite makes them, and an
//! environment left without bindings is not created at all. Lexical reads
//! and writes check the uninitialized marker inline, except where a forward
//! pass proves the binding initialized in the current activation of its
//! environment.
//!
//! A function is left as it is when its environments cannot be followed:
//! direct eval, `with`, a module environment, a scope passed to code this
//! pass does not model, or raw instruction text. Its references still find every binding by name,
//! since environments keep each binding's key.
use crate::module_sites::{STABLE_READ, IMPORT_READ};
use std::collections::{BTreeMap, BTreeSet};

use tarnik_ast::{
    InstructionsList, InstructionsListWrapped, WasmType, WatInstruction as W, WatModule,
};

/// The function's `$parentScope`.
pub(crate) const OUTER: usize = 0;

/// `OFFSCRIPT_ENVIRONMENTS_DEBUG`: 1 reports why functions are not
/// analyzed and what closes prologues, 2 also each operation kept.
fn debug() -> u8 {
    static DEBUG: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *DEBUG.get_or_init(|| match std::env::var("OFFSCRIPT_ENVIRONMENTS_DEBUG").as_deref() {
        Ok("2") => 2,
        Ok(_) => 1,
        Err(_) => 0,
    })
}

/// The nodes a scope value can be; `None` when unknown. An empty set is a
/// program point not reached (yet).
pub(crate) type Value = Option<BTreeSet<usize>>;

fn join(into: &mut Value, other: &Value) -> bool {
    match (into.as_mut(), other) {
        (None, _) => false,
        (Some(_), None) => {
            *into = None;
            true
        }
        (Some(nodes), Some(others)) => {
            let before = nodes.len();
            nodes.extend(others.iter().copied());
            nodes.len() != before
        }
    }
}

fn bottom() -> Value {
    Some(BTreeSet::new())
}

fn single(node: usize) -> Value {
    Some(BTreeSet::from([node]))
}

/// Lexical bindings known initialized in the current activation of their
/// node: (node, key). `None` at a point not reached.
type Facts = Option<BTreeSet<(usize, i32)>>;

fn meet(into: &mut Facts, other: &Facts) {
    match (into.as_mut(), other) {
        (_, None) => {}
        (None, Some(other)) => *into = Some(other.clone()),
        (Some(facts), Some(other)) => {
            if facts != other {
                facts.retain(|fact| other.contains(fact));
            }
        }
    }
}

fn meet_into(into: &mut Facts, other: Facts) {
    meet(into, &other);
}

fn kill(facts: &mut Facts, nodes: &BTreeSet<usize>) {
    if let Some(facts) = facts {
        facts.retain(|(node, _)| !nodes.contains(node));
    }
}

pub(crate) const VARIABLE_CONST: i32 = 1;
pub(crate) const VARIABLE_LET: i32 = 2;
pub(crate) const VARIABLE_VAR: i32 = 4;
pub(crate) const VARIABLE_PARAM: i32 = 8;
pub(crate) const VARIABLE_FUNC: i32 = 16;

/// A binding a node's prologue allocates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Binding {
    pub id: i32,
    /// The flags of its first declaration, which the runtime stores.
    pub flags: i32,
    /// Created holding the uninitialized marker (a lexical binding, or a
    /// parameter of a list with expressions).
    pub tdz: bool,
}

#[derive(Default, Debug)]
pub(crate) struct Node {
    /// The value of the `new_scope` operand.
    pub parent: Value,
    /// Prologue bindings, in allocation order.
    pub layout: Vec<Binding>,
    pub slots: BTreeMap<i32, usize>,
    /// Keys declared into the node outside its prologue.
    pub late: BTreeSet<i32>,
    /// A runtime helper appends to it (a class's private environment).
    pub appended: bool,
    /// Left by `extract_parent_scope` from a value mixing it with other
    /// nodes, or otherwise needed: it is always created.
    pub pinned: bool,
    pub elided: bool,
}

/// What a numbered call is, as far as this pass is concerned.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    NewScope { node: usize },
    ExtractParent,
    Read,
    Typeof,
    Write,
    Declare { flags: Option<i32> },
    Predeclare { kind: Option<i32> },
    PredeclareParameter,
    BodyVar,
    /// A renamed lexical binding lexical_locals kept in scope storage
    /// (`fs_predeclare_local_lexical`): created or reset uninitialized.
    LocalLexical { kind: Option<i32> },
    Resolve,
    GetReference,
    PutReference,
    Arguments,
    Function,
    /// Private module-level `let`/`var` cached read helper (`$fs_module_var_*_read`).
    /// Its binding key is guaranteed unique across the module (never shadowed locally).
    ModuleVarRead,
    /// Any other numbered call: kept as it is.
    Keep,
}

#[derive(Clone, Debug)]
pub(crate) struct Op {
    pub kind: Kind,
    /// The scope operand's local (`$scope` or a snapshot), when it is one.
    /// References read and write relative to `$scope` where they are.
    pub operand: Option<String>,
    pub value: Value,
    pub id: Option<i32>,
    /// The node whose prologue this declaration belongs to.
    pub prologue: Option<usize>,
    /// For a reference read or write: the resolve that made it.
    pub reference: Option<usize>,
    /// Nodes whose binding of `id` is known initialized here.
    pub initialized: BTreeSet<usize>,
    /// The declaration follows user code in its node's straight line.
    pub straight: bool,
}

fn is_module_var_read(name: &str) -> bool {
    name.starts_with(crate::module_sites::VAR_PREFIX) && name.ends_with("_read")
}

/// The binding and scope calls this pass numbers, in walk order (each
/// instruction before the lists nested in it), and so rewrites.
pub(crate) fn numbered(name: &str) -> bool {
    is_module_var_read(name)
        || matches!(
            name,
            "$new_scope"
                | "$extract_parent_scope"
                | "$get_variable" | STABLE_READ | IMPORT_READ
                | "$get_variable_for_typeof"
                | "$assign_variable"
                | "$declare_variable"
                | "$fs_predeclare_lexical"
                | "$fs_predeclare_parameter"
                | "$fs_predeclare_local_lexical"
                | "$fs_declare_body_var"
                | "$fs_resolve_binding"
                | "$fs_get_binding_reference"
                | "$fs_put_binding_reference"
                | "$fs_delete_identifier"
                | "$declare_arguments"
                | "$new_function"
                | "$fs_private_environment_at"
                | "$fs_install_private_environment"
                | "$fs_init_mapped_arguments"
                // Implicit class constructors: a closure whose body reads no
                // binding (oxc_native::eager_class_defaults).
                | "$fs_tier0_default_base_function"
                | "$fs_tier0_default_derived_function"
        )
}

/// Calls a prologue may contain besides its declarations: none runs user
/// code or changes a scope.
fn safe_call(name: &str) -> bool {
    matches!(
        name,
        "$get_arguments_element"
            | "$get_arguments_rest"
            | "$new_function"
            | "$fs_function_with_site"
            | "$fs_function_with_strict"
            | "$fs_function_with_length"
            | "$fs_set_function_name"
            | "$new_static_string"
            | "$fs_nonconstructible_without_prototype"
            | "$bind_this"
            | "$fs_set_function_home_object"
            | "$fs_generator_function"
            | "$fs_async_function"
            | "$fs_async_generator_function"
            | "$arguments_declared"
            | "$async_function_start"
            | "$fs_body_variable_scope"
            | "$fs_init_mapped_arguments"
            | "$fs_map_argument"
            | "$fs_finish_mapped_arguments"
            | "$fs_create_derived_super_cell"
            | "$is_new_target"
            | "$fs_class_constructor_call_error"
            | "$new_number"
            | "$new_boolean"
            | "$fs_box_number"
            | "$create_array"
            | "$fs_array_from_literal"
            | "$create_object"
    )
}

/// An instruction after which execution continues in a straight line from
/// the instruction before (or leaves the function), creating no closure and
/// leaving the scope as it is: user code may run, but cannot see an
/// environment no closure captured yet.
fn straight_safe(instruction: &W) -> bool {
    fn visit(instruction: &W, labels: &mut Vec<tarnik_ast::Name>) -> bool {
        match instruction {
            W::Br(label) | W::BrIf(label) => labels.contains(label),
            W::Call(name) => name != "$new_function",
            W::LocalSet(name) | W::LocalTee(name) => name != "$scope",
            W::Identifier(_) | W::Loop { .. } | W::Try { .. } => false,
            W::Block { label, instructions, .. } => {
                labels.push(label.clone());
                let safe = instructions.borrow().iter().all(|i| visit(i, labels));
                labels.pop();
                safe
            }
            W::If { then, r#else } => {
                then.borrow().iter().all(|i| visit(i, labels))
                    && r#else.as_ref().is_none_or(|list| list.borrow().iter().all(|i| visit(i, labels)))
            }
            _ => true,
        }
    }
    visit(instruction, &mut Vec::new())
}

/// Instructions that run no user code and leave every scope as it is.
fn pure(instruction: &W) -> bool {
    match instruction {
        W::Call(name) => safe_call(name),
        W::CallRef(_)
        | W::CallIndirect { .. }
        | W::ReturnCall(_)
        | W::Return
        | W::Br(_)
        | W::BrIf(_)
        | W::Throw(_)
        | W::Identifier(_)
        | W::Try { .. }
        | W::Loop { .. } => false,
        W::LocalSet(name) | W::LocalTee(name) => name != "$scope",
        W::Block { instructions, .. } => instructions.borrow().iter().all(pure),
        W::If { then, r#else } => {
            then.borrow().iter().all(pure)
                && r#else.as_ref().is_none_or(|list| list.borrow().iter().all(pure))
        }
        _ => true,
    }
}

pub(crate) struct Analysis {
    pub nodes: Vec<Node>,
    pub ops: Vec<Op>,
    /// The environment each closure this function creates captures.
    pub children: BTreeMap<String, Value>,
    /// The mapped arguments object reads parameters and `arguments` by name.
    pub mapped: bool,
    /// The node the function's entry creates.
    pub root: Option<usize>,
    /// Root bindings kept in Wasm locals.
    pub localized: BTreeSet<i32>,
    /// Uncaptured block bindings and root lexicals that need per-node checks.
    pub node_locals: BTreeMap<(usize, i32), Binding>,
    /// Resolves whose references are all rewritten with them.
    pub static_references: BTreeSet<usize>,
    /// Resolves whose reference something else reads.
    pub shared_references: BTreeSet<usize>,
    /// Scope value and initialized-binding facts at every `$new_function` site.
    func_facts: Vec<(Value, Facts)>,
    /// Scope values at `$new_function` sites without a static `RefFunc` target.
    unknown_function_values: Vec<Value>,
    /// Nodes passed directly as `$parentScope` to a static field initializer.
    direct_child_nodes: BTreeSet<usize>,
}

/// What a numbered call's arguments are, as far as the walk is concerned.
#[derive(Clone)]
struct Summary {
    first: First,
    /// Where the arguments start in their list.
    start: usize,
    /// The first three arguments, when constants.
    constants: Vec<Option<i32>>,
    /// The fourth argument's last instruction, when a constant.
    trailing: Option<i32>,
    /// The second argument, when a function reference.
    function: Option<String>,
}

#[derive(Clone)]
enum First {
    Local(String),
    /// `local.get L local.tee S`: L, saved in S on the way.
    Saved(String),
    Other,
}

struct Walker<'m> {
    module: &'m WatModule,
    name: String,
    /// Locals holding scopes (and `$scope`, `$parentScope`).
    scope_locals: BTreeSet<tarnik_ast::Name>,
    /// Locals holding references made by `fs_resolve_binding`.
    reference_locals: BTreeSet<String>,
    locals: BTreeMap<String, Value>,
    nodes: Vec<Node>,
    /// The node each numbered `new_scope` creates.
    sites: BTreeMap<usize, usize>,
    /// Back edges of each loop, by walk number.
    loops: BTreeMap<usize, Value>,
    loop_count: usize,
    labels: Vec<(String, Value, Facts)>,
    handlers: Vec<Value>,
    facts: Facts,
    /// The nodes each construct being walked creates, innermost last.
    creating: Vec<BTreeSet<usize>>,
    /// The nodes each loop's body creates (from the previous pass).
    loop_creates: BTreeMap<usize, BTreeSet<usize>>,
    ops: Vec<Op>,
    references: BTreeMap<String, Option<usize>>,
    /// Reads of each reference local, and those by a reference read or write.
    reference_gets: BTreeMap<String, usize>,
    reference_uses: BTreeMap<String, usize>,
    reference_sources: BTreeMap<String, BTreeSet<usize>>,
    children: BTreeMap<String, Value>,
    gets: usize,
    known_gets: usize,
    failure: Option<String>,
    changed: bool,
    mapped: bool,
    root: Option<usize>,
    /// Calls taking a scope this pass does not model (for the report).
    unfamiliar: BTreeSet<String>,
    /// With OFFSCRIPT_ENVIRONMENTS_DEBUG: scope reads not followed by a
    /// save, with what follows them, and those calls consumed.
    debug: bool,
    summaries: Vec<Summary>,
    pending: Vec<((usize, usize), String)>,
    consumed: BTreeSet<(usize, usize)>,
    /// Parent scope value passed on the stack from `$extract_parent_scope`
    /// directly into an immediately following `$new_scope` (per-iteration loop copy).
    pending_parent: Option<Value>,
    func_facts: Vec<(Value, Facts)>,
    unknown_function_values: Vec<Value>,
    direct_child_nodes: BTreeSet<usize>,
}

impl Walker<'_> {
    fn fail(&mut self, why: impl Into<String>) {
        if self.failure.is_none() {
            self.failure = Some(why.into());
        }
    }

    fn value_of(&self, local: &str, scope: &Value) -> Value {
        match local {
            "$scope" => scope.clone(),
            "$parentScope" => single(OUTER),
            _ => self.locals.get(local).cloned().unwrap_or_else(bottom),
        }
    }

    fn assign(&mut self, local: &str, value: Value, scope: &mut Value) {
        if local == "$scope" {
            *scope = value;
        } else if local != "$parentScope" {
            let entry = self.locals.entry(local.to_owned()).or_insert_with(bottom);
            if join(entry, &value) {
                self.changed = true;
            }
        } else {
            self.fail("parentScope written");
        }
    }

    fn node_at(&mut self, site: usize, parent: Value) -> usize {
        if let Some(&index) = self.sites.get(&site) {
            if join(&mut self.nodes[index].parent, &parent) {
                self.changed = true;
            }
            return index;
        }
        self.changed = true;
        self.nodes.push(Node { parent, ..Node::default() });
        self.sites.insert(site, self.nodes.len() - 1);
        self.nodes.len() - 1
    }

    /// Nodes a construct created are created by the ones around it too.
    fn note_created(&mut self, created: &BTreeSet<usize>) {
        if let Some(outer) = self.creating.last_mut() {
            outer.extend(created.iter().copied());
        }
    }

    /// An exception may leave here: for any enclosing handler (an inner one
    /// may catch only some tags, or rethrow).
    fn throwing(&mut self, scope: &Value) {
        for handler in &mut self.handlers {
            join(handler, scope);
        }
    }

    fn walk(&mut self, list: &InstructionsListWrapped, mut scope: Value) -> Value {
        let list = list.borrow();
        // The node whose prologue is open in this list, and where it opens.
        let mut window: Option<usize> = None;
        let mut opening: Option<(usize, usize)> = None;
        // The node whose creation every instruction since has followed in a
        // straight line, with no closure created and the scope unchanged:
        // its later declarations here still run before anything can see
        // the environment (see `layout`).
        let mut straight: Option<usize> = None;
        for at in 0..list.len() {
            let instruction = &list[at];
            if !matches!(instruction, W::Call(name) if name == "$new_scope") {
                self.pending_parent = None;
            }
            let was_open = window;
            if straight.is_some() && !straight_safe(instruction) {
                straight = None;
            }
            match instruction {
                W::LocalGet(local) if self.scope_locals.contains(local) => {
                    self.gets += 1;
                    // A copy, possibly through a cast back to `(ref $Scope)`
                    // (the frontend's nullable loop and class snapshots).
                    let copy = match list.get(at + 1) {
                        Some(cast) if scope_cast(cast) => list.get(at + 2),
                        next => next,
                    };
                    if let Some(W::LocalSet(target) | W::LocalTee(target)) = copy
                        && self.scope_locals.contains(target)
                    {
                        self.known_gets += 1;
                        let value = self.value_of(local, &scope);
                        self.assign(&target.clone(), value, &mut scope);
                    } else if self.debug {
                        let context: Vec<String> =
                            list[at + 1..(at + 4).min(list.len())].iter().map(|i| format!("{i:?}").chars().take(60).collect()).collect();
                        self.pending.push(((list.as_ptr() as usize, at), context.join(" ; ")));
                    }
                }
                W::LocalSet(local) | W::LocalTee(local) if self.scope_locals.contains(local) => {
                    let previous = at.checked_sub(1).map(|at| &list[at]);
                    match previous {
                        Some(W::LocalGet(source)) if self.scope_locals.contains(source) => {}
                        Some(cast) if scope_cast(cast)
                            && matches!(at.checked_sub(2).map(|at| &list[at]),
                                Some(W::LocalGet(source)) if self.scope_locals.contains(source)) => {}
                        // A snapshot released after its last restore: it
                        // holds no environment until saved again.
                        Some(W::RefNull(_)) if local != "$scope" => {}
                        // Assigned where the call is numbered.
                        Some(W::Call(name)) if name == "$new_scope" || name == "$extract_parent_scope" => {}
                        _ => self.fail(format!("scope written from {previous:?}")),
                    }
                    if local == "$scope" {
                        if matches!(instruction, W::LocalTee(_)) {
                            self.fail("scope tee");
                        }
                        window = None;
                    }
                }
                W::LocalSet(local) | W::LocalTee(local) if local == "$parentScope" => self.fail("parentScope written"),
                W::LocalGet(local) if self.reference_locals.contains(local.as_str()) => {
                    *self.reference_gets.entry(local.to_string()).or_default() += 1;
                }
                W::Call(name) => {
                    self.throwing(&scope);
                    if numbered(name) {
                        let created = self.call(&list, at, name, &mut scope, &mut window, straight);
                        if let Some(node) = created {
                            opening = Some((node, at + 1));
                        }
                    } else {
                        if !safe_call(name) {
                            window = None;
                        }
                        self.direct_child(&list, at, name, &scope);
                        if name.starts_with("$fs_with_")
                            || matches!(
                                name.as_str(),
                                "$fs_direct_eval" | "$fs_module_environment" | "$fs_predeclare_global_lexical"
                            )
                        {
                            self.fail(format!("dynamic {name}"));
                        }
                        if crate::binding_report::enabled() {
                            self.note_unfamiliar(&list, at, name);
                        }
                    }
                }
                W::Block { label, instructions, .. } => {
                    window = window.filter(|_| pure(instruction));
                    self.labels.push((label.to_string(), bottom(), None));
                    let end = self.walk(instructions, scope);
                    let (_, branches, facts) = self.labels.pop().unwrap();
                    scope = end;
                    join(&mut scope, &branches);
                    meet(&mut self.facts, &facts);
                }
                W::Loop { label, instructions } => {
                    window = None;
                    let number = self.loop_count;
                    self.loop_count += 1;
                    let mut head = scope;
                    if let Some(back) = self.loops.get(&number) {
                        join(&mut head, back);
                    }
                    // Later iterations see new instances of what the body creates.
                    if let Some(created) = self.loop_creates.get(&number) {
                        kill(&mut self.facts, created);
                    }
                    self.labels.push((label.to_string(), bottom(), None));
                    self.creating.push(BTreeSet::new());
                    scope = self.walk(instructions, head);
                    let created = self.creating.pop().unwrap();
                    self.note_created(&created);
                    if self.loop_creates.get(&number) != Some(&created) {
                        self.loop_creates.insert(number, created);
                        self.changed = true;
                    }
                    let (_, back, _) = self.labels.pop().unwrap();
                    let entry = self.loops.entry(number).or_insert_with(bottom);
                    if join(entry, &back) {
                        self.changed = true;
                    }
                }
                W::If { then, r#else } => {
                    window = window.filter(|_| pure(instruction));
                    let entry = self.facts.clone();
                    let mut end = self.walk(then, scope.clone());
                    let then_facts = std::mem::replace(&mut self.facts, entry);
                    let other = match r#else {
                        Some(list) => self.walk(list, scope),
                        None => scope,
                    };
                    join(&mut end, &other);
                    scope = end;
                    meet_into(&mut self.facts, then_facts);
                }
                W::Try { try_block, catches, catch_all } => {
                    window = None;
                    self.handlers.push(scope.clone());
                    let mut entry = self.facts.clone();
                    self.creating.push(BTreeSet::new());
                    let mut end = self.walk(try_block, scope);
                    let created = self.creating.pop().unwrap();
                    self.note_created(&created);
                    // A handler may start anywhere in the body.
                    kill(&mut entry, &created);
                    let mut facts = std::mem::take(&mut self.facts);
                    let handler = self.handlers.pop().unwrap();
                    for body in catches.iter().map(|(_, body)| body).chain(catch_all) {
                        self.facts = entry.clone();
                        let other = self.walk(body, handler.clone());
                        join(&mut end, &other);
                        meet_into(&mut facts, std::mem::take(&mut self.facts));
                    }
                    self.facts = facts;
                    scope = end;
                }
                W::Br(label) | W::BrIf(label) => {
                    window = None;
                    let facts = self.facts.clone();
                    match self.labels.iter_mut().rev().find(|(name, _, _)| name == label) {
                        Some((_, branches, label_facts)) => {
                            join(branches, &scope);
                            meet_into(label_facts, facts);
                        }
                        None => self.fail(format!("branch to {label}")),
                    }
                    if matches!(instruction, W::Br(_)) {
                        scope = bottom();
                        self.facts = None;
                    }
                }
                W::Return | W::ReturnCall(_) => {
                    // A self tail call passes the function's own parent scope.
                    if let W::ReturnCall(target) = instruction
                        && let Some(callee) = self.module.get_function(target)
                    {
                        let args = tarnik_ast::cursor::arguments_before(self.module, &list[..at], callee.params.len());
                        if args.first().is_some_and(|arg| arg.as_slice() == [W::local_get("$parentScope")]) {
                            self.known_gets += 1;
                            if self.debug {
                                let start = at - args.iter().map(Vec::len).sum::<usize>();
                                self.consumed.insert((list.as_ptr() as usize, start));
                            }
                        }
                    }
                    window = None;
                    scope = bottom();
                    self.facts = None;
                }
                W::Throw(_) => {
                    window = None;
                    self.throwing(&scope);
                    scope = bottom();
                    self.facts = None;
                }
                W::Identifier(text) => {
                    if text.contains('$') || text.contains("br") || text.contains("return") || text.contains("throw") {
                        self.fail("raw text");
                    }
                    window = None;
                }
                W::CallRef(_) | W::CallIndirect { .. } => {
                    self.throwing(&scope);
                    window = None;
                }
                _ => {
                    if !pure(instruction) {
                        window = None;
                    }
                }
            }
            if self.debug && was_open.is_some() && window.is_none() && was_open == self.root {
                eprintln!(
                    "environments: {}: root prologue closed by {:?}",
                    self.name,
                    format!("{instruction:?}").chars().take(160).collect::<String>()
                );
            }
            if let Some((node, set)) = opening
                && set == at
            {
                window = Some(node);
                straight = Some(node);
                opening = None;
            }
        }
        scope
    }

    fn summarize(&self, list: &[W], at: usize, name: &str) -> Summary {
        let params = self.module.get_function(name).map_or(0, |function| function.params.len());
        let args = tarnik_ast::cursor::arguments_before(self.module, &list[..at], params);
        let first = match args.first().map(Vec::as_slice) {
            Some([W::LocalGet(local)]) => First::Local(local.to_string()),
            Some([W::LocalGet(local), W::LocalTee(_)] | [W::LocalTee(_), W::LocalGet(local)]) => {
                First::Saved(local.to_string())
            }
            _ => First::Other,
        };
        Summary {
            first,
            start: at - args.iter().map(Vec::len).sum::<usize>(),
            constants: args
                .iter()
                .take(3)
                .map(|arg| match arg.as_slice() {
                    [value] => value.i32_identity(),
                    _ => None,
                })
                .collect(),
            // The flags may follow code clearing a pattern's temporary.
            trailing: match args.get(3).map(Vec::as_slice) {
                Some([.., W::I32Const(flags)]) => Some(*flags),
                _ => None,
            },
            function: match args.get(1).map(Vec::as_slice) {
                Some([W::RefFunc(child)]) => Some(child.trim_start_matches('$').to_owned()),
                _ => None,
            },
        }
    }

    /// A function body called directly with a scope as its `$parentScope`
    /// (a class's static field initializer, `oxc_static_fields_call`): a
    /// child created where the call is, as `$new_function` would make it.
    fn direct_child(&mut self, list: &[W], at: usize, name: &str, scope: &Value) {
        let Some(function) = self.module.get_function(name) else { return };
        if !matches!(function.params.first(), Some((Some(param), _)) if param == "$parentScope") {
            return;
        }
        let args = tarnik_ast::cursor::argument_slices_before(self.module, &list[..at], function.params.len());
        let Some([W::LocalGet(local)]) = args.first().copied() else { return };
        if args.len() != function.params.len() || !self.scope_locals.contains(local) {
            return;
        }
        self.known_gets += 1;
        if self.debug {
            self.consumed.insert((list.as_ptr() as usize, at - args.iter().map(|arg| arg.len()).sum::<usize>()));
        }
        let value = self.value_of(local, scope);
        match &value {
            Some(nodes) => self.direct_child_nodes.extend(nodes.iter().copied()),
            None => {
                self.direct_child_nodes.insert(OUTER);
            }
        }
        let entry = self.children.entry(name.trim_start_matches('$').to_owned()).or_insert_with(bottom);
        join(entry, &value);
    }

    fn note_unfamiliar(&mut self, list: &[W], at: usize, name: &str) {
        let params = self.module.get_function(name).map_or(0, |function| function.params.len());
        let args = tarnik_ast::cursor::arguments_before(self.module, &list[..at], params);
        if args
            .iter()
            .any(|arg| matches!(arg.as_slice(), [W::LocalGet(local)] if self.scope_locals.contains(local)))
        {
            self.unfamiliar.insert(name.to_owned());
        }
    }

    /// Record the numbered call at `at`; returns the node it creates.
    fn call(
        &mut self,
        list: &[W],
        at: usize,
        name: &str,
        scope: &mut Value,
        window: &mut Option<usize>,
        straight: Option<usize>,
    ) -> Option<usize> {
        // The arguments do not change between passes: summarize them once.
        let index = self.ops.len();
        if index == self.summaries.len() {
            let summary = self.summarize(list, at, name);
            self.summaries.push(summary);
        }
        let summary = self.summaries[index].clone();
        let constant = |index: usize| summary.constants.get(index).copied().flatten();
        let mut operand = match &summary.first {
            First::Local(local) if self.scope_locals.contains(tarnik_ast::NameText::new(local)) => {
                self.known_gets += 1;
                if self.debug {
                    self.consumed.insert((list.as_ptr() as usize, summary.start));
                }
                Some(local.clone())
            }
            _ => None,
        };
        // `local.get $scope local.tee $saved call $new_scope` (the cursor may
        // list the two in either order); the get was counted with the tee.
        if matches!(name, "$new_scope" | "$extract_parent_scope")
            && let First::Saved(local) = &summary.first
            && self.scope_locals.contains(tarnik_ast::NameText::new(local))
        {
            operand = Some(local.clone());
        }
        let chained_parent = if name == "$new_scope" { self.pending_parent.take() } else { None };
        let module_var_read = is_module_var_read(name);
        if module_var_read
            && operand.is_none()
            && matches!(&summary.first, First::Local(local) if self.reference_locals.contains(local.as_str()))
        {
            // Reference read of a module-level variable: `$reference` is kept
            // at runtime (we intentionally do not increment `reference_uses` so
            // its resolve remains in `shared_references`).
            operand = Some("$scope".to_owned());
        }
        let mut reference = None;
        if matches!(name, "$fs_get_binding_reference" | "$fs_put_binding_reference") {
            if let First::Local(local) = &summary.first
                && let Some(resolve) = self.references.get(local)
            {
                reference = *resolve;
                *self.reference_uses.entry(local.clone()).or_default() += 1;
            }
            // Relative to `$scope` where the reference is used.
            operand = Some("$scope".to_owned());
        }
        let mut value = match &operand {
            Some(local) => self.value_of(local, scope),
            None => None,
        };
        let id = if module_var_read { None } else { constant(1) };
        let mut created = None;
        let kind = match name {
            "$new_scope" => {
                if let Some(parent) = chained_parent {
                    value = parent;
                } else if operand.is_none() {
                    self.fail("new_scope operand");
                }
                let site = self.ops.len();
                let entry = self.ops.is_empty() && at == 1 && operand.as_deref() == Some("$parentScope");
                let node = self.node_at(site, value.clone());
                if entry {
                    self.root = Some(node);
                }
                kill(&mut self.facts, &BTreeSet::from([node]));
                if let Some(created) = self.creating.last_mut() {
                    created.insert(node);
                }
                match list.get(at + 1) {
                    Some(W::LocalSet(target)) if self.scope_locals.contains(target) => {
                        let target = target.clone();
                        self.assign(&target, single(node), scope);
                        if target == "$scope" {
                            created = Some(node);
                        }
                    }
                    _ => self.fail("new_scope result"),
                }
                Kind::NewScope { node }
            }
            "$extract_parent_scope" => {
                if operand.is_none() {
                    self.fail("extract_parent_scope operand");
                }
                let parent = match &value {
                    Some(nodes) => {
                        let mut parent = bottom();
                        for &node in nodes {
                            if node == OUTER {
                                parent = None;
                            } else {
                                let of = self.nodes[node].parent.clone();
                                join(&mut parent, &of);
                            }
                        }
                        parent
                    }
                    None => None,
                };
                match list.get(at + 1) {
                    Some(W::LocalSet(target)) if self.scope_locals.contains(target) => {
                        let target = target.clone();
                        self.assign(&target, parent, scope);
                    }
                    Some(W::Call(next)) if next == "$new_scope" => {
                        self.pending_parent = Some(parent);
                    }
                    _ => self.fail("extract_parent_scope result"),
                }
                Kind::ExtractParent
            }
            "$get_variable" | STABLE_READ | IMPORT_READ => Kind::Read,
            "$get_variable_for_typeof" => Kind::Typeof,
            "$assign_variable" => Kind::Write,
            // The flags may follow code clearing a pattern's temporary.
            "$declare_variable" => Kind::Declare { flags: summary.trailing },
            "$fs_predeclare_lexical" => Kind::Predeclare { kind: constant(2) },
            "$fs_predeclare_parameter" => Kind::PredeclareParameter,
            "$fs_declare_body_var" => Kind::BodyVar,
            "$fs_predeclare_local_lexical" => Kind::LocalLexical { kind: constant(2) },
            "$fs_resolve_binding" => {
                // The reference goes to a local, or is used at once.
                if let Some(W::LocalSet(local)) = list.get(at + 1)
                    && self.reference_locals.contains(local.as_str())
                {
                    let this = self.ops.len();
                    let entry = self.references.entry(local.to_string()).or_insert(Some(this));
                    if *entry != Some(this) {
                        *entry = None;
                    }
                    self.reference_sources.entry(local.to_string()).or_default().insert(this);
                }
                Kind::Resolve
            }
            "$fs_get_binding_reference" => Kind::GetReference,
            "$fs_put_binding_reference" => Kind::PutReference,
            "$declare_arguments" => Kind::Arguments,
            "$new_function" => {
                if let Some(child) = &summary.function {
                    let entry = self.children.entry(child.clone()).or_insert_with(bottom);
                    join(entry, &value);
                } else {
                    self.unknown_function_values.push(value.clone());
                }
                self.func_facts.push((value.clone(), self.facts.clone()));
                Kind::Function
            }
            "$fs_install_private_environment" => {
                if let Some(nodes) = &value {
                    for &node in nodes.iter().filter(|node| **node != OUTER) {
                        self.nodes[node].appended = true;
                    }
                }
                Kind::Keep
            }
            "$fs_init_mapped_arguments" => {
                self.mapped = true;
                Kind::Keep
            }
            _ if module_var_read => Kind::ModuleVarRead,
            _ => Kind::Keep,
        };
        if operand.is_none() && !matches!(kind, Kind::NewScope { .. }) {
            self.fail(format!("{name} operand"));
        }
        // A declaration through `$scope` into the node whose prologue is open.
        let declaration = matches!(
            kind,
            Kind::Declare { .. }
                | Kind::Predeclare { .. }
                | Kind::PredeclareParameter
                | Kind::BodyVar
                | Kind::Arguments
                | Kind::LocalLexical { .. }
        );
        let into = |node: &usize| {
            declaration
                && operand.as_deref() == Some("$scope")
                && value.as_ref().is_some_and(|nodes| nodes.len() == 1 && nodes.contains(node))
        };
        let prologue = window.as_ref().filter(|node| into(node)).copied();
        let late_prologue = straight.filter(|node| prologue.is_none() && into(node));
        if prologue.is_none() && !safe_call(name) {
            *window = None;
        }
        let mut initialized = BTreeSet::new();
        if let (Some(id), Some(facts)) = (id, &self.facts) {
            initialized.extend(facts.iter().filter(|(_, key)| *key == id).map(|(node, _)| *node));
        }
        // A renamed lexical binding becomes uninitialized again.
        if let (Kind::LocalLexical { .. }, Some(id), Some(nodes), Some(facts)) = (&kind, id, &value, self.facts.as_mut()) {
            facts.retain(|(node, key)| !(*key == id && nodes.contains(node)));
        }
        // An initialization of the binding in its own node. Only bindings
        // that can be uninitialized (lexical ones, parameters of lists with
        // expressions) need the fact; vars and functions, the bulk of large
        // functions, never do.
        if let (Kind::Declare { flags: Some(flags) }, Some(id), Some(nodes), Some(facts)) =
            (&kind, id, &value, self.facts.as_mut())
            && (flags & (VARIABLE_CONST | VARIABLE_LET) != 0 || *flags == VARIABLE_PARAM)
            && nodes.len() == 1
            && operand.as_deref() == Some("$scope")
        {
            facts.insert((*nodes.iter().next().unwrap(), id));
        }
        let prologue = prologue.or(late_prologue);
        let straight = late_prologue.is_some();
        self.ops.push(Op { kind, operand, value, id, prologue, reference, initialized, straight });
        created
    }
}

/// `ref.cast (ref $Scope)` or `ref.as_non_null`: how a nullable snapshot
/// local is restored into `$scope`.
fn scope_cast(instruction: &W) -> bool {
    match instruction {
        W::RefAsNonNull => true,
        W::RefCast(WasmType::Ref(name, tarnik_ast::Nullable::False)) => name == "$Scope",
        _ => false,
    }
}

/// Locals assigned the result of `fs_resolve_binding` or
/// `fs_global_resolve_binding` (or a null reference lexical_locals left),
/// anywhere in `list`. A local that also saves `$scope` is a snapshot the
/// frontend releases with a null, not a reference.
fn reference_locals(list: &InstructionsListWrapped, found: &mut BTreeSet<String>) {
    let mut nulled = BTreeSet::new();
    let mut snapshots = BTreeSet::new();
    reference_locals_in(list, found, &mut nulled, &mut snapshots);
    found.extend(nulled.difference(&snapshots).cloned());
}

fn reference_locals_in(
    list: &InstructionsListWrapped,
    found: &mut BTreeSet<String>,
    nulled: &mut BTreeSet<String>,
    snapshots: &mut BTreeSet<String>,
) {
    let list = list.borrow();
    for (at, instruction) in list.iter().enumerate() {
        if let W::LocalSet(local) = instruction
            && at > 0
        {
            match &list[at - 1] {
                W::Call(name) if name == "$fs_resolve_binding" || name == "$fs_global_resolve_binding" => {
                    found.insert(local.to_string());
                }
                W::RefNull(_) => {
                    nulled.insert(local.to_string());
                }
                W::LocalGet(source) if source == "$scope" => {
                    snapshots.insert(local.to_string());
                }
                _ => {}
            }
        }
        for nested in tarnik_ast::rewrite::nested_lists(instruction) {
            reference_locals_in(&nested, found, nulled, snapshots);
        }
    }
}

/// Follow `name`'s environments. `Err` says why they cannot be followed.
pub(crate) fn analyze(module: &WatModule, name: &str) -> Result<Analysis, String> {
    let function = module.get_function(name).ok_or("missing")?;
    let mut reference = BTreeSet::new();
    reference_locals(&function.body, &mut reference);
    let is_scope = |ty: &WasmType| matches!(ty, WasmType::Ref(name, _) if name == "$Scope");
    let mut scope_locals: BTreeSet<tarnik_ast::Name> = function
        .locals
        .iter()
        .filter(|(name, ty)| is_scope(ty) && !reference.contains((*name).as_str()))
        .map(|(name, _)| name.clone())
        .collect();
    for (param, ty) in &function.params {
        if let Some(param) = param
            && is_scope(ty)
        {
            scope_locals.insert(param.clone());
        }
    }
    if !scope_locals.contains(tarnik_ast::NameText::new("$scope")) || !scope_locals.contains(tarnik_ast::NameText::new("$parentScope")) {
        return Err("no scope".into());
    }
    let mut walker = Walker {
        module,
        name: name.to_owned(),
        scope_locals,
        reference_locals: reference,
        locals: BTreeMap::new(),
        nodes: vec![Node { parent: None, ..Node::default() }],
        sites: BTreeMap::new(),
        loops: BTreeMap::new(),
        loop_count: 0,
        labels: Vec::new(),
        handlers: Vec::new(),
        facts: Some(BTreeSet::new()),
        creating: Vec::new(),
        loop_creates: BTreeMap::new(),
        ops: Vec::new(),
        references: BTreeMap::new(),
        reference_gets: BTreeMap::new(),
        reference_uses: BTreeMap::new(),
        reference_sources: BTreeMap::new(),
        children: BTreeMap::new(),
        gets: 0,
        known_gets: 0,
        failure: None,
        changed: false,
        mapped: false,
        root: None,
        unfamiliar: BTreeSet::new(),
        debug: debug() > 0,
        summaries: Vec::new(),
        pending: Vec::new(),
        consumed: BTreeSet::new(),
        pending_parent: None,
        func_facts: Vec::new(),
        unknown_function_values: Vec::new(),
        direct_child_nodes: BTreeSet::new(),
    };
    let body = function.body.clone();
    for _ in 0..16 {
        walker.changed = false;
        walker.ops.clear();
        walker.references.clear();
        walker.reference_gets.clear();
        walker.reference_uses.clear();
        walker.reference_sources.clear();
        walker.children.clear();
        walker.gets = 0;
        walker.known_gets = 0;
        walker.loop_count = 0;
        walker.failure = None;
        walker.mapped = false;
        walker.root = None;
        walker.pending.clear();
        walker.consumed.clear();
        walker.pending_parent = None;
        walker.func_facts.clear();
        walker.unknown_function_values.clear();
        walker.direct_child_nodes.clear();
        walker.facts = Some(BTreeSet::new());
        walker.walk(&body, bottom());
        if let Some(failure) = walker.failure.take() {
            return Err(failure);
        }
        if !walker.changed {
            if walker.gets != walker.known_gets {
                if walker.debug {
                    for (position, context) in &walker.pending {
                        if !walker.consumed.contains(position) {
                            eprintln!("environments: {name}: unfamiliar scope use before {context}");
                        }
                    }
                }
                let calls: Vec<_> = walker.unfamiliar.iter().map(String::as_str).collect();
                return Err(if calls.is_empty() {
                    "unfamiliar scope use".into()
                } else {
                    format!("scope passed to {}", calls.join(" "))
                });
            }
            if walker.root.is_none() {
                return Err("entry".into());
            }
            // A reference read by anything but a reference read or write
            // keeps its runtime value.
            let mut shared = BTreeSet::new();
            for (local, sources) in &walker.reference_sources {
                let gets = walker.reference_gets.get(local).copied().unwrap_or(0);
                let uses = walker.reference_uses.get(local).copied().unwrap_or(0);
                if gets != uses || sources.len() != 1 {
                    shared.extend(sources.iter().copied());
                }
            }
            let mut analysis = Analysis {
                nodes: walker.nodes,
                ops: walker.ops,
                children: walker.children,
                mapped: walker.mapped,
                root: walker.root,
                localized: BTreeSet::new(),
                node_locals: BTreeMap::new(),
                static_references: BTreeSet::new(),
                shared_references: shared,
                func_facts: walker.func_facts,
                unknown_function_values: walker.unknown_function_values,
                direct_child_nodes: walker.direct_child_nodes,
            };
            analysis.layout()?;
            // The previous version's order of a large environment, when the
            // unit records its layout (src/layout.rs); slots are found
            // through `slots`, so any order is the same environment.
            if crate::layout::active() {
                for (index, node) in analysis.nodes.iter_mut().enumerate() {
                    let ids: Vec<i32> = node.layout.iter().map(|binding| binding.id).collect();
                    if let Some(order) = crate::layout::environment_order(name, index, &ids).filter(|order| *order != ids) {
                        let position: std::collections::HashMap<i32, usize> = order.iter().enumerate().map(|(at, id)| (*id, at)).collect();
                        node.layout.sort_by_key(|binding| position[&binding.id]);
                        node.slots = node.layout.iter().enumerate().map(|(slot, binding)| (binding.id, slot)).collect();
                    }
                }
            }
            if debug() == 2 {
                for (index, node) in analysis.nodes.iter().enumerate() {
                    eprintln!(
                        "environments: {name}: node {index} parent {:?} layout {:?} late {:?} appended {}",
                        node.parent, node.layout.iter().map(|b| b.id).collect::<Vec<_>>(), node.late, node.appended
                    );
                }
            }
            return Ok(analysis);
        }
    }
    Err("no fixed point".into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExactResolved {
    Slot { node: usize, hops: usize, slot: usize, binding: Binding },
    Outer,
    Dynamic { hops: usize },
    RootLocal,
    NodeLocal { node: usize, binding: Binding },
    Unknown,
}

impl ExactResolved {
    fn public(self) -> Resolved {
        match self {
            ExactResolved::Slot { node, hops, slot, binding } => Resolved::Slot { node, hops, slot, binding },
            ExactResolved::Outer => Resolved::Outer,
            ExactResolved::Dynamic { hops } => Resolved::Dynamic { hops },
            ExactResolved::RootLocal | ExactResolved::NodeLocal { .. } => Resolved::Local,
            ExactResolved::Unknown => Resolved::Unknown,
        }
    }
}

/// How a reference resolves within one function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resolved {
    /// In a node of this function, `hops` created environments above the
    /// operand's.
    Slot { node: usize, hops: usize, slot: usize, binding: Binding },
    /// Beyond this function's environments: in its `$parentScope` chain.
    Outer,
    /// A name lookup starting `hops` created environments above the
    /// operand's.
    Dynamic { hops: usize },
    /// A root binding kept in a Wasm local.
    Local,
    Unknown,
}

impl Analysis {
    /// The prologue declarations become each node's layout; declarations
    /// elsewhere are late.
    fn layout(&mut self) -> Result<(), String> {
        // A declaration that follows user code is allocated early only when
        // no operation before it names its key.
        let mut named = BTreeSet::new();
        for index in 0..self.ops.len() {
            if let Some(id) = self.ops[index].id {
                if self.ops[index].straight && named.contains(&id) {
                    self.ops[index].prologue = None;
                }
                if self.ops[index].prologue.is_none() {
                    named.insert(id);
                }
            }
        }
        for op in &self.ops {
            let Some(id) = op.id.or(if op.kind == Kind::Arguments { Some(ARGUMENTS) } else { None }) else {
                continue;
            };
            let binding = match op.kind {
                Kind::Declare { flags: Some(flags) } => Binding { id, flags, tdz: false },
                Kind::Predeclare { kind: Some(kind) } => Binding { id, flags: kind, tdz: true },
                Kind::PredeclareParameter => Binding { id, flags: VARIABLE_PARAM, tdz: true },
                Kind::BodyVar => Binding { id, flags: VARIABLE_VAR, tdz: false },
                Kind::Arguments => Binding { id, flags: VARIABLE_PARAM, tdz: false },
                Kind::LocalLexical { kind: Some(kind) } => Binding { id, flags: kind, tdz: true },
                Kind::Declare { flags: None } | Kind::Predeclare { kind: None } | Kind::LocalLexical { kind: None } => {
                    // Late wherever it goes.
                    match &op.value {
                        Some(nodes) => {
                            for &node in nodes.iter().filter(|node| **node != OUTER) {
                                self.nodes[node].late.insert(id);
                            }
                        }
                        None => return Err("declaration into an unknown scope".into()),
                    }
                    continue;
                }
                _ => continue,
            };
            match op.prologue {
                Some(node) => {
                    let node = &mut self.nodes[node];
                    if node.slots.contains_key(&id) {
                        // Duplicate parameters and a var or function of a
                        // parameter's name write the existing binding; a second
                        // TDZ declaration would not.
                        if binding.tdz {
                            return Err("repeated lexical declaration".into());
                        }
                    } else {
                        node.slots.insert(id, node.layout.len());
                        node.layout.push(binding);
                    }
                }
                None => match &op.value {
                    Some(nodes) => {
                        for &node in nodes.iter().filter(|node| **node != OUTER) {
                            if !self.nodes[node].slots.contains_key(&id) {
                                self.nodes[node].late.insert(id);
                            }
                        }
                        if nodes.contains(&OUTER) {
                            return Err("declaration into the parent scope".into());
                        }
                    }
                    None => return Err("declaration into an unknown scope".into()),
                },
            }
        }
        // A key declared late in a node where an earlier op found it in the
        // prologue is still a slot; one never in the layout is late.
        for node in &mut self.nodes {
            let slots = &node.slots;
            node.late.retain(|id| !slots.contains_key(id));
        }
        Ok(())
    }

    /// Drop `ids` from the root's layout (they live in Wasm locals).
    pub(crate) fn localize(&mut self, ids: &BTreeSet<i32>) {
        let Some(root) = self.root else { return };
        let node = &mut self.nodes[root];
        node.layout.retain(|binding| !ids.contains(&binding.id));
        node.slots = node.layout.iter().enumerate().map(|(slot, binding)| (binding.id, slot)).collect();
    }

    /// Move individual uncaptured bindings out of each non-opaque scope node
    /// into checked Wasm locals. When all bindings of a node become locals,
    /// `elide` drops the scope allocation altogether.
    ///
    /// `child_captures` maps each child function name in `self.children` to
    /// `Some(free_ids)` when the child and its descendants are fully analyzed
    /// (not opaque), or `None` when the child is opaque or unknown.
    fn localize_nodes(
        &mut self,
        lexical_root: bool,
        child_captures: &BTreeMap<String, Option<BTreeSet<i32>>>,
    ) {
        const MAX_NODE_LOCALS: usize = 64;
        if self.ops.iter().any(|op| op.value.is_none()) {
            return;
        }
        // Precompute ancestor closure for every node; bail out if any parent is unknown.
        let mut reachable: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); self.nodes.len()];
        for n in 1..self.nodes.len() {
            let mut stack = vec![n];
            while let Some(node) = stack.pop() {
                if node == OUTER || !reachable[n].insert(node) {
                    continue;
                }
                match &self.nodes[node].parent {
                    Some(parents) => stack.extend(parents.iter().copied()),
                    None => return,
                }
            }
        }
        let mut opaque_nodes = BTreeSet::new();
        let mut captured_in: Vec<BTreeSet<i32>> = vec![BTreeSet::new(); self.nodes.len()];
        let mark_opaque = |value: &Value, opaque_nodes: &mut BTreeSet<usize>| -> bool {
            let Some(nodes) = value else { return false };
            for &node in nodes {
                if node != OUTER {
                    opaque_nodes.extend(reachable[node].iter().copied());
                }
            }
            true
        };
        for op in &self.ops {
            if matches!(op.kind, Kind::Keep | Kind::BodyVar) && !mark_opaque(&op.value, &mut opaque_nodes) {
                return;
            }
        }
        for value in &self.unknown_function_values {
            if !mark_opaque(value, &mut opaque_nodes) {
                return;
            }
        }
        for (child, value) in &self.children {
            let Some(nodes) = value else { return };
            match child_captures.get(child).and_then(|free| free.as_ref()) {
                Some(free) => {
                    for &node in nodes {
                        if node != OUTER {
                            for &anc in &reachable[node] {
                                captured_in[anc].extend(free.iter().copied());
                            }
                        }
                    }
                }
                None => {
                    if !mark_opaque(value, &mut opaque_nodes) {
                        return;
                    }
                }
            }
        }

        for n in 1..self.nodes.len() {
            let is_root = Some(n) == self.root;
            if (is_root && !lexical_root)
                || opaque_nodes.contains(&n)
                || self.nodes[n].layout.is_empty()
                || !self.nodes[n].late.is_empty()
                || self.nodes[n].appended
                || self.nodes[n].pinned
            {
                continue;
            }
            let remaining = MAX_NODE_LOCALS.saturating_sub(self.node_locals.len());
            if remaining == 0 {
                break;
            }
            let mut candidates: BTreeSet<i32> = self.nodes[n]
                .layout
                .iter()
                .filter(|b| {
                    b.id != ARGUMENTS
                        && writable(b)
                        && !captured_in[n].contains(&b.id)
                        && (!is_root || matches!(b.flags, VARIABLE_LET | VARIABLE_CONST))
                })
                .map(|b| b.id)
                .collect();
            if candidates.is_empty() {
                continue;
            }
            for (index, op) in self.ops.iter().enumerate() {
                let Some(id) = op.id else { continue };
                if !candidates.contains(&id) {
                    continue;
                }
                let nodes = op.value.as_ref().unwrap();
                let mut hits_n = false;
                let mut hits_other = false;
                for &m in nodes {
                    match self.resolve_exact(&single(m), id) {
                        ExactResolved::Slot { node, .. } if node == n => hits_n = true,
                        ExactResolved::Dynamic { .. } | ExactResolved::Unknown
                            if m != OUTER && reachable[m].contains(&n) =>
                        {
                            hits_n = true;
                            hits_other = true;
                        }
                        _ => hits_other = true,
                    }
                }
                if !hits_n {
                    continue;
                }
                // Reject if any op can mix `n` with another node (e.g. loop
                // first/per-iteration copies or try/catch scope joins) or
                // dynamically reach `n`.
                if hits_other {
                    candidates.remove(&id);
                    continue;
                }
                let supported = match op.kind {
                    Kind::Read | Kind::Typeof | Kind::Write => true,
                    Kind::Resolve => self.static_references.contains(&index),
                    Kind::GetReference | Kind::PutReference => {
                        op.reference.is_some_and(|r| self.static_references.contains(&r))
                    }
                    Kind::Declare { flags } => matches!(flags, Some(1 | 2 | 4 | 8 | 16 | 17)),
                    Kind::Predeclare { .. } | Kind::PredeclareParameter | Kind::LocalLexical { .. } => {
                        op.prologue == Some(n)
                    }
                    _ => false,
                };
                if !supported {
                    candidates.remove(&id);
                }
            }
            if candidates.is_empty() {
                continue;
            }
            let localized_ids: BTreeSet<i32> = self.nodes[n]
                .layout
                .iter()
                .map(|b| b.id)
                .filter(|id| candidates.contains(id))
                .take(remaining)
                .collect();
            let mut kept = Vec::with_capacity(self.nodes[n].layout.len() - localized_ids.len());
            for binding in self.nodes[n].layout.drain(..) {
                if localized_ids.contains(&binding.id) {
                    self.node_locals.insert((n, binding.id), binding);
                } else {
                    kept.push(binding);
                }
            }
            self.nodes[n].layout = kept;
            self.nodes[n].slots = self.nodes[n]
                .layout
                .iter()
                .enumerate()
                .map(|(slot, binding)| (binding.id, slot))
                .collect();
        }
    }

    /// Clear `binding.tdz` on any lexical binding proven to be initialized
    /// before every internal read/write AND before every closure creation that
    /// can reach its node. That removes inline TDZ checks inside closures
    /// (`OuterBinding::Slot`) as well as in the declaring function itself.
    fn clear_proven_tdz(&mut self) {
        if self.ops.iter().any(|op| op.value.is_none()) || self.direct_child_nodes.contains(&OUTER) {
            return;
        }
        let ancestors = |nodes_ref: &[Node], start: usize| -> Option<BTreeSet<usize>> {
            let mut seen = BTreeSet::new();
            let mut stack = vec![start];
            while let Some(node) = stack.pop() {
                if node == OUTER || !seen.insert(node) {
                    continue;
                }
                match &nodes_ref[node].parent {
                    Some(parents) => stack.extend(parents.iter().copied()),
                    None => return None,
                }
            }
            Some(seen)
        };
        let mut reachable: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); self.nodes.len()];
        for n in 1..self.nodes.len() {
            let Some(anc) = ancestors(&self.nodes, n) else { return };
            reachable[n] = anc;
        }
        let mut blocked = BTreeSet::new();
        for &n in &self.direct_child_nodes {
            if n < reachable.len() {
                blocked.extend(reachable[n].iter().copied());
            }
        }
        for op in &self.ops {
            if matches!(op.kind, Kind::Keep)
                && let Some(nodes) = &op.value
            {
                for &m in nodes {
                    if m < reachable.len() {
                        blocked.extend(reachable[m].iter().copied());
                    }
                }
            }
            if matches!(op.kind, Kind::LocalLexical { .. })
                && let Some(nodes) = &op.value
            {
                for &m in nodes {
                    if op.prologue != Some(m) {
                        blocked.insert(m);
                    }
                }
            }
        }
        for n in 1..self.nodes.len() {
            if blocked.contains(&n) || self.nodes[n].appended || !self.nodes[n].late.is_empty() {
                continue;
            }
            let count = self.nodes[n].layout.len();
            for slot in 0..count {
                let binding = self.nodes[n].layout[slot];
                if !binding.tdz {
                    continue;
                }
                let id = binding.id;
                let mut has_declare = false;
                let mut safe = true;
                // 1. Every closure created with `n` in its scope chain must be
                //    created after `(n, id)` is initialized on a single path.
                for (fn_val, fn_facts) in &self.func_facts {
                    let Some(nodes) = fn_val else {
                        safe = false;
                        break;
                    };
                    let mut touches_n = false;
                    for &m in nodes {
                        if m < reachable.len() && reachable[m].contains(&n) {
                            touches_n = true;
                            if !self.single_path(m, n) {
                                safe = false;
                                break;
                            }
                        }
                    }
                    if !safe {
                        break;
                    }
                    if touches_n && !fn_facts.as_ref().is_some_and(|f| f.contains(&(n, id))) {
                        safe = false;
                        break;
                    }
                }
                if !safe {
                    continue;
                }
                // 2. Every internal read/write/reference resolving to `(n, id)`
                //    must occur after initialization on a single path.
                for (index, op) in self.ops.iter().enumerate() {
                    if op.id != Some(id) {
                        continue;
                    }
                    if matches!(op.kind, Kind::Declare { .. })
                        && op.value.as_ref().is_some_and(|nodes| nodes.contains(&n))
                    {
                        has_declare = true;
                        continue;
                    }
                    if !matches!(
                        op.kind,
                        Kind::Read | Kind::Typeof | Kind::Write | Kind::GetReference | Kind::PutReference
                    ) {
                        continue;
                    }
                    let nodes = op.value.as_ref().unwrap();
                    let resolves_n = matches!(
                        self.resolution_exact(index),
                        ExactResolved::Slot { node, .. } if node == n
                    ) || nodes.iter().any(|&m| {
                        matches!(self.resolve_exact(&single(m), id), ExactResolved::Slot { node, .. } if node == n)
                    });
                    if resolves_n {
                        let single_ok = nodes
                            .iter()
                            .all(|&m| !(m < reachable.len() && reachable[m].contains(&n)) || self.single_path(m, n));
                        if !op.initialized.contains(&n) || !single_ok {
                            safe = false;
                            break;
                        }
                    }
                }
                if safe && has_declare {
                    self.nodes[n].layout[slot].tdz = false;
                }
            }
        }
    }

    /// Environments with no binding are not created. An `extract_parent_scope`
    /// must leave either only created or only skipped nodes.
    pub(crate) fn elide(
        &mut self,
        lexical_root: bool,
        child_captures: &BTreeMap<String, Option<BTreeSet<i32>>>,
    ) {
        self.clear_proven_tdz();
        self.localize_nodes(lexical_root, child_captures);
        for node in self.nodes.iter_mut().skip(1) {
            node.elided = node.layout.is_empty() && node.late.is_empty() && !node.appended && !node.pinned;
        }
        loop {
            let mut pin = Vec::new();
            for op in &self.ops {
                if op.kind == Kind::ExtractParent
                    && let Some(nodes) = &op.value
                {
                    let elided = nodes.iter().filter(|n| **n != OUTER && self.nodes[**n].elided).count();
                    if elided != 0 && elided != nodes.len() {
                        pin.extend(nodes.iter().copied().filter(|n| *n != OUTER));
                    }
                }
            }
            if pin.iter().all(|n| !self.nodes[*n].elided) {
                break;
            }
            for n in pin {
                self.nodes[n].pinned = true;
                self.nodes[n].elided = false;
            }
        }
    }

    /// `None` when `node` adds nothing: it closes a cycle of skipped
    /// environments (a scope a loop leaves one level deeper each iteration).
    fn resolve_exact_node(&self, node: usize, id: i32, hops: usize, path: &mut Vec<usize>) -> Option<ExactResolved> {
        if node == OUTER {
            return Some(ExactResolved::Outer);
        }
        if let Some(at) = path.iter().position(|n| *n == node) {
            return if path[at..].iter().all(|n| self.nodes[*n].elided) {
                None
            } else {
                Some(ExactResolved::Unknown)
            };
        }
        let this = &self.nodes[node];
        if Some(node) == self.root && self.localized.contains(&id) {
            return Some(ExactResolved::RootLocal);
        }
        if let Some(&binding) = self.node_locals.get(&(node, id)) {
            return Some(ExactResolved::NodeLocal { node, binding });
        }
        if let Some(&slot) = this.slots.get(&id) {
            return Some(ExactResolved::Slot { node, hops, slot, binding: this.layout[slot] });
        }
        if this.late.contains(&id) {
            return Some(ExactResolved::Dynamic { hops });
        }
        let hops = hops + usize::from(!this.elided);
        path.push(node);
        let resolved = self.resolve_exact_value(&this.parent, id, hops, path);
        path.pop();
        resolved
    }

    fn resolve_exact_value(&self, value: &Value, id: i32, hops: usize, path: &mut Vec<usize>) -> Option<ExactResolved> {
        let Some(nodes) = value else { return Some(ExactResolved::Unknown) };
        let mut result = None;
        for &node in nodes {
            let Some(resolved) = self.resolve_exact_node(node, id, hops, path) else { continue };
            match (&mut result, resolved) {
                (_, ExactResolved::Unknown) => return Some(ExactResolved::Unknown),
                (None, _) => result = Some(resolved),
                // The same slot of equivalent environments (a loop's first and
                // per-iteration copies): one may start uninitialized.
                (
                    Some(ExactResolved::Slot { hops: h, slot: s, binding: b, .. }),
                    ExactResolved::Slot { hops, slot, binding, .. },
                ) if (*h, *s, b.id, b.flags) == (hops, slot, binding.id, binding.flags) => {
                    b.tdz |= binding.tdz;
                }
                (Some(previous), resolved) if *previous == resolved => {}
                _ => return Some(ExactResolved::Unknown),
            }
        }
        result
    }

    fn resolve_exact(&self, value: &Value, id: i32) -> ExactResolved {
        self.resolve_exact_value(value, id, 0, &mut Vec::new()).unwrap_or(ExactResolved::Unknown)
    }

    /// How `id` resolves from `value`.
    pub(crate) fn resolve(&self, value: &Value, id: i32) -> Resolved {
        self.resolve_exact(value, id).public()
    }

    /// The number of created environments from `value` to the function's
    /// `$parentScope`, when the same from every node.
    pub(crate) fn depth_to_outer(&self, value: &Value) -> Option<usize> {
        self.depth_value(value, &mut Vec::new()).flatten()
    }

    /// `Some(None)`: no answer; `None`: no contribution (a cycle of skipped
    /// environments).
    fn depth_value(&self, value: &Value, path: &mut Vec<usize>) -> Option<Option<usize>> {
        let Some(nodes) = value.as_ref() else { return Some(None) };
        let mut result = None;
        for &node in nodes {
            let depth = if node == OUTER {
                Some(0)
            } else if let Some(at) = path.iter().position(|n| *n == node) {
                if path[at..].iter().all(|n| self.nodes[*n].elided) {
                    continue;
                }
                None
            } else {
                path.push(node);
                let above = self.depth_value(&self.nodes[node].parent, path);
                path.pop();
                match above {
                    None => continue,
                    Some(above) => above.map(|above| above + usize::from(!self.nodes[node].elided)),
                }
            };
            match (result, depth) {
                (_, None) => return Some(None),
                (None, Some(depth)) => result = Some(depth),
                (Some(previous), Some(depth)) if previous == depth => {}
                _ => return Some(None),
            }
        }
        result.map(Some)
    }

    /// Whether `from` reaches `to` through single parents only, so the
    /// environment `to` is there is one node's.
    pub(crate) fn single_path(&self, from: usize, to: usize) -> bool {
        let mut current = from;
        for _ in 0..self.nodes.len() {
            if current == to {
                return true;
            }
            if current == OUTER {
                return false;
            }
            match self.nodes[current].parent.as_ref() {
                Some(parent) if parent.len() == 1 => current = *parent.iter().next().unwrap(),
                _ => return false,
            }
        }
        false
    }

    /// The resolution each op uses: references use their resolve's, when
    /// it and all its references are rewritten (`check_references`).
    fn resolution_exact(&self, index: usize) -> ExactResolved {
        let op = &self.ops[index];
        let Some(id) = op.id else { return ExactResolved::Unknown };
        match op.kind {
            Kind::Resolve if !self.static_references.contains(&index) => ExactResolved::Unknown,
            Kind::GetReference | Kind::PutReference => match op.reference {
                Some(resolve) if self.static_references.contains(&resolve) => {
                    self.resolve_exact(&self.ops[resolve].value, id)
                }
                _ => ExactResolved::Unknown,
            },
            _ => self.resolve_exact(&op.value, id),
        }
    }

    pub(crate) fn resolution(&self, index: usize) -> Resolved {
        self.resolution_exact(index).public()
    }

    /// Which resolves can be rewritten: each stores its reference in a local
    /// only it assigns, and every read and write through that reference
    /// names the same key and resolves the same way where it is.
    /// `outer_static` says whether a key beyond the function resolves to a
    /// slot. Call again after anything changes resolutions.
    pub(crate) fn check_references(&mut self, outer_static: &impl Fn(i32) -> bool) {
        self.static_references.clear();
        let mut users: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut orphans = BTreeSet::new();
        for (index, op) in self.ops.iter().enumerate() {
            if matches!(op.kind, Kind::GetReference | Kind::PutReference) {
                match op.reference {
                    Some(resolve) => users.entry(resolve).or_default().push(index),
                    None => {
                        orphans.insert(index);
                    }
                }
            }
        }
        let referenced: BTreeSet<usize> = users.keys().copied().collect();
        for (index, op) in self.ops.iter().enumerate() {
            if op.kind != Kind::Resolve {
                continue;
            }
            let Some(id) = op.id else { continue };
            let made = self.resolve_exact(&op.value, id);
            let resolvable = match made {
                ExactResolved::Slot { binding, .. } | ExactResolved::NodeLocal { binding, .. } => writable(&binding),
                ExactResolved::RootLocal => true,
                ExactResolved::Outer => outer_static(id),
                _ => false,
            };
            // A resolve whose reference is consumed some other way, or never
            // through a local the walk saw, keeps its runtime reference.
            if !resolvable || !referenced.contains(&index) || self.shared_references.contains(&index) {
                continue;
            }
            let consistent = users[&index]
                .iter()
                .all(|&user| self.ops[user].id == Some(id) && self.resolve_exact(&self.ops[user].value, id) == made);
            if consistent {
                self.static_references.insert(index);
            }
        }
        let _ = orphans;
    }
}

/// The key the translator gives `arguments` is not known here; the binding
/// optimizer passes it in. This placeholder keeps `Arguments` declarations
/// out of layouts until `set_arguments` replaces them.
const ARGUMENTS: i32 = i32::MIN;

impl Analysis {
    /// The `arguments` key, once known, or `None` to drop the declaration
    /// (no one reads it).
    pub(crate) fn set_arguments(&mut self, id: Option<i32>) {
        for node in &mut self.nodes {
            if node.late.remove(&ARGUMENTS)
                && let Some(id) = id
            {
                node.late.insert(id);
            }
            if let Some(slot) = node.slots.remove(&ARGUMENTS) {
                match id {
                    Some(id) if !node.slots.contains_key(&id) => {
                        node.layout[slot].id = id;
                        node.slots.insert(id, slot);
                    }
                    _ => {
                        node.layout.remove(slot);
                        node.slots =
                            node.layout.iter().enumerate().map(|(slot, binding)| (binding.id, slot)).collect();
                    }
                }
            }
        }
        for op in &mut self.ops {
            if op.kind == Kind::Arguments {
                op.id = id;
            }
        }
    }
}

/// The environment of a node, created where `new_scope` was with its
/// operand (the parent) already on the stack.
pub(crate) fn constructor(module: &mut WatModule, node: &Node) -> InstructionsList {
    let mut code = Vec::new();
    let pairs = node.layout.len() * 2;
    if pairs <= 1000 {
        for binding in &node.layout {
            code.extend(crate::scope_storage::reference(module, binding.id, binding.flags));
            code.extend(initial(binding));
        }
        code.push(W::ArrayNewFixed("$EntriesArray".into(), pairs as u16));
    } else {
        // array.new_fixed has an operand limit: fill a null array.
        code.extend([W::ref_null_any(), W::i32_const(pairs as i32), W::ArrayNew("$EntriesArray".into())]);
        for (slot, binding) in node.layout.iter().enumerate() {
            code.push(W::local_tee("$fs_environment_entries"));
            code.push(W::i32_const((slot * 2) as i32));
            code.extend(crate::scope_storage::reference(module, binding.id, binding.flags));
            code.push(W::ArraySet("$EntriesArray".into()));
            if binding.tdz {
                code.extend([
                    W::local_get("$fs_environment_entries"),
                    W::i32_const((slot * 2 + 1) as i32),
                ]);
                code.extend(initial(binding));
                code.push(W::ArraySet("$EntriesArray".into()));
            }
            code.push(W::local_get("$fs_environment_entries"));
        }
        code.push(W::ref_cast(WasmType::r#ref("$EntriesArray")));
    }
    // No key index: an environment this small is scanned, and its slots
    // are mostly read directly.
    code.extend([
        W::i32_const(node.layout.len() as i32),
        W::ref_null(WasmType::ref_null("$I32Array")),
        W::struct_new("$Scope"),
    ]);
    code
}

fn initial(binding: &Binding) -> InstructionsList {
    if binding.tdz {
        vec![W::i32_const(4), W::RefI31]
    } else {
        vec![W::ref_null_any()]
    }
}

/// A binding beyond a function's own environments, from its
/// `$parentScope`: `depth` created environments up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OuterBinding {
    /// `fixed` when nothing appends to the environment after it is created,
    /// so its entries can be loaded once per activation (an append in its
    /// owner could otherwise happen while this function awaits).
    Slot { depth: usize, slot: usize, binding: Binding, fixed: bool },
    /// Not known to be in any of the environments `depth` covers.
    Dynamic { depth: usize },
}

#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub functions: usize,
    pub environments: usize,
    pub elided: usize,
    pub slots: usize,
    pub locals: usize,
    pub slot_reads: usize,
    pub slot_writes: usize,
    pub checked: usize,
    /// Reads of lexical bindings known initialized.
    pub unchecked: usize,
    pub declarations: usize,
    pub skipped_reads: usize,
    pub kept: usize,
}

pub(crate) fn owner(local: &str, hops: usize) -> InstructionsList {
    let mut code = vec![W::local_get(local)];
    for _ in 0..hops {
        code.extend([W::struct_get("$Scope", "$parent"), W::ref_cast(WasmType::r#ref("$Scope"))]);
    }
    code
}

pub(crate) fn binding_local(id: i32) -> String {
    format!("$fs_binding_{id}")
}

fn node_binding_local(node: usize, id: i32) -> String {
    format!("$fs_node_{node}_{id}")
}


const VALUE: &str = "$fs_environment_value";

/// The environment holding a slot: code leaving its `Scope` on the stack,
/// or a local holding its entries, loaded once where they cannot change
/// (an enclosing environment, whose own code cannot run, and so append,
/// while this activation does; a fully rewritten function's own).
#[derive(Clone)]
pub(crate) enum Owner {
    Scope(InstructionsList),
    Entries(String),
}

/// Where a slot is: its environment's entries and the value's index.
pub(crate) fn address(owner: Owner, slot: usize) -> InstructionsList {
    let mut code = match owner {
        Owner::Scope(mut code) => {
            code.push(W::struct_get("$Scope", "$entries"));
            code
        }
        Owner::Entries(local) => vec![W::local_get(local)],
    };
    code.push(W::i32_const((slot * 2 + 1) as i32));
    code
}

/// The local holding the entries of the environment `depth` created
/// environments above a function's `$parentScope` (which is depth 0).
pub(crate) fn outer_entries(depth: usize) -> String {
    format!("$fs_outer_entries_{depth}")
}

/// The owner of an enclosing environment's slot: its entries loaded at
/// entry when fixed, else the environment itself, found each time.
pub(crate) fn outer_slot_owner(depth: usize, fixed: bool) -> Owner {
    if fixed { Owner::Entries(outer_entries(depth)) } else { Owner::Scope(owner("$parentScope", depth)) }
}

/// Load each of `depths`' entries from `$parentScope` (for a prologue).
pub(crate) fn load_outer_entries(depths: &BTreeSet<usize>) -> InstructionsList {
    let mut code = Vec::new();
    for depth in depths {
        code.extend(owner("$parentScope", *depth));
        code.extend([W::struct_get("$Scope", "$entries"), W::local_set(outer_entries(*depth))]);
    }
    code
}

/// Read a slot, checking for the uninitialized marker where it can be.
pub(crate) fn read(owner: Owner, slot: usize, binding: &Binding, name: &W, stats: &mut Stats) -> InstructionsList {
    let mut code = address(owner, slot);
    code.push(W::ArrayGet("$EntriesArray".into()));
    if binding.tdz {
        code.extend(check(name));
        stats.checked += 1;
    }
    code
}

/// The local the uninitialized-marker check keeps its value in.
pub(crate) const CHECKED: &str = "$fs_lexical_check";

/// Throw a ReferenceError if the value on the stack is the uninitialized
/// marker (i31 4), leaving it on the stack. Inline: most values are not
/// i31 at all, and a runtime call costs about as much as the rest of a read.
pub(crate) fn check(name: &W) -> InstructionsList {
    vec![
        W::local_tee(CHECKED),
        W::RefTest(WasmType::r#ref("i31")),
        W::r#if(
            vec![
                W::local_get(CHECKED),
                W::ref_cast(WasmType::r#ref("i31")),
                W::I31GetU,
                W::i32_const(4),
                W::I32Eq,
                W::r#if(
                    vec![
                        W::local_get(CHECKED),
                        name.clone(),
                        W::call("$fs_lexical_read"),
                        W::Drop,
                    ],
                    None,
                ),
            ],
            None,
        ),
        W::local_get(CHECKED),
    ]
}

/// Whether a write to the binding can be done here; a sloppy function's
/// own name ignores writes and strict code throws, as the runtime decides.
pub(crate) fn writable(binding: &Binding) -> bool {
    !(binding.flags & VARIABLE_CONST != 0 && binding.flags & VARIABLE_FUNC != 0)
}

/// Write `value` (code leaving it on the stack) to a slot, as assignment
/// does: an uninitialized binding throws, and so does a constant.
/// `stale` when evaluating the value may grow the environment's entries.
pub(crate) fn write(
    owner: Owner,
    slot: usize,
    binding: &Binding,
    name: &W,
    value: InstructionsList,
    stale: bool,
    stats: &mut Stats,
) -> InstructionsList {
    if binding.flags & VARIABLE_CONST != 0 {
        // TDZ first, then the TypeError; never returns.
        let mut code = value;
        code.extend(read_raw(owner, slot));
        code.extend([name.clone(), W::call("$fs_const_write"), W::Drop]);
        return code;
    }
    let check = |code: &mut InstructionsList, owner: Owner, stats: &mut Stats| {
        if binding.tdz {
            code.extend(read_raw(owner, slot));
            code.extend(check(name));
            code.push(W::Drop);
            stats.checked += 1;
        }
    };
    let mut code = Vec::new();
    if stale || binding.tdz {
        code.extend(value);
        code.push(W::local_set(VALUE));
        code.extend(address(owner.clone(), slot));
        code.push(W::local_get(VALUE));
        check(&mut code, owner, stats);
    } else {
        code.extend(address(owner, slot));
        code.extend(value);
    }
    code.push(W::ArraySet("$EntriesArray".into()));
    code
}

fn read_raw(owner: Owner, slot: usize) -> InstructionsList {
    let mut code = address(owner, slot);
    code.push(W::ArrayGet("$EntriesArray".into()));
    code
}

/// Initialize (or, for a var, parameter or function, overwrite) a slot.
fn initialize(owner: Owner, slot: usize, value: InstructionsList) -> InstructionsList {
    let mut code = address(owner, slot);
    code.extend(value);
    code.push(W::ArraySet("$EntriesArray".into()));
    code
}

pub(crate) struct Plan<'a> {
    pub analysis: &'a Analysis,
    pub outer: &'a BTreeMap<i32, OuterBinding>,
    pub needs_arguments: bool,
    pub arguments_id: Option<i32>,
}

/// Rewrite `name` by its analysis.
pub(crate) fn rewrite(module: &mut WatModule, name: &str, plan: &Plan<'_>, stats: &mut Stats) {
    let analysis = plan.analysis;
    let mut constructors = BTreeMap::new();
    for (index, node) in analysis.nodes.iter().enumerate().skip(1) {
        if !node.elided && !node.layout.is_empty() {
            constructors.insert(index, constructor(module, node));
        }
        stats.environments += usize::from(!node.elided);
        stats.elided += usize::from(node.elided);
        stats.slots += node.layout.len();
    }
    let large = analysis.nodes.iter().any(|node| node.layout.len() * 2 > 1000);
    // Determine which node-local bindings need an initial marker / null reset
    // when their node is entered.
    let mut node_resets: BTreeMap<usize, InstructionsList> = BTreeMap::new();
    if !analysis.node_locals.is_empty() {
        let mut tdz_observed = BTreeSet::new();
        let mut prologue_declared = BTreeSet::new();
        let mut has_var_declare = BTreeSet::new();
        for (index, op) in analysis.ops.iter().enumerate() {
            let ExactResolved::NodeLocal { node, binding } = analysis.resolution_exact(index) else {
                continue;
            };
            let key = (node, binding.id);
            let known = op.initialized.contains(&node)
                && op
                    .value
                    .as_ref()
                    .filter(|nodes| nodes.len() == 1)
                    .is_some_and(|nodes| analysis.single_path(*nodes.iter().next().unwrap(), node));
            match op.kind {
                Kind::Read | Kind::Typeof | Kind::GetReference => {
                    if binding.tdz && !known {
                        tdz_observed.insert(key);
                    }
                }
                Kind::Write | Kind::PutReference => {
                    if binding.flags & VARIABLE_CONST != 0 || (binding.tdz && !known) {
                        tdz_observed.insert(key);
                    }
                }
                Kind::Declare { flags } => {
                    if op.prologue == Some(node) {
                        prologue_declared.insert(key);
                    }
                    if flags.is_some_and(|f| f & VARIABLE_VAR != 0) {
                        has_var_declare.insert(key);
                    }
                }
                _ => {}
            }
        }
        for (&(node, id), binding) in &analysis.node_locals {
            let local = node_binding_local(node, id);
            if binding.tdz {
                if tdz_observed.contains(&(node, id)) {
                    node_resets
                        .entry(node)
                        .or_default()
                        .extend([W::i32_const(4), W::RefI31, W::local_set(local)]);
                }
            } else if !prologue_declared.contains(&(node, id)) || has_var_declare.contains(&(node, id)) {
                node_resets
                    .entry(node)
                    .or_default()
                    .extend([W::ref_null_any(), W::local_set(local)]);
            }
        }
    }
    let function = module.get_function_mut(name).unwrap();
    for id in &analysis.localized {
        function.add_local_exact(binding_local(*id), WasmType::Anyref);
    }
    for &(node, id) in analysis.node_locals.keys() {
        function.add_local_exact(node_binding_local(node, id), WasmType::Anyref);
    }
    let depths: BTreeSet<usize> = plan
        .outer
        .values()
        .filter_map(|outer| match outer {
            OuterBinding::Slot { depth, fixed: true, .. } => Some(*depth),
            _ => None,
        })
        .collect();
    for depth in &depths {
        function.add_local_exact(outer_entries(*depth), WasmType::r#ref("$EntriesArray"));
    }
    function.add_local_exact(VALUE, WasmType::Anyref);
    function.add_local_exact(CHECKED, WasmType::Anyref);
    if large {
        function.add_local_exact("$fs_environment_entries", WasmType::ref_null("$EntriesArray"));
    }
    stats.locals += analysis.localized.len() + analysis.node_locals.len();
    let prologue = load_outer_entries(&depths);
    let body = function.body.clone();
    let mut seq = 0;
    let selected = |instruction: &W| matches!(instruction, W::Call(target) if numbered(target));
    tarnik_ast::rewrite::rewrite_where(module, &body, &selected, &mut |rewriter, instruction| {
        let W::Call(target) = &instruction else { return Some(instruction) };
        if !numbered(target) {
            return Some(instruction);
        }
        let index = seq;
        seq += 1;
        let Some(op) = analysis.ops.get(index) else { return Some(instruction) };
        let replace = |rewriter: &mut tarnik_ast::rewrite::Rewriter<'_>, code: InstructionsList| {
            rewriter.replace_call_with_arguments(&instruction, code).is_none().then(|| instruction.clone())
        };
        match &op.kind {
            Kind::NewScope { node } => {
                let resets = node_resets.get(node);
                if analysis.nodes[*node].elided {
                    if let Some(resets) = resets {
                        rewriter.extend(resets.iter().cloned());
                    } else {
                        rewriter.extend([W::Nop]);
                    }
                    return None;
                }
                if let Some(resets) = resets {
                    rewriter.extend(resets.iter().cloned());
                }
                if let Some(code) = constructors.get(node) {
                    // The parent stays on the stack.
                    rewriter.extend(code.iter().cloned());
                    return None;
                }
                return Some(instruction);
            }
            Kind::ExtractParent => {
                let all_elided = op
                    .value
                    .as_ref()
                    .is_some_and(|nodes| !nodes.is_empty() && nodes.iter().all(|n| *n != OUTER && analysis.nodes[*n].elided));
                if all_elided {
                    rewriter.extend([W::Nop]);
                    return None;
                }
                // Inline `$extract_parent_scope`: `struct.get $Scope $parent; ref.cast (ref $Scope)`.
                rewriter.extend([W::struct_get("$Scope", "$parent"), W::ref_cast(WasmType::r#ref("$Scope"))]);
                return None;
            }
            Kind::Function | Kind::Keep | Kind::ModuleVarRead => return Some(instruction),
            _ => {}
        }
        // Only writes and declarations need their operands.
        let args = if matches!(
            op.kind,
            Kind::Write | Kind::PutReference | Kind::Declare { .. } | Kind::Arguments
        ) {
            rewriter.arguments(&instruction)
        } else {
            Vec::new()
        };
        let operand = op.operand.as_deref().unwrap_or("$scope");
        let resolved = analysis.resolution_exact(index);
        let id = op.id;
        // The identity proves which slot is read. The exception needs the
        // destination Store's name. Keep the operand even on the cold edge.
        let name_operand = || {
            let name = if args.is_empty() {
                rewriter.output().last().expect("binding name")
            } else {
                &args[1][0]
            };
            debug_assert_eq!(name.i32_identity(), id);
            name
        };
        // The binding is initialized in this activation of its node (a
        // single node: equivalent environments may differ).
        let known = |node: usize| {
            op.initialized.contains(&node)
                && op
                    .value
                    .as_ref()
                    .filter(|nodes| nodes.len() == 1)
                    .is_some_and(|nodes| analysis.single_path(*nodes.iter().next().unwrap(), node))
        };
        // The code reading the binding, or None to keep the operation.
        let reading = |stats: &mut Stats| -> Option<InstructionsList> {
            let id = id?;
            Some(match resolved {
                ExactResolved::RootLocal => vec![W::local_get(binding_local(id))],
                ExactResolved::NodeLocal { node, mut binding } => {
                    let mut code = vec![W::local_get(node_binding_local(node, id))];
                    if known(node) && binding.tdz {
                        binding.tdz = false;
                        stats.unchecked += 1;
                    }
                    if binding.tdz {
                        code.extend(check(name_operand()));
                        stats.checked += 1;
                    }
                    code
                }
                ExactResolved::Slot { node, hops, slot, mut binding } => {
                    stats.slot_reads += 1;
                    if known(node) && binding.tdz {
                        binding.tdz = false;
                        stats.unchecked += 1;
                    }
                    read(Owner::Scope(owner(operand, hops)), slot, &binding, name_operand(), stats)
                }
                ExactResolved::Outer => match plan.outer.get(&id)? {
                    OuterBinding::Slot { depth, slot, binding, fixed } => {
                        stats.slot_reads += 1;
                        read(outer_slot_owner(*depth, *fixed), *slot, binding, name_operand(), stats)
                    }
                    OuterBinding::Dynamic { .. } => return None,
                },
                _ => return None,
            })
        };
        let writing = |value: InstructionsList, stats: &mut Stats| -> Option<InstructionsList> {
            let id = id?;
            Some(match resolved {
                ExactResolved::RootLocal => {
                    let mut code = value;
                    code.push(W::local_set(binding_local(id)));
                    code
                }
                ExactResolved::NodeLocal { node, mut binding } if writable(&binding) => {
                    let local = node_binding_local(node, id);
                    if binding.flags & VARIABLE_CONST != 0 {
                        let mut code = value;
                        code.extend([W::local_get(local), name_operand().clone(), W::call("$fs_const_write"), W::Drop]);
                        return Some(code);
                    }
                    if known(node) {
                        binding.tdz = false;
                    }
                    let mut code = value;
                    if binding.tdz {
                        code.push(W::local_set(VALUE));
                        code.push(W::local_get(local.clone()));
                        code.extend(check(name_operand()));
                        code.push(W::Drop);
                        code.push(W::local_get(VALUE));
                        stats.checked += 1;
                    }
                    code.push(W::local_set(local));
                    code
                }
                ExactResolved::Slot { node, hops, slot, mut binding } if writable(&binding) => {
                    stats.slot_writes += 1;
                    let stale = !analysis.nodes[node].late.is_empty() || analysis.nodes[node].appended;
                    if known(node) {
                        binding.tdz = false;
                    }
                    write(Owner::Scope(owner(operand, hops)), slot, &binding, name_operand(), value, stale, stats)
                }
                ExactResolved::Outer => match plan.outer.get(&id)? {
                    OuterBinding::Slot { depth, slot, binding, fixed } if writable(binding) => {
                        stats.slot_writes += 1;
                        write(outer_slot_owner(*depth, *fixed), *slot, binding, name_operand(), value, !*fixed, stats)
                    }
                    _ => return None,
                },
                _ => return None,
            })
        };
        let code = match &op.kind {
            Kind::Read | Kind::Typeof | Kind::GetReference => match reading(stats) {
                Some(code) => Some(code),
                None if matches!(op.kind, Kind::Read | Kind::Typeof) => {
                    // Start the lookup past the environments that cannot hold
                    // the name.
                    let start = match (resolved, id.and_then(|id| plan.outer.get(&id))) {
                        (ExactResolved::Dynamic { hops }, _) if hops > 0 => Some(owner(operand, hops)),
                        (ExactResolved::Outer, Some(OuterBinding::Dynamic { depth })) => {
                            Some(owner("$parentScope", *depth))
                        }
                        _ => None,
                    };
                    start.map(|mut code| {
                        stats.skipped_reads += 1;
                        // Moving the lookup past known environments changes
                        // only its scope. Preserve a unit's symbolic name
                        // operand so the linker can still bind its address.
                        let name = rewriter.output().last().expect("binding name operand");
                        debug_assert_eq!(name.i32_identity(), id);
                        code.push(name.clone());
                        code.push(instruction.clone());
                        code
                    })
                }
                None => None,
            },
            Kind::Write => writing(args[2].clone(), stats),
            Kind::PutReference => writing(args[2].clone(), stats),
            Kind::Resolve => {
                if analysis.static_references.contains(&index) {
                    Some(vec![W::ref_null(WasmType::ref_null("$Scope"))])
                } else {
                    None
                }
            }
            Kind::Declare { flags } => {
                let value = &args[2];
                // Code before the flags constant (clearing a temporary) still runs.
                let after: InstructionsList = args[3][..args[3].len() - 1].to_vec();
                let hoisted = flags.is_some_and(|f| f & VARIABLE_VAR != 0) && value.as_slice() == [W::ref_null_any()];
                let simple = matches!(
                    flags,
                    Some(VARIABLE_CONST | VARIABLE_LET | VARIABLE_VAR | VARIABLE_PARAM | VARIABLE_FUNC | 17)
                );
                match resolved {
                    // A declaration names its own node: the binding is there,
                    // or it is late and the runtime appends it.
                    ExactResolved::RootLocal if simple => {
                        stats.declarations += 1;
                        let mut code = if hoisted {
                            vec![W::Nop]
                        } else {
                            let mut code = value.clone();
                            code.push(W::local_set(binding_local(id.unwrap())));
                            code
                        };
                        code.extend(after);
                        Some(code)
                    }
                    ExactResolved::NodeLocal { node, .. } if simple => {
                        stats.declarations += 1;
                        let mut code = if hoisted {
                            vec![W::Nop]
                        } else {
                            let mut code = value.clone();
                            code.push(W::local_set(node_binding_local(node, id.unwrap())));
                            code
                        };
                        code.extend(after);
                        Some(code)
                    }
                    ExactResolved::Slot { hops: 0, slot, .. } if simple => {
                        stats.declarations += 1;
                        let mut code =
                            if hoisted { vec![W::Nop] } else { initialize(Owner::Scope(owner(operand, 0)), slot, value.clone()) };
                        code.extend(after);
                        Some(code)
                    }
                    _ => None,
                }
            }
            // A body var starts with the value of the parameter of its name
            // in the parameter environment, which is the body's parent.
            Kind::BodyVar => match resolved {
                ExactResolved::Slot { node, hops: 0, slot, .. } if op.prologue.is_some() => {
                    let parent = analysis.nodes[node].parent.as_ref().filter(|nodes| nodes.len() == 1);
                    let parent = parent.and_then(|nodes| nodes.iter().next().copied()).filter(|p| *p != OUTER);
                    let id = id.unwrap();
                    match parent.map(|p| (p, &analysis.nodes[p])) {
                        Some((p, _)) if Some(p) == analysis.root && analysis.localized.contains(&id) => {
                            stats.declarations += 1;
                            Some(initialize(Owner::Scope(owner(operand, 0)), slot, vec![W::local_get(binding_local(id))]))
                        }
                        Some((_, node)) if !node.late.contains(&id) => {
                            stats.declarations += 1;
                            match node.slots.get(&id).map(|&s| (s, node.layout[s])) {
                                Some((from, binding)) if binding.flags & VARIABLE_PARAM != 0 => {
                                    let hops = usize::from(!node.elided);
                                    let value = read(Owner::Scope(owner(operand, hops)), from, &binding, name_operand(), stats);
                                    Some(initialize(Owner::Scope(owner(operand, 0)), slot, value))
                                }
                                Some(_) | None => Some(vec![W::Nop]),
                            }
                        }
                        _ => None,
                    }
                }
                _ => None,
            },
            Kind::Predeclare { .. } | Kind::PredeclareParameter | Kind::LocalLexical { .. } => match resolved {
                ExactResolved::Slot { node, hops: 0, .. } if op.prologue == Some(node) => {
                    stats.declarations += 1;
                    Some(vec![W::Nop])
                }
                ExactResolved::NodeLocal { node, .. } if op.prologue == Some(node) => {
                    stats.declarations += 1;
                    Some(vec![W::Nop])
                }
                _ => None,
            },
            Kind::Arguments => {
                if !plan.needs_arguments {
                    Some(vec![W::Nop])
                } else {
                    let mut value = vec![W::local_get("$arguments")];
                    value.extend(args[2].clone());
                    value.push(W::call("$fs_arguments_object"));
                    match resolved {
                        ExactResolved::RootLocal => {
                            value.push(W::local_set(binding_local(plan.arguments_id.unwrap())));
                            Some(value)
                        }
                        ExactResolved::Slot { hops: 0, slot, .. } => Some(initialize(Owner::Scope(owner(operand, 0)), slot, value)),
                        _ => None,
                    }
                }
            }
            _ => None,
        };
        match code {
            Some(code) => replace(rewriter, code),
            None => {
                stats.kept += 1;
                if debug() == 2 {
                    eprintln!(
                        "environments: {name}: kept {:?} {:?} value {:?} prologue {:?} -> {:?}",
                        op.kind, op.id, op.value, op.prologue, resolved
                    );
                }
                Some(instruction)
            }
        }
    });
    let function = module.get_function_mut(name).unwrap();
    crate::bindings::clean_scopes(&function.body);
    function.prepend_instructions(prologue);
    stats.functions += 1;
}

impl Analysis {
    /// The keys the function's own environment declares, when every other
    /// environment and operation reaches the parent scope through it: then
    /// none of its references to those keys leaves the function.
    pub(crate) fn sealed_root_ids(&self) -> Option<BTreeSet<i32>> {
        let root = self.root?;
        for (index, node) in self.nodes.iter().enumerate().skip(1) {
            if index != root && node.parent.as_ref().is_none_or(|nodes| nodes.contains(&OUTER)) {
                return None;
            }
        }
        for op in &self.ops {
            let entry = matches!(op.kind, Kind::NewScope { node } if node == root);
            if !entry && op.value.as_ref().is_some_and(|nodes| nodes.contains(&OUTER)) {
                return None;
            }
        }
        let mut ids: BTreeSet<i32> = self.nodes[root].slots.keys().copied().collect();
        ids.remove(&ARGUMENTS);
        Some(ids)
    }

}
