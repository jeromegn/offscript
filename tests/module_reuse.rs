use ferroscript::{compile_javascript, execute_javascript_module};
use wasmtime::{Config, Engine, Inlining, Instance, Module, Store};

#[test]
fn reused_modules_keep_guest_state_independent_across_inlining_modes() {
    let artifact = compile_javascript(
        "var counter = 1; function next() { return ++counter; } print(next()); try { throw new Error('caught'); } catch (e) { print(e.message); }",
    ).unwrap();
    for inlining in [Inlining::No, Inlining::Intrinsics, Inlining::Yes] {
        let mut config = Config::new();
        config
            .wasm_gc(true)
            .wasm_function_references(true)
            .wasm_exceptions(true)
            .compiler_inlining(inlining);
        let engine = Engine::new(&config).unwrap();
        let module = Module::new(&engine, &artifact.wasm).unwrap();
        for _ in 0..2 {
            assert_eq!(execute_javascript_module(&module).unwrap(), "2\ncaught\n");
        }
        // Compile concurrently on the same Engine, then reuse the earlier
        // module to catch dependence on recycled compiler scratch storage.
        let modules = std::thread::scope(|scope| {
            let handles: Vec<_> = [100, 200]
                .into_iter()
                .map(|base| {
                    let engine = &engine;
                    scope.spawn(move || {
                        let mut source = String::from("(module\n");
                        for i in 0..256 {
                            source.push_str(&format!(
                                "(func $f{i} (result i32) i32.const {})\n",
                                base + i
                            ));
                        }
                        source.push_str(
                            "(func (export \"run\") (result i32) call $f0 call $f255 i32.add))",
                        );
                        (Module::new(engine, source).unwrap(), base * 2 + 255)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect::<Vec<_>>()
        });
        for (compiled, expected) in modules {
            let mut store = Store::new(&engine, ());
            let instance = Instance::new(&mut store, &compiled, &[]).unwrap();
            assert_eq!(
                instance
                    .get_typed_func::<(), i32>(&mut store, "run")
                    .unwrap()
                    .call(&mut store, ())
                    .unwrap(),
                expected
            );
        }
        assert_eq!(execute_javascript_module(&module).unwrap(), "2\ncaught\n");
    }
}
