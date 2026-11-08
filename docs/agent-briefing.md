# Agent briefing

Read this, `AGENTS.md` and `docs/agent-workflow.md` before starting a lane.

## How a script becomes Wasm

1. `vendor/oxc_parser` parses the source. Oxc semantic analysis supplies
   binding facts for the engine-owned function catalog and tiered bytecode.
2. `vendor/jawsm/src/oxc.rs` (`WasmTranslator`) lowers native syntax to a Wasm GC
   module in the tarnik AST (`vendor/tarnik-ast`). Generators, async functions
   and `await` are later rewritten by the transformers beside it
   (`generator_functions_transformer.rs`, `async_functions_transformer.rs`, ...);
   `finally.rs` lowers completion-preserving cleanup.
3. The runtime is in the same module. Most of it is the `wasm!` DSL in
   `vendor/jawsm/src/wasm.rs`: functions such as
   `fn String_trim(scope: Scope, this: anyref, arguments: JSArgs, meta: anyref) -> anyref`,
   registered on their objects with `set_property(object, data!("trim"), Property { ... })`
   in the install code near the end of the file (`install_globals`). Some
   built-ins are JavaScript prelude compiled with every program:
   `vendor/jawsm/prepend.js`, `src/javascript.js` (for example `Date`),
   `src/iterables.js`, `src/collections.js` (`Map`, `Set`) and
   `src/ecmascript/*.js`. A few helpers are raw WAT generated in
   `src/ecmascript/*.rs`.
4. `src/backend.rs` runs module-wide passes: hoisting, the binding optimizer
   (`src/bindings.rs`), numeric locals (`src/numeric_locals.rs`) and others,
   then emits WAT and encodes Wasm. Wasmtime runs it with the host imports in
   `src/host.rs`.

To find a built-in, search for its property name as a quoted string, for
example `grep -n '"padEnd"' vendor/jawsm/src/wasm.rs src/*.js src/ecmascript/*`.
Errors thrown by the runtime use `create_error(data!("TypeError"), ...)` or
`throw!(JSException, ...)`.

## Loop

```sh
scripts/agent-cargo.sh build --bin ferroscript          # ~6 s after a runtime edit
scripts/agent-test262.sh --path built-ins/Array/prototype/flat
python3 scripts/test262-clusters.py target/test262-agent/<run>   # failures by cause
target/test262/ferroscript run /tmp/case.js              # reproduce a reduced case
```

Each report's `results.jsonl` row has `status`, and for thrown errors
`outcome.error_type` and `outcome.message`. A Test262 source and its harness
includes are under `target/tools/test262-*/test` and `harness`. Read the
test, read the specification steps it checks, fix the cause, and confirm the
whole directory, not only the one file. `--batch-size 1` isolates a case
whose batch fails to compile.

## Rules for a mergeable branch

- Commit on your branch with a short imperative subject that says what
  changed, as in `git log`; explain the cause and measured effect in the body.
  End each commit message with the `Co-Authored-By` line from your
  instructions, if you were given one.
- Add a regression as `tests/js/NAME.js` that throws when the behavior is
  wrong (optionally with an exact `NAME.stdout`). Do not add `tests/*.rs`.
- Before handing back: build, run `scripts/agent-cargo.sh test --test js_regressions`,
  rerun your Test262 directories once with `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`,
  and run `scripts/agents.py check --path .`.
- The merge queue rejects a branch if any currently passing Test262 variant in
  the stratified sample or your directories stops passing, if the performance
  gate fails, or if it touches protected files. Keep changes focused on your
  lane; another agent owns each other area, so avoid reformatting or
  reorganizing code you do not need to change.
