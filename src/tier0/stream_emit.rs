//! A statement transaction retains only owned bytecode and name keys. Local
//! semantic IDs, cleanup ASTs and borrowed spellings die before the next event.
use super::*;
use compact_str::CompactString;
use crate::function_catalog::FunctionCatalog;

pub(super) struct ListEmitter {
    body: Option<Body>,
    names: name_indices::OwnedIndices,
    script: bool,
    strict: bool,
    captures: FastSet<CompactString>,
}

impl ListEmitter {
    pub fn new(facts: &stream_scope::List, source_end: u32) -> Self {
        let script = facts.body.is_none();
        let mut code = vec![0; 36];
        code[32..36].fill(255);
        if script {
            code.extend([Op::Undefined.primary(), Op::Store.primary(), 0, 0]);
        }
        Self {
            body: Some(Body { code, source_end, own_scope: true, arrow: script || facts.arrow,
                registers: u16::from(script),
                ..Body::default() }),
            names: Default::default(), script, strict: facts.strict, captures: FastSet::default(),
        }
    }

    pub fn resolve(&mut self, facts: &stream_scope::List) {
        let script = self.script;
        let arguments = facts.needs_arguments();
        let body = self.body.as_mut().unwrap();
        body.arguments = arguments;
        body.parameters = facts.parameters.len() as u32;
        body.arrow = script || facts.arrow;
        body.scope_keys.clear();
        body.binding_flags.clear();
        let mut slots = Vec::new();
        // Preserve the ordinary emitter's parameter/function/var/lexical order.
        // Hash order must never determine global property insertion order.
        for (index, name) in facts.parameters.iter().enumerate() {
            self.binding(name, 8 | index as u32 * 512, &mut slots);
        }
        for (_, name) in &facts.hoists { self.binding(name, 4, &mut slots); }
        let mut declarations: Vec<_> = facts.declarations.iter().collect();
        declarations.sort_unstable_by_key(|(_, d)| d.span.start);
        for lexical in [false, true] {
            for (name, declaration) in &declarations {
                if declaration.flags.intersects(oxc_syntax::symbol::SymbolFlags::BlockScoped) != lexical { continue; }
                let flags = if declaration.flags.is_const_variable() { 1 } else if lexical { 2 } else { 4 };
                self.binding(name, flags, &mut slots);
            }
        }
        {
            let body = self.body.as_mut().unwrap();
            body.release = body.scope_keys.iter().zip(&body.binding_flags).map(|(&key, &flags)| {
                if body.arguments && flags & 8 != 0 { return false; }
                !facts.declarations.get(&body.names[key as usize]).is_some_and(|d| d.captured)
                    && !self.captures.contains(&body.names[key as usize])
            }).collect();
            body.release_arguments = body.arguments && !facts.captured_arguments
                && !facts.declarations.contains_key("arguments");
        }
        // Open one prologue gap in place. All old operands/targets move by the
        // same amount; source offsets and name/table indexes stay unchanged.
        let start = 36 + usize::from(script) * 4;
        let delta = facts.hoists.len() * 10;
        if delta == 0 { return; }
        let body = self.body.as_mut().unwrap();
        let end = body.code.len();
        body.code.resize(end + delta, 0);
        body.code.copy_within(start..end, start + delta);
        for offset in body.fixups.iter_mut().chain(&mut body.context_ops).chain(&mut body.layout_fixups).chain(&mut body.string_fixups) { *offset += delta as u32; }
        for jump in &mut body.jumps {
            *jump += delta as u32;
            let (at, target) = Body::operand(&body.code, *jump);
            body.code[at..at + 4].copy_from_slice(&((target + delta) as u32).to_le_bytes());
        }
        for site in &mut body.call_sites { site.0 += delta as u32; }
        for creation in &mut body.creations { creation.at += delta; }
        for site in &mut body.regexps { site.at += delta; }
        for site in &mut body.templates { site.at += delta; }
        for site in &mut body.class_sources { site.0 += delta; }
        for fixup in &mut body.private_fixups { fixup.0 += delta; }
        for (index, (span, name)) in facts.hoists.iter().enumerate() {
            let key = self.name(name);
            let body = self.body.as_mut().unwrap();
            let at = start + index * 10;
            body.code[at] = Op::Closure.primary();
            body.creations.push(Creation { at: at + 1, start: span.start, end: span.end, environments: Vec::new() });
            body.code[at + 1..at + 5].fill(0);
            body.code[at + 5] = Op::WriteVar.primary();
            body.fixups.push((at + 6) as u32);
            body.code[at + 6..at + 10].copy_from_slice(&key.to_le_bytes());
        }
    }


    fn name(&mut self, name: &str) -> u32 {
        let body = self.body.as_mut().unwrap();
        let next = body.names.len() as u32;
        let key = self.names.insert(name, next, &body.names);
        if key == next { body.names.push(name); }
        key
    }

    fn binding(&mut self, name: &str, flags: u32, slots: &mut Vec<u32>) {
        let key = self.name(name);
        let body = self.body.as_mut().unwrap();
        slots.resize(body.names.len(), u32::MAX);
        let slot = &mut slots[key as usize];
        if *slot != u32::MAX {
            if flags & 8 != 0 { body.binding_flags[*slot as usize] = flags; }
        } else {
            *slot = body.scope_keys.len() as u32;
            body.scope_keys.push(key);
            body.binding_flags.push(flags);
        }
    }

