//! Shared console and runtime linker for standalone target tests.
pub fn run(
    engine: &wasmtime::Engine,
    artifact: &ferroscript::Artifact,
    expected_imports: &[&str],
) -> anyhow::Result<String> {
    use wasmtime::{Caller, Linker, Module, Store};
    const CONSOLE: &str = "embedding_test_console";
    struct Embedder {
        state: ferroscript::embedding::State,
        console: Vec<u8>,
    }
    impl ferroscript::embedding::Host for Embedder {
        fn ferroscript(&self) -> &ferroscript::embedding::State {
            &self.state
        }
        fn ferroscript_mut(&mut self) -> &mut ferroscript::embedding::State {
            &mut self.state
        }
        fn runtime_charge(&mut self, _: usize) -> wasmtime::Result<()> {
            Ok(())
        }
    }
    let module = Module::new(engine, &artifact.wasm).unwrap();
    let mut linker = Linker::new(engine);
    ferroscript::embedding::link(&mut linker).unwrap();
    linker
        .func_wrap(
            CONSOLE,
            "fd_write",
            |mut caller: Caller<'_, Embedder>,
             _fd: i32,
             iovs: i32,
             count: i32,
             written: i32|
             -> wasmtime::Result<i32> {
                let memory = caller
                    .get_export("memory")
                    .and_then(|export| export.into_memory())
                    .unwrap();
                let (data, embedder) = memory.data_and_store_mut(&mut caller);
                let previous = embedder.console.len();
                let word =
                    |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
                for vector in 0..count as usize {
                    let at = iovs as usize + vector * 8;
                    embedder
                        .console
                        .extend_from_slice(&data[word(at)..][..word(at + 4)]);
                }
                let n = (embedder.console.len() - previous) as u32;
                data[written as usize..written as usize + 4].copy_from_slice(&n.to_le_bytes());
                Ok(0)
            },
        )
        .unwrap();
    // No WASI is left: every import but the console is a runtime import.
    let runtime: Vec<_> = module
        .imports()
        .filter(|import| import.module() != CONSOLE)
        .map(|import| format!("{} {}", import.module(), import.name()))
        .collect();
    assert!(
        runtime
            .iter()
            .all(|import| import.starts_with("ferroscript:")),
        "{runtime:?}"
    );
    for name in expected_imports {
        assert!(
            runtime.contains(&format!("ferroscript:js {name}")),
            "{runtime:?}"
        );
    }
    for wasi in ["_start", "main_loop", "wasi:cli/run@0.2.1#run"] {
        assert!(module.get_export(wasi).is_none(), "{wasi}");
    }
    let mut store = Store::new(
        engine,
        Embedder {
            state: ferroscript::embedding::State::default(),
            console: Vec::new(),
        },
    );
    ferroscript::configure_gc_heap(&mut store);
    let instance = linker.instantiate(&mut store, &module).unwrap();
    ferroscript::embedding::enable_shared_memory(&mut store, instance)?;
    ferroscript::embedding::set_shared_memory_can_block(&mut store, true);
    let run = instance
        .get_typed_func::<(), ()>(&mut store, "run")
        .unwrap();
    if let Err(error) = run.call(&mut store, ()) {
        let from = store.data().console.len();
        if let Some(ex) = store.take_pending_exception() {
            if let (Ok(value), Some(log)) = (
                ex.field(&mut store, 0),
                instance.get_func(&mut store, "log_exception"),
            ) {
                let _ = log.call(&mut store, &[value, wasmtime::Val::I32(10)], &mut []);
            }
        }
        anyhow::bail!(
            "{error:#}; exception {}",
            String::from_utf8_lossy(&store.data().console[from..])
        );
    }
    Ok(String::from_utf8(std::mem::take(
        &mut store.data_mut().console,
    ))?)
}
