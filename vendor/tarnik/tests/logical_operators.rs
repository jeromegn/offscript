use tarnik::wasm;
use tarnik_ast::{WatInstruction, WatModule};
use wasmtime::{Config, Engine, Instance, Module, Store};

fn instantiate(module: &WatModule) -> (Store<()>, Instance) {
    let mut config = Config::new();
    config.wasm_gc(true).wasm_function_references(true);
    let engine = Engine::new(&config).unwrap();
    let module = Module::new(&engine, module.to_string()).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    (store, instance)
}

fn call<P: wasmtime::WasmParams, R: wasmtime::WasmResults>(
    store: &mut Store<()>,
    instance: &Instance,
    name: &str,
    params: P,
) -> R {
    instance
        .get_typed_func::<P, R>(&mut *store, name)
        .unwrap()
        .call(&mut *store, params)
        .unwrap()
}

fn contains_if(instructions: &[WatInstruction]) -> bool {
    instructions.iter().any(|instruction| match instruction {
        WatInstruction::If { .. } => true,
        WatInstruction::Block { instructions, .. } | WatInstruction::Loop { instructions, .. } => {
            contains_if(&instructions.borrow())
        }
        _ => false,
    })
}

#[test]
fn right_operands_that_would_trap_are_not_evaluated() {
    let module = wasm! {
        type Items = [mut i32];

        #[export("and_index")]
        fn and_index(i: i32) -> i32 {
            let items: Items = [1, 2, 3];
            return i < len!(items) && items[i] == 3;
        }

        #[export("or_index")]
        fn or_index(i: i32) -> i32 {
            let items: Items = [1, 2, 3];
            return i >= len!(items) || items[i] == 3;
        }

        #[export("scan")]
        fn scan() -> i32 {
            let items: Items = [1, 2, 3];
            let mut i: i32 = 0;
            while i < len!(items) && items[i] != 0 {
                i += 1;
            }
            return i;
        }

        #[export("and_divide")]
        fn and_divide(a: i32, b: i32) -> i32 {
            return b != 0 && a / b > 1;
        }

        #[export("and_truncate")]
        fn and_truncate(value: f64) -> i32 {
            return value < 9223372036854775808.0 && (value as i64) > (0 as i64);
        }
    };

    let (mut store, instance) = instantiate(&module);
    let store = &mut store;
    assert_eq!(call::<i32, i32>(store, &instance, "and_index", 2), 1);
    assert_eq!(call::<i32, i32>(store, &instance, "and_index", 1), 0);
    assert_eq!(call::<i32, i32>(store, &instance, "and_index", 3), 0);
    assert_eq!(call::<i32, i32>(store, &instance, "or_index", 2), 1);
    assert_eq!(call::<i32, i32>(store, &instance, "or_index", 0), 0);
    assert_eq!(call::<i32, i32>(store, &instance, "or_index", 3), 1);
    assert_eq!(call::<(), i32>(store, &instance, "scan", ()), 3);
    assert_eq!(
        call::<(i32, i32), i32>(store, &instance, "and_divide", (9, 0)),
        0
    );
    assert_eq!(
        call::<(i32, i32), i32>(store, &instance, "and_divide", (9, 4)),
        1
    );
    assert_eq!(call::<f64, i32>(store, &instance, "and_truncate", 1e19), 0);
    assert_eq!(
        call::<f64, i32>(store, &instance, "and_truncate", 9.223372036854775808e18),
        0
    );
    assert_eq!(call::<f64, i32>(store, &instance, "and_truncate", 5.0), 1);
}

