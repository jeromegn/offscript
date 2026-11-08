//! Conservative numeric range analysis for fixed-buffer indices. No runtime
//! guard substitutes for a failed proof. NaN is tracked separately: clamping a
//! float does not exclude NaN, whereas JS ToInt32 always produces an integer.
use crate::ir::{
    BinaryOp, CompareOp, Condition, Expression, ExpressionKind as E, Program, Statement as S, Type,
};
use anyhow::{Result, bail, ensure};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug)]
struct Range {
    lo: f64,
    hi: f64,
    integer: bool,
    nan: bool,
}
impl Range {
    const UNKNOWN: Self = Self {
        lo: f64::NEG_INFINITY,
        hi: f64::INFINITY,
        integer: false,
        nan: true,
    };
    fn constant(n: f64) -> Self {
        Self {
            lo: n,
            hi: n,
            integer: n.is_finite() && n.fract() == 0.0,
            nan: n.is_nan(),
        }
    }
    fn bounded(lo: f64, hi: f64, integer: bool, nan: bool) -> Self {
        if lo.is_nan() || hi.is_nan() || lo > hi {
            return Self::UNKNOWN;
        }
        Self {
            lo,
            hi,
            integer: integer && lo.abs().max(hi.abs()) <= 9007199254740991.0,
            nan,
        }
    }
    fn union(self, other: Self) -> Self {
        Self::bounded(
            self.lo.min(other.lo),
            self.hi.max(other.hi),
            self.integer && other.integer,
            self.nan || other.nan,
        )
    }
}
type Env = Vec<Range>;

pub fn validate(program: &Program) -> Result<()> {
    // Native buffers must never be smuggled into a JAWSM object representation.
    for record in &program.records {
        ensure!(
            !record.escapes || program.shapes[record.shape].class.is_none(),
            "class instances cannot escape to the generic runtime"
        );
        ensure!(
            !record.escapes
                || !record
                    .fields
                    .iter()
                    .any(|(_, t)| matches!(t, Type::Buffer(_)) || matches!(t, Type::Nullable(inner) if matches!(inner.as_ref(), Type::Buffer(_)))),
            "fixed buffers cannot reach the generic runtime through records"
        );
    }
    for function in program
        .functions
        .iter()
        .chain(std::iter::once(&program.main))
    {
        let mut env = vec![Range::UNKNOWN; function.locals.len()];
        statements(program, &function.body, &mut env)
            .map_err(|error| anyhow::anyhow!("bounds proof in {}: {error:#}", function.name))?;
    }
    Ok(())
}

