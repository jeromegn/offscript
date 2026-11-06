//! Materialize catalog storage decisions in the native compiler's AST cells.
//! Boa constructs environment shapes, but never supplies storage decisions.
use super::{FunctionCatalog, Storage, SyntheticBinding};
use boa_ast::{
    function::*,
    scope::{FunctionScopes, Scope},
    visitor::{VisitWith, Visitor},
};
use std::{collections::HashMap, ops::ControlFlow};

#[derive(Default, Debug)]
pub(crate) struct Comparison {
    pub functions: usize,
    pub unmatched_functions: usize,
    pub bindings: usize,
    pub mismatches: usize,
    pub fallback_scopes: usize,
    pub synthetic_bindings: usize,
    pub exact_scopes: usize,
    pub split_scopes: usize,
    pub implicit_scopes: usize,
    pub differences: Vec<String>,
}

struct Adapter<'a> {
    catalog: &'a FunctionCatalog,
    ends: HashMap<(u32, u32), Vec<u32>>,
    names: HashMap<&'a str, u32>,
    layouts: HashMap<(u32, usize, u64), Vec<u32>>,
    storage: HashMap<(u32, u32), bool>,
    current: Option<u32>,
    report: Comparison,
    detail: bool,
}

impl Adapter<'_> {
    fn layout(&mut self, scope: &Scope) {
        self.layout_kind(scope, false);
    }

    fn layout_kind(&mut self, scope: &Scope, implicit_arguments: bool) {
        if scope.num_bindings() == 0 {
            return;
        }
        let function = self
            .current
            .expect("native function must have a catalog identity");
        // Empty semantic functions commonly have just native implicit arguments.
        // Resolve these without allocating any per-environment matching buffers.
        if scope.num_bindings() == 1 && implicit_arguments {
            let arguments = self.names.get("arguments").copied();
            {
                let mut implicit = false;
                let local = self
                    .catalog
                    .native_synthetic_local(function, SyntheticBinding::Arguments);
                scope.visit_binding_layout(|name, old| {
                    implicit = name.as_str().as_latin1() == Some(b"arguments".as_slice());
                    if implicit && self.detail && local != old {
                        self.report.mismatches += 1;
                        self.report.differences.push(format!(
                            "function={function} binding=arguments catalog={local} boa={old}"
                        ));
                    }
                });
                if implicit {
                    self.report.implicit_scopes += 1;
                    self.report.bindings += 1;
                    self.report.synthetic_bindings += usize::from(arguments.is_none());
                    scope.import_binding_layout(|_| Some(local));
                    return;
                }
            }
        }
        let mut bindings = Vec::with_capacity(scope.num_bindings() as usize);
        scope.visit_binding_layout(|name, local| {
            let view = name.as_str();
            let text = view
                .as_latin1()
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .map(std::borrow::Cow::Borrowed)
                .unwrap_or_else(|| std::borrow::Cow::Owned(name.to_std_string_escaped()));
            bindings.push((
                self.names.get(text.as_ref()).copied(),
                local,
                implicit_arguments && text.as_ref() == "arguments",
            ));
        });
        let arguments = self.names.get("arguments").copied();
        let mut explicit: Vec<_> = bindings
            .iter()
            .filter_map(|&(id, _, implicit)| if implicit { None } else { id })
            .collect();
        let key = |names: &[u32]| {
            (
                function,
                names.len(),
                names
                    .iter()
                    .map(|&id| fingerprint(id))
                    .fold(0, u64::wrapping_add),
            )
        };
        let mut candidates = self.layouts.get(&key(&explicit));
        if candidates.is_none() {
            explicit.retain(|id| Some(*id) != arguments);
            candidates = self.layouts.get(&key(&explicit));
        }
        explicit.sort_unstable();
        let mut expected: Vec<(u32, bool)> = Vec::new();
        if let Some(candidates) = candidates {
            for &candidate in candidates {
                let mut names: Vec<_> = self
                    .catalog
                    .scope_bindings(candidate)
                    .map(|b| (b.name, b.storage == Storage::Register))
                    .collect();
                names.sort_unstable_by_key(|b| b.0);
                if !names.iter().map(|b| b.0).eq(explicit.iter().copied()) {
                    continue;
                }
                if expected.is_empty() {
                    expected = names;
                } else {
                    for (a, b) in expected.iter_mut().zip(names) {
                        a.1 &= b.1;
                    }
                }
            }
        }
        if !expected.is_empty() {
            self.report.exact_scopes += 1;
        } else if explicit.is_empty() {
            self.report.implicit_scopes += 1;
        } else {
            self.report.split_scopes += 1;
        }
        // Native parameter/body copies and TDZ/iteration environments may split
        // one semantic scope. A name remains local only if every same-function
        // declaration with that name is local. This is independent of Boa's
        // reference/escape analyzer, including for ambiguous shadowed names.
        let policy = |id: Option<u32>, implicit: bool| -> bool {
            if implicit {
                return self
                    .catalog
                    .native_synthetic_local(function, SyntheticBinding::Arguments);
            }
            if let Some(id) = id {
                if let Ok(index) = expected.binary_search_by_key(&id, |b| b.0) {
                    return expected[index].1;
                }
                if let Some(&local) = self.storage.get(&(function, id)) {
                    return local;
                }
            }
            // Unknown native synthetic cells must remain addressable through
            // an environment, including any future ABI-introduced names.
            self.catalog
                .native_synthetic_local(function, SyntheticBinding::SelfName)
        };
        self.report.bindings += bindings.len();
        for &(id, local, implicit) in &bindings {
            if id.is_none() {
                self.report.synthetic_bindings += 1;
            }
            if policy(id, implicit) != local {
                self.report.mismatches += 1;
                if self.detail {
                    self.report.differences.push(format!(
                        "function={function} binding={} catalog={} boa={}",
                        id.map(|id| self.catalog.name(id)).unwrap_or("<synthetic>"),
                        policy(id, implicit),
                        local
                    ));
                }
            }
        }
        let mut index = 0;
        scope.import_binding_layout(|_| {
            let local = policy(bindings[index].0, bindings[index].2);
            index += 1;
            Some(local)
        });
    }

    fn name_layout(&mut self, scope: &Scope) {
        let local = self
            .catalog
            .native_synthetic_local(self.current.unwrap(), SyntheticBinding::SelfName);
        scope.import_binding_layout(|_| Some(local));
    }

    fn function_scopes(&mut self, scopes: &FunctionScopes, arguments: bool) {
        self.layout_kind(
            scopes.function_scope(),
            arguments && scopes.parameters_eval_scope().is_none(),
        );
        if let Some(scope) = scopes.parameters_eval_scope() {
            self.layout_kind(scope, arguments);
        }
        if let Some(scope) = scopes.parameters_scope() {
            self.layout(scope);
        }
        if let Some(scope) = scopes.lexical_scope() {
            self.layout(scope);
        }
    }

    fn function<'a, N: VisitWith>(
        &mut self,
        node: &'a N,
        body: &FunctionBody,
        scopes: &FunctionScopes,
    ) -> ControlFlow<()>
    where
        Self: Visitor<'a, BreakTy = ()>,
    {
        let old = self.current;
        self.current = body.source_span().and_then(|span| {
            let ids = self
                .ends
                .get(&(span.end().line_number(), span.end().column_number()))?;
            if ids.len() == 1 {
                return ids.first().copied();
            }
            let start = (span.start().line_number(), span.start().column_number());
            ids.iter()
                .copied()
                .filter(|&id| {
                    let f = &self.catalog.functions[id as usize];
                    (f.start.line, f.start.column) >= start
                })
                .min_by_key(|&id| {
                    let f = &self.catalog.functions[id as usize];
                    (f.start.line, f.start.column)
                })
        });
        self.report.functions += 1;
        if self.current.is_none() {
            self.report.unmatched_functions += 1;
        }
        self.function_scopes(
            scopes,
            self.catalog.functions[self.current.unwrap() as usize].implicit_arguments,
        );
        let result = node.visit_with(self);
        self.current = old;
        result
    }
}

