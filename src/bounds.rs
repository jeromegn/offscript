//! Conservative numeric range analysis for fixed-buffer indices. No runtime
//! guard substitutes for a failed proof. NaN is tracked separately: clamping a
//! float does not exclude NaN, whereas JS ToInt32 always produces an integer.
//!
//! A range whose numeric interval is empty (`lo > hi`) admits no number. With
//! `nan` it describes a value that can only be NaN; without it no value at all,
//! so a program point where any local has such a range is unreachable. This is
//! how contradictory narrowing (`g >= 0` when `g` is proven `-1`) is kept
//! precise instead of widening to an unknown range.
use crate::ir::{
    BinaryOp, CompareOp, Condition, Expression, ExpressionKind as E, Program, Statement as S, Type,
};
use anyhow::{Result, bail, ensure};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// No value: the program point holding it is unreachable.
    const EMPTY: Self = Self::empty(false);
    /// An empty numeric interval, optionally admitting only NaN.
    const fn empty(nan: bool) -> Self {
        Self {
            lo: f64::INFINITY,
            hi: f64::NEG_INFINITY,
            integer: true,
            nan,
        }
    }
    fn constant(n: f64) -> Self {
        if n.is_nan() {
            return Self::empty(true);
        }
        Self {
            lo: n,
            hi: n,
            integer: n.is_finite() && n.fract() == 0.0,
            nan: false,
        }
    }
    /// The interval `[lo, hi]`. A NaN bound is unknown; `lo > hi` is empty and
    /// admits only NaN when `nan` (NaN fails every ordered comparison, so a
    /// contradictory interval does not exclude it).
    fn bounded(lo: f64, hi: f64, integer: bool, nan: bool) -> Self {
        if lo.is_nan() || hi.is_nan() {
            return Self::UNKNOWN;
        }
        if lo > hi {
            return Self::empty(nan);
        }
        Self {
            lo,
            hi,
            integer: integer && lo.abs().max(hi.abs()) <= 9007199254740991.0,
            nan,
        }
    }
    /// The numeric interval admits no number (the value may still be NaN).
    fn is_empty(self) -> bool {
        self.lo > self.hi
    }
    /// No value at all, neither a number nor NaN.
    fn is_unreachable(self) -> bool {
        self.is_empty() && !self.nan
    }
    /// Whether the non-NaN number `n` may be a value of this range.
    fn admits(self, n: f64) -> bool {
        self.lo <= n && n <= self.hi && (!self.integer || n.fract() == 0.0)
    }
    fn union(self, other: Self) -> Self {
        // Empty intervals are the identity: `min`/`max` against the infinite
        // sentinels return the other bound.
        Self::bounded(
            self.lo.min(other.lo),
            self.hi.max(other.hi),
            self.integer && other.integer,
            self.nan || other.nan,
        )
    }
}
type Env = Vec<Range>;

