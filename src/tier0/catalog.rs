//! One parser/scope lifetime per classic script. No AST mirror survives emission.
use super::Body;
use oxc_ast::{AstKind, ast::*};
use oxc_ast_visit::Visit;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) struct Catalog {
    rows: Vec<Row>,
    by_end: HashMap<u32, Vec<usize>>,
    pub coverage: Coverage,
}
struct Row {
    start: u32,
    end: u32,
    body: Option<Body>,
    reason: &'static str,
    details: Option<super::census::Details>,
}
#[derive(Default, Serialize)]
pub(crate) struct Coverage {
    pub functions: usize,
    pub scopes: usize,
    pub symbols: usize,
    pub references: usize,
    pub diagnostics: usize,
    pub interpreted: usize,
    pub eager: usize,
    pub reasons: BTreeMap<&'static str, usize>,
    #[serde(skip)]
    emitted: Vec<(u32, u32, &'static str)>,
    #[serde(skip)]
    selected: HashMap<(u32, u32), (u32, u32)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    census: Vec<CensusRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    classes: Vec<(u32, u32, Option<(u32, u32)>)>,
}
#[derive(Serialize)]
struct CensusRow {
    start: u32,
    end: u32,
    interpreted: bool,
    reason: &'static str,
    details: super::census::Details,
}
impl Catalog {
    pub fn parse(source: &str) -> Self {
        let allocator = oxc_allocator::Allocator::default();
        let parsed =
            oxc_parser::Parser::new(&allocator, source, oxc_span::SourceType::cjs()).parse();
        let mut result = Self {
            rows: Vec::new(),
            by_end: HashMap::new(),
            coverage: Coverage::default(),
        };
        if !parsed.diagnostics.is_empty() {
            result.coverage.diagnostics = parsed.diagnostics.len();
            return result;
        }
        // Compiler mode does not retain an AstNodes mirror or CFG/JSDoc tables.
        let semantic = oxc_semantic::SemanticBuilder::new_compiler().build(&parsed.program);
        let scopes = semantic.semantic.scoping();
        result.coverage.scopes = scopes.scopes_len();
        result.coverage.symbols = scopes.symbols_len();
        result.coverage.references = scopes.references_len();
        result.coverage.diagnostics = semantic.diagnostics.len();
        // Native tagged-template globals belong to a parse, and an eager
        // child must not acquire a second cache when its factory tiers up.
        // Index once for the whole script, including sites in native children.
        struct Sites(Vec<u32>);
        impl<'a> Visit<'a> for Sites {
            fn visit_tagged_template_expression(&mut self, node: &TaggedTemplateExpression<'a>) {
                self.0.push(node.span.start);
                oxc_ast_visit::walk::walk_tagged_template_expression(self, node);
            }
        }
        let mut sites = Sites(Vec::new());
        sites.visit_program(&parsed.program);
        sites.0.sort_unstable();
        struct Collect<'s> {
            catalog: &'s mut Catalog,
            scopes: &'s oxc_semantic::Scoping,
            census: bool,
            native_sites: &'s [u32],
        }
        impl Collect<'_> {
            fn has_native_site(&self, span: oxc_span::Span) -> bool {
                self.native_sites.get(self.native_sites.partition_point(|&at| at < span.start))
                    .is_some_and(|&at| at < span.end)
            }
        }
        impl<'a> Visit<'a> for Collect<'_> {
            fn enter_node(&mut self, node: AstKind<'a>) {
                match node {
                    AstKind::Class(class) if self.census => {
                        let constructor = class.body.body.iter().find_map(|element| match element {
                            ClassElement::MethodDefinition(method) if method.kind == MethodDefinitionKind::Constructor => Some((method.value.span.start, method.value.span.end)),
                            _ => None,
                        });
                        self.catalog.coverage.classes.push((class.span.start, class.span.end, constructor));
                    }
                    AstKind::Function(function) => {
                        let expression = function.r#type != FunctionType::FunctionDeclaration;
                        let (body, reason) =
                            match super::emit_function(function, expression, self.scopes) {
                                Ok(body) => (Some(body), "selection context"),
                                Err(reason) => (None, reason),
                            };
                        let (body, reason) = if body.is_some() && self.has_native_site(function.span) {
                            (None, "native template-site identity")
                        } else { (body, reason) };
                        let index = self.catalog.rows.len();
                        self.catalog.by_end.entry(function.span.end).or_default().push(index);
                        self.catalog.rows.push(Row {
                            start: function.span.start,
                            end: function.span.end,
                            body,
                            reason,
                            details: self.census.then(|| super::census::function(function, self.scopes)),
                        });
                    }
                    AstKind::ArrowFunctionExpression(function) => {
                        let (body, reason) = match super::emit_arrow(function, self.scopes) {
                            Ok(body) => (Some(body), "selection context"),
                            Err(reason) => (None, reason),
                        };
                        let (body, reason) = if body.is_some() && self.has_native_site(function.span) {
                            (None, "native template-site identity")
                        } else { (body, reason) };
                        let index = self.catalog.rows.len();
                        self.catalog.by_end.entry(function.span.end).or_default().push(index);
                        self.catalog.rows.push(Row {
                            start: function.span.start,
                            end: function.span.end,
                            body,
                            reason,
                            details: self.census.then(|| super::census::arrow(function, self.scopes)),
                        });
                    }
                    _ => {}
                }
            }
        }
        Collect {
            catalog: &mut result,
            scopes,
            census: std::env::var_os("FERROSCRIPT_TIER_CENSUS").is_some(),
            native_sites: &sites.0,
        }
        .visit_program(&parsed.program);
        result.coverage.functions = result.rows.len();
        // Semantic diagnostics never replace Boa's existing early errors.
        // If the parsers disagree, retain the eager general fallback.
        if result.coverage.diagnostics != 0 {
            for row in &mut result.rows {
                row.body = None;
                row.reason = "oxc semantic diagnostic";
            }
        }
        result
    }
    pub fn take(&mut self, start: u32, end: u32) -> Option<Body> {
        let index = self.by_end.get(&end)?.iter().copied()
            .filter(|&index| self.rows[index].start >= start)
            .min_by_key(|&index| self.rows[index].start - start)?;
        let row = &mut self.rows[index];
        // Methods may include their property name in Boa's source span; their
        // function node can start at the parameter list in oxc. End is unique
        // among ordinary function bodies. Reject ranges that do not enclose it.
        if row.start < start || row.end != end {
            return None;
        }

        let body = row.body.take()?;
        self.coverage.selected.insert((start, end), (row.start, row.end));
        Some(body)
    }
    pub fn finish(mut self) -> Coverage {
        // Store compact source metadata for an exact post-lowering census.
        self.coverage.emitted.clear();
        for row in self.rows {
            self.coverage.emitted.push((row.start, row.end, row.reason));
            if let Some(mut details) = row.details {
                if row.reason == "native template-site identity" { details.blockers.insert(row.reason, 1); }
                self.coverage.census.push(CensusRow { start: row.start, end: row.end, interpreted: false, reason: row.reason, details });
            }
        }
        self.coverage
    }
}
impl Coverage {
    pub fn finish(&mut self, interpreted_spans: &HashSet<(u32, u32)>, start: u32, end: u32) {
        let interpreted: HashSet<_> = interpreted_spans.iter().filter_map(|span| self.selected.get(span).copied()).collect();
        self.selected.clear();
        self.functions = 0;
        self.interpreted = 0;
        self.reasons.clear();
        for &(left, right, reason) in &self.emitted {
            if left < start || right > end {
                continue;
            }
            self.functions += 1;
            if interpreted.contains(&(left, right)) {
                self.interpreted += 1;
            } else {
                *self.reasons.entry(reason).or_default() += 1;
            }
        }
        self.eager = self.functions - self.interpreted;
        for row in &mut self.census {
            row.interpreted = interpreted.contains(&(row.start, row.end));
            if !row.interpreted && self.classes.iter().any(|(_, _, constructor)| *constructor == Some((row.start, row.end))) {
                row.details.blockers.insert("class constructor context", 1);
            }
        }
        self.emitted.clear();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scope_parameter_count_does_not_narrow_to_a_register_index() {
        // The old register plan rejected these before the u16 count could
        // overflow. Scope storage must keep the u32 header/JSArgs count.
        let mut source = String::from("function many(");
        for index in 0..65_536 {
            if index != 0 { source.push(','); }
            source.push_str(&format!("p{index}"));
        }
        source.push_str(") { return p65535; }");
        let mut catalog = super::Catalog::parse(&source);
        let body = catalog.take(0, source.len() as u32).expect("large Scope body");
        assert!(body.own_scope);
        assert_eq!(body.parameters, 65_536);
        assert_eq!(body.scope_keys.len(), 65_536);
        assert_eq!(body.registers, 0);
    }
}
