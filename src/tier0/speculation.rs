//! Bounded decoding of a live Tier 0 record into bounded paths.
//!
//! The accumulator starts as undefined. `Get` replaces it with a property of
//! itself; a binary step computes `register OP accumulator`, in that operand
//! order. Every step's pc is relative to the record and is a valid
//! interpreter entry when the accumulator and registers hold their values
//! from *before* the step. Property reads and operators can run user code, so
//! ordinary regions resume at the failing step. A region with virtualized
//! scope slots is effect-free and restarts the ordinary body instead.
//!
//! A plan holds no guest address. `Get` leaves its name at `record + pc + 1`
//! and its mutable site at `record + pc + 5`, both read at run time. A named
//! `Captured` also reads its name there. Its position is part of the plan,
//! so a cached site is only a prediction for the closure that runs.
use super::Op;
mod branches;
pub(crate) mod extended;
pub(crate) use branches::Test;

const HEADER: usize = 36;
const MAX_REGISTERS: u32 = 16;
const MAX_PARAMETERS: u32 = 4;
const MAX_STEPS: usize = 64;
/// Predicates, block-local bindings, literals and dense elements. Without them
/// a region holds only property reads, bindings and arithmetic.
const ADAPTIVE: bool = cfg!(feature = "adaptive-codegen");

/// `OFFSCRIPT_SPEC_EXTEND=1`: also build the wider plans of `extended`. Read
/// when a batch is planned, never by running code.
pub(crate) fn extend() -> bool {
    static EXTEND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *EXTEND.get_or_init(|| ADAPTIVE && std::env::var("OFFSCRIPT_SPEC_EXTEND").as_deref() == Ok("1"))
}

/// Keep these trials independent so that a worker and its compiler always
/// agree on the assumptions recorded in a native unit, including on restart.
pub(crate) fn fast_captures() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        extend() && std::env::var_os("OFFSCRIPT_SPEC_CAPTURES").is_some_and(|v| v == "1")
    })
}

pub(crate) fn scoped_regions() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        extend() && std::env::var_os("OFFSCRIPT_SPEC_SCOPES").is_some_and(|v| v == "1")
    })
}

/// Each environment between a closure and a binding costs one load.
const MAX_HOPS: u16 = 8;

/// Registers of an extended plan's function, with its Scope's bindings.
const MAX_WINDOW: usize = 48;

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
    /// Present in an extended plan only: the callees its `Inline` steps name
    /// by index, with their lazy ids. They need not be installed.
    pub extension: Option<Vec<(u32, Plan)>>,
}

impl Plan {
    /// Whether a miss starts the ordinary body instead of resuming.
    pub fn restarts(&self) -> bool {
        matches!(self.steps.first(), Some((_, Step::OwnScope)))
    }

    /// The lazy ids of all inlined functions.
    pub fn targets(&self, out: &mut std::collections::BTreeSet<u32>) {
        let inline = self.inline.iter().map(|callee| &**callee);
        for (id, plan) in inline.chain(self.extension.iter().flatten()) {
            out.insert(*id);
            plan.targets(out);
        }
    }

    pub fn reads_length(&self) -> bool {
        self.steps.iter().any(|(_, op)| matches!(op, Step::Length))
            || self
                .extension
                .iter()
                .flatten()
                .any(|(_, plan)| plan.reads_length())
    }

    /// Emitted steps. A callee counts once for each call of it.
    pub fn size(&self) -> usize {
        self.steps
            .iter()
            .map(|(_, op)| match (op, &self.extension) {
                (Step::Inline { target, .. }, Some(callees)) => {
                    1 + callees[*target as usize].1.size()
                }
                _ => 1,
            })
            .sum()
    }
}

