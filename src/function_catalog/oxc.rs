//! Oxc 0.157 adapter: one AST walk, then linear semantic-table passes.
use super::{Class as ClassRecord, Function as Record, *};
use oxc_ast::{AstKind, ast::*};
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::Scoping;
use oxc_span::Span;
use oxc_syntax::scope::ScopeId;
use foldhash::{HashMap, HashMapExt, HashSet};

pub(crate) enum StaticNames {
    Compact(Vec<StaticName>),
    Utf16(Vec<Vec<u16>>),
}
impl StaticNames {
    pub fn len(&self) -> usize {
        match self { Self::Compact(names) => names.len(), Self::Utf16(names) => names.len() }
    }
    pub fn for_each(self, mut work: impl FnMut(&[u16], Option<([u8; 22], u8)>)) {
        match self {
            Self::Compact(names) => for name in names {
                let short = name.short().map(|(bytes, len)| (*bytes, len));
                name.with_units(|units| work(units, short));
            },
            Self::Utf16(names) => for units in names { work(&units, None); },
        }
    }
}

/// Union statement-local prefixes without allocating a UTF-16 buffer for every
/// repeated short spelling. The final ordering is still the placement ABI's
/// UTF-16 ordering. All retained names belong to this preparation transaction.
pub(crate) struct StaticNameSet<'a> {
    source: &'a str,
    decoded: &'a oxc_allocator::Allocator,
    tiny: u128,
    pairs: [u128; 128],
    ascii: HashSet<&'a str>,
    unicode: HashSet<&'a str>,
    wide: HashSet<Vec<u16>>,
}
impl<'a> StaticNameSet<'a> {
    pub(crate) fn new(source: &'a str, decoded: &'a oxc_allocator::Allocator) -> Self {
        Self { source, decoded, tiny: 0, pairs: [0; 128], ascii: HashSet::default(), unicode: HashSet::default(), wide: HashSet::default() }
    }
    fn units(&mut self, units: Vec<u16>) {
        if units.len() == 1 && units[0] < 128 { self.tiny |= 1 << units[0]; return; }
        if let [a, b] = units.as_slice() && a | b < 128 {
            self.pairs[*a as usize] |= 1 << b;
            return;
        }
        if units.iter().all(|&u| u < 128) {
            let mut text = compact_str::CompactString::with_capacity(units.len());
            for unit in units { text.push(char::from(unit as u8)); }
            self.insert(&text);
        } else { self.wide.insert(units); }
    }
    fn insert(&mut self, name: &str) {
        match name.as_bytes() {
            [a] => { self.tiny |= 1 << a; return; }
            [a, b] if a | b < 128 => { self.pairs[*a as usize] |= 1 << b; return; }
            _ => {}
        }
        let names = if name.is_ascii() { &mut self.ascii } else { &mut self.unicode };
        if !names.contains(name) {
            // Borrow immutable source spellings. Decoded misses must outlive
            // the statement arena; deduplicate Unicode in UTF-8 before its
            // one final conversion instead of decoding every occurrence.
            let start = (name.as_ptr() as usize).wrapping_sub(self.source.as_ptr() as usize);
            let borrowed = start.checked_add(name.len()).and_then(|end| self.source.get(start..end));
            names.insert(borrowed.unwrap_or_else(|| self.decoded.alloc_str(name)));
        }
    }
    pub(crate) fn include_names<'s>(&mut self, names: impl IntoIterator<Item = &'s str>) {
        for name in names { self.insert(name); }
    }
    pub(crate) fn finish(self) -> StaticNames {
        // Minified locals repeat across statement groups. Union one- and
        // two-byte ASCII names without hashing, then materialize each once.
        // The pair bitmap costs a fixed 2 KiB for this transaction only.
        let short = self.tiny.count_ones() as usize
            + self.pairs.iter().map(|bits| bits.count_ones() as usize).sum::<usize>();
        fn bytes(mut bits: u128) -> impl Iterator<Item = u8> {
            std::iter::from_fn(move || {
                if bits == 0 { return None; }
                let byte = bits.trailing_zeros() as u8;
                bits &= bits - 1;
                Some(byte)
            })
        }
        let count = self.ascii.len() + short;
        let tiny = bytes(self.tiny).map(|byte| ([byte, 0], 1u8));
        let pairs = self.pairs.into_iter().enumerate().flat_map(|(first, bits)| bytes(bits)
            .map(move |last| ([first as u8, last], 2u8)));
        let mut short_names = Vec::with_capacity(short);
        short_names.extend(tiny.chain(pairs));
        // ASCII byte order is UTF-16 order. Keep the ordinary ASCII path
        // unchanged even when the source contains non-ASCII comments/regexps.
        let mut names = Vec::with_capacity(count);
        names.extend(self.ascii.into_iter().chain(short_names.iter()
            .map(|(bytes, len)| std::str::from_utf8(&bytes[..*len as usize]).unwrap())));
        names.sort_unstable();
        if self.unicode.is_empty() && self.wide.is_empty() {
            return StaticNames::Compact(names.into_iter().map(StaticName::ascii).collect());
        }
        let mut wide: Vec<_> = self.wide.into_iter()
            .chain(self.unicode.into_iter().map(|name| name.encode_utf16().collect())).collect();
        wide.sort_unstable();
        wide.dedup();
        // Merge before placement: short ASCII stays inline, exact UTF-16
        // (including lone surrogates) transfers ownership into the same vector.
        let mut ascii = names.into_iter().peekable();
        let mut merged = Vec::with_capacity(ascii.len() + wide.len());
        for units in wide {
            while ascii.peek().is_some_and(|name| name.bytes().map(u16::from).cmp(units.iter().copied()).is_lt()) {
                merged.push(StaticName::ascii(ascii.next().unwrap()));
            }
            merged.push(StaticName::Utf16(units.into_boxed_slice()));
        }
        merged.extend(ascii.map(StaticName::ascii));
        StaticNames::Compact(merged)
    }
}

