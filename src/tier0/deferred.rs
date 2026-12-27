//! First-call emission for bodies with a compact native creation plan.
//! Validated scope packets or eager syntax supply cross-function storage.
use super::*;
use jawsm::lazy::LazyKind;
use oxc_ast::AstKind;
use oxc_ast_visit::{Visit, walk};
mod plan;
pub(crate) use plan::CreationPlan;

pub(crate) const FLAG: u32 = 1 << 31;
// Bound synchronous host work and its stack. Large factories and contextual
// native islands keep the existing preparation path.
const MAX_SOURCE: u32 = 32 * 1024;

#[derive(Default)]
struct Scan<'a, const SUMMARY: bool = false> {
    facts: Option<ScratchFacts<'a>>,
    private_name: Option<&'a str>,
    blocked: Option<&'static str>,
    nodes: usize,
    depth: usize,
    children: usize,
    complex_layout: bool,
    statement_depth: usize,
    root_lexical: Option<u32>,
}
struct ScratchFacts<'a> {
    references: Vec<&'a IdentifierReference<'a>>,
    names: foldhash::HashMap<&'a str, oxc_span::Span>,
    utf16: bool,
    this: bool,
    new_target: bool,
    children: Vec<ScratchNode<'a>>,
}
#[derive(Clone, Copy)]
enum ScratchNode<'a> { Function(&'a Function<'a>), Arrow(&'a ArrowFunctionExpression<'a>) }
struct Nesting {
    depth: usize,
    max: usize,
    contextual: bool,
}
impl<'a> Visit<'a> for Nesting {
    fn enter_node(&mut self, node: AstKind<'a>) {
        self.contextual |= matches!(node, AstKind::PrivateIdentifier(_) | AstKind::Super(_));
        self.depth += 1;
        self.max = self.max.max(self.depth);
    }
    fn leave_node(&mut self, _: AstKind<'a>) {
        self.depth -= 1;
    }
}
impl<'a, const SUMMARY: bool> Visit<'a> for Scan<'a, SUMMARY> {
    fn enter_node(&mut self, node: AstKind<'a>) {
        // Assignment targets and property keys do not always pass through
        // visit_expression. Inspect their shared node kinds as well.
        if matches!(node,
            AstKind::PrivateIdentifier(_) | AstKind::Super(_)
                | AstKind::BigIntLiteral(_) | AstKind::ImportMeta(_)
                | AstKind::DebuggerStatement(_)
        ) {
            self.blocked.get_or_insert("contextual/unsupported node");
        }
        self.nodes += 1;
        self.depth += 1;
        if self.depth > 96 { self.blocked.get_or_insert("AST depth limit"); }
    }
    fn leave_node(&mut self, _: AstKind<'a>) {
        self.depth -= 1;
    }
    fn visit_function(&mut self, f: &Function<'a>, flags: oxc_syntax::scope::ScopeFlags) {
        if self.blocked.is_some() { return; }
        self.children += 1;
        if f.generator || f.r#async { self.blocked.get_or_insert("suspending child"); return; }
        if SUMMARY {
            let f = self.alloc(f);
            self.facts.as_mut().unwrap().children.push(ScratchNode::Function(f));
            return;
        }
        let mut nesting = Nesting {
            depth: self.depth,
            max: self.depth,
            contextual: false,
        };
        walk::walk_function(&mut nesting, f, flags);
        if nesting.contextual { self.blocked.get_or_insert("nested private/super context"); }
        if nesting.max > 96 { self.blocked.get_or_insert("AST depth limit"); }
    }
    fn visit_arrow_function_expression(&mut self, f: &ArrowFunctionExpression<'a>) {
        if self.blocked.is_some() { return; }
        self.children += 1;
        if f.r#async { self.blocked.get_or_insert("suspending child"); return; }
        if SUMMARY {
            let f = self.alloc(f);
            self.facts.as_mut().unwrap().children.push(ScratchNode::Arrow(f));
            return;
        }
        let mut nesting = Nesting {
            depth: self.depth,
            max: self.depth,
            contextual: false,
        };
        walk::walk_arrow_function_expression(&mut nesting, f);
        if nesting.contextual { self.blocked.get_or_insert("nested private/super context"); }
        if nesting.max > 96 { self.blocked.get_or_insert("AST depth limit"); }
    }
    fn visit_class(&mut self, _: &Class<'a>) {
        self.blocked.get_or_insert("class context");
    }
    fn visit_object_property(&mut self, p: &ObjectProperty<'a>) {
        // A method's creation range and home object come from its key. Until
        // child records carry that context, keep the enclosing syntax intact.
        if SUMMARY && (p.method || p.kind != PropertyKind::Init) {
            self.blocked.get_or_insert("method creation context");
            return;
        }
        walk::walk_object_property(self, p);
    }
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if self.blocked.is_some() { return; }
        if islands::expression_kind(expression).is_some() {
            self.blocked.get_or_insert("native island");
            return;
        }
        if matches!(
            expression,
            Expression::Super(_)
                | Expression::PrivateFieldExpression(_)
                | Expression::PrivateInExpression(_)
        ) {
            self.blocked.get_or_insert("private/super context");
            return;
        }
        walk::walk_expression(self, expression);
    }
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        if id.name == "arguments" || id.name == "eval" { self.blocked.get_or_insert("special binding"); }
    }
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        if SUMMARY { let id = self.alloc(id); self.facts.as_mut().unwrap().references.push(id); }
        // Direct eval can capture otherwise unobserved parent bindings.
        if id.name == "eval" { self.blocked.get_or_insert("eval reference"); }
        if Some(id.name.as_str()) == self.private_name { self.blocked.get_or_insert("named expression binding"); }
    }
    fn visit_identifier_name(&mut self, id: &IdentifierName<'a>) {
        if SUMMARY { self.facts.as_mut().unwrap().names.insert(id.name.as_str(), id.span); }
    }
    fn visit_property_key(&mut self, key: &PropertyKey<'a>) {
        if SUMMARY && let PropertyKey::StringLiteral(literal) = key {
            let facts = self.facts.as_mut().unwrap();
            if let Some(name) = literal.value.as_str() { facts.names.insert(name, literal.span); }
            else { facts.utf16 = true; }
        }
        walk::walk_property_key(self, key);
    }
    fn visit_binary_expression(&mut self, e: &BinaryExpression<'a>) {
        if SUMMARY && e.operator == oxc_syntax::operator::BinaryOperator::In {
            if let Expression::StringLiteral(literal) = &e.left {
                let facts = self.facts.as_mut().unwrap();
                if let Some(name) = literal.value.as_str() { facts.names.insert(name, literal.span); }
                else { facts.utf16 = true; }
            }
        }
        walk::walk_binary_expression(self, e);
    }
    fn visit_this_expression(&mut self, _: &ThisExpression) {
        if SUMMARY { self.facts.as_mut().unwrap().this = true; }
    }
    fn visit_new_target(&mut self, _: &NewTarget) {
        if SUMMARY { self.facts.as_mut().unwrap().new_target = true; }
    }
    fn visit_variable_declaration(&mut self, v: &VariableDeclaration<'a>) {
        // For-head declarations also need the resource-owner layout.
        if matches!(v.kind, VariableDeclarationKind::Using | VariableDeclarationKind::AwaitUsing) {
            self.blocked.get_or_insert("resource binding");
        }
        self.complex_layout |= (v.kind != VariableDeclarationKind::Var && self.root_lexical != Some(v.span.start))
            || v.declarations
                .iter()
                .any(|d| !matches!(d.id, BindingPattern::BindingIdentifier(_)));
        walk::walk_variable_declaration(self, v);
    }
    fn visit_catch_clause(&mut self, c: &CatchClause<'a>) {
        self.complex_layout |= c.param.is_some();
        walk::walk_catch_clause(self, c);
    }
    fn visit_statement(&mut self, statement: &Statement<'a>) {
        if self.blocked.is_some() { return; }
        // A for-head declaration has the same statement depth as a root
        // declaration, but creates a loop environment absent from this plan.
        self.root_lexical = match statement {
            Statement::VariableDeclaration(v) if self.statement_depth == 0 => Some(v.span.start),
            _ => None,
        };
        if matches!(statement, Statement::FunctionDeclaration(_)) && self.statement_depth != 0 {
            self.blocked.get_or_insert("block function declaration");
            return;
        }
        if islands::statement_kind(statement).is_some()
            || matches!(statement, Statement::WithStatement(_))
        {
            self.blocked.get_or_insert("native statement/with");
            return;
        }
        self.statement_depth += 1;
        walk::walk_statement(self, statement);
        self.statement_depth -= 1;
    }
}

