use super::*;
use crate::call_feedback::{Site, Snapshot};

const DIRECTORY: usize = 64;
const BASE: u32 = 10;
const LENGTH_NAME: usize = 256;
const OTHER_NAME: u32 = 300;

/// Guest memory with one record per function, whose ids count from `BASE`.
/// Descriptor `i`, for call cells, names the function `i`.
struct Guest {
    data: Vec<u8>,
    calls: Snapshot,
}

fn set(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn descriptor(id: u32) -> u32 {
    512 + id * 32
}

fn reg(op: Op, register: u16) -> Vec<u8> {
    let [low, high] = register.to_le_bytes();
    vec![op.primary(), low, high]
}

fn op(op: Op) -> Vec<u8> {
    vec![op.primary()]
}

fn get(name: u32, tag: u32, mode: u32) -> Vec<u8> {
    let mut code = op(Op::Get);
    code.extend(name.to_le_bytes());
    let mut cell = [0; crate::lookups::SITE_BYTES];
    set(&mut cell, 20, mode);
    set(&mut cell, 24, tag);
    code.extend(cell);
    code
}

fn call(callee: u16, receiver: u16, first: u16, count: u8, cell: u32) -> Vec<u8> {
    let mut code = reg(Op::Call, callee);
    code.extend(receiver.to_le_bytes());
    code.extend(first.to_le_bytes());
    code.push(count);
    code.extend(cell.to_le_bytes());
    code
}

/// A jump whose operand, an offset in the code, `guest` makes absolute.
fn jump(kind: Op, to: usize) -> Vec<u8> {
    let mut code = op(kind);
    code.extend((to as u32).to_le_bytes());
    code
}

/// Each function: registers, parameters, flags and instructions.
fn guest(functions: &[(u32, u32, u32, Vec<Vec<u8>>)]) -> Guest {
    let mut data = vec![0; 2048];
    for (at, unit) in "length".encode_utf16().enumerate() {
        data[LENGTH_NAME + at * 2..][..2].copy_from_slice(&unit.to_le_bytes());
    }
    let mut calls = Snapshot::new();
    for (id, (registers, parameters, flags, code)) in (0..).zip(functions) {
        let record = data.len().next_multiple_of(4);
        data.resize(record + HEADER, 0);
        for instruction in code {
            let mut instruction = instruction.clone();
            if branch(instruction[0]).is_some() || instruction[0] == Op::Jump.primary() {
                let to = word(&instruction, 1).unwrap();
                set(&mut instruction, 1, to + (record + HEADER) as u32);
            }
            let cell = (instruction[0] == Op::Call.primary()).then(|| word(&instruction, 8));
            for target in 0..functions.len() as u32 {
                if cell.flatten() == Some(descriptor(target)) {
                    calls.entry(id).or_insert_with(Vec::new).push(Site {
                        offset: 0,
                        target,
                        construct: false,
                    });
                }
            }
            data.extend(instruction);
        }
        let end = data.len() as u32;
        for (at, value) in [
            (0, *registers),
            (4, *parameters),
            (12, 100),
            (20, *flags),
            (24, end),
        ] {
            set(&mut data, record + at, value);
        }
        set(
            &mut data,
            DIRECTORY + (BASE + id) as usize * 4,
            record as u32,
        );
        set(&mut data, descriptor(id) as usize + 16, BASE + id);
    }
    Guest { data, calls }
}

impl Guest {
    fn plan(&self) -> Result<Plan, Reason> {
        Context::new(&self.data, DIRECTORY, BASE, &self.calls).plan(0)
    }

    fn rejected(&self) -> String {
        self.plan().unwrap_err().to_string()
    }
}

fn add_one() -> (u32, u32, u32, Vec<Vec<u8>>) {
    let code = vec![reg(Op::Load, 0), op(Op::Increment), op(Op::Return)];
    (1, 1, 0, code)
}

#[test]
fn a_region_has_several_callees_which_need_not_be_installed() {
    let caller = vec![
        call(1, u16::MAX, 0, 1, descriptor(1)),
        reg(Op::Store, 2),
        call(1, u16::MAX, 2, 1, descriptor(1)),
        op(Op::Return),
    ];
    let mut guest = guest(&[(3, 2, 0, caller), add_one()]);
    let plan = guest.plan().unwrap();
    let callees = plan.extension.as_ref().unwrap();
    assert_eq!(callees.len(), 2);
    assert!(callees.iter().all(|(id, _)| *id == BASE + 1));
    let mut targets = BTreeSet::new();
    plan.targets(&mut targets);
    assert_eq!(targets, BTreeSet::from([BASE + 1]));
    assert_eq!(plan.size(), 4 + 2 * 3);

    // The state of the callee's installation does not matter.
    let record = word(&guest.data, DIRECTORY + (BASE as usize + 1) * 4).unwrap() as usize;
    for threshold in [0, u32::MAX] {
        set(&mut guest.data, record + 12, threshold);
        assert!(guest.plan().is_ok());
    }
    // An unvalidated target, a deferred one and none at all.
    let calls = std::mem::take(&mut guest.calls);
    assert_eq!(guest.rejected(), "unknown-callee");
    guest.calls = calls;
    set(&mut guest.data, record + 20, !RESUMABLE);
    assert_eq!(guest.rejected(), "callee/flags");
    set(&mut guest.data, DIRECTORY + (BASE as usize + 1) * 4, 0);
    assert_eq!(guest.rejected(), "callee/no-record");
}

#[test]
fn calls_nest_twice_and_never_recur() {
    let next = |id| {
        let code = vec![
            call(0, u16::MAX, 0, 1, descriptor(id)),
            op(Op::Increment),
            op(Op::Return),
        ];
        (1, 1, 0, code)
    };
    let plan = guest(&[next(1), next(2), add_one()]).plan().unwrap();
    assert_eq!(plan.size(), 3 + 3 + 3);
    let deep = guest(&[next(1), next(2), next(3), add_one()]);
    assert_eq!(deep.rejected(), "callee/callee/depth");
    assert_eq!(guest(&[next(0)]).rejected(), "recursion");
    assert_eq!(guest(&[next(1), next(0)]).rejected(), "callee/recursion");
}

#[test]
fn a_method_needs_the_receiver_of_its_call() {
    let method = |flags| {
        let code = vec![op(Op::This), get(OTHER_NAME, 9, 0), op(Op::Return)];
        (1, 0, flags, code)
    };
    let caller = |receiver| {
        let code = vec![call(1, receiver, 0, 0, descriptor(1)), op(Op::Return)];
        (2, 2, 0, code)
    };
    assert!(guest(&[caller(0), method(0)]).plan().is_ok());
    assert_eq!(
        guest(&[caller(u16::MAX), method(0)]).rejected(),
        "callee/receiver"
    );
    assert_eq!(
        guest(&[caller(0), method(ARROW)]).rejected(),
        "callee/receiver"
    );
}

/// `if (r0) COLD; return r0.a + r1`, with a cold arm at offset 58.
fn with_arm(cold: Vec<Vec<u8>>) -> Guest {
    let mut code = vec![
        reg(Op::Load, 0),
        jump(Op::JumpTrue, 58),
        reg(Op::Load, 0),
        get(OTHER_NAME, 9, 0),
        reg(Op::Add, 1),
        op(Op::Neg),
        op(Op::Not),
        op(Op::Not),
        op(Op::Not),
        op(Op::Not),
        op(Op::Not),
        op(Op::Return),
    ];
    assert_eq!(code.iter().map(Vec::len).sum::<usize>(), 58);
    code.extend(cold);
    guest(&[(2, 2, 0, code)])
}

fn exits(plan: &Plan) -> Vec<bool> {
    let exit = |(_, step): &(u32, Step)| match step {
        Step::Exit { this } => Some(*this),
        _ => None,
    };
    plan.steps.iter().filter_map(exit).collect()
}

#[test]
fn an_arm_that_has_not_run_becomes_an_exit() {
    let unseen = call(1, u16::MAX, 0, 1, 0);
    let plan = with_arm(vec![unseen.clone(), op(Op::Return)])
        .plan()
        .unwrap();
    assert_eq!(exits(&plan), [false]);
    // Whatever the resumed code reads later has to be passed on.
    let plan = with_arm(vec![unseen.clone(), op(Op::This), op(Op::Return)])
        .plan()
        .unwrap();
    assert_eq!(exits(&plan), [true]);
    // An arm that always throws may have run.
    let seen = call(1, u16::MAX, 0, 1, u32::MAX);
    let plan = with_arm(vec![seen.clone(), op(Op::Throw)]).plan().unwrap();
    assert_eq!(exits(&plan), [false]);
    assert_eq!(
        with_arm(vec![seen, op(Op::Return)]).rejected(),
        "polymorphic-call"
    );
    // Resumed code must not need the original arguments or a new scope, even
    // far behind the exit. A backward jump alone is harmless.
    for forbidden in [Op::RestArguments, Op::Closure, Op::EnterScope, Op::Handler] {
        let mut arm = vec![unseen.clone(), op(forbidden)];
        arm.push(vec![0; 16]);
        assert_eq!(with_arm(arm).rejected(), "unseen-call", "{forbidden:?}");
    }
    let looping = vec![unseen, jump(Op::JumpTrue, 0), op(Op::Return)];
    assert_eq!(exits(&with_arm(looping).plan().unwrap()), [false]);
}

#[test]
fn an_unseen_instruction_on_every_path_is_no_plan() {
    let code = vec![call(0, u16::MAX, 0, 1, 0), op(Op::Return)];
    assert_eq!(guest(&[(1, 1, 0, code)]).rejected(), "unseen-call");
    let code = vec![reg(Op::Load, 0), get(OTHER_NAME, 0, 0), op(Op::Return)];
    assert_eq!(guest(&[(1, 1, 0, code)]).rejected(), "unseen-get");
}

#[test]
fn a_property_guard_follows_from_its_site() {
    let first = |name, tag, mode| {
        let code = vec![
            reg(Op::Load, 0),
            get(name, tag, mode),
            op(Op::Increment),
            op(Op::Return),
        ];
        let plan = guest(&[(1, 1, 0, code)]).plan();
        plan.map(|plan| format!("{:?}", plan.steps[1].1))
            .unwrap_or_else(|reason| reason.to_string())
    };
    let length = LENGTH_NAME as u32;
    for (name, tag, mode, expected) in [
        (OTHER_NAME, 9, 0, "Get"),
        (OTHER_NAME, 3 << 16 | 61440, 0, "Get"),
        (OTHER_NAME, 3 << 16 | 9, 0, "Inherited"),
        (OTHER_NAME, 3 << 16 | 65533, 0, "primitive-get"),
        (OTHER_NAME, -9i32 as u32, 0, "accessor-get"),
        (OTHER_NAME, 0, 600, "absent-get"),
        (length, 0, 0, "Length"),
        (length, 3 << 16 | 65533, 0, "Length"),
        (length, 9, 0, "Get"),
        (length, 0, 600, "absent-get"),
        (length, -9i32 as u32, 0, "accessor-get"),
    ] {
        assert_eq!(first(name, tag, mode), expected, "{tag:#x} {mode}");
    }
}

#[test]
fn unsupported_instructions_and_loops_have_a_reason() {
    let closure = vec![op(Op::Closure), vec![0; 16]];
    assert_eq!(guest(&[(1, 1, 0, closure)]).rejected(), "op-Closure");
    let back = vec![reg(Op::Load, 0), jump(Op::JumpTrue, 0), op(Op::Return)];
    assert_eq!(guest(&[(1, 1, 0, back)]).rejected(), "loop");
    let one = vec![reg(Op::Load, 0), op(Op::Increment), op(Op::Return)];
    assert_eq!(guest(&[(1, 1, 0, one)]).rejected(), "unprofitable");
}
