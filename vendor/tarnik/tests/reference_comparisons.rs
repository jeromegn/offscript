use tarnik::wasm;
use wasmtime::{Config, Engine, Instance, Module, Store};

#[test]
fn reference_inequality_is_the_negation_of_equality() {
    let module = wasm! {
        struct Cell {
            value: i32,
        }

        #[export("compare")]
        fn compare(same: i32) -> i32 {
            let a: Cell = Cell { value: 1 };
            let b: Cell = Cell { value: 1 };
            if same { b = a; }
            let equal: i32 = a == b;
            let unequal: i32 = a != b;
            return equal * 2 + unequal;
        }
    };
    let mut config = Config::new();
    config.wasm_gc(true).wasm_function_references(true);
    let engine = Engine::new(&config).unwrap();
    let module = Module::new(&engine, module.to_string()).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    let compare = instance.get_typed_func::<i32, i32>(&mut store, "compare").unwrap();
    // The same reference: equal, not unequal; distinct ones: the reverse.
    assert_eq!(compare.call(&mut store, 1).unwrap(), 2);
    assert_eq!(compare.call(&mut store, 0).unwrap(), 1);
}
