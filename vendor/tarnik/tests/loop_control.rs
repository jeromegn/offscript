use tarnik::wasm;
use wasmtime::{Engine, Module, Store};

fn run_i32(module: &wasmtime::Module, name: &str) -> i32 {
    let mut store = Store::new(module.engine(), ());
    let instance = wasmtime::Instance::new(&mut store, module, &[]).unwrap();
    instance
        .get_typed_func::<(), i32>(&mut store, name)
        .unwrap()
        .call(&mut store, ())
        .unwrap()
}

#[test]
fn nested_if_break_and_continue_target_the_nearest_while_loop() {
    let module = wasm! {
        #[export("while_case")]
        fn while_case() -> i32 {
            let mut outer: i32 = 0;
            let mut total: i32 = 0;
            while outer < 3 {
                outer += 1;
                let mut inner: i32 = 0;
                while inner < 4 {
                    inner += 1;
                    if inner == 2 { continue; }
                    if inner == 3 { break; }
                    total += 1;
                }
            }
            return total;
        }
    };

    let engine = Engine::default();
    let module = Module::new(&engine, module.to_string()).unwrap();
    assert_eq!(run_i32(&module, "while_case"), 3);
}

#[test]
fn for_continue_runs_increment_and_break_exits_only_the_for_loop() {
    let module = wasm! {
        type Items = [mut i32];

        #[export("for_case")]
        fn for_case() -> i32 {
            let items: Items = [0, 1, 2, 3, 4];
            let mut total: i32 = 0;
            for item in items {
                if item == 1 { continue; }
                if item == 4 { break; }
                total += item;
            }
            return total;
        }

        #[export("nested_case")]
        fn nested_case() -> i32 {
            let mut outer: i32 = 0;
            let mut total: i32 = 0;
            while outer < 2 {
                outer += 1;
                let items: Items = [0, 1, 2];
                for item in items {
                    if item == 1 { continue; }
                    if item == 2 { break; }
                    total += 1;
                }
            }
            return total;
        }

        #[export("deep_break_case")]
        fn deep_break_case() -> i32 {
            let mut i: i32 = 0;
            let mut total: i32 = 0;
            while i < 5 {
                i += 1;
                if i == 2 {
                    if i == 2 { break; }
                }
                total += 1;
            }
            return total;
        }

        #[export("bare_break_case")]
        fn bare_break_case() -> i32 {
            while 1 { break; }
            return 7;
        }
    };

    let engine = Engine::default();
    let module = Module::new(&engine, module.to_string()).unwrap();
    assert_eq!(run_i32(&module, "for_case"), 5);
    assert_eq!(run_i32(&module, "nested_case"), 2);
    assert_eq!(run_i32(&module, "deep_break_case"), 1);
    assert_eq!(run_i32(&module, "bare_break_case"), 7);
}