    pub fn retain_captures(&mut self, catalog: &FunctionCatalog, root: oxc_syntax::scope::ScopeId) {
        // Delayed class initializers are not ordinary function scopes in oxc.
        // The catalog recognizes their captures after the scope pre-scan.
        for binding in &catalog.bindings {
            if binding.scope == root.index() as u32 && binding.captured {
                self.captures.insert(catalog.name(binding.name).into());
            }
        }
    }

    pub fn statements<'a>(&mut self, statements: &'a [Statement<'a>], scopes: &EmissionScopes<'_>,
        catalog: &FunctionCatalog, root: oxc_syntax::scope::ScopeId, function_ids: &[u32],
        wanted: &mut Vec<(u32, u32)>,
    ) -> Result<(), &'static str> {
        if let [Statement::FunctionDeclaration(f)] = statements { wanted.push((f.span.start, f.span.end)); return Ok(()); }
        // Streaming cannot publish native helper ordinals. Direct operations
        // need no island plan; a helper request must reject the transaction.
        // Do not walk the statement or allocate declaration/site maps for it.
        let mut emitter = Emitter {
            enumerated_key: None, receiver_register: None,
            frame_bindings: FastMap::default(),
            body: self.body.take().unwrap(), bindings: FastMap::default(), scope_bindings: Vec::new(),
            scopes, field_captures: catalog, branches: Vec::new(), cleanups: Vec::new(),
            catch_names: Vec::new(), declarations: FastSet::default(), environments: Vec::new(),
            body_declarations: false, island_sites: FastMap::default(),
            name_indices: name_indices::NameIndices::Owned(std::mem::take(&mut self.names)),
            next: u16::from(self.script), strict: self.strict, private_name: None, failure: None,
            last_call: None, last_eval: None, dynamic_bindings: false, completion_register: self.script.then_some(0), actual_register: None,
            eval_flags: u16::from(self.strict) | if self.script { 0 } else { 2 | if !catalog.functions[catalog.scopes[root.index()].function as usize].kind.eq(&crate::function_catalog::Kind::Arrow) { 32 } else { 0 } },
            scope_probe: super::scope_stats::enabled().then(|| super::scope_stats::Probe::scan(None, statements, None, scopes)),
            in_parameters: false, with_bindings: false, function_scope_id: Some(root), cached: false, static_own: false,
            site_anchor: (!self.script).then(|| {
                let function = &catalog.functions[catalog.scopes[root.index()].function as usize];
                match (function.kind, function.class) {
                    (crate::function_catalog::Kind::BaseConstructor | crate::function_catalog::Kind::DerivedConstructor, Some(class)) =>
                        catalog.classes.get(class as usize).map_or(function.start.byte, |class| class.start),
                    _ => function.start.byte,
                }
            }),
        };
        let classes = emitter.body.class_sources.len();
        for statement in statements {
            if let Statement::FunctionDeclaration(f) = statement { wanted.push((f.span.start, f.span.end)); continue; }
            if matches!(statement, Statement::VariableDeclaration(v) if matches!(v.kind,
                VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing)) {
                return Err("streamed root resource lifetime");
            }
            let start = emitter.body.creations.len();
            if emitter.statement(statement).is_none() { return Err(emitter.failure.unwrap_or("streamed statement emission")); }
            if !emitter.body.islands.is_empty() {
                return Err("streamed native helper ordinal");
            }
            if !emitter.branches.is_empty() || !emitter.cleanups.is_empty() || !emitter.environments.is_empty() {
                return Err("streamed cleanup crosses statement");
            }
            wanted.extend(emitter.body.creations[start..].iter().map(|c| (c.start, c.end)));
            // Semantic IDs belong to this group, but each statement starts
            // with its own binding/register state. Reuse scratch capacity and
            // move the growing Body only at the bounded group boundary.
            emitter.bindings.clear();
            emitter.scope_bindings.clear();
            emitter.catch_names.clear();
            emitter.declarations.clear();
            emitter.next = u16::from(self.script);
            emitter.last_call = None;
            emitter.last_eval = None;

        }
        for source in &mut emitter.body.class_sources[classes..] { source.3 = source.3.map(|id| function_ids[id as usize]); }
        let name_indices::NameIndices::Owned(names) = emitter.name_indices else { unreachable!() };
        self.names = names;
        self.body = Some(emitter.body);
        Ok(())
    }

    pub fn finish(mut self) -> Result<Body, &'static str> {
        let mut body = self.body.take().ok_or("failed streamed emitter")?;
        if self.script { body.code.extend([Op::Load.primary(), 0, 0]); }
        else { body.code.push(Op::Undefined.primary()); }
        body.code.push(Op::Return.primary());
        if body.heap_layouts() {
            body.registers = body.registers.checked_add(1).ok_or("streamed registers")?;
            if body.registers > 512 { return Err("streamed register limit"); }
        }
        if body.code.len() > i32::MAX as usize { return Err("streamed bytecode address space"); }
        // Scope cleanup comes from whole-list captures, including uses in
        // sibling statements. There is no global pool or retained AST root.
        // Lookup keys are IDs into Body.names. Release the table before
        // compacting the completed body's retained buffers.
        drop(self.names);
        drop(self.captures);
        body.compact();
        Ok(body)
    }
}