// Short ASCII spellings are common in stubs. Keep them inline until data
// placement; long names and exact UTF-16 (including lone surrogates) keep the
// general representation. Both variants fit in 24 bytes on 64-bit hosts.
pub(crate) enum StaticName {
    Short { bytes: [u8; 22], len: u8 },
    Utf16(Box<[u16]>),
}
impl StaticName {
    fn ascii(text: &str) -> Self {
        if text.len() <= 22 {
            let mut bytes = [0; 22];
            bytes[..text.len()].copy_from_slice(text.as_bytes());
            Self::Short { bytes, len: text.len() as u8 }
        } else { Self::Utf16(text.bytes().map(u16::from).collect()) }
    }
    pub fn with_units<R>(&self, work: impl FnOnce(&[u16]) -> R) -> R {
        match self {
            Self::Short { bytes, len } => {
                let mut units = [0; 22];
                for (unit, &byte) in units.iter_mut().zip(&bytes[..*len as usize]) { *unit = u16::from(byte); }
                work(&units[..*len as usize])
            }
            Self::Utf16(units) => work(units),
        }
    }
    pub fn short(&self) -> Option<(&[u8; 22], u8)> {
        match self { Self::Short { bytes, len } => Some((bytes, *len)), _ => None }
    }
}

#[derive(Default)]
pub(crate) struct PreparationNames<'a> {
    values: HashSet<&'a str>,
    declarations: HashSet<u32>,
    utf16: std::collections::BTreeSet<Vec<u16>>,
}
impl PreparationNames<'_> {
    /// Whole-transaction union: retain each spelling once, with no per-
    /// statement sort, descriptor vector or UTF-16 round trip.
    pub fn into_stream_names(self, names: &mut StaticNameSet) -> HashSet<u32> {
        for name in self.values { names.insert(name); }
        for units in self.utf16 { names.units(units); }
        self.declarations
    }
    pub fn into_names(self, catalog: &FunctionCatalog) -> (StaticNames, HashSet<u32>) {
        // Deduplicate UTF-8 spellings before decoding: the catalog overlaps
        // names collected from syntax. Decode ASCII with an exact-size
        // iterator, then sort code units to preserve the static-name ABI.
        let mut values: Vec<_> = self.values.iter().copied()
            .chain(catalog.names.iter().map(|name| name.as_ref())).collect();
        let names = if self.utf16.is_empty() && values.iter().all(|name| name.is_ascii()) {
            // ASCII byte order is UTF-16 order. Sort borrowed spellings while
            // comparisons can use memcmp, before allocating code-unit buffers.
            values.sort_unstable();
            values.dedup();
            StaticNames::Compact(values.into_iter().map(StaticName::ascii).collect())
        } else {
            let mut names: Vec<_> = self.utf16.into_iter()
                .chain(values.into_iter().map(|name| name.encode_utf16().collect())).collect();
            names.sort_unstable();
            names.dedup();
            StaticNames::Utf16(names)
        };
        (names, self.declarations)
    }
}

impl<'a> PreparationNames<'a> {
    pub(crate) fn include_preparsed(&mut self, names: impl IntoIterator<Item = &'a str>) {
        // HashSet::extend reserves from the iterator's length, but body
        // packets repeat the same short spellings many thousands of times.
        // Grow only for distinct names instead of touching a mostly empty set.
        for name in names { self.values.insert(name); }
    }
}

struct Build<'s, 'a, const DESCRIPTORS: bool> {
    source: &'s str,