// Plans are part of a cache key by variant index: append new steps.
#[derive(Clone, Copy, Debug, serde::Serialize)]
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
    /// Reads a binding `hops` environments above the closure's own, live. The
    /// uninitialized marker is a miss. Placement proved the position of a
    /// binding unless it is `named`: that came from a site's cache, and is
    /// valid only while the slot's metadata has the name of the site.
    Captured {
        hops: u16,
        slot: u16,
        named: bool,
    },
    /// The binding which the `Captured` step at this index has already read.
    /// No step of a plan can run code that assigns or initializes it.
    Reuse(u16),
    /// The taken arm is next. The index starts the other arm.
    Branch(Test, u16),
    LessEqual(u16),
    Greater(u16),
    GreaterEqual(u16),
    /// Strict equality never converts, so it has no guard.
    StrictEqual {
        register: u16,
        negate: bool,
    },
    /// `register == null`: the accumulator is null or undefined on this path.
    LooseNullish {
        register: u16,
        negate: bool,
    },
    /// The accumulator against a literal, whose address is at `pc + 1`.
    EqualText {
        length: u32,
    },
    TypeofIs {
        kind: u8,
        negate: bool,
    },
    /// `typeof accumulator.name === "function"`, with the operands of `Get`.
    MethodTest,
    Not,
    /// A string literal: its address is at `pc + 1`, its length at `pc + 5`.
    Text,
    /// Puts block-local registers in the TDZ. The accumulator stays.
    EnterFrame {
        first: u16,
        count: u16,
    },
    LeaveFrame {
        first: u16,
        count: u16,
    },
    /// Miss in the TDZ, where the interpreter throws.
    ReadFrame(u16),
    WriteFrame(u16),
    /// `register[accumulator]`, from the dense elements of an Array.
    Element(u16),
    /// `accumulator[register]`.
    ElementAt(u16),
    // The remaining steps occur in extended plans only.
    /// A call of `extension[target]`. A miss anywhere in the callee makes
    /// the call itself in the interpreter: no step has an effect to undo.
    Inline {
        callee: u16,
        /// `u16::MAX` without one.
        receiver: u16,
        first: u16,
        count: u16,
        target: u16,
    },
    /// `Get` of a data property that a watched prototype holds.
    Inherited,
    /// `accumulator.length` of an Array or a string.
    Length,
    /// `register OP accumulator` on the int32 values of two Numbers.
    Bits {
        op: Bit,
        register: u16,
    },
    Unary(Unary),
    /// Always leaves: this arm had not run when the plan was made. `this`
    /// says whether the instructions from here on read the receiver.
    Exit {
        this: bool,
    },
    /// First in the plan of a function with its own Scope, whose bindings are
    /// registers here (`extended::scoped`). The interpreter could not go on
    /// without the Scope, so a miss starts the ordinary body from its top.
    OwnScope,
    /// Miss if the accumulator is null or undefined, where destructuring
    /// throws. The accumulator stays.
    RequireObject,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(crate) enum Bit {
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Ushr,
}

/// Arithmetic on the accumulator, a Number.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(crate) enum Unary {
    Negate,
    /// `+x` and the ToNumeric of `x++`, which return a Number as it is.
    Same,
    Increment,
    Decrement,
    /// `x | 0`.
    Int32,
    /// `x >>> 0`.
    Uint32,
}

impl Step {
    /// Whether the step assumes something about its operands. Such steps are
    /// what a region saves, and each has one exit.
    pub fn guarded(&self) -> bool {
        matches!(
            self,
            Self::Get
                | Self::MethodTest
                | Self::Element(_)
                | Self::ElementAt(_)
                | Self::Call { .. }
                | Self::Inline { .. }
                | Self::Inherited
                | Self::Length
                | Self::Unary(_)
        ) || self.arithmetic().is_some()
    }

    /// Whether the emitted step can leave the region.
    pub fn exits(&self) -> bool {
        self.guarded()
            || matches!(
                self,
                Self::Captured { .. }
                    | Self::ReadFrame(_)
                    | Self::WriteFrame(_)
                    | Self::RequireObject
            )
    }

