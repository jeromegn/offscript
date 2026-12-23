# Stateful plugins in Rust

This experimental API is available from the source revision containing this guide.
Offscript v0.1.1 has the [lower-level embedding API](https://offscript.run/docs/hosts/).

Choose where compilation happens.

| API | Application | Dynamic JavaScript |
| --- | --- | --- |
| [Published](#publish-once-and-run-in-private-stores) | Compile ahead of time in a trusted build service | Metered interpreter, enabled by default |
| [Restricted](#meter-compilation-and-execution) | Check, compile and interpret inside metered Wasm stores | Disabled |
| [Native](#limits-for-the-native-sdk) | Compile directly in a trusted host | Optional native compilation |

The published and restricted APIs require the `sandbox-tier0` Cargo feature.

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

Create one `Server` per process for precompiled apps, or one `Runtime` if you
compile locally. Reuse one `Program` per source revision.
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

## Publish once and run in private stores

Use this path when app authors submit JavaScript or TypeScript ahead of time.
Your build service produces two artifacts. The runtime image is shared by
every app on the same build and target. Each app package includes its own
native code and JavaScript source. Both can be built before deployment.
Servers verify and load the images without compiling code or warming up
the app.

```rust
use offscript::sandbox::published::{PublicationKey, Runtime, Server};
use serde_json::json;

fn main() -> anyhow::Result<()> {
    offscript::with_guest_stack(|| {
        let key = PublicationKey::generate()?;

        // Build service, once per build and target
        let publisher = Runtime::new()?;
        let image = publisher.precompile(&key)?;

        // Once per app revision
        let package = publisher.publish(
            "function price(row) { const cost = row.cost; return eval(row.rule); }",
            &key,
        )?;

        // Serving process
        let server = Server::from_precompiled(&image, &key)?;
        drop(image);
        let program = server.load(&package, &key)?;
        drop(package);
        let mut cart = program.sandbox().build()?;
        let row = json!({"cost": 30, "rule": "cost + 12"});
        assert_eq!(cart.call("price", &row)?, 42);
        Ok(())
    })
}
```

Run the [complete example](../examples/published_sandbox.rs) with
`cargo run --release --features sandbox-tier0 --example published_sandbox`.
The example runs both phases in one process. Use separate processes in
production so the server never allocates the publisher's compiler metadata
or scratch buffers.

Use `publish_typescript` for checked TypeScript. Both publication methods
take a single classic script. The usual synchronous JSON bridge and
[execution limits](#execution-limits) apply from initialization onward.

### Share the runtime

`publisher.precompile(&key)` includes a compressed JavaScript compiler in
every authenticated runtime image. The server keeps it compressed until
an app first compiles dynamic code, even if that happens during initialization.
All apps on the server share the loaded compiler. Loading or waiting for
it counts toward the current turn's deadline. If deadlines are tight,
call `server.prepare_eval()?` at startup.

Call `Server::from_precompiled_with_capacity(&image, &key, capacity)` to set
the [admission limits](#choose-a-policy). Clones share one set of limits
and one copy of the code. Drop the input buffers after loading. During
startup, budget for both the serialized bytes and Wasmtime's native mappings.
Each sandbox adds its own heap and execution state.

### Protect the publication boundary

- Accept source from authors. Run checking and native compilation under
  external CPU and memory limits. Only platform-controlled code may
  authenticate the result. Native compilation runs outside the Wasm budgets.
- `generate()` makes a process-local key for this example. Separate services
  must restore the same dedicated 32-byte random secret from a trusted key
  store using `unsafe PublicationKey::from_trusted_bytes`. Anyone holding that
  key can authorize arbitrary native code. Never let app authors provide it.
- Bound runtime downloads by `PublicationKey::MAX_RUNTIME_BYTES` and app
  downloads by `PublicationKey::MAX_ARTIFACT_BYTES`. Pin the authorized
  digests for the runtime and each app revision in trusted deployment
  metadata to prevent substitution or rollback.
- Both loaders verify the HMAC, build and engine configuration before
  deserializing native code. App packages must also match the runtime ABI.
  Rebuild on incompatibility. Use the same Offscript build and compatible
  CPU settings on both sides. A live sandbox holds its program slot even
  after the last `Program` handle drops.

### Dynamic evaluation

Published sandboxes allow `eval` and function constructors by default.
To prevent an instance from executing strings as code, use
`program.sandbox().allow_eval(false).build()?`. This applies from the first
line of the app and leaves other instances unchanged.

Direct `eval` can read and update local variables. Indirect `eval` and
`new Function` use the sandbox's own global scope. Evaluated code has the
same restrictions on files, networks, imports and WebAssembly as the app.

Each new expression gets a fresh metered Wasm store running a JavaScript-only
compiler. The resulting Tier 0 bytecode runs in the caller's store.
Repeated source in the same context can reuse the linked bytecode with
fresh bindings. Generated code stays interpreted.
Unsupported constructs fail without native fallback, including
contextual `super()` and class private names that the interpreter cannot
resolve. Source strings must also convert to UTF-8. A lone UTF-16 surrogate
in the source is rejected. An ordinary syntax error can be caught in JavaScript.

For local development, `Runtime::load` runs apps in the publisher process.
Call `runtime.prepare_eval()?` before running a local app with short deadlines.
The publisher has to compile the built-in frontend once, which can take
longer than the default turn deadline. A precompiled server skips this build.

Use `eval_limits(EvalLimits { ... })` on the sandbox builder. These defaults
apply in addition to the surrounding turn's deadline and host-work budget.

| Budget | Default |
| --- | --- |
| Compiler invocations | 16 per turn, 256 over the store lifetime, including failed attempts |
| Cumulative compiler output and retained UTF-16 source | 4 MiB per store |
| Source and compiler output | 64 KiB input and 1 MiB output per invocation |
| Compiler resources | 128 MiB linear memory, 1 billion fuel, 4 MiB host work per invocation |
| Deadline | Earlier of the remaining turn deadline and the compiler's 10 s limit |

Linked bytecode and source needed for function reflection live until the store is dropped.
A compiler trap or hard budget error retires the affected instance. Capacity
limits apply independently to each runtime. Each active compiler uses its
own memory in addition to the executing sandbox's memory. Account separately
for native modules, runtime startup, Wasmtime, stacks and host allocations.

## Meter compilation and execution

The [discount rule](../examples/restricted_sandbox.rs) uses
`offscript::sandbox::restricted::Runtime` to limit the source size during
compilation and set a timeout for each call. Enable the `sandbox-tier0`
Cargo feature. You can also disable Cargo's default features.

```sh
cargo run --release --no-default-features --features sandbox-tier0 --example restricted_sandbox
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
| `memory_bytes` | 256 MiB | Compiler linear memory including initial pages. The embedded module starts at about 30 MiB and can grow to 512 MiB |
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
cargo run --release --no-default-features --features sandbox-tier0 --example restricted_fanout -- 100
cargo run --release --example sandbox_corpus -- --default-limits
cargo run --release --example sandbox_corpus
cargo run --release --example sandbox_corpus -- --allow-eval
cargo run --release --features sandbox-tier0 --example sandbox_corpus -- --tier0
cargo run --release --features sandbox-tier0 --example sandbox_corpus -- --published --default-limits
cargo run --release --features sandbox-tier0 --example sandbox_corpus -- --published eval
cargo run --release --features sandbox-tier0 --example sandbox_corpus -- --published --no-eval eval
```

The [native](../bench/probes/sandbox_fanout.rs) and
[restricted](../bench/probes/restricted_fanout.rs) probes verify balances across
independent stores and report process RSS on Linux. Compare fresh and cached
processes separately. The [corpus tool](../bench/probes/sandbox_corpus.rs) checks
each script in `tests/js` and compares its console bytes with any stdout fixture.
Use `--default-limits` to measure the SDK with its usual limits. Without this flag, the
tool raises the heap to 128 MiB, the deadline to ten seconds and the console
limit to 512 KiB to accommodate stress tests. Pass filename fragments to
select a subset. The tool exits nonzero on differences, including scripts
expecting capabilities omitted by this host. The native SDK disables eval
by default. Use `--allow-eval` only with trusted fixtures on that host.

The `--published` run builds one runtime image, loads it into a separate
`Server` in the same process, then publishes and verifies each fixture.
Eval is enabled by default. Pass `--no-eval` to disable it.
Without `--default-limits` it also raises fuel to one billion, host work to
32 MiB, the memory limits to 128 MiB per memory and 256 MiB total, and
dynamic compilation limits to 512 invocations and 16 MiB of cumulative data.
Use these larger budgets only for trusted stress tests.

The `--tier0` run always uses restricted defaults and rejects `--allow-eval`.
Its failures include APIs outside the restricted surface, resource limits
and interpreter differences. Inspect the individual failures before drawing
conclusions about compatibility.

To update the embedded modules, install the pinned toolchain's `wasm32-wasip1`
target and run `scripts/build-sandbox.sh` on the Linux development host.
Regenerate the script compiler, eval compiler and interpreter in
`src/sandbox/wasm/` together whenever a compiler, interpreter or dispatch
helper changes. Run `cargo test --lib --features sandbox-tier0 -- sandbox::`.
