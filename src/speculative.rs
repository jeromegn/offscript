//! Specialize a bounded sequence of Tier 0 operations as one native body.
//! Values have stable identities until the end of the region. A successful
//! guard dominates later uses because no fast operation calls JavaScript.
//! On failure, materialize the pre-instruction state and leave the region
//! permanently for this activation. In particular there is no merge with
//! arbitrary JS and no revalidation after a getter or conversion.

mod captures;
mod elements;
mod inline;
mod numbers;
mod predicates;
mod properties;
#[cfg(test)]
mod restart_tests;
#[cfg(test)]
mod tests;

use crate::tier0::speculation::{self, Plan, Step, Test, candidate, extended, guards};
use std::collections::{BTreeMap, BTreeSet};
use tarnik_ast::{WasmType as T, WatFunction, WatInstruction as W, WatModule};

pub(crate) type Plans = BTreeMap<u32, Plan>;

pub(crate) fn snapshot(
    data: &[u8],
    directory: usize,
    base: u32,
    ids: &[u32],
    calls: &crate::call_feedback::Snapshot,
    installed: &std::collections::BTreeSet<u32>,
) -> Plans {
    let mut plans = Plans::new();
    if std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0") {
        return plans;
    }
    let extend = speculation::extend();
    let mut census = extended::Census::new(extend);
    let context = extend.then(|| extended::Context::new(data, directory, base, calls));
    let (mut remaining, limit) = if extend { (1024, 64) } else { (512, 32) };
    for &id in ids {
        let at = directory + (base + id) as usize * 4;
        let Some(header) = data.get(at..at + 4) else {
            continue;
        };
        let address = u32::from_le_bytes(header.try_into().unwrap()) as usize;
        let target = calls.get(&id).and_then(|sites| {
            let [site] = sites.as_slice() else {
                return None;
            };
            if site.construct
                || site.offset & crate::call_feedback::PAIR_KEYS != 0
                || !installed.contains(&site.target)
            {
                return None;
            }
            let callee = base.checked_add(site.target)?;
            let at = directory + callee as usize * 4;
            Some((
                callee,
                u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize,
            ))
        });
        let ordinary = candidate(data, address, target);
        // An ordinary plan with a callee is already one region. Any other
        // may assume less than the sites say, so ask for a wider one first.
        if let Some(context) = &context
            && ordinary.as_ref().is_none_or(|plan| plan.inline.is_none())
        {
            match context.plan(id) {
                Ok(plan) => {
                    let size = plan.size();
                    if size > remaining {
                        census.reject(&extended::Reason::Text("batch-budget"));
                    } else {
                        remaining -= size;
                        census.accept(&plan, base, installed);
                        plans.insert(id, plan);
                        if remaining == 0 || plans.len() == limit {
                            break;
                        }
                        continue;
                    }
                }
                Err(reason) => census.reject(&reason),
            }
        }
        let Some(plan) = ordinary else {
            continue;
        };
        // A binding is read once, so it saves nothing alone. Its exit counts,
        // as does every copy of an instruction that two arms share.
        let guards = guards(&plan.steps);
        let exits = plan
            .steps
            .iter()
            .filter(|(_, op)| op.guarded() || matches!(op, Step::Captured { .. }))
            .count();
        // A single operation has no assumptions to reuse. Its body can
        // still be inlined into a larger region by the caller.
        if guards < 2 && plan.inline.is_none() {
            continue;
        }
        // Cold snapshots cost at most O(exits * registers) instructions.
        let size = plan.steps.len()
            + plan
                .inline
                .as_ref()
                .map_or(0, |callee| callee.1.steps.len());
        if exits * usize::from(plan.registers) > 96 || size > remaining {
            continue;
        }
        remaining -= size;
        plans.insert(id, plan);
        if remaining == 0 || plans.len() == limit {
            break;
        }
    }
    census.print(base);
    plans
}

pub(crate) struct Batch<'a> {
    pub plans: &'a Plans,
    pub bodies: &'a BTreeMap<u32, String>,
    pub namespace: u32,
}

