//! Compatibility boundary for the native compiler's Boa AST. Import only a
//! layout whose binding set and storage decisions agree. Synthetic/split native
//! environments keep their analyzed layout until lowering can use catalog IDs.
use super::{FunctionCatalog, Storage};
use boa_ast::{
    Script,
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
    pub differences: Vec<String>,
}

struct Adapter<'a> {
    catalog: &'a FunctionCatalog,
    ends: HashMap<(u32, u32), Vec<u32>>,
    names: HashMap<&'a str, u32>,
    layouts: HashMap<(u32, usize, u64), Vec<u32>>,
    current: Option<u32>,
    report: Comparison,
    detail: bool,
}

impl Adapter<'_> {
    fn layout(&mut self, scope: &Scope) {
        if scope.num_bindings() == 0 {
            return;
        }
        let Some(function) = self.current else {
            self.report.fallback_scopes += 1;
            return;
        };
        let mut bindings = Vec::with_capacity(scope.num_bindings() as usize);
        let mut unknown = 0;
        scope.visit_binding_layout(|name, local| {
            // Boa identifiers are UTF-16. Convert once per binding in this
            // temporary adapter, never once per reference or scope lookup.
            let view = name.as_str();
            let text = view
                .as_latin1()
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .map(std::borrow::Cow::Borrowed)
                .unwrap_or_else(|| std::borrow::Cow::Owned(name.to_std_string_escaped()));
            if let Some(&id) = self.names.get(text.as_ref()) {
                bindings.push((id, local));
            } else {
                unknown += 1;
            }
        });
        self.report.synthetic_bindings += unknown;
        if bindings.is_empty() {
            return;
        }
        // Implicit arguments is not an oxc symbol. Do not remove an explicit
        // binding with that name: candidate equality below decides that case.
        let arguments = self.names.get("arguments").copied();
        let key = |bindings: &[(u32, bool)]| {
            (
                function,
                bindings.len(),
                bindings
                    .iter()
                    .map(|&(id, _)| fingerprint(id))
                    .fold(0u64, u64::wrapping_add),
            )
        };
        let candidates = self.layouts.get(&key(&bindings)).or_else(|| {
            if let Some(arguments) = arguments {
                bindings.retain(|&(id, _)| id != arguments);
            }
            self.layouts.get(&key(&bindings))
        });
        let Some(candidates) = candidates else {
            self.report.fallback_scopes += 1;
            return;
        };
        bindings.sort_unstable_by_key(|&(id, _)| id);
        let mut selected = None;
        for &candidate in candidates {
            let mut expected: Vec<_> = self
                .catalog
                .scope_bindings(candidate)
                .map(|b| (b.name, b.storage == Storage::Register))
                .collect();
            expected.sort_unstable_by_key(|&(id, _)| id);
            if !expected.iter().zip(&bindings).all(|(a, b)| a.0 == b.0) {
                continue;
            }
            let differences = expected
                .iter()
                .zip(&bindings)
                .filter(|(a, b)| a.1 != b.1)
                .count();
            if selected.is_none() || differences == 0 {
                selected = Some((candidate, differences, expected));
            }
            if differences == 0 {
                break;
            }
        }
        let Some((candidate, differences, expected)) = selected else {
            self.report.fallback_scopes += 1;
            return;
        };
        self.report.bindings += bindings.len();
        self.report.mismatches += differences;
        if differences != 0 {
            self.report.fallback_scopes += 1;
            if self.detail {
                for (&(name, local), &(_, actual)) in expected.iter().zip(&bindings) {
                    if local != actual {
                        let binding = self
                            .catalog
                            .scope_bindings(candidate)
                            .find(|b| b.name == name)
                            .unwrap();
                        self.report.differences.push(format!("function={} scope={} binding={} byte={} catalog={:?} boa={} captured={} dynamic={}", function, candidate, self.catalog.name(binding.name), binding.declaration, binding.storage, if actual { "Register" } else { "Scope" }, binding.captured, self.catalog.scopes[candidate as usize].dynamic));
                    }
                }
            }
            return;
        }
        // Import in native binding order, with one lookup per binding. There
        // is no per-reference string conversion and no retained wrapper.
        scope.import_binding_layout(|name| {
            let view = name.as_str();
            let text = view
                .as_latin1()
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .map(std::borrow::Cow::Borrowed)
                .unwrap_or_else(|| std::borrow::Cow::Owned(name.to_std_string_escaped()));
            let &id = self.names.get(text.as_ref())?;
            expected
                .binary_search_by_key(&id, |&(id, _)| id)
                .ok()
                .map(|index| expected[index].1)
        });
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
        self.layout(scopes.function_scope());
        if let Some(scope) = scopes.parameters_eval_scope() {
            self.layout(scope);
        }
        if let Some(scope) = scopes.parameters_scope() {
            self.layout(scope);
        }
        if let Some(scope) = scopes.lexical_scope() {
            self.layout(scope);
        }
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
        visit_function_expression: FunctionExpression,
        visit_generator_declaration: GeneratorDeclaration,
        visit_generator_expression: GeneratorExpression,
        visit_async_function_declaration: AsyncFunctionDeclaration,
        visit_async_function_expression: AsyncFunctionExpression,
        visit_async_generator_declaration: AsyncGeneratorDeclaration,
        visit_async_generator_expression: AsyncGeneratorExpression,
        visit_arrow_function: ArrowFunction,
        visit_async_arrow_function: AsyncArrowFunction,
        visit_object_method_definition: boa_ast::expression::literal::ObjectMethodDefinition,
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
            // Field/static-block scopes are synthetic functions in Boa. They
            // have no explicit function identity in the catalog.
            ClassElement::StaticBlock(_) => {
                let old = self.current.take();
                let result = element.visit_with(self);
                self.current = old;
                result
            }
            _ => element.visit_with(self),
        }
    }
}

pub(crate) fn adapt(catalog: &FunctionCatalog, script: &Script, detail: bool) -> Comparison {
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
