//! Functions with a Scope of their own (`scoped_regions`), as registers.
//!
//! No step creates a closure, a block's Scope or an `arguments` object, so
//! nothing can observe the function's Scope while its region runs. Its
//! bindings become registers after those of the record, and a prologue of
//! `Load`, `Store` and `EnterFrame` steps gives them their entry values.
//!
//! The region of such a function never resumes in the interpreter, which
//! would need the Scope. No step has an effect, so a miss starts the ordinary
//! compiled body from its top (`Step::OwnScope`). That body needs nothing from
//! the region. A miss inside such a callee repeats the outermost call, like
//! any other.
//!
//! Positions here are only those above the function's Scope: a path ends or
//! is rejected before it opens a block's Scope.
use super::super::{HEADER, MAX_HOPS, MAX_PARAMETERS, MAX_WINDOW, Op, Step, word};
use super::{Reason, no};

/// Header flags: the function has its own Scope.
const OWN: u32 = 1;
const ARGUMENTS: u32 = 2;
const RELEASE_ARGUMENTS: u32 = 8;
/// Parameters with defaults, patterns or a rest element start in the TDZ.
const NON_SIMPLE: u32 = 1 << 6;
/// Flags that a function with its own Scope may have besides `RESUMABLE`: it
/// observes `arguments` (2), clears that binding (8) or others (16) on return,
/// or opens the Scopes of blocks (32). Constructors, suspension and lexical
/// receivers stay outside.
const ALLOWED: u32 = OWN | ARGUMENTS | RELEASE_ARGUMENTS | 16 | 32 | NON_SIMPLE;

/// `scope_keys` flags. The position of a parameter is above bit 9.
const CONSTANT: u32 = 1;
const LEXICAL: u32 = 3;
const PARAMETER: u32 = 8;
const KIND: u32 = 31;

pub(super) struct OwnScope {
    /// The register of slot 0.
    first: u16,
    /// Each binding's name and flags.
    slots: Vec<(u32, u32)>,
    /// Copies of the original arguments, for `Argument`.
    arguments: Option<u16>,
}

pub(super) struct Entry {
    pub scope: OwnScope,
    pub registers: u16,
    pub parameters: u16,
    pub prologue: Vec<(u32, Step)>,
}

/// Whether the flags beyond `RESUMABLE` are ones `enter` can model.
pub(super) fn supported(flags: u32) -> bool {
    flags & OWN != 0 && flags & !(super::RESUMABLE | ALLOWED) == 0
}

/// Lays out the window: the record's registers, the Scope's slots and, if
/// the body initializes its parameters itself, the arguments.
pub(super) fn enter(
    data: &[u8],
    record: usize,
    registers: u32,
    parameters: u32,
    flags: u32,
) -> Result<Entry, Reason> {
    // The runtime installs the arguments object over an explicit `var
    // arguments` slot. RELEASE_ARGUMENTS guarantees no such key exists.
    // Leave captured arguments objects to the ordinary body too.
    if flags & (ARGUMENTS | RELEASE_ARGUMENTS) == ARGUMENTS {
        return no("arguments");
    }
    let field = |at| word(data, record + at).ok_or(Reason::Text("no-record"));
    let (keys, count) = (field(24)? as usize, field(28)? as usize);
    let non_simple = flags & NON_SIMPLE != 0;
    let parameters = if non_simple {
        MAX_PARAMETERS
    } else {
        parameters
    };
    let first = registers.max(parameters) as usize;
    let copies = if non_simple { parameters as usize } else { 0 };
    let window = first.saturating_add(count).saturating_add(copies);
    if parameters > MAX_PARAMETERS || window > MAX_WINDOW {
        return no("registers");
    }
    let mut slots = Vec::with_capacity(count);
    for slot in 0..count {
        let cell = |at: usize| {
            keys.checked_add(slot * 8 + at)
                .and_then(|at| word(data, at))
                .ok_or(Reason::Text("no-record"))
        };
        // The high bit marks a binding that the epilogue clears.
        let (name, flags) = (cell(0)? & 0x7fff_ffff, cell(4)?);
        // The runtime keeps one entry for a repeated name, which moves the
        // later ones.
        if slots.iter().any(|&(earlier, _)| earlier == name) {
            return no("scope-keys");
        }
        slots.push((name, flags));
    }
    let scope = OwnScope {
        first: first as u16,
        slots,
        arguments: non_simple.then_some((first + count) as u16),
    };

    // None of these emits code: they rename the arguments.
    let mut prologue = Vec::with_capacity(3 + 3 * parameters as usize);
    prologue.push((HEADER as u32, Step::OwnScope));
    let mut push = |step| prologue.push((HEADER as u32, step));
    if let Some(copy) = scope.arguments {
        for argument in 0..parameters as u16 {
            push(Step::Load(argument));
            push(Step::Store(copy + argument));
        }
    }
    let own = scope.first;
    let mut dead: Option<(u16, u16)> = None;
    for (slot, &(_, flags)) in (0..).zip(&scope.slots) {
        let register = own + slot;
        if flags & LEXICAL != 0 || non_simple && flags & PARAMETER != 0 {
            let (first, count) = dead.unwrap_or((register, 0));
            if first + count == register {
                dead = Some((first, count + 1));
            } else {
                push(Step::EnterFrame { first, count });
                dead = Some((register, 1));
            }
        } else if flags & PARAMETER != 0 {
            let argument = flags >> 9;
            if argument >= parameters {
                return no("scope-keys");
            }
            push(Step::Load(argument as u16));
            push(Step::Store(register));
        }
    }
    if let Some((first, count)) = dead {
        push(Step::EnterFrame { first, count });
    }
    // The interpreter leaves the registers themselves undefined.
    for argument in 0..parameters.min(registers) as u16 {
        push(Step::Clear(argument));
    }
    push(Step::Undefined);
    Ok(Entry {
        scope,
        registers: window as u16,
        parameters: parameters as u16,
        prologue,
    })
}