    /// Whether the emitted step loads operands from its record.
    pub fn reads_record(&self) -> bool {
        matches!(
            self,
            Self::Get
                | Self::MethodTest
                | Self::Text
                | Self::EqualText { .. }
                | Self::Inherited
                | Self::Length
                | Self::Captured { named: true, .. }
        )
    }

    /// The left operand's register of a step that needs two Numbers.
    fn arithmetic(&self) -> Option<u16> {
        match *self {
            Self::Add(i)
            | Self::Sub(i)
            | Self::Mul(i)
            | Self::Div(i)
            | Self::Less(i)
            | Self::LessEqual(i)
            | Self::Greater(i)
            | Self::GreaterEqual(i)
            | Self::Bits { register: i, .. } => Some(i),
            _ => None,
        }
    }
}

/// How many different guarded instructions a plan has. A shared tail is
/// copied into both arms of a branch, but runs once.
pub(crate) fn guards(steps: &[(u32, Step)]) -> usize {
    let guarded = steps.iter().enumerate().filter(|(_, (_, op))| op.guarded());
    if !ADAPTIVE {
        return guarded.count();
    }
    guarded
        .filter(|&(index, &(pc, _))| steps[..index].iter().all(|&(earlier, _)| earlier != pc))
        .count()
}

/// What a value is on the path decoded so far, whatever the operands.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Any,
    Text,
    Nullish,
}

#[derive(Clone, Copy)]
struct Kinds<const N: usize = { MAX_REGISTERS as usize }> {
    registers: [Kind; N],
    acc: Kind,
}

impl<const N: usize> Kinds<N> {
    const UNKNOWN: Self = Self {
        registers: [Kind::Any; N],
        acc: Kind::Any,
    };

    /// Tracks one step, or rejects one that always misses (string
    /// concatenation, say) or whose meaning needs an operand's kind.
    fn accept(&mut self, step: &Step) -> bool {
        if let Some(left) = step.arithmetic()
            && (self.acc == Kind::Text || self.registers[left as usize] == Kind::Text)
        {
            return false;
        }
        match *step {
            Step::Get
            | Step::MethodTest
            | Step::Inherited
            | Step::Unary(_)
            | Step::ElementAt(_)
                if self.acc == Kind::Text =>
            {
                return false;
            }
            Step::Element(object) if self.registers[object as usize] == Kind::Text => return false,
            Step::LooseNullish { .. } if self.acc != Kind::Nullish => return false,
            Step::RequireObject if self.acc == Kind::Nullish => return false,
            Step::Load(i) | Step::ReadFrame(i) => self.acc = self.registers[i as usize],
            Step::Store(i) | Step::WriteFrame(i) => self.registers[i as usize] = self.acc,
            Step::Clear(i) => self.registers[i as usize] = Kind::Any,
            Step::EnterFrame { first, count } | Step::LeaveFrame { first, count } => {
                self.registers[first as usize..(first + count) as usize].fill(Kind::Any);
            }
            Step::Undefined | Step::Null => self.acc = Kind::Nullish,
            Step::Text => self.acc = Kind::Text,
            Step::Branch(..) | Step::Return | Step::OwnScope | Step::RequireObject => {}
            _ => self.acc = Kind::Any,
        }
        true
    }
}

/// Whether a property site has seen a receiver, but no own data property of
/// a shaped one. The region's guard would miss there on every activation.
/// A `Get` that never ran is in an unlikely arm, which may exit. `MethodTest`
/// must have seen its property: absence, its common case, leaves no record.
fn unsuitable_site(data: &[u8], record: usize, pc: u32, step: &Step) -> bool {
    let cell = |at: usize| word(data, record + pc as usize + 5 + at);
    match cell(24) {
        // 512..1024: the runtime proved that the chain lacks the name.
        Some(0) => {
            matches!(step, Step::MethodTest)
                || cell(20).is_some_and(|mode| (512..1024).contains(&mode))
        }
        // Accessors are negative. Inherited and primitive records have a
        // nonzero high half and a low half outside the wide shapes' range
        // (fs_shape_next_id).
        Some(shape) => {
            shape as i32 <= 0 || shape > 65535 && !(61440..=65530).contains(&(shape & 65535))
        }
        None => true,
    }
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        data.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// The record's instructions, without its header or auxiliary tables. The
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
    let code = data.get(start..end)?;
    if super::read_feedback::enabled()
        && let Some((instructions, _)) = super::read_feedback::split_directory(code)
    {
        return Some(instructions);
    }
    Some(code)
}