fn expression(program: &Program, expression: &Expression, env: &mut Env) -> Result<Range> {
    Ok(match &expression.kind {
        E::Number(n) => Range::constant(*n),
        E::ToNumber(v) => {
            self::expression(program, v, env)?;
            Range::UNKNOWN
        }
        E::Local(id) => env[*id],
        E::Conditional {
            condition: cond,
            yes,
            no,
        } => {
            let (mut yes_env, mut no_env) = condition(program, cond, env)?;
            let yes = self::expression(program, yes, &mut yes_env)?;
            let no = self::expression(program, no, &mut no_env)?;
            *env = merge(&yes_env, &no_env);
            yes.union(no)
        }
        E::NonNull(value) | E::Narrowed(value) => self::expression(program, value, env)?,
        E::Negate(value) => {
            let r = self::expression(program, value, env)?;
            Range::bounded(-r.hi, -r.lo, r.integer, r.nan)
        }
        E::ToInt32(value) => {
            let r = self::expression(program, value, env)?;
            if r.lo >= -2147483648.0 && r.hi < 2147483648.0 {
                Range::bounded(
                    if r.nan {
                        r.lo.trunc().min(0.0)
                    } else {
                        r.lo.trunc()
                    },
                    if r.nan {
                        r.hi.trunc().max(0.0)
                    } else {
                        r.hi.trunc()
                    },
                    true,
                    false,
                )
            } else {
                Range::bounded(-2147483648.0, 2147483647.0, true, false)
            }
        }
        E::Sqrt(value) => {
            let r = self::expression(program, value, env)?;
            if r.lo >= 0.0 {
                Range::bounded(r.lo.sqrt(), r.hi.sqrt(), false, r.nan)
            } else {
                Range::UNKNOWN
            }
        }
        E::Binary(op, left, right) => {
            let a = self::expression(program, left, env)?;
            let b = self::expression(program, right, env)?;
            // Unbounded arithmetic may create NaNs (0*infinity, etc.).
            if ![a.lo, a.hi, b.lo, b.hi].iter().all(|n| n.is_finite()) {
                Range::UNKNOWN
            } else {
                let integer = a.integer && b.integer;
                let nan = a.nan || b.nan;
                match op {
                    BinaryOp::ShiftLeft => Range::bounded(-2147483648.0, 2147483647.0, true, false),
                    BinaryOp::Add => Range::bounded(a.lo + b.lo, a.hi + b.hi, integer, nan),
                    BinaryOp::Subtract => Range::bounded(a.lo - b.hi, a.hi - b.lo, integer, nan),
                    BinaryOp::Multiply | BinaryOp::Divide => {
                        if matches!(op, BinaryOp::Divide) && b.lo <= 0.0 && b.hi >= 0.0 {
                            Range::UNKNOWN
                        } else {
                            let values = [a.lo, a.hi]
                                .into_iter()
                                .flat_map(|a| {
                                    [b.lo, b.hi].map(|b| {
                                        if matches!(op, BinaryOp::Multiply) {
                                            a * b
                                        } else {
                                            a / b
                                        }
                                    })
                                })
                                .collect::<Vec<_>>();
                            Range::bounded(
                                values.iter().copied().fold(f64::INFINITY, f64::min),
                                values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                                integer && matches!(op, BinaryOp::Multiply),
                                nan,
                            )
                        }
                    }
                }
            }
        }
        E::BufferRead { buffer, index } => {
            access(program, buffer, index, env)?;
            Range::UNKNOWN
        }
        E::BufferLength(buffer) => {
            self::expression(program, buffer, env)?;
            let Type::Buffer(id) = buffer.ty else {
                unreachable!()
            };
            match (
                program.buffers[id].min_length,
                program.buffers[id].max_length,
            ) {
                (Some(a), Some(b)) => Range::bounded(a as f64, b as f64, true, false),
                _ => Range::UNKNOWN,
            }
        }
        E::Field { object, .. } | E::ArrayLength(object) => {
            self::expression(program, object, env)?;
            Range::UNKNOWN
        }
        E::Call { arguments, .. }
        | E::NewRecord {
            values: arguments, ..
        } => {
            for argument in arguments {
                self::expression(program, argument, env)?;
            }
            Range::UNKNOWN
        }
        E::Sequence {
            statements: body,
            value,
        } => {
            statements(program, body, env)?;
            self::expression(program, value, env)?
        }
        E::Null | E::String(_) | E::NewArray { .. } | E::NewBuffer { .. } => Range::UNKNOWN,
    })
}

fn access(program: &Program, buffer: &Expression, index: &Expression, env: &mut Env) -> Result<()> {
    expression(program, buffer, env)?;
    let range = expression(program, index, env)?;
    let Type::Buffer(id) = buffer.ty else {
        unreachable!()
    };
    let Some(length) = program.buffers[id].min_length else {
        bail!("buffer has no proven allocation length")
    };
    ensure!(
        range.integer && !range.nan && range.lo >= 0.0 && range.hi < length as f64,
        "index must be proven integral and inside [0, {length}); inferred {range:?}"
    );
    Ok(())
}

fn merge(a: &Env, b: &Env) -> Env {
    a.iter().zip(b).map(|(a, b)| a.union(*b)).collect()
}

