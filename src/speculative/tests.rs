use super::*;

fn text(steps: Vec<(u32, Step)>) -> String {
    let mut f = WatFunction::new("region");
    let plan = Plan {
        registers: 3,
        parameters: 2,
        inline: None,
        extension: None,
        steps,
    };
    emit(&mut f, 7, &plan, "$misses", None);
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

/// Installed code, through the module tier-up queue. Only region exits
/// increment `fs_tier0_deopts`. No exits on the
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

fn extended_text(steps: Vec<(u32, Step)>, callees: Vec<(u32, Plan)>) -> String {
    let mut f = WatFunction::new("region");
    let plan = Plan {
        registers: 3,
        parameters: 2,
        inline: None,
        extension: Some(callees),
        steps,
    };
    emit(&mut f, 7, &plan, "$misses", Some(1000));
    f.to_string()
}

fn callee(steps: Vec<(u32, Step)>) -> Plan {
    Plan {
        registers: 1,
        parameters: 1,
        inline: None,
        extension: Some(Vec::new()),
        steps,
    }
}

fn inlined(target: u16) -> Step {
    Step::Inline {
        callee: 1,
        receiver: 0,
        first: 0,
        count: 1,
        target,
    }
}

#[test]
fn only_objects_skip_sloppy_receiver_conversion() {
    let text = extended_text(
        vec![(36, inlined(0)), (48, Step::Return)],
        vec![(52, callee(vec![(36, Step::This), (37, Step::Return)]))],
    );
    let (_, sloppy) = text.split_once("global.get $global_strict_mode").unwrap();
    let sloppy = sloppy.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        sloppy.contains("ref.test (ref $Object)") && sloppy.contains("br_if $spec_deopt"),
        "{text}"
    );
}

#[test]
fn a_miss_in_any_callee_resumes_at_the_outermost_call() {
    use crate::tier0::speculation::Unary;
    let leaf = || {
        callee(vec![
            (36, Step::Load(0)),
            (39, Step::Get),
            (76, Step::Unary(Unary::Increment)),
            (77, Step::Return),
        ])
    };
    let middle = Plan {
        registers: 2,
        extension: Some(vec![(21, leaf())]),
        ..callee(vec![(36, inlined(0)), (48, Step::Return)])
    };
    let code = extended_text(
        vec![
            (36, inlined(0)),
            (48, Step::Store(2)),
            (51, inlined(1)),
            (63, Step::Return),
        ],
        vec![(20, leaf()), (22, middle)],
    );
    // One snapshot for each of the region's own two calls.
    assert_eq!(code.matches("br $spec_resume").count(), 2, "{code}");
    assert_eq!(code.matches("call $fs_direct_target").count(), 3);
    assert_eq!(code.matches("call $fs_spec_callee").count(), 3);
    // All three leaves read a property of the same argument.
    assert_eq!(code.matches("$PropertyShape $id").count(), 1, "{code}");
}

#[test]
fn joined_paths_of_a_callee_return_an_unboxed_number() {
    let code = extended_text(
        vec![(36, inlined(0)), (48, Step::Mul(0)), (51, Step::Return)],
        vec![(
            20,
            callee(vec![
                (36, Step::Load(0)),
                (39, Step::Branch(Test::True, 4)),
                (60, Step::Number(2.0)),
                (69, Step::Return),
                (44, Step::Number(3.0)),
                (53, Step::Return),
            ]),
        )],
    );
    assert_eq!(code.matches("br $spec_done_0").count(), 2, "{code}");
    // Only the region's result is boxed on the path without a miss.
    let hit = code.rsplit("$spec_done_0").next().unwrap();
    assert!(hit.contains("f64.mul"), "{code}");
}

#[test]
fn a_check_in_one_arm_does_not_count_in_the_other() {
    let arm = |pc| [(pc, Step::Load(1)), (pc + 3, Step::Get)];
    let mut steps = vec![(36, Step::Load(0)), (39, Step::Branch(Test::True, 5))];
    steps.extend(arm(90));
    steps.push((130, Step::Return));
    steps.extend(arm(44));
    steps.push((84, Step::Return));
    let code = extended_text(steps.clone(), Vec::new());
    assert_eq!(code.matches("$PropertyShape $id").count(), 2, "{code}");
    // Before the branch it counts in both.
    let mut before = vec![(20, Step::Load(1)), (23, Step::Get)];
    before.extend(steps.into_iter().map(|(pc, step)| match step {
        Step::Branch(test, other) => (pc, Step::Branch(test, other + 2)),
        step => (pc, step),
    }));
    let code = extended_text(before, Vec::new());
    assert_eq!(code.matches("$PropertyShape $id").count(), 1, "{code}");
}

#[test]
fn an_inherited_read_rejects_a_site_that_became_an_own_record() {
    let code = extended_text(
        vec![
            (36, Step::Load(0)),
            (39, Step::Inherited),
            (76, Step::Return),
        ],
        Vec::new(),
    );
    let guard = code
        .find("i32.load offset=68 i32.const 65536 i32.lt_s br_if $spec_deopt")
        .unwrap();
    assert!(guard < code.find("call $fs_tier0_peek_inherited").unwrap());
}

#[test]
fn a_cold_exit_has_no_guard_and_passes_the_receiver_on() {
    let steps = |this| {
        vec![
            (36, Step::Load(0)),
            (39, Step::Branch(Test::True, 3)),
            (60, Step::Exit { this }),
            (44, Step::Load(0)),
            (47, Step::Return),
        ]
    };
    let code = extended_text(steps(false), Vec::new());
    assert_eq!(code.matches("br $spec_resume").count(), 1, "{code}");
    assert!(!code.contains("local.get $this"), "{code}");
    assert!(extended_text(steps(true), Vec::new()).contains("local.get $this"));
}

