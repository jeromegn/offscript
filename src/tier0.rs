//! Opt-in, deliberately small tier-0 checkpoint. Boa still validates the unit;
//! oxc emits supported ordinary function bodies without translating them to Wasm.
use anyhow::{Context, Result, ensure};
use oxc_ast::ast::*;
use std::collections::HashMap;
use tarnik_ast::WatModule;

mod runtime;

/// None leaves tiering disabled. Zero selects the ordinary eager compiler.
pub fn threshold() -> Result<Option<u32>> {
    std::env::var("FERROSCRIPT_TIER_THRESHOLD")
        .ok()
        .map(|value| {
            if value == "inf" {
                Ok(u32::MAX)
            } else {
                value
                    .parse()
                    .context("FERROSCRIPT_TIER_THRESHOLD must be an unsigned integer or inf")
            }
        })
        .transpose()
}

// Compact instructions: opcode followed by little-endian operands, no padding.
// Registers are u16; addresses are u32. Only compiler-produced bytecode is loaded.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Op {
    Return,
    Undefined,
    Null,
    True,
    False,
    Number,
    Load,
    Store,
    This,
    Read,
    Write,
    Get,
    Call,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Equal,
    Throw,
    Resolve,
}

pub(crate) struct Body {
    code: Vec<u8>,
    names: Vec<String>,
    fixups: Vec<(usize, u32)>,
    registers: u16,
    parameters: u16,
}

struct Emitter<'a> {
    body: Body,
    bindings: HashMap<&'a str, u16>,
    name_indices: HashMap<&'a str, u32>,
    next: u16,
    // Named expressions have a private self-binding that the enclosing Scope
    // does not contain. Reject references rather than resolving the outer name.
    private_name: Option<&'a str>,
}

