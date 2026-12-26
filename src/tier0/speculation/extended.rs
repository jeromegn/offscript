//! Wider plans (`OFFSCRIPT_SPEC_EXTEND=1`): several inlined callees, two calls
//! deep and with branches of their own, inherited reads, `length`, integer
//! operations and exits in place of arms that have not run.
//!
//! Every step is still free of effects, so any miss can resume before the
//! instruction that missed. A miss inside a callee resumes at the outermost
//! call, which the interpreter then makes in full.
//!
//! A call site's cell names the callee. That is only a prediction: the emitted
//! guard compares the live function's own source id or installed code. The
//! callee therefore need not be compiled, only materialized as bytecode.
//!
//! `scoped` extends this to functions with their own Scope, whose regions
//! start the ordinary body on a miss instead of resuming.
use super::branches::branch;
use super::{
    Bit, HEADER, Kind, MAX_PARAMETERS, MAX_REGISTERS, Op, Plan, RESUMABLE, Step, Unary, guards,
    instruction, instructions, unsuitable_site, word,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

mod scoped;

// Only the extended decoder needs space for virtual bindings.
type Kinds = super::Kinds<{ super::MAX_WINDOW }>;

/// Steps of a whole region, and of one callee with its own callees.
const MAX_STEPS: usize = 96;
const MAX_CALLEE_STEPS: usize = 32;
const MAX_FORKS: u8 = 6;
const MAX_CALLEE_FORKS: u8 = 3;
/// Calls between the region's function and its innermost callee.
const MAX_DEPTH: usize = 2;
/// Exits times registers: each exit builds the whole register window.
const MAX_SNAPSHOTS: usize = 160;
/// Instructions examined after a cold exit.
const MAX_REACH: usize = 256;
/// The header flag of an arrow function.
const ARROW: u32 = 4;
/// Opcode and name before a property site's cell.
const CELL: usize = 5;

/// Why a function has no extended plan, for the statistics.
#[derive(Debug, PartialEq)]
pub(crate) enum Reason {
    Text(&'static str),
    /// An instruction outside the subset, by its primary byte.
    Op(u8),
    Callee(Box<Reason>),
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Op(byte) => {
                let at = Op::WIRE.iter().position(|&wire| wire == u16::from(*byte));
                write!(f, "op-{}", at.map_or("Escaped", |at| Op::NAMES[at]))
            }
            Self::Callee(inner) => write!(f, "callee/{inner}"),
        }
    }
}

fn no<T>(why: &'static str) -> Result<T, Reason> {
    Err(Reason::Text(why))
}