fn scan<'a>(
    span: oxc_span::Span,
    params: &'a FormalParameters<'a>,
    body: Option<&'a FunctionBody<'a>>,
    expression: Option<&'a Expression<'a>>,
    private_name: Option<&'a str>,
) -> std::result::Result<Scan<'a>, &'static str> {
    scan_facts::<false>(span, params, body, expression, private_name, None)
}
fn scan_facts<'a, const SUMMARY: bool>(
    span: oxc_span::Span,
    params: &'a FormalParameters<'a>,
    body: Option<&'a FunctionBody<'a>>,
    expression: Option<&'a Expression<'a>>,
    private_name: Option<&'a str>,
    facts: Option<ScratchFacts<'a>>,
) -> std::result::Result<Scan<'a, SUMMARY>, &'static str> {
    if span.size() > MAX_SOURCE {
        return Err("source size limit");
    }
    let mut scan = Scan { private_name, facts, ..Scan::default() };
    // Keep the common duplicate check allocation-free and bounded. Larger
    // signatures use ordinary eager eligibility/emission, not a native stub.
    if params.items.len() > 32 { return Err("parameter count limit"); }
    for (index, param) in params.items.iter().enumerate() {
        if let BindingPattern::BindingIdentifier(id) = &param.pattern {
            if params.items[..index].iter().any(|previous| matches!(
                    &previous.pattern, BindingPattern::BindingIdentifier(previous)
                        if previous.name == id.name
            )) {
                return Err("duplicate parameter");
            }
        }
    }
    scan.visit_formal_parameters(params);
    if let Some(reason) = scan.blocked { return Err(reason); }
    if let Some(body) = body {
        scan.visit_function_body(body);
    }
    if let Some(expression) = expression {
        scan.visit_expression(expression);
    }
    match scan.blocked { Some(reason) => Err(reason), None => Ok(scan) }
}

/// A deferred method range includes its creation key. Keep keys requiring
/// an enclosing execution context on the eager bytecode path. No source copy
/// or speculative range parse is needed during preparation.
pub(super) fn standalone_key(key: &Expression<'_>) -> bool {
    struct Key(bool);
    impl<'a> Visit<'a> for Key {
        fn enter_node(&mut self, node: AstKind<'a>) {
            if matches!(node, AstKind::YieldExpression(_) | AstKind::AwaitExpression(_)
                | AstKind::Super(_) | AstKind::NewTarget(_) | AstKind::PrivateIdentifier(_)) {
                self.0 = false;
            }
        }
    }
    let mut scan = Key(true);
    scan.visit_expression(key);
    scan.0
}

fn non_simple(params: &FormalParameters<'_>) -> bool {
    params.rest.is_some()
        || params.items.iter().any(|p| {
            p.initializer.is_some() || !matches!(p.pattern, BindingPattern::BindingIdentifier(_))
        })
}

