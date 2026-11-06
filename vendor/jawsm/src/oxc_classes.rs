//! Transitional class setup seam. Oxc owns class shape and heritage facts;
//! existing selected child stubs keep source descriptors and the lazy ABI.
//! Immediate children remain stubs; existing outlining can still emit native
//! grandchildren. Facts die after outlining one owner.
use crate::{
    lazy::{BodyKey, LazyKind},
    VarType, WasmTranslator,
};
use boa_ast::{
    function::{ClassElement, ClassExpression},
    Expression,
};
use oxc_ast::ast as o;
use oxc_ast_visit::{walk, Visit};
use std::collections::HashMap;
use tarnik_ast::{InstructionsList, WasmType as T, WatInstruction as W};

pub(crate) enum InferredKey {
    Static(i32),
    Computed(i32),
    Local(tarnik_ast::Name),
}
pub(crate) enum Heritage {
    Identifier(String),
    Null,
    Expression,
}
pub(crate) struct Method {
    key: Vec<u16>,
    computed: bool,
    is_static: bool,
    kind: u8,
    private: Option<i32>,
}
pub(crate) struct Class {
    heritage: Option<Heritage>,
    name: Option<Box<str>>,
    constructor: bool,
    methods: Vec<Method>,
    private: Vec<(Vec<u16>, i32, i32)>,
    instance_slots: i32,
}
impl Class {
    pub(crate) fn private_layout(&self, translator: &mut WasmTranslator) -> Vec<(boa_interner::Sym, i32, i32, i32)> {
        self.private.iter().enumerate().map(|(slot, (key, kind, storage))| {
            (translator.interner.get_or_intern(key.as_slice()), slot as i32, *kind, *storage)
        }).collect()
    }
}
pub(crate) type Classes = HashMap<(u32, u32), Class>;
pub(crate) type Functions<'a> = HashMap<(u32, u32), &'a o::Function<'a>>;
type Arrows<'a> = HashMap<(u32, u32), &'a o::ArrowFunctionExpression<'a>>;

fn static_key(key: &o::PropertyKey<'_>) -> bool {
    match key {
        o::PropertyKey::StaticIdentifier(_) | o::PropertyKey::StringLiteral(_) => true,
        // Match the exact integer spelling used by the ordinary oxc emitter.
        // Rust's floating formatting and raw BigInt text are not JS key conversion.
        o::PropertyKey::NumericLiteral(n) => {
            n.value >= 0.0 && n.value <= 9_007_199_254_740_991.0 && n.value.fract() == 0.0
        }
        _ => false,
    }
}

fn shape(class: &o::Class<'_>) -> bool {
    class.heritage.as_ref().is_none_or(|h| {
        matches!(
            h.expression.get_inner_expression(),
            o::Expression::Identifier(_) | o::Expression::NullLiteral(_)
        )
    }) && class.body.body.iter().all(|element| match element {
        o::ClassElement::MethodDefinition(m) => !m.computed && static_key(&m.key),
        _ => false,
    })
}

pub(crate) fn plan(class: &o::Class<'_>) -> Option<Class> {
    if !shape(class) { return None; }
    build_plan(class)
}
fn native_shape(class: &o::Class<'_>) -> bool {
    class.heritage.as_ref().is_none_or(|h| crate::oxc::expression(&h.expression))
        && class.body.body.iter().all(|element| match element {
            o::ClassElement::MethodDefinition(m) => {
                if m.computed { m.key.as_expression().is_some_and(crate::oxc::expression) }
                else { static_key(&m.key) || matches!(m.key, o::PropertyKey::PrivateIdentifier(_)) }
            }
            o::ClassElement::PropertyDefinition(f) => {
                if f.computed { f.key.as_expression().is_some_and(crate::oxc::expression) }
                else { static_key(&f.key) || matches!(f.key, o::PropertyKey::PrivateIdentifier(_)) }
            }
            o::ClassElement::StaticBlock(_) => true,
            _ => false,
        })
}

pub(crate) fn native_plan(class: &o::Class<'_>) -> Option<Class> {
    if !native_shape(class) { return None; }
    build_plan(class)
}
fn build_plan(class: &o::Class<'_>) -> Option<Class> {
    let heritage = match class
        .heritage
        .as_ref()
        .map(|h| h.expression.get_inner_expression())
    {
        None => None,
        Some(o::Expression::Identifier(id)) => Some(Heritage::Identifier(id.name.to_string())),
        Some(o::Expression::NullLiteral(_)) => Some(Heritage::Null),
        Some(_) => Some(Heritage::Expression),
    };
    let mut methods = Vec::new();
    let mut private = Vec::new();
    let mut private_slots = HashMap::new();
    let mut instance_slots = 0;
    let mut static_slots = 0;
    // One descriptor per private name; an accessor pair shares its descriptor.
    for element in &class.body.body {
        let (key, kind, is_static) = match element {
            o::ClassElement::MethodDefinition(m) => (
                &m.key,
                if matches!(
                    m.kind,
                    o::MethodDefinitionKind::Get | o::MethodDefinitionKind::Set
                ) {
                    if m.r#static {
                        crate::PRIVATE_STATIC_ACCESSOR
                    } else {
                        crate::PRIVATE_INSTANCE_ACCESSOR
                    }
                } else if m.r#static {
                    crate::PRIVATE_STATIC_METHOD
                } else {
                    crate::PRIVATE_INSTANCE_METHOD
                },
                m.r#static,
            ),
            o::ClassElement::PropertyDefinition(f) => (
                &f.key,
                if f.r#static {
                    crate::PRIVATE_STATIC_FIELD
                } else {
                    crate::PRIVATE_INSTANCE_FIELD
                },
                f.r#static,
            ),
            o::ClassElement::StaticBlock(_) => continue,
            _ => return None,
        };
        if let o::PropertyKey::PrivateIdentifier(id) = key {
            if !private_slots.contains_key(id.name.as_str()) {
                let storage = if is_static {
                    &mut static_slots
                } else {
                    &mut instance_slots
                };
                private_slots.insert(id.name.as_str(), private.len() as i32);
                private.push((id.name.encode_utf16().collect(), kind, *storage));
                *storage += 1;
            }
        }
    }
    let mut constructor = false;
    for element in &class.body.body {
        let o::ClassElement::MethodDefinition(m) = element else {
            continue;
        };
        if m.kind == o::MethodDefinitionKind::Constructor {
            constructor = true;
            continue;
        }
        let private_name = match &m.key {
            o::PropertyKey::PrivateIdentifier(id) => Some(id.name.as_str()),
            _ => None,
        };
        let private_slot = private_name.map(|name| private_slots[name]);
        let key = if m.computed || private_name.is_some() {
            Vec::new()
        } else {
            m.key.static_name()?.as_js_str().encode_utf16().collect()
        };
        let kind = match m.kind {
            o::MethodDefinitionKind::Get => 1,
            o::MethodDefinitionKind::Set => 2,
            _ if m.value.generator && m.value.r#async => 5,
            _ if m.value.generator => 3,
            _ if m.value.r#async => 4,
            _ => 0,
        };
        methods.push(Method {
            key,
            computed: m.computed,
            private: private_slot,
            is_static: m.r#static,
            kind,
        });
    }
    Some(Class {
        heritage,
        name: class.id.as_ref().map(|id| Box::from(id.name.as_str())),
        constructor,
        methods,
        private,
        instance_slots,
    })
}

