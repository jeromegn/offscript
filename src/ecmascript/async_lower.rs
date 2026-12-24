//! Compile async functions into typed Wasm continuations. Ordinary control-flow
//! edges are tail calls; only await schedules a guest Promise reaction. Each
//! invocation owns a GC frame. Exception edges are explicit, so a rejection
//! enters the same catch/finally region as a synchronous throw at the await.
use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};
use tarnik_ast::{
    IndexMap, Nullable, StructField, WasmType as T, WatFunction, WatInstruction as W, WatModule,
};

const FRAME_PREFIX: &str = "$fs_async_frame_";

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
struct Compiler<'a> {
    module: &'a mut WatModule,
    original: WatFunction,
    frame: String,
    fields: IndexMap<tarnik_ast::Name, T>,
    nodes: Vec<Node>,
    reachable_reads: Vec<BTreeSet<String>>,
    serial: usize,
}

fn stored(ty: &T) -> T {
    match ty {
        T::Ref(name, _) => T::ref_null(name),
        T::NullRef => T::Anyref,
        other => other.clone(),
    }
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
        self.reachable_reads = self.find_reachable_reads();
        // A temporary assigned before use in exactly one continuation need not
        // survive suspension. The first-write rule also handles loop backedges.
        for name in self.original.locals.keys() {
            let mut owner = None;
            let mut confined = true;
            for (id, node) in self.nodes.iter().enumerate() {
                for op in &node.code {
                    if let W::LocalGet(n) | W::LocalSet(n) | W::LocalTee(n) = op {
                        if n == name {
                            if owner.is_none() && matches!(op, W::LocalGet(_)) {
                                confined = false;
                            }
                            if owner.is_some_and(|owner| owner != id) {
                                confined = false;
                            }
                            owner = Some(id);
                        }
                    }
                }
            }
            if confined {
                self.fields.shift_remove(name);
            }
        }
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
        for id in 0..self.nodes.len() {
            // Skip the many control-flow-only blocks. The frame plumbing
            // added by emit_node cannot contain a property operation.
            if crate::lookups::count_sites(&self.nodes[id].code) != 0 {
                site_functions.push(self.node_name(id));
            }
            self.emit_node(id)?;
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
                    // The site's continuation Function, created lazily.
                    self.fields
                        .insert(format!("$async_resume_{id}").into(), T::ref_null("$Function"));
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
    fn find_reachable_reads(&self) -> Vec<BTreeSet<String>> {
        let mut reads: Vec<BTreeSet<String>> = self
            .nodes
            .iter()
            .map(|node| {
                node.code
                    .iter()
                    .filter_map(|op| match op {
                        W::LocalGet(name) => Some(name.to_string()),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        let successors: Vec<Vec<usize>> = self
            .nodes
            .iter()
            .map(|node| {
                let mut next = match &node.end {
                    End::Goto(target) => vec![target.node],
                    End::Branch(yes, no) => vec![yes.node, no.node],
                    End::EnterTry(target, _) => vec![*target],
                    End::Await { next, bad, .. } => vec![*next, *bad],
                    End::Return | End::Throw => vec![],
                };
                if let Some(handler) = &node.handler {
                    next.push(handler.node);
                }
                next
            })
            .collect();
        loop {
            let mut changed = false;
            for id in (0..self.nodes.len()).rev() {
                let previous = reads[id].len();
                for &next in &successors[id] {
                    let inherited = reads[next].clone();
                    reads[id].extend(inherited);
                }
                changed |= reads[id].len() != previous;
            }
            if !changed {
                return reads;
            }
        }
    }

    fn clear_before_await(&self, next: usize, bad: usize, handler: Option<&Handler>) -> Vec<W> {
        let mut needed = self.reachable_reads[next].clone();
        needed.extend(self.reachable_reads[bad].iter().cloned());
        // Registering the await can itself throw synchronously. Its current
        // handler must see the same values as a rejection continuation.
        if let Some(handler) = handler {
            needed.extend(self.reachable_reads[handler.node].iter().cloned());
        }
        let mut code = Vec::new();
        for name in self.fields.keys() {
            let original = self.original.locals.contains_key(name)
                || self
                    .original
                    .params
                    .iter()
                    .any(|(parameter, _)| parameter.as_deref() == Some(name.as_str()));
            if original && !needed.contains(name.as_str()) {
                code.extend(self.clear(name));
            }
        }
        // The result promise and saved operand fields are not original locals.
        // Their existing settlement/resumption ownership remains unchanged.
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
    fn jump(&self, target: &Target, count: usize) -> Vec<W> {
        let mut code: Vec<_> = (0..target.base)
            .chain(count - target.arity..count)
            .map(|i| W::local_get(format!("$s{i}")))
            .collect();
        code.extend([
            W::local_get("$frame"),
            W::return_call(format!("${}", self.node_name(target.node))),
        ]);
        code
    }
    fn emit_node(&mut self, id: usize) -> Result<()> {
        let Node {
            input,
            code,
            stack,
            end,
            handler,
        } = &self.nodes[id];
        let (input, code, stack, end, handler) = (
            input.clone(),
            code.clone(),
            stack.clone(),
            end.clone(),
            handler.clone(),
        );
        let mut f = WatFunction::new(self.node_name(id));
        for (i, ty) in input.iter().enumerate() {
            f.add_param(format!("$in{i}"), ty);
        }
        f.add_param("$frame", &T::r#ref(&self.frame));
        f.add_result(T::Anyref);
        f.add_local_exact("$value", T::Anyref);
        f.add_local_exact("$condition", T::I32);
        let mut body: Vec<_> = (0..input.len())
            .map(|i| W::local_get(format!("$in{i}")))
            .collect();
        for op in code {
            if let W::LocalGet(name) | W::LocalSet(name) | W::LocalTee(name) = &op {
                if !self.fields.contains_key(name) {
                    f.add_local_exact(name, self.original.locals[name].clone());
                    body.push(op);
                    continue;
                }
            }
            match op {
                W::LocalGet(name) => body.extend(self.get(&name)),
                W::LocalSet(ref name) | W::LocalTee(ref name) => {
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
                other => body.push(other),
            }
        }
        match &end {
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
                f.add_local_exact(format!("$s{i}"), ty.clone());
                body.push(W::local_set(format!("$s{i}")));
            }
            match end {
                End::Goto(target) => body.extend(self.jump(&target, stack.len())),
                End::Branch(yes, no) => body.extend([
                    W::local_get("$condition"),
                    W::r#if(
                        self.jump(&yes, stack.len()),
                        Some(self.jump(&no, stack.len())),
                    ),
                ]),
                End::EnterTry(target, saved) => {
                    for (i, name) in saved.iter().enumerate() {
                        body.extend([
                            W::local_get("$frame"),
                            W::local_get(format!("$s{i}")),
                            W::struct_set(&self.frame, name),
                        ]);
                    }
                    body.extend(self.jump(&Target::all(target, stack.len()), stack.len()));
                }
                End::Await {
                    next,
                    bad,
                    saved,
                    used,
                } => {
                    for (i, name) in saved.iter().enumerate() {
                        body.extend([
                            W::local_get("$frame"),
                            W::local_get(format!("$s{i}")),
                            W::struct_set(&self.frame, name),
                        ]);
                    }
                    body.extend(self.clear_before_await(next, bad, handler.as_ref()));
                    body.push(W::local_get("$value"));
                    // One continuation per await site resumes either edge.
                    // fs_async_resume passes the outcome in two globals.
                    let name = format!("{}_resume", self.node_name(id));
                    let mut callback = self.callback(&name);
                    callback.add_local_exact("$value", T::Anyref);
                    callback.add_instructions(vec![
                        W::global_get("$fs_async_resume_value"),
                        W::local_set("$value"),
                    ]);
                    let mut arms = Vec::new();
                    for (target, value) in [(next, used), (bad, true)] {
                        let mut arm = Vec::new();
                        for name in &saved {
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
                        arms.push(arm);
                    }
                    let bad_arm = arms.pop();
                    callback.add_instructions(vec![
                        W::global_get("$fs_async_resume_ok"),
                        W::r#if(arms.pop().unwrap(), bad_arm),
                        W::ref_null_any(),
                    ]);
                    self.module.add_function(callback);
                    // The site's continuation is created on its first await in
                    // this activation and kept in the frame.
                    let field = format!("$async_resume_{id}");
                    let mut create = vec![W::local_get("$frame")];
                    create.extend(self.closure(&name));
                    create.push(W::struct_set(&self.frame, &field));
                    body.extend([
                        W::local_get("$frame"),
                        W::struct_get(&self.frame, &field),
                        W::RefTest(T::NullRef),
                        W::r#if(create, None),
                        W::local_get("$frame"),
                        W::struct_get(&self.frame, &field),
                        W::ref_cast(T::r#ref("$Function")),
                        W::call("$fs_async_await"),
                        W::Return,
                    ]);
                }
                _ => unreachable!(),
            }
        }
        let mut caught = vec![W::local_set("$value")];
        if let Some(handler) = handler {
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
        Ok(())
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
