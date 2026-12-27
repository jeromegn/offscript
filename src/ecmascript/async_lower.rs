//! Compile async functions into typed Wasm continuations. Straight-line paths,
//! branches and the joins after them share a function. Jumps between functions
//! use tail calls. Only await schedules a guest Promise reaction. Each
//! invocation owns a GC frame. Exception edges are explicit, so a rejection
//! enters the same catch/finally region as a synchronous throw at the await.
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, HashMap, HashSet};
use tarnik_ast::{
    IndexMap, Nullable, Signature, StructField, WasmType as T, WatFunction, WatInstruction as W,
    WatModule,
};

const FRAME_PREFIX: &str = "$fs_async_frame_";

// Limit estimated instructions per continuation, leaving room for frame
// accesses and guards before later inlining. Each merged branch nests
// instructions, so bound the depth independently of total size.
const MAX_MERGED_SIZE: usize = 256;
const MAX_MERGED_DEPTH: usize = 32;
// A function with many branches and many locals would otherwise require
// quadratic scratch space. If the analysis cannot fit, retain its fields
// across awaits and clear them at settlement.
const MAX_READ_WORDS: usize = (8 * 1024 * 1024) / size_of::<u64>();

/// A block keeps the enclosing function's source offsets. Its last parameter
/// is the typed frame, even when an awaited value precedes it on the stack.
pub(crate) fn continuation_owner(function: &WatFunction) -> Option<&str> {
    let (_, T::Ref(frame, _)) = function.params.last()? else { return None };
    frame.strip_prefix(FRAME_PREFIX)
}