impl Batch<'_> {
    pub fn lower(self, module: &mut WatModule) {
        // After argument lowering we can read formals without an arguments
        // array. Leave protocol, sloppy-this conversion and budgeting to the
        // ordinary passes, which must see the potentially throwing cold call.
        let stats = std::env::var_os("OFFSCRIPT_SPEC_STATS").is_some();
        let mut named = false;
        let mut extended = false;
        let mut positions = BTreeSet::new();
        // The runtime's one canonical address of the name `length`. A site
        // with another spelling of it misses.
        let length = self
            .plans
            .values()
            .any(Plan::reads_length)
            .then(|| numbers::length_key(module))
            .flatten();
        for (&id, plan) in self.plans {
            let Some(name) = self.bodies.get(&id) else {
                continue;
            };
            let Some(f) = module.get_function_mut(&format!("fs_scalar_body_{name}")) else {
                continue;
            };
            if !f
                .params
                .iter()
                .map(|(n, _)| n.as_ref().map(|n| n.as_str()))
                .eq([
                    "$parentScope",
                    "$this",
                    "$fs_scalar_arg0",
                    "$fs_scalar_arg1",
                    "$fs_scalar_arg2",
                    "$fs_scalar_arg3",
                    "$fs_scalar_count",
                    "$meta",
                ]
                .map(Some))
            {
                continue;
            }
            let identity = self.namespace + id;
            if stats {
                eprintln!("offscript-speculate: {identity} {name} {:?}", plan.steps);
                for (target, inner) in plan.extension.iter().flatten() {
                    eprintln!("offscript-speculate-callee: {identity} {target} {inner:?}");
                }
            }
            let misses = format!("$spec_misses_{identity}");
            emit(f, identity, plan, &misses, length);
            let has_named = captures::named(plan);
            if has_named && plan.extension.is_some() && speculation::fast_captures() {
                // Only the prepended region can reference proof cells.
                captures::sites(&f.body.borrow()[..1], &mut positions);
            }
            named |= has_named;
            extended |= plan.extension.is_some();
            module.globals.insert(
                misses.clone().into(),
                tarnik_ast::Global {
                    name: misses.into(),
                    ty: T::I32,
                    mutable: true,
                    init: vec![W::i32_const(0)],
                },
            );
            let mut targets = BTreeSet::new();
            plan.targets(&mut targets);
            for target in targets {
                // Resolve the actual code index at link time, never on the
                // compiler thread or from the Store that populated the cache.
                let key = format!("$spec_code_{target}");
                if !module.globals.contains_key(&key) {
                    module.globals.insert(
                        key.clone().into(),
                        tarnik_ast::Global {
                            name: key.clone().into(),
                            ty: T::I32,
                            mutable: true,
                            init: vec![W::i32_const(-1)],
                        },
                    );
                    module.unit_initializers.extend([
                        W::i32_const(target as i32),
                        W::call("$fs_lazy_scalar_code"),
                        W::global_set(key),
                    ]);
                }
            }
        }
        if !self.plans.is_empty() {
            crate::guard_stats::install(
                module,
                &["region", "region_miss", "extended", "extended_miss"],
            );
        }
        if extended {
            if speculation::scoped_regions() {
                crate::guard_stats::install(module, &["scoped", "scoped_miss"]);
            }
            inline::install(module);
        }
        if named {
            captures::install(module);
            captures::declare(module, positions);
        }
    }
}

/// Where a plan's own operands are: the caller's or its inlined callee's.
struct Frame {
    /// The local holding the record's address.
    record: String,
    /// The local holding the closure's scope, and a prefix for its parents.
    scope: String,
    /// The value number of the plan's first step.
    base: u16,
    this: Value,
    /// How many calls deep the operands are.
    depth: i32,
}

/// What the code emitted so far on this path has established.
#[derive(Clone, Default)]
struct State {
    /// Locals that hold a checked value. Every one was set by an instruction
    /// that dominates the next one, so a sibling arm needs its own copy.
    known: BTreeSet<String>,
    /// The next free value number. Never reused, so that a local has one
    /// type and one meaning, whichever arm sets it.
    next: u16,
    length: Option<i32>,
    /// The region's function, in the names of globals of its own.
    unit: u32,
}

