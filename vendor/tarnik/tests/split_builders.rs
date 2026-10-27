use tarnik::wasm;
use tarnik_ast::{WasmType, WatInstruction};

#[test]
fn multiple_generated_function_builders_preserve_their_bodies_and_order() {
    let module = wasm! {
        fn first() -> i32 { return 17; }
        fn second() -> i32 { return 23; }
    };
    let functions = module.functions();
    assert_eq!(
        functions
            .iter()
            .map(|function| function.name.as_str())
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    for (name, value) in [("first", 17), ("second", 23)] {
        let function = module.get_function(name).unwrap();
        assert_eq!(function.results, [WasmType::I32]);
        assert!(function
            .body
            .borrow()
            .contains(&WatInstruction::I32Const(value)));
    }

    // Separate macro invocations can coexist in the same Rust scope.
    let other = wasm! { fn third() -> i32 { return 31; } };
    assert!(other
        .get_function("third")
        .unwrap()
        .body
        .borrow()
        .contains(&WatInstruction::I32Const(31)));
}