#[cfg(test)]
fn decode(data: &[u8], record: usize) -> Option<Plan> {
    read_plan(data, record, false, None)
}

/// A target is only a prediction. The caller will check the live function
/// against the installed scalar code for its namespace at every call.
pub(crate) fn candidate(data: &[u8], record: usize, target: Option<(u32, usize)>) -> Option<Plan> {
    let plan = read_plan(data, record, false, target)?;
    let unsuitable = |record, plan: &Plan| {
        plan.steps.iter().any(|&(pc, ref op)| {
            matches!(op, Step::Get | Step::MethodTest) && unsuitable_site(data, record, pc, op)
        })
    };
    if ADAPTIVE
        && (unsuitable(record, &plan)
            || plan
                .inline
                .as_ref()
                .zip(target)
                .is_some_and(|(callee, (_, record))| unsuitable(record, &callee.1)))
    {
        return None;
    }
    Some(plan)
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
    let mut kinds = Kinds::UNKNOWN;
    for index in 0..MAX_STEPS {
        let Some((mut step, length)) = instruction(code.get(at..)?, registers) else {
            if installed || inline.is_some() {
                return None;
            }
            return branches::decode(
                code, record, registers, parameters, &mut steps, index, at, kinds,
            );
        };
        if !kinds.accept(&step) {
            return None;
        }
        if let Step::Captured { hops, slot, .. } = step {
            // Two names cannot share a slot, but a stale cache may say so.
            let name = |pc: usize| word(code, pc + 1);
            let first = steps[..index].iter().position(|&(pc, ref earlier)| {
                matches!(earlier, Step::Captured { hops: h, slot: s, .. } if (*h, *s) == (hops, slot))
                    && name(pc as usize - HEADER) == name(at)
            });
            if let Some(first) = first {
                step = Step::Reuse(first as u16);
            }
        }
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
        // Reading a binding is worth removing a call, but not a plan alone.
        profitable |= installed && matches!(step, Step::Captured { .. });
        profitable |= step.guarded();
        let done = matches!(step, Step::Return);
        steps[index] = ((HEADER + at) as u32, step);
        if done {
            return profitable.then(|| Plan {
                inline,
                extension: None,
                registers: registers as u16,
                parameters: parameters as u16,
                steps: steps[..=index].to_vec(),
            });
        }
        at += length;
    }
    None
}

/// One non-branch instruction and its length.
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
    } else if is(Op::ReadSlot) {
        let hops = u16::from_le_bytes(code.get(5..7)?.try_into().ok()?);
        let slot = u16::from_le_bytes(code.get(7..9)?.try_into().ok()?);
        // This also excludes 0xFFFF, the function's own Scope.
        if hops > MAX_HOPS {
            return None;
        }
        (
            Step::Captured {
                hops,
                slot,
                named: false,
            },
            9,
        )
    } else if is(Op::ReadCached) || is(Op::LeafBinding) {
        // `(hops + 1) << 16 | slot`; 0 before the first read, negative for
        // a global, whose lookup also depends on the global object.
        let cache = word(code, 5)?;
        let hops = ((cache >> 16) as u16).checked_sub(1)?;
        if hops > MAX_HOPS {
            return None;
        }
        (
            Step::Captured {
                hops,
                slot: cache as u16,
                named: true,
            },
            9,
        )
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
    } else if is(Op::PrimeCallee) || is(Op::ProbeCallee) {
        // The probe may finish the following Call, whose pc stays an entry.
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
    else if ADAPTIVE {
        return adaptive(code, registers);
    } else {
        return None;
    })
}