    catalog: FunctionCatalog,
    semantic: &'s Scoping,
    // Lookup keys borrow the semantic/AST session; only the catalog owns text.
    names: HashMap<&'s str, u32>,
    scope_stack: Vec<u32>,
    functions: Vec<u32>,
    classes: Vec<u32>,
    delayed: usize,
    context_barriers: Vec<usize>,
    synthetic_scopes: Vec<u32>,
    // Annex B can associate a catch reference with an outer var symbol.
    // Keep the actual lexical owner while making standalone body descriptors.
    catch_scopes: Vec<(&'s str, ScopeId)>,
    // Captures are assembled once, then flattened without per-function maps.
    buffers: &'s mut crate::preparation_memory::CatalogBuffers,
    static_names: Option<PreparationNames<'a>>,
    collect_declarations: bool,
    preparsed_scopes: &'a [oxc_ast::preparse::ScopeSummary<'a>],
    streamed_statements: Option<(Option<u32>, oxc_ast::preparse::Statements<'a>)>,
}
impl<'s, 'a: 's, const DESCRIPTORS: bool> Build<'s, 'a, DESCRIPTORS> {
    fn static_name(&mut self, name: &'a str) {
        if let Some(names) = &mut self.static_names { names.values.insert(name); }
    }
    fn static_string(&mut self, literal: &StringLiteral<'a>) {
        if let Some(value) = literal.value.as_str() {
            self.static_name(value);
        } else if let Some(names) = &mut self.static_names {
            // Lone surrogates have no UTF-8 spelling. Preserve exact code units.
            names.utf16.insert(literal.value.encode_utf16().collect());
        }
    }
    fn name(&mut self, name: &'s str) -> u32 {
        if let Some(&id) = self.names.get(name) {
            return id;
        }
        let id = self.catalog.names.len() as u32;
        self.catalog.names.push(name.into());
        self.names.insert(name, id);
        id
    }
    fn current(&self) -> u32 {
        *self.functions.last().unwrap()
    }
    fn scope(&self) -> u32 {
        *self.scope_stack.last().unwrap_or(&0)
    }
    fn function(
        &mut self,
        span: Span,
        scope: ScopeId,
        name: Option<&'s str>,
        params: &FormalParameters<'_>,
        kind: Kind,
    ) {
        let parent = self.functions.last().copied();
        let class = self.classes.last().copied();
        let name = name.map(|s| self.name(s));
        let length = params
            .items
            .iter()
            .take_while(|p| p.initializer.is_none())
            .count() as u32;
        let simple_parameters = params.rest.is_none()
            && params.items.iter().all(|p| {
                p.initializer.is_none() && matches!(p.pattern, BindingPattern::BindingIdentifier(_))
            });
        let start = self
            .buffers
            .methods
            .get(&span.end)
            .map_or(span.start, |&(_, start)| start);
        let scope = scope.index() as u32;
        let id = self.catalog.functions.len() as u32;
        self.catalog.functions.push(Record {
            start: Position {
                byte: start,
                ..Default::default()
            },
            end: Position {
                byte: span.end,
                ..Default::default()
            },
            parent,
            scope,
            class,
            name,
            kind,
            parameters: params.items.len() as u32 + u32::from(params.rest.is_some()),
            length,
            strict: self.catalog.scopes[scope as usize].strict,
            own_strict: false,
            simple_parameters,
            parameter_expressions: false,
            mapped_arguments: false,
            asynchronous: false,
            generator: false,
            method: self.buffers.methods.contains_key(&span.end),
            implicit_arguments: false,
            needs_arguments: false,
            captured_arguments: false,
            needs_this: false,
            new_target: false,
            super_property: false,
            super_call: false,
            direct_eval: false,
            with: false,
            captures: 0..0,
        });
        struct Parameters<'b> {
            bindings: &'b mut [Binding],
            expressions: bool,
        }
        impl<'a> Visit<'a> for Parameters<'_> {
            fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
                if let Some(id) = id.symbol_id.get() {
                    self.bindings[id.index()].parameter = true;
                }
            }
            fn visit_expression(&mut self, _: &Expression<'a>) {
                self.expressions = true;
            }
        }
        let mut parameters = Parameters {
            bindings: &mut self.catalog.bindings,
            expressions: false,
        };
        parameters.visit_formal_parameters(params);
        let expressions = parameters.expressions;
        let mut implicit = kind != Kind::Arrow;
        for (name, symbol) in self.semantic.get_bindings(ScopeId::new(scope as usize)) {
            if name.as_str() == "arguments"
                && (self.catalog.bindings[symbol.index()].parameter
                    || !expressions && self.semantic.symbol_flags(*symbol).is_block_scoped())
            {
                implicit = false;
            }
        }
        self.catalog.functions[id as usize].implicit_arguments = implicit;
        self.catalog.functions[id as usize].parameter_expressions = expressions;
        self.catalog.scopes[scope as usize].function = id;
        self.functions.push(id);
    }
    // Lexical needs flow through arrows only, never through ordinary functions.
    fn lexical(&mut self, update: impl Fn(&mut Record)) {
        let barrier = self.context_barriers.last().copied().unwrap_or(0);
        for &id in self.functions[barrier..].iter().rev() {
            let f = &mut self.catalog.functions[id as usize];
            update(f);
            if f.kind != Kind::Arrow {
                break;
            }
        }
    }
}
impl<'s, 'a: 's, const DESCRIPTORS: bool> Visit<'a> for Build<'s, 'a, DESCRIPTORS> {
    fn visit_program(&mut self, program: &Program<'a>) {
        if let Some((None, statements)) = self.streamed_statements {
            debug_assert!(program.body.is_empty());
            // Keep the ordinary scope/node hooks, including strictness and
            // function ownership. Only replace the absent statement list.
            let kind = AstKind::Program(self.alloc(program));
            self.enter_node(kind);
            self.enter_scope(self.semantic.root_scope_flags(), &program.scope_id);
            self.visit_directives(&program.directives);
            for statement in statements { self.visit_statement(statement); }
            self.leave_scope();
            self.leave_node(kind);
        } else { walk::walk_program(self, program); }
    }
    fn enter_scope(
        &mut self,
        _: oxc_syntax::scope::ScopeFlags,
        scope: &std::cell::Cell<Option<ScopeId>>,
    ) {
        let id = scope.get().unwrap().index() as u32;
        self.scope_stack.push(id);
        self.catalog.scopes[id as usize].function = self.current();
    }
    fn leave_scope(&mut self) {
        self.scope_stack.pop();
    }
    fn enter_node(&mut self, node: AstKind<'a>) {
        match node {
            AstKind::Function(f) => {
                if self.collect_declarations && f.r#type == FunctionType::FunctionDeclaration {
                    if let Some(names) = &mut self.static_names { names.declarations.insert(f.span.end); }
                }
                let mut kind = match (f.r#async, f.generator) {
                    (true, true) => Kind::AsyncGenerator,
                    (true, false) => Kind::Async,
                    (false, true) => Kind::Generator,
                    _ => Kind::Function,
                };
                if let Some(&(method, _)) = self.buffers.methods.get(&f.span.end) {
                    if kind == Kind::Function {
                        kind = method;
                    }
                }
                self.function(
                    f.span,
                    f.scope_id.get().unwrap(),
                    f.id.as_ref().map(|id| id.name.as_str()),
                    &f.params,
                    kind,
                );
                let id = self.current() as usize;
                self.catalog.functions[id].asynchronous = f.r#async;
                self.catalog.functions[id].generator = f.generator;
                if f.body.as_ref().is_some_and(|body| body.statements.iter().any(|statement| {
                    matches!(statement, Statement::FunctionDeclaration(f) if f.id.as_ref().is_some_and(|id| id.name == "arguments"))
                })) {
                    if !self.catalog.functions[id].parameter_expressions { self.catalog.functions[id].implicit_arguments = false; }
                }
                self.catalog.functions[id].own_strict = f.has_use_strict_directive();
            }
            AstKind::ArrowFunctionExpression(f) => {
                self.function(
                    f.span,
                    f.scope_id.get().unwrap(),
                    None,
                    &f.params,
                    Kind::Arrow,
                );
                let id = self.current() as usize;
                self.catalog.functions[id].asynchronous = f.r#async;
                self.catalog.functions[id].own_strict = f.has_use_strict_directive();
            }
            AstKind::Class(c) => {
                let id = self.catalog.classes.len() as u32;
                let start = self.catalog.private_names.len() as u32;
                for element in &c.body.body {
                    let key = match element {
                        ClassElement::MethodDefinition(m) => Some(&m.key),
                        ClassElement::PropertyDefinition(p) => Some(&p.key),
                        _ => None,
                    };
                    if let Some(PropertyKey::PrivateIdentifier(p)) = key {
                        let name = self.name(p.name.as_str());
                        if !self.catalog.private_names[start as usize..].contains(&name) {
                            self.catalog.private_names.push(name);
                        }
                    }
                }
                // A getter/setter pair declares a single private name.
                // Match native class descriptor slots in declaration order.
                // The complementary half of an accessor shares its slot.
                let end = self.catalog.private_names.len() as u32;
                let scope = c.scope_id.get().unwrap().index() as u32;
                self.catalog.classes.push(ClassRecord {
                    parent: self.classes.last().copied(),
                    scope,
                    start: c.span.start,
                    end: c.span.end,
                    derived: c.heritage.is_some(),
                    private_names: start..end,
                });
                self.classes.push(id);
                if let Some(symbol) = c.id.as_ref().and_then(|id| id.symbol_id.get()) {
                    if self.semantic.symbol_scope_id(symbol).index() as u32 != scope {
                        self.catalog
                            .class_symbols
                            .insert(symbol.index() as u32, scope);
                    } else {
                        self.catalog.bindings[symbol.index()].mutable = false;
                    }
                }
            }
            AstKind::MethodDefinition(m) => {
                let kind = match m.kind {
                    MethodDefinitionKind::Constructor => {
                        if self.catalog.classes[*self.classes.last().unwrap() as usize].derived {
                            Kind::DerivedConstructor
                        } else {
                            Kind::BaseConstructor
                        }
                    }
                    MethodDefinitionKind::Get => Kind::Getter,
                    MethodDefinitionKind::Set => Kind::Setter,
                    _ => Kind::Method,
                };
                let mut start = m.span.start as usize;
                if m.r#static && self.source[start..].starts_with("static") {
                    start += "static".len();
                    // A source-defined function excludes the class's static
                    // modifier. Preserve async/get/set/* and computed keys;
                    // the native method wrapper must parse this exact range.
                    loop {
                        while let Some(c) = self.source[start..]
                            .chars()
                            .next()
                            .filter(|c| c.is_whitespace() || *c == '\u{feff}')
                        {
                            start += c.len_utf8();
                        }
                        if self.source[start..].starts_with("/*") {
                            start += 2
                                + self.source[start + 2..]
                                    .find("*/")
                                    .expect("validated comment")
                                + 2;
                        } else if self.source[start..].starts_with("//") {
                            start += self.source[start..]
                                .find(['\r', '\n', '\u{2028}', '\u{2029}'])
                                .unwrap_or(self.source.len() - start);
                        } else {
                            break;
                        }
                    }
                }
                self.buffers.methods.insert(m.value.span.end, (kind, start as u32));
            }
            AstKind::ObjectProperty(p) if p.method || p.kind != PropertyKind::Init => {
                if let Expression::FunctionExpression(f) = &p.value {
                    let kind = match p.kind {
                        PropertyKind::Get => Kind::Getter,
                        PropertyKind::Set => Kind::Setter,
                        _ => Kind::Method,
                    };
                    self.buffers.methods.insert(f.span.end, (kind, p.span.start));
                }
            }
            AstKind::IdentifierName(id) => self.static_name(id.name.as_str()),
            AstKind::PrivateIdentifier(id) => self.static_name(id.name.as_str()),
            AstKind::BinaryExpression(e) if e.operator == oxc_syntax::operator::BinaryOperator::In => {
                if let Expression::StringLiteral(s) = &e.left { self.static_string(s); }
            }
            AstKind::WithStatement(_) => {
                let id = self.current() as usize;
                self.catalog.functions[id].with = true;
            }
            _ => {}
        }
    }
    fn leave_node(&mut self, node: AstKind<'a>) {
        match node {
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => {
                self.functions.pop();
            }
            AstKind::Class(_) => {
                self.classes.pop();
            }
            _ => {}
        }
    }
    fn visit_property_definition(&mut self, p: &PropertyDefinition<'a>) {
        self.visit_property_key(&p.key);
        if let Some(value) = &p.value {
            self.delayed += usize::from(!p.r#static);
            self.context_barriers.push(self.functions.len());
            self.synthetic_scopes.push(self.scope());
            self.visit_expression(value);
            self.synthetic_scopes.pop();
            self.context_barriers.pop();
            self.delayed -= usize::from(!p.r#static);
        }
    }
    fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
        self.context_barriers.push(self.functions.len());
        self.synthetic_scopes
            .push(block.scope_id.get().unwrap().index() as u32);
        walk::walk_static_block(self, block);
        self.synthetic_scopes.pop();
        self.context_barriers.pop();
    }
    fn visit_property_key(&mut self, key: &PropertyKey<'a>) {
        if let PropertyKey::StringLiteral(s) = key { self.static_string(s); }
        walk::walk_property_key(self, key);
    }
    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        if let Some((Some(start), statements)) = self.streamed_statements
            && start == body.span.start
        {
            debug_assert!(body.statements.is_empty());
            self.visit_directives(&body.directives);
            for statement in statements { self.visit_statement(statement); }
            return;
        }
        if let Ok(index) = self.preparsed_scopes.binary_search_by_key(&body.span.start, |s| s.span.start) {
            let packet = &self.preparsed_scopes[index];
            for (reference, _) in &packet.references { self.visit_identifier_reference(reference); }
            if packet.this { self.lexical(|f| f.needs_this = true); }
            if packet.new_target { self.lexical(|f| f.new_target = true); }
            walk::walk_function_body(self, body);
        } else {
            walk::walk_function_body(self, body);
        }
    }
    fn visit_catch_clause(&mut self, clause: &CatchClause<'a>) {
        let saved = self.catch_scopes.len();
        if DESCRIPTORS && let Some(parameter) = &clause.param
            && let BindingPattern::BindingIdentifier(id) = &parameter.pattern
        {
            self.catch_scopes.push((id.name.as_str(), clause.scope_id.get().unwrap()));
        }
        walk::walk_catch_clause(self, clause);
        self.catch_scopes.truncate(saved);
    }
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        let reference = self.semantic.get_reference(id.reference_id.get().unwrap());
        let symbol = reference.symbol_id();
        let mut binding = symbol.map(|id| id.index() as u32);
        let mut scope = symbol.map(|id| self.semantic.symbol_scope_id(id).index() as u32);
        if let Some(symbol) = symbol {
            if self
                .catalog
                .class_self(symbol, reference.scope_id(), self.semantic)
            {
                binding = None;
                scope = self
                    .catalog
                    .class_symbols
                    .get(&(symbol.index() as u32))
                    .copied();
                let nested = scope.zip(self.catalog.scopes.get(reference.scope_id().index())).is_some_and(|(class, at)| {
                    self.catalog.scopes.get(class as usize).is_some_and(|class| class.function != at.function)
                });
                if nested {
                    self.catalog.class_self_references.push(id.span.start);
                }
            }
        }
        if let Some(&(_, catch)) = self.catch_scopes.iter().rev().find(|(name, _)| *name == id.name.as_str())
            && symbol.is_none_or(|symbol| !self.semantic.scope_ancestors(self.semantic.symbol_scope_id(symbol)).any(|scope| scope == catch))
        {
            // A binding declared inside the catch (including in the function
            // containing this reference) shadows the parameter normally.
            scope = Some(catch.index() as u32);
            binding = None;
        }
        let mut implicit_arguments = false;
        if id.name == "arguments" {
            if let Some(&function) = self.functions.iter().rev().find(|&&id| {
                let f = &self.catalog.functions[id as usize];
                f.kind != Kind::Arrow && f.kind != Kind::Script
            }) {
                let f = &self.catalog.functions[function as usize];
                let explicit = symbol.is_some_and(|symbol| {
                    let declaration = self.semantic.symbol_scope_id(symbol);
                    let within = self
                        .semantic
                        .scope_ancestors(declaration)
                        .any(|id| id.index() as u32 == f.scope);
                    // Annex B can represent the root var copy as a function
                    // symbol. Where an implicit arguments binding exists,
                    // this aliases it just like a var declaration.
                    let flags = self.semantic.symbol_flags(symbol);
                    let var_alias = declaration.index() as u32 == f.scope
                        && (flags.is_function_scoped_declaration() || flags.is_function())
                        && !self.catalog.bindings[symbol.index()].parameter;
                    within && !var_alias
                });
                if f.implicit_arguments && !explicit {
                    binding = None;
                    scope = Some(f.scope);
                    implicit_arguments = true;
                }
            }
        }
        if let (Some(symbol), Some(&root)) = (symbol, self.synthetic_scopes.last()) {
            let local = self
                .semantic
                .scope_ancestors(self.semantic.symbol_scope_id(symbol))
                .any(|scope| scope.index() as u32 == root);
            if !local
                && !self
                    .catalog
                    .class_self(symbol, reference.scope_id(), self.semantic)
            {
                self.catalog.bindings[symbol.index()].native_capture = true;
            }
        }
        let current = self.current();
        // Mark delayed initializer captures now; ordinary capture flags use
        // scope owners after the whole walk, including parameter references.
        if self.delayed != 0 {
            if let Some(symbol) = symbol {
                if !self
                    .catalog
                    .class_self(symbol, reference.scope_id(), self.semantic)
                {
                    self.catalog.bindings[symbol.index()].captured = true;
                }
            }
        }
        if DESCRIPTORS {
            let name = self.name(id.name.as_str());
            if scope.is_none_or(|scope| self.catalog.scopes[scope as usize].function != current) {
                self.buffers.references.push((current, Capture::new(name, binding, scope)));
            }
        }
        if implicit_arguments {
            if let Some(scope) = scope {
                let owner = self.catalog.scopes[scope as usize].function;
                if owner != current {
                    self.catalog.functions[owner as usize].captured_arguments = true;
                }
            }
            self.lexical(|f| f.needs_arguments = true);
        }
    }
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !call.optional
            && matches!(call.callee.without_parentheses(), Expression::Identifier(id) if id.name == "eval")
        {
            let scope = self.scope() as usize;
            self.catalog.scopes[scope].dynamic = true;
            let function = self.current() as usize;
            self.catalog.functions[function].direct_eval = true;
        }
        if matches!(call.callee, Expression::Super(_)) {
            self.lexical(|f| f.super_call = true);
            // The callee is a constructor call, not a super-property access.
            // Its arguments can still contain either form, in this context or
            // in nested callables; visit them through the ordinary scope walk.
            self.visit_arguments(&call.arguments);
            return;
        }
        walk::walk_call_expression(self, call);
    }
    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.lexical(|f| f.needs_this = true);
    }
    fn visit_new_target(&mut self, _: &NewTarget) {
        self.lexical(|f| f.new_target = true);
    }
    fn visit_super(&mut self, _: &Super) {
        self.lexical(|f| f.super_property = true);
    }
}