#[derive(Default)]
pub(crate) struct Islands<'a> {
    pub classes: Classes,
    pub variables: Vec<&'a o::VariableDeclaration<'a>>,
    pub functions: Functions<'a>,
    pub arrows: Arrows<'a>,
    pub assignments: Vec<&'a o::AssignmentExpression<'a>>,
    pub objects: Vec<&'a o::ObjectExpression<'a>>,
    pub templates: Vec<&'a o::TaggedTemplateExpression<'a>>,
}

pub(crate) fn collect<'a>(
    program: &o::Program<'a>,
    prefix: u32,
    requests: &[(u8, u32)],
    eager_arrows: bool,
) -> Islands<'a> {
    struct Collect<'a, 'r> {
        requests: &'r [(u8, u32)],
        for_in: u32,
        root: bool,
        eager_arrows: bool,
        prefix: u32,
        classes: Classes,
        variables: Vec<&'a o::VariableDeclaration<'a>>,
        functions: Functions<'a>,
        arrows: Arrows<'a>,
        assignments: Vec<&'a o::AssignmentExpression<'a>>,
        objects: Vec<&'a o::ObjectExpression<'a>>,
        templates: Vec<&'a o::TaggedTemplateExpression<'a>>,
    }
    impl<'a> Collect<'a, '_> {
        fn initializer(&mut self, e: &o::Expression<'a>) {
            match e.get_inner_expression() {
                o::Expression::ClassExpression(c) => self.visit_class(c),
                o::Expression::FunctionExpression(f) => {
                    self.visit_function(f, oxc_syntax::scope::ScopeFlags::empty())
                }
                o::Expression::ObjectExpression(object) => {
                    for property in &object.properties {
                        match property {
                            o::ObjectPropertyKind::ObjectProperty(p) => self.initializer(&p.value),
                            o::ObjectPropertyKind::SpreadProperty(p) => self.initializer(&p.argument),
                        }
                    }
                }
                _ => {}
            }
        }
    }
    impl<'a> Visit<'a> for Collect<'a, '_> {
        fn visit_statement(&mut self, statement: &o::Statement<'a>) {
            if matches!(statement, o::Statement::ForInStatement(_)) {
                let ordinal = self.for_in;
                self.for_in += 1;
                if self.requests.contains(&(11, ordinal)) {
                    return;
                }
            }
            walk::walk_statement(self, statement);
        }
        fn visit_function(&mut self, f: &o::Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
            if self.root {
                self.root = false;
                walk::walk_function(self, f, flags);
            } else if let (Some(start), Some(end)) = (
                f.span.start.checked_sub(self.prefix),
                f.span.end.checked_sub(self.prefix),
            ) {
                self.functions.insert((start, end), self.alloc(f));
            }
        }
        fn visit_arrow_function_expression(&mut self, f: &o::ArrowFunctionExpression<'a>) {
            if self.root {
                self.root = false;
                walk::walk_arrow_function_expression(self, f);
            } else if f.r#async || self.eager_arrows {
                if let (Some(start), Some(end)) = (
                    f.span.start.checked_sub(self.prefix),
                    f.span.end.checked_sub(self.prefix),
                ) {
                    self.arrows.insert((start, end), self.alloc(f));
                }
            }
        }
        fn visit_expression(&mut self, e: &o::Expression<'a>) {
            if let o::Expression::TaggedTemplateExpression(t) = e {
                self.templates.push(self.alloc(t));
            }
            if let o::Expression::AssignmentExpression(a) = e {
                if matches!(a.right.get_inner_expression(), o::Expression::ClassExpression(c) if c.id.is_none())
                {
                    self.assignments.push(self.alloc(a));
                    self.visit_expression(&a.right);
                    return;
                }
            }
            if let o::Expression::ObjectExpression(object) = e {
                if object.properties.iter().any(|p| matches!(p, o::ObjectPropertyKind::ObjectProperty(p) if p.method || p.kind != o::PropertyKind::Init || matches!(p.value.get_inner_expression(), o::Expression::ClassExpression(c) if c.id.is_none()))) {
                    self.objects.push(self.alloc(object));
                    for p in &object.properties {
                        if let o::ObjectPropertyKind::ObjectProperty(p) = p {
                            self.initializer(&p.value);
                        }
                    }
                    return;
                }
            }
            walk::walk_expression(self, e);
        }
        fn visit_variable_declaration(&mut self, v: &o::VariableDeclaration<'a>) {
            if v.declarations.iter().all(|d| matches!(d.id, o::BindingPattern::BindingIdentifier(_)))
                && v.declarations.iter().any(|d| matches!(d.init.as_ref().map(|e| e.get_inner_expression()), Some(o::Expression::ClassExpression(c)) if c.id.is_none()))
            {
                self.variables.push(self.alloc(v));
                for d in &v.declarations {
                    if let Some(init) = &d.init { self.visit_expression(init); }
                }
            } else {
                walk::walk_variable_declaration(self, v);
            }
        }
        fn visit_class(&mut self, c: &o::Class<'a>) {
            // The derived constructor wrapper is context, not a source class.
            if c.span.start < self.prefix {
                walk::walk_class(self, c);
                return;
            }
            if let Some(plan) = plan(c) {
                self.classes
                    .insert((c.span.start - self.prefix, c.span.end - self.prefix), plan);
            }
        }
    }
    let mut collect = Collect {
        requests,
        for_in: 0,
        root: true,
        eager_arrows,
        prefix,
        classes: Classes::new(),
        variables: Vec::new(),
        functions: Functions::new(),
        arrows: Arrows::new(),
        assignments: Vec::new(),
        objects: Vec::new(),
        templates: Vec::new(),
    };
    collect.visit_program(program);
    Islands {
        classes: collect.classes,
        variables: collect.variables,
        functions: collect.functions,
        arrows: collect.arrows,
        assignments: collect.assignments,
        objects: collect.objects,
        templates: collect.templates,
    }
}

