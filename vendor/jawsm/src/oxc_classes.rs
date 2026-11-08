//! Transitional class setup seam. Oxc owns class shape and heritage facts;
//! existing selected child stubs keep source descriptors and the lazy ABI.
//! Immediate children remain stubs; existing outlining can still emit native
//! grandchildren. Facts die after outlining one owner.
use crate::{
    VarType, WasmTranslator,
};
use oxc_ast::ast as o;
use oxc_syntax::number::ToJsString;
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
    pub(crate) key: Vec<u16>,
    pub(crate) computed: bool,
    pub(crate) is_static: bool,
    pub(crate) kind: u8,
    pub(crate) private: Option<i32>,
}
pub(crate) struct Class {
    pub(crate) heritage: Option<Heritage>,
    pub(crate) name: Option<Box<str>>,
    pub(crate) constructor: bool,
    pub(crate) methods: Vec<Method>,
    pub(crate) private: Vec<(Vec<u16>, i32, i32)>,
    pub(crate) instance_slots: i32,
}
impl Class {
    pub(crate) fn private_layout(&self, translator: &mut WasmTranslator) -> Vec<(ferroscript_interner::Sym, i32, i32, i32)> {
        self.private.iter().enumerate().map(|(slot, (key, kind, storage))| {
            (translator.interner.get_or_intern(key.as_slice()), slot as i32, *kind, *storage)
        }).collect()
    }
}
pub(crate) type Classes = HashMap<(u32, u32), Class>;
pub(crate) type Functions<'a> = HashMap<(u32, u32), &'a o::Function<'a>>;
type Arrows<'a> = HashMap<(u32, u32), &'a o::ArrowFunctionExpression<'a>>;

pub(crate) fn static_key(key: &o::PropertyKey<'_>) -> bool {
    match key {
        o::PropertyKey::StaticIdentifier(_) | o::PropertyKey::StringLiteral(_) => true,
        o::PropertyKey::NumericLiteral(_) | o::PropertyKey::BigIntLiteral(_) => true,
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
            if let o::PropertyKey::NumericLiteral(n) = &m.key {
                n.value.to_js_string().encode_utf16().collect()
            } else {
                m.key.static_name()?.as_js_str().encode_utf16().collect()
            }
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

impl WasmTranslator {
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
