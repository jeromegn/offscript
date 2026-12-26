use super::super::{Context, HEADER, LENGTHS, Plan, Reason, Step, scoped, word};
use crate::environments::{Binding, OuterBinding};
use crate::tier0::{Op, deferred};
use jawsm::lazy::LazyKind;

const DIRECTORY: usize = 64;
const RECORD: usize = 4096;

fn set(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// The emitted body of a declaration, whose reads of own properties all look
/// as if they had run. Free names are the binding 3 of the scope above.
fn placed(source: &str) -> Vec<u8> {
    let body = deferred::emit(source, LazyKind::Declaration, false).unwrap();
    let mut header = [0; HEADER];
    header[12..16].copy_from_slice(&100u32.to_le_bytes());
    let mut creators = Vec::new();
    for creation in &body.creations {
        creators.extend((body.source_end - creation.end).to_le_bytes());
        creators.push(Op::Closure.primary());
        creators.extend(0u32.to_le_bytes());
    }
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
    let start = RECORD as u32;
    let unit = deferred::place(&body, start, &header, &creators, |_| Ok(None), outer).unwrap();
    let mut data = vec![0; RECORD];
    data.extend(unit.data);
    set(&mut data, DIRECTORY, start);
    let end = word(&data, RECORD + 24).unwrap() as usize;
    let mut at = RECORD + HEADER;
    while at < end {
        let byte = data[at];
        let length = match LENGTHS[usize::from(byte)] {
            0 => scoped::length(byte),
            length => usize::from(length),
        };
        // The table of call sites follows the instructions.
        if length == 0 {
            break;
        }
        if byte == Op::Get.primary() {
            set(&mut data, at + 5 + 24, 9);
        }
        at += length;
    }
    data
}

fn plan(source: &str) -> Result<Plan, Reason> {
    let data = placed(source);
    let calls = Default::default();
    let mut context = Context::new(&data, DIRECTORY, 0, &calls);
    context.scoped = false;
    assert_eq!(context.plan(0).unwrap_err().to_string(), "flags");
    context.scoped = true;
    context.plan(0)
}

fn accepted(source: &str) -> (Plan, String) {
    let plan = plan(source).unwrap_or_else(|reason| panic!("{source}: {reason}"));
    assert!(plan.restarts(), "{source}");
    let steps = format!("{:?}", plan.steps);
    (plan, steps)
}

#[test]
fn destructured_locals_become_registers() {
    let (plan, steps) = accepted("function f(o) { const { x, y } = o; return x * y; }");
    assert!(steps.contains("RequireObject"), "{steps}");
    assert!(steps.contains("EnterFrame"), "{steps}");
    assert!(!steps.contains("Captured"), "{steps}");
    assert_eq!(plan.parameters, 1);
}

#[test]
fn an_arm_that_creates_a_closure_is_an_exit() {
    let (plan, _) = accepted("function f(p, k) { if (p.x < 0) return () => k; return p.x * k; }");
    let exits = plan
        .steps
        .iter()
        .filter(|(_, step)| matches!(step, Step::Exit { this: false }));
    assert_eq!(exits.count(), 1);
}

#[test]
fn patterns_in_parameters_read_copies_of_the_arguments() {
    let (plan, steps) = accepted("function f({ x, y }, k) { return x * y + k; }");
    assert_eq!(plan.parameters, 4);
    assert!(steps.contains("RequireObject"), "{steps}");
}

#[test]
fn captured_positions_count_from_the_closures_scope() {
    let (_, steps) = accepted("function f(o) { const { x } = o; return x * outer; }");
    assert!(
        steps.contains("Captured { hops: 1, slot: 3, named: false }"),
        "{steps}"
    );
}

#[test]
fn an_observable_scope_has_no_plan() {
    for source in [
        // A var declaration keeps the implicit arguments object.
        "function f(o) { var arguments; if (arguments) return o.x * o.y; return o.x; }",
        // The closure exists on every path.
        "function f(o) { const g = () => o; return o.x * o.y; }",
        "function f(o) { return g() + o.x * o.y; function g() { return o; } }",
        // These always throw, or change a binding outside.
        "function f(o) { const { x } = o; x = 1; return x * o.y; }",
        "function f(o) { const { x } = o; outer = x; return x * o.y; }",
        "function f(o, { x } = o) { return x * o.y * [...arguments].length; }",
    ] {
        assert!(plan(source).is_err(), "{source}");
    }
}