fn class_expression(e: &Expression) -> Option<&ClassExpression> {
    match e {
        Expression::ClassExpression(c) => Some(c),
        Expression::Parenthesized(p) => class_expression(p.expression()),
        _ => None,
    }
}

// Borrow compatibility headers without cloning bodies or class elements.
#[derive(Clone, Copy)]
enum ClassHeader<'a> {
    Expression(&'a ClassExpression),
    Declaration(&'a boa_ast::function::ClassDeclaration),
}
impl<'a> ClassHeader<'a> {
    fn name(self) -> Option<crate::Identifier> {
        match self {
            Self::Expression(c) => c.name(),
            Self::Declaration(c) => Some(c.name()),
        }
    }
    fn source_span(self) -> Option<boa_ast::Span> {
        match self {
            Self::Expression(c) => c.source_span(),
            Self::Declaration(c) => c.source_span(),
        }
    }
    fn constructor(self) -> Option<&'a boa_ast::function::FunctionExpression> {
        match self {
            Self::Expression(c) => c.constructor(),
            Self::Declaration(c) => c.constructor(),
        }
    }
    fn elements(self) -> &'a [ClassElement] {
        match self {
            Self::Expression(c) => c.elements(),
            Self::Declaration(c) => c.elements(),
        }
    }
}

