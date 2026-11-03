# Custom compilation targets

Status: on `agent/target-api`. `ferroscript::target` (`src/target.rs`) is the
public API for building a compilation target outside Ferroscript; the Bowser
app target (`src/browser/app.rs`, `native.rs`, `native_runtime.rs`, `ui.js`,
`host.d.ts`) is built on it alone and is to move into Bowser.

A target turns a program into a standalone Wasm module with imports and
exports of its own: no WASI, the target's host calls, its own entry points.
The ordinary outputs (whole programs, the runtime and its units, pages) are
not targets in this sense; their hosts follow `docs/host-contract.md`.

## Building one

Everything runs on a compiler thread. Inside it, a target checks TypeScript
(if it takes TypeScript), translates scripts, adds its own code, and finishes
the module:

```rust
use ferroscript::target::{self, Scripts};

let artifact = target::on_compiler_thread("my-target", |compiler| {
    // Checked TypeScript against the target's ambient declarations.
    let declarations = format!("{}\n{}", target::SCRIPT_DECLARATIONS, MY_DECLARATIONS);
    let checked = compiler.check_typescript(source, &declarations)?;
    let hints = checked.type_hints();
    let program = checked.javascript()?;

    // The runtime's JavaScript built-ins, the target's own scripts, the program.
    let [javascript, ecmascript, iterables, collections] = target::RUNTIME_PRELUDES;
    let sources = [javascript, ecmascript, iterables, collections, MY_SDK, &program, target::DRAIN_JOBS];
    let mut translation = compiler.translate(Scripts::new(&sources).hints(5, &hints))?;
    translation.install_runtime()?;
    translation.install_host_boundary("my_console_v1")?;
    install_my_imports_and_exports(translation.module());
    translation.embed_script_sources(&sources);
    translation.finish()
})?;
```

| Piece | What it does |
| --- | --- |
| `on_compiler_thread(name, work)` | A new thread with the compiler's 16 MiB stack and a TypeScript arena (1 MiB first chunk) freed when `work` returns. `work` gets a `Compiler`, which cannot leave the thread; only owned results (an `Artifact`, text) come back. |
| `Compiler::check_typescript(source, declarations)` | Strict TypeScript (ES2024 library, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, no suppression comments) against an ambient `.d.ts`. The result gives `javascript()`, `type_hints()` (guarded hints, `docs/typescript-hints.md`) or `with_checker(|file, checker| ...)` for a target that lowers TypeScript itself (`target::typescript` re-exports the checker types it needs). |
| `Compiler::translate(Scripts)` | Classic scripts, each parsed on its own, sharing one global scope. `Scripts` sets the hints, whether `setTimeout(...)` calls go straight to the runtime's timer queue (`direct_set_timeout`, on by default) and the `JavascriptOptions`, which `finish` uses too. |
| `Compiler::translate_without_scripts(options)` | The runtime alone, for a target that writes all of its code in WAT. |
| `Translation::install_runtime()` | The Wasm half of `RUNTIME_PRELUDES`; needed when they are translated. |
| `Translation::install_host_boundary(console_module)` | No WASI: `fd_write` comes from `console_module`, the other WASI imports trap and the WASI command exports go; plus the linear-memory string helpers (`$br_encode`, `$br_decode`, `$br_check`, `$br_memory`, `$br_root`, `$fs_http_log_value`). Page support uses the same boundary. Its doc comment states each helper's contract. |
| `Translation::embed_script_sources(sources)` | `Function.prototype.toString` from the module's own data instead of the host's process-wide registry (`script_source`). |
| `Translation::module()`, `target::wat` | The module syntax tree, to add imports, exports, globals, types and functions. `add_wat_function` and `wat_body` take WAT text and lay it out for the shared passes. `insert_string` places a deduplicated UTF-16 string for `$new_static_string`. |
| `Translation::finish()` | The shared passes and encoding, as for any whole program. `finish_with_text(edit)` lets the target edit the final WAT text first; it prints and parses the whole module, so only use it for code that is easier to write as text (the native UI subset does). |

Phase timings use `ferroscript::timings` (`capture`, `time`, `record`), which
also records the compiler's own phases.

## What target code depends on

The API keeps the compiler's internals private, but target code is WAT that
calls into the runtime, and the `wat` syntax tree and checker types are the
compiler's own. They change with Ferroscript, with no compatibility promise:
a target is built against one revision, as Bowser vendors one snapshot. The
app target's WAT uses these runtime names; a new target would likely use the
same:

- Calling convention of a JavaScript-callable function: parameters
  `(scope (ref $Scope), this anyref, arguments (ref $JSArgs), meta anyref)`,
  result `anyref`; `$get_arguments_element`, `$create_arguments_0`..`_2`,
  `$call_function`.
- Values: `$ToString`, `$ToInt32`, `$ToNumber`, `$new_number`,
  `$new_boolean`, `$new_static_string` (offset and length of UTF-16 data),
  `$fs_bigint_from_64_bits`, `$fs_dataview_bigint_bits`, `$strict_equal`,
  `$add`; the `$String` and `$Number` types.
- Objects and the global scope: `$create_object`, `$create_property_function`,
  `$set_property`, `$global_scope`, `$declare_variable`, `$get_variable`.
- Errors: `$JSException` (the tag), `$create_error`.
- Start-up and memory: `$install_globals` (then `$init` runs the scripts),
  `$cabi_realloc`.

## Checking that a target uses only the public API

`examples/app_target.rs` includes the app target's files as an example crate,
which sees only Ferroscript's public items:

```sh
scripts/agent-cargo.sh build --example app_target
target/test262/examples/app_target counter.ts counter.wasm
```

In the library, the same files name the crate `ferroscript::` (the crate root
declares `extern crate self as ferroscript`), and the unit test
`browser::tests::app_target_uses_only_the_public_api` rejects any `crate::`
path, private dependency or non-public `ferroscript::` path in them, so the
ordinary test run catches a regression without building the example.

## Linking a target's artifacts

`ferroscript::embedding::link` defines every runtime import a standalone
artifact declares (`ferroscript:js` Math with the CLI's musl port, clock and
randomness, `ferroscript:weak`, Temporal, Intl, and a `script_source` that
finds no text), generic over the embedder's store data through
`embedding::Host`. The host defines the target's own imports, its console
among them. `docs/host-contract.md`, "Standalone artifacts", has the details
and the Bowser app target's imports and exports.

## The Bowser app target and its move

`browser::compile_app` compiles JavaScript, checked TypeScript (with type
hints) or the native UI subset into a module with `bowser_app_v1` imports,
`bowser_console_v1` console output and the `app_*` lifecycle exports. Rewriting
it on this API changed none of its output: for the Bowser playground's
examples and the sources of its playground tests (twelve programs over the
three modes), the Wasm, the WAT and the recorded phase names were
byte-for-byte the same before and after, and so were an eager and a lazy page
(runtime and unit), whose boundary is now shared through the same function.
The out-of-tree example produces the same bytes too.

The plan is for a Bowser crate to own `app.rs`, `native.rs`,
`native_runtime.rs`, `ui.js` and `host.d.ts` and call `ferroscript::target`;
Ferroscript then removes them, `browser::{compile_app, checked_typescript,
compile, Mode, Compilation}`, the example and the guard test, and keeps page
support (`browser::page`, Trusted Types), the host boundary and this API.