/// Length of each instruction that may run after a cold exit, by primary byte,
/// or 0. The resumed activation has its registers, accumulator, scope and
/// receiver, but not its Function or original arguments. Only instructions
/// that use neither are here, and none that opens a scope or a handler,
/// creates a closure or suspends.
static LENGTHS: [u8; 256] = {
    const GROUPS: &[(u8, &[Op])] = &[
        (
            1,
            &[
                Op::Return,
                Op::Undefined,
                Op::Null,
                Op::True,
                Op::False,
                Op::This,
                Op::Throw,
                Op::Neg,
                Op::Plus,
                Op::Not,
                Op::BitNot,
                Op::Typeof,
                Op::Increment,
                Op::Decrement,
                Op::Numeric,
                Op::Int32,
                Op::Uint32,
                Op::ToString,
                Op::EmptyStringAdd,
            ],
        ),
        (2, &[Op::TypeofLiteral]),
        (
            3,
            &[
                Op::Load,
                Op::Store,
                Op::Clear,
                Op::Add,
                Op::Sub,
                Op::Mul,
                Op::Div,
                Op::Rem,
                Op::Equal,
                Op::NotEqual,
                Op::LooseEqual,
                Op::LooseNotEqual,
                Op::Less,
                Op::LessEqual,
                Op::Greater,
                Op::GreaterEqual,
                Op::BitAnd,
                Op::BitOr,
                Op::BitXor,
                Op::Shl,
                Op::Shr,
                Op::Ushr,
                Op::GetKey,
                Op::GetRegisterKey,
                Op::In,
                Op::Instanceof,
                Op::IncrementLocal,
                Op::DecrementLocal,
                Op::PrimeCallee,
                Op::ProbeCallee,
                Op::ProbeLocal,
                Op::LoadForGet,
                Op::LoadForGetKey,
                Op::LoadForLess,
            ],
        ),
        (
            5,
            &[
                Op::Read,
                Op::Object,
                Op::Array,
                Op::PutKey,
                Op::TypeofName,
                Op::EnterFrame,
                Op::LeaveFrame,
                Op::Jump,
                Op::JumpFalse,
                Op::JumpTrue,
                Op::JumpNullish,
                Op::JumpNotNullish,
                Op::JumpDefined,
            ],
        ),
        (
            7,
            &[
                Op::DefineNamed,
                Op::Element,
                Op::ReadFrame,
                Op::WriteFrame,
                Op::WriteConstFrame,
            ],
        ),
        (
            9,
            &[
                Op::Number,
                Op::String,
                Op::ApplyStringLiteral,
                Op::ReadCached,
                Op::WriteCached,
                Op::ReadSlot,
                Op::WriteSlot,
                Op::ReadGlobalData,
                Op::LeafBinding,
            ],
        ),
        (
            12,
            &[
                Op::Call,
                Op::TailCall,
                Op::Construct,
                Op::FeedbackCall,
                Op::FeedbackTailCall,
                Op::FeedbackConstruct,
            ],
        ),
        (31, &[Op::BuildLiteral]),
        (37, &[Op::Get, Op::TestNamedFunction]),
        (39, &[Op::PutNamedSite]),
    ];
    let mut lengths = [0; 256];
    let mut group = 0;
    while group < GROUPS.len() {
        let (length, ops) = GROUPS[group];
        let mut at = 0;
        while at < ops.len() {
            lengths[ops[at].primary() as usize] = length;
            at += 1;
        }
        group += 1;
    }
    lengths
};

/// The bytecode and feedback of one batch's program.
pub(crate) struct Context<'a> {
    data: &'a [u8],
    directory: usize,
    base: u32,
    calls: &'a crate::call_feedback::Snapshot,
    /// Functions of this program that the call snapshot has validated.
    known: BTreeSet<u32>,
    /// Whether functions with their own Scope qualify.
    scoped: bool,
}

impl<'a> Context<'a> {
    pub fn new(
        data: &'a [u8],
        directory: usize,
        base: u32,
        calls: &'a crate::call_feedback::Snapshot,
    ) -> Self {
        // Targets with the high bit are native code.
        let targets = calls.values().flatten().map(|site| site.target);
        let known = targets
            .filter(|&target| target < 0x8000_0000)
            .chain(calls.keys().copied())
            .collect();
        Self {
            data,
            directory,
            base,
            calls,
            known,
            scoped: super::scoped_regions(),
        }
    }

    /// Plans the function `id`, relative to the program.
    pub fn plan(&self, id: u32) -> Result<Plan, Reason> {
        let plan = self.function(id, None, Kinds::UNKNOWN, MAX_STEPS, &mut Vec::new())?;
        let inlined = plan.extension.as_ref().is_some_and(|e| !e.is_empty());
        // A region without the function's Scope also saves allocating it,
        // which the ordinary body must do if a cold arm creates a closure.
        let cold = |(_, op): &(u32, Step)| matches!(op, Step::Exit { .. });
        let guards = guards(&plan.steps);
        let unscoped = plan.restarts() && (guards >= 1 || plan.steps.iter().any(cold));
        if guards < 2 && !inlined && !unscoped {
            return no("unprofitable");
        }
        // A miss that restarts builds no registers: its exit is one branch.
        if plan.restarts() {
            return Ok(plan);
        }
        let exits = plan
            .steps
            .iter()
            .filter(|(_, op)| op.exits() || matches!(op, Step::Exit { .. }))
            .count();
        if exits * usize::from(plan.registers) > MAX_SNAPSHOTS {
            return no("snapshots");
        }
        Ok(plan)
    }

