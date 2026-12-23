# Stateful plugins in Rust

This experimental API is available from the source revision containing this guide.
Offscript v0.1.1 has the [lower-level embedding API](https://offscript.run/docs/hosts/).

Use the [metered compiler and interpreter](#meter-compilation-and-execution)
for a smaller host surface and separate compilation budgets. The native SDK
below compiles scripts outside the execution budget.

A host can compile a script once and give each user a fresh copy of its globals.
The host decides which JSON data crosses the boundary. This example normalizes
a title and numbers rows independently for each user.

```rust
use offscript::sandbox::Runtime;
use serde_json::json;

fn main() -> anyhow::Result<()> {
    offscript::with_guest_stack(|| {
        let runtime = Runtime::new()?;
        let program = runtime.compile_typescript(r#"
            let count = 0;
            function transform(row: {title: string}) {
                return {title: row.title.trim(), index: ++count};
            }
        "#)?;
        let mut a = program.sandbox().build()?;
        let mut b = program.sandbox().build()?;
        let row = json!({"title": " Earth "});
        assert_eq!(a.call("transform", &row)?, json!({"title":"Earth","index":1}));
        assert_eq!(a.call("transform", &row)?["index"], 2);
        assert_eq!(b.call("transform", &row)?["index"], 1);
        Ok(())
    })
}
```

Run `cargo run --release --example sandbox` from the checkout. See the
[example](../examples/sandbox.rs) for the full program. Use `runtime.compile(source)`
for JavaScript. TypeScript checking happens once at compile time. Validate the
actual argument and result shapes in your application. JSON numbers have
JavaScript number precision.

## Keep the runtime alive

Create one `Runtime` for the process and one `Program` per source revision.
Run initialization and calls on threads with enough stack. Wrap the host loop
once with `with_guest_stack`, or use `guest_thread_builder` for a worker pool.
Each sandbox owns a Wasmtime store. Calls on one sandbox are sequential.
Different stores can run concurrently. Drop the sandbox to release its state.

Use a single script with global function declarations. The host passes one
argument and expects one synchronous JSON result. Promises, cycles and
`undefined` produce errors. Normal JavaScript exceptions leave the instance
usable. State changes before the exception persist. After a timeout, trap or
oversized output, `is_retired()` tells you to build a fresh sandbox.

## Limits for the native SDK

```rust
let mut sandbox = program.sandbox()
    .gc_heap_limit(8 << 20)
    .timeout(std::time::Duration::from_millis(250))
    .console_limit(4096)
    .build()?;
```

| Resource | Default |
| --- | --- |
| GC heap | 4 MiB per store, minimum 2 MiB |
| Deadline | One second for initialization and each subsequent call, checked at 5 ms intervals |
| Console | First 16 KiB of combined stdout and stderr per turn, available through `output()` |
| JSON message | 16,384 UTF-16 code units each for the name, serialized argument and serialized result |
| Guest linear memory | Eight memory slots including the runtime, each limited to the larger of 64 MiB and the configured GC heap limit |
| Guest execution | 1,000 nested calls and 1,024 jobs per microtask checkpoint |

The GC heap and each linear memory have separate budgets. Large buffers can
fall back to the GC heap when a linear memory cannot grow. The regex engine
uses its own linear memory. If a guest hits an `unreachable` trap after the
host denied growth in the same turn, the error includes the last requested
size and the per-memory limit. A denial alone leaves the sandbox usable.

The synchronous host has no file, network, Node.js, timer, shared buffer or
module loading hooks. It denies guest WebAssembly compilation. Trusted
applications can opt into JavaScript `eval` and function constructors with
`allow_eval(true)`. This permits additional compilation during a call.

**Use a separate, resource-limited process for untrusted source.** Checking and
compiling a program happen outside the guest deadline. The deadline interrupts
Wasm at checkpoints and cannot preempt native host functions. Native code,
compiler memory, stacks and host allocations count toward process memory
separately. Bound how many programs and stores your application retains.
Read the [security model](security.md) before exposing an embedding service.

## Meter compilation and execution

Enable the `sandbox-tier0` Cargo feature and import
`offscript::sandbox::restricted::Runtime` to run the example above with
a narrower host. You can also disable Cargo's default features. See the
[complete example](../examples/restricted_sandbox.rs).

```sh
cargo run --release --no-default-features --features sandbox-tier0 --example restricted_sandbox -- 100
```

Create one runtime at service startup. Wasmtime compiles two fixed, embedded
Wasm modules once. For each submission, a fresh compiler store parses the
script, checks types for TypeScript and emits Tier 0 bytecode. The host checks
the output layout and discards the compiler store. Each sandbox gets its own
copy of the bytecode in the interpreter's private memory. Hot functions stay
interpreted. There is no fallback to native compilation of user code.

The source, bytecode and interpreter all stay in your process. The compiler
has in-memory streams, an empty environment, a fixed clock and a private
random seed for hash tables. The interpreter exposes bounded console output,
math, weak references and access to its own source text. It uses UTC,
`Date.now() === 0` and a repeatable `Math.random()` sequence per program.
Do not use that sequence for secrets. There are no host stack traces, live
clocks, timers, files, sockets, shared buffers, Node.js, WebAssembly, dynamic
imports or `allow_eval` switch. Code requiring host Intl or time zone data
can fail. Unknown module imports prevent startup.

### Choose a policy

Choose limits in trusted host code. This example admits two compilations
and eight simultaneous turns across all clones of the runtime.

```rust
use offscript::sandbox::restricted::{Capacity, CompileLimits, ExecutionLimits, Runtime};
use std::time::Duration;

let runtime = Runtime::with_capacity(Capacity {
    compilers: 2, programs: 64, sandboxes: 100, turns: 8,
})?;
let program = runtime.compile_typescript_with_limits(
    "function price(cents: number) { return cents / 100; }",
    &CompileLimits { source_bytes: 32 << 10, ..Default::default() },
)?;
let mut sandbox = program.sandbox().limits(ExecutionLimits {
    timeout: Duration::from_millis(250),
    console_bytes: 0,
    message_units: 1024,
    ..Default::default()
}).build()?;
assert_eq!(sandbox.call("price", &serde_json::json!(125))?, 1.25);
```

Capacity defaults to 2 simultaneous compilers, 256 live programs, 1,024
live sandboxes and 16 simultaneous execution turns. Full pools reject new
work immediately. A compilation reserves a program slot until it fails or
the last program handle drops. A running sandbox keeps its own source
reference and can outlive its program. A retired store frees its slot.
Separate runtimes have separate pools.

### Compilation limits

`compile` and `compile_typescript` use these defaults. Pass `&CompileLimits`
to the corresponding `_with_limits` method to override them per submission.

| Field | Default | What counts |
| --- | --- | --- |
| `source_bytes` | 256 KiB | UTF-8 input, checked before copying |
| `memory_bytes` | 256 MiB | Compiler linear memory including initial pages. The embedded module starts at 29.75 MiB and can grow to 512 MiB |
| `fuel` | 20 billion | Wasmtime fuel for the whole frontend, including type checking |
| `timeout` | 10 s | Compiler store deadline |
| `bytecode_bytes` | 4 MiB | Entire emitted record including header, names and JavaScript source |
| `diagnostic_bytes` | 16 KiB | Compiler stderr. Exceeding the cap fails the compilation |
| `host_bytes` | 16 MiB | Compiler transfers including the runtime name table, input, output, I/O metadata and random bytes |

### Execution limits

Each `build()` and each `call()` starts a new turn. Storage limits apply
across turns. Pass `ExecutionLimits` to the builder's `limits` method.

| Field | Default | Scope |
| --- | --- | --- |
| `gc_heap_bytes` | 4 MiB | GC heap per store, minimum 2 MiB |
| `memory_bytes` | 32 MiB | Each linear memory and the GC heap |
| `total_memory_bytes` | 64 MiB | All linear memories and GC reservations in the store, including initial allocations and bytecode |
| `table_elements` | 100,000 | Total Wasm table entries per store |
| `weak_records` | 16,384 | Guards and weak table registrations over the store lifetime, plus live or pending collection notices. Delivery releases a notice slot |
| `fuel` | 100 million | Wasmtime fuel per turn |
| `timeout` | 1 s | Per-turn deadline |
| `host_bytes` | 1 MiB | Per-turn host work. Includes input bytes, UTF-16 output bytes, console writes and metadata, source access and explicit GC charged by heap capacity. Fixed-cost helpers charge one unit |
| `console_bytes` | 16 KiB | Combined stdout and stderr retained per turn. Zero discards output. Truncated writes still use host work |
| `message_units` | 16,384 | UTF-16 units each for the name, serialized argument and result. JSON allows 127 nested containers |
| `call_depth` | 128 | Nested JavaScript calls, configurable from 1 to 256. Deep calls can hit the 512 KiB Wasm stack first |
| `microtasks` | 1,024 | Jobs per microtask checkpoint |

Inspect `memory_bytes()` for guest reservations and `host_bytes()` and
`fuel_consumed()` for the latest live turn. Match
`error.downcast_ref::<LimitError>()` to handle a reported limit. Treat
compiler diagnostics, console bytes and guest errors as untrusted text.
An oversized argument never enters the guest. A JavaScript depth error
can be caught. A trap, a failed result transfer or malformed JSON retires
the store. Check `is_retired()` before retrying. Memory growth can also
fail inside Wasm and the guest may recover.

### Size the host

Fuel measures Wasm operations. Deadlines use a shared 5 ms
epoch clock and cannot preempt native host work. They exclude initial
runtime construction and host-side JSON processing. Keep queues and request
bodies bounded before constructing a Rust `Value`. Include worker stacks,
compiler peaks, native code, shared module data, retained sources, host
buffers, collector metadata and allocator overhead in the process budget.
`memory_bytes()` reports guest reservations. Measure process RSS separately.

This mode is experimental. It does not contain a native runtime failure,
process-wide allocation failure or a side channel between workloads.
Keep a process boundary when your threat model requires those protections.
See the [security model](security.md).

## Exercise the host

```sh
cargo run --release --example sandbox_fanout -- 1000
cargo run --release --example sandbox_corpus -- --default-limits
cargo run --release --example sandbox_corpus
cargo run --release --example sandbox_corpus -- --allow-eval
cargo run --release --features sandbox-tier0 --example sandbox_corpus -- --tier0
```

The [fanout example](../examples/sandbox_fanout.rs) verifies balances across
independent stores and reports process RSS on Linux. Compare fresh and cached
processes separately. The [corpus tool](../examples/sandbox_corpus.rs) checks
each script in `tests/js` and compares its console bytes with any stdout fixture.
Use `--default-limits` to measure the SDK with its usual limits. Without this flag, the
tool raises the heap to 128 MiB, the deadline to ten seconds and the console
limit to 512 KiB to accommodate stress tests. Combine either configuration
with `--allow-eval` or pass filename fragments to select a subset. It exits nonzero
on differences, including scripts expecting capabilities omitted by this host.
The opt-in run uses only the repository's trusted fixtures.

The `--tier0` run always uses restricted defaults and rejects `--allow-eval`.
Its failures include APIs outside the restricted surface, resource limits
and interpreter differences. Inspect the individual failures before drawing
conclusions about compatibility.

To update the embedded modules, install the pinned toolchain's `wasm32-wasip1`
target and run `scripts/build-sandbox.sh` on the Linux development host.
Regenerate both files in `src/sandbox/wasm/` together whenever the compiler,
interpreter or dispatch helper changes. Run
`cargo test --lib --features sandbox-tier0 -- sandbox::` against the new pair.