fn fingerprint(id: u32) -> u64 {
    (u64::from(id) + 1)
        .wrapping_mul(0x9e3779b97f4a7c15)
        .rotate_left((id % 63) + 1)
}

macro_rules! function_visitors {
    ($($method:ident: $ty:ty),* $(,)?) => { $(
        fn $method(&mut self, f: &'ast $ty) -> ControlFlow<()> { self.function(f, f.body(), f.scopes()) }
    )* };
}
impl<'ast> Visitor<'ast> for Adapter<'_> {
    type BreakTy = ();
    function_visitors! {
        visit_function_declaration: FunctionDeclaration,
        visit_generator_declaration: GeneratorDeclaration,
        visit_async_function_declaration: AsyncFunctionDeclaration,
        visit_async_generator_declaration: AsyncGeneratorDeclaration,
        visit_arrow_function: ArrowFunction,
        visit_async_arrow_function: AsyncArrowFunction,
        visit_object_method_definition: boa_ast::expression::literal::ObjectMethodDefinition,
    }
    fn visit_function_expression(&mut self, f: &'ast FunctionExpression) -> ControlFlow<()> {
        if let Some(scope) = f.name_scope() {
            self.name_layout(scope);
        }
        self.function(f, f.body(), f.scopes())
    }
    fn visit_generator_expression(&mut self, f: &'ast GeneratorExpression) -> ControlFlow<()> {
        if let Some(scope) = f.name_scope() {
            self.name_layout(scope);
        }
        self.function(f, f.body(), f.scopes())
    }
    fn visit_async_function_expression(
        &mut self,
        f: &'ast AsyncFunctionExpression,
    ) -> ControlFlow<()> {
        if let Some(scope) = f.name_scope() {
            self.name_layout(scope);
        }
        self.function(f, f.body(), f.scopes())
    }
    fn visit_async_generator_expression(
        &mut self,
        f: &'ast AsyncGeneratorExpression,
    ) -> ControlFlow<()> {
        if let Some(scope) = f.name_scope() {
            self.name_layout(scope);
        }
        self.function(f, f.body(), f.scopes())
    }
    fn visit_class_declaration(&mut self, c: &'ast ClassDeclaration) -> ControlFlow<()> {
        self.name_layout(c.name_scope());
        c.visit_with(self)
    }
    fn visit_class_expression(&mut self, c: &'ast ClassExpression) -> ControlFlow<()> {
        if let Some(scope) = c.name_scope() {
            self.name_layout(scope);
        }
        c.visit_with(self)
    }
    fn visit_block(&mut self, block: &'ast boa_ast::statement::Block) -> ControlFlow<()> {
        if let Some(scope) = block.scope() {
            self.layout(scope);
        }
        block.visit_with(self)
    }
    fn visit_switch(&mut self, node: &'ast boa_ast::statement::Switch) -> ControlFlow<()> {
        if let Some(scope) = node.scope() {
            self.layout(scope);
        }
        node.visit_with(self)
    }
    fn visit_catch(&mut self, node: &'ast boa_ast::statement::Catch) -> ControlFlow<()> {
        self.layout(node.scope());
        node.visit_with(self)
    }
    fn visit_with(&mut self, node: &'ast boa_ast::statement::With) -> ControlFlow<()> {
        self.layout(node.scope());
        node.visit_with(self)
    }
    fn visit_for_loop(&mut self, node: &'ast boa_ast::statement::ForLoop) -> ControlFlow<()> {
        if let Some(boa_ast::statement::iteration::ForLoopInitializer::Lexical(decl)) = node.init()
        {
            self.layout(decl.scope());
        }
        node.visit_with(self)
    }
    fn visit_for_in_loop(&mut self, node: &'ast boa_ast::statement::ForInLoop) -> ControlFlow<()> {
        if let Some(scope) = node.target_scope() {
            self.layout(scope);
        }
        if let Some(scope) = node.scope() {
            self.layout(scope);
        }
        node.visit_with(self)
    }
    fn visit_for_of_loop(&mut self, node: &'ast boa_ast::statement::ForOfLoop) -> ControlFlow<()> {
        if let Some(scope) = node.iterable_scope() {
            self.layout(scope);
        }
        if let Some(scope) = node.scope() {
            self.layout(scope);
        }
        node.visit_with(self)
    }
    fn visit_class_element(&mut self, element: &'ast ClassElement) -> ControlFlow<()> {
        match element {
            ClassElement::MethodDefinition(method) => {
                self.function(element, method.body(), method.scopes())
            }
            ClassElement::FieldDefinition(field) | ClassElement::StaticFieldDefinition(field) => {
                self.layout(field.scope());
                element.visit_with(self)
            }
            ClassElement::PrivateFieldDefinition(field) => {
                self.layout(field.scope());
                element.visit_with(self)
            }
            // Field/static-block scopes are synthetic functions in Boa. They
            // have no explicit function identity in the catalog.
            ClassElement::StaticBlock(_) => {
                if let ClassElement::StaticBlock(block) = element {
                    self.function_scopes(block.scopes(), true);
                }
                element.visit_with(self)
            }
            _ => element.visit_with(self),
        }
    }
}