impl<'a> Emitter<'a> {
    fn op(&mut self, op: Op) {
        self.body.code.push(op as u8);
    }
    fn word(&mut self, value: u16) {
        self.body.code.extend(value.to_le_bytes());
    }
    fn reg_op(&mut self, op: Op, register: u16) {
        self.op(op);
        self.word(register);
    }
    fn name(&mut self, op: Op, name: &'a str) {
        self.op(op);
        let index = *self.name_indices.entry(name).or_insert_with(|| {
            let index = self.body.names.len() as u32;
            self.body.names.push(name.into());
            index
        });
        self.body.fixups.push((self.body.code.len(), index));
        self.body.code.extend(0_u32.to_le_bytes());
        if matches!(op, Op::Get) {
            self.body.code.extend([0; 24]);
        }
    }
    fn temp(&mut self) -> Option<u16> {
        let register = self.next;
        self.next = self.next.checked_add(1)?;
        if self.next > 512 {
            return None;
        }
        self.body.registers = self.body.registers.max(self.next);
        Some(register)
    }
    fn binding(&mut self, name: &'a str) -> Option<u16> {
        if name == "arguments" || name == "eval" {
            return None;
        }
        if let Some(&register) = self.bindings.get(name) {
            return Some(register);
        }
        let register = self.temp()?;
        self.bindings.insert(name, register);
        Some(register)
    }
    fn expr(&mut self, expr: &'a Expression<'a>) -> Option<()> {
        let mark = self.next;
        match expr {
            Expression::NumericLiteral(n) => {
                self.op(Op::Number);
                self.body.code.extend(n.value.to_le_bytes());
            }
            Expression::BooleanLiteral(b) => self.op(if b.value { Op::True } else { Op::False }),
            Expression::NullLiteral(_) => self.op(Op::Null),
            Expression::ThisExpression(_) => self.op(Op::This),
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                if let Some(&register) = self.bindings.get(name) {
                    self.reg_op(Op::Load, register);
                } else {
                    if name == "arguments" || name == "eval" || Some(name) == self.private_name {
                        return None;
                    }
                    self.name(Op::Read, name);
                }
            }
            Expression::ParenthesizedExpression(p) => self.expr(&p.expression)?,
            Expression::BinaryExpression(b) => {
                let op = match b.operator.as_str() {
                    "+" => Op::Add,
                    "-" => Op::Sub,
                    "*" => Op::Mul,
                    "/" => Op::Div,
                    "%" => Op::Rem,
                    "===" => Op::Equal,
                    _ => return None,
                };
                self.expr(&b.left)?;
                let left = self.temp()?;
                self.reg_op(Op::Store, left);
                self.expr(&b.right)?;
                self.reg_op(op, left);
            }
            Expression::AssignmentExpression(a) if a.operator.as_str() == "=" => {
                let AssignmentTarget::AssignmentTargetIdentifier(id) = &a.left else {
                    return None;
                };
                if let Some(&register) = self.bindings.get(id.name.as_str()) {
                    self.expr(&a.right)?;
                    self.reg_op(Op::Store, register);
                } else {
                    if id.name == "arguments"
                        || id.name == "eval"
                        || Some(id.name.as_str()) == self.private_name
                    {
                        return None;
                    }
                    // A Reference fixes its environment before RHS effects.
                    // The nullable Scope is itself a GC-visible register value.
                    let reference = self.temp()?;
                    self.name(Op::Resolve, id.name.as_str());
                    self.reg_op(Op::Store, reference);
                    self.expr(&a.right)?;
                    self.name(Op::Write, id.name.as_str());
                    self.word(reference);
                }
            }
            Expression::StaticMemberExpression(m) if !m.optional => {
                self.expr(&m.object)?;
                self.name(Op::Get, m.property.name.as_str());
            }
            Expression::CallExpression(c) if !c.optional && c.arguments.len() <= 4 => {
                // Evaluate the reference before arguments, preserving method this.
                let callee = self.temp()?;
                let receiver = self.temp()?;
                let mut target = &c.callee;
                while let Expression::ParenthesizedExpression(p) = target {
                    target = &p.expression;
                }
                if let Expression::StaticMemberExpression(m) = target {
                    if m.optional {
                        return None;
                    }
                    self.expr(&m.object)?;
                    self.reg_op(Op::Store, receiver);
                    self.name(Op::Get, m.property.name.as_str());
                } else {
                    self.op(Op::Undefined);
                    self.reg_op(Op::Store, receiver);
                    self.expr(target)?;
                }
                self.reg_op(Op::Store, callee);
                let first = self.next;
                for _ in 0..4 {
                    self.temp()?;
                }
                for (index, argument) in c.arguments.iter().enumerate() {
                    self.expr(argument.as_expression()?)?;
                    self.reg_op(Op::Store, first + index as u16);
                }
                self.op(Op::Call);
                self.word(callee);
                self.word(receiver);
                self.word(first);
                self.body.code.push(c.arguments.len() as u8);
            }
            _ => return None,
        }
        self.next = mark;
        Some(())
    }
    fn statement(&mut self, statement: &'a Statement<'a>) -> Option<()> {
        match statement {
            Statement::EmptyStatement(_) => {}
            Statement::ExpressionStatement(s) => self.expr(&s.expression)?,
            Statement::ReturnStatement(s) => {
                if let Some(expr) = &s.argument {
                    self.expr(expr)?;
                } else {
                    self.op(Op::Undefined);
                }
                self.op(Op::Return);
            }
            Statement::ThrowStatement(s) => {
                self.expr(&s.argument)?;
                self.op(Op::Throw);
            }
            Statement::VariableDeclaration(v) if v.kind == VariableDeclarationKind::Var => {
                for d in &v.declarations {
                    let BindingPattern::BindingIdentifier(id) = &d.id else {
                        return None;
                    };
                    if let Some(init) = &d.init {
                        self.expr(init)?;
                        self.reg_op(Op::Store, self.bindings[id.name.as_str()]);
                    }
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// Per-function fallback is all-or-nothing, including unreachable syntax.
/// This checkpoint uses a flat ES5 var/parameter binder. Nested scopes and
/// functions are rejected; free names use the existing shared Scope lookup.
pub(crate) fn emit(text: &str, expression: bool) -> Option<Body> {
    let allocator = oxc_allocator::Allocator::default();
    let wrapped = format!("({text}\n)");
    let parsed = oxc_parser::Parser::new(&allocator, &wrapped, oxc_span::SourceType::cjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return None;
    }
    let [Statement::ExpressionStatement(s)] = parsed.program.body.as_slice() else {
        return None;
    };
    let Expression::ParenthesizedExpression(p) = &s.expression else {
        return None;
    };
    let Expression::FunctionExpression(f) = &p.expression else {
        return None;
    };
    if f.generator || f.r#async || f.params.rest.is_some() {
        return None;
    }
    let body = f.body.as_ref()?;
    let mut emitter = Emitter {
        body: Body {
            code: {
                let mut code = Vec::with_capacity(16 + text.len().min(4096));
                code.resize(16, 0);
                code
            },
            names: Vec::new(),
            fixups: Vec::new(),
            registers: 0,
            parameters: 0,
        },
        bindings: HashMap::new(),
        name_indices: HashMap::new(),
        next: 0,
        private_name: if expression {
            f.id.as_ref().map(|id| id.name.as_str())
        } else {
            None
        },
    };
    for param in &f.params.items {
        if param.initializer.is_some() {
            return None;
        }
        let BindingPattern::BindingIdentifier(id) = &param.pattern else {
            return None;
        };
        if emitter.bindings.contains_key(id.name.as_str()) {
            return None;
        }
        emitter.binding(id.name.as_str())?;
        emitter.body.parameters += 1;
    }
    // Hoist all vars before resolving any identifier, including reads before
    // initialization. No scope/layout conversion is done through Boa's AST.
    for statement in &body.statements {
        if let Statement::VariableDeclaration(v) = statement {
            if v.kind != VariableDeclarationKind::Var {
                return None;
            }
            for d in &v.declarations {
                let BindingPattern::BindingIdentifier(id) = &d.id else {
                    return None;
                };
                emitter.binding(id.name.as_str())?;
            }
        }
    }
    for statement in &body.statements {
        emitter.statement(statement)?;
    }
    emitter.op(Op::Undefined);
    emitter.op(Op::Return);
    Some(emitter.body)
}

pub(crate) fn place(
    translator: &mut jawsm::WasmTranslator,
    stubs: &[jawsm::lazy::LazyStub],
    mut bodies: HashMap<u32, Body>,
    threshold: u32,
) -> Result<Option<(usize, usize)>> {
    if stubs.is_empty() {
        return Ok(None);
    }
    let mut directory = Vec::with_capacity(stubs.len() * 4);
    let mut bytes = 0;
    let mut placed = HashMap::<u32, u32>::new();
    for stub in stubs {
        if let Some(offset) = placed.get(&stub.candidate) {
            directory.extend(offset.to_le_bytes());
            continue;
        }
        let mut body = bodies
            .remove(&stub.candidate)
            .context("tier0 stub without bytecode")?;
        let keys: Vec<_> = body
            .names
            .iter()
            .map(|name| translator.name_key(name))
            .collect();
        for (at, index) in body.fixups {
            body.code[at..at + 4].copy_from_slice(&keys[index as usize].to_le_bytes());
        }
        body.code[..4].copy_from_slice(&u32::from(body.registers).to_le_bytes());
        body.code[4..8].copy_from_slice(&u32::from(body.parameters).to_le_bytes());
        body.code[12..16].copy_from_slice(&threshold.to_le_bytes());
        bytes += body.code.len();
        let module = &mut translator.module;
        let at = (module.data_offset + 3) & !3;
        ensure!(
            at.checked_add(body.code.len())
                .is_some_and(|end| end <= i32::MAX as usize),
            "tier0 bytecode exceeds address space"
        );
        module.data_offset = at;
        module.add_raw_data(body.code);
        placed.insert(stub.candidate, at as u32);
        directory.extend((at as u32).to_le_bytes());
    }
    let module = &mut translator.module;
    let at = (module.data_offset + 3) & !3;
    module.data_offset = at;
    module.add_raw_data(directory);
    if std::env::var_os("FERROSCRIPT_TIER_STATS").is_some() {
        eprintln!(
            "ferroscript-tier0: {} interpreted bodies, {bytes} header/bytecode bytes, {} directory bytes",
            stubs.len(),
            stubs.len() * 4
        );
    }
    Ok(Some((at, stubs.len())))
}

pub(crate) fn install(module: &mut WatModule, scalar: bool) -> Result<()> {
    runtime::install(module, scalar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        JavascriptOptions,
        lazy::LazyOptions,
        units::{self, Variant, testing},
    };

    #[test]
    fn tier_boundaries_execute_and_tier_up() {
        // Test the JS regression sources through real units, asserting guest
        // entry counts and actual host compilation rather than fallback output.
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            for threshold in [0, u32::MAX, 2] {
                for source in [
                    include_str!("../tests/js/tier0-boundaries.js"),
                    include_str!("../tests/js/tier0-fallback.js"),
                ] {
                    eprintln!(
                        "tier0 focused: optimize={} threshold={threshold}",
                        options.optimize_bindings
                    );
                    let policy = LazyOptions {
                        tier_threshold: Some(threshold),
                        batch_bytes: 1,
                        ..Default::default()
                    };
                    let artifact = units::on_compiler_thread(|| {
                        units::runtime(Variant::Script, options)?
                            .compile_lazy_program(&[source, "__fsDrain();"], &policy)
                    })
                    .unwrap();
                    let program = artifact.lazy_program.as_ref().unwrap();
                    if threshold != 0 {
                        assert!(program.functions() > 0, "non-vacuous selection");
                    }
                    let (mut store, instance, result) =
                        testing::start(options, &artifact.wasm, true);
                    assert_eq!(
                        result.unwrap(),
                        0,
                        "{}",
                        String::from_utf8_lossy(&store.data().stdout)
                    );
                    let read = |store: &mut wasmtime::Store<crate::host::Host>, name| {
                        instance
                            .get_global(&mut *store, name)
                            .unwrap()
                            .get(store)
                            .i32()
                            .unwrap()
                    };
                    let entries = read(&mut store, "global/fs_tier0_entries");
                    assert_eq!(
                        read(&mut store, "global/fs_tier0_top"),
                        0,
                        "all frames popped"
                    );
                    if threshold == 0 {
                        assert_eq!(entries, 0);
                    } else {
                        assert!(entries > 0, "actual interpreter entries: {entries}");
                    }
                    let attempts = store
                        .data()
                        .embedded
                        .dynamic
                        .as_ref()
                        .unwrap()
                        .lazy_translation_attempts;
                    if threshold == 2 {
                        assert!(attempts > 0, "actual tier-1 compilation: {attempts}");
                    } else {
                        assert_eq!(attempts, 0, "no unexpected compilation");
                    }
                    eprintln!("tier0 focused evidence: entries={entries} compilations={attempts}");
                    assert!(store.data().stdout.ends_with(b" ok\n"));
                }
            }
        }
    }

    /// Exercise the existing corpus through linked units, where both tiers
    /// share a runtime. The ordinary js_regressions target uses whole modules
    /// and cannot establish interpreter coverage just by setting an env var.
    #[test]
    #[ignore = "full threshold-mode JS corpus; run explicitly for tier0 changes"]
    fn tier0_js_corpus() {
        let threshold = threshold()
            .unwrap()
            .expect("set FERROSCRIPT_TIER_THRESHOLD");
        let mut paths: Vec<_> = std::fs::read_dir("tests/js")
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "js"))
            .collect();
        paths.sort();
        if let Ok(filters) = std::env::var("FERROSCRIPT_TIER0_CORPUS_FILTER") {
            paths.retain(|path| {
                filters
                    .split(',')
                    .any(|filter| path.to_string_lossy().contains(filter))
            });
            assert!(!paths.is_empty(), "empty corpus filter");
        }
        let mut cases = 0;
        let mut total_entries = 0;
        let mut total_compiles = 0;
        let mut failures = Vec::new();
        for options in [JavascriptOptions::default(), JavascriptOptions::UNOPTIMIZED] {
            for path in &paths {
                let source = std::fs::read_to_string(path).unwrap();
                let policy = LazyOptions {
                    tier_threshold: Some(threshold),
                    batch_bytes: 1,
                    ..Default::default()
                };
                let artifact = units::on_compiler_thread(|| {
                    units::runtime(Variant::Script, options)?
                        .compile_lazy_program(&[&source, "__fsDrain();"], &policy)
                });
                let artifact = match artifact {
                    Ok(artifact) => artifact,
                    Err(error) => {
                        failures.push(format!("{} compile: {error:#}", path.display()));
                        continue;
                    }
                };
                let linked = testing::linked(Variant::Script, options);
                let module = wasmtime::Module::new(testing::engine(), &artifact.wasm).unwrap();
                let linker = crate::host::linker(testing::engine()).unwrap();
                let mut store =
                    wasmtime::Store::new(testing::engine(), crate::host::Host::default());
                let (instance, unit) =
                    units::instantiate(&mut store, &linker, &linked.module, &module).unwrap();
                crate::dynamic::enable(&mut store, instance, Variant::Script, options).unwrap();
                crate::shared_memory::enable(&mut store, &instance).unwrap();
                let run = unit
                    .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
                    .unwrap();
                let result = run.call(&mut store, ());
                let output = String::from_utf8_lossy(&store.data().stdout);
                if !matches!(result, Ok(0)) {
                    failures.push(format!(
                        "{} optimize={} run: {result:?}; {output}",
                        path.display(),
                        options.optimize_bindings
                    ));
                } else if let Ok(expected) = std::fs::read_to_string(path.with_extension("stdout"))
                {
                    if output != expected {
                        failures.push(format!(
                            "{} optimize={} stdout: {output:?} != {expected:?}",
                            path.display(),
                            options.optimize_bindings
                        ));
                    }
                }
                total_entries += i64::from(
                    instance
                        .get_global(&mut store, "global/fs_tier0_entries")
                        .unwrap()
                        .get(&mut store)
                        .i32()
                        .unwrap(),
                );
                let top = instance
                    .get_global(&mut store, "global/fs_tier0_top")
                    .unwrap()
                    .get(&mut store)
                    .i32()
                    .unwrap();
                if top != 0 {
                    failures.push(format!("{} leaked {top} registers", path.display()));
                }
                total_compiles += store
                    .data()
                    .embedded
                    .dynamic
                    .as_ref()
                    .unwrap()
                    .lazy_translation_attempts;
                cases += 1;
            }
        }
        eprintln!(
            "tier0 corpus: threshold={threshold} cases={cases} interpreter_entries={total_entries} compilations={total_compiles} failures={}",
            failures.len()
        );
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
