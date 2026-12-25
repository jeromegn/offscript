use super::*;

fn text(steps: Vec<(u32, Step)>) -> String {
    let mut f = WatFunction::new("region");
    let plan = Plan {
        registers: 3,
        parameters: 2,
        inline: None,
        steps,
    };
    emit(&mut f, 7, &plan, "$misses");
    f.to_string()
}

#[test]
fn only_guarded_steps_materialize_the_window() {
    let code = text(vec![
        (36, Step::Load(0)),
        (39, Step::Get),
        (76, Step::Store(2)),
        (79, Step::Load(1)),
        (82, Step::Get),
        (
            119,
            Step::StrictEqual {
                register: 2,
                negate: true,
            },
        ),
        (122, Step::Not),
        (123, Step::Return),
    ]);
    assert!(code.contains("call $strict_equal"));
    assert_eq!(code.matches("br $spec_resume").count(), 2, "{code}");
}

#[test]
fn a_number_is_compared_without_boxing_it() {
    let code = text(vec![
        (36, Step::Load(1)),
        (39, Step::Mul(0)),
        (42, Step::Store(2)),
        (45, Step::Load(0)),
        (
            48,
            Step::StrictEqual {
                register: 2,
                negate: false,
            },
        ),
        (51, Step::Return),
    ]);
    assert!(!code.contains("call $strict_equal"), "{code}");
}

#[test]
fn block_locals_leave_only_in_the_tdz() {
    let enter = Step::EnterFrame { first: 2, count: 1 };
    let code = text(vec![
        (36, enter),
        (41, Step::Load(0)),
        (44, Step::Store(2)),
        (47, Step::ReadFrame(2)),
        (54, Step::Return),
    ]);
    assert_eq!(code.matches("br $spec_resume").count(), 0, "{code}");
    let code = text(vec![
        (36, enter),
        (41, Step::ReadFrame(2)),
        (48, Step::Return),
    ]);
    assert_eq!(code.matches("br $spec_resume").count(), 1, "{code}");
}

/// Installed code, through the module tier-up queue. An exit is counted only
/// by `fs_tier0_deopt`, which nothing but a region calls. No exits on the
/// expected inputs and one on a miss thus prove that each body has a region
/// and that it ran to its end before.
#[cfg(feature = "adaptive-codegen")]
#[test]
fn promoted_predicates_stay_in_their_regions() {
    use crate::embedding::{self, ModuleAnswer, ModuleEntry};
    use crate::units::{Variant, testing};
    use std::sync::Arc;

    if !crate::dynamic::tiered_modules()
        || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0")
    {
        return;
    }
    const SOURCE: &str = concat!(
        "function preparePredicates(cases) { globalThis.cases = cases; }\n",
        include_str!("../../tests/js/spec-predicates.js")
    );
    let options = crate::JavascriptOptions::default();
    let shell = testing::units(Variant::Script, options, &[""]).remove(0);
    let (mut store, runtime, result) = testing::start(options, &shell, true);
    assert_eq!(result.unwrap(), 0);
    let host = store.data_mut();
    host.module_cache = Some(false);
    host.module_lazy = Some(Arc::new(crate::lazy::LazyOptions {
        tier_threshold: Some(2),
        batch_bytes: 1,
        ..Default::default()
    }));
    host.module_loader = Some(Box::new(|_, _, specifier, _| ModuleAnswer::Ready {
        key: specifier.into(),
        url: specifier.into(),
        source: SOURCE.into(),
    }));
    crate::dynamic::enable_background_tier_up_workers(
        &mut store,
        64,
        1,
        false,
        crate::units::script_module,
    )
    .unwrap();
    assert_eq!(
        embedding::import_module(&mut store, runtime, "predicates.mjs").unwrap(),
        ModuleEntry::Evaluated
    );
    crate::dynamic::prepare_http_program(&mut store).unwrap();

    let turn = |store: &mut wasmtime::Store<crate::host::Host>, source: &str| {
        let unit = crate::dynamic::compile_script_unit(store, source).unwrap();
        let module = crate::units::quick_module(testing::engine(), &unit.wasm).unwrap();
        let entry = crate::dynamic::link_script_unit(store, &unit, &module).unwrap();
        entry
            .call(&mut *store, &[], &mut [wasmtime::Val::AnyRef(None)])
            .unwrap();
    };
    let exits = runtime
        .get_global(&mut store, "global/fs_tier0_deopts")
        .unwrap();
    turn(&mut store, "cases.hits(); cases.hits();");
    let requests = crate::dynamic::take_tier_up_requests(&mut store).unwrap();
    assert!(!requests.is_empty());
    for request in requests {
        let compiled = request
            .compile(store.engine(), crate::units::script_module)
            .unwrap();
        assert!(crate::dynamic::install_tier_up(&mut store, compiled).unwrap());
    }

    turn(&mut store, "cases.hits();");
    assert_eq!(exits.get(&mut store).i32(), Some(0));
    // Another field order, a hole or the TDZ. The rest of the activation
    // runs in the interpreter, so it exits once whatever else would miss.
    for miss in [
        "cases.same({y: 1, x: 1}, {y: 2, x: 1}) !== true",
        "cases.sizeOf({size: 1, kind: 'text'}) !== 'some'",
        "cases.either({y: 5, x: null}) !== 5",
        "cases.present({y: 2, x: 1}) !== true",
        "cases.typed({y: 0, x: 's'}) !== true",
        "cases.notObject({y: 1, x: 1}) !== true",
        "cases.thenable({ok: 1, then: print}) !== true",
        "cases.within({y: 2, x: 2}, {y: 3, x: 1}) !== true",
        "cases.capped({y: 4, x: 9}) !== 4",
        "cases.area({y: 4, x: 3}) !== 12",
        "(() => { try { return cases.early({x: 6, y: 1}), true; } catch (e) { return e.name !== 'ReferenceError'; } })()",
        "cases.ends([1, , 3], 1) === 0",
        "cases.item({x: 1, list: [5]}, 0) !== 6",
        "cases.scale({y: 1, x: 3}) !== 7",
        "cases.sums({y: 2, x: 3}, 1) !== true",
    ] {
        let before = exits.get(&mut store).i32().unwrap();
        turn(
            &mut store,
            &format!("if ({miss}) throw new Error('wrong result');"),
        );
        assert_eq!(exits.get(&mut store).i32(), Some(before + 1), "{miss}");
    }

    let before = exits.get(&mut store).i32().unwrap();
    turn(&mut store, "cases.run();");
    assert_eq!(
        String::from_utf8_lossy(&store.data().stdout),
        include_str!("../../tests/js/spec-predicates.stdout")
    );
    assert!(exits.get(&mut store).i32().unwrap() - before >= 25);
    // Repeated misses retire a region: no snapshot and no interpreter.
    let mixed = "for (let i = 0; i < 24; i++) if (cases.area({y: 4, x: 3}) !== 12) throw new Error('wrong result');";
    turn(&mut store, mixed);
    let retired = exits.get(&mut store).i32();
    turn(&mut store, mixed);
    assert_eq!(exits.get(&mut store).i32(), retired);
}