pub(crate) fn adapt(
    catalog: &FunctionCatalog,
    script: &impl VisitWith,
    detail: bool,
) -> Comparison {
    let mut adapter = Adapter {
        catalog,
        ends: HashMap::new(),
        names: catalog
            .names
            .iter()
            .enumerate()
            .map(|(id, s)| (s.as_ref(), id as u32))
            .collect(),
        layouts: HashMap::new(),
        storage: HashMap::new(),
        current: Some(0),
        report: Comparison::default(),
        detail,
    };
    for (id, f) in catalog.functions.iter().enumerate().skip(1) {
        adapter
            .ends
            .entry((f.end.line, f.end.column))
            .or_default()
            .push(id as u32);
    }
    for binding in &catalog.bindings {
        let function = catalog.scopes[binding.scope as usize].function;
        let local = binding.storage == Storage::Register;
        adapter
            .storage
            .entry((function, binding.name))
            .and_modify(|old| *old &= local)
            .or_insert(local);
    }
    for (id, scope) in catalog.scopes.iter().enumerate() {
        if scope.bindings.is_empty() {
            continue;
        }
        let hash = catalog
            .scope_bindings(id as u32)
            .map(|b| fingerprint(b.name))
            .fold(0u64, u64::wrapping_add);
        adapter
            .layouts
            .entry((scope.function, scope.bindings.len(), hash))
            .or_default()
            .push(id as u32);
    }

    let _ = script.visit_with(&mut adapter);
    adapter.report
}