#[test]
fn operands_run_left_to_right_and_only_when_needed() {
    let module = wasm! {
        static mut trace: i32 = 0;

        // Record the operand's id and return its value.
        fn mark(id: i32, value: i32) -> i32 {
            trace = trace * 10 + id;
            return value;
        }

        // The trace of operands evaluated, then the result's digit.
        #[export("and")]
        fn and(a: i32, b: i32) -> i32 {
            trace = 0;
            let result: i32 = mark(1, a) && mark(2, b);
            return trace * 10 + result;
        }

        #[export("or")]
        fn or(a: i32, b: i32) -> i32 {
            trace = 0;
            let result: i32 = mark(1, a) || mark(2, b);
            return trace * 10 + result;
        }

        #[export("nested")]
        fn nested(a: i32, b: i32, c: i32, d: i32) -> i32 {
            trace = 0;
            let result: i32 = (mark(1, a) || mark(2, b)) && (mark(3, c) || mark(4, d));
            return trace * 10 + result;
        }

        #[export("chain")]
        fn chain(a: i32, b: i32, c: i32) -> i32 {
            trace = 0;
            if mark(1, a) && mark(2, b) && mark(3, c) {
                return trace * 10 + 1;
            }
            return trace * 10;
        }

        // Operands of one operator inside the other's right operand, and a
        // result used as an operand of a call.
        #[export("mixed")]
        fn mixed(a: i32, b: i32, c: i32) -> i32 {
            trace = 0;
            let result: i32 = mark(1, a) || mark(2, b) && mark(3, c);
            let combined: i32 = mark(4, result) + mark(5, mark(6, a) && mark(7, c));
            return trace * 10 + combined;
        }
    };

    let (mut store, instance) = instantiate(&module);
    let store = &mut store;
    let two = |store: &mut Store<()>, name: &str, a: i32, b: i32| -> i32 {
        call::<(i32, i32), i32>(store, &instance, name, (a, b))
    };
    assert_eq!(two(store, "and", 1, 1), 121);
    assert_eq!(two(store, "and", 1, 0), 120);
    assert_eq!(two(store, "and", 0, 1), 10);
    assert_eq!(two(store, "or", 1, 0), 11);
    assert_eq!(two(store, "or", 0, 1), 121);
    assert_eq!(two(store, "or", 0, 0), 120);

    let nested = |store: &mut Store<()>, args: (i32, i32, i32, i32)| -> i32 {
        call::<(i32, i32, i32, i32), i32>(store, &instance, "nested", args)
    };
    assert_eq!(nested(store, (1, 0, 1, 0)), 131);
    assert_eq!(nested(store, (0, 1, 0, 1)), 12341);
    assert_eq!(nested(store, (0, 0, 1, 1)), 120);
    assert_eq!(nested(store, (1, 0, 0, 0)), 1340);

    let three = |store: &mut Store<()>, name: &str, args: (i32, i32, i32)| -> i32 {
        call::<(i32, i32, i32), i32>(store, &instance, name, args)
    };
    assert_eq!(three(store, "chain", (1, 1, 1)), 1231);
    assert_eq!(three(store, "chain", (1, 0, 1)), 120);
    assert_eq!(three(store, "chain", (0, 1, 1)), 10);
    // `||` binds looser than `&&`: mark(1) || (mark(2) && mark(3)).
    assert_eq!(three(store, "mixed", (1, 1, 1)), 146752);
    assert_eq!(three(store, "mixed", (0, 1, 1)), 1234651);
    assert_eq!(three(store, "mixed", (0, 0, 1)), 124650);
}

fn uses_result_local(instructions: &[WatInstruction]) -> bool {
    instructions.iter().any(|instruction| match instruction {
        WatInstruction::LocalTee(name) | WatInstruction::LocalSet(name) => {
            name == "$logical-result"
        }
        WatInstruction::If { then, r#else } => {
            uses_result_local(&then.borrow())
                || r#else
                    .as_ref()
                    .is_some_and(|list| uses_result_local(&list.borrow()))
        }
        WatInstruction::Block { instructions, .. } | WatInstruction::Loop { instructions, .. } => {
            uses_result_local(&instructions.borrow())
        }
        _ => false,
    })
}

#[test]
fn if_and_while_conditions_branch_once_per_operand() {
    let module = wasm! {
        type Items = [mut i32];
        static mut trace: i32 = 0;

        fn mark(id: i32, value: i32) -> i32 {
            trace = trace * 10 + id;
            return value;
        }

        #[export("guarded_if")]
        fn guarded_if(i: i32) -> i32 {
            let items: Items = [1, 2, 3];
            if i < len!(items) && items[i] == 3 { return 1; }
            return 0;
        }

        #[export("guarded_else")]
        fn guarded_else(i: i32) -> i32 {
            let items: Items = [1, 2, 3];
            let result: i32 = 0;
            if i < len!(items) && items[i] == 3 { result = 1; } else { result = 2; }
            return result;
        }

        // `b > 0` joins the first operand's branch with i32.and.
        #[export("merged")]
        fn merged(a: i32, b: i32) -> i32 {
            trace = 0;
            if mark(1, a) && b > 0 && mark(2, b) { return trace * 10 + 1; }
            return trace * 10;
        }

        #[export("count")]
        fn count(limit: i32) -> i32 {
            let items: Items = [5, 6, 0, 7];
            let mut i: i32 = 0;
            while i < limit && i < len!(items) && items[i] != 0 {
                i += 1;
            }
            return i;
        }
    };

    for name in ["guarded_if", "merged", "count"] {
        let function = module.get_function(name).unwrap();
        assert!(
            !uses_result_local(&function.body.borrow()),
            "{name} uses the result local"
        );
    }
    let function = module.get_function("guarded_else").unwrap();
    assert!(uses_result_local(&function.body.borrow()));

    let (mut store, instance) = instantiate(&module);
    let store = &mut store;
    for (i, expected) in [(2, 1), (1, 0), (3, 0), (7, 0)] {
        assert_eq!(
            call::<i32, i32>(store, &instance, "guarded_if", i),
            expected
        );
        assert_eq!(
            call::<i32, i32>(store, &instance, "guarded_else", i),
            2 - expected
        );
    }
    for (a, b, expected) in [(0, 1, 10), (1, 0, 10), (1, 2, 121), (2, 2, 121)] {
        assert_eq!(
            call::<(i32, i32), i32>(store, &instance, "merged", (a, b)),
            expected,
            "merged({a}, {b})"
        );
    }
    for (limit, expected) in [(0, 0), (1, 1), (9, 2)] {
        assert_eq!(call::<i32, i32>(store, &instance, "count", limit), expected);
    }
}