impl FunctionCatalog {
    /// Whether references to names outside `non_global_names` may start at
    /// the global environment. `with` anywhere, or a direct eval the catalog
    /// attributes to the script itself (top-level code, class field
    /// initializers and static blocks of top-level classes), rules that out
    /// for the whole script. A direct eval inside a function can only add
    /// bindings to that function's environments, which enclose nothing but
    /// its own subtree: the translator drops the global proof for any
    /// function whose subtree holds one (jawsm `oxc_body_with_fields`), and
    /// lazy selection rejects such functions and their descendants.
    pub fn global_resolution(&self) -> bool {
        !self.functions.iter().any(|f| f.with)
            && self.functions.first().is_none_or(|root| !root.direct_eval)
    }

    /// Whether some function below the script holds a direct eval: its
    /// subtree must then keep resolving names by scope walk.
    pub fn nested_direct_eval(&self) -> bool {
        self.functions.iter().skip(1).any(|f| f.direct_eval)
    }

    /// Implicit class-declaration bindings absent from `bindings`: oxc
    /// reuses the outer symbol for the inner immutable class name.
    pub fn class_inner_names(&self) -> impl Iterator<Item = u32> + '_ {
        self.class_symbols.keys().map(|&symbol| self.bindings[symbol as usize].name)
    }

    /// Names which may resolve below the script's global environment.
    pub fn non_global_names(&self) -> impl Iterator<Item = &str> {
        self.bindings.iter().filter(|binding| binding.scope != 0)
            .map(|binding| self.name(binding.name))
            // Oxc reuses a class declaration's outer symbol for its inner
            // immutable name. That inner binding is absent from `bindings`.
            // Visit the small class-symbol table, not every reference, to
            // keep global-read and global-write proofs conservative.
            .chain(self.class_symbols.keys().filter_map(|&symbol| {
                let binding = &self.bindings[symbol as usize];
                (binding.scope == 0).then(|| self.name(binding.name))
            }))
    }

    pub fn inherit_context(&mut self, context: crate::early_errors::Context<'_>) {
        let start = self.private_names.len() as u32;
        for name in context.private_names {
            let id = if let Some(id) = self.names.iter().position(|s| s.as_str() == *name) {
                id as u32
            } else {
                let id = self.names.len() as u32;
                self.names.push((*name).into());
                id
            };
            self.private_names.push(id);
        }
        self.enclosing = EnclosingContext {
            new_target: context.new_target,
            super_property: context.super_property,
            super_call: context.super_call,
            no_arguments: context.no_arguments,
            private_names: start..self.private_names.len() as u32,
        };
    }
    pub fn parse(source: &str) -> anyhow::Result<Self> {
        Self::parse_context(source, false, Default::default())
    }
    pub fn parse_context(
        source: &str,
        module: bool,
        context: crate::early_errors::Context<'_>,
    ) -> anyhow::Result<Self> {
        let allocator = oxc_allocator::Allocator::default();
        let parsed = crate::timings::time("oxc parse", || {
            oxc_parser::Parser::new(
                &allocator,
                source,
                if module {
                    oxc_span::SourceType::mjs()
                } else {
                    oxc_span::SourceType::script()
                },
            )
            .with_options(crate::early_errors::options(context))
            .parse()
        });
        if let Some(error) = parsed.diagnostics.first() {
            anyhow::bail!(
                "{}",
                crate::early_errors::diagnostic(source, error)
            );
        }
        let semantic = crate::timings::time("oxc scopes", || {
            crate::early_errors::semantics(context).with_stats(crate::early_errors::capacity_stats(source, &allocator, parsed.semantic_identifiers)).build(&parsed.program)
        });
        if let Some(error) = semantic.diagnostics.first() {
            anyhow::bail!(
                "{}",
                crate::early_errors::diagnostic(source, error)
            );
        }
        if let Some(error) = crate::early_errors::contextual_error(
            &parsed.program,
            semantic.semantic.scoping(),
            context,
        ) {
            anyhow::bail!("JavaScript parse: {error}");
        }
        Ok(crate::timings::time("oxc function catalog", || {
            let mut catalog = Self::build(source, &parsed.program, semantic.semantic.scoping());
            catalog.inherit_context(context);
            catalog
        }))
    }
    pub fn captured(
        &self,
        symbol: oxc_syntax::symbol::SymbolId,
        _: &oxc_semantic::Scoping,
    ) -> bool {
        self.bindings[symbol.index()].captured
    }
    pub fn class_self(
        &self,
        symbol: oxc_syntax::symbol::SymbolId,
        scope: oxc_syntax::scope::ScopeId,
        _: &oxc_semantic::Scoping,
    ) -> bool {
        let Some(&class) = self.class_symbols.get(&(symbol.index() as u32)) else {
            return false;
        };
        let mut scope = Some(scope.index() as u32);
        while let Some(id) = scope {
            if id == class {
                return true;
            }
            scope = self.scopes[id as usize].parent;
        }
        false
    }
    pub fn build<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping) -> Self {
        Self::build_inner(source, program, semantic, None, false, &[], None).0
    }
    pub(crate) fn build_native_with_preparsed<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping,
        packets: &'a [oxc_ast::preparse::ScopeSummary<'a>]) -> Self {
        Self::build_inner(source, program, semantic, None, false, packets, None).0
    }
    /// First-call bytecode emission needs binding/capture flags, but neither
    /// native descriptor capture lists nor scalar/UTF-16 source coordinates.
    /// Its caller keeps the original program for native fallback/promotion.
    pub(crate) fn build_deferred_emission<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping,
        packets: &'a [oxc_ast::preparse::ScopeSummary<'a>]) -> Self {
        let mut buffers = crate::preparation_memory::Catalog::new();
        Self::build_reusing::<false>(source, program, semantic, None, false, packets, None, Self::default(), &mut buffers).0
    }
    /// Preparation also needs names from cold bodies. Borrow and deduplicate
    /// their spellings during the catalog walk; no strings escape the arena.
    pub fn build_native_with_names<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping) -> (Self, PreparationNames<'a>) {
        let (catalog, names) = Self::build_inner(source, program, semantic, Some(PreparationNames::default()), false, &[], None);
        (catalog, names.unwrap())
    }
    pub fn build_with_names<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping) -> (Self, PreparationNames<'a>) {
        let (catalog, names) = Self::build_inner(source, program, semantic, Some(PreparationNames::default()), true, &[], None);
        (catalog, names.unwrap())
    }
    pub fn build_with_preparsed<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping, packets: &'a [oxc_ast::preparse::ScopeSummary<'a>]) -> (Self, PreparationNames<'a>) {
        let (catalog, names) = Self::build_inner(source, program, semantic, Some(PreparationNames::default()), true, packets, None);
        (catalog, names.unwrap())
    }
    /// Catalog borrowed statements with byte-only source positions,
    /// using the semantic fragment's header. IDs remain local until linked.
    /// The caller resolves final UTF-16 endpoints after linking, rather than
    /// rescanning the source for every fragment.
    pub(crate) fn build_streamed<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping,
        packets: &'a [oxc_ast::preparse::ScopeSummary<'a>], body: Option<u32>, statements: &'a [Statement<'a>],
    ) -> (Self, PreparationNames<'a>) {
        let (catalog, names) = Self::build_inner(source, program, semantic, Some(PreparationNames::default()), true, packets, Some((body, oxc_ast::preparse::Statements::Slice(statements))));
        (catalog, names.unwrap())
    }
    fn build_inner<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping, static_names: Option<PreparationNames<'a>>, direct: bool, preparsed_scopes: &'a [oxc_ast::preparse::ScopeSummary<'a>], streamed_statements: Option<(Option<u32>, oxc_ast::preparse::Statements<'a>)>) -> (Self, Option<PreparationNames<'a>>) {
        let mut buffers = crate::preparation_memory::Catalog::new();
        Self::build_reusing::<true>(source, program, semantic, static_names, direct, preparsed_scopes, streamed_statements, Self::default(), &mut buffers)
    }
    pub(crate) fn build_streamed_reusing<'a>(source: &str, program: &'a Program<'a>, semantic: &Scoping,
        packets: &'a [oxc_ast::preparse::ScopeSummary<'a>], body: Option<u32>, statements: &'a [&'a Statement<'a>],
        catalog: Self, buffers: &mut crate::preparation_memory::CatalogBuffers,
    ) -> (Self, PreparationNames<'a>) {
        let (catalog, names) = Self::build_reusing::<true>(source, program, semantic, Some(PreparationNames::default()), true,
            packets, Some((body, oxc_ast::preparse::Statements::Refs(statements))), catalog, buffers);
        (catalog, names.unwrap())
    }
    fn build_reusing<'a, const DESCRIPTORS: bool>(source: &str, program: &'a Program<'a>, semantic: &Scoping, static_names: Option<PreparationNames<'a>>, direct: bool,
        preparsed_scopes: &'a [oxc_ast::preparse::ScopeSummary<'a>], streamed_statements: Option<(Option<u32>, oxc_ast::preparse::Statements<'a>)>,
        catalog: Self, buffers: &mut crate::preparation_memory::CatalogBuffers,
    ) -> (Self, Option<PreparationNames<'a>>) {
        #[cfg(test)]
        let check_legacy = std::env::var_os("FERROSCRIPT_CATALOG_CHECK_LEGACY").is_some();
        // Root bindings and unresolved spellings are distinct and disjoint.
        // Use that known lower bound instead of sizing for every repeated
        // local binding. A small floor also covers ordinary nested locals.
        let unresolved = semantic.root_unresolved_references().len();
        let root_names = semantic.get_bindings(semantic.root_scope_id()).len() + unresolved;
        let name_capacity = root_names.max((semantic.symbols_len() + unresolved).min(256));
        let mut build = Build::<DESCRIPTORS> {
            source,
            catalog,
            semantic,
            names: HashMap::with_capacity(name_capacity),
            scope_stack: Vec::new(),
            functions: Vec::new(),
            classes: Vec::new(),
            delayed: 0,
            context_barriers: Vec::new(),
            synthetic_scopes: Vec::new(),
            catch_scopes: Vec::new(),
            buffers,
            static_names,
            collect_declarations: direct,
            preparsed_scopes,
            streamed_statements,
        };
        // One cross-closure capture record at most per semantic reference.
        // Bound the cold reservation; warm workers already have the exact
        // high-water capacity. Avoid repeatedly moving the common 1 MiB table.
        if DESCRIPTORS && semantic.references_len() > 4096 {
            build.buffers.references.reserve(semantic.references_len().min(65_536));
        }
        build.catalog.names.reserve(name_capacity);
        build.catalog.scopes.reserve_exact(semantic.scopes_len());
        build.catalog.bindings.reserve_exact(semantic.symbols_len());
        let mut function_count = 1;
        for id in semantic.scope_descendants_from_root() {
            let flags = semantic.scope_flags(id);
            function_count += usize::from(flags.is_function());
            build.catalog.scopes.push(Scope {
                parent: semantic.scope_parent_id(id).map(|id| id.index() as u32),
                function: 0,
                strict: flags.is_strict_mode(),
                dynamic: flags.is_with(),
                in_with: flags.is_with(),
                bindings: 0..0,
            });
        }
        build.catalog.functions.reserve_exact(function_count);
        for symbol in semantic.symbol_ids() {
            let name = build.name(semantic.symbol_name(symbol));
            let flags = semantic.symbol_flags(symbol);
            build.catalog.bindings.push(Binding {
                name,
                scope: semantic.symbol_scope_id(symbol).index() as u32,
                declaration: semantic.symbol_span(symbol).start,
                captured: false,
                native_capture: false,
                dynamic: false,
                mutable: !flags.is_const_variable()
                    && !flags.contains(oxc_syntax::symbol::SymbolFlags::FunctionExpression)
                    && !flags.is_import(),
                parameter: false,
                storage: Storage::Register,
            });
        }
        build.catalog.functions.push(Record {
            start: Position::default(),
            end: Position {
                byte: source.len() as u32,
                ..Default::default()
            },
            parent: None,
            scope: 0,
            class: None,
            name: None,
            kind: Kind::Script,
            parameters: 0,
            length: 0,
            strict: semantic.root_scope_flags().is_strict_mode(),
            own_strict: program.has_use_strict_directive(),
            simple_parameters: true,
            parameter_expressions: false,
            mapped_arguments: false,
            asynchronous: false,
            generator: false,
            method: false,
            implicit_arguments: false,
            needs_arguments: false,
            captured_arguments: false,
            needs_this: false,
            new_target: false,
            super_property: false,
            super_call: false,
            direct_eval: false,
            with: false,
            captures: 0..0,
        });
        build.functions.push(0);
        build.visit_program(program);
        // Prefix-summed binding slices. No map or copied names per scope.
        for b in &build.catalog.bindings {
            build.catalog.scopes[b.scope as usize].bindings.end += 1;
        }
        let mut cursor = 0;
        for s in &mut build.catalog.scopes {
            let count = s.bindings.end;
            s.bindings = cursor..cursor + count;
            cursor += count;
        }
        build.catalog.scope_bindings.resize(cursor as usize, 0);
        build.buffers.cursors.extend(build.catalog.scopes.iter().map(|s| s.bindings.start));
        for (id, b) in build.catalog.bindings.iter().enumerate() {
            let cursor = &mut build.buffers.cursors[b.scope as usize];
            build.catalog.scope_bindings[*cursor as usize] = id as u32;
            *cursor += 1;
        }
        // Scope ownership and inherited `with` are dense lookup tables. The
        // reference pass is O(references), independent of lexical nesting.
        for id in 0..build.catalog.scopes.len() {
            if let Some(parent) = build.catalog.scopes[id].parent {
                build.catalog.scopes[id].in_with |= build.catalog.scopes[parent as usize].in_with;
            }
        }
        for symbol in semantic.symbol_ids() {
            let owner = build.catalog.scopes[semantic.symbol_scope_id(symbol).index()].function;
            let mut captured = false;
            let mut dynamic = false;
            for reference in semantic.get_resolved_references(symbol) {
                let scope = &build.catalog.scopes[reference.scope_id().index()];
                dynamic |= scope.in_with;
                captured |= scope.function != owner
                    && !build
                        .catalog
                        .class_self(symbol, reference.scope_id(), semantic);
            }
            #[cfg(test)]
            if check_legacy {
                let legacy = semantic.get_resolved_references(symbol).any(|reference| {
                    let mut crossed = false;
                    for id in semantic
                        .scope_ancestors(reference.scope_id())
                        .take_while(|&id| id != semantic.symbol_scope_id(symbol))
                    {
                        if build.catalog.class_symbols.get(&(symbol.index() as u32))
                            == Some(&(id.index() as u32))
                        {
                            return false;
                        }
                        crossed |= semantic.scope_flags(id).is_function();
                    }
                    crossed
                });
                assert_eq!(
                    captured,
                    legacy,
                    "capture migration for {}",
                    semantic.symbol_name(symbol)
                );
            }
            build.catalog.bindings[symbol.index()].captured |= captured;
            build.catalog.bindings[symbol.index()].dynamic = dynamic;
        }
        // Eval/with can observe outer bindings. Propagate once in reverse
        // scope order rather than walking all ancestor chains repeatedly.
        for scope in &mut build.catalog.scopes {
            scope.dynamic |= build.catalog.functions[scope.function as usize].direct_eval;
        }
        for id in (0..build.catalog.scopes.len()).rev() {
            if build.catalog.scopes[id].dynamic {
                if let Some(parent) = build.catalog.scopes[id].parent {
                    build.catalog.scopes[parent as usize].dynamic = true;
                }
            }
        }
        for f in &mut build.catalog.functions {
            f.mapped_arguments = f.implicit_arguments && !f.strict && f.simple_parameters;
        }
        if DESCRIPTORS {
            let native_script_strict = build.catalog.functions[0].strict;
            for binding in &mut build.catalog.bindings {
                let scope = &build.catalog.scopes[binding.scope as usize];
                let f = &build.catalog.functions[scope.function as usize];
                // The native layout policy treats inherited strictness separately
                // from a body's own directive and conservatively reserves mapped
                // parameter cells even for class/inherited-strict functions. Keep
                // that layout policy; mapped_arguments remains the semantic fact.
                if binding.captured
                    || binding.native_capture
                    || binding.dynamic
                    || scope.dynamic
                    || binding.scope == 0
                    || (binding.parameter
                        && f.implicit_arguments
                        && !native_script_strict
                        && !f.own_strict
                        && f.simple_parameters)
                {
                    binding.storage = Storage::Scope;
                }
            }
            // A capture belongs to every intervening closure up to its declaration.
            // Sort/dedup once, not a hash allocation for each function.
            build.buffers.references.sort_unstable();
            build.buffers.references.dedup();
            let buffers = &mut *build.buffers;
            buffers.captures.reserve(buffers.references.len());
            for (function, capture) in buffers.references.drain(..) {
                let owner = capture
                    .scope()
                    .map(|id| build.catalog.scopes[id as usize].function);
                let mut current = Some(function);
                while let Some(id) = current {
                    if Some(id) == owner {
                        break;
                    }
                    buffers.captures.push((id, capture));
                    current = build.catalog.functions[id as usize].parent;
                }
            }
            buffers.captures.sort_unstable();
            buffers.captures.dedup();
            build.catalog.captures.reserve_exact(buffers.captures.len());
            for (id, capture) in buffers.captures.drain(..) {
                build.catalog.captures.push(capture);
                build.catalog.functions[id as usize].captures.end += 1;
            }
            let mut cursor = 0;
            for f in &mut build.catalog.functions {
                let count = f.captures.end;
                f.captures = cursor..cursor + count;
                cursor += count;
            }
            if direct && (streamed_statements.is_some() || source.is_ascii()) {
                // Direct recipes never need scalar line/column coordinates.
                // ASCII byte offsets are code-unit offsets. Streamed fragments
                // defer UTF-16 conversion until their final catalog is linked.
                for f in &mut build.catalog.functions {
                    f.start.utf16 = f.start.byte;
                    f.end.utf16 = f.end.byte;
                }
            } else {
                positions(source, &mut build.catalog.functions, &mut build.buffers.positions);
            }
        }
        if let Some(names) = &mut build.static_names {
            // Property keys can overlap binding/reference names. Check each
            // distinct key once, rather than rehashing every identifier use.
            names.values.retain(|name| !build.names.contains_key(*name));
        }
        (build.catalog, build.static_names)
    }
}

