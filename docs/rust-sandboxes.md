# Stateful plugins in Rust

This experimental API is available from the source revision containing this guide.
Offscript v0.1.1 has the [lower-level embedding API](https://offscript.run/docs/hosts/).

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

## Set limits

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

## Exercise the host

```sh
cargo run --release --example sandbox_fanout -- 1000
cargo run --release --example sandbox_corpus -- --default-limits
cargo run --release --example sandbox_corpus
cargo run --release --example sandbox_corpus -- --allow-eval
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