    fn record(&self, id: u32) -> Option<usize> {
        let index = self.base.checked_add(id)? as usize;
        let at = self.directory.checked_add(index.checked_mul(4)?)?;
        Some(word(self.data, at)? as usize)
    }

    /// `receiver` is None for the region's own function, and otherwise says
    /// whether the call passes one. `stack` has the ids being decoded.
    fn function(
        &self,
        id: u32,
        receiver: Option<bool>,
        kinds: Kinds,
        budget: usize,
        stack: &mut Vec<u32>,
    ) -> Result<Plan, Reason> {
        let Some(record) = self.record(id).filter(|r| *r != 0 && r.is_multiple_of(4)) else {
            return no("no-record");
        };
        let field = |at: usize| {
            record
                .checked_add(at)
                .and_then(|at| word(self.data, at))
                .ok_or(Reason::Text("no-record"))
        };
        let (registers, parameters) = (field(0)?, field(4)?);
        let (threshold, flags) = (field(12)?, field(20)?);
        // The region's function is about to be installed. A callee may be in
        // any state: the guard does not depend on its installation.
        if receiver.is_none() && (threshold == 0 || threshold == u32::MAX) {
            return no("threshold");
        }
        let own_scope = flags & !RESUMABLE != 0 || field(28)? != 0;
        if own_scope && !(self.scoped && scoped::supported(flags)) {
            return no("flags");
        }
        if !(1..=MAX_REGISTERS).contains(&registers)
            || !own_scope && parameters > MAX_PARAMETERS.min(registers)
        {
            return no("registers");
        }
        let mut path = Path {
            kinds,
            arm: false,
            fresh: false,
            reads: Vec::new(),
        };
        let (mut window, mut formals) = (registers as u16, parameters as u16);
        let (mut scope, mut steps) = (None, Vec::new());
        if own_scope {
            let entry = scoped::enter(self.data, record, registers, parameters, flags)?;
            (window, formals) = (entry.registers, entry.parameters);
            (scope, steps) = (Some(entry.scope), entry.prologue);
            // Extra arguments have no register, whatever their kinds.
            path.kinds.registers[usize::from(formals)..].fill(Kind::Any);
            if !steps.iter().all(|(_, step)| path.kinds.accept(step)) {
                return no("operand");
            }
        }
        let code = instructions(self.data, record).ok_or(Reason::Text("no-record"))?;
        stack.push(id);
        let mut decoder = Decoder {
            context: self,
            code,
            start: record + HEADER,
            record,
            id,
            registers,
            receiver: match receiver {
                None => Receiver::Own,
                Some(true) if flags & ARROW == 0 => Receiver::Passed,
                Some(_) => Receiver::Unavailable,
            },
            scope,
            budget: budget
                .checked_sub(steps.len())
                .ok_or(Reason::Text("steps"))?,
            steps,
            callees: Vec::new(),
            forks: if receiver.is_none() {
                MAX_FORKS
            } else {
                MAX_CALLEE_FORKS
            },
            returns: false,
            stack,
        };
        let result = decoder.path(0, path);
        let (steps, callees, returns) = (decoder.steps, decoder.callees, decoder.returns);
        stack.pop();
        result?;
        if !returns {
            return no("no-return");
        }
        Ok(Plan {
            registers: window,
            parameters: formals,
            inline: None,
            steps,
            extension: Some(callees),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Receiver {
    /// The region's own, which its native body has.
    Own,
    /// A register of the caller.
    Passed,
    /// An arrow's, or none was passed.
    Unavailable,
}

/// What is known where one path has arrived.
#[derive(Clone)]
struct Path {
    kinds: Kinds,
    /// Whether a branch has been passed: only then may the path be cold.
    arm: bool,
    /// Whether the next instruction is an arm's first.
    fresh: bool,
    /// Bindings already read: name, hops, slot and the step's index.
    reads: Vec<(u32, u16, u16, u16)>,
}

/// What an activation resumed at some instruction may do.
struct Reach {
    returns: bool,
    this: bool,
}

struct Decoder<'a, 'b> {
    context: &'a Context<'a>,
    code: &'a [u8],
    start: usize,
    record: usize,
    id: u32,
    registers: u32,
    receiver: Receiver,
    /// The function's own, if it has one.
    scope: Option<scoped::OwnScope>,
    steps: Vec<(u32, Step)>,
    callees: Vec<(u32, Plan)>,
    budget: usize,
    forks: u8,
    returns: bool,
    stack: &'b mut Vec<u32>,
}

impl Decoder<'_, '_> {
    fn is(&self, at: usize, op: Op) -> bool {
        self.code.get(at) == Some(&op.primary())
    }

    /// A jump's destination, in either direction.
    fn destination(&self, at: usize) -> Option<usize> {
        let offset = (word(self.code, at + 1)? as usize).checked_sub(self.start)?;
        (offset < self.code.len()).then_some(offset)
    }

    fn forward(&self, at: usize) -> Result<usize, Reason> {
        self.destination(at)
            .filter(|&target| target >= at + 5)
            .ok_or(Reason::Text("loop"))
    }

    fn path(&mut self, mut at: usize, mut path: Path) -> Result<(), Reason> {
        loop {
            self.budget = self.budget.checked_sub(1).ok_or(Reason::Text("steps"))?;
            let byte = *self.code.get(at).ok_or(Reason::Text("end"))?;
            // The accumulator is a literal null or undefined on this path,
            // as in the null arm of an optional chain.
            let nullish = path.kinds.acc == Kind::Nullish;
            if byte == Op::Jump.primary() || nullish && byte == Op::JumpNullish.primary() {
                at = self.forward(at)?;
                continue;
            }
            if nullish && byte == Op::JumpNotNullish.primary() {
                self.forward(at)?;
                at += 5;
                continue;
            }
            // An arm that always throws is exceptional, even if it has run.
            if std::mem::take(&mut path.fresh)
                && self.reach(at).is_some_and(|reach| !reach.returns)
                && self.exit(at)
            {
                return Ok(());
            }
            let index = self.steps.len();
            let pc = (HEADER + at) as u32;
            if let Some(test) = branch(byte) {
                self.forks = self.forks.checked_sub(1).ok_or(Reason::Text("forks"))?;
                path.arm = true;
                path.fresh = true;
                // The jump arm follows immediately, as in `branches`.
                self.steps.push((pc, Step::Return));
                self.path(self.forward(at)?, path.clone())?;
                self.steps[index] = (pc, Step::Branch(test, self.steps.len() as u16));
                at += 5;
                continue;
            }
            let (mut step, length) = match self.step(at, &path) {
                Ok(decoded) => decoded,
                Err(reason) => {
                    let creates = self.scope.is_some() && scoped::creates(byte);
                    if path.arm && (creates || self.unseen(at)) {
                        if self.exit(at) {
                            return Ok(());
                        }
                        // No resumption here, but a guard that misses is one.
                        if self.is(at, Op::Get) {
                            (Step::Get, CELL + crate::lookups::SITE_BYTES)
                        } else {
                            return Err(reason);
                        }
                    } else {
                        return Err(reason);
                    }
                }
            };
            if !path.kinds.accept(&step) {
                return no("operand");
            }
            if let Step::Captured { hops, slot, .. } = step {
                // Two names cannot share a slot, but a stale cache may say so.
                let name = word(self.code, at + 1).ok_or(Reason::Text("end"))?;
                let earlier = path
                    .reads
                    .iter()
                    .find(|&&(n, h, s, _)| (n, h, s) == (name, hops, slot));
                if let Some(&(.., first)) = earlier {
                    step = Step::Reuse(first);
                } else {
                    path.reads.push((name, hops, slot, index as u16));
                }
            }
            self.steps.push((pc, step));
            if matches!(step, Step::Return) {
                self.returns = true;
                return Ok(());
            }
            at += length;
        }
    }

    fn step(&mut self, at: usize, path: &Path) -> Result<(Step, usize), Reason> {
        let byte = self.code[at];
        if let Some(scope) = &self.scope
            && let Some(decoded) = scope.instruction(self.code, at)?
        {
            return Ok(decoded);
        }
        if self.context.scoped && self.is(at, Op::RequireObject) {
            return Ok((Step::RequireObject, 1));
        }
        if self.is(at, Op::Get) {
            return Ok((self.get(at)?, CELL + crate::lookups::SITE_BYTES));
        }
        for (op, unary) in [
            (Op::Neg, Unary::Negate),
            (Op::Plus, Unary::Same),
            (Op::Numeric, Unary::Same),
            (Op::Increment, Unary::Increment),
            (Op::Decrement, Unary::Decrement),
            (Op::Int32, Unary::Int32),
            (Op::Uint32, Unary::Uint32),
        ] {
            if byte == op.primary() {
                return Ok((Step::Unary(unary), 1));
            }
        }
        for (code, op) in [
            (Op::BitAnd, Bit::And),
            (Op::BitOr, Bit::Or),
            (Op::BitXor, Bit::Xor),
            (Op::Shl, Bit::Shl),
            (Op::Shr, Bit::Shr),
            (Op::Ushr, Bit::Ushr),
        ] {
            if byte == code.primary() {
                let register = self.short(at + 1)?;
                if u32::from(register) >= self.registers {
                    return no("registers");
                }
                return Ok((Step::Bits { op, register }, 3));
            }
        }
        let (step, length) =
            instruction(&self.code[at..], self.registers).ok_or(Reason::Op(byte))?;
        let step = match step {
            Step::Call {
                callee,
                first,
                count,
            } => self.call(at, callee, first, count, path)?,
            Step::MethodTest
                if unsuitable_site(self.context.data, self.record, (HEADER + at) as u32, &step) =>
            {
                return no("absent-method");
            }
            Step::This if self.receiver == Receiver::Unavailable => return no("receiver"),
            step => step,
        };
        Ok((step, length))
    }

    fn short(&self, at: usize) -> Result<u16, Reason> {
        match self.code.get(at..at + 2) {
            Some(&[low, high]) => Ok(u16::from_le_bytes([low, high])),
            _ => no("end"),
        }
    }

    /// Chooses the guard that the site's own record satisfies.
    fn get(&self, at: usize) -> Result<Step, Reason> {
        let cell = |offset| word(self.code, at + CELL + offset).ok_or(Reason::Text("end"));
        let (tag, mode) = (cell(24)?, cell(20)?);
        let low = tag & 0xffff;
        let absent = tag == 0 && (512..1024).contains(&mode);
        if tag as i32 >= 0 && !absent {
            if (1..=65530).contains(&tag) || (61440..=65530).contains(&low) {
                return Ok(Step::Get);
            }
            if tag > 0xffff && (1..61440).contains(&low) {
                return Ok(Step::Inherited);
            }
            if self.named_length(at) {
                return Ok(Step::Length);
            }
        }
        no(match tag as i32 {
            0 if absent => "absent-get",
            0 => "unseen-get",
            ..0 => "accessor-get",
            _ => "primitive-get",
        })
    }

    /// Whether the site's name starts with `length`. Its end is not known
    /// here, so the emitted code compares the name's address.
    fn named_length(&self, at: usize) -> bool {
        const LENGTH: &[u8] = b"l\0e\0n\0g\0t\0h\0";
        word(self.code, at + 1)
            .map(|name| name as usize)
            .and_then(|name| self.context.data.get(name..name.checked_add(LENGTH.len())?))
            == Some(LENGTH)
    }

    fn call(
        &mut self,
        at: usize,
        callee: u16,
        first: u16,
        count: u16,
        path: &Path,
    ) -> Result<Step, Reason> {
        if self.stack.len() > MAX_DEPTH {
            return no("depth");
        }
        let cell = word(self.code, at + 8).ok_or(Reason::Text("end"))?;
        let id = match cell {
            0 => return no("unseen-call"),
            0x8000_0000.. if crate::call_feedback::native_code(cell).is_some() => {
                return no("native-call");
            }
            0x8000_0000.. => return no("polymorphic-call"),
            _ => (cell as usize)
                .checked_add(16)
                .and_then(|at| word(self.context.data, at))
                .and_then(|id| id.checked_sub(self.context.base)),
        };
        // The word after an eager function's descriptor is not an id, so
        // only believe one that the call snapshot has validated.
        let known = |id: &u32| match self.context.calls.get(&self.id) {
            Some(sites) => sites.iter().any(|site| {
                site.target == *id
                    && !site.construct
                    && site.offset & crate::call_feedback::PAIR_KEYS == 0
            }),
            None => self.context.known.contains(id),
        };
        let Some(id) = id.filter(known) else {
            return no("unknown-callee");
        };
        if self.stack.contains(&id) {
            return no("recursion");
        }
        let receiver = self.short(at + 3)?;
        // An argument's kind holds in the callee: concatenating a literal
        // there would always miss.
        let mut kinds = Kinds::UNKNOWN;
        for i in 0..usize::from(count) {
            kinds.registers[i] = path.kinds.registers[usize::from(first) + i];
        }
        let limit = self.budget.min(MAX_CALLEE_STEPS);
        let plan = self
            .context
            .function(id, Some(receiver != u16::MAX), kinds, limit, self.stack)
            .map_err(|reason| Reason::Callee(Box::new(reason)))?;
        self.budget = self
            .budget
            .checked_sub(plan.size())
            .ok_or(Reason::Text("steps"))?;
        let target = self.callees.len() as u16;
        // Each call has a plan of its own: `kinds` may differ.
        self.callees.push((self.context.base + id, plan));
        Ok(Step::Inline {
            callee,
            receiver,
            first,
            count,
            target,
        })
    }

    /// Whether the instruction at `at` has probably never completed.
    fn unseen(&self, at: usize) -> bool {
        let zero = |offset| word(self.code, at + offset) == Some(0);
        let any = |ops: &[Op]| ops.iter().any(|&op| self.is(at, op));
        any(&[Op::Throw])
            || any(&[
                Op::Call,
                Op::TailCall,
                Op::Construct,
                Op::FeedbackCall,
                Op::FeedbackTailCall,
                Op::FeedbackConstruct,
            ]) && zero(8)
            || any(&[Op::ReadCached, Op::LeafBinding]) && zero(5)
            || self.scope.is_some() && any(&[Op::WriteCached]) && zero(5)
            || any(&[Op::Get]) && zero(CELL + 24) && zero(CELL + 20)
    }

    /// Ends the path at `at` with an exit, if the interpreter can continue
    /// from there. A callee's exit only makes the outermost call again, and
    /// that of a function with its own Scope starts its ordinary body.
    fn exit(&mut self, at: usize) -> bool {
        let this = if self.receiver != Receiver::Own || self.scope.is_some() {
            false
        } else if let Some(reach) = self.reach(at) {
            reach.this
        } else {
            return false;
        };
        self.steps.push(((HEADER + at) as u32, Step::Exit { this }));
        true
    }

    /// Every instruction that can run after resuming at `at`, or None if one
    /// of them needs more than a resumed activation has. With its own Scope
    /// the function never resumes, and this only finds arms that throw.
    fn reach(&self, at: usize) -> Option<Reach> {
        let mut reach = Reach {
            returns: false,
            this: false,
        };
        let mut seen = BTreeSet::new();
        let mut work = vec![at];
        while let Some(mut at) = work.pop() {
            while seen.insert(at) {
                if seen.len() > MAX_REACH {
                    return None;
                }
                let byte = *self.code.get(at)?;
                let mut length = usize::from(LENGTHS[usize::from(byte)]);
                if length == 0 && self.scope.is_some() {
                    length = scoped::length(byte);
                }
                if length == 0 || at + length > self.code.len() {
                    return None;
                }
                if self.is(at, Op::Return) {
                    reach.returns = true;
                    break;
                }
                if self.is(at, Op::Throw) {
                    break;
                }
                if self.is(at, Op::Jump) {
                    at = self.destination(at)?;
                    continue;
                }
                if branch(byte).is_some() {
                    work.push(self.destination(at)?);
                }
                // The function's own Scope, which these bodies do not have.
                let own = |op| self.is(at, op) && self.code[at + 5..at + 7] == [0xff; 2];
                // Without its tag the second instruction names a function.
                let naming =
                    self.is(at, Op::ApplyStringLiteral) && word(self.code, at + 5)? >> 31 == 0;
                if self.scope.is_none() && (own(Op::ReadSlot) || own(Op::WriteSlot) || naming) {
                    return None;
                }
                reach.this |= self.is(at, Op::This);
                at += length;
            }
        }
        Some(reach)
    }
}

/// What became of a batch, printed under `OFFSCRIPT_SPEC_STATS`. It exists on
/// the compiler's side only: no emitted code counts anything.
pub(crate) struct Census {
    enabled: bool,
    plans: usize,
    callees: usize,
    uninstalled: usize,
    /// Functions whose own Scope a region or an inlined call leaves out.
    unscoped: usize,
    exits: usize,
    reasons: BTreeMap<String, usize>,
}

impl Census {
    pub fn new(extend: bool) -> Self {
        Self {
            enabled: extend && std::env::var_os("OFFSCRIPT_SPEC_STATS").is_some(),
            plans: 0,
            callees: 0,
            uninstalled: 0,
            unscoped: 0,
            exits: 0,
            reasons: BTreeMap::new(),
        }
    }

    pub fn accept(&mut self, plan: &Plan, base: u32, installed: &BTreeSet<u32>) {
        if self.enabled {
            self.plans += 1;
            self.count(plan, base, installed);
        }
    }

    fn count(&mut self, plan: &Plan, base: u32, installed: &BTreeSet<u32>) {
        self.unscoped += usize::from(plan.restarts());
        let exits = plan.steps.iter();
        self.exits += exits
            .filter(|(_, op)| matches!(op, Step::Exit { .. }))
            .count();
        for (id, callee) in plan.extension.iter().flatten() {
            self.callees += 1;
            self.uninstalled += usize::from(!installed.contains(&(id - base)));
            self.count(callee, base, installed);
        }
    }

    pub fn reject(&mut self, reason: &Reason) {
        if self.enabled {
            *self.reasons.entry(reason.to_string()).or_default() += 1;
        }
    }

    pub fn print(&self, base: u32) {
        if self.plans == 0 && self.reasons.is_empty() {
            return;
        }
        let mut reasons: Vec<_> = self.reasons.iter().collect();
        reasons.sort_by_key(|&(_, count)| std::cmp::Reverse(*count));
        let mut line = format!(
            "offscript-spec-extend: base {base} plans {} callees {} uninstalled {} unscoped {} exits {} rejected {}",
            self.plans,
            self.callees,
            self.uninstalled,
            self.unscoped,
            self.exits,
            self.reasons.values().sum::<usize>()
        );
        for (reason, count) in reasons {
            line += &format!(" {reason}={count}");
        }
        eprintln!("{line}");
    }
}

#[cfg(test)]
mod tests;
