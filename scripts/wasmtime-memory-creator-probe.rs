// Standalone probe against the project's pinned Wasmtime rlib.
// Linux with 4 KiB OS pages; see examples/http/allocator-comparison.md.
use std::sync::{Arc, Mutex};
use wasmtime::{Config, Engine, Instance, LinearMemory, MemoryCreator, MemoryType, Module, Store};
#[derive(Debug, Default)]
struct Probe(Mutex<Vec<(usize, Option<usize>, Option<usize>, usize)>>);
// No memory is returned: this only identifies which allocation paths invoke the hook.
unsafe impl MemoryCreator for Probe {
    fn new_memory(
        &self,
        _ty: MemoryType,
        min: usize,
        max: Option<usize>,
        reserved: Option<usize>,
        guard: usize,
    ) -> Result<Box<dyn LinearMemory>, String> {
        self.0.lock().unwrap().push((min, max, reserved, guard));
        Err("deliberate custom-memory probe rejection".into())
    }
}
fn main() -> wasmtime::Result<()> {
    for (name, wat) in [
        (
            "gc",
            "(module (type $s (struct (field i32))) (func (export \"run\") (result i32) i32.const 42 struct.new $s struct.get $s 0))",
        ),
        (
            "linear",
            "(module (memory 1) (func (export \"run\") (result i32) i32.const 42))",
        ),
    ] {
        let probe = Arc::new(Probe::default());
        let mut config = Config::new();
        config.with_host_memory(probe.clone());
        let engine = Engine::new(&config)?;
        let module = Module::new(&engine, wat)?;
        let mut store = Store::new(&engine, ());
        let result = Instance::new(&mut store, &module, &[]).and_then(|i| {
            i.get_typed_func::<(), i32>(&mut store, "run")?
                .call(&mut store, ())
        });
        assert!(result.is_err());
        let calls = probe.0.lock().unwrap();
        assert!(!calls.is_empty(), "hook not used for {name}");
        println!(
            "{name}: custom MemoryCreator invoked: {calls:?}; error={:#}",
            result.unwrap_err()
        );
    }
    Ok(())
}