fn adaptive(code: &[u8], registers: u32) -> Option<(Step, usize)> {
    let short = |at: usize| Some(u16::from_le_bytes(code.get(at..at + 2)?.try_into().ok()?));
    let register = || short(1).filter(|&register| u32::from(register) < registers);
    let range = || {
        let (first, count) = (short(1)?, short(3)?);
        (u32::from(first) + u32::from(count) <= registers).then_some((first, count))
    };
    let opcode = *code.first()?;
    let is = |op: Op| opcode == op.primary();
    let step = if is(Op::LessEqual) {
        (Step::LessEqual(register()?), 3)
    } else if is(Op::Greater) {
        (Step::Greater(register()?), 3)
    } else if is(Op::GreaterEqual) {
        (Step::GreaterEqual(register()?), 3)
    } else if is(Op::Equal) || is(Op::NotEqual) {
        let (register, negate) = (register()?, is(Op::NotEqual));
        (Step::StrictEqual { register, negate }, 3)
    } else if is(Op::LooseEqual) || is(Op::LooseNotEqual) {
        // `Kinds` accepts this only after a literal null or undefined.
        let (register, negate) = (register()?, is(Op::LooseNotEqual));
        (Step::LooseNullish { register, negate }, 3)
    } else if is(Op::Not) {
        (Step::Not, 1)
    } else if is(Op::TypeofLiteral) {
        let operand = *code.get(1)?;
        let (kind, negate) = (operand & 15, operand >> 4 != 0);
        (Step::TypeofIs { kind, negate }, 2)
    } else if is(Op::TestNamedFunction) {
        (Step::MethodTest, 5 + crate::lookups::SITE_BYTES)
    } else if is(Op::ApplyStringLiteral) {
        // Without the tag the instruction names a function.
        let length = word(code, 5)?;
        if length >> 31 == 0 {
            return None;
        }
        let length = length & 0x7fff_ffff;
        (Step::EqualText { length }, 9)
    } else if is(Op::String) {
        (Step::Text, 9)
    } else if is(Op::EnterFrame) {
        let (first, count) = range()?;
        (Step::EnterFrame { first, count }, 5)
    } else if is(Op::LeaveFrame) {
        let (first, count) = range()?;
        (Step::LeaveFrame { first, count }, 5)
    } else if is(Op::ReadFrame) {
        (Step::ReadFrame(register()?), 7)
    } else if is(Op::WriteFrame) {
        (Step::WriteFrame(register()?), 7)
    } else if is(Op::GetKey) {
        (Step::Element(register()?), 3)
    } else if is(Op::GetRegisterKey) {
        (Step::ElementAt(register()?), 3)
    } else if is(Op::LoadForGetKey) && code.get(3) == Some(&Op::GetKey.primary()) {
        (Step::Load(register()?), 3)
    } else {
        return None;
    };
    code.get(..step.1)?;
    Some(step)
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

    fn slot(name: u32, hops: u16, slot: u16) -> Vec<u8> {
        let mut code = vec![Op::ReadSlot.primary()];
        code.extend(name.to_le_bytes());
        code.extend(hops.to_le_bytes());
        code.extend(slot.to_le_bytes());
        code
    }

    fn cached(op: Op, name: u32, cache: u32) -> Vec<u8> {
        let mut code = vec![op.primary()];
        code.extend(name.to_le_bytes());
        code.extend(cache.to_le_bytes());
        code
    }

    fn placed(source: &str, kind: LazyKind) -> Vec<u8> {
        placed_with(source, kind, |_| None)
    }

    fn placed_with(
        source: &str,
        kind: LazyKind,
        outer: impl Fn(u32) -> Option<crate::environments::OuterBinding>,
    ) -> Vec<u8> {
        let body = deferred::emit(source, kind, false).unwrap();
        let mut header = [0; HEADER];
        header[12..16].copy_from_slice(&100u32.to_le_bytes());
        let unit =
            deferred::place(&body, RECORD as u32, &header, &[], |_| Ok(Some(200)), outer).unwrap();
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
    fn forward_only_branches_share_the_region_budget() {
        for source in [
            "p => p.x || p.y",
            "p => p?.x ?? p?.y",
            "(p, k) => p.x < k ? p.y + k : p.z - k",
            "p => (p.x || p.y) && p.z",
        ] {
            let data = placed(source, LazyKind::Arrow);
            let plan = decode(&data, RECORD).unwrap_or_else(|| panic!("{source}"));
            assert!(
                plan.steps
                    .iter()
                    .any(|(_, op)| matches!(op, Step::Branch(..)))
            );
            assert!(plan.steps.len() <= MAX_STEPS);
            for (pc, step) in &plan.steps {
                if matches!(step, Step::Branch(..)) {
                    let mut invalid = data.clone();
                    let offset = RECORD + *pc as usize + 1;
                    invalid[offset..offset + 4]
                        .copy_from_slice(&(RECORD as u32 + *pc).to_le_bytes());
                    assert!(decode(&invalid, RECORD).is_none());
                }
            }
        }
        let deep = placed(
            "p => p.a || p.b || p.c || p.d || p.e || p.f",
            LazyKind::Arrow,
        );
        assert!(decode(&deep, RECORD).is_none());
    }

    #[test]
    fn emitted_bodies_outside_the_subset_are_rejected() {
        for source in [
            "function f(a) { return a; }",
            "function f(a) { return a.x ? 1 : 2; }",
            "function f(a) { return a.x(); }",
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
    fn placed_captures_decode_with_their_exact_position() {
        use crate::environments::{Binding, OuterBinding};
        let outer = |_| {
            Some(OuterBinding::Slot {
                depth: 1,
                slot: 3,
                binding: Binding {
                    id: 0,
                    flags: 2,
                    tdz: true,
                },
                fixed: true,
            })
        };
        let data = placed_with(
            "function f(a) { return a.x + outer; }",
            LazyKind::Declaration,
            outer,
        );
        assert_eq!(
            shown(&data),
            "[(36, Load(0)), (39, Get), (76, Store(1)), \
             (79, Captured { hops: 1, slot: 3, named: false }), (88, Add(1)), (91, Return)]"
        );
        assert_eq!(data[RECORD + 79], Op::ReadSlot.primary());
    }

    #[test]
    fn cached_captures_need_a_nearby_resolved_binding() {
        let plan = |op, cache| {
            let mut code = cached(op, 200, cache);
            code.extend(reg(Op::Add, 0));
            code.push(Op::Return.primary());
            decode(&record(1, 1, &code), RECORD)
        };
        for op in [Op::ReadCached, Op::LeafBinding] {
            for (cache, hops, slot) in [
                (1 << 16, 0, 0),
                (3 << 16 | 7, 2, 7),
                (9 << 16 | 65535, 8, 65535),
            ] {
                assert_eq!(
                    format!("{:?}", plan(op, cache).unwrap().steps[0]),
                    format!("(36, Captured {{ hops: {hops}, slot: {slot}, named: true }})")
                );
            }
            // Not read yet, too deep, a global and a global's cache way.
            for cache in [0, 7, 10 << 16, u32::MAX, -2i32 as u32, -300i32 as u32] {
                assert!(plan(op, cache).is_none(), "{cache:#x}");
            }
        }
        for hops in [9, u16::MAX] {
            let mut code = slot(200, hops, 1);
            code.extend(reg(Op::Add, 0));
            code.push(Op::Return.primary());
            assert!(decode(&record(1, 1, &code), RECORD).is_none(), "{hops}");
        }
        for op in [Op::Read, Op::ReadVarSlot, Op::ReadGlobalData] {
            assert!(plan(op, 1 << 16).is_none(), "{op:?}");
        }
        let mut code = slot(200, 1, 1);
        code.pop();
        assert!(instruction(&code, 1).is_none());
    }

    #[test]
    fn repeated_captures_share_the_first_read_of_the_same_name() {
        let mut code = slot(200, 1, 3);
        code.extend(reg(Op::Add, 0));
        code.extend(slot(200, 1, 3));
        code.extend(cached(Op::ReadCached, 200, 2 << 16 | 3));
        code.extend(cached(Op::ReadCached, 204, 2 << 16 | 3));
        code.extend(slot(200, 1, 4));
        code.extend(slot(200, 0, 3));
        code.push(Op::Return.primary());
        assert_eq!(
            shown(&record(1, 1, &code)),
            "[(36, Captured { hops: 1, slot: 3, named: false }), (45, Add(0)), \
             (48, Reuse(0)), (57, Reuse(0)), \
             (66, Captured { hops: 1, slot: 3, named: true }), \
             (75, Captured { hops: 1, slot: 4, named: false }), \
             (84, Captured { hops: 0, slot: 3, named: false }), (93, Return)]"
        );
    }

    #[test]
    fn a_getter_only_qualifies_as_an_installed_callee() {
        let mut getter = slot(200, 1, 3);
        getter.push(Op::Return.primary());
        let mut data = record(1, 0, &getter);
        assert!(decode(&data, RECORD).is_none());
        set(&mut data, 12, 0);
        assert!(read_plan(&data, RECORD, true, None).is_some());

        // The call reads the callee binding, then stores it while probing.
        let at = data.len().next_multiple_of(4);
        let mut code = slot(300, 0, 2);
        code.extend(reg(Op::ProbeCallee, 0));
        code.extend([Op::Call.primary(), 0, 0, 255, 255, 1, 0, 0, 0, 0, 0, 0]);
        code.push(Op::Return.primary());
        let mut caller = record(1, 0, &code);
        let shift = (at - RECORD) as u32;
        let end = word(&caller, RECORD + 24).unwrap() + shift;
        set(&mut caller, 24, end);
        data.resize(at, 0);
        data.extend(&caller[RECORD..]);
        let plan = candidate(&data, at, Some((7, RECORD))).unwrap();
        assert_eq!(
            format!("{:?}", plan.steps),
            "[(36, Captured { hops: 0, slot: 2, named: false }), (45, Store(0)), \
             (48, Call { callee: 0, first: 1, count: 0 }), (60, Return)]"
        );
        let (id, inner) = *plan.inline.unwrap();
        assert_eq!((id, inner.steps.len()), (7, 2));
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

    #[cfg(not(feature = "adaptive-codegen"))]
    #[test]
    fn predicates_and_block_locals_need_the_feature() {
        for source in [
            "function f(a) { const x = a.x; return x; }",
            "function f(a) { return a.x === a.y; }",
            "function f(a) { return a.x <= a.y; }",
        ] {
            let data = placed(source, LazyKind::Declaration);
            assert!(decode(&data, RECORD).is_none(), "{source}");
        }
    }

    #[cfg(feature = "adaptive-codegen")]
    #[test]
    fn ordinary_predicates_decode() {
        for (source, expected) in [
            ("p => p.x === p.y", "StrictEqual"),
            ("p => p.x !== p.y && p.z", "negate: true"),
            (
                "p => p.kind === 'text' && p.size > 0",
                "EqualText { length: 4 }",
            ),
            ("p => p.x == null ? p.y : p.x", "LooseNullish"),
            ("p => typeof p.x === 'string' && p.y", "TypeofIs { kind: 4"),
            ("p => typeof p.then === 'function' && p.ok", "MethodTest"),
            ("p => !p.x && !!p.y", "Not"),
            ("(p, q) => p.x >= q.x && p.y <= q.y", "GreaterEqual"),
            ("p => p.x ? 'yes' : p.y", "Text"),
            ("(p, i) => p[i] + p[0]", "Element"),
            ("(p, i) => p.list[i] + p.x", "ElementAt"),
            (
                "p => { const x = p.x, y = p.y; return x * y; }",
                "ReadFrame",
            ),
            (
                "p => { let n = p.x; if (n > 3) n = p.y; return n; }",
                "WriteFrame",
            ),
            (
                "p => { if (p.x === 1) return 'one'; if (p.y === 2) return 'two'; return null; }",
                "Text",
            ),
            ("(p, n = 1) => p.x + p.y * n", "Branch(Defined"),
        ] {
            let data = placed(source, LazyKind::Arrow);
            let plan = decode(&data, RECORD).unwrap_or_else(|| panic!("{source}"));
            let steps = format!("{:?}", plan.steps);
            assert!(steps.contains(expected), "{source}: {steps}");
            assert!(guards(&plan.steps) >= 2, "{source}: {steps}");
        }
    }

    #[cfg(feature = "adaptive-codegen")]
    #[test]
    fn steps_that_always_miss_are_rejected() {
        for source in [
            "p => 'a' + p.x + p.y",
            "p => p.x + p.y + 'a'",
            "p => { const s = 'a'; return s + p.x * p.y; }",
            "p => 'abc'.length + p.x",
            "p => p.x + p.y == 1",
            // One operation, although both arms contain it.
            "(p, n = 1) => p + n",
        ] {
            let data = placed(source, LazyKind::Arrow);
            assert!(decode(&data, RECORD).is_none(), "{source}");
        }
        // Naming a function uses the opcode without the comparison's tag.
        let mut code = vec![Op::ApplyStringLiteral.primary()];
        code.extend(200u32.to_le_bytes());
        code.extend(3u32.to_le_bytes());
        assert!(instruction(&code, 1).is_none());
        code[8] = 128;
        assert!(instruction(&code, 1).is_some());
        assert!(instruction(&code[..8], 1).is_none());
        // A block-local range outside the window.
        let mut code = reg(Op::EnterFrame, 1);
        code.extend([2, 0]);
        assert!(instruction(&code, 2).is_none());
        assert!(instruction(&code, 3).is_some());
    }

    #[cfg(feature = "adaptive-codegen")]
    #[test]
    fn site_feedback_selects_own_data_reads() {
        let mut data = placed("p => p.x + p.y", LazyKind::Arrow);
        let pc = decode(&data, RECORD)
            .unwrap()
            .steps
            .iter()
            .find(|(_, op)| matches!(op, Step::Get))
            .unwrap()
            .0 as usize;
        for (mode, shape, suitable) in [
            (0, 0, true),    // never ran
            (512, 0, false), // absent
            (0, 1, true),    // narrow shapes
            (0, 61439, true),
            (0, 65536 + 61440, true),    // wide shapes
            (0, -5i32 as u32, false),    // accessor
            (0, 7 << 16 | 12, false),    // inherited
            (0, 7 << 16 | 65532, false), // dictionary
            (0, 0x1fffb, false),         // Array and String holders
            (0, 0x1fffd, false),
            (0, 0x1fffe, false),
        ] {
            set(&mut data, pc + 5 + 20, mode);
            set(&mut data, pc + 5 + 24, shape);
            assert_eq!(
                candidate(&data, RECORD, None).is_some(),
                suitable,
                "{mode} {shape:#x}"
            );
        }
        let mut data = placed("p => typeof p.then === 'function' && p.x", LazyKind::Arrow);
        let plan = decode(&data, RECORD).unwrap();
        let test = plan
            .steps
            .iter()
            .find(|(_, op)| matches!(op, Step::MethodTest));
        let pc = test.unwrap().0 as usize;
        assert!(candidate(&data, RECORD, None).is_none());
        set(&mut data, pc + 5 + 24, 9);
        assert!(candidate(&data, RECORD, None).is_some());
    }
}
