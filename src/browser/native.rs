//! Checked native UI lowering. Scalars and host tokens never pass through JS boxes.
//! Only captured bindings get typed GC cells; closures retain their actual free cells.
use anyhow::{Context, Result, bail, ensure};
use jawsm::WasmTranslator;
use std::collections::{BTreeMap, BTreeSet};
use tsrs_ast::{Kind, Node, NodeFlags, SourceFile};
use tsrs_checker::{Checker, TypeFlags};
use tsrs_core::P;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Ty {
    Void,
    Number,
    Bool,
    String,
    Node,
    Event,
    Rect,
    Record(usize),
    Fn(usize),
}
impl Ty {
    fn wat(&self) -> String {
        match self {
            Self::Void => String::new(),
            Self::Number => "f64".into(),
            Self::Bool => "i32".into(),
            Self::Node => "i64".into(),
            Self::String => "(ref null $String)".into(),
            Self::Event => "(ref null $nui_event)".into(),
            Self::Rect => "(ref null $nui_rect)".into(),
            Self::Record(n) => format!("(ref null $nui_record_{n})"),
            Self::Fn(n) => format!("(ref null $nui_cb_{n})"),
        }
    }
    fn zero(&self) -> String {
        match self {
            Self::Number => "f64.const 0".into(),
            Self::Bool => "i32.const 0".into(),
            Self::Node => "i64.const 0".into(),
            Self::String => "ref.null $String".into(),
            Self::Event => "ref.null $nui_event".into(),
            Self::Rect => "ref.null $nui_rect".into(),
            Self::Record(n) => format!("ref.null $nui_record_{n}"),
            Self::Fn(n) => format!("ref.null $nui_cb_{n}"),
            Self::Void => String::new(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Sig {
    args: Vec<Ty>,
    result: Ty,
}
#[derive(Clone)]
struct Decl {
    node: P<Node>,
    owner: usize,
    name: P<Node>,
    mutable: bool,
}
#[derive(Default)]
struct Analysis {
    decls: BTreeMap<usize, Decl>,
    captured: BTreeSet<usize>,
}
fn symbol(checker: &mut Checker, node: P<Node>) -> Option<usize> {
    checker
        .get_symbol_at_location_exported(node)
        .map(P::to_bits)
}
fn children(node: P<Node>) -> Vec<P<Node>> {
    let mut out = vec![];
    node.for_each_child(&mut |n| {
        out.push(n);
        false
    });
    out
}
fn function(node: P<Node>) -> bool {
    matches!(
        node.kind(),
        Kind::FunctionDeclaration | Kind::FunctionExpression | Kind::ArrowFunction
    )
}
fn parts(node: P<Node>) -> (Vec<P<Node>>, Option<P<Node>>, Option<P<Node>>) {
    match node.kind() {
        Kind::FunctionDeclaration => {
            let f = node.as_function_declaration();
            (
                f.parameters()
                    .map(|v| v.get().nodes().to_vec())
                    .unwrap_or_default(),
                f.type_(),
                f.body(),
            )
        }
        Kind::FunctionExpression => {
            let f = node.as_function_expression();
            (
                f.parameters()
                    .map(|v| v.get().nodes().to_vec())
                    .unwrap_or_default(),
                f.type_(),
                f.body(),
            )
        }
        Kind::ArrowFunction => {
            let f = node.as_arrow_function();
            (
                f.parameters()
                    .map(|v| v.get().nodes().to_vec())
                    .unwrap_or_default(),
                f.type_(),
                f.body(),
            )
        }
        _ => unreachable!(),
    }
}
fn analyze(file: P<SourceFile>, checker: &mut Checker) -> Analysis {
    fn visit(
        node: P<Node>,
        mut owner: usize,
        checker: &mut Checker,
        a: &mut Analysis,
        uses: &mut Vec<(usize, usize)>,
    ) {
        let declaration = match node.kind() {
            Kind::VariableDeclaration => Some((node.as_variable_declaration().name(), true)),
            Kind::Parameter => Some((node.as_parameter_declaration().name(), true)),
            Kind::FunctionDeclaration => node.as_function_declaration().name().map(|n| (n, false)),
            _ => None,
        };
        if let Some((name, mutable)) = declaration {
            if let Some(id) = symbol(checker, name) {
                a.decls.insert(
                    id,
                    Decl {
                        node,
                        owner,
                        name,
                        mutable,
                    },
                );
            }
        }
        if function(node) {
            owner = node.to_bits();
        }
        // Parameter declarations belong to the function, rather than its surrounding scope.
        if node.kind() == Kind::Parameter {
            if let Some(id) = symbol(checker, node.as_parameter_declaration().name()) {
                if let Some(d) = a.decls.get_mut(&id) {
                    d.owner = owner;
                }
            }
        }
        if node.kind() == Kind::Identifier {
            if let Some(id) = symbol(checker, node) {
                uses.push((id, owner));
            }
        }
        for child in children(node) {
            if node.kind() == Kind::FunctionDeclaration
                && node.as_function_declaration().name() == Some(child)
            {
                continue;
            }
            visit(child, owner, checker, a, uses);
        }
    }
    let mut a = Analysis::default();
    let mut uses = vec![];
    for &node in file.get().statements().get().nodes() {
        visit(node, file.to_bits(), checker, &mut a, &mut uses);
    }
    for (id, owner) in uses {
        if a.decls.get(&id).is_some_and(|d| d.owner != owner) {
            a.captured.insert(id);
        }
    }
    a
}
#[derive(Clone)]
enum Place {
    Local(String),
    Cell(String, usize),
    Capture(usize, usize, usize),
    Field(String, String, String),
}
#[derive(Clone)]
struct Binding {
    ty: Ty,
    place: Place,
    mutable: bool,
}
#[derive(Clone)]
struct Value {
    ty: Ty,
    code: String,
}
struct Compiler<'a> {
    checker: &'a mut Checker,
    translator: &'a mut WasmTranslator,
    analysis: Analysis,
    aliases: BTreeMap<String, P<Node>>,
    resolving: BTreeSet<String>,
    signatures: Vec<Sig>,
    records: Vec<Vec<(String, Ty)>>,
    cells: BTreeMap<Ty, usize>,
    envs: Vec<Vec<usize>>,
    functions: Vec<String>,
    next_fn: usize,
    event_text: bool,
    event_code: bool,
    literals: BTreeMap<String, (usize, i32, i32)>,
    adapters: BTreeSet<(usize, usize)>,
}
impl Compiler<'_> {
    fn sig(&mut self, args: Vec<Ty>, result: Ty) -> usize {
        let sig = Sig { args, result };
        if let Some(i) = self.signatures.iter().position(|v| *v == sig) {
            i
        } else {
            let i = self.signatures.len();
            self.signatures.push(sig);
            i
        }
    }
    fn cell(&mut self, ty: &Ty) -> usize {
        let next = self.cells.len();
        *self.cells.entry(ty.clone()).or_insert(next)
    }
    fn record(&mut self, mut fields: Vec<(String, Ty)>) -> Ty {
        fields.sort_by(|a, b| a.0.cmp(&b.0));
        let i = self
            .records
            .iter()
            .position(|r| *r == fields)
            .unwrap_or_else(|| {
                let i = self.records.len();
                self.records.push(fields);
                i
            });
        Ty::Record(i)
    }
    fn primitive(&mut self, text: &str) -> Result<Ty> {
        let text = text.trim();
        Ok(match text {
            "void" | "undefined" => Ty::Void,
            "number" => Ty::Number,
            "boolean" | "true" | "false" => Ty::Bool,
            "string" => Ty::String,
            "UiNode" | "UiNode | null" => Ty::Node,
            "UiEvent" => Ty::Event,
            _ if self.aliases.contains_key(text) => {
                ensure!(
                    self.resolving.insert(text.into()),
                    "recursive native UI type unsupported"
                );
                let node = self.aliases[text];
                let ty = self.annotation(node)?;
                self.resolving.remove(text);
                ty
            }
            _ => bail!(
                "native UI type {text:?} unsupported; use explicit scalar, UiNode, UiEvent or closed record types"
            ),
        })
    }
    fn annotation(&mut self, node: P<Node>) -> Result<Ty> {
        Ok(match node.kind() {
            Kind::NumberKeyword => Ty::Number,
            Kind::StringKeyword => Ty::String,
            Kind::BooleanKeyword => Ty::Bool,
            Kind::VoidKeyword => Ty::Void,
            Kind::UnionType => {
                let nodes = node.as_union_type_node().types().get().nodes();
                ensure!(
                    nodes.len() == 2,
                    "native nullable UI types require T | null"
                );
                let mut value = None;
                let mut null = false;
                for &n in nodes {
                    if n.kind() == Kind::LiteralType
                        && n.as_literal_type_node().literal().kind() == Kind::NullKeyword
                    {
                        null = true;
                    } else {
                        value = Some(self.annotation(n)?);
                    }
                }
                ensure!(
                    null && value == Some(Ty::Node),
                    "only nullable UiNode annotations are supported here"
                );
                Ty::Node
            }
            Kind::TypeReference => {
                let r = node.as_type_reference_node();
                ensure!(
                    r.type_arguments().is_none(),
                    "generic native UI types unsupported"
                );
                self.primitive(r.type_name().text())?
            }
            Kind::TypeLiteral => {
                let mut fields = vec![];
                for &p in node.as_type_literal_node().members().get().nodes() {
                    ensure!(
                        p.kind() == Kind::PropertySignature,
                        "plain native record fields required"
                    );
                    let p = p.as_property_signature_declaration();
                    ensure!(
                        p.name().kind() == Kind::Identifier && p.postfix_token().is_none(),
                        "optional/computed fields unsupported"
                    );
                    fields.push((
                        p.name().text().into(),
                        self.annotation(p.type_().context("field type required")?)?,
                    ));
                }
                self.record(fields)
            }
            Kind::FunctionType => {
                let f = node.as_function_type_node();
                let mut args = vec![];
                for &p in f.parameters().map(|p| p.get().nodes()).unwrap_or_default() {
                    let p = p.as_parameter_declaration();
                    args.push(self.annotation(p.type_().context("parameter type required")?)?);
                }
                let result = self.annotation(f.type_().context("function result required")?)?;
                Ty::Fn(self.sig(args, result))
            }
            _ => bail!("native UI annotation {:?} unsupported", node.kind()),
        })
    }
    fn inferred(&mut self, node: P<Node>) -> Result<Ty> {
        let ty = self.checker.get_type_at_location(node);
        let flags = ty.get().flags();
        ensure!(
            !flags.intersects(TypeFlags::AnyOrUnknown),
            "any/unknown cannot select a native UI representation"
        );
        if flags.intersects(TypeFlags::NumberLike) {
            return Ok(Ty::Number);
        }
        if flags.intersects(TypeFlags::StringLike) {
            return Ok(Ty::String);
        }
        if flags.intersects(TypeFlags::BooleanLike) {
            return Ok(Ty::Bool);
        }
        let name = self.checker.type_to_string_exported(ty);
        if name.contains("width: number")
            && name.contains("height: number")
            && name.contains("x: number")
        {
            return Ok(Ty::Rect);
        }
        if name.starts_with('(') && name.contains(") => ") {
            return self.function_text(&name);
        }
        self.primitive(&name)
    }
    fn function_text(&mut self, text: &str) -> Result<Ty> {
        let (params, result) = text
            .split_once(") => ")
            .context("unsupported native function type")?;
        let mut args = vec![];
        let params = params.trim_start_matches('(');
        if !params.trim().is_empty() {
            for p in params.split(',') {
                let (_, ty) = p
                    .split_once(':')
                    .context("native parameter type required")?;
                args.push(self.primitive(ty)?);
            }
        }
        let result = self.primitive(result)?;
        Ok(Ty::Fn(self.sig(args, result)))
    }
    fn function_type(&mut self, node: P<Node>, expected: Option<usize>) -> Result<usize> {
        if let Some(i) = expected {
            return Ok(i);
        }
        let (params, result, _) = parts(node);
        let mut args = vec![];
        for p in params {
            let p = p.as_parameter_declaration();
            ensure!(
                p.initializer().is_none()
                    && p.question_token().is_none()
                    && p.dot_dot_dot_token().is_none(),
                "default/optional/rest native UI parameters unsupported"
            );
            args.push(if let Some(t) = p.type_() {
                self.annotation(t)?
            } else {
                self.inferred(p.name())?
            });
        }
        let result = if let Some(r) = result {
            self.annotation(r)?
        } else {
            let t = self.checker.get_type_at_location(node);
            let name = self.checker.type_to_string_exported(t);
            let (_, r) = name
                .rsplit_once("=> ")
                .context("native function return annotation required")?;
            self.primitive(r)?
        };
        Ok(self.sig(args, result))
    }
    fn decl_type(&mut self, d: &Decl) -> Result<Ty> {
        match d.node.kind() {
            Kind::FunctionDeclaration => Ok(Ty::Fn(self.function_type(d.node, None)?)),
            Kind::Parameter => {
                let p = d.node.as_parameter_declaration();
                if let Some(t) = p.type_() {
                    self.annotation(t)
                } else {
                    self.inferred(d.name)
                }
            }
            _ => {
                let v = d.node.as_variable_declaration();
                if let Some(t) = v.type_() {
                    self.annotation(t)
                } else if let Some(init) = v.initializer().filter(|n| function(*n)) {
                    Ok(Ty::Fn(self.function_type(init, None)?))
                } else if let Some(init) = v
                    .initializer()
                    .filter(|n| n.kind() == Kind::ObjectLiteralExpression)
                {
                    self.object_type(init)
                } else {
                    self.inferred(d.name)
                }
            }
        }
    }
    fn object_type(&mut self, node: P<Node>) -> Result<Ty> {
        let mut fields = Vec::new();
        for &p in node
            .as_object_literal_expression()
            .properties()
            .get()
            .nodes()
        {
            let (name, init) = match p.kind() {
                Kind::PropertyAssignment => {
                    let p = p.as_property_assignment();
                    (p.name(), p.initializer())
                }
                Kind::ShorthandPropertyAssignment => {
                    let p = p.as_shorthand_property_assignment();
                    (p.name(), p.name())
                }
                _ => bail!("plain native record fields required"),
            };
            ensure!(
                name.kind() == Kind::Identifier,
                "native record keys must be identifiers"
            );
            let ty = if init.kind() == Kind::ObjectLiteralExpression {
                self.object_type(init)?
            } else {
                self.inferred(init)?
            };
            fields.push((name.text().into(), ty));
        }
        Ok(self.record(fields))
    }
    fn string(&mut self, s: &str) -> String {
        let next = self.literals.len();
        let id = if let Some((id, _, _)) = self.literals.get(s) {
            *id
        } else {
            let (offset, length) = self.translator.insert_data_string(s);
            self.literals.insert(s.into(), (next, offset, length));
            next
        };
        format!("global.get $nui_literal_{id}")
    }
    fn adapt(&mut self, value: Value, expected: &Ty) -> Result<Value> {
        let (Ty::Fn(from), Ty::Fn(to)) = (&value.ty, expected) else {
            return Ok(value);
        };
        if from == to {
            return Ok(value);
        }
        let (from, to) = (*from, *to);
        let source = self.signatures[from].clone();
        let target = self.signatures[to].clone();
        ensure!(
            source.args.len() <= target.args.len()
                && source.args.iter().zip(&target.args).all(|(a, b)| a == b)
                && (target.result == Ty::Void || source.result == target.result),
            "native function adaptation requires compatible typed parameters and result"
        );
        if self.adapters.insert((from, to)) {
            let name = format!("nui_adapt_{from}_{to}");
            let mut code = format!(
                "(elem declare func ${name})\n(func ${name} (type $nui_sig_{to}) (param $env anyref) "
            );
            for (i, ty) in target.args.iter().enumerate() {
                code.push_str(&format!("(param $arg_{i} {}) ", ty.wat()));
            }
            if target.result != Ty::Void {
                code.push_str(&format!("(result {}) ", target.result.wat()));
            }
            code.push_str(&format!("(local $fn (ref null $nui_cb_{from}))\nlocal.get $env ref.cast (ref $nui_cb_{from}) local.tee $fn struct.get $nui_cb_{from} $env\n"));
            for i in 0..source.args.len() {
                code.push_str(&format!("local.get $arg_{i}\n"));
            }
            code.push_str(&format!(
                "local.get $fn struct.get $nui_cb_{from} $code call_ref $nui_sig_{from}\n"
            ));
            if target.result == Ty::Void && source.result != Ty::Void {
                code.push_str("drop\n");
            }
            code.push_str(")\n");
            self.functions.push(code);
        }
        Ok(Value {
            ty: Ty::Fn(to),
            code: format!(
                "{} ref.func $nui_adapt_{from}_{to} struct.new $nui_cb_{to}",
                value.code
            ),
        })
    }
    fn closure(
        &mut self,
        node: P<Node>,
        outer: &BTreeMap<usize, Binding>,
        expected: Option<usize>,
    ) -> Result<(Ty, usize, String)> {
        let sig = self.function_type(node, expected)?;
        let owner = node.to_bits();
        fn uses(node: P<Node>, checker: &mut Checker, ids: &mut BTreeSet<usize>) {
            if node.kind() == Kind::Identifier {
                if let Some(id) = symbol(checker, node) {
                    ids.insert(id);
                }
            }
            for n in children(node) {
                if node.kind() == Kind::FunctionDeclaration
                    && node.as_function_declaration().name() == Some(n)
                {
                    continue;
                }
                uses(n, checker, ids);
            }
        }
        let mut ids = BTreeSet::new();
        uses(node, self.checker, &mut ids);
        let captures: Vec<_> = ids
            .into_iter()
            .filter(|id| {
                outer.contains_key(id)
                    && self
                        .analysis
                        .decls
                        .get(id)
                        .is_some_and(|d| d.owner != owner)
            })
            .collect();
        let mut env_fields = vec![];
        let mut bindings = BTreeMap::new();
        let mut env_values = String::new();
        let env = self.envs.len();
        for (i, id) in captures.iter().enumerate() {
            let binding = &outer[id];
            let cell = self.cell(&binding.ty);
            env_fields.push(cell);
            env_values.push_str(&format!("{}\n", cell_reference(binding)));
            bindings.insert(
                *id,
                Binding {
                    ty: binding.ty.clone(),
                    place: Place::Capture(env, i, cell),
                    mutable: binding.mutable,
                },
            );
        }
        self.envs.push(env_fields);
        let index = self.next_fn;
        self.next_fn += 1;
        let label = if node.kind() == Kind::FunctionDeclaration {
            node.as_function_declaration()
                .name()
                .unwrap()
                .text()
                .to_owned()
        } else {
            format!("callback_at_{}", node.pos())
        };
        let label: String = label
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let wasm_name = format!("nui_fn_{index}_{label}");
        let mut emitter = Emitter::new(self, owner, sig, bindings)?;
        let (params, _, body) = parts(node);
        let signature = emitter.c.signatures[sig].clone();
        ensure!(
            params.len() <= signature.args.len(),
            "callback has too many parameters"
        );
        for (i, p) in params.iter().enumerate() {
            let p = p.as_parameter_declaration();
            let id = symbol(emitter.c.checker, p.name()).context("parameter symbol missing")?;
            let b = emitter.bindings[&id].clone();
            ensure!(
                b.ty == signature.args[i],
                "callback parameter representation mismatch"
            );
            if let Place::Cell(ref local, cell) = b.place {
                emitter.prelude.push_str(&format!(
                    "local.get $arg_{i} i32.const 1 struct.new $nui_cell_{cell} local.set {local}\n"
                ));
            } else {
                emitter.prelude.push_str(&format!(
                    "local.get $arg_{i} local.set {}\n",
                    local_name(&b)
                ));
            }
        }
        let body = body.context("native UI function needs a body")?;
        let code = if body.kind() == Kind::Block {
            emitter.block(body.statements())?
        } else {
            let value = emitter.expression(body, Some(&signature.result))?;
            if signature.result == Ty::Void {
                discard(value)
            } else {
                ensure!(
                    value.ty == signature.result,
                    "native callback return mismatch"
                );
                format!("{} return", value.code)
            }
        };
        let function = emitter.finish(&wasm_name, &code);
        self.functions.push(function);
        Ok((
            Ty::Fn(sig),
            sig,
            format!(
                "{env_values}struct.new $nui_env_{env} ref.func ${wasm_name} struct.new $nui_cb_{sig}"
            ),
        ))
    }
}
fn local_name(b: &Binding) -> String {
    match &b.place {
        Place::Local(n) | Place::Cell(n, _) => n.clone(),
        _ => unreachable!(),
    }
}
fn cell_reference(b: &Binding) -> String {
    match &b.place {
        Place::Cell(n, _) => format!("local.get {n}"),
        Place::Capture(env, field, _) => format!(
            "local.get $env ref.cast (ref $nui_env_{env}) struct.get $nui_env_{env} $v{field}"
        ),
        Place::Local(_) | Place::Field(..) => unreachable!("capture analysis must allocate a cell"),
    }
}
fn read(b: &Binding) -> String {
    match &b.place {
        Place::Local(n) => format!("local.get {n}"),
        Place::Field(local, record, field) => {
            format!("local.get {local} struct.get {record} {field}")
        }
        Place::Cell(_, cell) | Place::Capture(_, _, cell) => {
            format!("{} call $nui_read_{cell}", cell_reference(b))
        }
    }
}
fn discard(v: Value) -> String {
    if v.ty == Ty::Void {
        v.code
    } else {
        format!("{} drop", v.code)
    }
}
struct Emitter<'a, 'b> {
    c: &'a mut Compiler<'b>,
    sig: usize,
    bindings: BTreeMap<usize, Binding>,
    locals: Vec<(String, String)>,
    prelude: String,
    next: usize,
    loops: Vec<(String, String)>,
}
impl<'a, 'b> Emitter<'a, 'b> {
    fn new(
        c: &'a mut Compiler<'b>,
        owner: usize,
        sig: usize,
        mut bindings: BTreeMap<usize, Binding>,
    ) -> Result<Self> {
        let mut locals = vec![];
        let decls: Vec<_> = c
            .analysis
            .decls
            .iter()
            .filter(|(_, d)| d.owner == owner)
            .map(|(id, d)| (*id, d.clone()))
            .collect();
        for (id, d) in decls {
            let ty = c.decl_type(&d)?;
            ensure!(ty != Ty::Void, "void binding unsupported");
            let name = format!("$v_{id}");
            let place = if c.analysis.captured.contains(&id) {
                let cell = c.cell(&ty);
                locals.push((name.clone(), format!("(ref null $nui_cell_{cell})")));
                Place::Cell(name, cell)
            } else {
                locals.push((name.clone(), ty.wat()));
                Place::Local(name)
            };
            bindings.insert(
                id,
                Binding {
                    ty,
                    place,
                    mutable: d.mutable,
                },
            );
        }
        Ok(Self {
            c,
            sig,
            bindings,
            locals,
            prelude: String::new(),
            next: 0,
            loops: vec![],
        })
    }
    fn temp(&mut self, ty: &Ty) -> String {
        let name = format!("$t_{}", self.next);
        self.next += 1;
        self.locals.push((name.clone(), ty.wat()));
        name
    }
    fn write(&mut self, b: &Binding, value: Value, initialize: bool) -> Result<String> {
        ensure!(
            b.ty == value.ty,
            "native assignment {:?} ← {:?} unsupported",
            b.ty,
            value.ty
        );
        let tmp = self.temp(&b.ty);
        let mut code = format!("{} local.set {tmp}\n", value.code);
        match &b.place {
            Place::Local(n) => code.push_str(&format!("local.get {tmp} local.set {n}")),
            Place::Field(local, record, field) => code.push_str(&format!(
                "local.get {local} local.get {tmp} struct.set {record} {field}"
            )),
            Place::Cell(_, cell) | Place::Capture(_, _, cell) => {
                let r = cell_reference(b);
                if !initialize {
                    code.push_str(&format!("{r} struct.get $nui_cell_{cell} $ready i32.eqz if i32.const 3 call $br_check end\n"));
                }
                code.push_str(&format!(
                    "{r} local.get {tmp} struct.set $nui_cell_{cell} $value\n"
                ));
                if initialize {
                    code.push_str(&format!(
                        "{r} i32.const 1 struct.set $nui_cell_{cell} $ready"
                    ));
                }
            }
        }
        code.push_str(&format!("\nlocal.get {tmp}"));
        Ok(code)
    }
    fn lookup(&mut self, node: P<Node>) -> Result<Binding> {
        let id = symbol(self.c.checker, node).context("unknown native identifier")?;
        self.bindings
            .get(&id)
            .cloned()
            .with_context(|| format!("unknown native binding {}", node.text()))
    }
    fn block(&mut self, nodes: &[P<Node>]) -> Result<String> {
        let mut code = String::new();
        // Allocate only this lexical scope's captured cells before hoisted functions.
        for &node in nodes {
            let names: Vec<_> = match node.kind() {
                Kind::VariableStatement => node
                    .as_variable_statement()
                    .declaration_list()
                    .as_variable_declaration_list()
                    .declarations()
                    .get()
                    .nodes()
                    .iter()
                    .map(|n| n.as_variable_declaration().name())
                    .collect(),
                Kind::FunctionDeclaration => {
                    node.as_function_declaration().name().into_iter().collect()
                }
                _ => vec![],
            };
            for name in names {
                let b = self.lookup(name)?;
                if let Place::Cell(ref n, cell) = b.place {
                    code.push_str(&format!(
                        "{} i32.const 0 struct.new $nui_cell_{cell} local.set {n}\n",
                        b.ty.zero()
                    ));
                }
            }
        }
        for &node in nodes {
            if node.kind() == Kind::FunctionDeclaration {
                let b = self.lookup(node.as_function_declaration().name().unwrap())?;
                let Ty::Fn(sig) = b.ty else { unreachable!() };
                let (ty, _, code_fn) = self.c.closure(node, &self.bindings, Some(sig))?;
                let value = Value { ty, code: code_fn };
                code.push_str(&format!("{} drop\n", self.write(&b, value, true)?));
            }
        }
        for &node in nodes {
            code.push_str(&self.statement(node)?);
            code.push('\n');
        }
        Ok(code)
    }
    fn statement(&mut self, node: P<Node>) -> Result<String> {
        self.statement_inner(node)
            .with_context(|| format!("native UI {:?} at byte {}", node.kind(), node.pos()))
    }
    fn statement_inner(&mut self, node: P<Node>) -> Result<String> {
        Ok(match node.kind() {
            Kind::FunctionDeclaration | Kind::TypeAliasDeclaration | Kind::EmptyStatement => {
                String::new()
            }
            Kind::Block => self.block(node.statements())?,
            Kind::VariableStatement => {
                let list = node.as_variable_statement().declaration_list();
                let constant = list.flags().contains(NodeFlags::Const);
                let mut out = String::new();
                for &decl in list
                    .as_variable_declaration_list()
                    .declarations()
                    .get()
                    .nodes()
                {
                    let v = decl.as_variable_declaration();
                    let b = self.lookup(v.name())?;
                    let id = symbol(self.c.checker, v.name()).unwrap();
                    self.bindings.get_mut(&id).unwrap().mutable = !constant;
                    let init = v
                        .initializer()
                        .context("native UI declarations require an initializer")?;
                    let value = self.expression(init, Some(&b.ty))?;
                    out.push_str(&format!("{} drop\n", self.write(&b, value, true)?));
                }
                out
            }
            Kind::ExpressionStatement => {
                discard(self.expression(node.expression().unwrap(), None)?)
            }
            Kind::ReturnStatement => {
                let result = self.c.signatures[self.sig].result.clone();
                if let Some(expr) = node.expression() {
                    let v = self.expression(expr, Some(&result))?;
                    if result == Ty::Void {
                        format!("{} return", discard(v))
                    } else {
                        ensure!(v.ty == result, "native return type mismatch");
                        format!("{} return", v.code)
                    }
                } else {
                    ensure!(result == Ty::Void, "value required by native return type");
                    "return".into()
                }
            }
            Kind::IfStatement => {
                let i = node.as_if_statement();
                let v = self.expression(i.expression(), None)?;
                let yes = self.statement(i.then_statement())?;
                let no = i
                    .else_statement()
                    .map(|n| self.statement(n))
                    .transpose()?
                    .unwrap_or_default();
                format!("{} if\n{yes}\nelse\n{no}\nend", self.truth(v)?)
            }
            Kind::ForStatement => {
                let f = node.as_for_statement();
                let index = self.next;
                self.next += 1;
                let done = format!("$done_{index}");
                let again = format!("$loop_{index}");
                let next = format!("$next_{index}");
                self.loops.push((done.clone(), next.clone()));
                let mut init = String::new();
                let mut iteration = String::new();
                if let Some(n) = f.initializer() {
                    if n.kind() == Kind::VariableDeclarationList {
                        let constant = n.flags().contains(NodeFlags::Const);
                        for &d in n
                            .as_variable_declaration_list()
                            .declarations()
                            .get()
                            .nodes()
                        {
                            let d = d.as_variable_declaration();
                            let b = self.lookup(d.name())?;
                            let id = symbol(self.c.checker, d.name()).unwrap();
                            self.bindings.get_mut(&id).unwrap().mutable = !constant;
                            if let Place::Cell(ref name, cell) = b.place {
                                init.push_str(&format!(
                                    "{} i32.const 0 struct.new $nui_cell_{cell} local.set {name}\n",
                                    b.ty.zero()
                                ));
                                iteration.push_str(&format!(
                                    "{} i32.const 1 struct.new $nui_cell_{cell} local.set {name}\n",
                                    read(&b)
                                ));
                            }
                            let v = self.expression(
                                d.initializer().context("for initializer required")?,
                                Some(&b.ty),
                            )?;
                            init.push_str(&format!("{} drop\n", self.write(&b, v, true)?));
                        }
                    } else {
                        init = discard(self.expression(n, None)?);
                    }
                }
                let condition = if let Some(c) = f.condition() {
                    let v = self.expression(c, None)?;
                    self.truth(v)?
                } else {
                    "i32.const 1".into()
                };
                let body = self.statement(f.statement())?;
                let update = if let Some(n) = f.incrementor() {
                    discard(self.expression(n, None)?)
                } else {
                    String::new()
                };
                self.loops.pop();
                format!(
                    "{init}\nblock {done} loop {again}\n{condition} i32.eqz br_if {done}\nblock {next}\n{body}\nend\n{iteration}\n{update}\nbr {again}\nend end"
                )
            }
            Kind::WhileStatement => {
                let f = node.as_while_statement();
                let index = self.next;
                self.next += 1;
                let done = format!("$done_{index}");
                let again = format!("$loop_{index}");
                self.loops.push((done.clone(), again.clone()));
                let v = self.expression(f.expression(), None)?;
                let condition = self.truth(v)?;
                let body = self.statement(f.statement())?;
                self.loops.pop();
                format!(
                    "block {done} loop {again}\n{condition} i32.eqz br_if {done}\n{body}\nbr {again}\nend end"
                )
            }
            Kind::BreakStatement => {
                format!("br {}", self.loops.last().context("break outside loop")?.0)
            }
            Kind::ContinueStatement => format!(
                "br {}",
                self.loops.last().context("continue outside loop")?.1
            ),
            _ => bail!("syntax {:?} is outside the native UI subset", node.kind()),
        })
    }
    fn truth(&mut self, v: Value) -> Result<String> {
        Ok(match v.ty {
            Ty::Number => format!("{} f64.abs f64.const 0 f64.gt", v.code),
            Ty::Bool => v.code,
            Ty::Node => format!("{} i64.eqz i32.eqz", v.code),
            Ty::String => format!("{} struct.get $String $length i32.eqz i32.eqz", v.code),
            Ty::Void => bail!("void condition"),
            _ => format!("{} ref.is_null i32.eqz", v.code),
        })
    }
    fn boxed(&mut self, v: Value) -> Result<String> {
        Ok(match v.ty {
            Ty::Number => format!("{} call $new_number", v.code),
            Ty::Bool => format!("{} call $new_boolean", v.code),
            Ty::String => v.code,
            _ => bail!("only scalar values can cross the native console/String boundary"),
        })
    }
    fn stringified(&mut self, v: Value) -> Result<String> {
        if v.ty == Ty::String {
            return Ok(v.code);
        }
        let boxed = self.boxed(v)?;
        Ok(format!("{boxed} call $ToString"))
    }
    fn expression(&mut self, node: P<Node>, expected: Option<&Ty>) -> Result<Value> {
        let result = self.expression_inner(node, expected).and_then(|value| {
            if let Some(expected) = expected {
                self.c.adapt(value, expected)
            } else {
                Ok(value)
            }
        });
        result.with_context(|| {
            format!(
                "native UI expression {:?} at byte {}",
                node.kind(),
                node.pos()
            )
        })
    }
    fn expression_inner(&mut self, node: P<Node>, expected: Option<&Ty>) -> Result<Value> {
        let value = match node.kind() {
            Kind::NumericLiteral => Value {
                ty: Ty::Number,
                code: format!("f64.const {}", node.text().parse::<f64>()?),
            },
            Kind::StringLiteral | Kind::NoSubstitutionTemplateLiteral => Value {
                ty: Ty::String,
                code: self.c.string(node.text()),
            },
            Kind::TrueKeyword | Kind::FalseKeyword => Value {
                ty: Ty::Bool,
                code: format!("i32.const {}", i32::from(node.kind() == Kind::TrueKeyword)),
            },
            Kind::NullKeyword => {
                let ty = expected
                    .filter(|t| {
                        matches!(
                            t,
                            Ty::Rect | Ty::Node | Ty::Fn(_) | Ty::Event | Ty::Record(_)
                        )
                    })
                    .cloned()
                    .unwrap_or(Ty::Node);
                Value {
                    code: ty.zero(),
                    ty,
                }
            }
            Kind::Identifier => {
                let b = self.lookup(node)?;
                Value {
                    ty: b.ty.clone(),
                    code: read(&b),
                }
            }
            Kind::ParenthesizedExpression => {
                return self.expression(node.expression().unwrap(), expected);
            }
            Kind::ArrowFunction | Kind::FunctionExpression => {
                let e = if let Some(Ty::Fn(i)) = expected {
                    Some(*i)
                } else {
                    None
                };
                let (ty, _, code) = self.c.closure(node, &self.bindings, e)?;
                Value { ty, code }
            }
            Kind::PropertyAccessExpression => {
                let p = node.as_property_access_expression();
                ensure!(
                    p.question_dot_token().is_none(),
                    "optional access unsupported in native UI"
                );
                let key = p.name().text();
                if p.expression().kind() == Kind::Identifier && p.expression().text() == "ui" {
                    ensure!(key == "root", "native UI method needs a call");
                    Value {
                        ty: Ty::Node,
                        code: "global.get $br_root".into(),
                    }
                } else {
                    let object = self.expression(p.expression(), None)?;
                    self.field(object, key)?
                }
            }
            Kind::CallExpression => self.call(node)?,
            Kind::BinaryExpression => self.binary(node)?,
            Kind::PrefixUnaryExpression => {
                let u = node.as_prefix_unary_expression();
                match u.operator() {
                    Kind::PlusPlusToken | Kind::MinusMinusToken => self.update(
                        u.operand(),
                        if u.operator() == Kind::PlusPlusToken {
                            1.
                        } else {
                            -1.
                        },
                        false,
                    )?,
                    Kind::ExclamationToken => {
                        let v = self.expression(u.operand(), None)?;
                        Value {
                            ty: Ty::Bool,
                            code: format!("{} i32.eqz", self.truth(v)?),
                        }
                    }
                    Kind::MinusToken | Kind::PlusToken => {
                        let v = self.expression(u.operand(), Some(&Ty::Number))?;
                        ensure!(v.ty == Ty::Number, "numeric unary operand required");
                        Value {
                            ty: Ty::Number,
                            code: format!(
                                "{} {}",
                                v.code,
                                if u.operator() == Kind::MinusToken {
                                    "f64.neg"
                                } else {
                                    ""
                                }
                            ),
                        }
                    }
                    _ => bail!("native unary operator unsupported"),
                }
            }
            Kind::PostfixUnaryExpression => {
                let u = node.as_postfix_unary_expression();
                self.update(
                    u.operand(),
                    if u.operator() == Kind::PlusPlusToken {
                        1.
                    } else {
                        -1.
                    },
                    true,
                )?
            }
            Kind::ConditionalExpression => {
                let c = node.as_conditional_expression();
                let v = self.expression(c.condition(), None)?;
                let condition = self.truth(v)?;
                let yes = self.expression(c.when_true(), expected)?;
                let no = self.expression(c.when_false(), Some(&yes.ty))?;
                ensure!(
                    yes.ty == no.ty,
                    "native conditional branch types must match"
                );
                Value {
                    ty: yes.ty.clone(),
                    code: format!(
                        "{condition} if (result {})\n{}\nelse\n{}\nend",
                        yes.ty.wat(),
                        yes.code,
                        no.code
                    ),
                }
            }
            Kind::TemplateExpression => {
                let t = node.as_template_expression();
                let mut code = self.c.string(t.head().text());
                for &span in t.template_spans().get().nodes() {
                    let span = span.as_template_span();
                    let v = self.expression(span.expression(), None)?;
                    code = format!(
                        "{code}\n{} call $add\n{} call $add",
                        self.stringified(v)?,
                        self.c.string(span.literal().text())
                    );
                }
                Value {
                    ty: Ty::String,
                    code: format!("{code} ref.cast (ref $String)"),
                }
            }
            Kind::ObjectLiteralExpression => {
                let mut values = vec![];
                let mut fields = vec![];
                let mut prefix = String::new();
                for &p in node
                    .as_object_literal_expression()
                    .properties()
                    .get()
                    .nodes()
                {
                    let (name, init) = if p.kind() == Kind::PropertyAssignment {
                        let p = p.as_property_assignment();
                        (p.name(), p.initializer())
                    } else if p.kind() == Kind::ShorthandPropertyAssignment {
                        let p = p.as_shorthand_property_assignment();
                        (p.name(), p.name())
                    } else {
                        bail!("plain native record fields required")
                    };
                    ensure!(
                        name.kind() == Kind::Identifier,
                        "native record keys must be identifiers"
                    );
                    let v = self.expression(init, None)?;
                    ensure!(v.ty != Ty::Void, "void record field");
                    let tmp = self.temp(&v.ty);
                    prefix.push_str(&format!("{} local.set {tmp}\n", v.code));
                    fields.push((name.text().into(), v.ty.clone()));
                    values.push((name.text(), tmp));
                }
                let ty = self.c.record(fields);
                let Ty::Record(i) = ty else { unreachable!() };
                for (key, _) in &self.c.records[i] {
                    let (_, tmp) = values.iter().find(|(n, _)| *n == key).unwrap();
                    prefix.push_str(&format!("local.get {tmp}\n"));
                }
                Value {
                    ty,
                    code: format!("{prefix}struct.new $nui_record_{i}"),
                }
            }
            _ => bail!(
                "expression {:?} is outside the native UI subset",
                node.kind()
            ),
        };
        Ok(value)
    }
    fn field(&mut self, object: Value, key: &str) -> Result<Value> {
        let (ty, tail) = match &object.ty {
            Ty::Record(i) => {
                let (index, (_, ty)) = self.c.records[*i]
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p.0 == key)
                    .context("unknown native record field")?;
                (ty.clone(), format!("struct.get $nui_record_{i} $v{index}"))
            }
            Ty::Rect => {
                ensure!(
                    ["x", "y", "width", "height"].contains(&key),
                    "unknown bounds field"
                );
                (Ty::Number, format!("struct.get $nui_rect ${key}"))
            }
            Ty::String if key == "length" => (
                Ty::Number,
                "struct.get $String $length f64.convert_i32_u".into(),
            ),
            Ty::Event => match key {
                "target" => (Ty::Node, "struct.get $nui_event $target".into()),
                "currentTarget" => (Ty::Node, "struct.get $nui_event $current".into()),
                "type" => (
                    Ty::String,
                    "struct.get $nui_event $kind call $nui_event_name ref.cast (ref $String)"
                        .into(),
                ),
                "timestamp" => (Ty::Number, "struct.get $nui_event $time".into()),
                "x" | "y" | "pointerId" | "button" | "buttons" | "deltaX" | "deltaY" | "width"
                | "height" => {
                    let field = match key {
                        "pointerId" => "pointer",
                        "deltaX" | "width" => "a",
                        "deltaY" | "height" => "b",
                        s => s,
                    };
                    (Ty::Number, format!("struct.get $nui_event ${field}"))
                }
                "value" | "key" => {
                    self.c.event_text = true;
                    (
                        Ty::String,
                        "struct.get $nui_event $text ref.cast (ref $String)".into(),
                    )
                }
                "code" => {
                    self.c.event_code = true;
                    (
                        Ty::String,
                        "struct.get $nui_event $code ref.cast (ref $String)".into(),
                    )
                }
                "defaultPrevented" => (Ty::Bool, "struct.get $nui_event $prevented".into()),
                "cancelable" | "shiftKey" | "ctrlKey" | "altKey" | "metaKey" | "repeat"
                | "checked" | "focused" => {
                    let mask = match key {
                        "cancelable" => 1,
                        "shiftKey" => 2,
                        "ctrlKey" => 4,
                        "altKey" => 8,
                        "metaKey" => 16,
                        "repeat" => 32,
                        "checked" => 64,
                        _ => 128,
                    };
                    (
                        Ty::Bool,
                        format!(
                            "struct.get $nui_event $flags i32.const {mask} i32.and i32.eqz i32.eqz"
                        ),
                    )
                }
                _ => bail!("unknown native event field {key}"),
            },
            _ => bail!("native field access requires a record/event/bounds value"),
        };
        Ok(Value {
            ty,
            code: format!("{} {tail}", object.code),
        })
    }
    fn update(&mut self, node: P<Node>, amount: f64, postfix: bool) -> Result<Value> {
        let (b, prefix) = self.lvalue(node)?;
        ensure!(b.ty == Ty::Number, "numeric update required");
        let old = self.temp(&Ty::Number);
        let v = Value {
            ty: Ty::Number,
            code: format!("{} local.tee {old} f64.const {amount} f64.add", read(&b)),
        };
        let set = self.write_lvalue(&b, v)?;
        Ok(Value {
            ty: Ty::Number,
            code: if postfix {
                format!("{prefix}\n{set} drop local.get {old}")
            } else {
                format!("{prefix}\n{set}")
            },
        })
    }
    fn lvalue(&mut self, node: P<Node>) -> Result<(Binding, String)> {
        if node.kind() == Kind::PropertyAccessExpression {
            let p = node.as_property_access_expression();
            ensure!(
                p.question_dot_token().is_none(),
                "optional native assignment unsupported"
            );
            let receiver = self.expression(p.expression(), None)?;
            let (ty, record, field) = match &receiver.ty {
                Ty::Record(i) => {
                    let (index, (_, ty)) = self.c.records[*i]
                        .iter()
                        .enumerate()
                        .find(|(_, v)| v.0 == p.name().text())
                        .context("unknown native record field")?;
                    (ty.clone(), format!("$nui_record_{i}"), format!("$v{index}"))
                }
                Ty::Event if p.name().text() == "defaultPrevented" => {
                    (Ty::Bool, "$nui_event".into(), "$prevented".into())
                }
                _ => bail!("native assignment requires a mutable record field"),
            };
            let tmp = self.temp(&receiver.ty);
            return Ok((
                Binding {
                    ty,
                    place: Place::Field(tmp.clone(), record, field),
                    mutable: true,
                },
                format!("{} local.set {tmp}", receiver.code),
            ));
        }
        ensure!(
            node.kind() == Kind::Identifier,
            "native assignment currently requires a local or captured binding"
        );
        let b = self.lookup(node)?;
        ensure!(b.mutable, "cannot assign immutable native binding");
        Ok((b, String::new()))
    }
    fn write_lvalue(&mut self, b: &Binding, v: Value) -> Result<String> {
        self.write(b, v, false)
    }
    fn binary(&mut self, node: P<Node>) -> Result<Value> {
        let b = node.as_binary_expression();
        let op = b.operator_token().kind();
        if matches!(
            op,
            Kind::EqualsToken
                | Kind::PlusEqualsToken
                | Kind::MinusEqualsToken
                | Kind::AsteriskEqualsToken
                | Kind::SlashEqualsToken
        ) {
            let (target, prefix) = self.lvalue(b.left())?;
            let right = self.expression(b.right(), Some(&target.ty))?;
            let v = if op == Kind::EqualsToken {
                right
            } else {
                self.arithmetic(
                    match op {
                        Kind::PlusEqualsToken => Kind::PlusToken,
                        Kind::MinusEqualsToken => Kind::MinusToken,
                        Kind::AsteriskEqualsToken => Kind::AsteriskToken,
                        _ => Kind::SlashToken,
                    },
                    Value {
                        ty: target.ty.clone(),
                        code: read(&target),
                    },
                    right,
                )?
            };
            let code = self.write_lvalue(&target, v)?;
            return Ok(Value {
                ty: target.ty,
                code: format!("{prefix}\n{code}"),
            });
        }
        let left = self.expression(b.left(), None)?;
        if matches!(op, Kind::AmpersandAmpersandToken | Kind::BarBarToken) {
            let tmp = self.temp(&left.ty);
            let ty = left.ty.clone();
            let condition = self.truth(Value {
                ty: ty.clone(),
                code: format!("local.get {tmp}"),
            })?;
            let right = self.expression(b.right(), Some(&ty))?;
            ensure!(
                right.ty == ty,
                "native logical operands must have matching representations"
            );
            let condition = if op == Kind::BarBarToken {
                format!("{condition} i32.eqz")
            } else {
                condition
            };
            return Ok(Value {
                ty: ty.clone(),
                code: format!(
                    "{} local.set {tmp}\n{condition} if (result {})\n{}\nelse local.get {tmp} end",
                    left.code,
                    ty.wat(),
                    right.code
                ),
            });
        }
        let right = self.expression(b.right(), Some(&left.ty))?;
        if matches!(
            op,
            Kind::PlusToken
                | Kind::MinusToken
                | Kind::AsteriskToken
                | Kind::SlashToken
                | Kind::PercentToken
        ) {
            return self.arithmetic(op, left, right);
        }
        ensure!(
            left.ty == right.ty,
            "native comparisons require matching representations"
        );
        let tail = match left.ty {
            Ty::Number => match op {
                Kind::LessThanToken => "f64.lt",
                Kind::LessThanEqualsToken => "f64.le",
                Kind::GreaterThanToken => "f64.gt",
                Kind::GreaterThanEqualsToken => "f64.ge",
                Kind::EqualsEqualsToken | Kind::EqualsEqualsEqualsToken => "f64.eq",
                Kind::ExclamationEqualsToken | Kind::ExclamationEqualsEqualsToken => "f64.ne",
                _ => bail!("native operator unsupported"),
            }
            .into(),
            _ => {
                ensure!(
                    matches!(
                        op,
                        Kind::EqualsEqualsEqualsToken | Kind::ExclamationEqualsEqualsToken
                    ),
                    "native nonnumeric comparison requires strict equality"
                );
                let compare = match left.ty {
                    Ty::Node => "i64.eq",
                    Ty::Bool => "i32.eq",
                    Ty::String => "call $strict_equal i31.get_u",
                    _ => "ref.eq",
                };
                format!(
                    "{compare} {}",
                    if op == Kind::ExclamationEqualsEqualsToken {
                        "i32.eqz"
                    } else {
                        ""
                    }
                )
            }
        };
        Ok(Value {
            ty: Ty::Bool,
            code: format!("{}\n{}\n{tail}", left.code, right.code),
        })
    }
    fn arithmetic(&mut self, op: Kind, left: Value, right: Value) -> Result<Value> {
        if op == Kind::PlusToken && (left.ty == Ty::String || right.ty == Ty::String) {
            let left = self.stringified(left)?;
            let right = self.stringified(right)?;
            return Ok(Value {
                ty: Ty::String,
                code: format!("{left}\n{right}\ncall $add ref.cast (ref $String)"),
            });
        }
        ensure!(
            left.ty == Ty::Number && right.ty == Ty::Number,
            "native arithmetic requires proven numbers"
        );
        let tail = match op {
            Kind::PlusToken => "f64.add",
            Kind::MinusToken => "f64.sub",
            Kind::AsteriskToken => "f64.mul",
            Kind::SlashToken => "f64.div",
            _ => bail!("native remainder unsupported"),
        };
        Ok(Value {
            ty: Ty::Number,
            code: format!("{}\n{}\n{tail}", left.code, right.code),
        })
    }
    fn call(&mut self, node: P<Node>) -> Result<Value> {
        let call = node.as_call_expression();
        ensure!(
            call.type_arguments().is_none() && call.question_dot_token().is_none(),
            "generic/optional native calls unsupported"
        );
        let callee = call.expression();
        let args = call.arguments().get().nodes();
        if callee.kind() == Kind::PropertyAccessExpression {
            let p = callee.as_property_access_expression();
            let method = p.name().text();
            if p.expression().kind() == Kind::Identifier {
                match p.expression().text() {
                    "ui" => return self.ui_call(method, args),
                    "console" if method == "log" => {
                        ensure!(args.len() <= 16, "console argument limit");
                        let tmp = format!("$log_{}", self.next);
                        self.next += 1;
                        self.locals.push((tmp.clone(), "(ref null $JSArgs)".into()));
                        let mut code = format!(
                            "i32.const {} array.new_default $JSArgs local.set {tmp}\n",
                            args.len()
                        );
                        for (i, &arg) in args.iter().enumerate() {
                            let v = self.expression(arg, None)?;
                            let code_v = self.boxed(v)?;
                            code.push_str(&format!(
                                "local.get {tmp} i32.const {i} {code_v} array.set $JSArgs\n"
                            ));
                        }
                        code.push_str(&format!("local.get {tmp} ref.as_non_null call $log"));
                        return Ok(Value { ty: Ty::Void, code });
                    }
                    "Math" if method == "sqrt" => {
                        ensure!(args.len() == 1, "sqrt requires one argument");
                        let v = self.expression(args[0], Some(&Ty::Number))?;
                        ensure!(v.ty == Ty::Number, "sqrt needs number");
                        return Ok(Value {
                            ty: Ty::Number,
                            code: format!("{} f64.sqrt", v.code),
                        });
                    }
                    _ => {}
                }
            }
            if method == "preventDefault" {
                ensure!(args.is_empty(), "preventDefault takes no arguments");
                let v = self.expression(p.expression(), Some(&Ty::Event))?;
                ensure!(v.ty == Ty::Event, "preventDefault requires UiEvent");
                let tmp = self.temp(&Ty::Event);
                return Ok(Value {
                    ty: Ty::Void,
                    code: format!(
                        "{} local.set {tmp}\nlocal.get {tmp} struct.get $nui_event $flags i32.const 1 i32.and if local.get {tmp} i32.const 1 struct.set $nui_event $prevented end",
                        v.code
                    ),
                });
            }
        }
        if callee.kind() == Kind::Identifier && callee.text() == "String" {
            ensure!(args.len() == 1, "String requires one argument");
            let v = self.expression(args[0], None)?;
            return Ok(Value {
                ty: Ty::String,
                code: self.stringified(v)?,
            });
        }
        let f = self.expression(callee, None)?;
        let Ty::Fn(sig) = f.ty else {
            bail!("native call requires a typed function")
        };
        let signature = self.c.signatures[sig].clone();
        ensure!(
            args.len() == signature.args.len(),
            "native argument count mismatch"
        );
        let tmp = self.temp(&Ty::Fn(sig));
        let mut code = format!(
            "{} local.set {tmp}\nlocal.get {tmp} struct.get $nui_cb_{sig} $env\n",
            f.code
        );
        for (&arg, ty) in args.iter().zip(&signature.args) {
            let v = self.expression(arg, Some(ty))?;
            ensure!(v.ty == *ty, "native argument representation mismatch");
            code.push_str(&v.code);
            code.push('\n');
        }
        code.push_str(&format!(
            "local.get {tmp} struct.get $nui_cb_{sig} $code call_ref $nui_sig_{sig}"
        ));
        Ok(Value {
            ty: signature.result,
            code,
        })
    }
    fn ui_call(&mut self, name: &str, args: &[P<Node>]) -> Result<Value> {
        let (params, result, helper) = match name {
            "createElement" => (vec![Ty::String], Ty::Node, "create_element"),
            "createTextNode" => (vec![Ty::String], Ty::Node, "create_text_node"),
            "appendChild" => (vec![Ty::Node, Ty::Node], Ty::Void, "append"),
            "insertBefore" => (vec![Ty::Node, Ty::Node, Ty::Node], Ty::Void, "insert"),
            "removeChild" => (vec![Ty::Node, Ty::Node], Ty::Void, "remove"),
            "setTextContent" => (vec![Ty::Node, Ty::String], Ty::Void, "set_text_content"),
            "setAttribute" => (
                vec![Ty::Node, Ty::String, Ty::String],
                Ty::Void,
                "set_attribute",
            ),
            "removeAttribute" => (vec![Ty::Node, Ty::String], Ty::Void, "remove_attribute"),
            "setStyleProperty" => (
                vec![Ty::Node, Ty::String, Ty::String],
                Ty::Void,
                "set_style_property",
            ),
            "removeStyleProperty" => (
                vec![Ty::Node, Ty::String],
                Ty::Void,
                "remove_style_property",
            ),
            "setControlText" => (vec![Ty::Node, Ty::String], Ty::Void, "set_control_text"),
            "setControlChecked" => (vec![Ty::Node, Ty::Bool], Ty::Void, "set_control_checked"),
            "focus" => (vec![Ty::Node], Ty::Void, "focus"),
            "scrollTo" => (
                vec![Ty::Node, Ty::Number, Ty::Number],
                Ty::Void,
                "scroll_to",
            ),
            "capturePointer" => (vec![Ty::Node, Ty::Number], Ty::Void, "capture_pointer"),
            "releasePointer" => (vec![Ty::Number], Ty::Void, "release_pointer"),
            "getBounds" => (vec![Ty::Node], Ty::Rect, "bounds"),
            "release" => (vec![Ty::Node], Ty::Void, "release"),
            "destroy" => (vec![Ty::Node], Ty::Void, "destroy"),
            "requestAnimationFrame" => (vec![Ty::Fn(1)], Ty::Void, "request_frame"),
            "on" => {
                ensure!(
                    args.len() == 3,
                    "ui.on requires node, event name and callback"
                );
                let n = self.expression(args[0], Some(&Ty::Node))?;
                let k = self.expression(args[1], Some(&Ty::String))?;
                let f = self.expression(args[2], Some(&Ty::Fn(0)))?;
                ensure!(
                    n.ty == Ty::Node && k.ty == Ty::String && f.ty == Ty::Fn(0),
                    "ui.on argument mismatch"
                );
                return Ok(Value {
                    ty: Ty::Fn(2),
                    code: format!(
                        "{}\n{} call $nui_event_kind\n{} call $nui_on",
                        n.code, k.code, f.code
                    ),
                });
            }
            _ => bail!("unknown native UI method {name}"),
        };
        ensure!(
            args.len() == params.len(),
            "ui.{name} argument count mismatch"
        );
        let mut code = String::new();
        for (&arg, ty) in args.iter().zip(&params) {
            let v = self.expression(arg, Some(ty))?;
            ensure!(v.ty == *ty, "ui.{name} requires {:?}, got {:?}", ty, v.ty);
            code.push_str(&v.code);
            code.push('\n');
        }
        code.push_str(&format!("call $nui_{helper}"));
        Ok(Value { ty: result, code })
    }
    fn finish(self, name: &str, body: &str) -> String {
        let signature = &self.c.signatures[self.sig];
        let mut code = format!(
            "(elem declare func ${name})\n(func ${name} (type $nui_sig_{}) (param $env anyref) ",
            self.sig
        );
        for (i, ty) in signature.args.iter().enumerate() {
            code.push_str(&format!("(param $arg_{i} {}) ", ty.wat()));
        }
        if signature.result != Ty::Void {
            code.push_str(&format!("(result {}) ", signature.result.wat()));
        }
        for (name, ty) in self.locals {
            code.push_str(&format!("(local {name} {ty}) "));
        }
        code.push_str(&format!(
            "\n{}\n{body}\n{}\n)\n",
            self.prelude,
            if signature.result == Ty::Void {
                ""
            } else {
                "unreachable"
            }
        ));
        code
    }
}

fn native_helpers(c: &mut Compiler<'_>) -> String {
    let mut out = String::new();
    // String staging uses the same bounded encoder as the generic browser SDK.
    for (name, params, result) in [
        ("create_element", vec![Ty::String], Ty::Node),
        ("create_text_node", vec![Ty::String], Ty::Node),
        ("set_text_content", vec![Ty::Node, Ty::String], Ty::Void),
        (
            "set_attribute",
            vec![Ty::Node, Ty::String, Ty::String],
            Ty::Void,
        ),
        ("remove_attribute", vec![Ty::Node, Ty::String], Ty::Void),
        (
            "set_style_property",
            vec![Ty::Node, Ty::String, Ty::String],
            Ty::Void,
        ),
        (
            "remove_style_property",
            vec![Ty::Node, Ty::String],
            Ty::Void,
        ),
        ("set_control_text", vec![Ty::Node, Ty::String], Ty::Void),
        ("set_control_checked", vec![Ty::Node, Ty::Bool], Ty::Void),
        ("focus", vec![Ty::Node], Ty::Void),
        (
            "scroll_to",
            vec![Ty::Node, Ty::Number, Ty::Number],
            Ty::Void,
        ),
        ("capture_pointer", vec![Ty::Node, Ty::Number], Ty::Void),
        ("release_pointer", vec![Ty::Number], Ty::Void),
    ] {
        out.push_str(&format!("(func $nui_{name} "));
        for (i, ty) in params.iter().enumerate() {
            out.push_str(&format!("(param $a{i} {}) ", ty.wat()));
        }
        if result != Ty::Void {
            out.push_str(&format!("(result {}) ", result.wat()));
        }
        for (i, ty) in params.iter().enumerate() {
            if *ty == Ty::String {
                out.push_str(&format!("(local $len{i} i32) "));
            }
        }
        let mut slot = 0;
        for (i, ty) in params.iter().enumerate() {
            if *ty == Ty::String {
                out.push_str(&format!("\nlocal.get $a{i} global.get $br_memory i32.const {} i32.add call $br_encode local.set $len{i}",slot*65536));
                slot += 1;
            }
        }
        slot = 0;
        for (i, ty) in params.iter().enumerate() {
            out.push('\n');
            if *ty == Ty::String {
                out.push_str(&format!(
                    "global.get $br_memory i32.const {} i32.add local.get $len{i}",
                    slot * 65536
                ));
                slot += 1;
            } else {
                out.push_str(&format!("local.get $a{i}"));
                if *ty == Ty::Number {
                    out.push_str(if name == "scroll_to" {
                        " f32.demote_f64"
                    } else {
                        " call $new_number call $ToInt32"
                    });
                }
            }
        }
        out.push_str(&format!("\ncall $br_host_{name}\n"));
        if result == Ty::Node {
            out.push_str("call $nui_register");
        } else {
            out.push_str("call $br_check");
        }
        if name == "set_text_content" {
            out.push_str("\nlocal.get $a0 call $nui_clear_children");
        }
        out.push_str(")\n");
    }
    out.push_str(r#"
(func $nui_append (param $p i64)(param $c i64)
 local.get $p local.get $c call $br_host_append_child call $br_check local.get $p local.get $c i64.const 0 call $nui_attach)
(func $nui_insert (param $p i64)(param $c i64)(param $b i64)
 local.get $p local.get $c local.get $b call $br_host_insert_before call $br_check local.get $p local.get $c local.get $b call $nui_attach)
(func $nui_remove (param $p i64)(param $c i64)
 local.get $p local.get $c call $br_host_remove_child call $br_check local.get $c call $nui_detach)
(func $nui_release (param $n i64)(local $m (ref $nui_meta))
 local.get $n call $nui_need local.set $m
 local.get $n global.get $br_root i64.eq local.get $m struct.get $nui_meta $parent i64.eqz i32.eqz i32.or local.get $m struct.get $nui_meta $child i64.eqz i32.eqz i32.or if i32.const 3 call $br_check end
 local.get $n call $br_host_release_handle call $br_check local.get $n call $nui_forget)
(func $nui_destroy (param $n i64)(local $m (ref $nui_meta))
 local.get $n call $nui_need local.set $m
 local.get $n global.get $br_root i64.eq local.get $m struct.get $nui_meta $parent i64.eqz i32.eqz i32.or if i32.const 3 call $br_check end
 local.get $n call $br_host_destroy_detached_subtree call $br_check local.get $n call $nui_forget)
"#);
    let names = [
        "",
        "click",
        "pointerdown",
        "pointermove",
        "pointerup",
        "pointercancel",
        "wheel",
        "keydown",
        "keyup",
        "textinput",
        "valuechange",
        "focuschange",
        "resize",
    ];
    out.push_str("(func $nui_event_kind (param $name anyref)(result i32)\n");
    for (i, name) in names.iter().enumerate().skip(1) {
        let s = c.string(name);
        out.push_str(&format!(
            "local.get $name {s} call $strict_equal i31.get_u if i32.const {i} return end\n"
        ));
    }
    out.push_str("i32.const 0)\n");
    out.push_str("(func $nui_event_name (param $kind i32)(result anyref)\n");
    for (i, name) in names.iter().enumerate().skip(1) {
        let s = c.string(name);
        out.push_str(&format!(
            "local.get $kind i32.const {i} i32.eq if {s} return end\n"
        ));
    }
    let empty = c.string("");
    out.push_str(&format!("{empty})\n"));
    out
}
fn event_delivery(c: &Compiler<'_>) -> String {
    let mut code=r#"
(func $nui_event (param $target i64)(param $kind i32)(result i32)
 (local $at i64)(local $m (ref null $nui_meta))(local $cb (ref null $nui_cb_0))(local $e (ref null $nui_event))
 local.get $kind i32.const 1 i32.lt_u local.get $kind i32.const 12 i32.gt_u i32.or if i32.const 0 return end
 local.get $target local.set $at local.get $at i64.eqz if global.get $br_root local.set $at end
 block $interested loop $scan
  local.get $at local.get $kind call $nui_handler ref.is_null i32.eqz br_if $interested
  local.get $at call $nui_find local.tee $m ref.is_null if i32.const 0 return end
  local.get $m struct.get $nui_meta $parent local.tee $at i64.eqz if i32.const 0 return end br $scan
 end end
 global.get $br_memory i32.const 196608 i32.add i32.const 64 call $br_host_event_info i32.const 64 i32.ne if i32.const 3 call $br_check end
 local.get $target i64.const 0 local.get $kind i32.const 0
 global.get $br_memory i32.const 196612 i32.add i32.load
 global.get $br_memory i32.const 196616 i32.add f64.load
 global.get $br_memory i32.const 196624 i32.add f32.load f64.promote_f32
 global.get $br_memory i32.const 196628 i32.add f32.load f64.promote_f32
 global.get $br_memory i32.const 196632 i32.add f32.load f64.promote_f32
 global.get $br_memory i32.const 196636 i32.add f32.load f64.promote_f32
 global.get $br_memory i32.const 196640 i32.add i32.load f64.convert_i32_u
 global.get $br_memory i32.const 196644 i32.add i32.load f64.convert_i32_s
 global.get $br_memory i32.const 196648 i32.add i32.load f64.convert_i32_u
"#.to_owned();
    code.push_str(if c.event_text {
        "local.get $kind i32.const 7 i32.ge_u local.get $kind i32.const 10 i32.le_u i32.and if (result anyref) call $nui_read_event_text else call $nui_empty_string end\n"
    } else {
        "ref.null any\n"
    });
    code.push_str(if c.event_code {
        "local.get $kind i32.const 7 i32.eq local.get $kind i32.const 8 i32.eq i32.or if (result anyref) call $nui_read_event_code else call $nui_empty_string end\n"
    } else {
        "ref.null any\n"
    });
    code.push_str(r#"
 struct.new $nui_event local.set $e
 local.get $target local.set $at local.get $at i64.eqz if global.get $br_root local.set $at end
 block $done loop $bubble
  local.get $e local.get $at struct.set $nui_event $current
  local.get $at local.get $kind call $nui_handler local.tee $cb ref.is_null i32.eqz if
   local.get $cb struct.get $nui_cb_0 $env local.get $e local.get $cb struct.get $nui_cb_0 $code call_ref $nui_sig_0
  end
  local.get $at call $nui_find local.tee $m ref.is_null br_if $done
  local.get $m struct.get $nui_meta $parent local.tee $at i64.eqz br_if $done br $bubble
 end end
 local.get $e struct.get $nui_event $prevented)
"#);
    for (name, host) in [("text", "event_read"), ("code", "event_code")] {
        code.push_str(&format!(r#"
(func $nui_read_event_{name} (result anyref)(local $len i32)
 global.get $br_memory i32.const 131072 i32.add i32.const 65536 call $br_host_{host} local.tee $len i32.const 65536 i32.gt_u if i32.const 7 call $br_check end
 global.get $br_memory i32.const 131072 i32.add local.get $len call $br_decode)
"#));
    }
    code
}
fn imports(translator: &mut WasmTranslator) {
    use tarnik_ast::WasmType as T;
    for (name, args, result) in [
        ("create_element", vec![T::I32, T::I32], T::I64),
        ("create_text_node", vec![T::I32, T::I32], T::I64),
        ("append_child", vec![T::I64, T::I64], T::I32),
        ("insert_before", vec![T::I64, T::I64, T::I64], T::I32),
        ("remove_child", vec![T::I64, T::I64], T::I32),
        ("set_text_content", vec![T::I64, T::I32, T::I32], T::I32),
        (
            "set_attribute",
            vec![T::I64, T::I32, T::I32, T::I32, T::I32],
            T::I32,
        ),
        ("remove_attribute", vec![T::I64, T::I32, T::I32], T::I32),
        (
            "set_style_property",
            vec![T::I64, T::I32, T::I32, T::I32, T::I32],
            T::I32,
        ),
        (
            "remove_style_property",
            vec![T::I64, T::I32, T::I32],
            T::I32,
        ),
        ("set_control_text", vec![T::I64, T::I32, T::I32], T::I32),
        ("set_control_checked", vec![T::I64, T::I32], T::I32),
        ("focus", vec![T::I64], T::I32),
        ("scroll_to", vec![T::I64, T::F32, T::F32], T::I32),
        ("capture_pointer", vec![T::I64, T::I32], T::I32),
        ("release_pointer", vec![T::I32], T::I32),
        ("get_bounds", vec![T::I64, T::I32], T::I32),
        ("release_handle", vec![T::I64], T::I32),
        ("destroy_detached_subtree", vec![T::I64], T::I32),
        ("event_info", vec![T::I32, T::I32], T::I32),
        ("event_read", vec![T::I32, T::I32], T::I32),
        ("event_code", vec![T::I32, T::I32], T::I32),
        ("last_error", vec![], T::I32),
        ("request_animation_frame", vec![], T::I32),
    ] {
        super::import(&mut translator.module, name, args, Some(result));
    }
}
pub(crate) fn compile_checked(
    checked: &crate::frontend::Checked,
    checker: &mut Checker,
) -> Result<crate::Artifact> {
    let mut translator = crate::backend::start("")?;
    let at = std::time::Instant::now();
    super::install_boundary(&mut translator)?;
    imports(&mut translator);
    let analysis = analyze(checked.file, checker);
    for decl in analysis.decls.values() {
        ensure!(
            !["ui", "console", "Math", "String"].contains(&decl.name.text()),
            "shadowing native UI builtins unsupported"
        );
    }
    let mut aliases = BTreeMap::new();
    for &node in checked.file.get().statements().get().nodes() {
        if node.kind() == Kind::TypeAliasDeclaration {
            let a = node.as_type_alias_declaration();
            ensure!(
                a.type_parameters().is_none(),
                "generic native UI aliases unsupported"
            );
            aliases.insert(a.name().text().into(), a.type_().unwrap());
        }
    }
    let mut c = Compiler {
        checker,
        translator: &mut translator,
        analysis,
        aliases,
        resolving: BTreeSet::new(),
        signatures: vec![],
        records: vec![],
        cells: BTreeMap::new(),
        envs: vec![],
        functions: vec![],
        next_fn: 0,
        event_text: false,
        event_code: false,
        literals: BTreeMap::new(),
        adapters: BTreeSet::new(),
    };
    assert_eq!(c.sig(vec![Ty::Event], Ty::Void), 0);
    assert_eq!(c.sig(vec![Ty::Number], Ty::Void), 1);
    assert_eq!(c.sig(vec![], Ty::Void), 2);
    let mut emitter = Emitter::new(&mut c, checked.file.to_bits(), 2, BTreeMap::new())?;
    let body = emitter.block(checked.file.get().statements().get().nodes())?;
    let main = emitter.finish("nui_main", &body);
    c.functions.push(main);
    let mut helpers = native_helpers(&mut c);
    let empty = c.string("");
    helpers.push_str(&format!(
        "(func $nui_empty_string (result anyref) {empty})\n"
    ));
    let event = event_delivery(&c);
    let mut types = super::native_runtime::TYPES.to_owned();
    for (i, sig) in c.signatures.iter().enumerate() {
        types.push_str(&format!("(type $nui_sig_{i} (func (param anyref) "));
        for ty in &sig.args {
            types.push_str(&format!("(param {}) ", ty.wat()));
        }
        if sig.result != Ty::Void {
            types.push_str(&format!("(result {})", sig.result.wat()));
        }
        types.push_str(&format!("))\n(type $nui_cb_{i} (struct (field $env anyref)(field $code (ref null $nui_sig_{i}))))\n"));
    }
    for (i, fields) in c.records.iter().enumerate() {
        types.push_str(&format!("(type $nui_record_{i} (struct "));
        for (i, (_, ty)) in fields.iter().enumerate() {
            types.push_str(&format!("(field $v{i} (mut {})) ", ty.wat()));
        }
        types.push_str("))\n");
    }
    let mut cell_readers = String::new();
    for (ty, i) in &c.cells {
        types.push_str(&format!(
            "(type $nui_cell_{i} (struct (field $value (mut {}))(field $ready (mut i32))))\n",
            ty.wat()
        ));
        cell_readers.push_str(&format!("(func $nui_read_{i} (param $cell (ref null $nui_cell_{i}))(result {}) local.get $cell struct.get $nui_cell_{i} $ready i32.eqz if i32.const 3 call $br_check end local.get $cell struct.get $nui_cell_{i} $value)\n",ty.wat()));
    }
    for (i, fields) in c.envs.iter().enumerate() {
        types.push_str(&format!("(type $nui_env_{i} (struct "));
        for (j, cell) in fields.iter().enumerate() {
            types.push_str(&format!("(field $v{j} (ref null $nui_cell_{cell})) "));
        }
        types.push_str("))\n");
    }
    let mut literal_globals = String::new();
    let mut literal_init = String::new();
    for (id, offset, length) in c.literals.values() {
        literal_globals.push_str(&format!(
            "(global $nui_literal_{id} (mut (ref null $String)) (ref.null $String))\n"
        ));
        literal_init.push_str(&format!("i32.const {offset} i32.const {length} call $new_static_string call $ToString global.set $nui_literal_{id}\n"));
    }
    let fragment = format!(
        "\n{literal_globals}\n(rec\n{types})\n{}\n{cell_readers}\n{helpers}\n{event}\n{}\n{}",
        super::native_runtime::CODE,
        c.functions.join("\n"),
        r#"
(func $nui_init (param $root i64)
 local.get $root global.set $br_root call $install_globals
 i32.const 0 i32.const 0 i32.const 4 i32.const 196704 call $cabi_realloc global.set $br_memory
 i32.const 8192 array.new_default $nui_registry global.set $nui_registry
 i32.const 256 array.new_default $nui_frames global.set $nui_frames i32.const 256 array.new_default $nui_frames global.set $nui_spare_frames
 local.get $root call $nui_register drop call $init NUI_LITERAL_INITIALIZERS ref.null any call $nui_main)
(export "app_init" (func $nui_init))
(export "app_handle_event" (func $nui_event))
(export "app_on_animation_frame" (func $nui_frame))
(export "app_on_terminate" (func $nui_terminate))
"#
    );
    let fragment = fragment.replace("NUI_LITERAL_INITIALIZERS", &literal_init);
    drop(c);
    super::phase("Native UI lowering + bindings", at);
    let artifact = crate::backend::finish_with_wat(
        translator,
        crate::JavascriptOptions::default(),
        |_| Ok(()),
        |wat| {
            let end = wat.rfind(')').context("module terminator missing")?;
            wat.insert_str(end, &fragment);
            Ok(())
        },
    )?;
    Ok(artifact)
}