#[test]
fn results_are_zero_or_one_for_any_nonzero_operands() {
    let module = wasm! {
        fn identity(value: i32) -> i32 { return value; }

        #[export("and_locals")]
        fn and_locals(a: i32, b: i32) -> i32 { return a && b; }

        #[export("or_locals")]
        fn or_locals(a: i32, b: i32) -> i32 { return a || b; }

        #[export("and_calls")]
        fn and_calls(a: i32, b: i32) -> i32 { return identity(a) && identity(b); }

        #[export("or_calls")]
        fn or_calls(a: i32, b: i32) -> i32 { return identity(a) || identity(b); }

        #[export("bits")]
        fn bits(flags: i32) -> i32 { return (flags & 4) && (flags & 8); }
    };

    let (mut store, instance) = instantiate(&module);
    let store = &mut store;
    for name in ["and_locals", "and_calls"] {
        for (a, b, expected) in [(2, 4, 1), (2, 0, 0), (0, 4, 0), (-1, 1, 1)] {
            assert_eq!(
                call::<(i32, i32), i32>(store, &instance, name, (a, b)),
                expected,
                "{name}({a}, {b})"
            );
        }
    }
    for name in ["or_locals", "or_calls"] {
        for (a, b, expected) in [(2, 4, 1), (2, 0, 1), (0, 4, 1), (0, 0, 0)] {
            assert_eq!(
                call::<(i32, i32), i32>(store, &instance, name, (a, b)),
                expected,
                "{name}({a}, {b})"
            );
        }
    }
    assert_eq!(call::<i32, i32>(store, &instance, "bits", 12), 1);
    assert_eq!(call::<i32, i32>(store, &instance, "bits", 4), 0);
}

#[test]
fn cheap_pure_right_operands_stay_branch_free() {
    let module = wasm! {
        struct Cell { value: i32 }

        #[export("digit")]
        fn digit(c: i32) -> i32 { return c >= 48 && c <= 57; }

        #[export("hex_letter")]
        fn hex_letter(c: i32) -> i32 {
            return (c >= 65 && c <= 70) || (c >= 97 && c <= 102);
        }

        #[export("flags")]
        fn flags(a: i32, b: i32) -> i32 { return a && b; }

        fn null_or_cell(value: anyref) -> i32 {
            return ref_test!(value, null) || ref_test!(value, Cell);
        }

        fn present(value: anyref, flag: i32) -> i32 {
            return flag && !ref_test!(value, null);
        }

        fn guarded(value: anyref) -> i32 {
            return ref_test!(value, Cell) && (value as Cell).value > 0;
        }
    };

    for name in ["digit", "hex_letter", "flags", "present"] {
        let function = module.get_function(name).unwrap();
        assert!(!contains_if(&function.body.borrow()), "{name} branches");
    }
    // A concrete `ref.test` and a cast are not evaluated unconditionally.
    for name in ["null_or_cell", "guarded"] {
        let function = module.get_function(name).unwrap();
        assert!(
            contains_if(&function.body.borrow()),
            "{name} does not branch"
        );
    }

    let (mut store, instance) = instantiate(&module);
    let store = &mut store;
    for (c, expected) in [(47, 0), (48, 1), (57, 1), (58, 0)] {
        assert_eq!(call::<i32, i32>(store, &instance, "digit", c), expected);
    }
    for (c, expected) in [
        (64, 0),
        (65, 1),
        (70, 1),
        (71, 0),
        (97, 1),
        (102, 1),
        (103, 0),
    ] {
        assert_eq!(
            call::<i32, i32>(store, &instance, "hex_letter", c),
            expected
        );
    }
    for (a, b, expected) in [(2, 4, 1), (2, 0, 0), (0, 4, 0)] {
        assert_eq!(
            call::<(i32, i32), i32>(store, &instance, "flags", (a, b)),
            expected
        );
    }
}
