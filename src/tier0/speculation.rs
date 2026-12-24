//! Bounded decoding of a live Tier 0 record into straight-line steps.
//!
//! The accumulator starts as undefined. `Get` replaces it with a property of
//! itself; a binary step computes `register OP accumulator`, in that operand
//! order. Every step's pc is relative to the record and is a valid
//! interpreter entry when the accumulator and registers hold their values
//! from *before* the step. Property reads and operators can run user code, so
//! a consumer resumes at the failing step and never restarts the body.
//!
//! A plan holds no guest address. `Get` leaves its name at `record + pc + 1`
//! and its mutable site at `record + pc + 5`, both read at run time.
use super::Op;

const HEADER: usize = 36;
const MAX_REGISTERS: u32 = 16;
const MAX_PARAMETERS: u32 = 4;
const MAX_STEPS: usize = 64;

/// Everything else means a Scope, `arguments`, a constructor, suspension, a
/// lexical receiver, a deferred or forwarded header, or a module root.
pub(super) const RESUMABLE: u32 = 4 // arrow
    | super::REGISTER_INPUTS
    | super::UNOBSERVED_RECEIVER
    | super::SIMPLE_RETURN
    | super::HAS_PARAM_FEEDBACK
    | super::PARAM_FEEDBACK_OPEN
    | super::PARAM_FEEDBACK_SECOND
    | super::HAS_SCRIPT_CALL_FEEDBACK;

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct Plan {
    pub registers: u16,
    pub parameters: u16,
    /// Each step and its pc, relative to the record. The last is `Return`.
    /// At most one non-recursive, pure, already compiled callee.
    pub inline: Option<Box<(u32, Plan)>>,
    pub steps: Vec<(u32, Step)>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) enum Step {
    Load(u16),
    Store(u16),
    /// Sets the register to undefined and keeps the accumulator.
    Clear(u16),
    This,
    Get,
    Number(f64),
    Undefined,
    Null,
    True,
    False,
    Call {
        callee: u16,
        first: u16,
        count: u16,
    },
    Add(u16),
    Sub(u16),
    Mul(u16),
    Div(u16),
    Less(u16),
    Return,
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// The record's instructions, without its header or call-site table. The
/// scope-key address at offset 24 ends both, even when there are no keys.
fn instructions(data: &[u8], record: usize) -> Option<&[u8]> {
    let start = record.checked_add(HEADER)?;
    let mut end = word(data, record.checked_add(24)?)? as usize;
    let code = data.get(start..end)?;
    if code.len() >= 12 && word(data, end - 4)? == super::CALL_SITES_MAGIC {
        // Anchor, (pc, offset) pairs, count, magic.
        let table = (word(data, end - 8)? as usize)
            .checked_mul(8)?
            .checked_add(12)?;
        end = end.checked_sub(table)?;
    }
    data.get(start..end)
}

#[cfg(test)]
fn decode(data: &[u8], record: usize) -> Option<Plan> {
    read_plan(data, record, false, None)
}

/// A target is only a prediction. The caller will check the live function
/// against the installed scalar code for its namespace at every call.
pub(crate) fn candidate(data: &[u8], record: usize, target: Option<(u32, usize)>) -> Option<Plan> {
    read_plan(data, record, false, target)
}

fn read_plan(
    data: &[u8],
    record: usize,
    installed: bool,
    target: Option<(u32, usize)>,
) -> Option<Plan> {
    if record == 0 || !record.is_multiple_of(4) {
        return None;
    }
    let registers = word(data, record)?;
    let parameters = word(data, record.checked_add(4)?)?;
    let threshold = word(data, record.checked_add(12)?)?;
    let flags = word(data, record.checked_add(20)?)?;
    let scope_keys = word(data, record.checked_add(28)?)?;
    // Only a verified installed callee may have a zero threshold. A failed
    // deferred header has no registers or instructions, so cannot qualify.
    // The maximum: promotion is disabled, already queued or cancelled.
    if (threshold == 0) != installed
        || threshold == u32::MAX
        || flags & !RESUMABLE != 0
        || scope_keys != 0
        || !(1..=MAX_REGISTERS).contains(&registers)
        || parameters > MAX_PARAMETERS.min(registers)
    {
        return None;
    }
    let code = instructions(data, record)?;
    // Keep the bounded decode on the stack until a return or inline call.
    let mut steps = [const { (0, Step::Return) }; MAX_STEPS];
    let mut at = 0;
    let mut profitable = false;
    let mut inline = None;
    for index in 0..MAX_STEPS {
        let (step, length) = instruction(code.get(at..)?, registers)?;
        if let Step::Call { count, .. } = step {
            if inline.is_some() {
                return None;
            }
            let (id, address) = target?;
            let inner = read_plan(data, address, true, None)?;
            if inner.parameters != count
                || inner.steps.len() > 20
                || inner.steps.iter().any(|(_, op)| matches!(op, Step::This))
            {
                return None;
            }
            inline = Some(Box::new((id, inner)));
            profitable = true;
        }
        profitable |= matches!(
            step,
            Step::Get | Step::Add(_) | Step::Sub(_) | Step::Mul(_) | Step::Div(_) | Step::Less(_)
        );
        let done = matches!(step, Step::Return);
        steps[index] = ((HEADER + at) as u32, step);
        if done {
            return profitable.then(|| Plan {
                inline,
                registers: registers as u16,
                parameters: parameters as u16,
                steps: steps[..=index].to_vec(),
            });
        }
        at += length;
    }
    None
}

/// One instruction and its length. No supported instruction jumps, so the
/// first `Return` ends the body and later bytes are never interpreted.
fn instruction(code: &[u8], registers: u32) -> Option<(Step, usize)> {
    let register = || {
        let register = u16::from_le_bytes(code.get(1..3)?.try_into().ok()?);
        (u32::from(register) < registers).then_some(register)
    };
    // A fused prefix runs the next instruction without dispatching it. The
    // inner instruction remains an entry, so the prefix is an ordinary Load.
    let prefix = |next: Op| {
        (code.get(3) == Some(&next.primary())).then_some(())?;
        Some((Step::Load(register()?), 3))
    };
    let opcode = *code.first()?;
    let is = |op: Op| opcode == op.primary();
    Some(if is(Op::Return) {
        (Step::Return, 1)
    } else if is(Op::Undefined) {
        (Step::Undefined, 1)
    } else if is(Op::Null) {
        (Step::Null, 1)
    } else if is(Op::True) {
        (Step::True, 1)
    } else if is(Op::False) {
        (Step::False, 1)
    } else if is(Op::This) {
        (Step::This, 1)
    } else if is(Op::Number) {
        let value = f64::from_le_bytes(code.get(1..9)?.try_into().ok()?);
        // The emitter has no NaN literal; its payload could name a hole.
        if value.is_nan() {
            return None;
        }
        (Step::Number(value), 9)
    } else if is(Op::Get) {
        let length = 5 + crate::lookups::SITE_BYTES;
        code.get(..length)?;
        (Step::Get, length)
    } else if is(Op::Call)
        || is(Op::TailCall)
        || opcode == super::FEEDBACK_CALL
        || opcode == super::FEEDBACK_CALL + 1
    {
        let callee = register()?;
        let receiver = u16::from_le_bytes(code.get(3..5)?.try_into().ok()?);
        let first = u16::from_le_bytes(code.get(5..7)?.try_into().ok()?);
        let count = u16::from(*code.get(7)?);
        if (receiver != u16::MAX && receiver as u32 >= registers)
            || count > 4
            || first as u32 + count as u32 > registers
        {
            return None;
        }
        code.get(..12)?;
        (
            Step::Call {
                callee,
                first,
                count,
            },
            12,
        )
    } else if is(Op::PrimeCallee) {
        (Step::Store(register()?), 3)
    } else if is(Op::ProbeLocal) {
        (Step::Load(register()?), 3)
    } else if is(Op::LoadForGet) {
        prefix(Op::Get)?
    } else if is(Op::LoadForLess) {
        prefix(Op::Less)?
    } else if is(Op::Load) {
        (Step::Load(register()?), 3)
    } else if is(Op::Store) {
        (Step::Store(register()?), 3)
    } else if is(Op::Clear) {
        (Step::Clear(register()?), 3)
    } else if is(Op::Add) {
        (Step::Add(register()?), 3)
    } else if is(Op::Sub) {
        (Step::Sub(register()?), 3)
    } else if is(Op::Mul) {
        (Step::Mul(register()?), 3)
    } else if is(Op::Div) {
        (Step::Div(register()?), 3)
    } else if is(Op::Less) {
        (Step::Less(register()?), 3)
    }
    // Not Integer: it makes a raw i31 for internal helpers, where 0, 1 and 2
    // are false, true and null rather than JavaScript Numbers.
    else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tier0::deferred;
    use jawsm::lazy::LazyKind;

    const RECORD: usize = 4096;

    /// A record at `RECORD` whose scope-key address ends `code`.
    fn record(registers: u32, parameters: u32, code: &[u8]) -> Vec<u8> {
        let mut data = vec![0; RECORD + HEADER];
        data.extend(code);
        let end = data.len() as u32;
        for (at, value) in [
            (0, registers),
            (4, parameters),
            (12, 100),
            (24, end),
            (32, u32::MAX),
        ] {
            set(&mut data, at, value);
        }
        data
    }

    fn set(data: &mut [u8], at: usize, value: u32) {
        data[RECORD + at..RECORD + at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn reg(op: Op, register: u16) -> Vec<u8> {
        let [low, high] = register.to_le_bytes();
        vec![op.primary(), low, high]
    }

    fn get() -> Vec<u8> {
        let mut code = vec![Op::Get.primary()];
        code.extend(200u32.to_le_bytes());
        // Site contents are run-time data and must not affect a plan.
        code.extend([0xff; crate::lookups::SITE_BYTES]);
        code
    }

    fn placed(source: &str, kind: LazyKind) -> Vec<u8> {
        let body = deferred::emit(source, kind, false).unwrap();
        let mut header = [0; HEADER];
        header[12..16].copy_from_slice(&100u32.to_le_bytes());
        let unit = deferred::place(
            &body,
            RECORD as u32,
            &header,
            &[],
            |_| Ok(Some(200)),
            |_| None,
        )
        .unwrap();
        let mut data = vec![0; RECORD];
        data.extend(unit.data);
        data
    }

    fn shown(data: &[u8]) -> String {
        format!("{:?}", decode(data, RECORD).expect("supported body").steps)
    }

    #[test]
    fn emitted_bodies_decode_with_resume_offsets() {
        let data = placed(
            "function f(p, q) { return p.x + q; }",
            LazyKind::Declaration,
        );
        assert_eq!(
            shown(&data),
            "[(36, Load(0)), (39, Get), (76, Store(2)), (79, Load(1)), (82, Add(2)), (85, Return)]"
        );
        let plan = decode(&data, RECORD).unwrap();
        assert_eq!((plan.registers, plan.parameters), (3, 2));
        assert_eq!(data[RECORD + 39], Op::Get.primary());
        assert_eq!(word(&data, RECORD + 39 + 1), Some(200));

        let data = placed("p => p.x * 2", LazyKind::Arrow);
        assert_eq!(
            shown(&data),
            "[(36, Load(0)), (39, Get), (76, Store(1)), (79, Number(2.0)), (88, Mul(1)), (91, Return)]"
        );
        let data = placed("function f(a, b) { return a < b; }", LazyKind::Declaration);
        assert_eq!(shown(&data), "[(36, Load(1)), (39, Less(0)), (42, Return)]");
    }

    #[test]
    fn emitted_bodies_outside_the_subset_are_rejected() {
        for source in [
            "function f(a) { return a; }",
            "function f(a) { return a.x ? 1 : 2; }",
            "function f(a) { return a.x(); }",
            "function f(a) { const x = a.x; return x; }",
            "function f(a) { return arguments.length + a; }",
            "function f(a = 1) { return a + 1; }",
            "function f(a, b, c, d, e) { return a + b; }",
            "function f(a) { return a.x + outer; }",
        ] {
            assert!(
                decode(&placed(source, LazyKind::Declaration), RECORD).is_none(),
                "{source}"
            );
        }
    }

    #[test]
    fn supported_instructions_keep_their_operands() {
        let mut code = vec![];
        for op in [Op::This, Op::Undefined, Op::Null, Op::True, Op::False] {
            code.push(op.primary());
        }
        for op in [
            Op::Load,
            Op::Store,
            Op::Clear,
            Op::Add,
            Op::Sub,
            Op::Mul,
            Op::Div,
            Op::Less,
        ] {
            code.extend(reg(op, 1));
        }
        code.push(Op::Number.primary());
        code.extend((-0.0f64).to_le_bytes());
        code.push(Op::Return.primary());
        assert_eq!(
            shown(&record(2, 1, &code)),
            "[(36, This), (37, Undefined), (38, Null), (39, True), (40, False), \
             (41, Load(1)), (44, Store(1)), (47, Clear(1)), (50, Add(1)), (53, Sub(1)), \
             (56, Mul(1)), (59, Div(1)), (62, Less(1)), (65, Number(-0.0)), (74, Return)]"
        );
    }

    #[test]
    fn code_ends_before_call_sites_and_at_the_first_return() {
        let mut code = reg(Op::Add, 0);
        code.push(Op::Return.primary());
        // Unreachable bytes need not decode.
        code.push(Op::Call.primary());
        super::super::append_call_sites(&mut code, &[(40, 5)], Some(9));
        assert_eq!(shown(&record(1, 1, &code)), "[(36, Add(0)), (39, Return)]");

        // Without a Return the table must not be read as instructions.
        let mut code = reg(Op::Add, 0);
        super::super::append_call_sites(&mut code, &[(36, 5)], Some(0));
        assert!(decode(&record(1, 1, &code), RECORD).is_none());

        let mut data = record(1, 1, &code);
        let end = data.len();
        data[end - 8..end - 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&data, RECORD).is_none());
    }

    #[test]
    fn headers_are_validated() {
        let mut code = reg(Op::Add, 0);
        code.push(Op::Return.primary());
        let valid = record(1, 1, &code);
        for flags in [0, 4, RESUMABLE] {
            let mut data = valid.clone();
            set(&mut data, 20, flags);
            assert!(decode(&data, RECORD).is_some(), "{flags:#x}");
        }
        for bit in (0..32)
            .map(|bit| 1u32 << bit)
            .filter(|bit| bit & RESUMABLE == 0)
        {
            let mut data = valid.clone();
            set(&mut data, 20, bit);
            assert!(decode(&data, RECORD).is_none(), "{bit:#x}");
        }
        for (at, value) in [
            (0, 0),
            (0, 17),
            (4, 2),
            (4, 5),
            (12, 0),
            (12, u32::MAX),
            (28, 1),
            (24, 0),
            (24, RECORD as u32),
            (24, RECORD as u32 + 36),
            (24, u32::MAX),
        ] {
            let mut data = valid.clone();
            set(&mut data, at, value);
            assert!(decode(&data, RECORD).is_none(), "{at}: {value}");
        }
        for at in [0, RECORD + 1, valid.len(), usize::MAX - 3] {
            assert!(decode(&valid, at).is_none(), "{at}");
        }
        for length in RECORD..valid.len() {
            assert!(decode(&valid[..length], RECORD).is_none(), "{length}");
        }
    }

    #[test]
    fn malformed_and_unsupported_code_is_rejected() {
        let nan = [
            &[Op::Number.primary()][..],
            &f64::NAN.to_le_bytes(),
            &reg(Op::Add, 0),
        ]
        .concat();
        for mut code in [
            reg(Op::Add, 1),
            reg(Op::Load, 0),
            [reg(Op::LoadForGet, 0), reg(Op::Add, 0)].concat(),
            [reg(Op::LoadForLess, 0), reg(Op::Add, 0)].concat(),
            [reg(Op::Add, 0), vec![Op::Integer.primary(), 1, 0, 0, 0]].concat(),
            [reg(Op::Add, 0), vec![Op::ESCAPE, 0]].concat(),
            nan,
        ] {
            code.push(Op::Return.primary());
            assert!(decode(&record(1, 1, &code), RECORD).is_none(), "{code:?}");
        }
        let mut code = get();
        code.pop();
        assert!(decode(&record(1, 1, &code), RECORD).is_none());
    }

    #[test]
    fn step_count_is_bounded() {
        for (adds, supported) in [(MAX_STEPS - 1, true), (MAX_STEPS, false)] {
            let mut code = reg(Op::Add, 0).repeat(adds);
            code.push(Op::Return.primary());
            assert_eq!(
                decode(&record(1, 1, &code), RECORD).is_some(),
                supported,
                "{adds}"
            );
        }
    }
}