pub(crate) fn install(module: &mut WatModule, http: bool) {
    // Start creates the result promise of a call; its presence also selects
    // this lowering. Awaits and settlement call the native promise core.
    let mut start = WatFunction::new("fs_http_async_start");
    start.add_param("$constructing", &T::I32);
    start.add_result(T::Anyref);
    start.add_instructions(vec![
        W::local_get("$constructing"),
        W::call("$fs_async_start"),
    ]);
    module.add_function(start);
    if !http {
        return;
    }
    // HTTP jobs carry the request that registered them in __fsOwner.
    let (owner, _) = module.add_data("__fsOwner".encode_utf16().flat_map(u16::to_le_bytes).collect());
    let scope = || [W::global_get("$global_scope"), W::ref_cast(T::r#ref("$Scope"))];
    let get = module
        .get_function_mut("fs_job_owner_get")
        .expect("native promise core");
    let mut body = scope().to_vec();
    body.extend([W::i32_const(owner as i32), W::call("$get_variable")]);
    get.set_body(body);
    let set = module
        .get_function_mut("fs_job_owner_set")
        .expect("native promise core");
    let mut body = scope().to_vec();
    body.extend([
        W::i32_const(owner as i32),
        W::local_get("$owner"),
        W::call("$assign_variable"),
    ]);
    set.set_body(body);
    for (name, js, count) in [("fs_http_ready_check", "__fsReady", 0)] {
        let (key, _) = module.add_data(js.encode_utf16().flat_map(u16::to_le_bytes).collect());
        let mut f = WatFunction::new(name);
        f.add_result(T::Anyref);
        for i in 0..count {
            f.add_param(format!("$a{i}"), &T::Anyref);
        }
        f.add_instructions(vec![
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            module.data_address(key as i32),
            W::call("$get_variable"),
            W::ref_cast(T::r#ref("$Function")),
            W::ref_null_any(),
        ]);
        for i in 0..count {
            f.add_instruction(W::local_get(format!("$a{i}")));
        }
        f.add_instructions(vec![
            W::ArrayNewFixed("$JSArgs".into(), count),
            W::ref_null_any(),
            W::call("$call_function"),
        ]);
        module.add_function(f);
    }
    let mut ready = WatFunction::new("fs_http_ready");
    ready.add_result(T::I32);
    ready.add_instructions(vec![
        W::call("$fs_http_ready_check"),
        W::call("$cast_ref_to_i32_bool"),
    ]);
    module.add_function(ready);
    module.add_export("offscript.http.ready", "func", "$fs_http_ready");
}

/// The translated function becomes a promise wrapper. Return the blocks that
/// now own its property operations so the lookup pass can assign each one a
/// private, guarded feedback cell, shared across invocations and resumptions.
pub(crate) fn lower(module: &mut WatModule, names: &[String]) -> Result<Vec<String>> {
    let mut site_functions = Vec::new();
    for name in names {
        let original = module.get_function(name).context("async function")?.clone();
        Compiler::new(module, original)
            .compile(&mut site_functions)
            .with_context(|| format!("async function {name}"))?;
    }
    Ok(site_functions)
}

#[derive(Clone)]
struct Handler {
    node: usize,
    saved: Vec<String>,
}
#[derive(Clone)]
struct Target {
    node: usize,
    base: usize,
    arity: usize,
}
impl Target {
    fn all(node: usize, count: usize) -> Self {
        Self {
            node,
            base: count,
            arity: 0,
        }
    }
}
#[derive(Clone)]
enum End {
    Goto(Target),
    Branch(Target, Target),
    EnterTry(usize, Vec<String>),
    Await {
        next: usize,
        bad: usize,
        saved: Vec<String>,
        used: bool,
    },
    Return,
    Throw,
}
struct Node {
    input: Vec<T>,
    code: Vec<W>,
    stack: Vec<T>,
    end: End,
    handler: Option<Handler>,
}
impl Node {
    // A local control transfer can join its caller. A try entry, a resumption
    // or an exception handler always needs a separate function.
    fn successors(&self) -> impl Iterator<Item = (usize, bool)> {
        let (a, b, local) = match &self.end {
            End::Goto(target) => (Some(target.node), None, true),
            End::Branch(yes, no) => (Some(yes.node), Some(no.node), true),
            End::EnterTry(target, _) => (Some(*target), None, false),
            End::Await { next, bad, .. } => (Some(*next), Some(*bad), false),
            End::Return | End::Throw => (None, None, false),
        };
        [a, b]
            .into_iter()
            .flatten()
            .map(move |id| (id, local))
            .chain(self.handler.as_ref().map(|h| (h.node, false)))
    }
}
struct Compiler<'a> {
    module: &'a mut WatModule,
    original: WatFunction,
    frame: String,
    fields: IndexMap<tarnik_ast::Name, T>,
    nodes: Vec<Node>,
    /// One bit per original field and node. Saved operands have separate lifetimes.
    reachable_reads: Vec<u64>,
    /// The node whose function holds each node; none if nothing reaches it.
    holders: Vec<Option<usize>>,
    /// Dominator tree within each function, in topological order. The links
    /// avoid allocating a separate vector for every straight-line edge.
    first_child: Vec<Option<usize>>,
    next_sibling: Vec<Option<usize>>,
    /// Whether a node held by another node's function has several ways in.
    joins: Vec<bool>,
    /// The reachable nodes that end in an await, by ID. A suspended frame
    /// stores the index of its node here when there are several.
    awaits: Vec<usize>,
    serial: usize,
}

fn stored(ty: &T) -> T {
    match ty {
        T::Ref(name, _) => T::ref_null(name),
        T::NullRef => T::Anyref,
        other => other.clone(),
    }
}
fn join_label(id: usize) -> String {
    format!("$fs_async_join_{id}")
}
fn join_input(id: usize, index: usize) -> String {
    format!("$join{id}_{index}")
}
impl<'a> Compiler<'a> {
    fn new(module: &'a mut WatModule, original: WatFunction) -> Self {
        let fields = original
            .params
            .iter()
            .map(|(name, ty)| (name.clone().unwrap(), ty.clone()))
            .chain(original.locals.iter().map(|(n, t)| (n.clone(), t.clone())))
            .chain([
                ("$async_promise".into(), T::Anyref),
                ("$async_completed".into(), T::I32),
            ])
            .collect();
        Self {
            frame: format!("{FRAME_PREFIX}{}", original.name),
            module,
            original,
            fields,
            nodes: vec![],
            reachable_reads: vec![],
            holders: vec![],
            first_child: vec![],
            next_sibling: vec![],
            joins: vec![],
            awaits: vec![],
            serial: 0,
        }
    }
    fn node_name(&self, id: usize) -> String {
        format!("fs_async_{}_b{id}", self.original.name)
    }
    fn reserve(&mut self, input: Vec<T>, handler: Option<Handler>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Node {
            stack: input.clone(),
            input,
            code: vec![],
            end: End::Return,
            handler,
        });
        id
    }
    fn saves(&mut self, stack: &[T]) -> Vec<String> {
        self.serial += 1;
        stack
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let name = format!("$async_saved_{}_{}", self.serial, i);
                self.fields.insert(name.as_str().into(), t.clone());
                name
            })
            .collect()
    }
    fn compile(mut self, site_functions: &mut Vec<String>) -> Result<()> {
        // `$async_function_start` is a compile-time boundary used by the
        // legacy async transformer. Offscript's async lowerer consumes the whole
        // body, so strip the marker before compiling continuations.
        let async_start_marker = W::call("$async_function_start");
        let body: Vec<W> = self
            .original
            .body
            .borrow()
            .iter()
            .filter(|instruction| **instruction != async_start_marker)
            .cloned()
            .collect();
        let first = self.sequence(&body, vec![], None, None, &BTreeMap::new())?;
        let (order, single_entry) = self.place_nodes(first);
        let direct = self.prune_frame(first, single_entry);
        self.awaits = order.iter().copied()
            .filter(|&id| matches!(self.nodes[id].end, End::Await { .. }))
            .collect();
        self.awaits.sort_unstable();
        if !self.awaits.is_empty() {
            // The activation's continuation Function, created lazily.
            self.fields.insert("$async_resume".into(), T::ref_null("$Function"));
        }
        if self.awaits.len() > 1 {
            self.fields.insert("$async_state".into(), T::I32);
        }
        self.reachable_reads = self.find_reachable_reads(&order);
        self.module.add_type(
            &self.frame,
            T::Struct(
                self.fields
                    .iter()
                    .map(|(n, t)| StructField {
                        name: Some(n.clone().into()),
                        ty: stored(t),
                        mutable: true,
                    })
                    .collect(),
            ),
        );
        self.module.add_function(self.settle_function());
        // Skip the many control-flow-only blocks. The frame plumbing
        // added by emit_node contains neither a property operation nor a
        // variable read. A block that only calls a module's function still
        // needs its variable cell.
        let mut has_sites = vec![false; self.nodes.len()];
        for (node, holder) in self.nodes.iter().zip(&self.holders) {
            if let Some(root) = *holder {
                has_sites[root] = has_sites[root]
                    || crate::lookups::count_sites(&node.code) != 0
                    || crate::module_sites::has_sites(&node.code);
            }
        }
        for id in 0..self.nodes.len() {
            if self.holders[id] != Some(id) {
                continue;
            }
            if has_sites[id] {
                site_functions.push(self.node_name(id));
            }
            self.emit_function(id, if id == first { &direct } else { &[] });
        }
        if !self.awaits.is_empty() {
            self.module.add_function(self.resume_function());
        }
        if self.awaits.len() > 1 {
            let mut create = WatFunction::new(self.create_name());
            create.add_param("$frame", &T::r#ref(&self.frame));
            create.add_instructions(self.create_continuation());
            self.module.add_function(create);
        }
        let mut wrapper = self.original.clone();
        wrapper.locals.clear();
        wrapper.add_local_exact("$frame", T::r#ref(&self.frame));
        wrapper.add_local_exact("$promise", T::Anyref);
        let mut code = vec![
            W::Identifier(format!("struct.new_default {}", self.frame)),
            W::local_set("$frame"),
        ];
        for (name, _) in &wrapper.params {
            let name = name.as_ref().unwrap();
            if !self.fields.contains_key(name) {
                continue;
            }
            code.extend([
                W::local_get("$frame"),
                W::local_get(name),
                W::struct_set(&self.frame, name),
            ]);
        }
        // The body runs in this call's own execution context. Every node
        // catches its exceptions and settles the promise, which the frame
        // releases on completion; the local keeps it for the return.
        code.extend([
            W::local_get("$frame"),
            W::local_get("$meta"),
            W::RefTest(T::NullRef),
            W::I32Eqz,
            W::call("$fs_http_async_start"),
            W::local_tee("$promise"),
            W::struct_set(&self.frame, "$async_promise"),
        ]);
        code.extend(direct.iter().map(|(name, _)| W::local_get(name)));
        code.extend([
            W::local_get("$frame"),
            W::call(format!("${}", self.node_name(first))),
            W::Drop,
            W::local_get("$promise"),
        ]);
        wrapper.set_body(code);
        self.module
            .get_function_mut(&self.original.name)
            .unwrap()
            .replace(wrapper);
        Ok(())
    }
    fn sequence(
        &mut self,
        code: &[W],
        input: Vec<T>,
        next: Option<usize>,
        handler: Option<Handler>,
        labels: &BTreeMap<String, Target>,
    ) -> Result<usize> {
        let id = self.reserve(input.clone(), handler.clone());
        let mut stack = input;
        let mut straight = Vec::new();
        for (i, op) in code.iter().enumerate() {
            let rest = &code[i + 1..];
            let end = match op {
                W::Return => Some(End::Return),
                W::Throw(tag) => {
                    ensure!(
                        tag == "$JSException",
                        "unsupported async exception tag {tag}"
                    );
                    Some(End::Throw)
                }
                W::ReturnCall(name) => {
                    let call = W::call(name);
                    self.effect(&call, &mut stack)?;
                    straight.push(call);
                    Some(End::Return)
                }
                W::Br(label) => Some(End::Goto(
                    labels
                        .get(label.as_str())
                        .with_context(|| format!("unknown branch {label}"))?
                        .clone(),
                )),
                W::BrIf(label) => {
                    stack.pop().context("branch condition")?;
                    let after =
                        self.sequence(rest, stack.clone(), next, handler.clone(), labels)?;
                    Some(End::Branch(
                        labels.get(label.as_str()).context("branch label")?.clone(),
                        Target::all(after, stack.len()),
                    ))
                }
                W::If { then, r#else } => {
                    stack.pop().context("if condition")?;
                    let after =
                        self.sequence(rest, stack.clone(), next, handler.clone(), labels)?;
                    let yes = self.sequence(
                        &then.borrow(),
                        stack.clone(),
                        Some(after),
                        handler.clone(),
                        labels,
                    )?;
                    let no = if let Some(no) = r#else {
                        self.sequence(
                            &no.borrow(),
                            stack.clone(),
                            Some(after),
                            handler.clone(),
                            labels,
                        )?
                    } else {
                        after
                    };
                    Some(End::Branch(
                        Target::all(yes, stack.len()),
                        Target::all(no, stack.len()),
                    ))
                }
                W::Block {
                    label,
                    signature,
                    instructions,
                } => {
                    ensure!(
                        signature.params.is_empty(),
                        "async block parameters unsupported"
                    );
                    let mut output = stack.clone();
                    output.extend(signature.result.clone());
                    let after = self.sequence(rest, output, next, handler.clone(), labels)?;
                    let mut labels = labels.clone();
                    labels.insert(
                        label.to_string(),
                        Target {
                            node: after,
                            base: stack.len(),
                            arity: usize::from(signature.result.is_some()),
                        },
                    );
                    let body = self.sequence(
                        &instructions.borrow(),
                        stack.clone(),
                        Some(after),
                        handler.clone(),
                        &labels,
                    )?;
                    Some(End::Goto(Target::all(body, stack.len())))
                }
                W::Loop {
                    label,
                    instructions,
                } => {
                    let after =
                        self.sequence(rest, stack.clone(), next, handler.clone(), labels)?;
                    let head = self.reserve(stack.clone(), handler.clone());
                    let mut labels = labels.clone();
                    labels.insert(label.to_string(), Target::all(head, stack.len()));
                    let body = self.sequence(
                        &instructions.borrow(),
                        stack.clone(),
                        Some(after),
                        handler.clone(),
                        &labels,
                    )?;
                    self.nodes[head].end = End::Goto(Target::all(body, stack.len()));
                    Some(End::Goto(Target::all(head, stack.len())))
                }
                W::Try {
                    try_block,
                    catches,
                    catch_all,
                } => {
                    ensure!(
                        catch_all.is_none() && catches.len() == 1 && catches[0].0 == "$JSException",
                        "unsupported async catch"
                    );
                    let after =
                        self.sequence(rest, stack.clone(), next, handler.clone(), labels)?;
                    let mut caught = stack.clone();
                    caught.push(T::Anyref);
                    let catch = self.sequence(
                        &catches[0].1.borrow(),
                        caught,
                        Some(after),
                        handler.clone(),
                        labels,
                    )?;
                    let saved = self.saves(&stack);
                    let body = self.sequence(
                        &try_block.borrow(),
                        stack.clone(),
                        Some(after),
                        Some(Handler {
                            node: catch,
                            saved: saved.clone(),
                        }),
                        labels,
                    )?;
                    Some(End::EnterTry(body, saved))
                }
                W::Call(name) if name == "$__await__" || name == "$__await_drop__" => {
                    stack.pop().context("await operand")?;
                    let used = name == "$__await__";
                    let mut output = stack.clone();
                    if used {
                        output.push(T::Anyref);
                    }
                    let after = self.sequence(rest, output, next, handler.clone(), labels)?;
                    let mut rejected = stack.clone();
                    rejected.push(T::Anyref);
                    let bad = self.sequence(
                        &[W::throw("$JSException")],
                        rejected,
                        None,
                        handler.clone(),
                        labels,
                    )?;
                    let saved = self.saves(&stack);
                    Some(End::Await {
                        next: after,
                        bad,
                        saved,
                        used,
                    })
                }
                other => {
                    self.effect(other, &mut stack)?;
                    straight.push(other.clone());
                    None
                }
            };
            if let Some(end) = end {
                self.nodes[id].code = straight;
                self.nodes[id].stack = stack;
                self.nodes[id].end = end;
                return Ok(id);
            }
        }
        let end = if let Some(next) = next {
            ensure!(
                stack.len() == self.nodes[next].input.len(),
                "unbalanced async continuation stack"
            );
            End::Goto(Target::all(next, stack.len()))
        } else {
            straight.push(W::ref_null_any());
            stack.push(T::Anyref);
            End::Return
        };
        self.nodes[id].code = straight;
        self.nodes[id].stack = stack;
        self.nodes[id].end = end;
        Ok(id)
    }
    /// The nodes reachable from `first`, each before its successors except
    /// along the edges that close a cycle (reverse postorder).
    fn reachable_order(&self, first: usize) -> Vec<usize> {
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut seen = vec![false; self.nodes.len()];
        let mut pending = vec![(first, false)];
        while let Some((id, finished)) = pending.pop() {
            if finished {
                order.push(id);
            } else if !std::mem::replace(&mut seen[id], true) {
                pending.push((id, true));
                pending.extend(self.nodes[id].successors().map(|(next, _)| (next, false)));
            }
        }
        order.reverse();
        order
    }
    /// Choose the function that holds each reachable node. A node joins its
    /// predecessors' function when every way in is an ordinary edge from that
    /// function under the same handler. The entry, handlers, try bodies and
    /// both edges of an await keep functions of their own. So does the target
    /// of an edge that closes a cycle, hence each cycle still passes through
    /// a function entry and its interruption poll.
    fn place_nodes(&mut self, first: usize) -> (Vec<usize>, bool) {
        let count = self.nodes.len();
        let order = self.reachable_order(first);
        let mut position = vec![0; count];
        for (at, &id) in order.iter().enumerate() {
            position[id] = at;
        }
        let mut single_entry = true;
        let mut separate = vec![false; count];
        separate[first] = true;
        for &id in &order {
            let handler = self.nodes[id].handler.as_ref().map(|handler| handler.node);
            for (next, ordinary) in self.nodes[id].successors() {
                let inner = self.nodes[next]
                    .handler
                    .as_ref()
                    .map(|handler| handler.node);
                single_entry &= next != first;
                separate[next] |= !ordinary || inner != handler || position[next] <= position[id];
            }
        }
        let mut holders: Vec<Option<usize>> = vec![None; count];
        let mut dominators: Vec<Option<usize>> = vec![None; count];
        let mut joins = vec![false; count];
        let mut sizes = vec![0; count];
        let mut depths = vec![0; count];
        for &id in &order {
            // Every predecessor of a node that is not separate precedes it,
            // so its dominator is final here.
            let node = &self.nodes[id];
            let size = node.code.len() + 4 * node.stack.len() + 16;
            let dominator = dominators[id]
                .filter(|_| !separate[id])
                .filter(|&dominator| {
                    let root = holders[dominator].unwrap();
                    depths[dominator] < MAX_MERGED_DEPTH && sizes[root] + size <= MAX_MERGED_SIZE
                });
            let root = match dominator {
                Some(dominator) => {
                    depths[id] = depths[dominator] + 1;
                    holders[dominator].unwrap()
                }
                None => {
                    joins[id] = false;
                    id
                }
            };
            holders[id] = Some(root);
            sizes[root] += size;
            for (next, _) in node.successors() {
                if separate[next] {
                    continue;
                }
                let Some(mut other) = dominators[next] else {
                    dominators[next] = Some(id);
                    continue;
                };
                joins[next] = true;
                if holders[other] != Some(root) {
                    separate[next] = true;
                    continue;
                }
                // Both ways in come from this function: climb to the nearest
                // node on every path to them, at the latest its root.
                let mut nearest = id;
                while nearest != other {
                    if position[nearest] > position[other] {
                        nearest = dominators[nearest].unwrap();
                    } else {
                        other = dominators[other].unwrap();
                    }
                }
                dominators[next] = Some(nearest);
            }
        }
        let mut first_child = vec![None; count];
        // Prepend children in reverse order, reusing each child's parent
        // pointer as its sibling link after its last use.
        for &id in order.iter().rev() {
            if holders[id] != Some(id) {
                let parent = dominators[id].unwrap();
                dominators[id] = first_child[parent].replace(id);
            }
        }
        self.holders = holders;
        self.first_child = first_child;
        self.next_sibling = dominators;
        self.joins = joins;
        (order, single_entry)
    }
    fn children(&self, id: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(self.first_child[id], |&next| self.next_sibling[next])
    }
    /// Whether `next`, a successor of `id`, is in the same function and not
    /// its entry.
    fn merged(&self, id: usize, next: usize) -> bool {
        self.holders[next] != Some(next) && self.holders[next] == self.holders[id]
    }
    /// Temporaries that need not survive suspension: used in one function
    /// only, and assigned there on every path before each use. The nodes of a
    /// function form no cycle, so each runs at most once per entry, and the
    /// assignment rule also handles loop backedges, which enter it again.
    /// After a join, count only what its dominators assigned: Wasm likewise
    /// forgets a non-nullable local's assignment at the end of a block.
    fn prune_frame(&mut self, first: usize, single_entry: bool) -> Vec<(tarnik_ast::Name, T)> {
        let mut users = HashMap::new();
        let mut shared = HashSet::new();
        let mut assigned = HashSet::new();
        for id in 0..self.nodes.len() {
            if self.holders[id] != Some(id) {
                continue;
            }
            // Only the wrapper supplies these arguments. A continuation
            // with another incoming edge must get them through the frame.
            assigned.clear();
            if single_entry && id == first {
                assigned.extend(
                    self.original
                        .params
                        .iter()
                        .map(|(n, _)| n.as_ref().unwrap().as_str()),
                );
            }
            self.scan_locals(id, id, &mut assigned, &mut users, &mut shared);
        }
        let mut direct = Vec::new();
        let mut confined = HashSet::new();
        for (name, ty) in &self.original.params {
            let name = name.as_ref().unwrap();
            match users.get(name.as_str()) {
                None => {}
                Some(&owner)
                    if single_entry && owner == first && !shared.contains(name.as_str()) =>
                {
                    direct.push((name.clone(), ty.clone()));
                }
                _ => continue,
            }
            confined.insert(name.clone());
        }
        confined.extend(
            self.original
                .locals
                .keys()
                .filter(|name| !shared.contains(name.as_str()))
                .cloned(),
        );
        self.fields.retain(|name, _| !confined.contains(name));
        direct
    }
    fn scan_locals<'b>(
        &'b self,
        id: usize,
        root: usize,
        assigned: &mut HashSet<&'b str>,
        users: &mut HashMap<&'b str, usize>,
        shared: &mut HashSet<&'b str>,
    ) {
        let mut added = Vec::new();
        for op in &self.nodes[id].code {
            let name = match op {
                W::LocalGet(name) => {
                    let name = name.as_str();
                    if !assigned.contains(name) {
                        shared.insert(name);
                    }
                    name
                }
                W::LocalSet(name) | W::LocalTee(name) => {
                    let name = name.as_str();
                    if assigned.insert(name) {
                        added.push(name);
                    }
                    name
                }
                _ => continue,
            };
            if *users.entry(name).or_insert(root) != root {
                shared.insert(name);
            }
        }
        for next in self.children(id) {
            self.scan_locals(next, root, assigned, users, shared);
        }
        for name in added {
            assigned.remove(name);
        }
    }
    fn get(&self, name: &str) -> Vec<W> {
        if !self.fields.contains_key(tarnik_ast::NameText::new(name)) {
            return vec![W::local_get(name)];
        }
        let mut code = vec![W::local_get("$frame"), W::struct_get(&self.frame, name)];
        if matches!(self.fields[tarnik_ast::NameText::new(name)], T::Ref(_, Nullable::False)) {
            code.push(W::ref_cast(self.fields[tarnik_ast::NameText::new(name)].clone()));
        }
        code
    }
    fn clear(&self, name: &str) -> Vec<W> {
        let ty = stored(&self.fields[tarnik_ast::NameText::new(name)]);
        if !matches!(ty, T::Anyref | T::Ref(..)) {
            return vec![];
        }
        vec![
            W::local_get("$frame"),
            W::ref_null(ty),
            W::struct_set(&self.frame, name),
        ]
    }

    /// Conservative continuation reachability, rather than local last-use
    /// heuristics: loops, rejection paths and every synchronous catch edge all
    /// contribute reads. We deliberately ignore intervening writes, retaining
    /// extra references where a more precise liveness analysis could drop them.
    fn find_reachable_reads(&self, order: &[usize]) -> Vec<u64> {
        // Original parameters and locals precede the result promise. This
        // order is fixed once prune_frame has removed the confined slots.
        let fields = self.original_fields();
        if fields == 0
            || !self
                .nodes
                .iter()
                .any(|node| matches!(node.end, End::Await { .. }))
        {
            return vec![];
        }
        let words = fields.div_ceil(64);
        if self.nodes.len() > MAX_READ_WORDS / words {
            return vec![];
        }
        let mut reads = vec![0; self.nodes.len() * words];
        for &id in order {
            for op in &self.nodes[id].code {
                if let W::LocalGet(name) = op
                    && let Some(slot) = self.fields.get_index_of(name)
                    && slot < fields
                {
                    reads[id * words + slot / 64] |= 1 << (slot % 64);
                }
            }
        }
        // Reverse discovery order usually visits a successor before its
        // predecessors. Node IDs put joins before both branch arms, so
        // using those can require another full pass for each branch.
        loop {
            let mut changed = false;
            for &id in order.iter().rev() {
                for (target, _) in self.nodes[id].successors() {
                    for i in 0..words {
                        let old = reads[id * words + i];
                        let new = old | reads[target * words + i];
                        changed |= old != new;
                        reads[id * words + i] = new;
                    }
                }
            }
            if !changed {
                return reads;
            }
        }
    }

    fn original_fields(&self) -> usize {
        self.fields
            .get_index_of(tarnik_ast::NameText::new("$async_promise"))
            .unwrap()
    }

    fn clear_before_await(&self, next: usize, bad: usize, handler: Option<&Handler>) -> Vec<W> {
        if self.reachable_reads.is_empty() {
            return vec![];
        }
        let fields = self.original_fields();
        let words = fields.div_ceil(64);
        let mut code = Vec::new();
        for (slot, name) in self.fields.keys().take(fields).enumerate() {
            // Registering the await can throw before either continuation runs.
            let needs =
                |id| self.reachable_reads[id * words + slot / 64] & (1u64 << (slot % 64)) != 0;
            if !needs(next) && !needs(bad) && !handler.is_some_and(|h| needs(h.node)) {
                code.extend(self.clear(name));
            }
        }
        code
    }
    /// A continuation Function: its receiver is the frame, and it keeps the
    /// source function's [[HomeObject]] and strictness for the resumed code.
    fn closure(&self, name: &str) -> Vec<W> {
        vec![
            W::global_get("$global_scope"),
            W::ref_cast(T::r#ref("$Scope")),
            W::ref_func(format!("${name}")),
            W::local_get("$frame"),
            W::call("$new_function"),
            W::global_get("$current_home_object"),
            W::call("$fs_set_function_execution_context"),
            W::call("$fs_async_continuation"),
        ]
    }
    fn resume_name(&self) -> String {
        format!("{}_resume", self.node_name(self.awaits[0]))
    }
    fn create_name(&self) -> String {
        format!("{}_continuation", self.node_name(self.awaits[0]))
    }
    /// Create the activation's continuation and keep it in the frame. Every
    /// await uses it: an activation waits at one place at a time, and its
    /// reaction is gone from the promise and the queue once it resumes.
    fn create_continuation(&self) -> Vec<W> {
        let mut code = vec![W::local_get("$frame")];
        code.extend(self.closure(&self.resume_name()));
        code.push(W::struct_set(&self.frame, "$async_resume"));
        code
    }
    /// Resume either edge of the await where the frame is suspended.
    /// fs_async_resume passes the outcome in two globals.
    fn resume_function(&self) -> WatFunction {
        let mut f = self.callback(&self.resume_name());
        f.add_local_exact("$value", T::Anyref);
        f.add_instructions(vec![
            W::global_get("$fs_async_resume_value"),
            W::local_set("$value"),
        ]);
        f.add_instructions(self.resume_edges(0, &self.awaits));
        f.add_instruction(W::ref_null_any());
        f
    }
    /// The edges of `awaits`, whose first index is `base`, found by bisection.
    fn resume_edges(&self, base: usize, awaits: &[usize]) -> Vec<W> {
        if let [id] = awaits {
            let End::Await { next, bad, saved, used } = &self.nodes[*id].end else {
                unreachable!()
            };
            let arm = |target: usize, value: bool| {
                let mut arm = Vec::new();
                for name in saved {
                    arm.extend(self.get(name));
                    // The resumed operand stack now owns this value.
                    arm.extend(self.clear(name));
                }
                if value {
                    arm.push(W::local_get("$value"));
                }
                arm.extend([
                    W::local_get("$frame"),
                    W::return_call(format!("${}", self.node_name(target))),
                ]);
                arm
            };
            return vec![
                W::global_get("$fs_async_resume_ok"),
                W::r#if(arm(*next, *used), Some(arm(*bad, true))),
            ];
        }
        let (low, high) = awaits.split_at(awaits.len() / 2);
        let middle = base + low.len();
        let mut code = self.get("$async_state");
        code.extend([
            W::i32_const(middle as i32),
            W::I32LtU,
            W::r#if(self.resume_edges(base, low), Some(self.resume_edges(middle, high))),
        ]);
        code
    }
    fn callback(&self, name: &str) -> WatFunction {
        let mut f = WatFunction::new(name);
        for (name, ty) in [
            ("$parentScope", T::r#ref("$Scope")),
            ("$this", T::Anyref),
            ("$arguments", T::r#ref("$JSArgs")),
            ("$meta", T::Anyref),
        ] {
            f.add_param(name, &ty);
        }
        f.add_result(T::Anyref);
        f.add_local_exact("$frame", T::r#ref(&self.frame));
        f.add_instructions(vec![
            W::local_get("$this"),
            W::ref_cast(T::r#ref(&self.frame)),
            W::local_set("$frame"),
        ]);
        f
    }
    /// Settle the activation with `$value` and return. Every continuation
    /// that can complete calls one function per async function, rather than
    /// repeating it: clearing the frame takes three instructions per field.
    /// A call rather than a tail call keeps the caller's exception handler
    /// around the settlement, as when it was inline.
    fn settle(&self, fulfilled: bool) -> Vec<W> {
        vec![
            W::local_get("$value"),
            W::i32_const(i32::from(fulfilled)),
            W::local_get("$frame"),
            W::call(format!("${}", self.settle_name())),
            W::Return,
        ]
    }
    fn settle_name(&self) -> String {
        format!("fs_async_{}_settle", self.original.name)
    }
    fn settle_function(&self) -> WatFunction {
        let mut f = WatFunction::new(self.settle_name());
        f.add_param("$value", &T::Anyref);
        f.add_param("$fulfilled", &T::I32);
        f.add_param("$frame", &T::r#ref(&self.frame));
        f.add_result(T::Anyref);
        // The frame is the native Promise capability. Mark it used before
        // adoption can call user code, just like a resolver's once-only guard.
        // This scalar survives reference cleanup and prevents a second settle
        // from trying to read a cleared promise after an exceptional completion.
        let mut settle = vec![
            W::local_get("$frame"),
            W::i32_const(1),
            W::struct_set(&self.frame, "$async_completed"),
        ];
        settle.extend(self.get("$async_promise"));
        settle.extend([
            W::local_get("$fulfilled"),
            W::local_get("$value"),
            W::call("$fs_async_settle"),
        ]);
        let mut code = self.get("$async_completed");
        code.extend([W::I32Eqz, W::r#if(settle, None)]);
        // Adoption jobs own the promise independently. Escaping closures own
        // their lexical scope, so the completed activation can release its refs.
        for name in self.fields.keys() {
            code.extend(self.clear(name));
        }
        code.push(W::ref_null_any());
        f.set_body(code);
        f
    }
    /// Leave `id` for `target` with values of its `count`-entry operand
    /// stack: run a merged node here, or branch to it if it is a join, and
    /// tail call any other.
    fn jump(
        &self,
        id: usize,
        target: &Target,
        count: usize,
        f: &mut WatFunction,
    ) -> Vec<W> {
        let mut code = Vec::with_capacity(target.base + target.arity + 2);
        for i in (0..target.base).chain(count - target.arity..count) {
            code.push(W::local_get(format!("$s{id}_{i}")));
        }
        if self.merged(id, target.node) {
            if !self.joins[target.node] {
                return self.emit_merged(target.node, code, f);
            }
            debug_assert_eq!(code.len(), self.nodes[target.node].input.len());
            for i in (0..code.len()).rev() {
                code.push(W::local_set(join_input(target.node, i)));
            }
            code.push(W::br(join_label(target.node)));
            return code;
        }
        code.extend([
            W::local_get("$frame"),
            W::return_call(format!("${}", self.node_name(target.node))),
        ]);
        code
    }
    /// Follow `code`, the branch that ends node `id`, with the joins that `id`
    /// immediately dominates. Each comes after a block that its predecessors
    /// leave, and the block of a later join encloses the earlier ones, which
    /// can branch to it.
    fn emit_joins(
        &self,
        id: usize,
        mut code: Vec<W>,
        f: &mut WatFunction,
    ) -> Vec<W> {
        for join in self.children(id).filter(|&next| self.joins[next]) {
            code = vec![W::block(join_label(join), Signature::default(), code)];
            let mut input = Vec::new();
            for (i, ty) in self.nodes[join].input.iter().enumerate() {
                // Assigned inside the block, so it cannot be non-nullable.
                let name = join_input(join, i);
                f.add_local_exact(&name, stored(ty));
                input.push(W::local_get(name));
                if matches!(ty, T::Ref(_, Nullable::False)) {
                    input.push(W::RefAsNonNull);
                }
            }
            code.extend(self.emit_merged(join, input, f));
        }
        code
    }
    fn emit_merged(
        &self,
        id: usize,
        input: Vec<W>,
        f: &mut WatFunction,
    ) -> Vec<W> {
        // A call-site marker names the calls before it, back to the last
        // one. Keep this node's from reaching the calls before the edge.
        let mut code = if jawsm::site_markers() {
            vec![
                W::i32_const(jawsm::SITE_MARKER | jawsm::SITE_RESET),
                W::Drop,
            ]
        } else {
            vec![]
        };
        code.extend(self.emit_node(id, input, f));
        code
    }
    /// The function of node `id` and of the nodes merged into it. They share
    /// one exception handler.
    fn emit_function(&mut self, id: usize, direct: &[(tarnik_ast::Name, T)]) {
        let mut f = WatFunction::new(self.node_name(id));
        for (name, ty) in direct {
            f.add_param(name, ty);
        }
        let mut input = Vec::new();
        for (i, ty) in self.nodes[id].input.iter().enumerate() {
            let name = format!("$in{i}");
            f.add_param(&name, ty);
            input.push(W::local_get(name));
        }
        f.add_param("$frame", &T::r#ref(&self.frame));
        f.add_result(T::Anyref);
        f.add_local_exact("$value", T::Anyref);
        f.add_local_exact("$condition", T::I32);
        let body = self.emit_node(id, input, &mut f);
        let mut caught = vec![W::local_set("$value")];
        if let Some(handler) = &self.nodes[id].handler {
            for name in &handler.saved {
                caught.extend(self.get(name));
            }
            caught.extend([
                W::local_get("$value"),
                W::local_get("$frame"),
                W::return_call(format!("${}", self.node_name(handler.node))),
            ]);
        } else {
            caught.extend(self.settle(false));
        }
        f.add_instructions(vec![
            W::r#try(body, vec![("$JSException".into(), caught)], None),
            W::ref_null_any(),
        ]);
        self.module.add_function(f);
    }
    /// The code of node `id` and of the nodes merged after it, with its
    /// operands pushed by `input`. Every path through it leaves `f` or
    /// branches to a join.
    fn emit_node(
        &self,
        id: usize,
        input: Vec<W>,
        f: &mut WatFunction,
    ) -> Vec<W> {
        let Node {
            code,
            stack,
            end,
            handler,
            ..
        } = &self.nodes[id];
        let mut body = input;
        for op in code {
            if let W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) = op {
                if !self.fields.contains_key(name) {
                    if let Some(ty) = self.original.locals.get(name) {
                        f.add_local_exact(name.clone(), ty.clone());
                    }
                    body.push(op.clone());
                    continue;
                }
            }
            match op {
                W::LocalGet(name) => body.extend(self.get(name)),
                W::LocalSet(name) | W::LocalTee(name) => {
                    let tmp = format!("$tmp{name}");
                    f.add_local_exact(&tmp, self.fields[name].clone());
                    body.extend([
                        W::local_set(&tmp),
                        W::local_get("$frame"),
                        W::local_get(&tmp),
                        W::struct_set(&self.frame, name),
                    ]);
                    if matches!(op, W::LocalTee(_)) {
                        body.push(W::local_get(&tmp));
                    }
                }
                other => body.push(other.clone()),
            }
        }
        match end {
            End::Branch(..) => body.push(W::local_set("$condition")),
            End::Await { .. } => body.push(W::local_set("$value")),
            _ => {}
        }
        if matches!(end, End::Return | End::Throw) {
            if matches!(end, End::Throw) {
                body.push(W::throw("$JSException"));
            } else {
                body.push(W::local_set("$value"));
                body.extend((1..stack.len()).map(|_| W::Drop));
                body.extend(self.settle(true));
            }
        } else {
            for (i, ty) in stack.iter().enumerate().rev() {
                f.add_local_exact(format!("$s{id}_{i}"), ty.clone());
                body.push(W::local_set(format!("$s{id}_{i}")));
            }
            match end {
                End::Goto(target) => {
                    body.extend(self.jump(id, target, stack.len(), f));
                }
                End::Branch(yes, no) => {
                    let yes = self.jump(id, yes, stack.len(), f);
                    let no = self.jump(id, no, stack.len(), f);
                    let branch = [W::local_get("$condition"), W::r#if(yes, Some(no))];
                    if self.children(id).any(|next| self.joins[next]) {
                        body.extend(self.emit_joins(id, Vec::from(branch), f));
                    } else {
                        body.extend(branch);
                    }
                }
                End::EnterTry(target, saved) => {
                    for (i, name) in saved.iter().enumerate() {
                        body.extend([
                            W::local_get("$frame"),
                            W::local_get(format!("$s{id}_{i}")),
                            W::struct_set(&self.frame, name),
                        ]);
                    }
                    let target = Target::all(*target, stack.len());
                    body.extend(self.jump(id, &target, stack.len(), f));
                }
                End::Await {
                    next,
                    bad,
                    saved,
                    ..
                } => {
                    for (i, name) in saved.iter().enumerate() {
                        body.extend([
                            W::local_get("$frame"),
                            W::local_get(format!("$s{id}_{i}")),
                            W::struct_set(&self.frame, name),
                        ]);
                    }
                    body.extend(self.clear_before_await(*next, *bad, handler.as_ref()));
                    let create = if self.awaits.len() > 1 {
                        let state = self.awaits.binary_search(&id).unwrap();
                        body.extend([
                            W::local_get("$frame"),
                            W::i32_const(state as i32),
                            W::struct_set(&self.frame, "$async_state"),
                        ]);
                        vec![
                            W::local_get("$frame"),
                            W::call(format!("${}", self.create_name())),
                        ]
                    } else {
                        self.create_continuation()
                    };
                    body.extend([
                        W::local_get("$value"),
                        W::local_get("$frame"),
                        W::struct_get(&self.frame, "$async_resume"),
                        W::RefTest(T::NullRef),
                        W::r#if(create, None),
                        W::local_get("$frame"),
                        W::struct_get(&self.frame, "$async_resume"),
                        W::ref_cast(T::r#ref("$Function")),
                        W::call("$fs_async_await"),
                        W::Return,
                    ]);
                }
                _ => unreachable!(),
            }
        }
        body
    }
    fn effect(&self, op: &W, stack: &mut Vec<T>) -> Result<()> {
        let (count, result): (usize, Option<T>) = match op {
            W::Nop | W::Empty => (0, None),
            W::LocalGet(n) => (0, Some(self.fields[n].clone())),
            W::LocalSet(_) | W::GlobalSet(_) | W::Drop => (1, None),
            W::LocalTee(_) => return Ok(()),
            W::GlobalGet(n) => (
                0,
                Some(
                    self.module
                        .globals
                        .get(n.as_str())
                        .context("async global")?
                        .ty
                        .clone(),
                ),
            ),
            W::Call(n) => {
                let f = self
                    .module
                    .get_function(n)
                    .with_context(|| format!("async call {n}"))?;
                // Numeric pair helpers return an unboxed value and its box.
                ensure!(
                    stack.len() >= f.params.len(),
                    "async operand stack underflow at {op:?}"
                );
                stack.truncate(stack.len() - f.params.len());
                stack.extend(f.results.iter().cloned());
                return Ok(());
            }
            W::RefNull(t) => (
                0,
                Some(if matches!(t, T::Anyref | T::NullRef) {
                    T::Anyref
                } else {
                    stored(t)
                }),
            ),
            W::RefCast(t) => (1, Some(t.clone())),
            W::RefFunc(_) => (0, Some(T::r#ref("$JSFunc"))),
            W::RefI31 => (1, Some(T::I31Ref)),
            W::I31GetS | W::I31GetU | W::RefTest(_) => (1, Some(T::I32)),
            W::RefEq => (2, Some(T::I32)),
            W::StructNew(n) => {
                let Some(T::Struct(fields)) = self.module.get_type_by_name(n) else {
                    bail!("async struct {n}")
                };
                (fields.len(), Some(T::r#ref(n)))
            }
            W::StructGet(n, field) => {
                let Some(T::Struct(fields)) = self.module.get_type_by_name(n) else {
                    bail!("async struct {n}")
                };
                (
                    1,
                    Some(
                        fields
                            .iter()
                            .find(|f| {
                                f.name.as_ref().is_some_and(|name| {
                                    name.trim_start_matches('$') == field.trim_start_matches('$')
                                })
                            })
                            .with_context(|| format!("async field {n}.{field}"))?
                            .ty
                            .clone(),
                    ),
                )
            }
            W::StructSet(..) => (2, None),
            W::ArrayNew(n) => (2, Some(T::r#ref(n))),
            W::ArrayNewFixed(n, count) => (*count as usize, Some(T::r#ref(n))),
            W::ArrayGet(n) | W::ArrayGetU(n) => {
                let Some(T::Array { ty, .. }) = self.module.get_type_by_name(n) else {
                    bail!("async array {n}")
                };
                (2, Some(*ty))
            }
            W::ArraySet(_) => (3, None),
            W::ArrayCopy(..) => (5, None),
            W::ArrayLen => (1, Some(T::I32)),
            W::I32Const(_) => (0, Some(T::I32)),
            W::I64Const(_) => (0, Some(T::I64)),
            W::F32Const(_) => (0, Some(T::F32)),
            W::F64Const(_) | W::F64Inf | W::F64NegInf | W::F64Nan => (0, Some(T::F64)),
            other => {
                let text = other.to_string();
                let opcode = text.trim();
                let (ty, operation) = opcode
                    .split_once('.')
                    .context("unsupported async instruction")?;
                let ty = match ty {
                    "i32" => T::I32,
                    "i64" => T::I64,
                    "f32" => T::F32,
                    "f64" => T::F64,
                    _ => bail!("unsupported async instruction {opcode}"),
                };
                if matches!(
                    operation,
                    "eq" | "ne"
                        | "lt"
                        | "lt_s"
                        | "lt_u"
                        | "le"
                        | "le_s"
                        | "le_u"
                        | "gt"
                        | "gt_s"
                        | "gt_u"
                        | "ge"
                        | "ge_s"
                        | "ge_u"
                ) {
                    (2, Some(T::I32))
                } else if operation == "eqz" {
                    (1, Some(T::I32))
                } else if matches!(
                    operation,
                    "add"
                        | "sub"
                        | "mul"
                        | "div"
                        | "div_s"
                        | "div_u"
                        | "rem_s"
                        | "rem_u"
                        | "and"
                        | "or"
                        | "xor"
                        | "shl"
                        | "shr_s"
                        | "shr_u"
                ) {
                    (2, Some(ty))
                } else if matches!(operation, "neg" | "floor" | "trunc")
                    || operation.starts_with("convert_")
                    || operation.starts_with("trunc_")
                    || operation.starts_with("reinterpret_")
                    || operation.starts_with("extend_")
                    || operation.starts_with("wrap_")
                    || operation.starts_with("promote_")
                    || operation.starts_with("demote_")
                {
                    (1, Some(ty))
                } else {
                    bail!("unsupported async instruction {opcode}")
                }
            }
        };
        ensure!(
            stack.len() >= count,
            "async operand stack underflow at {op:?}"
        );
        stack.truncate(stack.len() - count);
        stack.extend(result);
        Ok(())
    }
}

#[cfg(all(test, feature = "http"))]
mod tests {
    use crate::http::{Packet, Session};

    #[test]
    fn suspension_releases_dead_locals_but_preserves_future_reads_and_captures() {
        let mut live = Vec::new();
        for usage in ["", "length = text.length;", "length = read();"] {
            let capture = if usage.contains("read()") {
                "var read = function () { return text.length; };"
            } else {
                ""
            };
            let source = format!(
                r#"
                var release;
                var gate = new Promise(function (resolve) {{ release = resolve; }});
                async function hold() {{
                    var text = 'abcd';
                    // Concatenation can share both children of a rope. Use a
                    // flat final doubling so the live controls retain all bytes.
                    for (var i=0; i<15; i++) text = i === 14 ? text.repeat(2) : text + text;
                    var length = text.length;
                    {capture}
                    await gate;
                    {usage}
                    return length;
                }}
                serve(function (request) {{
                    if (request.url.indexOf('/release') >= 0) {{
                        release(); return new Response('released');
                    }}
                    return hold().then(function (n) {{ return new Response('' + n); }});
                }});
            "#
            );
            let artifact = crate::http::compile_http(&source).unwrap();
            let engine = crate::http::prepared::engine_with_gc_heap(Some(1024 * 1024)).unwrap();
            let module = wasmtime::Module::new(&engine, &artifact.wasm).unwrap();
            let mut worker = Session::new(&module).unwrap();
            worker
                .dispatch(&Packet::new(9, 0, 0, serde_json::json!({}), vec![]))
                .unwrap();
            let request = |id, path: &str| {
                Packet::new(
                    1,
                    id,
                    1,
                    serde_json::json!({"method":"GET", "url":format!("http://fixture.invalid/{path}"), "headers":[]}),
                    vec![],
                )
            };
            let pending = worker.dispatch(&request(1, "hold")).unwrap();
            assert!(!pending.iter().any(|packet| packet.kind == 1));
            let bytes = worker.collect_memory().unwrap()["live_after_gc_bytes"]
                .as_u64()
                .unwrap();
            live.push(bytes);
            let replies = worker.dispatch(&request(2, "release")).unwrap();
            assert!(
                replies.iter().any(|packet| packet.kind == 1
                    && packet.id == 1
                    && packet.aux == 200
                    && packet.body.as_ref() == b"131072"),
                "{replies:?}"
            );
            assert!(
                replies.iter().any(|packet| packet.kind == 1
                    && packet.id == 2
                    && packet.aux == 200
                    && packet.body.as_ref() == b"released"),
                "{replies:?}"
            );
        }
        // The live controls retain a 131,072-byte Latin-1 backing. The dead
        // local must release it while suspended, including its loop aliases.
        // Captured values remain owned by the escaped lexical environment.
        // Do not assume the former four-byte-per-code-unit representation.
        let backing_bytes = 4 * (1 << 15);
        assert!(live[1] >= live[0] + backing_bytes, "future read: {live:?}");
        assert!(live[2] >= live[0] + backing_bytes, "captured read: {live:?}");
    }
}