impl WasmTranslator {
    fn oxc_class_plan<'a>(
        &mut self,
        c: &ClassExpression,
        classes: &'a Classes,
        base: u32,
    ) -> Option<&'a Class> {
        self.oxc_class_header_plan(ClassHeader::Expression(c), classes, base)
    }

    fn oxc_class_header_plan<'a>(
        &mut self,
        c: ClassHeader<'_>,
        classes: &'a Classes,
        base: u32,
    ) -> Option<&'a Class> {
        let span = c.source_span()?;
        let (start, end) = self.function_sources.as_mut()?.byte_range(span);
        let plan = classes.get(&(start.checked_sub(base)?, end.checked_sub(base)?))?;
        if c.name().is_some() != plan.name.is_some()
            || !c.name().zip(plan.name.as_ref()).is_none_or(|(name, text)| {
                self.interner.resolve_expect(name.sym()).utf16().iter().copied().eq(text.encode_utf16())
            })
            || plan.constructor != c.constructor().is_some()
            || plan.methods.len() != c.elements().len()
        {
            return None;
        }
        // The compatibility tree supplies only selected stub headers. Reject
        // before mutation if any child could enter the legacy body compiler.
        let eligible = |body: &boa_ast::function::FunctionBody| {
            body.source_span()
                .and_then(|span| {
                    self.lazy_candidates.get(&BodyKey {
                        script: self.lazy_script,
                        span,
                    })
                })
                .is_some_and(|candidate| candidate.tier0 && !candidate.initializers)
                && !self
                    .function_hints
                    .contains_key(&(std::ptr::from_ref(body) as usize))
        };
        if c.constructor().is_some_and(|c| !eligible(c.body())) {
            return None;
        }
        for element in c.elements() {
            let ClassElement::MethodDefinition(m) = element else {
                return None;
            };
            if !eligible(m.body()) {
                return None;
            }
        }
        if self.with_depth > 0
            || self.in_field_initializer
            || self.in_static_initialization
            || self.module_code
            || self.module_wrapper
            || self.pending_derived_arrow_context
            || self.pending_derived_constructor
            || self.pending_derived_super_cell
            || self.source_override.is_some()
        {
            return None;
        }
        Some(plan)
    }

    fn oxc_creation_plan<'a>(
        &mut self,
        e: &'a Expression,
        functions: &Functions<'_>,
        base: u32,
    ) -> Option<(
        Option<crate::Identifier>,
        &'a boa_ast::function::FormalParameterList,
        &'a boa_ast::function::FunctionBody,
        u8,
    )> {
        let (name, params, body, suspension) = match e {
            Expression::Parenthesized(p) => {
                return self.oxc_creation_plan(p.expression(), functions, base)
            }
            Expression::FunctionExpression(f) => (f.name(), f.parameters(), f.body(), 0),
            Expression::GeneratorExpression(f) => (f.name(), f.parameters(), f.body(), 1),
            Expression::AsyncFunctionExpression(f) => (f.name(), f.parameters(), f.body(), 2),
            Expression::AsyncGeneratorExpression(f) => (f.name(), f.parameters(), f.body(), 3),
            _ => return None,
        };
        let span = body.source_span()?;
        let (start, end) = self.function_sources.as_mut()?.byte_range(span);
        let key = (start.checked_sub(base)?, end.checked_sub(base)?);
        let f = functions.get(&key)?;
        if suspension != u8::from(f.generator) | (u8::from(f.r#async) << 1)
            || name.is_some() != f.id.is_some()
            || !name.as_ref().zip(f.id.as_ref()).is_none_or(|(b, o)| {
                self.interner
                    .resolve_expect(b.sym())
                    .utf16()
                    .iter()
                    .copied()
                    .eq(o.name.as_str().encode_utf16())
            })
            || !(self.oxc_selected_child(body)
                || (self.oxc_creation_context() && crate::oxc::leaf_function(f)))
        {
            return None;
        }
        Some((name, params, body, suspension))
    }

    pub(crate) fn oxc_selected_child(&self, body: &boa_ast::function::FunctionBody) -> bool {
        body.source_span()
            .and_then(|span| {
                self.lazy_candidates.get(&BodyKey {
                    script: self.lazy_script,
                    span,
                })
            })
            .is_some_and(|candidate| candidate.tier0 && !candidate.initializers)
            && !self
                .function_hints
                .contains_key(&(std::ptr::from_ref(body) as usize))
            && self.oxc_creation_context()
    }

    fn oxc_creation_context(&self) -> bool {
        self.with_depth == 0
            && !self.in_field_initializer
            && !self.in_static_initialization
            && !self.module_code
            && !self.module_wrapper
            && !self.pending_derived_arrow_context
            && !self.pending_derived_constructor
            && !self.pending_derived_super_cell
            && self.source_override.is_none()
    }

    pub(crate) fn oxc_creation_expression(
        &mut self,
        e: &Expression,
        functions: &Functions<'_>,
        base: u32,
    ) -> Option<InstructionsList> {
        let (name, params, body, suspension) = self.oxc_creation_plan(e, functions, base)?;
        if !self.oxc_selected_child(body) {
            let span = body.source_span().expect("prechecked source");
            let sources = self.function_sources.as_mut().unwrap();
            let (start, end) = sources.byte_range(span);
            let f = functions[&(start - base, end - base)];
            let arity = f
                .params
                .items
                .iter()
                .take_while(|p| p.initializer.is_none())
                .count() as i32;
            let site = sources.placeholder(&mut self.source_table, span, arity);
            return Some(self.oxc_leaf_creation(f, site));
        }
        let mut code = self
            .translate_lazy_stub(name, params, body)
            .expect("prechecked creation stub");
        match suspension {
            1 => code.push(W::call("$fs_generator_function")),
            2 => code.push(W::call("$fs_async_function")),
            3 => code.push(W::call("$fs_async_generator_function")),
            _ => {}
        }
        Some(self.translate_named_function_expression(name, code))
    }

    /// Declaration islands use the oxc declaration's name and suspension kind.
    /// The compatibility tree supplies only the selected child's stub header.
    pub(crate) fn oxc_function_declaration(
        &mut self,
        declaration: &boa_ast::Declaration,
        functions: &Functions<'_>,
        base: u32,
    ) -> Option<InstructionsList> {
        use boa_ast::Declaration as D;
        let (name, params, body, suspension) = match declaration {
            D::GeneratorDeclaration(f) => (f.name(), f.parameters(), f.body(), 1),
            D::AsyncFunctionDeclaration(f) => (f.name(), f.parameters(), f.body(), 2),
            D::AsyncGeneratorDeclaration(f) => (f.name(), f.parameters(), f.body(), 3),
            _ => return None,
        };
        let (start, end) = self
            .function_sources
            .as_mut()?
            .byte_range(body.source_span()?);
        let syntax = functions.get(&(start.checked_sub(base)?, end.checked_sub(base)?))?;
        let id = syntax.id.as_ref()?;
        if suspension != u8::from(syntax.generator) | (u8::from(syntax.r#async) << 1)
            || !self.interner.resolve_expect(name.sym()).utf16().iter().copied()
                .eq(id.name.as_str().encode_utf16())
            || !self.oxc_selected_child(body)
        {
            return None;
        }
        let name = crate::Identifier::from(self.interner.get_or_intern(id.name.as_str()));
        let mut creation = self
            .translate_lazy_stub(Some(name), params, body)
            .expect("prechecked declaration stub");
        creation.push(W::call(match suspension {
            1 => "$fs_generator_function",
            2 => "$fs_async_function",
            _ => "$fs_async_generator_function",
        }));
        let creation = self.with_declared_function_name(creation, &name);
        let offset = self.add_identifier(&name);
        let mut code = vec![W::local_get("$scope"), self.module.data_address(offset)];
        code.extend(creation);
        code.extend([
            W::i32_const(VarType::Function.to_i32()),
            W::call("$declare_variable"),
            W::ref_null_any(),
        ]);
        Some(code)
    }

    pub(crate) fn oxc_async_arrow_island(
        &mut self,
        expression: &Expression,
        facts: &Islands<'_>,
        base: u32,
    ) -> Option<InstructionsList> {
        let Expression::AsyncArrowFunction(arrow) = expression else {
            return None;
        };
        let (start, end) = self
            .function_sources
            .as_mut()?
            .byte_range(arrow.body().source_span()?);
        let syntax = facts.arrows.get(&(start.checked_sub(base)?, end.checked_sub(base)?))?;
        if !syntax.r#async || !self.oxc_selected_child(arrow.body()) {
            return None;
        }
        // new.target and direct eval need a shared lexical constructor cell.
        // Reject those before mutation; ordinary lexical this/arguments only
        // borrow the same receiver and parent Scope as the interpreted owner.
        struct Context(bool);
        impl<'a> Visit<'a> for Context {
            fn visit_function(&mut self, _: &o::Function<'a>, _: oxc_syntax::scope::ScopeFlags) {}
            fn visit_expression(&mut self, expression: &o::Expression<'a>) {
                if matches!(expression, o::Expression::NewTarget(_)) {
                    self.0 = true;
                }
                walk::walk_expression(self, expression);
            }
            fn visit_call_expression(&mut self, call: &o::CallExpression<'a>) {
                self.0 |= matches!(call.callee.get_inner_expression(), o::Expression::Identifier(id) if id.name == "eval");
                walk::walk_call_expression(self, call);
            }
        }
        let mut context = Context(false);
        context.visit_arrow_function_expression(syntax);
        if context.0 {
            return None;
        }
        let mut code = self
            .translate_lazy_stub(None, arrow.parameters(), arrow.body())
            .expect("prechecked async arrow stub");
        code.extend([
            W::call("$fs_async_function"),
            W::global_get("$current_home_object"),
            W::call("$fs_set_function_home_object"),
            self.lexical_arrow_captured_this(),
            W::call("$bind_this"),
        ]);
        Some(code)
    }

    fn oxc_class_matches(
        &mut self,
        c: &ClassExpression,
        syntax: &o::Expression<'_>,
        base: u32,
        prefix: u32,
    ) -> bool {
        let o::Expression::ClassExpression(syntax) = syntax.get_inner_expression() else {
            return false;
        };
        let Some(span) = c.source_span() else {
            return false;
        };
        let Some(sources) = self.function_sources.as_mut() else {
            return false;
        };
        let (start, end) = sources.byte_range(span);
        start.checked_sub(base) == syntax.span.start.checked_sub(prefix)
            && end.checked_sub(base) == syntax.span.end.checked_sub(prefix)
    }

    pub(crate) fn oxc_class_expression(
        &mut self,
        e: &Expression,
        classes: &Classes,
        base: u32,
        inferred: Option<&str>,
    ) -> Option<InstructionsList> {
        let c = class_expression(e)?;
        let plan = self.oxc_class_plan(c, classes, base)?;
        Some(self.emit_oxc_class(c, plan, inferred))
    }

    pub(crate) fn oxc_class_declaration(
        &mut self,
        declaration: &boa_ast::Declaration,
        classes: &Classes,
        base: u32,
    ) -> Option<InstructionsList> {
        let boa_ast::Declaration::ClassDeclaration(c) = declaration else { return None; };
        let header = ClassHeader::Declaration(c);
        let plan = self.oxc_class_header_plan(header, classes, base)?;
        Some(self.emit_oxc_class_header(header, plan, None))
    }

    pub(crate) fn oxc_template_island(
        &mut self,
        e: &Expression,
        facts: &Islands<'_>,
        base: u32,
        prefix: u32,
        ordinal: u32,
    ) -> Option<InstructionsList> {
        let Expression::TaggedTemplate(template) = e else {
            return None;
        };
        let syntax = *facts.templates.get(ordinal as usize)?;
        if syntax.quasi.quasis.len() != template.raws().len()
            || syntax.quasi.quasis.len() > i32::MAX as usize
        {
            return None;
        }
        let position = template.position()?;
        let (start, _) = self
            .function_sources
            .as_mut()?
            .byte_range(boa_ast::Span::new(position, position));
        if start.checked_sub(base)? != syntax.quasi.span.start.checked_sub(prefix)? {
            return None;
        }
        let (site, mut code) = self.emit_template_object(
            template.identifier(),
            Some(position),
            syntax.quasi.quasis.len(),
            |translator, index| {
                let quasi = &syntax.quasi.quasis[index];
                let raw = translator.oxc_units(quasi.value.raw.encode_utf16());
                let cooked = quasi.value.cooked.map_or_else(
                    || vec![W::ref_null_any()],
                    |cooked| translator.oxc_units(cooked.encode_utf16()),
                );
                (raw, cooked)
            },
        );
        code.push(W::global_get(site));
        Some(code)
    }

    pub(crate) fn oxc_object_island(
        &mut self,
        e: &Expression,
        facts: &Islands<'_>,
        base: u32,
        prefix: u32,
        ordinal: u32,
    ) -> Option<InstructionsList> {
        let Expression::ObjectLiteral(object) = e else {
            return None;
        };
        let syntax = *facts.objects.get(ordinal as usize)?;
        if self.check_oxc_object(object, syntax, facts, base, prefix).is_none() {
            return None;
        }
        Some(self.emit_oxc_object(object, syntax, facts, base))
    }

    // Validate the complete object tree before any emitter mutates the module.
    // Nested objects share their owner's facts rather than owning island ordinals.
    fn check_oxc_object(
        &mut self,
        object: &boa_ast::expression::literal::ObjectLiteral,
        syntax: &o::ObjectExpression<'_>,
        facts: &Islands<'_>,
        base: u32,
        prefix: u32,
    ) -> Option<()> {
        use boa_ast::expression::literal::PropertyDefinition as P;
        if syntax.properties.len() != object.properties().len() || !self.oxc_creation_context() {
            return None;
        }
        for (property, syntax) in object.properties().iter().zip(&syntax.properties) {
            if let (P::SpreadObject(_), o::ObjectPropertyKind::SpreadProperty(p)) = (property, syntax) {
                if !crate::oxc::simple_island_expression(&p.argument) {
                    return None;
                }
                continue;
            }
            let o::ObjectPropertyKind::ObjectProperty(p) = syntax else {
                return None;
            };
            let supported_key = if p.computed {
                p.key.as_expression().is_some_and(crate::oxc::simple_island_expression)
            } else {
                static_key(&p.key)
            };
            if !supported_key {
                return None;
            }
            match property {
                P::MethodDefinition(m) => {
                    let o::Expression::FunctionExpression(f) = &p.value else {
                        return None;
                    };
                    if !(p.method || p.kind != o::PropertyKind::Init) {
                        return None;
                    }
                    let (start, end) = self
                        .function_sources
                        .as_mut()?
                        .byte_range(m.body().source_span()?);
                    if (start.checked_sub(base)?, end.checked_sub(base)?)
                        != (
                            p.span.start.checked_sub(prefix)?,
                            p.span.end.checked_sub(prefix)?,
                        )
                    {
                        return None;
                    }
                    if !(self.oxc_selected_child(m.body()) || crate::oxc::leaf_function(f)) {
                        return None;
                    }
                }
                P::Property(_, init) if !p.method && p.kind == o::PropertyKind::Init => {
                    if let Some(c) = class_expression(init) {
                        if !self.oxc_class_matches(c, &p.value, base, prefix) {
                            return None;
                        }
                        self.oxc_class_plan(c, &facts.classes, base)?;
                    } else if let (Expression::ObjectLiteral(nested), o::Expression::ObjectExpression(syntax)) = (init, p.value.get_inner_expression()) {
                        self.check_oxc_object(nested, syntax, facts, base, prefix)?;
                    } else if self
                        .oxc_creation_plan(init, &facts.functions, base)
                        .is_none()
                        && !crate::oxc::simple_island_expression(&p.value)
                    {
                        return None;
                    }
                }
                P::IdentifierReference(_) if p.shorthand => {}
                _ => return None,
            }
        }
        Some(())
    }

    fn emit_oxc_object(
        &mut self,
        object: &boa_ast::expression::literal::ObjectLiteral,
        syntax: &o::ObjectExpression<'_>,
        facts: &Islands<'_>,
        base: u32,
    ) -> InstructionsList {
        use boa_ast::expression::literal::PropertyDefinition as P;
        self.oxc_object_values(syntax, |translator, index, p, _| {
            let code = match &object.properties()[index] {
                P::MethodDefinition(m) => {
                    let o::Expression::FunctionExpression(f) = &p.value else {
                        unreachable!()
                    };
                    let mut code = if translator.oxc_selected_child(m.body()) {
                        let mut code = translator
                            .translate_lazy_stub(None, m.parameters(), m.body())
                            .expect("prechecked method stub");
                        match (f.generator, f.r#async) {
                            (true, true) => code.push(W::call("$fs_async_generator_function")),
                            (true, false) => code.push(W::call("$fs_generator_function")),
                            (false, true) => code.push(W::call("$fs_async_function")),
                            _ => {}
                        }
                        code
                    } else {
                        let arity = f
                            .params
                            .items
                            .iter()
                            .take_while(|p| p.initializer.is_none())
                            .count() as i32;
                        let site = translator.function_sources.as_mut().unwrap().placeholder(
                            &mut translator.source_table,
                            m.body().source_span().unwrap(),
                            arity,
                        );
                        translator.oxc_leaf_creation(f, site)
                    };
                    if !f.generator {
                        code.push(W::call("$fs_nonconstructible_without_prototype"));
                    }
                    code
                }
                P::Property(_, init) => {
                    if let (Expression::ObjectLiteral(nested), o::Expression::ObjectExpression(syntax)) = (init, p.value.get_inner_expression()) {
                        translator.emit_oxc_object(nested, syntax, facts, base)
                    } else {
                        translator.oxc_class_expression(init, &facts.classes, base, None)
                            .or_else(|| translator.oxc_creation_expression(init, &facts.functions, base))
                            .unwrap_or_else(|| translator.oxc_expression(&p.value))
                    }
                }
                P::IdentifierReference(_) => translator.oxc_expression(&p.value),
                _ => unreachable!("prechecked object property"),
            };
            (code, false)
        })
    }

    pub(crate) fn oxc_class_assignment(
        &mut self,
        e: &Expression,
        classes: &Classes,
        base: u32,
        prefix: u32,
        assignment: Option<&&o::AssignmentExpression<'_>>,
    ) -> Option<InstructionsList> {
        let Expression::Assign(a) = e else {
            return None;
        };
        let assignment = assignment?;
        let c = class_expression(a.rhs())?;
        if !self.oxc_class_matches(c, &assignment.right, base, prefix) {
            return None;
        }
        let plan = self.oxc_class_plan(c, classes, base)?;
        self.oxc_island_assignment(assignment, |translator, inferred| {
            translator.emit_oxc_class(c, plan, inferred)
        })
    }

    pub(crate) fn oxc_class_variables(
        &mut self,
        list: &[boa_ast::declaration::Variable],
        kind: VarType,
        classes: &Classes,
        base: u32,
        variables: Option<&&o::VariableDeclaration<'_>>,
        functions: &Functions<'_>,
        prefix: u32,
    ) -> Option<InstructionsList> {
        let variables = variables?;
        if variables.declarations.len() != list.len() {
            return None;
        }
        // Check the entire list before emitting stubs, globals or data.
        for (v, d) in list.iter().zip(&variables.declarations) {
            let o::BindingPattern::BindingIdentifier(id) = &d.id else {
                return None;
            };
            if !matches!(v.binding(), boa_ast::declaration::Binding::Identifier(b) if self.interner.resolve_expect(b.sym()).utf16().iter().copied().eq(id.name.as_str().encode_utf16()))
            {
                return None;
            }
            if let Some(init) = v.init() {
                if let Some(c) = class_expression(init) {
                    if !self.oxc_class_matches(c, d.init.as_ref()?, base, prefix) {
                        return None;
                    }
                    self.oxc_class_plan(c, classes, base)?;
                } else if self.oxc_creation_plan(init, functions, base).is_some() {
                    // A selected child needs only a creation header here.
                } else if !d
                    .init
                    .as_ref()
                    .is_some_and(crate::oxc::simple_island_expression)
                {
                    return None;
                }
            } else if d.init.is_some() {
                return None;
            }
        }
        let value = self
            .current_function()
            .add_local("$oxc_class_initializer", T::Anyref);
        let mut code = Vec::new();
        for (v, d) in list.iter().zip(&variables.declarations) {
            let boa_ast::declaration::Binding::Identifier(id) = v.binding() else {
                unreachable!()
            };
            let name = self.interner.resolve_expect(id.sym()).to_string();
            let key = self.add_identifier(id);
            if let Some(init) = v.init() {
                code.extend(if class_expression(init).is_some() {
                    self.oxc_class_expression(init, classes, base, Some(&name))
                        .expect("prechecked class")
                } else if let Some((own_name, _, _, _)) =
                    self.oxc_creation_plan(init, functions, base)
                {
                    let creation = self
                        .oxc_creation_expression(init, functions, base)
                        .expect("prechecked creation");
                    if own_name.is_none() {
                        self.with_declared_function_name(creation, &id)
                    } else {
                        creation
                    }
                } else {
                    self.oxc_expression(d.init.as_ref().expect("prechecked initializer"))
                });
                code.push(W::local_set(&value));
            }
            code.extend([W::local_get("$scope"), self.module.data_address(key)]);
            code.push(if v.init().is_some() {
                W::local_get(&value)
            } else {
                W::ref_null_any()
            });
            code.extend([
                W::i32_const(if v.init().is_none() && matches!(kind, VarType::Var) {
                    crate::VAR_WITHOUT_INITIALIZER
                } else {
                    kind.to_i32()
                }),
                W::call("$declare_variable"),
                W::ref_null_any(),
                W::local_set(&value),
            ]);
        }
        code.push(W::ref_null_any());
        Some(code)
    }

    fn emit_oxc_class(
        &mut self,
        c: &ClassExpression,
        plan: &Class,
        inferred: Option<&str>,
    ) -> InstructionsList {
        self.emit_oxc_class_header(ClassHeader::Expression(c), plan, inferred)
    }

    fn emit_oxc_class_header(
        &mut self,
        c: ClassHeader<'_>,
        plan: &Class,
        inferred: Option<&str>,
    ) -> InstructionsList {
        if c.name().is_some() {
            self.push_lexical_shadows(c.name());
        }
        let previous_strict = std::mem::replace(&mut self.strict, true);
        let code = if let Some(f) = c.constructor() {
            self.source_override = c.source_span();
            let first = self.lazy_stubs.len();
            let code = self
                .translate_lazy_stub(None, f.parameters(), f.body())
                .expect("selected oxc constructor stub");
            let body = self.lazy_stubs[first].function.clone();
            self.insert_class_constructor_check(&body);
            code
        } else {
            let site = self.function_sources.as_mut().unwrap().placeholder(
                &mut self.source_table,
                c.source_span().unwrap(),
                0,
            );
            vec![
                W::local_get("$scope"),
                W::ref_null_any(),
                W::call(if plan.heritage.is_some() {
                    "$fs_tier0_default_derived_function"
                } else {
                    "$fs_tier0_default_base_function"
                }),
                W::i32_const(1),
                W::i32_const(site),
                W::call("$fs_function_with_site"),
            ]
        };
        let mut code = self.oxc_class_setup(plan, plan.name.as_deref().or(inferred), None, None, None, code, |translator, index| {
            let ClassElement::MethodDefinition(m) = &c.elements()[index] else {
                unreachable!()
            };
            let mut code = translator
                .translate_lazy_stub(None, m.parameters(), m.body())
                .expect("selected oxc method stub");
            match plan.methods[index].kind {
                3 => code.push(W::call("$fs_generator_function")),
                4 => code.push(W::call("$fs_async_function")),
                5 => code.push(W::call("$fs_async_generator_function")),
                _ => {}
            }
            code
        });
        if let Some(name) = c.name() {
            let key = self.add_identifier(&name);
            let outer = self.current_function().add_local("$oxc_outer_class_scope", T::r#ref("$Scope"));
            let value = self.current_function().add_local("$oxc_named_class", T::Anyref);
            let mut body = vec![
                W::local_get("$scope"), W::call("$new_scope"), W::local_set("$scope"),
                W::local_get("$scope"), self.module.data_address(key),
                W::i32_const(VarType::Const.to_i32()), W::call("$fs_predeclare_lexical"),
            ];
            body.append(&mut code);
            body.extend([
                W::local_set(&value), W::local_get("$scope"), self.module.data_address(key),
                W::local_get(&value), W::i32_const(VarType::Const.to_i32()), W::call("$declare_variable"),
            ]);
            if matches!(c, ClassHeader::Declaration(_)) {
                body.extend([
                    W::local_get(&outer), self.module.data_address(key), W::local_get(&value),
                    W::i32_const(VarType::Let.to_i32()), W::call("$declare_variable"),
                ]);
            }
            code = vec![W::local_get("$scope"), W::local_set(&outer)];
            code.extend(crate::finally::lower(self.current_function(), body,
                vec![W::local_get(&outer), W::local_set("$scope")]));
            code.push(if matches!(c, ClassHeader::Declaration(_)) { W::ref_null_any() } else { W::local_get(&value) });
            code.extend([W::ref_null_any(), W::local_set(&value)]);
        }
        if c.name().is_some() {
            self.pop_lexical_renames();
        }
        self.strict = previous_strict;
        code
    }

    pub(crate) fn oxc_class_setup(
        &mut self,
        plan: &Class,
        inferred: Option<&str>,
        inferred_key: Option<InferredKey>,
        heritage_code: Option<InstructionsList>,
        mut elements: Option<(Vec<InstructionsList>, InstructionsList)>,
        mut code: InstructionsList,
        mut method_code: impl FnMut(&mut Self, usize) -> InstructionsList,
    ) -> InstructionsList {
        let constructor = self.current_function().add_local("$oxc_class", T::Anyref);
        let prototype = self
            .current_function()
            .add_local("$oxc_class_prototype", T::Anyref);
        let prototype_key = self.name_key("prototype");
        code.push(W::local_set(&constructor));
        if plan.heritage.is_some() {
            code.extend([
                W::local_get(&constructor),
                W::ref_cast(T::r#ref("$Function")),
                W::call("$fs_mark_derived_class_constructor"),
            ]);
        }
        code.extend([
            W::local_get(&constructor),
            self.module.data_address(prototype_key),
            W::call("$get_property_value"),
            W::local_set(&prototype),
        ]);
        if let Some(heritage) = &plan.heritage {
            let superclass = self
                .current_function()
                .add_local("$oxc_superclass", T::Anyref);
            code.extend(heritage_code.unwrap_or_else(|| match heritage {
                Heritage::Identifier(name) => self.oxc_read(name, false),
                Heritage::Null => vec![W::i32_const(2), W::ref_i31()],
                Heritage::Expression => unreachable!("native heritage expression"),
            }));
            code.extend([
                W::local_set(&superclass),
                W::local_get(&superclass),
                W::call("$is_null"),
                W::r#if(
                    vec![W::i32_const(2), W::ref_i31(), W::local_set(&prototype)],
                    Some(vec![
                        W::local_get(&superclass),
                        W::call("$fs_require_constructor"),
                        W::Drop,
                        W::local_get(&superclass),
                        W::call("$fs_check_superclass"),
                        W::local_get(&superclass),
                        self.module.data_address(prototype_key),
                        W::call("$get_property_value"),
                        W::local_tee(&prototype),
                        W::call("$fs_check_superclass_prototype"),
                    ]),
                ),
            ]);
            code.extend([
                W::local_get(&constructor),
                self.module.data_address(prototype_key),
                W::local_get(&prototype),
                W::call("$Object_create_simple"),
                W::local_tee(&prototype),
                W::call("$set_property_value"),
                W::local_get(&prototype),
                W::local_get(&constructor),
                W::call("$fs_define_class_constructor_link"),
                W::local_get(&constructor),
                W::local_get(&superclass),
                W::call("$fs_set_class_heritage_prototype"),
                W::ref_null_any(),
                W::local_set(&superclass),
            ]);
        }
        code.extend([
            W::local_get(&constructor),
            W::call("$fs_class_prototype_readonly"),
            W::local_get(&constructor),
            W::ref_cast(T::r#ref("$Function")),
            W::local_get(&prototype),
            W::call("$fs_set_function_home_object"),
            W::Drop,
        ]);
        if !plan.private.is_empty() {
            code.extend([W::local_get("$scope"), W::i32_const(plan.private.len() as i32), W::i32_const(plan.instance_slots),
                W::i32_const(plan.private.len() as i32 - plan.instance_slots), W::call("$fs_install_private_environment")]);
            for (slot, (_, kind, storage)) in plan.private.iter().enumerate() {
                code.extend(self.private_environment_instructions(0));
                code.extend([W::i32_const(slot as i32), W::i32_const(*kind), W::i32_const(*storage), W::call("$fs_configure_private_descriptor")]);
            }
        }
        // NamedEvaluation precedes later observable use. The caller initializes
        // the inner name binding after method creation; no static initializers
        // occur on this path.
        if let Some(key) = inferred_key {
            match key {
                InferredKey::Static(key) => code.extend([W::local_get(&constructor), self.module.data_address(key),
                    W::call("$offset_to_string"), W::call("$fs_set_function_name"), W::Drop]),
                InferredKey::Local(key) => code.extend([W::local_get(&constructor), W::ref_cast(T::r#ref("$Function")),
                    W::local_get(&key), W::i32_const(0), W::call("$fs_literal_function_name")]),
                InferredKey::Computed(key) => code.extend([W::local_get(&constructor), W::ref_cast(T::r#ref("$Function")),
                    W::local_get("$scope"), self.module.data_address(key), W::call("$get_variable"),
                    W::i32_const(0), W::call("$fs_literal_function_name")]),
            }
        } else if let Some(name) = inferred {
            let (offset, length) = self.insert_data_string(name);
            code.extend([
                W::local_get(&constructor),
                self.module.data_address(offset),
                W::i32_const(length),
                W::call("$new_static_string"),
                W::call("$fs_set_function_name"),
                W::Drop,
            ]);
        } else {
            let (offset, length) = self.insert_data_string("");
            code.extend([
                W::local_get(&constructor),
                self.module.data_address(offset),
                W::i32_const(length),
                W::call("$new_static_string"),
                W::call("$fs_set_function_name"),
                W::Drop,
            ]);
        }
        let computed_key = plan.methods.iter().any(|m| m.computed)
            .then(|| self.current_function().add_local("$oxc_method_key", T::Anyref));
        for (index, method) in plan.methods.iter().enumerate() {
            if let Some((prefixes, _)) = &mut elements {
                code.append(&mut prefixes[index]);
                if method.computed { code.push(W::local_set(computed_key.as_ref().unwrap())); }
            }
            let key = (!method.computed).then(|| {
                let text = method.private.map_or(method.key.as_slice(), |slot| plan.private[slot as usize].0.as_slice());
                let key = self.interner.get_or_intern(text);
                self.add_symbol(key)
            });
            if let Some(slot) = method.private {
                code.push(W::local_get(if method.is_static { &constructor } else { &prototype }));
                code.extend(self.private_environment_instructions(0));
                code.push(W::i32_const(slot));
                code.extend(method_code(self, index));
                if method.kind != 3 && method.kind != 5 { code.push(W::call("$fs_nonconstructible_without_prototype")); }
                code.extend([W::i32_const(if method.kind == 1 { 1 } else if method.kind == 2 { 2 } else { 0 }),
                    self.module.data_address(key.unwrap()), W::call("$fs_define_private_callable")]);
                continue;
            }
            code.extend([
                W::local_get(if method.is_static {
                    &constructor
                } else {
                    &prototype
                }),
                if method.computed { W::local_get(computed_key.as_ref().unwrap()) }
                else { self.module.data_address(key.unwrap()) },
            ]);
            code.extend(method_code(self, index));
            if method.kind != 3 && method.kind != 5 {
                code.push(W::call("$fs_nonconstructible_without_prototype"));
            }
            if method.kind == 1 || method.kind == 2 {
                code.extend([
                    W::i32_const(i32::from(method.kind == 2)),
                    W::call(if method.computed { "$fs_define_class_accessor" } else { "$fs_define_class_accessor_named" }),
                ]);
            } else {
                code.push(W::call(if method.computed { "$fs_define_class_method" } else { "$fs_define_class_method_named" }));
            }
        }
        if let Some((_, mut tail)) = elements { code.append(&mut tail); }
        if let Some(key) = computed_key { code.extend([W::ref_null_any(), W::local_set(key)]); }
        code.extend([
            W::local_get(&constructor),
            W::ref_null_any(),
            W::local_set(&constructor),
            W::ref_null_any(),
            W::local_set(&prototype),
        ]);
        code
    }
}

pub(crate) fn supports(class: &o::Class<'_>) -> bool {
    native_shape(class)
        && class.body.body.iter().all(|element| {
            let o::ClassElement::MethodDefinition(method) = element else {
                return match element {
                    o::ClassElement::PropertyDefinition(f) => f.value.as_ref().is_none_or(crate::oxc::expression),
                    o::ClassElement::StaticBlock(b) => b.body.iter().all(|s| match s {
                        o::Statement::FunctionDeclaration(f) => crate::oxc::ordinary_function(f),
                        s => crate::oxc::statement(s),
                    }),
                    _ => false,
                };
            };
            crate::oxc::supports(&crate::oxc::Function {
                params: &method.value.params,
                body: method.value.body.as_deref(),
                expression: None,
                arrow: false,
                suspension: u8::from(method.value.generator)
                    | (u8::from(method.value.r#async) << 1),
            })
        })
}