/// An environment is unreachable when some local has no possible value.
fn reachable(env: &Env) -> bool {
    !env.iter().any(|r| r.is_unreachable())
}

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
            let value = match (reachable(&yes_env), reachable(&no_env)) {
                (true, false) => yes,
                (false, true) => no,
                _ => yes.union(no),
            };
            *env = merge(&yes_env, &no_env);
            value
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
            if r.is_empty() {
                // sqrt(NaN) is NaN; no input gives no output.
                r
            } else if r.lo >= 0.0 {
                Range::bounded(r.lo.sqrt(), r.hi.sqrt(), false, r.nan)
            } else {
                Range::UNKNOWN
            }
        }
        E::Binary(op, left, right) => {
            let a = self::expression(program, left, env)?;
            let b = self::expression(program, right, env)?;
            if a.is_unreachable() || b.is_unreachable() {
                Range::EMPTY
            } else if a.is_empty() || b.is_empty() {
                // One operand is always NaN (ToInt32 maps it to 0 for shifts).
                match op {
                    BinaryOp::ShiftLeft => Range::bounded(-2147483648.0, 2147483647.0, true, false),
                    _ => Range::empty(true),
                }
            // Unbounded arithmetic may create NaNs (0*infinity, etc.).
            } else if ![a.lo, a.hi, b.lo, b.hi].iter().all(|n| n.is_finite()) {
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
    // An access that can never execute cannot trap.
    if range.is_unreachable() || !reachable(env) {
        return Ok(());
    }
    ensure!(
        range.integer && !range.nan && range.lo >= 0.0 && range.hi < length as f64,
        "index must be proven integral and inside [0, {length}); inferred {range:?}"
    );
    Ok(())
}

fn merge(a: &Env, b: &Env) -> Env {
    // Facts from an unreachable path must not widen the reachable one.
    if !reachable(a) {
        return b.clone();
    }
    if !reachable(b) {
        return a.clone();
    }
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
                    // NaN never equals `n`; a range not admitting `n` never does.
                    Equal => {
                        yes[id] = if r.admits(n) {
                            Range::constant(n)
                        } else {
                            Range::EMPTY
                        };
                    }
                    NotEqual => {
                        no[id] = if r.admits(n) {
                            Range::constant(n)
                        } else {
                            Range::EMPTY
                        };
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
        // Code after an unreachable point is unreachable too, even when it
        // assigns the local whose empty range proved that.
        let dead = !reachable(env);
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
                if reachable(env) {
                    for &id in &writes {
                        env[id] = Range::UNKNOWN;
                    }
                }
                let mut iteration = env.clone();
                statements(program, body, &mut iteration)?;
                if reachable(env) {
                    for &id in &writes {
                        env[id] = Range::UNKNOWN;
                    }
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
                if reachable(env) {
                    for &id in &writes {
                        env[id] = Range::UNKNOWN;
                    }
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
        if dead {
            env.fill(Range::EMPTY);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Range;
    use crate::ir::tests::{native_error, run_native};

    #[test]
    fn bounds_contradictory_intervals_are_empty_not_unknown() {
        let r = Range::bounded(0.0, -1.0, true, false);
        assert!(r.is_unreachable());
        assert_eq!(r, Range::EMPTY);
        // NaN fails every ordered comparison: a contradictory interval that may
        // be NaN is still reachable, with NaN as its only value.
        let nan_only = Range::bounded(0.0, -1.0, true, true);
        assert!(nan_only.is_empty() && !nan_only.is_unreachable() && nan_only.nan);
        assert_eq!(Range::constant(f64::NAN), nan_only);
        // A NaN bound is unknown, not empty.
        assert_eq!(Range::bounded(f64::NAN, 1.0, true, false), Range::UNKNOWN);
    }

    #[test]
    fn bounds_empty_union_is_identity() {
        let r = Range::bounded(2.0, 5.0, true, false);
        assert_eq!(Range::EMPTY.union(r), r);
        assert_eq!(r.union(Range::EMPTY), r);
        assert_eq!(Range::EMPTY.union(Range::EMPTY), Range::EMPTY);
        let with_nan = r.union(Range::empty(true));
        assert_eq!((with_nan.lo, with_nan.hi, with_nan.integer, with_nan.nan), (2.0, 5.0, true, true));
        assert!(Range::empty(true).union(Range::EMPTY).nan);
    }

    #[test]
    fn bounds_merge_ignores_unreachable_paths() {
        let live = vec![Range::bounded(1.0, 1.0, true, false), Range::UNKNOWN];
        let dead = vec![Range::bounded(9.0, 9.0, true, false), Range::EMPTY];
        assert_eq!(super::merge(&live, &dead), live);
        assert_eq!(super::merge(&dead, &live), live);
        assert!(!super::reachable(&super::merge(&dead, &dead)));
    }

    const BUFFER_PREFIX: &str = "const buf: Float64Array = new Float64Array(4);";

    fn buffer_program(body: &str, call: &str) -> String {
        format!("function f(p: number): number {{ {BUFFER_PREFIX} {body} return buf[0] + buf[1] + buf[2] + buf[3]; }} {call}")
    }

    #[test]
    fn bounds_native_contradictory_guards_are_unreachable() {
        // `g` is proven -1 or 2, so each guarded access never executes.
        let source = r#"
            function f(): number {
                const buf: Float64Array = new Float64Array(4);
                let g: number = -1 | 0;
                if (g >= 0 && g < 4) {
                    buf[g] = 7;
                }
                return buf[0];
            }
            function h(): number {
                const buf: Float64Array = new Float64Array(2);
                let g: number = (2.5) | 0;
                if (g >= 0 && g < 2) {
                    buf[g] = buf[g] + 7;
                }
                return buf[0] + buf[1];
            }
            function k(): number {
                const buf: Float64Array = new Float64Array(4);
                let g: number = 9;
                if (g < 4) {
                    buf[g] = 1;
                } else {
                    buf[3] = 2;
                }
                if (g === 2) {
                    buf[g + 5] = 3;
                }
                const v: number = g >= 4 ? 0 : buf[g];
                return buf[3] + v;
            }
            function loop(n: number): number {
                const buf: Float64Array = new Float64Array(4);
                for (let i: number = 5; i < 4; i++) {
                    buf[i] = 1;
                }
                let g: number = -1 | 0;
                if (g >= 0) {
                    for (let i: number = 0; i < 4; i++) {
                        g = 100;
                        buf[g] = 1;
                    }
                }
                return buf[0];
            }
            console.log(f());
            console.log(h());
            console.log(k());
            console.log(loop(0));
        "#;
        assert_eq!(run_native(source), "0\n0\n2\n0\n");
    }

    #[test]
    fn bounds_native_reachable_accesses_after_empty_paths_are_checked() {
        let source = r#"
            function f(p: number): number {
                const buf: Float64Array = new Float64Array(4);
                let g: number = 2;
                if (g > 5) {
                    g = 100;
                }
                buf[g] = 3;
                for (let i: number = 0; i < 4; i++) {
                    buf[i] = buf[i] + i;
                }
                return buf[0] + buf[1] + buf[2] + buf[3];
            }
            console.log(f(0));
        "#;
        assert_eq!(run_native(source), "9\n");
    }

    #[test]
    fn bounds_native_unsound_accesses_are_still_rejected() {
        for (body, call) in [
            // Plain out of bounds, and a guard that is reachable but too wide.
            ("buf[4] = 1;", "console.log(f(0));"),
            ("let g: number = 3 | 0; if (g >= 0 && g < 5) { buf[g + 1] = 1; }", "console.log(f(0));"),
            // A parameter may be NaN or fractional after numeric guards.
            ("if (p >= 0 && p < 4) { buf[p] = 1; }", "console.log(f(1));"),
            ("if (p < 0) { } else { buf[p | 0] = 1; }", "console.log(f(1));"),
            // p is -1 or NaN in the innermost else; `p < 0` failing then
            // means p is NaN, which is reachable and never a valid index.
            (
                "let x: number = 0; if (p < -1) { } else if (p > -1) { } else { x = p; } \
                 if (x < 0) { } else { buf[x] = 1; }",
                "console.log(f(-1));",
            ),
            (
                "if (p < -1) { } else if (p > -1) { } else { if (p < 0) { } else { buf[p] = 1; } }",
                "console.log(f(0));",
            ),
            // NaN-only values stay NaN through arithmetic.
            (
                "if (p < -1) { } else if (p > -1) { } else { if (p >= 0) { } else { buf[p + 1] = 1; } }",
                "console.log(f(-1));",
            ),
            // A loop that runs still checks its induction variable.
            ("for (let i: number = 0; i < 4; i++) { buf[i + 1] = 1; }", "console.log(f(0));"),
            // Equality with an out-of-range constant is unreachable only for
            // the matching branch.
            ("let g: number = 9; if (g === 2) { } else { buf[g] = 1; }", "console.log(f(0));"),
        ] {
            let source = buffer_program(body, call);
            let error = native_error(&source);
            assert!(error.contains("bounds proof"), "{source}\n{error}");
        }
    }

    #[test]
    fn bounds_native_nan_excluded_branches_still_prove_indices() {
        // `p` is -1 or NaN in the innermost else: `p >= 0` can never be true.
        let source = buffer_program(
            "if (p < -1) { } else if (p > -1) { } else { if (p >= 0) { buf[p] = 1; } else { buf[2] = 5; } }",
            "console.log(f(-1)); console.log(f(0 / 0)); console.log(f(3));",
        );
        assert_eq!(run_native(&source), "5\n5\n0\n");
    }
}