fn condition(program: &Program, cond: &Condition, env: &Env) -> Result<(Env, Env)> {
    match cond {
        Condition::IsNull { value, .. } => {
            let mut state = env.clone();
            expression(program, value, &mut state)?;
            Ok((state.clone(), state))
        }
        Condition::And(a, b) => {
            let (yes, no) = condition(program, a, env)?;
            let (yes, no_b) = condition(program, b, &yes)?;
            Ok((yes, merge(&no, &no_b)))
        }
        Condition::Or(a, b) => {
            let (yes, no) = condition(program, a, env)?;
            let (yes_b, no) = condition(program, b, &no)?;
            Ok((merge(&yes, &yes_b), no))
        }
        Condition::Compare { op, left, right } => {
            let mut state = env.clone();
            expression(program, left, &mut state)?;
            let value = expression(program, right, &mut state)?;
            let mut yes = state.clone();
            let mut no = state;
            if let E::Local(id) = left.kind
                && value.lo == value.hi
                && value.lo.is_finite()
                && !value.nan
            {
                let n = value.lo;
                let r = yes[id];
                let less = if r.integer { n.ceil() - 1.0 } else { n };
                let greater = if r.integer { n.floor() + 1.0 } else { n };
                let limit = |lo: f64, hi: f64, nan: bool| {
                    Range::bounded(r.lo.max(lo), r.hi.min(hi), r.integer, nan)
                };
                use CompareOp::*;
                match op {
                    Less => {
                        yes[id] = limit(f64::NEG_INFINITY, less, false);
                        no[id] = limit(n, f64::INFINITY, r.nan);
                    }
                    LessEqual => {
                        yes[id] = limit(f64::NEG_INFINITY, n, false);
                        no[id] = limit(greater, f64::INFINITY, r.nan);
                    }
                    Greater => {
                        yes[id] = limit(greater, f64::INFINITY, false);
                        no[id] = limit(f64::NEG_INFINITY, n, r.nan);
                    }
                    GreaterEqual => {
                        yes[id] = limit(n, f64::INFINITY, false);
                        no[id] = limit(f64::NEG_INFINITY, less, r.nan);
                    }
                    Equal => {
                        yes[id] = Range::constant(n);
                    }
                    NotEqual => {
                        no[id] = Range::constant(n);
                    }
                }
            }
            Ok((yes, no))
        }
    }
}