/// Leaf headers need no symbolic operands or creation/layout vectors. Keep
/// them compact until placement rather than moving a full Body through maps.
#[derive(Clone, Copy)]
pub(crate) struct Leaf {
    pub arrow: bool,
    pub suspension: u8,
    pub constructor: u8,
    pub estimated: usize,
    pub shareable: bool,
}
pub(crate) enum PreparedBody {
    Leaf(Leaf),
    Plan(Box<CreationPlan>),
    Full(Box<Body>),
}
impl PreparedBody {
    pub fn full(&self) -> Option<&Body> {
        match self { Self::Full(body) => Some(body), Self::Leaf(_) | Self::Plan(_) => None }
    }
    pub fn full_mut(&mut self) -> Option<&mut Body> {
        match self { Self::Full(body) => Some(body), Self::Leaf(_) | Self::Plan(_) => None }
    }
    pub fn deferred(&self) -> bool {
        match self { Self::Leaf(_) | Self::Plan(_) => true, Self::Full(body) => body.deferred.is_some() }
    }
    pub fn children(&self, mut visit: impl FnMut(u32, u32)) {
        match self {
            Self::Leaf(_) => {},
            Self::Plan(plan) => for span in &plan.children { visit(span.start, span.end); },
            Self::Full(body) => for child in &body.creations { visit(child.start, child.end); },
        }
    }
    pub fn expand_plan(&mut self) {
        if let Self::Plan(plan) = self {
            let leaf = plan.leaf;
            let Self::Plan(plan) = std::mem::replace(self, Self::Leaf(leaf)) else { unreachable!() };
            *self = Self::Full(Box::new(plan.into_body()));
        }
    }
    pub fn into_body(self) -> Body {
        match self {
            Self::Full(body) => *body,
            Self::Plan(plan) => plan.into_body(),
            Self::Leaf(leaf) => Body {
                code: leaf.header(), arrow: leaf.arrow, suspension: leaf.suspension,
                constructor: leaf.constructor, deferred: Some(leaf.estimated),
                ..Body::default()
            },
        }
    }
}
impl From<Body> for PreparedBody {
    fn from(body: Body) -> Self { Self::Full(Box::new(body)) }
}
impl Leaf {
    fn header(self) -> Vec<u8> {
        let mut code = vec![0; 36];
        // Zero is an address, not the absent-table sentinel.
        code[32..36].fill(255);
        code
    }
    pub fn write(self, code: &mut [u8], candidate: u32, threshold: u32, at: usize, lexical: bool) {
        debug_assert_eq!(code.len(), 36);
        code[32..36].fill(255);
        code[12..16].copy_from_slice(&threshold.to_le_bytes());
        code[16..20].copy_from_slice(&candidate.to_le_bytes());
        let flags = FLAG | (u32::from(lexical) << 12) | (u32::from(self.arrow) << 2)
            | (u32::from(self.suspension) << 8) | (u32::from(self.constructor != 0) << 7);
        code[20..24].copy_from_slice(&flags.to_le_bytes());
        code[24..28].copy_from_slice(&((at + 36) as u32).to_le_bytes());
    }
}
pub(super) fn function_plan<'a>(f: &'a Function<'a>, scopes: &oxc_semantic::Scoping, fields: &islands::Captures, constructor: u8, constructor_fields: bool) -> std::result::Result<PreparedBody, &'static str> {
    function_plan_scoped(f, &super::EmissionScopes::full(scopes, fields), fields, constructor, constructor_fields)
}
pub(super) fn function_plan_scoped<'a>(
    f: &'a Function<'a>,
    scopes: &super::EmissionScopes<'_>,
    fields: &islands::Captures,
    constructor: u8,
    constructor_fields: bool,
) -> std::result::Result<PreparedBody, &'static str> {
    if constructor == 2 || constructor_fields {
        return Err("constructor fields/derived context");
    }
    let private_name = if f.r#type != FunctionType::FunctionDeclaration {
        f.id.as_ref().map(|id| id.name.as_str())
    } else { None };
    let estimated = scan(f.span, &f.params, f.body.as_deref(), None, private_name)?;
    let leaf = Leaf { arrow: false, suspension: u8::from(f.generator) | (u8::from(f.r#async) << 1), constructor, estimated: estimated.nodes * 8, shareable: false };
    if estimated.children != 0 {
        if constructor != 0 { return Err("constructor creation plan"); }
        if estimated.complex_layout { return Err("nested lexical/pattern layout"); }
        if non_simple(&f.params) { return Err("nested non-simple parameters"); }
        if !fields.compact_creation_plans {
            let mut body = super::emit_function_scoped(f, !f.is_declaration(), scopes, fields, constructor, true)
                .map_err(|_| "native creation plan")?;
            // `scan` and the checks above admit only layouts whose children
            // are all created in the body's own Scope (`Body::flat_plan`).
            body.flat_plan = true;
            body.deferred = Some(estimated.nodes * 8);
            return Ok(body.into());
        }
        let plan = CreationPlan::from_scopes(leaf, f.span, &f.params, f.body.as_deref(), None,
            f.scope_id.get().ok_or("missing function scope")?, scopes, fields, None).ok_or("native creation plan")?;
        return Ok(PreparedBody::Plan(Box::new(plan)));
    }
    // These anonymous bodies cannot observe their declaration environment or
    // expose a running frame. Exact source text and strictness can share an
    // immutable descriptor/header; each evaluation still creates a Function.
    let shareable = shareable_leaf(f, constructor);
    Ok(PreparedBody::Leaf(Leaf { shareable, ..leaf }))
}

/// Scratch subtrees use the deferred grammar guards, with one root binding
/// environment per function. Nested lexical environments keep eager syntax.
pub(super) struct ScratchBody<'a> {
    node: ScratchNode<'a>,
    scanned: Scan<'a, true>,
    children: Vec<ScratchBody<'a>>,
}
pub(super) fn scratch_function<'a>(f: &'a Function<'a>) -> Option<ScratchBody<'a>> {
    scratch_node(ScratchNode::Function(f))
}
pub(super) fn scratch_arrow<'a>(f: &'a ArrowFunctionExpression<'a>) -> Option<ScratchBody<'a>> {
    scratch_node(ScratchNode::Arrow(f))
}
fn scratch_node(node: ScratchNode<'_>) -> Option<ScratchBody<'_>> {
    scratch_node_depth(node, 0)
}
fn scratch_node_depth(node: ScratchNode<'_>, depth: usize) -> Option<ScratchBody<'_>> {
    if depth > 64 { return None; }
    let (span, params, block, expression, private_name) = match node {
        ScratchNode::Function(f) => {
            if f.r#async || f.generator { return None; }
            (f.span, f.params.as_ref(), f.body.as_deref(), None,
                (!f.is_declaration()).then(|| f.id.as_ref().map(|id| id.name.as_str())).flatten())
        }
        ScratchNode::Arrow(f) => {
            if f.r#async { return None; }
            let (block, expression) = match &f.body {
                ArrowFunctionBody::FunctionBody(body) => (Some(body.as_ref()), None),
                body => (None, body.as_expression()),
            };
            (f.span, f.params.as_ref(), block, expression, None)
        }
    };
    let facts = ScratchFacts { references: Vec::new(), names: Default::default(), utf16: false, this: false, new_target: false, children: Vec::new() };
    let mut scanned = scan_facts::<true>(span, params, block, expression, private_name, Some(facts)).ok()?;
    if scanned.complex_layout || non_simple(params) || scanned.facts.as_ref()?.utf16 { return None; }
    // Prove the complete subtree eligible before running its semantic checker.
    // A late unsupported child must not make us validate this parent and then
    // validate the same descendants again through the eager retry.
    let children = std::mem::take(&mut scanned.facts.as_mut()?.children).into_iter()
        .map(|child| scratch_node_depth(child, depth + 1)).collect::<Option<Vec<_>>>()?;
    Some(ScratchBody { node, scanned, children })
}
impl ScratchBody<'_> {
    pub(super) fn finish(self, scopes: &oxc_semantic::Scoping, source: &str) -> Option<oxc_parser::FunctionBodySummary> {
        use oxc_span::GetSpan;
        let (root, span, strict, shareable) = match self.node {
            ScratchNode::Function(f) => {
                let block = f.body.as_deref()?;
                (f.scope_id.get()?, block.span, block.directives.iter().find(|d| d.directive == "use strict").map(|d| d.span), shareable_leaf(f, 0))
            }
            ScratchNode::Arrow(f) => {
                let strict = match &f.body { ArrowFunctionBody::FunctionBody(body) => body.directives.iter().find(|d| d.directive == "use strict").map(|d| d.span), _ => None };
                (f.scope_id.get()?, f.body.span(), strict, false)
            }
        };
        let scanned = self.scanned;
        let uses = scanned.facts?;
        let mut declarations = Vec::new();
        for &symbol in scopes.get_bindings(root).values() {
            let declaration_span = scopes.symbol_span(symbol);
            if declaration_span.start < span.start { continue; }
            let flags = scopes.symbol_flags(symbol);
            declarations.push(oxc_parser::SummaryDeclaration { span: declaration_span,
                name: oxc_parser::SummaryName::new(declaration_span, scopes.symbol_name(symbol), source).name, flags });
        }
        declarations.sort_unstable_by_key(|d| d.span.start);
        let mut free: foldhash::HashMap<&str, (oxc_span::Span, bool, bool)> = Default::default();
        for id in uses.references {
            let reference = scopes.get_reference(id.reference_id.get().unwrap());
            if reference.symbol_id().is_some_and(|symbol| scopes.symbol_scope_id(symbol) == root) { continue; }
            free.entry(id.name.as_str()).and_modify(|(_, read, write)| {
                *read |= reference.is_read(); *write |= reference.is_write();
            }).or_insert((id.span, reference.is_read(), reference.is_write()));
        }
        let mut references: Vec<_> = free.into_iter().map(|(name, (span, read, write))| oxc_parser::SummaryReference {
            span, name: oxc_parser::SummaryName::new(span, name, source).name, read, write,
        }).collect();
        references.sort_unstable_by_key(|r| r.span.start);
        let mut children = Vec::with_capacity(self.children.len());
        for child in self.children {
            let (child_span, id, params, declaration, arrow) = match child.node {
                ScratchNode::Function(f) => (f.span, f.id.as_ref(), f.params.as_ref(), f.is_declaration(), false),
                ScratchNode::Arrow(f) => (f.span, None, f.params.as_ref(), false, true),
            };
            let body = child.finish(scopes, source)?;
            let name = |id: &BindingIdentifier<'_>| oxc_parser::SummaryName::new(id.span, id.name.as_str(), source);
            let params_names = params.items.iter().map(|p| match &p.pattern {
                BindingPattern::BindingIdentifier(id) => Some(name(id)), _ => None,
            }).collect::<Option<Vec<_>>>()?;
            children.push(oxc_parser::SummaryChild { scope: 0, span: child_span, name: id.map(name),
                params_span: params.span, params: params_names, declaration, arrow, body });
        }
        let mut names: Vec<_> = uses.names.into_iter().map(|(name, span)| oxc_parser::SummaryName::new(span, name, source)).collect();
        if children.is_empty() {
            // No descendant can capture a leaf's locals. First-call parsing
            // reconstructs them; preparation needs only its external uses.
            // Keep the names in the static-name ABI without materializing
            // local semantic symbols or catalog bindings.
            names.extend(declarations.drain(..).map(|d| oxc_parser::SummaryName { span: d.span, name: d.name }));
        }
        Some(oxc_parser::FunctionBodySummary {
            span, declarations, scopes: Vec::new(),
            references,
            names,
            strict,
            this: uses.this, new_target: uses.new_target, nodes: scanned.nodes, shareable, children,
        })
    }
}

fn shareable_leaf(f: &Function<'_>, constructor: u8) -> bool {
    f.id.is_none() && !f.generator && !f.r#async && constructor == 0
        && f.params.items.is_empty() && f.params.rest.is_none()
        && f.body.as_ref().is_some_and(|body| body.statements.iter().all(|statement| match statement {
            Statement::EmptyStatement(_) => true,
            Statement::ReturnStatement(ret) => ret.argument.as_ref().is_none_or(|value| matches!(value,
                Expression::BooleanLiteral(_) | Expression::NullLiteral(_)
                    | Expression::NumericLiteral(_) | Expression::StringLiteral(_))),
            _ => false,
        }))
}
pub(super) fn arrow_plan<'a>(f: &'a ArrowFunctionExpression<'a>, scopes: &oxc_semantic::Scoping, fields: &islands::Captures) -> std::result::Result<PreparedBody, &'static str> {
    arrow_plan_scoped(f, &super::EmissionScopes::full(scopes, fields), fields)
}
pub(super) fn arrow_plan_scoped<'a>(
    f: &'a ArrowFunctionExpression<'a>,
    scopes: &super::EmissionScopes<'_>,
    fields: &islands::Captures,
) -> std::result::Result<PreparedBody, &'static str> {
    let (body, expression) = match &f.body {
        ArrowFunctionBody::FunctionBody(body) => (Some(body.as_ref()), None),
        body => (None, body.as_expression()),
    };
    let estimated = scan(f.span, &f.params, body, expression, None)?;
    let leaf = Leaf { arrow: true, suspension: u8::from(f.r#async) << 1, constructor: 0, estimated: estimated.nodes * 8, shareable: false };
    if estimated.children != 0 {
        if estimated.complex_layout { return Err("nested lexical/pattern layout"); }
        if non_simple(&f.params) { return Err("nested non-simple parameters"); }
        if !fields.compact_creation_plans {
            let mut body = super::emit_arrow_scoped(f, scopes, fields, true).map_err(|_| "native creation plan")?;
            body.flat_plan = true; // as in `function_plan_scoped`
            body.deferred = Some(estimated.nodes * 8);
            return Ok(body.into());
        }
        let plan = CreationPlan::from_scopes(leaf, f.span, &f.params, body, expression,
            f.scope_id.get().ok_or("missing arrow scope")?, scopes, fields, None).ok_or("native creation plan")?;
        return Ok(PreparedBody::Plan(Box::new(plan)));
    }
    Ok(PreparedBody::Leaf(leaf))
}

/// Reparse only this bounded range, with the enclosing strictness and grammar
/// goal. Class/private/super owners retain their original eager representation.
/// A failed emission uses native compilation before entering any body code.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn emit(source: &str, kind: LazyKind, strict: bool) -> Option<Body> {
    emit_with_checks::<true>(source, kind, strict, false, false, false)
}

/// `dynamic`: an enclosing scope can gain bindings at run time
/// (`lazy::Function::dynamic_scope`), which a body parsed alone cannot see.
fn emit_with_checks<const CHECK_SYNTAX: bool>(source: &str, kind: LazyKind, strict: bool, dynamic: bool, legacy_timers: bool, module: bool) -> Option<Body> {
    if source.len() > MAX_SOURCE as usize {
        return None;
    }
    // Only the requested body executes now. Cold descendants already have
    // creation plans; rebuild their scope packets without their full ASTs.
    // Keep the exact full-grammar path for contexts/unsupported packet layouts.
    if source.len() >= 2048 && matches!(kind, LazyKind::Declaration | LazyKind::Expression | LazyKind::Arrow) {
        emit_inner::<false, CHECK_SYNTAX>(source, kind, strict, true, dynamic, legacy_timers, module).or_else(|| emit_inner::<false, CHECK_SYNTAX>(source, kind, strict, false, dynamic, legacy_timers, module))
    } else {
        emit_inner::<false, CHECK_SYNTAX>(source, kind, strict, false, dynamic, legacy_timers, module)
    }
}

fn emit_inner<const FULL_CATALOG: bool, const CHECK_SYNTAX: bool>(source: &str, kind: LazyKind, strict: bool, preparse: bool, dynamic: bool, legacy_timers: bool, module: bool) -> Option<Body> {
    // Borrow the same bounded, source-free scratch as script preparation rather
    // than allocate it again for every first-called function. No AST or semantic
    // ID leaves this lease.
    let scoping;
    let arena = crate::preparation_memory::Arena::new();
    let constructor = kind == LazyKind::BaseConstructor;
    let method = kind == LazyKind::Method;
    let declaration = kind == LazyKind::Declaration;
    let directive = if strict { "\"use strict\";" } else { "" };
    let opening = if constructor {
        "(class{"
    } else if declaration {
        ""
    } else if method {
        "({"
    } else {
        "("
    };
    let text = format!(
        "{directive}{opening}{}{}",
        source,
        if declaration {
            ""
        } else if method || constructor {
            "})"
        } else {
            ")"
        }
    );
    let outer_start = (directive.len() + opening.len()) as u32;
    let source_type = if module { oxc_span::SourceType::mjs() } else { oxc_span::SourceType::cjs() };
    let parsed = oxc_parser::Parser::new(&arena, &text, source_type)
        .with_options(oxc_parser::ParseOptions {
            preparse_function_body: preparse.then_some(super::preparse::summarize_function),
            preparse_syntax_only: preparse,
            preparse_skip_function_start: preparse.then_some(outer_start),
            ..Default::default()
        }).parse();
    // A private method's key is valid only in a class. Its parameters/body
    // need no enclosing private environment when the eligibility scan admits
    // them. Keep its original key and grammar rather than rewriting source.
    let class_text = (method && strict && !parsed.diagnostics.is_empty())
        .then(|| format!("(class{{{source}}})"));
    let parsed = if let Some(text) = &class_text {
        oxc_parser::Parser::new(&arena, text, oxc_span::SourceType::cjs()).parse()
    } else {
        parsed
    };
    if !parsed.diagnostics.is_empty() {
        return None;
    }
    let semantic = oxc_semantic::SemanticBuilder::new_compiler()
        // General source emission retains its semantic diagnostics. Only the
        // linked program's validated-source cache skips this repeated work.
        .with_check_syntax_error(CHECK_SYNTAX)
        .with_preparsed_scopes(&parsed.preparsed_scopes)
        .with_reusable_scoping(crate::preparation_memory::scoping(source.len())).build(&parsed.program);
    if !semantic.diagnostics.is_empty() {
        return None;
    }
    scoping = crate::preparation_memory::Scopes::new(semantic.semantic.into_scoping());
    let scopes = &scoping;
    let source = class_text.as_deref().unwrap_or(&text);
    let mut fields = if FULL_CATALOG {
        crate::function_catalog::FunctionCatalog::build_native_with_preparsed(source, &parsed.program, scopes, &parsed.preparsed_scopes)
    } else {
        crate::function_catalog::FunctionCatalog::build_deferred_emission(source, &parsed.program, scopes, &parsed.preparsed_scopes)
    };
    fields.dynamic_enclosing = dynamic;
    fields.module_code = module;
    fields.legacy_timers = legacy_timers;
    if declaration {
        let Statement::FunctionDeclaration(f) = parsed.program.body.first()? else {
            return None;
        };
        let body = emit_function(f, false, scopes, &fields, 0, false).ok()?;
        return supported(body);
    }
    let Statement::ExpressionStatement(statement) = parsed.program.body.first()? else {
        return None;
    };
    let mut expression = &statement.expression;
    while let Expression::ParenthesizedExpression(p) = expression {
        expression = &p.expression;
    }
    if method || constructor {
        if let Expression::ClassExpression(class) = expression {
            let ClassElement::MethodDefinition(method) = class.body.body.first()? else {
                return None;
            };
            return supported(emit_function(&method.value, false, scopes, &fields, u8::from(constructor), false).ok()?);
        }
        let Expression::ObjectExpression(object) = expression else {
            return None;
        };
        let ObjectPropertyKind::ObjectProperty(property) = object.properties.first()? else {
            return None;
        };
        expression = &property.value;
    }
    let body = match expression {
        Expression::FunctionExpression(f) => {
            emit_function(f, kind == LazyKind::Expression, scopes, &fields, 0, false).ok()?
        }
        Expression::ArrowFunctionExpression(f) => emit_arrow(f, scopes, &fields, false).ok()?,
        _ => return None,
    };
    supported(body)
}

fn supported(body: Body) -> Option<Body> {
    if !body.islands.is_empty() || !body.private_fixups.is_empty() {
        return None;
    }
    Some(body)
}

pub(crate) fn storage_bound(body: &Body) -> usize {
    body.code.len().next_multiple_of(4)
        + body
            .names
            .iter()
            .map(|name| (name.len() * 2).max(1).next_multiple_of(4))
            .sum::<usize>()
        + body
            .strings
            .iter()
            .map(|s| (s.len() * 2).next_multiple_of(4))
            .sum::<usize>()
        + body.scope_keys.len() * 8
        + crate::param_feedback::max_trailer_len(body.parameters, body.no_tierup, body.suspension)
        + super::call_sites_len(&body.call_sites)
        + body
            .layouts
            .iter()
            .map(LexicalLayout::encoded_len)
            .sum::<usize>()
}

/// Patch a private copy for this Store. Canonical lookups borrow the guest's
/// hash tables; no runtime clone, name-table scan or native compilation.
pub(crate) fn place(
    body: &Body,
    start: u32,
    header: &[u8],
    creators: &[u8],
    mut find: impl FnMut(&[u8]) -> Result<Option<u32>>,
    outer: impl Fn(u32) -> Option<crate::environments::OuterBinding>,
) -> Result<super::expressions::Unit> {
    ensure!(header.len() == 36, "deferred header length");
    let mut code = Vec::with_capacity(storage_bound(body));
    code.extend_from_slice(&body.code);
    let lexical = u32::from_le_bytes(header[20..24].try_into()?) & (1 << 12) != 0;
    if lexical {
        for &at in &body.context_ops {
            let at = at as usize;
            code[at] = match code[at] {
                n if n == Op::This.primary() => Op::DerivedThis,
                n if n == Op::NewTarget.primary() => Op::LexicalNewTarget,
                _ => anyhow::bail!("deferred lexical operation"),
            }.primary();
        }
    }
    for creation in &body.creations {
        let distance = body
            .source_end
            .checked_sub(creation.end)
            .context("deferred creation range")?;
        // Source-ordered direct children have decreasing end distances.
        let (mut lo, mut hi) = (0, creators.len() / 9);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let key = u32::from_le_bytes(creators[mid * 9..mid * 9 + 4].try_into()?);
            if key > distance {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let entry = creators
            .get(lo * 9..lo * 9 + 9)
            .context("missing deferred creator")?;
        ensure!(
            u32::from_le_bytes(entry[..4].try_into()?) == distance,
            "deferred creator mismatch"
        );
        code[creation.at - 1..creation.at + 4].copy_from_slice(&entry[4..9]);
    }
    code[..36].copy_from_slice(header);
    code[..4].copy_from_slice(&u32::from(body.registers.max(1)).to_le_bytes());
    code[4..8].copy_from_slice(&body.parameters.to_le_bytes());
    code[8..12].fill(0);
    let flags = (u32::from(lexical) << 12)
        | (u32::from(body.suspension) << 8)
        | (u32::from(body.constructor != 0) << 7)
        | (u32::from(body.non_simple) << 6)
        | (u32::from(body.layouts.iter().any(|layout| layout.frame.is_none())) << 5)
        | u32::from(body.own_scope)
        | (u32::from(body.arguments) << 1)
        | (u32::from(body.arrow) << 2)
        | (u32::from(body.release_arguments) << 3)
        | (u32::from(body.release.iter().any(|&r| r)) << 4);
    let threshold = u32::from_le_bytes(code[12..16].try_into().unwrap());
    let has_param_feedback = crate::param_feedback::recorded_params(
        body.parameters,
        body.no_tierup,
        body.suspension,
        threshold,
    ) != 0;
    let flags = flags | body.register_inputs.flags(flags);
    let flags = flags | super::return_flag(&code, flags, body.parameters);
    let flags = flags
        | if has_param_feedback {
            super::HAS_PARAM_FEEDBACK | super::PARAM_FEEDBACK_OPEN
        } else {
            0
        };
    let flags = flags | super::script_call_feedback_flag(&body, threshold);
    code[20..24].copy_from_slice(&flags.to_le_bytes());
    code[28..32].copy_from_slice(&(body.scope_keys.len() as u32).to_le_bytes());
    code[32..36].fill(255);
    super::prepare_call_sites(&mut code, &body.call_sites, threshold, body.no_tierup);
    super::append_call_sites(&mut code, &body.call_sites, body.call_anchor.and_then(|anchor| body.source_end.checked_sub(anchor)));
    let scope_at = code.len();
    code[24..28].copy_from_slice(&(start + scope_at as u32).to_le_bytes());
    code.resize(code.len() + body.scope_keys.len() * 8, 0);
    if has_param_feedback {
        crate::param_feedback::append_trailer(
            &mut code,
            body.parameters,
            body.no_tierup,
            body.suspension,
            threshold,
        );
    }
    let mut layouts = Vec::with_capacity(body.layouts.len());
    for layout in &body.layouts {
        layouts.push(code.len());
        if layout.frame.is_some() { continue; }
        code.extend(layout.count().to_le_bytes());
        code.resize(code.len() + layout.bindings.len() * 8, 0);
    }
    let append = |data: &mut Vec<u8>, bytes: &[u8]| -> Result<u32> {
        data.resize(data.len().next_multiple_of(4), 0);
        let at = start
            .checked_add(u32::try_from(data.len())?)
            .context("deferred data overflow")?;
        data.extend(bytes);
        if bytes.is_empty() {
            data.resize(data.len() + 4, 0);
        }
        Ok(at)
    };
    let mut names = Vec::new();
    let keys = body
        .names
        .iter()
        .map(|name| {
            let text: Vec<_> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            if let Some(at) = find(&text)? {
                return Ok(at);
            }
            let at = append(&mut code, &text)?;
            names.push((at, text));
            Ok(at)
        })
        .collect::<Result<Vec<_>>>()?;
    for &offset in &body.fixups {
        let (at, index) = Body::operand(&body.code, offset);
        code[at..at + 4].copy_from_slice(&keys[index as usize].to_le_bytes());
    }
    // Captures whose parents' layouts preparation recorded (the function's
    // free-name table, from `CaptureSlots`) become static sites.
    // The emitter records RHS reads before the paired assignment fixups.
    // A skipped Resolve/Store can therefore feed an already placed read.
    for &(at, index, hops, write) in &body.capture_sites {
        let Some(crate::environments::OuterBinding::Slot { depth, slot, binding, .. }) = outer(keys[index as usize]) else { continue };
        let (Ok(hops), Ok(slot)) = (u16::try_from(usize::from(hops) + depth), u16::try_from(slot)) else { continue };
        if hops == u16::MAX || write && binding.flags & 1 != 0 { continue; }
        let at = at as usize;
        if code[at] == Op::ResolveSaved.primary() {
            code[at] = if code.get(at + 8) == Some(&(Op::ReadSlot.primary())) {
                Op::SkipToReadSlot
            } else {
                Op::SkipResolution
            }.primary();
            continue;
        }
        code[at] = (if write { Op::WriteSlot } else { Op::ReadSlot }).primary();
        code[at + 5..at + 7].copy_from_slice(&hops.to_le_bytes());
        code[at + 7..at + 9].copy_from_slice(&slot.to_le_bytes());
    }
    // The same stored body can run against different Store name tables.
    // Bind short comparison literals to an existing name on first placement.
    // A miss stays private to the body and never registers a new name.
    const UNPLACED: u32 = u32::MAX - 1;
    let mut literals = vec![UNPLACED; body.strings.len()];
    for &offset in &body.string_fixups {
        let (at, index) = Body::operand(&body.code, offset);
        let address = &mut literals[index];
        if *address == UNPLACED {
            let units = &body.strings[index];
            if units.is_empty() {
                *address = u32::MAX;
            } else {
                let before = code.len();
                let aligned = before.next_multiple_of(4);
                code.resize(aligned, 0);
                code.extend(units.iter().flat_map(|u| u.to_le_bytes()));
                let comparison = body.code[at - 1] == Op::ApplyStringLiteral.primary()
                    && body.code[at + 7] & 128 != 0;
                let known = if comparison && units.len() <= 64 {
                    find(&code[aligned..])?
                } else {
                    None
                };
                *address = if let Some(known) = known {
                    code.truncate(before);
                    known
                } else {
                    start.checked_add(u32::try_from(aligned)?)
                        .context("deferred literal overflow")?
                };
            }
        }
        code[at..at + 4].copy_from_slice(&address.to_le_bytes());
    }
    let binding = |code: &mut [u8], at: usize, index: u32, flags: u32, release: bool| {
        code[at..at + 4]
            .copy_from_slice(&(keys[index as usize] | (u32::from(release) << 31)).to_le_bytes());
        code[at + 4..at + 8].copy_from_slice(&flags.to_le_bytes());
    };
    for (slot, &index) in body.scope_keys.iter().enumerate() {
        binding(
            &mut code,
            scope_at + slot * 8,
            index,
            body.binding_flags[slot],
            body.release.get(slot).copied().unwrap_or(false),
        );
    }
    for (index, layout) in body.layouts.iter().enumerate() {
        if layout.frame.is_some() { continue; }
        for (slot, b) in layout.bindings.iter().enumerate() {
            binding(
                &mut code,
                layouts[index] + 4 + slot * 8,
                b.key,
                b.flags,
                b.release,
            );
        }
    }
    for &offset in &body.layout_fixups {
        let (at, layout) = Body::operand(&body.code, offset);
        code[at..at + 4].copy_from_slice(&(start + layouts[layout] as u32).to_le_bytes());
    }
    for &at in &body.jumps {
        let at = at as usize;
        let target = u32::from_le_bytes(code[at..at + 4].try_into()?);
        code[at..at + 4].copy_from_slice(
            &target
                .checked_add(start)
                .context("deferred jump overflow")?
                .to_le_bytes(),
        );
    }
    code.resize(code.len().next_multiple_of(4), 0);
    ensure!(
        u64::from(start) + code.len() as u64 <= i32::MAX as u64,
        "deferred data overflow"
    );
    super::leaf_reads::mark(&mut code[..body.code.len()]);
    Ok(super::expressions::Unit {
        data: code,
        names,
        record: start,
    })
}

// ---- Stored bodies ----
// A body is a function of the function's text, its kind, the enclosing
// strictness, dynamic-scope flag, target timer policy, this build and two emission switches:
// nothing a Store binds (addresses, canonical names, capture slots, creators,
// directory ids, first-call order) is in it; `place` binds those on every
// load. So a body emitted by one run can serve the same text in another,
// under the same content key `cached` computes. The units module reads a
// program's record before it runs (`load_stored`) and writes the bodies the
// run emitted afterwards (`stored_record`).
const STORED_MAGIC: &[u8; 8] = b"fsbody6\0";
/// At most this many bytes in one program's record, and this many bodies
/// emitted by a run kept for writing.
pub(crate) const STORED_LIMIT: u64 = 32 << 20;
const FRESH_ENTRIES: usize = 16384;

#[derive(Default)]
struct Stored {
    /// The program's record as read, and where each body is in it.
    bytes: Vec<u8>,
    index: HashMap<[u8; 32], (usize, usize)>,
    /// Bodies this process emitted, not in the record.
    fresh: Vec<([u8; 32], std::sync::Arc<Body>)>,
}
static STORED: std::sync::Mutex<Option<Stored>> = std::sync::Mutex::new(None);

/// Whether bodies may be stored: not when a switch that changes emission is
/// set or an oracle instruments it.
pub(crate) fn storable() -> bool {
    ["OFFSCRIPT_TIER0_CACHED_NAMES", "OFFSCRIPT_TIER0_STATIC_SLOTS", "OFFSCRIPT_EMISSION_SCOPES_ORACLE_SOURCE",
        "OFFSCRIPT_CREATION_PLAN_ORACLE_SOURCE", "OFFSCRIPT_TIER0_SCOPE_STATS"].iter().all(|name| std::env::var_os(name).is_none())
}

/// Take a program's stored record (`stored_record`'s format); its bodies are
/// decoded when first called. A malformed record is ignored whole.
pub(crate) fn load_stored(bytes: Vec<u8>) {
    let Some(index) = stored_index(&bytes) else { return };
    let mut guard = STORED.lock().unwrap_or_else(|e| e.into_inner());
    let stored = guard.get_or_insert_with(Stored::default);
    stored.bytes = bytes;
    stored.index = index;
}

fn stored_index(bytes: &[u8]) -> Option<HashMap<[u8; 32], (usize, usize)>> {
    if bytes.get(..8)? != STORED_MAGIC { return None; }
    let mut index = HashMap::default();
    let mut at = 8;
    while at < bytes.len() {
        let key: [u8; 32] = bytes.get(at..at + 32)?.try_into().ok()?;
        let len = u32::from_le_bytes(bytes.get(at + 32..at + 36)?.try_into().ok()?) as usize;
        let start = at + 36;
        bytes.get(start..start.checked_add(len)?)?;
        index.insert(key, (start, len));
        at = start + len;
    }
    Some(index)
}

fn stored_body(key: &[u8; 32]) -> Option<Body> {
    let guard = STORED.try_lock().ok()?;
    let stored = guard.as_ref()?;
    body_from_record(stored, key)
}

fn body_from_record(stored: &Stored, key: &[u8; 32]) -> Option<Body> {
    let &(start, len) = stored.index.get(key)?;
    postcard::from_bytes(&stored.bytes[start..start + len]).ok()
}

/// The first-call body sidecar for one content-addressed module. It is
/// opened on the first deferred call and shares the classic record codec.
pub(crate) struct ModuleRecord {
    filename: String,
    eager: Option<[u8; 32]>,
    record: Option<Stored>,
    fresh_bytes: usize,
}
impl ModuleRecord {
    const LIMIT: u64 = 2 << 20;

    pub(crate) fn new(filename: String, eager: Option<[u8; 32]>) -> Self {
        Self { filename, eager, record: None, fresh_bytes: 0 }
    }

    fn record(&mut self) -> &mut Stored {
        self.record.get_or_insert_with(|| {
            crate::runtime_cache::FileStore::open()
                .and_then(|files| files.read(&self.filename, Self::LIMIT))
                .and_then(|bytes| {
                    let index = stored_index(&bytes)?;
                    Some(Stored { bytes, index, fresh: Vec::new() })
                }).unwrap_or_default()
        })
    }

    fn observe(&mut self, key: [u8; 32], body: &std::sync::Arc<Body>) {
        let bytes = retained(body);
        if self.fresh_bytes.saturating_add(bytes) > Self::LIMIT as usize { return; }
        let record = self.record();
        if !record.index.contains_key(&key) && !record.fresh.iter().any(|(seen, _)| *seen == key) {
            record.fresh.push((key, body.clone()));
            self.fresh_bytes += bytes;
        }
    }

    pub(crate) fn flush(&mut self) {
        let Some(mut record) = self.record.take() else { return };
        self.fresh_bytes = 0;
        let Some(bytes) = encode_record(&mut record, Self::LIMIT) else { return };
        if let Some(files) = crate::runtime_cache::FileStore::open() {
            let eager_ready = || self.eager.as_ref().is_some_and(|key| crate::units::module_cache::present(&files, key));
            if !eager_ready() && files.write(&self.filename, &bytes).is_ok() && eager_ready() {
                files.remove(&self.filename);
            }
        }
    }
}
impl Drop for ModuleRecord {
    fn drop(&mut self) { self.flush(); }
}

fn note_fresh(key: [u8; 32], body: &std::sync::Arc<Body>) {
    if let Ok(mut guard) = STORED.try_lock() {
        let stored = guard.get_or_insert_with(Stored::default);
        if stored.fresh.len() < FRESH_ENTRIES && !stored.index.contains_key(&key) {
            stored.fresh.push((key, body.clone()));
        }
    }
}

/// The program's record with the bodies this process emitted appended, or
/// None when it emitted none. Bodies past `STORED_LIMIT` are left out.
pub(crate) fn stored_record() -> Option<Vec<u8>> {
    let mut guard = STORED.lock().unwrap_or_else(|e| e.into_inner());
    encode_record(guard.as_mut()?, STORED_LIMIT)
}

fn encode_record(stored: &mut Stored, limit: u64) -> Option<Vec<u8>> {
    if stored.fresh.is_empty() { return None; }
    let mut out = if stored.bytes.is_empty() { STORED_MAGIC.to_vec() } else { std::mem::take(&mut stored.bytes) };
    let mut seen = std::collections::HashSet::new();
    for (key, body) in std::mem::take(&mut stored.fresh) {
        if stored.index.contains_key(&key) || !seen.insert(key) { continue; }
        let Ok(encoded) = postcard::to_allocvec(&*body) else { continue };
        if (out.len() + 36 + encoded.len()) as u64 > limit { break; }
        out.extend(key);
        out.extend((encoded.len() as u32).to_le_bytes());
        out.extend(encoded);
    }
    stored.index.clear();
    Some(out)
}

// Symbolic bodies contain no Store addresses. A small process cache allows a
// warm visit to relocate the emitted body without parsing/emitting again. Work
// and destruction happen outside the lock; contention simply bypasses caching.
const CACHE_ENTRIES: usize = 256;
const CACHE_BYTES: usize = 4 * 1024 * 1024;
#[derive(Default)]
struct Cache {
    bodies: HashMap<[u8; 32], (std::sync::Arc<Body>, usize)>,
    bytes: usize,
}
static CACHE: std::sync::Mutex<Option<Cache>> = std::sync::Mutex::new(None);

/// Source-free bodies and persisted-record staging are process caches, not
/// installed bytecode. Workers holding an Arc remain valid across eviction.
pub(crate) fn trim_cache() -> usize {
    let cache = CACHE.try_lock().ok().and_then(|mut c| c.take());
    let mut bytes = cache.as_ref().map_or(0, |c| c.bytes);
    drop(cache);
    let stored = STORED.try_lock().ok().and_then(|mut s| s.take());
    if let Some(stored) = stored {
        bytes += stored.bytes.capacity() + stored.index.capacity() * (32 + 2 * std::mem::size_of::<usize>());
        bytes += stored.fresh.iter().map(|(_, body)| retained(body)).sum::<usize>();
    }
    bytes
}

fn retained(body: &Body) -> usize {
    use std::mem::size_of;
    size_of::<Body>()
        + body.code.capacity()
        + body.creations.capacity() * size_of::<Creation>()
        + body
            .creations
            .iter()
            .map(|c| c.environments.capacity() * size_of::<usize>())
            .sum::<usize>()
        + body.capture_sites.capacity() * size_of::<(u32, u32, u16, bool)>()
        + body.context_ops.capacity() * size_of::<u32>()
        + body.layouts.capacity() * size_of::<LexicalLayout>()
        + body
            .layouts
            .iter()
            .map(|l| l.bindings.capacity() * size_of::<LexicalBinding>())
            .sum::<usize>()
        + body.layout_fixups.capacity() * size_of::<u32>()
        + body.names.retained_bytes()
        + body.fixups.capacity() * size_of::<u32>()
        + (body.scope_keys.capacity() + body.binding_flags.capacity()) * size_of::<u32>()
        + body.release.capacity()
        + body.strings.capacity() * size_of::<Vec<u16>>()
        + body.strings.iter().map(|s| s.capacity() * 2).sum::<usize>()
        + body.string_fixups.capacity() * size_of::<u32>()
        + body.jumps.capacity() * size_of::<u32>()
}

/// First-call code for source admitted by the linked program's parser and
/// semantic checker. Unvalidated source must use `emit` instead.
pub(crate) fn cached(source: &str, kind: LazyKind, strict: bool, dynamic: bool, legacy_timers: bool) -> Option<std::sync::Arc<Body>> {
    cached_body(source, kind, strict, dynamic, legacy_timers, false, None)
}

pub(crate) fn cached_module(source: &str, kind: LazyKind, legacy_timers: bool, record: Option<&mut ModuleRecord>) -> Option<std::sync::Arc<Body>> {
    cached_body(source, kind, true, false, legacy_timers, true, record)
}

fn cached_body(
    source: &str, kind: LazyKind, strict: bool, dynamic: bool, legacy_timers: bool,
    module: bool, mut record: Option<&mut ModuleRecord>,
) -> Option<std::sync::Arc<Body>> {
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    hash.update([kind as u8, u8::from(strict), u8::from(dynamic), u8::from(legacy_timers)]);
    if module { hash.update(b"module body\0"); }
    hash.update(source.as_bytes());
    let key: [u8; 32] = hash.finalize().into();
    if let Ok(guard) = CACHE.try_lock()
        && let Some(cache) = guard.as_ref()
        && let Some((body, _)) = cache.bodies.get(&key)
    {
        return Some(body.clone());
    }
    let stored = if module {
        record.as_mut().and_then(|record| body_from_record(record.record(), &key))
    } else { stored_body(&key) };
    let fresh = stored.is_none();
    let body = match stored { Some(body) => std::sync::Arc::new(body), None => std::sync::Arc::new(crate::timings::time(
        "tier0 deferred parse/scopes/emission",
        || emit_with_checks::<false>(source, kind, strict, dynamic, legacy_timers, module),
    )?) };
    if super::scope_stats::enabled() {
        eprintln!("[timings] tier0_body code_bytes={} layout_bytes={} registers={} frames={} heap_layouts={} suspension={} binding_record_bytes={} layout_record_bytes={}",
            body.code.len(), body.layouts.iter().map(LexicalLayout::encoded_len).sum::<usize>(), body.registers,
            body.layouts.iter().filter(|layout| layout.frame.is_some()).count(),
            body.layouts.iter().filter(|layout| layout.frame.is_none()).count(), body.suspension,
            std::mem::size_of::<LexicalBinding>(), std::mem::size_of::<LexicalLayout>());
    }
    if fresh {
        if let Some(record) = record { record.observe(key, &body); }
        else if !module { note_fresh(key, &body); }
    }
    let bytes = retained(&body) + 64; // Arc and hash-table bookkeeping allowance.
    if bytes <= CACHE_BYTES {
        let mut evicted = Vec::new();
        if let Ok(mut guard) = CACHE.try_lock() {
            let cache = guard.get_or_insert_with(Cache::default);
            while cache.bodies.len() >= CACHE_ENTRIES || cache.bytes + bytes > CACHE_BYTES {
                let key = *cache.bodies.keys().next().expect("nonempty bounded cache");
                let (body, size) = cache.bodies.remove(&key).unwrap();
                cache.bytes -= size;
                evicted.push(body);
            }
            if let Some((old, size)) = cache.bodies.insert(key, (body.clone(), bytes)) {
                cache.bytes -= size;
                evicted.push(old);
            }
            cache.bytes += bytes;
        }
        drop(evicted);
    }
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_stored_single_byte_dispatch_before_indexing_any_body() {
        // Emitted by 40042430 for function erase() { return delete legacyFlag; }.
        // 118 was the one-byte DeleteName. Only the dispatch ABI is obsolete.
        let record: &[u8] = &[
            102, 115, 98, 111, 100, 121, 51, 0, 106, 191, 216, 12, 202, 221, 19, 132,
            249, 240, 239, 160, 245, 142, 80, 227, 151, 81, 193, 53, 64, 182, 57, 20,
            119, 162, 160, 181, 154, 232, 179, 38, 104, 0, 0, 0, 0, 0, 0, 46,
            0, 0, 0, 0, 0, 0, 44, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 118, 0, 0, 0, 0,
            0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0,
            0, 0, 1, 10, 108, 101, 103, 97, 99, 121, 70, 108, 97, 103, 1, 37,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0,
        ];
        assert_eq!(record.len(), 44 + u32::from_le_bytes(record[40..44].try_into().unwrap()) as usize);
        let old: Body = postcard::from_bytes(&record[44..]).unwrap();
        assert!(old.code.windows(5).any(|w| w == [118, 0, 0, 0, 0]));
        assert!(stored_index(record).is_none());
    }

    /// A listener flushes after startup. Bodies first called later, async ones
    /// included, must extend the record rather than replace it.
    #[test]
    fn module_record_reopens_after_a_flush_and_keeps_earlier_bodies() {
        let Some(files) = crate::runtime_cache::FileStore::open() else { return };
        let nonce = format!("{}_{}", std::process::id(), std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
        let filename = format!("unit-test-{nonce}.tier0-bodies");
        let open = || ModuleRecord::new(filename.clone(), None);
        let emit = |record: &mut ModuleRecord, source: &str| {
            cached_module(source, LazyKind::Declaration, false, Some(record)).unwrap();
        };
        let mut record = open();
        emit(&mut record, &format!("function startup_{nonce}(a) {{ return a + 1; }}"));
        assert!(record.fresh_bytes != 0);
        record.flush();
        assert!(record.record.is_none() && record.fresh_bytes == 0, "no staging while serving");
        // The next worker finds the body before the first one stops.
        assert_eq!(open().record().index.len(), 1);

        emit(&mut record, &format!("async function serving_{nonce}(a) {{ return await a; }}"));
        drop(record);
        let stored = open().record().index.len();
        files.remove(&filename);
        assert_eq!(stored, 2);
    }

    #[test]
    fn stored_bodies_round_trip_and_bind_their_text() {
        let key = |source: &str| -> [u8; 32] {
            use sha2::Digest;
            let mut hash = sha2::Sha256::new();
            hash.update([LazyKind::Declaration as u8, 0, 0, 0]);
            hash.update(source.as_bytes());
            hash.finalize().into()
        };
        let source = "function storedBodyProbe(a, b) { var c = a + b; return function () { return c * 2; }; }";
        let body = emit_with_checks::<false>(source, LazyKind::Declaration, false, false, false, false).unwrap();
        let encoded = postcard::to_allocvec(&body).unwrap();
        let decoded: Body = postcard::from_bytes(&encoded).unwrap();
        assert_eq!(postcard::to_allocvec(&decoded).unwrap(), encoded, "a stored body decodes to the same body");
        // A record holding it serves its exact text and nothing else.
        let mut record = STORED_MAGIC.to_vec();
        record.extend(key(source));
        record.extend((encoded.len() as u32).to_le_bytes());
        record.extend(&encoded);
        let index = stored_index(&record).unwrap();
        assert!(index.contains_key(&key(source)));
        assert!(!index.contains_key(&key(&source.replace("* 2", "* 3"))));
        // Damaged records are ignored whole.
        assert!(stored_index(&record[..record.len() - 1]).is_none());
        // Written by rename: a reader holds the old record or the new one.
        let root = std::env::current_dir().unwrap().join("target").join(format!("stored-bodies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = crate::runtime_cache::FileStore::for_test(&root).unwrap();
        let name = "unit-stored.tier0-bodies";
        files.write(name, STORED_MAGIC).unwrap();
        let (mut old, _) = files.open_file(name, u64::MAX).unwrap();
        files.write(name, &record).unwrap();
        let mut read = Vec::new();
        std::io::Read::read_to_end(&mut old, &mut read).unwrap();
        assert_eq!(read, STORED_MAGIC);
        assert_eq!(files.read(name, u64::MAX).unwrap(), record);
        drop(files);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn comparison_literals_use_each_stores_name_address() {
        let body = emit("x => x === 'green'", LazyKind::Arrow, false).unwrap();
        let at = body.string_fixups[0] as usize;
        let name = "green".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        for known in [None, Some(24), Some(200)] {
            let unit = place(&body, 4096, &[0; 36], &[],
                |text| Ok(if text == name { known } else { None }), |_| None).unwrap();
            let address = u32::from_le_bytes(unit.data[at..at + 4].try_into().unwrap());
            if let Some(known) = known {
                assert_eq!(address, known);
            } else {
                let local = (address - 4096) as usize;
                assert_eq!(&unit.data[local..local + name.len()], name);
            }
            assert!(unit.names.iter().all(|(_, bytes)| bytes != &name));
        }
    }

    #[test]
    fn emission_catalog_preserves_relocated_bytecode() {
        fn placed(body: &Body) -> (Vec<u8>, Vec<(u32, Vec<u8>)>) {
            let mut creators: Vec<_> = body.creations.iter().map(|c| body.source_end - c.end).collect();
            creators.sort_unstable_by(|a, b| b.cmp(a));
            creators.dedup();
            let creators: Vec<_> = creators.into_iter().enumerate().flat_map(|(id, distance)| {
                let mut entry = [0; 9];
                entry[..4].copy_from_slice(&distance.to_le_bytes());
                entry[4] = Op::Closure.primary();
                entry[5..].copy_from_slice(&(id as u32).to_le_bytes());
                entry
            }).collect();
            let mut header = [0; 36];
            header[20..24].copy_from_slice(&(u32::from(body.arrow) << 12).to_le_bytes());
            let unit = place(body, 4096, &header, &creators, |_| Ok(None), |_| None).unwrap();
            (unit.data, unit.names)
        }
        let mut compared = 0;
        for (source, kind) in [
            ("function factory(p) { function child(x) { return p + x + external; } var q = p + 1; return function () { return child(q); }; }", LazyKind::Declaration),
            ("function args(p) { arguments[0]++; return () => arguments[0] + p; }", LazyKind::Declaration),
            ("function alias(p) { { function arguments() {} } return arguments; }", LazyKind::Declaration),
            ("function shadow(arguments) { return () => arguments; }", LazyKind::Declaration),
            ("function defaults(p = () => q) { var q = 3; return p; }", LazyKind::Declaration),
            ("function lexical(x) { { let y = x; return () => y; } }", LazyKind::Declaration),
            ("function patterns({value}, ...rest) { return [value, rest]; }", LazyKind::Declaration),
            ("function unicode(é) {\nlet λ = é; return () => λ + '𐀀'; }", LazyKind::Declaration),
            ("p => q => p + q + external", LazyKind::Arrow),
            ("function named(p) { return p + external; }", LazyKind::Expression),
            ("method(p) { return () => this.value + p; }", LazyKind::Method),
            ("constructor(p) { this.value = p; }", LazyKind::BaseConstructor),
        ] {
            for strict in [false, true] {
                for preparse in [false, true] {
                    let full = emit_inner::<true, true>(source, kind, strict, preparse, false, false, false);
                    let reduced = emit_inner::<false, true>(source, kind, strict, preparse, false, false, false);
                    assert_eq!(full.is_some(), reduced.is_some(), "eligibility: {source}");
                    if let (Some(full), Some(reduced)) = (full, reduced) {
                        compared += 1;
                        let validated = emit_inner::<false, false>(source, kind, strict, preparse, false, false, false).expect("validated source");
                        assert_eq!(placed(&full), placed(&validated), "validated {strict}/{preparse}: {source}");
                        assert_eq!(placed(&full), placed(&reduced), "{strict}/{preparse}: {source}");
                        assert_eq!(full.creations.iter().map(|c| (c.start, c.end, c.at, &c.environments)).collect::<Vec<_>>(),
                            reduced.creations.iter().map(|c| (c.start, c.end, c.at, &c.environments)).collect::<Vec<_>>());
                    }
                }
            }
        }
        assert!(compared >= 24, "too few successful oracle cases: {compared}");
    }
    #[test]
    fn preparation_keeps_the_native_child_scope_layout() {
        for source in [
            "function factory(p) { function child(x) { return p + x; } var q = p + 1; return function () { return child(q); }; }",
            "function factory(p) { var q = p; return () => arguments[0] + q; }",
            "function factory(p) { var unused = 1; return () => p; }",
            "function factory(p) { let value = p; const read = () => value; return read; }",
        ] {
            let plan = crate::tier0::direct::prepared_body(source, 0, source.len() as u32).unwrap();
            assert!(plan.deferred.is_some());
            let body = emit(source, LazyKind::Declaration, false).unwrap();
            let layout = |body: &Body| {
                body.scope_keys
                    .iter()
                    .map(|&key| body.names[key as usize].to_owned())
                    .collect::<Vec<_>>()
            };
            assert_eq!(layout(&plan), layout(&body));
            assert_eq!(plan.binding_flags, body.binding_flags);
            assert_eq!(plan.release, body.release);
            assert_eq!(plan.release_arguments, body.release_arguments);
            assert_eq!(plan.parameters, body.parameters);
            assert_eq!(plan.own_scope, body.own_scope);
            assert_eq!(plan.arguments, body.arguments);
            assert_eq!(plan.creations.len(), body.creations.len());
        }
    }
    #[test]
    fn expression_arrow_factories_keep_the_root_scope_plan() {
        for source in ["p => q => p + q", "p => ({ read: () => p, write: x => p = x })"] {
            let plan = crate::tier0::direct::prepared_body(source, 0, source.len() as u32).unwrap();
            assert!(plan.deferred.is_some());
            let body = emit(source, LazyKind::Arrow, false).unwrap();
            assert_eq!(plan.parameters, body.parameters);
            assert_eq!(plan.own_scope, body.own_scope);
            assert_eq!(plan.binding_flags, body.binding_flags);
            assert_eq!(plan.release, body.release);
            assert_eq!(plan.creations.len(), body.creations.len());
        }
    }
    #[test]
    fn class_constructors_retain_complete_context() {
        for (source, constructor) in [
            ("class Plain { constructor(value) { this.value = value; } }", 1),
            ("class Fields { value = 1; constructor(value) { this.value = value; } }", 1),
            ("class Derived extends Object { constructor(value) { super(); this.value = value; } }", 2),
            ("class Factory { constructor(value) { this.read = () => value; } }", 1),
        ] {
            let start = source.find("constructor").unwrap();
            let body = crate::tier0::direct::prepared_body(source, start as u32, source.len() as u32 - 2)
                .expect("constructor bytecode");
            assert!(body.deferred.is_none(), "constructor context stays complete: {source}");
            assert_eq!(body.constructor, constructor);
        }
    }
    #[test]
    fn sloppy_generator_declaration_keeps_its_binding_grammar() {
        assert!(
            emit(
                "function* yield() { yield 3; }",
                LazyKind::Declaration,
                false
            )
            .is_some()
        );
        assert!(
            emit(
                "function* yield() { yield 3; }",
                LazyKind::Declaration,
                true
            )
            .is_none()
        );
    }
    #[test]
    fn private_method_key_retains_the_class_grammar() {
        assert!(emit("#constant() { return 12; }", LazyKind::Method, true).is_some());
        assert!(emit("get #constant() { return 12; }", LazyKind::Method, true).is_some());
    }
    #[test]
    fn unused_bodies_remain_headers_and_warm_visits_reuse_emission() {
        let source = "function uniqueDeferredProbe(x) { return x * 17 + 923; }";
        let plan = crate::tier0::direct::prepared_body(source, 0, source.len() as u32).unwrap();
        assert!(plan.deferred.is_some());
        assert_eq!(plan.code.len(), 36);
        let one = cached(source, LazyKind::Declaration, false, false, false).unwrap();
        let (two, phases) =
            crate::timings::capture(|| cached(source, LazyKind::Declaration, false, false, false).unwrap());
        assert!(std::sync::Arc::ptr_eq(&one, &two));
        assert!(
            !phases
                .iter()
                .any(|p| p.name == "tier0 deferred parse/scopes/emission")
        );
    }
}