impl OwnScope {
    /// The register and flags of the binding a site names. By name is exact:
    /// the function's Scope is the innermost one, and only a direct eval,
    /// whose function has no such sites, adds bindings to it.
    fn named(&self, name: u32) -> Option<(u16, u32)> {
        let slot = self.slots.iter().position(|&(key, _)| key == name)?;
        Some((self.first + slot as u16, self.slots[slot].1))
    }

    /// An instruction whose meaning depends on the Scope, and its length.
    /// None means that it has its ordinary one.
    pub fn instruction(&self, code: &[u8], at: usize) -> Result<Option<(Step, usize)>, Reason> {
        let byte = code[at];
        let is = |op: Op| byte == op.primary();
        let operand = |offset| word(code, at + offset).ok_or(Reason::Text("end"));
        let write = |(register, flags): (u16, u32)| {
            if flags & CONSTANT != 0 {
                return no("const-write");
            }
            Ok(Step::WriteFrame(register))
        };
        Ok(Some(if is(Op::ReadVarSlot) || is(Op::WriteVarSlot) {
            let (name, position) = (operand(1)?, operand(5)?);
            let binding = self
                .named(name)
                .filter(|&(register, _)| {
                    position == 0xffff | u32::from(register - self.first) << 16
                })
                .ok_or(Reason::Text("slot"))?;
            let step = if is(Op::ReadVarSlot) {
                Step::ReadFrame(binding.0)
            } else {
                write(binding)?
            };
            (step, 9)
        } else if is(Op::ReadSlot) {
            let position = operand(5)?;
            let hops = above(position & 0xffff)?;
            let slot = (position >> 16) as u16;
            (
                Step::Captured {
                    hops,
                    slot,
                    named: false,
                },
                9,
            )
        } else if is(Op::ReadCached) || is(Op::LeafBinding) {
            let step = if let Some((register, _)) = self.named(operand(1)?) {
                Step::ReadFrame(register)
            } else {
                // `(hops + 1) << 16 | slot`. 0 has not run; a global's is
                // negative, which leaves too many hops.
                let cache = operand(5)?;
                Step::Captured {
                    hops: above((cache >> 16).saturating_sub(1))?,
                    slot: cache as u16,
                    named: true,
                }
            };
            (step, 9)
        } else if is(Op::WriteCached) {
            let binding = self.named(operand(1)?).ok_or(Reason::Op(byte))?;
            (write(binding)?, 9)
        } else if is(Op::InitCached) || is(Op::InitLexical) {
            let kind = u32::from(*code.get(at + 5).ok_or(Reason::Text("end"))?);
            let (register, _) = self
                .named(operand(1)?)
                .filter(|&(_, flags)| flags & KIND == kind && kind & (LEXICAL | PARAMETER) != 0)
                .ok_or(Reason::Text("slot"))?;
            (
                Step::Store(register),
                if is(Op::InitCached) { 10 } else { 6 },
            )
        } else if is(Op::Argument) {
            let index = operand(1)?;
            let first = self.arguments.ok_or(Reason::Op(byte))?;
            if index >= MAX_PARAMETERS {
                return no("registers");
            }
            (Step::Load(first + index as u16), 5)
        } else {
            return Ok(None);
        }))
    }
}

/// Scopes above the closure's own, from a count that starts at the
/// function's Scope.
fn above(hops: u32) -> Result<u16, Reason> {
    match hops {
        // The implicit `arguments` binding, or a site that has not run.
        0 => no("own-scope"),
        hops if hops - 1 > u32::from(MAX_HOPS) => no("far-binding"),
        hops => Ok(hops as u16 - 1),
    }
}

const CREATORS: &[Op] = &[
    Op::Closure,
    Op::NamedSiteClosure,
    Op::RecipeClosure,
    Op::SiteClosure,
];

/// Whether the instruction creates a closure, for which the Scope has to
/// exist. It leaves no record of having run. An arm with one is assumed to be
/// cold, and a region where that is wrong soon retires.
pub(super) fn creates(byte: u8) -> bool {
    CREATORS.iter().any(|op| op.primary() == byte)
}

/// Lengths of instructions that `LENGTHS` leaves out because a resumed
/// activation cannot run them. Only used to see whether an arm always throws.
pub(super) fn length(byte: u8) -> usize {
    const GROUPS: &[(usize, &[Op])] = &[
        (1, &[Op::RequireObject]),
        (3, &[Op::LeaveScope]),
        (5, &[Op::Argument, Op::EnterScope]),
        (5, CREATORS),
        (6, &[Op::InitLexical]),
        (9, &[Op::ReadVarSlot, Op::WriteVarSlot]),
        (10, &[Op::InitCached]),
    ];
    GROUPS
        .iter()
        .find(|(_, ops)| ops.iter().any(|op| op.primary() == byte))
        .map_or(0, |&(length, _)| length)
}

#[cfg(test)]
mod tests;