/// The same for extended plans, which one process either always or never
/// makes. The ordinary planner has no region for any function named here: a
/// miss that counts as an exit therefore comes from an extended one.
#[cfg(feature = "adaptive-codegen")]
#[test]
fn promoted_callees_stay_in_their_callers_regions() {
    if !crate::tier0::speculation::extend()
        || !crate::dynamic::tiered_modules()
        || !crate::call_feedback::enabled()
        || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0")
    {
        return;
    }
    promoted_regions(
        concat!(
            "function prepareRegions(cases) { globalThis.cases = cases; }\n",
            include_str!("../../tests/js/spec-region-calls.js")
        ),
        &[
            "cases.pair({x: '6', y: 4}) !== 7",
            "cases.nested({x: '6', y: 4}) !== 16",
            "cases.guarded({x: 6, y: '4'}) !== 128",
            "cases.cold({x: -1, y: 4}) !== 407",
            "cases.scaled({x: '6', y: 4}) !== 30",
        ],
        include_str!("../../tests/js/spec-region-calls.stdout"),
    );
    promoted_regions(
        concat!(
            "function prepareRegions(cases) { globalThis.cases = cases; }\n",
            include_str!("../../tests/js/spec-region-values.js")
        ),
        &[
            "cases.cost({price: 5, count: 2}) !== 12",
            "cases.last({length: 8}) !== 7",
            "cases.mask({x: '13', y: 6}) !== 29",
        ],
        include_str!("../../tests/js/spec-region-values.stdout"),
    );
}

#[cfg(feature = "adaptive-codegen")]
#[test]
fn promoted_scopes_restart_with_the_original_arguments() {
    if !speculation::scoped_regions()
        || !crate::dynamic::tiered_modules()
        || !crate::call_feedback::enabled()
        || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0")
    {
        return;
    }
    // Unlike the script regression, a module always has unmapped arguments.
    let expected = include_str!("../../tests/js/spec-local-scopes.stdout")
        .replace("aliased: \"7/", "aliased: \"-10/");
    promoted_regions(
        concat!(
            "function prepareRegions(cases) { globalThis.cases = cases; }\n",
            include_str!("../../tests/js/spec-local-scopes.js")
        ),
        &[
            "cases.area({x: '6', y: 4}) !== 24",
            "cases.captured({x: '6'}, 3) !== 22",
            "typeof cases.captured({x: -6}, 3) !== 'function'",
            "cases.outside({x: '6', y: 4}) !== 22",
            "cases.strict({x: '6', y: 4}) !== 2",
        ],
        &expected,
    );
}

#[cfg(feature = "adaptive-codegen")]
#[test]
fn promoted_closures_always_read_live_bindings() {
    if !speculation::fast_captures()
        || !crate::dynamic::tiered_modules()
        || !crate::call_feedback::enabled()
        || std::env::var("OFFSCRIPT_SPECULATE").as_deref() == Ok("0")
    {
        return;
    }
    promoted_regions(
        concat!(
            "function prepareRegions(cases) { globalThis.cases = cases; }\n",
            include_str!("../../tests/js/spec-fast-closures.js")
        ),
        &[
            "cases.line({price: '12', discount: 0.5, fee: 14}) !== 16",
            "cases.weighted({price: 12, discount: 0.5, fee: '14'}) !== 85",
        ],
        include_str!("../../tests/js/spec-fast-closures.stdout"),
    );
}

#[cfg(feature = "adaptive-codegen")]
fn promoted_regions(source: &'static str, misses: &[&str], stdout: &str) {
    use crate::embedding::{self, ModuleAnswer, ModuleEntry};
    use crate::units::{Variant, testing};
    use std::sync::Arc;

    let options = crate::JavascriptOptions::default();
    let shell = testing::units(Variant::Script, options, &[""]).remove(0);
    let (mut store, runtime, result) = testing::start(options, &shell, true);
    assert_eq!(result.unwrap(), 0);
    let host = store.data_mut();
    host.module_cache = Some(false);
    // Feedback of a callee's own calls is only read within a batch.
    host.module_lazy = Some(Arc::new(crate::lazy::LazyOptions {
        tier_threshold: Some(2),
        batch_bytes: 1 << 16,
        ..Default::default()
    }));
    host.module_loader = Some(Box::new(move |_, _, specifier, _| ModuleAnswer::Ready {
        key: specifier.into(),
        url: specifier.into(),
        source: source.into(),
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
        embedding::import_module(&mut store, runtime, "regions.mjs").unwrap(),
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
    turn(&mut store, "cases.preheat();");
    let requests = crate::dynamic::take_tier_up_requests(&mut store).unwrap();
    assert!(!requests.is_empty());
    for request in requests {
        let compiled = request
            .compile(store.engine(), crate::units::script_module)
            .unwrap();
        assert!(crate::dynamic::install_tier_up(&mut store, compiled).unwrap());
    }

    // The callees of these regions were compiled in the same batch, after
    // the regions had looked for their code.
    turn(&mut store, "cases.hits(); cases.hits();");
    assert_eq!(exits.get(&mut store).i32(), Some(0));
    // A collection can discard cached binding positions between turns.
    store.gc(None).unwrap();
    turn(&mut store, "cases.hits();");
    assert_eq!(exits.get(&mut store).i32(), Some(0));
    for miss in misses {
        let before = exits.get(&mut store).i32().unwrap();
        turn(
            &mut store,
            &format!("if ({miss}) throw new Error('wrong result');"),
        );
        assert!(exits.get(&mut store).i32().unwrap() > before, "{miss}");
    }
    turn(&mut store, "cases.run();");
    assert_eq!(String::from_utf8_lossy(&store.data().stdout), stdout);
}
