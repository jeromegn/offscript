//! One parser/scope lifetime per classic script. No AST mirror survives emission.
use super::Body;
use oxc_ast::{AstKind, ast::*};
use oxc_ast_visit::Visit;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) struct Catalog {
    early_error: Option<String>,
    lowering_error: Option<anyhow::Error>,
    pub(crate) functions: crate::function_catalog::FunctionCatalog,
    rows: Vec<Row>,
    by_end: HashMap<u32, Vec<usize>>,
    pub coverage: Coverage,
    summaries: Vec<super::prepare::Summary>,
    pub predeclared: Vec<ferroscript_interner::Sym>,
    #[cfg(test)]
    pub retain_witnesses: bool,
    pub source_index: Option<crate::lazy::SourceIndex>,
    plans: HashMap<jawsm::lazy::BodyKey, super::prepare::SelectionPlan>,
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
    pub boa_elided_functions: usize,
    pub boa_elided_source_bytes: usize,
    pub boa_summary_bytes: usize,
    pub boa_selection_plans: usize,
    pub interpreted: usize,
    pub deferred_emission: usize,
    pub deferred_eligible: usize,
    pub deferred_guards: BTreeMap<&'static str, usize>,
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
    pub(crate) fn validate(&self) -> anyhow::Result<()> {
        match &self.early_error {
            Some(error) => anyhow::bail!("{error}"),
            None => Ok(()),
        }
    }
    /// Capability diagnostics from the already validated oxc tree. The happy
    /// path retains no message, AST, interner, or second syntax walk in Boa.
    pub(crate) fn check_lowering(&self) -> anyhow::Result<()> {
        match &self.lowering_error {
            Some(error) => anyhow::bail!("{error}"),
            None => Ok(()),
        }
    }
    pub fn parse(source: &str) -> Self {
        Self::parse_with_summaries(source, false, Default::default())
    }
    pub fn prepare(source: &str) -> Self {
        Self::parse_with_summaries(source, true, Default::default())
    }
    pub(crate) fn direct_eval(source: &str, context: crate::early_errors::Context<'_>) -> Self {
        Self::parse_with_summaries(source, false, context)
    }
    fn parse_with_summaries(source: &str, summarize: bool, context: crate::early_errors::Context<'_>) -> Self {
        // Return the parse arena first, so semantic reuse sees its capacity budget.
        let scoping;
        let allocator = crate::preparation_memory::Arena::new();
        let parsed = crate::timings::time("oxc parse", ||
            oxc_parser::Parser::new(&allocator, source, oxc_span::SourceType::script())
                .with_options(crate::early_errors::options(context)).parse());
        let mut result = Self {
            early_error: None,
            lowering_error: None,
            functions: Default::default(),
            rows: Vec::new(),
            by_end: HashMap::new(),
            coverage: Coverage::default(),
            summaries: Vec::new(),
            predeclared: Vec::new(),
            plans: HashMap::new(),
            source_index: None,
            #[cfg(test)]
            retain_witnesses: false,
        };
        if !parsed.diagnostics.is_empty() {
            result.early_error = Some(crate::early_errors::diagnostic(source, &parsed.diagnostics[0]));
            result.coverage.diagnostics = parsed.diagnostics.len();
            return result;
        }
        // Compiler mode does not retain an AstNodes mirror or CFG/JSDoc tables.
        let semantic = crate::timings::time("oxc scopes", || crate::early_errors::semantics(context).with_reusable_scoping(crate::preparation_memory::scoping(source.len())).with_stats(crate::early_errors::capacity_stats(source, &allocator, parsed.semantic_identifiers)).build(&parsed.program));
        if let Some(error) = semantic.diagnostics.first() {
            result.early_error = Some(crate::early_errors::diagnostic(source, error));
            result.coverage.diagnostics = semantic.diagnostics.len();
            return result;
        }
        scoping = crate::preparation_memory::Scopes::new(semantic.semantic.into_scoping());
        let scopes = &*scoping;
        if let Some(error) = crate::early_errors::contextual_error(&parsed.program, scopes, context) {
            result.early_error = Some(error);
            result.coverage.diagnostics = 1;
            return result;
        }
        result.lowering_error = crate::syntax_support::check_oxc(&parsed.program, true).err();
        result.coverage.scopes = scopes.scopes_len();
        result.coverage.symbols = scopes.symbols_len();
        result.coverage.references = scopes.references_len();
        result.coverage.diagnostics = semantic.diagnostics.len();
        let mut field_captures = crate::timings::time("oxc function catalog", || crate::function_catalog::FunctionCatalog::build(source, &parsed.program, scopes));
        field_captures.inherit_context(context);
        enum Pending<'a> { Function(&'a Function<'a>, Option<u32>), Arrow(&'a ArrowFunctionExpression<'a>) }
        struct Collect<'s, 'a> {
            catalog: &'s mut Catalog,
            scopes: &'s oxc_semantic::Scoping,
            field_captures: &'s super::islands::Captures,
            census: bool,
            constructors: HashMap<u32, u8>,
            constructor_fields: HashSet<u32>,
            methods: HashMap<u32, u32>,
            blocked: usize,
            summarize: bool,
            pending: Vec<(usize, Pending<'a>)>,
        }
        impl<'a> Visit<'a> for Collect<'_, 'a> {
            fn enter_node(&mut self, node: AstKind<'a>) {
                match node {
                    AstKind::PropertyDefinition(_) | AstKind::StaticBlock(_) | AstKind::WithStatement(_) => { self.blocked += 1; }
                    AstKind::MethodDefinition(method) if self.summarize => { self.methods.insert(method.value.span.end, method.span.start); }
                    AstKind::ObjectProperty(property) if self.summarize && (property.method || property.kind != PropertyKind::Init) => {
                        if let Expression::FunctionExpression(function) = &property.value { self.methods.insert(function.span.end, property.span.start); }
                    }
                    AstKind::Class(class) => {
                        let constructor = class.body.body.iter().find_map(|element| match element {
                            ClassElement::MethodDefinition(method) if method.kind == MethodDefinitionKind::Constructor => Some((method.value.span.start, method.value.span.end)),
                            _ => None,
                        });
                        if let Some((_, end)) = constructor {
                            self.constructors.insert(end, if class.heritage.is_some() { 2 } else { 1 });
                            if class.body.body.iter().any(|element| matches!(element, ClassElement::PropertyDefinition(_))) { self.constructor_fields.insert(end); }
                        }
                        if self.census { self.catalog.coverage.classes.push((class.span.start, class.span.end, constructor)); }
                    }
                    AstKind::Function(function) => {
                        let expression = function.r#type != FunctionType::FunctionDeclaration;
                        let constructor = self.constructors.get(&function.span.end).copied().unwrap_or(0);
                        let constructor_fields = constructor == 1 && self.constructor_fields.contains(&function.span.end);
                        let mut deferred_guard = None;
                        let (body, reason) =
                            match super::deferred::function(function, self.scopes, self.field_captures, constructor, constructor_fields)
                                .map(Ok).unwrap_or_else(|guard| { deferred_guard = Some(guard); super::emit_function(function, expression, self.scopes, self.field_captures, constructor, false) }) {
                                Ok(body) => (Some(body), "selection context"),
                                Err(reason) => (None, reason),
                            };
                        if let Some(guard) = deferred_guard { *self.catalog.coverage.deferred_guards.entry(guard).or_default() += 1; }
                        else { self.catalog.coverage.deferred_eligible += 1; }
                        let index = self.catalog.rows.len();
                        if self.summarize && self.blocked == 0 && body.as_ref().is_some_and(|body| super::prepare::Summary::function_possible(function, body)) {
                            self.pending.push((index, Pending::Function(function, self.methods.get(&function.span.end).copied())));
                        }
                        self.catalog.by_end.entry(function.span.end).or_default().push(index);
                        self.catalog.rows.push(Row {
                            start: function.span.start,
                            end: function.span.end,
                            body,
                            reason,
                            details: self.census.then(|| super::census::function(function, self.scopes, self.field_captures)),
                        });
                    }
                    AstKind::ArrowFunctionExpression(function) => {
                        let mut deferred_guard = None;
                        let (body, reason) = match super::deferred::arrow(function, self.scopes, self.field_captures).map(Ok).unwrap_or_else(|guard| { deferred_guard = Some(guard); super::emit_arrow(function, self.scopes, self.field_captures, false) }) {
                            Ok(body) => (Some(body), "selection context"),
                            Err(reason) => (None, reason),
                        };
                        if let Some(guard) = deferred_guard { *self.catalog.coverage.deferred_guards.entry(guard).or_default() += 1; }
                        else { self.catalog.coverage.deferred_eligible += 1; }
                        let index = self.catalog.rows.len();
                        if self.summarize && self.blocked == 0 && body.as_ref().is_some_and(|body| super::prepare::Summary::arrow_possible(function, body)) {
                            self.pending.push((index, Pending::Arrow(function)));
                        }
                        self.catalog.by_end.entry(function.span.end).or_default().push(index);
                        self.catalog.rows.push(Row {
                            start: function.span.start,
                            end: function.span.end,
                            body,
                            reason,
                            details: self.census.then(|| super::census::arrow(function, self.scopes, self.field_captures)),
                        });
                    }
                    _ => {}
                }
            }
            fn leave_node(&mut self, node: AstKind<'a>) {
                if matches!(node, AstKind::PropertyDefinition(_) | AstKind::StaticBlock(_) | AstKind::WithStatement(_)) { self.blocked -= 1; }
            }
        }
        let mut collect = Collect {
            catalog: &mut result,
            scopes,
            field_captures: &field_captures,
            census: std::env::var_os("FERROSCRIPT_TIER_CENSUS").is_some(),
            constructors: HashMap::new(),
            constructor_fields: HashSet::new(),
            methods: HashMap::new(),
            blocked: 0,
            summarize,
            pending: Vec::new(),
        };
        crate::timings::time("oxc bytecode", || collect.visit_program(&parsed.program));
        let pending = std::mem::take(&mut collect.pending);
        drop(collect);
        // Function ranges are source ordered. Their union is an upper bound
        // on omitted interiors, so reject sparse callbacks before facts walks,
        // strings or synthetic binding trees can be allocated.
        let (mut covered, mut end) = (0usize, 0u32);
        for &(index, _) in &pending {
            let row = &result.rows[index];
            covered += row.end.saturating_sub(row.start.max(end)) as usize;
            end = end.max(row.end);
        }
        if covered >= source.len() / 8 {
            crate::timings::time("oxc preparation facts", || {
                for (index, node) in pending {
                    let body = result.rows[index].body.as_ref().expect("emitted body");
                    let summary = match node {
                        Pending::Function(function, method) => super::prepare::Summary::function(function, body, scopes, &field_captures, method),
                        Pending::Arrow(function) => super::prepare::Summary::arrow(function, body, scopes, &field_captures),
                    };
                    if let Some(summary) = summary { result.summaries.push(summary); }
                }
            });
        }
        result.coverage.functions = result.rows.len();
        result.functions = field_captures;
        // Semantic diagnostics never replace Boa's existing early errors.
        // If the parsers disagree, retain the eager general fallback.
        if result.coverage.diagnostics != 0 {
            result.summaries.clear();
            for row in &mut result.rows {
                row.body = None;
                row.reason = "oxc semantic diagnostic";
            }
        }
        result
    }
    pub fn prepare_shell(&mut self, source: &str, options: &crate::lazy::LazyOptions, script: usize) -> Option<super::prepare::Shell> {
        if script < options.eager_prefix || options.eager_scripts.as_ref().is_some_and(|set| set.contains(&script))
            || options.eager.is_some() || options.eager_profile.is_some()
        { self.summaries = Vec::new(); }
        self.summaries.retain(|summary| (summary.end - summary.start) as usize >= options.min_bytes);
        let interpreted = self.summaries.iter().map(super::prepare::Summary::scope).collect();
        for summary in &mut self.summaries { summary.resolve_captures(&interpreted); }
        // A factory can be reconstructed only when every creation child has a
        // complete oxc header/body plan under this policy. Native children keep
        // their enclosing source range until the native-island plan owns it.
        self.summaries.sort_unstable_by_key(|summary| summary.end - summary.start);
        let mut valid = HashSet::new();
        for summary in &mut self.summaries {
            let complete = summary.children().iter().all(|range| valid.contains(range));
            summary.resolve_children(complete);
            if summary.synthesizable() { valid.insert((summary.start, summary.end)); }
        }
        if self.summaries.is_empty() { return None; }
        // Building a shell and its position index scans the complete source.
        // A large JSON payload with a few tiny callbacks cannot repay that
        // fixed work. Keep the original parse when bodies cover under 1/8 of
        // the source; selection/emission still use the existing oxc catalog.
        self.summaries.sort_unstable_by_key(|summary| summary.start);
        let summaries: Vec<_> = self.summaries.iter().collect();
        let omitted = super::prepare::outer(&summaries).iter().map(|summary| summary.bytes()).sum::<usize>();
        if omitted < source.len() / 8 {
            self.summaries = Vec::new();
            return None;
        }
        self.coverage.boa_summary_bytes = self.summaries.capacity() * std::mem::size_of::<super::prepare::Summary>()
            + self.summaries.iter().map(super::prepare::Summary::buffers).sum::<usize>();
        let shell = super::prepare::shell(source, &summaries);
        self.coverage.boa_elided_source_bytes = shell.omitted_bytes;
        Some(shell)
    }
    pub fn discard_summaries(&mut self) {
        self.summaries = Vec::new();
        self.predeclared.clear();
        self.plans.clear();
        self.source_index = None;
        self.coverage.boa_selection_plans = 0;
        self.coverage.boa_elided_source_bytes = 0;
        self.coverage.boa_elided_functions = 0;
    }
    pub fn restore_shell(&mut self, script: &mut boa_ast::Script, index: Option<crate::lazy::SourceIndex>, interner: &mut ferroscript_interner::Interner, script_index: u32) -> HashSet<jawsm::lazy::BodyKey> {
        if self.summaries.is_empty() { return HashSet::new(); }
        let summaries: Vec<_> = self.summaries.iter().collect();
        let compact = true;
        #[cfg(test)] let compact = !self.retain_witnesses;
        let (bodies, names, plans) = super::prepare::restore(script, index.as_ref().expect("prepared source index"), &summaries, interner, script_index, compact);
        self.coverage.boa_elided_functions = bodies.len();
        self.predeclared = names;
        self.coverage.boa_selection_plans = plans.len();
        self.plans = plans;
        self.source_index = index;
        // All name strings and summary vectors are preparation-only metadata.
        self.summaries = Vec::new();
        bodies
    }
    #[cfg(test)]
    pub fn discard_plans(&mut self) { self.plans.clear(); }
    pub fn plan(&self, key: jawsm::lazy::BodyKey) -> Option<&super::prepare::SelectionPlan> {
        self.plans.get(&key)
    }
    pub fn take_plan(&mut self, key: jawsm::lazy::BodyKey) -> Option<super::prepare::SelectionPlan> {
        self.plans.remove(&key)
    }
    /// Function identity is preorder plus one (zero is the script). Bytecode
    /// rows and the lazy-emission lane's records are views of this stencil.
    pub(crate) fn function_record(&self, start: u32, end: u32) -> Option<&crate::function_catalog::Function> {
        let index = self.row_index(start, end)?;
        self.functions.functions.get(index + 1)
    }
    fn row_index(&self, start: u32, end: u32) -> Option<usize> {
        self.by_end.get(&end)?.iter().copied()
            .filter(|&index| self.rows[index].start >= start)
            .min_by_key(|&index| self.rows[index].start - start)
    }
    pub fn take(&mut self, start: u32, end: u32) -> Option<Body> {
        let index = self.row_index(start, end)?;
        let row = &mut self.rows[index];
        // Methods may include their property name in Boa's source span; their
        // function node can start at the parameter list in oxc. End is unique
        // among ordinary function bodies. Reject ranges that do not enclose it.
        if row.start < start || row.end != end {
            return None;
        }

        let body = row.body.take()?;
        self.coverage.deferred_emission += usize::from(body.deferred.is_some());
        self.coverage.selected.insert((start, end), (row.start, row.end));
        Some(body)
    }
    pub fn finish(mut self) -> Coverage {
        // Store compact source metadata for an exact post-lowering census.
        self.coverage.emitted.clear();
        for row in self.rows {
            self.coverage.emitted.push((row.start, row.end, row.reason));
            if let Some(mut details) = row.details {
                if matches!(row.reason, "native template-site identity" | "pattern context" | "special lexical binding" | "native island tail call" | "parameter environment" | "class named pattern context" | "constructor island context") { details.blockers.insert(row.reason, 1); }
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
    fn bootstrap_sized_captures_do_not_consume_temporary_registers() {
        let source = include_str!("../../tests/js/tier0-outer-scope.js");
        let start = source.find("function largeCaptured").unwrap();
        let end = source[..source.find("\nvar saved;").unwrap()].trim_end().len();
        let mut catalog = super::Catalog::parse(source);
        let body = catalog.take(start as u32, end as u32).expect("bootstrap-sized factory selected");
        assert!(body.own_scope);
        assert_eq!(body.scope_keys.len(), 6_548);
        assert!(body.registers < 16, "only expression temporaries are roots");
        assert_eq!(body.release.iter().filter(|&&release| !release).count(), 6_547);
    }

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