fn written(body: &[S], ids: &mut BTreeSet<usize>) {
    for s in body {
        match s {
            S::Assign(id, _) | S::Bind(id, _) => {
                ids.insert(*id);
            }
            S::Block(body) | S::ForEach { body, .. } => written(body, ids),
            S::If {
                then_body,
                else_body,
                ..
            } => {
                written(then_body, ids);
                written(else_body, ids);
            }
            S::For {
                initializer,
                body,
                update,
                ..
            } => {
                written(initializer, ids);
                written(body, ids);
                written(std::slice::from_ref(update), ids);
            }
            _ => {}
        }
    }
}
fn condition_reads(condition: &Condition, ids: &mut BTreeSet<usize>) {
    match condition {
        Condition::IsNull { value, .. } => local_reads(value, ids),
        Condition::Compare { left, right, .. } => {
            local_reads(left, ids);
            local_reads(right, ids);
        }
        Condition::And(a, b) | Condition::Or(a, b) => {
            condition_reads(a, ids);
            condition_reads(b, ids);
        }
    }
}
fn local_reads(expr: &Expression, ids: &mut BTreeSet<usize>) {
    match &expr.kind {
        E::Conditional { condition, yes, no } => {
            condition_reads(condition, ids);
            local_reads(yes, ids);
            local_reads(no, ids);
        }
        E::Local(id) => {
            ids.insert(*id);
        }
        E::Binary(_, a, b) => {
            local_reads(a, ids);
            local_reads(b, ids);
        }
        E::Narrowed(v)
        | E::NonNull(v)
        | E::Negate(v)
        | E::ToNumber(v)
        | E::ToInt32(v)
        | E::Sqrt(v)
        | E::ArrayLength(v)
        | E::BufferLength(v)
        | E::Field { object: v, .. } => local_reads(v, ids),
        E::BufferRead { buffer, index } => {
            local_reads(buffer, ids);
            local_reads(index, ids);
        }
        E::Call { arguments, .. }
        | E::NewRecord {
            values: arguments, ..
        } => {
            for x in arguments {
                local_reads(x, ids);
            }
        }
        _ => {}
    }
}
fn statements(program: &Program, body: &[S], env: &mut Env) -> Result<()> {
    for s in body {
        match s {
            S::FieldWrite { object, value, .. } => {
                expression(program, object, env)?;
                expression(program, value, env)?;
            }
            S::Bind(id, v) | S::Assign(id, v) => {
                env[*id] = expression(program, v, env)?;
            }
            S::Evaluate(v) | S::Return(v) | S::Log(v) => {
                expression(program, v, env)?;
            }
            S::Block(body) => statements(program, body, env)?,
            S::BufferWrite {
                buffer,
                index,
                value,
            } => {
                access(program, buffer, index, env)?;
                expression(program, value, env)?;
            }
            S::Push { array, value } => {
                expression(program, array, env)?;
                expression(program, value, env)?;
            }
            S::If {
                condition: cond,
                then_body,
                else_body,
            } => {
                let (mut yes, mut no) = condition(program, cond, env)?;
                statements(program, then_body, &mut yes)?;
                statements(program, else_body, &mut no)?;
                *env = merge(&yes, &no);
            }
            S::ForEach {
                array,
                binding,
                body,
            } => {
                expression(program, array, env)?;
                let mut writes = BTreeSet::new();
                written(body, &mut writes);
                writes.insert(*binding);
                for &id in &writes {
                    env[id] = Range::UNKNOWN;
                }
                let mut iteration = env.clone();
                statements(program, body, &mut iteration)?;
                for &id in &writes {
                    env[id] = Range::UNKNOWN;
                }
            }
            S::For {
                initializer,
                condition: cond,
                update,
                body,
            } => {
                statements(program, initializer, env)?;
                let initial = env.clone();
                let mut writes = BTreeSet::new();
                written(body, &mut writes);
                written(std::slice::from_ref(update), &mut writes);
                for &id in &writes {
                    env[id] = Range::UNKNOWN;
                }
                let mut iteration = env.clone();
                // Canonical increasing induction variable, untouched by the body.
                if let (
                    Condition::Compare {
                        op: CompareOp::Less | CompareOp::LessEqual,
                        left,
                        right,
                    },
                    S::Assign(id, step),
                ) = (cond, update.as_ref())
                    && let (E::Local(test_id), E::Binary(BinaryOp::Add, old, increment)) =
                        (&left.kind, &step.kind)
                {
                    let mut body_writes = BTreeSet::new();
                    written(body, &mut body_writes);
                    let mut dependencies = BTreeSet::new();
                    local_reads(right, &mut dependencies);
                    if test_id == id
                        && matches!(old.kind,E::Local(old_id) if old_id == *id)
                        && matches!(increment.kind,E::Number(n) if n == 1.0)
                        && !body_writes.contains(id)
                        && writes.is_disjoint(&dependencies)
                    {
                        let bound = expression(program, right, &mut iteration)?;
                        let start = initial[*id];
                        if start.integer && !start.nan && bound.integer && !bound.nan {
                            let end = if matches!(
                                cond,
                                Condition::Compare {
                                    op: CompareOp::Less,
                                    ..
                                }
                            ) {
                                bound.hi - 1.0
                            } else {
                                bound.hi
                            };
                            iteration[*id] = Range::bounded(start.lo, end, true, false);
                        }
                    }
                }
                // Do not infer integerness solely from numeric comparisons.
                let (mut iteration, _) = condition(program, cond, &iteration)?;
                statements(program, body, &mut iteration)?;
                statements(program, std::slice::from_ref(update), &mut iteration)?;
                for &id in &writes {
                    env[id] = Range::UNKNOWN;
                }
            }
        }
    }
    Ok(())
}