impl State {
    /// Whether nothing on this path has set `local` yet. It has from now on.
    fn first(&mut self, local: &str) -> bool {
        self.known.insert(local.to_owned())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Value {
    Undefined,
    Tag(i32),
    This,
    Argument(u16),
    Field(u16),
    Literal(f64),
    Double(u16),
    /// An i32 local, 0 or 1.
    Boolean(u16),
}

/// The interpreter's TDZ marker. No JavaScript value has this form.
const UNINITIALIZED: Value = Value::Tag(4);

impl Value {
    fn boxed(self, out: &mut Vec<W>) {
        match self {
            Self::Undefined => out.push(W::ref_null_any()),
            Self::Tag(t) => out.extend([W::i32_const(t), W::ref_i31()]),
            Self::This => out.push(W::local_get("$this")),
            Self::Argument(i) => out.push(W::local_get(format!("$fs_scalar_arg{i}"))),
            Self::Field(n) => out.push(W::local_get(format!("$spec_v{n}"))),
            Self::Boolean(n) => out.extend([W::local_get(format!("$spec_v{n}")), W::ref_i31()]),
            Self::Double(n) => out.extend([
                W::local_get(format!("$spec_v{n}")),
                W::StructNew("$Number".into()),
            ]),
            Self::Literal(x) => out.extend([W::f64_const(x), W::StructNew("$Number".into())]),
        }
    }

    fn receiver_id(self) -> Option<u16> {
        match self {
            Self::This => Some(0),
            Self::Argument(i) => Some(1 + i),
            Self::Field(i) => Some(5 + i),
            _ => None,
        }
    }

    fn numeric(self, f: &mut WatFunction, state: &mut State, out: &mut Vec<W>) {
        match self {
            Self::Literal(x) => out.push(W::f64_const(x)),
            Self::Double(n) => out.push(W::local_get(format!("$spec_v{n}"))),
            _ => {
                let Some(id) = self.receiver_id() else {
                    out.push(W::br("$spec_deopt"));
                    return;
                };
                let tmp = format!("$spec_n{id}");
                if state.first(&tmp) {
                    f.add_local_exact(tmp.clone(), T::F64);
                    self.boxed(out);
                    // The engine's immediate integers are also $Numbers.
                    // Other i31 values (booleans, null, sentinels) must miss.
                    out.extend([
                        W::ref_test(T::r#ref("$Number")),
                        W::I32Eqz,
                        W::br_if("$spec_deopt"),
                    ]);
                    self.boxed(out);
                    out.extend([
                        W::ref_cast(T::r#ref("$Number")),
                        W::struct_get("$Number", "$value"),
                    ]);
                    out.push(W::local_set(tmp.clone()));
                }
                out.push(W::local_get(tmp));
            }
        }
    }
}

fn emit(f: &mut WatFunction, identity: u32, plan: &Plan, misses: &str, length: Option<i32>) {
    f.add_local_exact("$spec_record", T::I32);
    f.add_local_exact("$spec_penalty", T::I32);
    let restarts = plan.restarts();
    if !restarts {
        f.add_local_exact("$spec_pc", T::I32);
        f.add_local_exact("$spec_regs", T::ref_null("$JSArgs"));
    }
    f.add_local_exact("$spec_acc", T::Anyref);
    let mut regs = vec![Value::Undefined; plan.registers as usize];
    for i in 0..plan.parameters {
        regs[i as usize] = Value::Argument(i);
    }
    let mut fast = vec![
        W::global_get("$fs_tier0_directory"),
        W::i32_const((identity * 4) as i32),
        W::I32Add,
        W::I32Load(None),
        W::local_set("$spec_record"),
    ];
    let mut state = State {
        next: plan.steps.len() as u16,
        length,
        unit: identity,
        ..State::default()
    };
    fast.extend(path(f, &mut state, plan, misses, 0, regs, Value::Undefined));
    // The fast path cannot observe the arguments object. Formal values,
    // including any assignments, are in the register window.
    // Eight consecutive misses retire a region. One hit repays only 1/8
    // of a miss, so a consistently failing arm interleaved with hits also
    // retires. The next activation enters the ordinary native body from
    // the top. Only a region with virtualized slots restarts this activation.
    use crate::guard_stats;
    let extended = plan.extension.is_some();
    if guard_stats::enabled() {
        if restarts {
            fast.splice(0..0, guard_stats::count("scoped"));
        }
        fast.splice(
            0..0,
            guard_stats::count(if extended { "extended" } else { "region" }),
        );
    }
    let mut region = vec![
        W::global_get(misses),
        W::local_tee("$spec_penalty"),
        W::i32_const(64),
        W::I32GeU,
        W::br_if("$spec_generic"),
        // Without a state to resume from, every miss leaves the whole path.
        W::block(
            if restarts {
                "$spec_deopt"
            } else {
                "$spec_resume"
            },
            Default::default(),
            fast,
        ),
    ];
    if guard_stats::enabled() {
        if restarts {
            region.extend(guard_stats::count("scoped_miss"));
        }
        region.extend(guard_stats::count(if extended {
            "extended_miss"
        } else {
            "region_miss"
        }));
    }
    region.extend([
        W::local_get("$spec_penalty"),
        W::i32_const(8),
        W::I32Add,
        W::global_set(misses),
    ]);
    if restarts {
        // Nothing the region did is observable, and it changed neither the
        // parameters nor the scope: the ordinary body, which follows the
        // block, starts as on any activation. Count the exit all the same.
        region.extend([
            W::global_get("$fs_tier0_deopts"),
            W::i32_const(1),
            W::I32Add,
            W::global_set("$fs_tier0_deopts"),
        ]);
        f.body
            .borrow_mut()
            .insert(0, W::block("$spec_generic", Default::default(), region));
        return;
    }
    region.extend([
        W::local_get("$spec_record"),
        W::local_get("$spec_pc"),
        W::local_get("$parentScope"),
        // A synthetic receiver use would block direct calls to arrows and
        // force sloppy receiver conversion even when the source ignores it.
        // An exit in a cold arm resumes code that the plan leaves out, so
        // it says whether any of that reads the receiver.
        if plan
            .steps
            .iter()
            .any(|(_, op)| matches!(op, Step::This | Step::Exit { this: true }))
        {
            W::local_get("$this")
        } else {
            W::ref_null_any()
        },
        W::global_get("$fs_empty_js_args"),
        W::local_get("$meta"),
        W::i32_const(identity as i32),
        W::local_get("$spec_acc"),
        W::local_get("$spec_regs"),
        W::RefAsNonNull,
        W::call("$fs_tier0_deopt"),
        W::r#return(),
    ]);
    f.body
        .borrow_mut()
        .insert(0, W::block("$spec_generic", Default::default(), region));
}

impl Value {
    fn condition(self, test: Test, out: &mut Vec<W>) {
        match test {
            Test::True | Test::False => {
                match self {
                    Self::Literal(x) => out.push(W::i32_const(i32::from(x != 0.0 && !x.is_nan()))),
                    Self::Undefined => out.push(W::i32_const(0)),
                    Self::Tag(tag) => out.push(W::i32_const(i32::from(tag == 1))),
                    Self::Boolean(i) => out.push(W::local_get(format!("$spec_v{i}"))),
                    Self::Double(i) => {
                        let x = format!("$spec_v{i}");
                        // Both NaN and either signed zero are false.
                        out.extend([
                            W::local_get(x.clone()),
                            W::f64_const(0.0),
                            W::F64Ne,
                            W::local_get(x.clone()),
                            W::local_get(x),
                            W::F64Eq,
                            W::I32And,
                        ]);
                    }
                    _ => {
                        self.boxed(out);
                        out.push(W::call("$cast_ref_to_i32_bool"));
                    }
                }
                if matches!(test, Test::False) {
                    out.push(W::I32Eqz);
                }
            }
            Test::Nullish | Test::NotNullish => {
                match self {
                    Self::Undefined | Self::Tag(2) => out.push(W::i32_const(1)),
                    Self::Boolean(_) | Self::Literal(_) | Self::Double(_) | Self::Tag(_) => {
                        out.push(W::i32_const(0));
                    }
                    _ => {
                        self.boxed(out);
                        out.push(W::call("$is_null_or_undefined"));
                    }
                }
                if !matches!(test, Test::Nullish) {
                    out.push(W::I32Eqz);
                }
            }
            Test::Defined => match self {
                Self::Undefined => out.push(W::i32_const(0)),
                Self::Boolean(_) | Self::Literal(_) | Self::Double(_) | Self::Tag(_) => {
                    out.push(W::i32_const(1));
                }
                _ => {
                    self.boxed(out);
                    out.extend([W::Identifier("ref.is_null\n".into()), W::I32Eqz]);
                }
            },
        }
    }
}

fn path(
    f: &mut WatFunction,
    state: &mut State,
    plan: &Plan,
    misses: &str,
    start: usize,
    mut regs: Vec<Value>,
    mut acc: Value,
) -> Vec<W> {
    let mut fast = Vec::new();
    let frame = Frame {
        record: "$spec_record".into(),
        scope: "$parentScope".into(),
        base: 0,
        this: Value::This,
        depth: 0,
    };
    for (n, &(pc, ref op)) in plan.steps.iter().enumerate().skip(start) {
        if let Step::Branch(test, other) = *op {
            // Scope, shape and unboxing caches are keyed by emitted locals.
            // Compile the jump in a fresh set so neither sibling can refer
            // to a check that only ran in the other. Each arm terminates.
            // An extended plan starts it from the checks that dominate both.
            let mut jump = WatFunction::new("jump");
            let mut arm = if plan.extension.is_some() {
                state.clone()
            } else {
                State::default()
            };
            let taken = path(&mut jump, &mut arm, plan, misses, n + 1, regs.clone(), acc);
            state.next = state.next.max(arm.next);
            let fallthrough = path(f, state, plan, misses, other as usize, regs, acc);
            f.locals.extend(jump.locals);
            acc.condition(test, &mut fast);
            fast.push(W::r#if(taken, Some(fallthrough)));
            break;
        }
        let n = n as u16;
        let before = acc;
        let mut check = Vec::new();
        if matches!(op, Step::Return) {
            // The common all-hit path never writes the counter. A region
            // has no reentrant calls before it exits.
            fast.extend([
                W::local_get("$spec_penalty"),
                W::r#if(
                    vec![
                        W::local_get("$spec_penalty"),
                        W::i32_const(1),
                        W::I32Sub,
                        W::global_set(misses),
                    ],
                    None,
                ),
            ]);
            acc.boxed(&mut fast);
            fast.push(W::r#return());
            break;
        }
        if matches!(op, Step::Exit { .. }) {
            if plan.restarts() {
                fast.push(W::br("$spec_deopt"));
                break;
            }
            snapshot_registers(&mut fast, before, &regs, plan, pc);
            break;
        }
        acc = operation(
            f, state, &mut check, plan, &mut regs, acc, n, pc, op, &frame,
        );
        if check.is_empty() {
            continue;
        }
        if !op.exits() || plan.restarts() {
            // A pure step needs no snapshot of the state before it. Neither
            // does a restart: `$spec_deopt` is then the whole path's block.
            fast.append(&mut check);
            continue;
        }
        check.push(W::br("$spec_ok"));
        let mut exit = vec![W::block("$spec_deopt", Default::default(), check)];
        snapshot_registers(&mut exit, before, &regs, plan, pc);
        fast.push(W::block("$spec_ok", Default::default(), exit));
    }
    fast
}

/// Leave for the interpreter at `pc`, whose instruction has not run.
fn snapshot_registers(out: &mut Vec<W>, acc: Value, regs: &[Value], plan: &Plan, pc: u32) {
    acc.boxed(out);
    out.push(W::local_set("$spec_acc"));
    for value in regs {
        value.boxed(out);
    }
    out.extend([
        W::ArrayNewFixed("$JSArgs".into(), plan.registers),
        W::local_set("$spec_regs"),
        W::i32_const(pc as i32),
        W::local_set("$spec_pc"),
        W::br("$spec_resume"),
    ]);
}

// Each inner operation joins its caller's one guard region. A miss executes
// the original Call with its saved operands. Only own data reads, binding
// reads and numeric operations can have completed, so no observable operation
// is replayed.
#[allow(clippy::too_many_arguments)]
fn operation(
    f: &mut WatFunction,
    state: &mut State,
    check: &mut Vec<W>,
    plan: &Plan,
    regs: &mut [Value],
    mut acc: Value,
    n: u16,
    pc: u32,
    op: &Step,
    frame: &Frame,
) -> Value {
    match *op {
        Step::Load(i) => acc = regs[i as usize],
        Step::Store(i) => regs[i as usize] = acc,
        Step::Clear(i) => regs[i as usize] = Value::Undefined,
        Step::This => acc = frame.this,
        Step::Number(x) => acc = Value::Literal(x),
        Step::Undefined => acc = Value::Undefined,
        Step::Null => acc = Value::Tag(2),
        Step::True => acc = Value::Tag(1),
        Step::False => acc = Value::Tag(0),
        Step::Get => {
            acc.boxed(check);
            check.push(W::local_set("$spec_acc"));
            check.extend(properties::get(
                f,
                state,
                pc,
                acc.receiver_id(),
                &frame.record,
            ));
            let target = format!("$spec_v{n}");
            f.add_local_exact(target.clone(), T::Anyref);
            check.extend([W::local_get("$spec_acc"), W::local_set(target)]);
            acc = Value::Field(n);
        }
        Step::Captured { hops, slot, named } => {
            let target = format!("$spec_v{n}");
            f.add_local_exact(target.clone(), T::Anyref);
            let proven = plan.extension.is_some() && speculation::fast_captures();
            check.extend(captures::read(
                f, state, frame, pc, hops, slot, named, proven, &target,
            ));
            acc = Value::Field(n);
        }
        // The first read dominates this one, or its miss left the region.
        Step::Reuse(first) => acc = Value::Field(frame.base + first),
        Step::Add(i)
        | Step::Sub(i)
        | Step::Mul(i)
        | Step::Div(i)
        | Step::Less(i)
        | Step::LessEqual(i)
        | Step::Greater(i)
        | Step::GreaterEqual(i) => {
            regs[i as usize].numeric(f, state, check);
            acc.numeric(f, state, check);
            let target = format!("$spec_v{n}");
            let comparison = match op {
                Step::Less(_) => Some(W::F64Lt),
                Step::LessEqual(_) => Some(W::F64Le),
                Step::Greater(_) => Some(W::F64Gt),
                Step::GreaterEqual(_) => Some(W::F64Ge),
                _ => None,
            };
            if let Some(comparison) = comparison {
                check.push(comparison);
                f.add_local_exact(target.clone(), T::I32);
                acc = Value::Boolean(n);
            } else {
                check.push(match op {
                    Step::Add(_) => W::F64Add,
                    Step::Sub(_) => W::F64Sub,
                    Step::Mul(_) => W::F64Mul,
                    Step::Div(_) => W::F64Div,
                    _ => unreachable!(),
                });
                f.add_local_exact(target.clone(), T::F64);
                acc = Value::Double(n);
            }
            check.push(W::local_set(target));
        }
        Step::StrictEqual { register, negate } => {
            predicates::equal(f, check, regs[register as usize], acc, negate, n);
            acc = Value::Boolean(n);
        }
        Step::LooseNullish { register, negate } => {
            regs[register as usize].boxed(check);
            check.push(W::call("$fs_loose_nullish"));
            predicates::flag(f, check, negate, n);
            acc = Value::Boolean(n);
        }
        Step::EqualText { length } => {
            acc.boxed(check);
            check.extend([
                predicates::operand(&frame.record, pc + 1),
                W::i32_const(length as i32),
                W::call("$fs_equal_literal"),
            ]);
            predicates::flag(f, check, false, n);
            acc = Value::Boolean(n);
        }
        Step::TypeofIs { kind, negate } => {
            acc.boxed(check);
            predicates::type_is(f, check, kind, negate, n);
            acc = Value::Boolean(n);
        }
        Step::MethodTest => {
            // The read is `Get`'s and is the only part that can miss.
            acc.boxed(check);
            check.push(W::local_set("$spec_acc"));
            check.extend(properties::get(
                f,
                state,
                pc,
                acc.receiver_id(),
                &frame.record,
            ));
            check.push(W::local_get("$spec_acc"));
            predicates::type_is(f, check, predicates::FUNCTION, false, n);
            acc = Value::Boolean(n);
        }
        Step::Not => {
            acc.condition(Test::False, check);
            predicates::flag(f, check, false, n);
            acc = Value::Boolean(n);
        }
        Step::Text => {
            let target = format!("$spec_v{n}");
            f.add_local_exact(target.clone(), T::Anyref);
            check.extend([
                predicates::operand(&frame.record, pc + 1),
                predicates::operand(&frame.record, pc + 5),
                W::call("$new_static_string"),
                W::local_set(target),
            ]);
            acc = Value::Field(n);
        }
        Step::EnterFrame { first, count } => {
            regs[first as usize..(first + count) as usize].fill(UNINITIALIZED);
        }
        Step::LeaveFrame { first, count } => {
            regs[first as usize..(first + count) as usize].fill(Value::Undefined);
        }
        // Only `Store` initializes, and each path knows which ones ran.
        Step::ReadFrame(i) | Step::WriteFrame(i) if regs[i as usize] == UNINITIALIZED => {
            check.push(W::br("$spec_deopt"));
        }
        Step::ReadFrame(i) => acc = regs[i as usize],
        Step::WriteFrame(i) => regs[i as usize] = acc,
        Step::Element(object) => {
            elements::get(f, state, check, regs[object as usize], acc, n);
            acc = Value::Field(n);
        }
        Step::ElementAt(key) => {
            elements::get(f, state, check, acc, regs[key as usize], n);
            acc = Value::Field(n);
        }

        Step::Inherited => {
            let target = format!("$spec_v{n}");
            f.add_local_exact(target.clone(), T::Anyref);
            acc.boxed(check);
            check.push(W::local_set("$spec_acc"));
            properties::inherited(f, check, pc, &frame.record, &target);
            acc = Value::Field(n);
        }
        Step::Length => {
            numbers::length(f, state, check, acc, pc, &frame.record, n);
            acc = Value::Double(n);
        }
        Step::Bits { op, register } => {
            numbers::bits(f, state, check, op, regs[register as usize], acc, n);
            acc = Value::Double(n);
        }
        Step::Unary(op) => {
            numbers::unary(f, state, check, op, acc, n);
            acc = Value::Double(n);
        }
        Step::Inline { .. } => {
            acc = inline::call(f, state, check, plan, regs, n, op, frame);
        }

        Step::Call {
            callee,
            first,
            count,
        } => {
            let (id, inner) = plan.inline.as_deref().unwrap();
            regs[callee as usize].boxed(check);
            check.extend([
                W::global_get(format!("$spec_code_{id}")),
                W::call("$fs_direct_target"),
            ]);
            // The callee's bindings are those of the closure called now, not
            // of the one that was observed or of the caller.
            let captures = inner
                .steps
                .iter()
                .any(|(_, op)| matches!(op, Step::Captured { .. }));
            if captures {
                f.add_local_exact("$spec_callee", T::ref_null("$Function"));
                check.push(W::local_tee("$spec_callee"));
            }
            check.extend([
                W::Identifier("ref.is_null\n".into()),
                W::br_if("$spec_deopt"),
                W::global_get("$fs_call_budget"),
                W::i32_const(0),
                W::I32LeS,
                W::br_if("$spec_deopt"),
            ]);
            if captures {
                f.add_local_exact("$spec_callee_scope", T::ref_null("$Scope"));
                check.extend([
                    W::local_get("$spec_callee"),
                    W::struct_get("$Function", "$scope"),
                    W::local_set("$spec_callee_scope"),
                ]);
            }
            if inner.steps.iter().any(|(_, op)| op.reads_record()) {
                f.add_local_exact("$spec_inner", T::I32);
                check.extend([
                    W::global_get("$fs_tier0_directory"),
                    W::i32_const((id * 4) as i32),
                    W::I32Add,
                    W::I32Load(None),
                    W::local_set("$spec_inner"),
                ]);
            }
            let mut window = vec![Value::Undefined; inner.registers as usize];
            window[..count as usize]
                .copy_from_slice(&regs[first as usize..(first + count) as usize]);
            acc = Value::Undefined;
            let frame = Frame {
                record: "$spec_inner".into(),
                scope: "$spec_callee_scope".into(),
                base: plan.steps.len() as u16,
                this: Value::Undefined,
                depth: 1,
            };
            for (index, (at, step)) in inner.steps.iter().enumerate() {
                if matches!(step, Step::Return) {
                    break;
                }
                let slot = frame.base + index as u16;
                acc = operation(
                    f,
                    state,
                    check,
                    inner,
                    &mut window,
                    acc,
                    slot,
                    *at,
                    step,
                    &frame,
                );
            }
        }
        Step::OwnScope => {}
        Step::RequireObject => match acc {
            Value::Undefined | Value::Tag(2) => check.push(W::br("$spec_deopt")),
            Value::Literal(_) | Value::Double(_) | Value::Boolean(_) | Value::Tag(_) => {}
            _ => {
                acc.boxed(check);
                check.extend([W::call("$is_null_or_undefined"), W::br_if("$spec_deopt")]);
            }
        },
        Step::Branch(..) | Step::Return | Step::Exit { .. } => unreachable!(),
    }
    acc
}
