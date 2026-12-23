use anyhow::{Context, Result, ensure};
use wasmtime::{Config, Engine, Linker, Memory, MemoryType, Module, Store};

// This intentionally keeps the two modules tiny. It checks the hard boundary
// properties needed by a future Offscript split, not Offscript's generated ABI.
const RUNTIME: &str = r#"
(module
  (type $Box (struct (field (mut i32))))
  (import "env" "memory" (memory 1))
  (tag $fault (export "fault") (param i32))
  (global $state (export "state") (mut i32) (i32.const 0))
  (func (export "touch") (param $box (ref $Box)) (result i32)
    global.get $state
    i32.const 1
    i32.add
    global.set $state
    local.get $box
    local.get $box
    struct.get $Box 0
    i32.const 1
    i32.add
    struct.set $Box 0
    local.get $box
    struct.get $Box 0)
  (func (export "fail")
    i32.const 77
    throw $fault)
  (export "memory" (memory 0)))
"#;

const TEST: &str = r#"
(module
  (type $Box (struct (field (mut i32))))
  (import "base" "fault" (tag $fault (param i32)))
  (import "base" "memory" (memory 1))
  (import "base" "state" (global $state (mut i32)))
  (import "base" "touch" (func $touch (param (ref $Box)) (result i32)))
  (import "base" "fail" (func $fail))
  (export "state" (global $state))
  (func (export "run") (result i32)
    ;; Prove test code and the base module share the same linear memory.
    i32.const 0
    i32.const 123
    i32.store
    ;; The returned field proves the GC object crossed modules and was mutated.
    i32.const 41
    struct.new $Box
    call $touch)
  (func (export "catch_fault") (result i32)
    (block $caught (result i32)
      (try_table (catch $fault $caught)
        call $fail)
      i32.const -1)))
"#;

fn main() -> Result<()> {
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_exceptions(true);
    let engine = Engine::new(&config).map_err(|e| anyhow::anyhow!("{e:#}"))?;
    // Compile each source once. The same base Module is instantiated into a
    // fresh Store for each test, matching the proposed isolation model.
    let runtime = Module::new(&engine, RUNTIME)
        .map_err(|e| anyhow::anyhow!("compile reusable runtime module: {e:#}"))?;
    let test = Module::new(&engine, TEST)
        .map_err(|e| anyhow::anyhow!("compile per-test module: {e:#}"))?;

    for case in 0..2 {
        let mut store = Store::new(&engine, ());
        let memory = Memory::new(&mut store, MemoryType::new(1, None))
            .map_err(|e| anyhow::anyhow!("create memory: {e:#}"))?;

        let mut runtime_linker = Linker::new(&engine);
        runtime_linker
            .define(&mut store, "env", "memory", memory.clone())
            .map_err(|e| anyhow::anyhow!("define runtime memory: {e:#}"))?;
        let runtime_instance = runtime_linker
            .instantiate(&mut store, &runtime)
            .map_err(|e| anyhow::anyhow!("instantiate fresh runtime: {e:#}"))?;

        let mut test_linker = Linker::new(&engine);
        test_linker
            .instance(&mut store, "base", runtime_instance)
            .map_err(|e| anyhow::anyhow!("link runtime instance: {e:#}"))?;
        let test_instance = test_linker
            .instantiate(&mut store, &test)
            .map_err(|e| anyhow::anyhow!("instantiate test against runtime: {e:#}"))?;

        let run = test_instance
            .get_typed_func::<(), i32>(&mut store, "run")
            .map_err(|e| anyhow::anyhow!("find run export: {e:#}"))?;
        let observed_object_field = run
            .call(&mut store, ())
            .map_err(|e| anyhow::anyhow!("call run export: {e:#}"))?;
        ensure!(
            observed_object_field == 42,
            "case {case}: GC object mutation mismatch"
        );
        let mut memory_bytes = [0; 4];
        memory
            .read(&store, 0, &mut memory_bytes)
            .map_err(|e| anyhow::anyhow!("read shared memory: {e}"))?;
        ensure!(
            u32::from_le_bytes(memory_bytes) == 123,
            "case {case}: shared memory mismatch"
        );
        let state = test_instance
            .get_global(&mut store, "state")
            .context("imported base global")?
            .get(&mut store)
            .i32()
            .context("base state must be i32")?;
        ensure!(
            state == 1,
            "case {case}: runtime state leaked or was not mutated"
        );
        let catch_fault = test_instance
            .get_typed_func::<(), i32>(&mut store, "catch_fault")
            .map_err(|e| anyhow::anyhow!("find catch_fault export: {e:#}"))?;
        let caught = catch_fault
            .call(&mut store, ())
            .map_err(|e| anyhow::anyhow!("call catch_fault export: {e:#}"))?;
        ensure!(
            caught == 77,
            "case {case}: imported exception tag did not cross modules"
        );
    }

    println!(
        "PASS: shared memory, GC reference, and exception tag cross modules; fresh base state per Store"
    );
    Ok(())
}
