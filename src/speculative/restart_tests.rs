//! Regions of functions with their own Scope, which restart on a miss.
use super::*;

fn text(steps: Vec<(u32, Step)>) -> String {
    let mut f = WatFunction::new("region");
    let plan = Plan {
        registers: 3,
        parameters: 1,
        inline: None,
        extension: Some(Vec::new()),
        steps,
    };
    emit(&mut f, 7, &plan, "$misses", None);
    f.to_string()
}

#[test]
fn a_miss_enters_the_ordinary_body_without_a_snapshot() {
    let code = text(vec![
        (36, Step::OwnScope),
        (36, Step::Load(0)),
        (36, Step::Store(1)),
        (36, Step::ReadFrame(1)),
        (45, Step::RequireObject),
        (46, Step::Get),
        (83, Step::Mul(1)),
        (86, Step::Branch(Test::True, 9)),
        (110, Step::Exit { this: false }),
        (91, Step::Number(1.0)),
        (100, Step::Return),
    ]);
    for absent in [
        "call $fs_tier0_deopt",
        "$spec_resume",
        "$spec_regs",
        "$JSArgs",
    ] {
        assert!(!code.contains(absent), "{absent}: {code}");
    }
    assert_eq!(code.matches("block $spec_deopt").count(), 1, "{code}");
    assert_eq!(code.matches("call $is_null_or_undefined").count(), 1);
    // The miss counter is written before the generic body, not the hit's.
    let miss = code.rfind("global.set $misses").unwrap();
    assert!(code.rfind("return").unwrap() < miss, "{code}");
    assert!(code[miss..].contains("global.set $fs_tier0_deopts"));
}

#[test]
fn an_uninitialized_binding_always_restarts() {
    let code = text(vec![
        (36, Step::OwnScope),
        (36, Step::EnterFrame { first: 1, count: 1 }),
        (36, Step::ReadFrame(1)),
        (45, Step::Return),
    ]);
    assert_eq!(code.matches("br $spec_deopt").count(), 1, "{code}");
}