// Scan source once for all requested offsets. No UTF-16 source copy, and no
// per-function prefix scans (quadratic on minified bundles).
fn positions(source: &str, functions: &mut [Record], requests: &mut Vec<(u32, u32, bool)>) {
    requests.reserve(functions.len() * 2);
    for (id, f) in functions.iter().enumerate() {
        // Catalog indices are u32 throughout. Keeping the sort records at
        // that width shrinks their allocation and copied bytes on 64-bit hosts.
        requests.push((f.start.byte, id as u32, false));
        requests.push((f.end.byte, id as u32, true));
    }
    requests.sort_unstable();
    let (mut byte, mut utf16, mut line, mut column, mut cr) = (0usize, 0u32, 1u32, 1u32, false);
    for (offset, id, end) in requests.drain(..) {
        let text = &source[byte..offset as usize];
        // Most shipped scripts use ASCII and LF. Count those contiguous bytes
        // in bulk; CRLF and Unicode keep the character-based general path.
        if text.is_ascii() && !text.as_bytes().contains(&b'\r') {
            let bytes = text.as_bytes();
            utf16 += bytes.len() as u32;
            if let Some(last) = bytes.iter().rposition(|&ch| ch == b'\n') {
                line += bytes.iter().filter(|&&ch| ch == b'\n').count() as u32
                    - u32::from(cr && bytes.first() == Some(&b'\n'));
                column = (bytes.len() - last) as u32;
            } else {
                column += bytes.len() as u32;
            }
            if !bytes.is_empty() { cr = false; }
        } else {
            for ch in source[byte..offset as usize].chars() {
                utf16 += ch.len_utf16() as u32;
                match ch {
                    '\n' if cr => {}
                    '\r' | '\n' | '\u{2028}' | '\u{2029}' => {
                        line += 1;
                        column = 1;
                    }
                    _ => column += 1,
                }
                cr = ch == '\r';
            }
        }
        byte = offset as usize;
        let position = Position {
            byte: offset,
            utf16,
            line,
            column,
        };
        if end {
            functions[id as usize].end = position;
        } else {
            functions[id as usize].start = position;
        }
    }
}
