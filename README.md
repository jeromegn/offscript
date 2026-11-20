# Ferroscript

A working proof of concept for compiling a checked subset of TypeScript directly
to WebAssembly. Proven numbers use `f64`; immutable records stay native across
typed calls and in append-only collections. Temporary local records can be
replaced with saved field values, while records exposed to generic code use
JAWSM's existing object representation. Fixed `Float64Array` buffers also lower
to native GC arrays, with statically proven indexed reads and writes. Strings and output still use JAWSM's
runtime. A native path without scalar replacement is retained for comparison.

The frontend is the Rust `tsrs` port of **TypeScript 7.1.0-beta**. Execution is
embedded in Rust with **Wasmtime 50.0.0**, using Wasm GC and standard exception
handling. Neither Node nor a JavaScript interpreter is involved in Ferroscript
compilation or execution. Optional QuickJS and Deno/V8 benchmarks provide external
JavaScript-engine references.

The performance target is **faster execution than QuickJS on the intended
embedded workloads**, while preserving strict static checks and Rust embedding.
Deno/V8 remains a useful upper reference; matching its throughput is not a goal.
Startup latency, memory use, and host-call overhead also matter for embedding and
need separate measurements. The current warm-throughput results do not establish
those costs.

## General CLI

Build the application CLI, including HTTP support:

```sh
./scripts/cargo.sh build --locked --release --features http --bin ferroscript
target/release/ferroscript --help
target/release/ferroscript run examples/hybrid.ts
target/release/ferroscript compile examples/hybrid.ts -o target/hybrid.wasm
target/release/ferroscript run target/hybrid.wasm
target/release/ferroscript run application.ts --mode js
target/release/ferroscript serve examples/http/hello.ts --mode js --listen 127.0.0.1:8000
target/release/ferroscript compile examples/http/hello.ts --mode js --runtime http -o target/hello.wasm
target/release/ferroscript serve target/hello.wasm --workers 2
target/release/ferroscript repl
target/release/ferroscript repl --lang ts --mode js
```

`run` and `serve` accept source directly; compilation beforehand is optional.
`run` of a JavaScript-mode program (`.js`, `.mjs`, `.ts --mode js`) links it
against a separately compiled runtime that this executable builds once and
caches, natively compiled, under `$FERROSCRIPT_CACHE_DIR`,
`$XDG_CACHE_HOME/ferroscript` or `~/.cache/ferroscript` (a private 0700
directory; entries are keyed by the executable build and its options, so
another build never reuses them and replaces those of older builds of the same
executable, and an unusable directory only costs the cache).
`print(1)` then starts in about 0.1 s instead of several seconds and 1 GB.
The cache also keeps each `.js` script's compiled unit and native code by its
text (bounded to 512 MiB, least recently used first), and running any `.wasm`
keeps its native code, so running an unchanged program again maps its native
code instead of compiling anything (`docs/lazy-compilation.md`). Keys are
SHA-256 hashes of the scripts' text. `run a.js --inline b.js c.js` runs
several scripts as one page, in order: each external script is compiled and
cached as its own unit, linked largest first before any script runs, so
another page that shares a script (as every YouTube video page shares
`base.js`) reuses its unit; `--inline` ones are compiled when their turn
comes, each script is hoisted on its own, and an uncaught exception in one
is reported while the next still runs. Native TypeScript runs also reuse
compiled code by source text, in a separate cache domain from checked JS;
unchanged sources skip TypeScript checking, lowering and Wasmtime compilation.
Native runs use an existing whole-module cache entry or a ready shared runtime,
including runtimes prepared with `ferroscript precompile`. With an empty runtime
cache, they compile whole to avoid building the larger shared runtime for one
source. `run --link runtime` explicitly prepares or uses the shared runtime.
`run --link whole` compiles the whole program instead; HTTP programs always
link whole. `compile` writes validated core Wasm without
executing the application, whole by default; `compile --link runtime` emits a
small unit that only this executable can run. Loading
`.wasm` still involves Wasmtime machine-code compilation. These files use
Ferroscript host imports and Wasm GC; they are not standalone WASI components.
No untrusted native `.cwasm` deserialization is exposed by this CLI.

| Input / mode | Compilation |
| --- | --- |
| `.ts` (default), or `--mode native` | Strict native subset, including bounds/representation proofs and scalar replacement |
| `.ts --mode js` | Strict TypeScript 7 checking, then JavaScript emission and the optimized generic Wasm backend |
| `.js` | Optimized generic Wasm backend |
| `eval` / `Function` constructors in the generic runtime | Tier 0 first, with hot functions promoted to native code |
| `.wasm` | Execute an existing Ferroscript script or HTTP artifact |

Ordinary scripts keep their eager compilation policy. Use `run --no-eval-tier0`
or `FERROSCRIPT_EVAL_TIER0=0` for eager native dynamic code; `--eval-tier0`
explicitly selects interpreter-first dynamic code. See [dynamic-code policy](docs/eval-tier0-policy.md)
for embedding controls and promotion thresholds.

Native rejection never silently selects the generic backend. Checked JavaScript
mode supports more TypeScript syntax and includes declarations for our HTTP APIs,
but does not inherit the native subset's stronger proofs: TypeScript assertions,
`any`, and TypeScript's own soundness limitations still apply. The runtime remains
an incomplete JavaScript implementation; passing the checker does not establish
runtime API support. Native mode accepts single scripts. The generic mode also
accepts local modules, as described below; package loading, Node compatibility,
and a full browser platform remain unsupported. Use `--lang ts` or `--lang js`
for source files with another extension.

`serve` and `compile --runtime http` need the `http` Cargo feature. HTTP TypeScript
requires `--mode js`; the native compiler does not yet lower those APIs. The
general CLI defaults to a **4 MiB initial GC heap** for `run` and `repl` (2 MiB
for `serve`), adjustable with `--gc-heap-mib`; this is not a memory cap. Existing library/benchmark defaults stay
at 8 MiB. `run --fuel N` optionally bounds guest execution. Server timeouts and
concurrency can be set with `--timeout-ms`, `--max-requests`, and `--workers`.
The existing `ferroscript-http` diagnostic tool retains isolated compiler-process
measurements and the QuickJS comparison options.

### Local modules

JavaScript files and TypeScript files with `--mode js` can use static relative
imports and exports. For example, this HTTP application separates its handler,
response construction, and timer helper into four files:

```sh
target/release/ferroscript serve examples/http/modules/main.ts --mode js
target/release/ferroscript compile examples/http/modules/main.ts --mode js --runtime http -o target/server.wasm
target/release/ferroscript serve target/server.wasm
```

The compiler loads a closed dependency graph, checks TypeScript across files,
and bundles the emitted code into one Wasm artifact. Source files are not needed
to run that artifact. Module initialization and imported calls execute in Wasm;
there is no host module loader or additional Rust crossing for imports. Plain
JavaScript is checked for syntax and invalid module links, without requiring TS
annotations or imposing TS's general type rules.

Supported forms include named/default imports and exports, side-effect imports,
named/star re-exports, and type-only imports/exports. Each runtime dependency is
initialized once, before its importer's body, with live imported bindings and
separate module scopes. Canonical paths deduplicate symlink aliases. Type-only
dependencies are checked but not initialized. TypeScript's normal import/type
elision applies; use a side-effect import when initialization is required.

Script programs (`run`, `compile`) emit ES modules that run on the runtime's
native module records, so they also support runtime dependency cycles (with
the specification's evaluation order and uninitialized-binding errors),
namespace imports (`import * as ns`) and re-exports (`export * as ns`),
top-level await, `import.meta.url` (the module's `file:` URL at compile time)
and `import()`. A string-literal `import()` specifier joins the checked graph;
any other specifier resolves at run time among the graph's modules. A classic
script (no imports or exports) stays a script and cannot call `import()`.

Paths must start with `./` or `../`. Explicit `.ts` and `.js` paths select existing
files exactly; a missing `.js` file may resolve to its `.ts` source. Extensionless
paths look for `.ts`, `.js`, `/index.ts`, and `/index.js`; multiple matches are an
error rather than an implicit preference. Resolution is shared by checking and
bundling, so the checker cannot validate a different file than the runtime uses.
Compilation refuses to overwrite any input, including dependencies.

HTTP programs still bundle modules as CommonJS, which rejects runtime
dependency cycles, namespace imports and re-exports, dynamic imports,
top-level await and `import.meta`. Both reject import attributes (`.mjs` and `--module` graphs, which
skip the TypeScript front end, support JSON modules; see `docs/modules.md`),
`import()` type queries, CommonJS source,
namespace declarations, and triple-slash references. Type-only cycles are
allowed. Bare/npm/URL imports and `tsconfig` path aliases are not implemented. Module-level `arguments`, direct
`eval`, and bindings/references using `require`, `exports`, `__createBinding`,
`__exportStar`, or the `__ferroscript_bundle_` prefix are reserved; ordinary object
properties with those names remain usable. The existing runtime's JavaScript
coverage limits still apply.

Native TypeScript stays the default and does not silently switch to this path.
Native linking across files and REPL imports are not implemented yet. Embedders
can call `modules::bundle_native` and compile its graph with
`module_bundle::compile_graph`, or call `modules::bundle_file` and pass its
JavaScript to the existing script or HTTP compiler; the source-string compiler
APIs do not read dependencies.

The initial REPL shares live GC state, memory, exception tags, and closures across
separately compiled cells. Earlier cells are **never replayed**. Expressions print
their result; `.begin` / `.end` groups multiline entries, `.clear` discards an
unfinished entry, `.reset` discards the session, and `.exit` exits. JavaScript also
continues entries when the parser reports an unexpected end of input. Checked TS
mode rechecks the accumulated source but executes only the newly emitted cell;
it rejects emission changes to earlier cells. Native-subset REPL compilation is
not implemented. This is a synchronous REPL: no HTTP, timers, async functions,
generators, or top-level await. Each entry has a 100-million-unit fuel budget.
Failed execution can leave partial mutations, as in ordinary interactive
evaluation; syntax/type errors do not execute. Piped sessions return a nonzero
status if any entry failed, while still accepting subsequent entries.

Each REPL cell currently retains its own compiled module, including runtime code,
until `.reset`/exit. Compilation latency and growing code memory make this an
initial developer REPL, not a long-lived hot-reload service. Module-local table
and binding optimizations are disabled there to preserve cross-cell closures;
normal `run` / `serve` keep their existing optimization passes.

## JAWSM ownership

`vendor/jawsm` is **our maintained fork**, not an untouched upstream dependency.
The manifest records upstream revision
`6b3dd22479e7bb3cec102b42d2c2c44b0a9b8666` and patches it to that local directory.
All builds use the local source. See [the fork notes](vendor/jawsm/README.md).

At the CLI milestone, the fork differs from that revision in three Rust files
(1,525 added / 652 removed lines), plus two prelude lines. Before the CLI additions,
Ferroscript had about 14,800 Rust/JS source lines and JAWSM about 16,100. Line counts
describe the split, not a percentage of functionality or authorship.

JAWSM supplies the general JavaScript-to-Wasm translator and core object, scope,
function, and primitive runtime. Ferroscript owns TS7 checking/native lowering,
most newer optimization passes, Wasmtime hosting, HTTP and async integration,
newer guest libraries, the CLI, and benchmarks. The fork contains substantial
correctness and runtime fast-path changes on which those features depend.
`vendor/` records provenance and a crate boundary; it does not mean that this code
is maintained elsewhere or can safely be replaced by upstream unchanged.

## Vendored crate patch records

Seven crates currently carry cumulative patches and SHA-256 provenance manifests.
They are `cranelift-codegen`, `cranelift-frontend`, `reqwest`, `rquickjs-sys`,
`wasmtime`, `wasmtime-environ`, and `wasmtime-internal-cranelift`.

The replay check requires a Git checkout, Git, Python 3.12 or newer, and each
pinned crates.io `.crate` archive. It looks in Cargo's registry cache at
`${CARGO_HOME:-$HOME/.cargo}/registry/cache/*/`. The published archives can
come from an existing Cargo cache or an offline build bundle. Set
`FERROSCRIPT_VENDOR_ARCHIVES` to a directory containing the `.crate` files
if they are staged separately. Path dependencies can build without populating
these archive entries, so provision them before running the checks offline.
A missing archive is an error. The checker makes no network requests.

1. Edit the vendored files under `vendor/CRATE`. Stage any new files with
   `git add` so the tool includes them in the record.
2. Run `python3 scripts/vendor-records.py regenerate CRATE`, replacing `CRATE`
   with the directory name under `vendor/`. The command rebuilds the cumulative
   patch if needed, verifies the replay, and refreshes the manifest's file
   lists and hashes. Review the patch and manifest alongside the source changes.
3. Run `python3 scripts/vendor-records.py check` and commit the source,
   patch and manifest together. The existing CLI test suite runs this check
   automatically.

Replay applies each tracked patch from the root of the unpacked archive with
`git apply`. It checks the archive and patch digests, the full tracked file
set and file contents, and the manifest's hashes and change lists. The patch,
its manifest, and Cargo's `.cargo-ok` cache stamp sit outside the file set
the patch reproduces. Replaying all seven crates and 1,005 files took about
0.5 seconds on the landing host.

## Run the comparison

Install the Rust 1.99.0 toolchain specified in `rust-toolchain.toml`, then:

```sh
cargo run --locked -- examples/hybrid.ts target/demo
cargo test --locked
```

If Nix puts an older Rust compiler ahead of rustup, use the included wrapper:

```sh
./scripts/cargo.sh run --locked -- examples/hybrid.ts target/demo
./scripts/cargo.sh test --locked
```

The first build downloads the pinned Git dependencies and builds the TypeScript
checker, JAWSM, and Wasmtime. Subsequent runs reuse Cargo's build artifacts.

The demo is:

```ts
function multiplyAdd(value: number, scale: number, offset: number): number {
    const scaled = value * scale;
    return scaled + offset;
}

const result = multiplyAdd(6, 7, 1);
const summary = { label: "result: ", value: result };
console.log(summary.label + summary.value);
```

All four compiler paths print `result: 43`. The CLI fails if their outputs differ.

## What this proves

The same checked source produces up to four execution variants:

```text
                     tsrs: strict TypeScript 7.1 checking
                                      |
             +------------------------+------------------------+
             |                        |                        |
       checked TS AST           checked TS AST           tsrs JS emission
             |                        |                        |
       owned typed IR           old hybrid lowering       original JAWSM
       + escape analysis              |                        |
             |                  f64 arithmetic            boxed JS values
       f64 arithmetic           + generic objects        + JAWSM runtime
       + native records         + JAWSM runtime                |
         or scalar replacement        |                        |
       + generic fallback             |                        |
             |                        |                        |
             +------------------------+------------------------+
                                      |
                       shared exception-encoding adapter
                                      |
                          Wasm GC → Rust / Wasmtime
```

`multiplyAdd` takes three `f64` parameters and returns `f64`. Its arithmetic uses
`f64.mul` and `f64.add`, with no runtime helper calls or number allocation inside
the function. TypeScript `number` remains an IEEE-754 double; it is not narrowed
to an integer or given fused multiply-add semantics.

In the allocating native path, `summary` has an immutable `anyref` field for its
runtime string and an immutable `f64` field for its number. Construction uses `struct.new`;
field access uses `struct.get`. No number box or property map is needed to store
or read `summary.value`. The final string concatenation boxes the number for
JAWSM's conversion helper. String creation, concatenation, and logging still use
JAWSM's existing implementations.

With scalar replacement, the `summary` object itself disappears. Its string and
number initializers still run once, in source order, and their results are saved
in locals. Field reads then load those locals. The runtime string and final
conversion/output operations remain.

The previous hybrid compiler is preserved in `src/hybrid.rs`: it uses `f64`
arithmetic but creates generic objects, boxes their numeric fields, and unboxes
proven numeric reads. It provides a direct comparison for the record change.
For sources using newer features, such as record parameters or collections, the
frozen hybrid path is unavailable and reported as `n/a`. The original JAWSM,
native, and scalar paths still run and must agree.

The separate stateful API used by the Navier–Stokes port emits the two native
variants and TS7 JavaScript. It does not require upstream JAWSM's JavaScript
translator to support the new buffer operations. Both native modules still
include JAWSM's shared runtime.

The baseline uses upstream's real JavaScript translator and transformation
pipeline, not a simulated boxed implementation. The Git dependencies and lockfile
pin the code used for all four paths.

The CLI's whole-run fuel count includes runtime initialization, allocation
helpers, and output formatting. Fuel is an execution-work comparison, **not a
wall-clock benchmark**. Most module bytes are the identical runtime; there is no
dead-code elimination yet. JAWSM generates random internal labels, so WAT text
and binary hashes are not reproducible byte for byte. Whole-run fuel totals also
vary slightly between compilations. The benchmarks below isolate workload fuel.

Inspect these generated files in the chosen output directory:

| File | Contents |
| --- | --- |
| `baseline.js` | Actual JavaScript emitted by tsrs |
| `program.ir.txt` | Owned typed IR, structural shapes, and value provenance |
| `record-plan.txt` | Representation, layout group, retention, and fields per literal site |
| `scalar.ir.txt` | IR after scalar replacement, with saved fields and effects |
| `scalar-plan.txt` | Scalar-replaced/native/generic decision for each literal site |
| `baseline-function-0.wat` | Original JAWSM lowering of `multiplyAdd` |
| `hybrid-function-0.wat` | Previous hybrid lowering of `multiplyAdd` |
| `typed-function-0.wat` | IR-based lowering of `multiplyAdd` |
| `scalar-function-0.wat` | Lowering after scalar replacement |
| `{baseline,hybrid,typed,scalar}.legacy.wat` | Full output before exception adaptation |
| `{baseline,hybrid,typed,scalar}.wat` | Modules using standard `try_table` |
| `{baseline,hybrid,typed,scalar}.wasm` | Executed binaries |
| `hybrid-unavailable.txt` | Reason the frozen hybrid cannot compile this source, when applicable |
| `benchmark.txt` | Available variants' measurements and all timing samples, with `--bench` |
| `deno-bench.mjs`, `deno-benchmark.json` | Deno runner and raw measurements, with `--deno` |
| `quickjs-source.mjs`, `quickjs-bench.mjs`, `quickjs-benchmark.json` | Emitted JS plus export, QuickJS runner, and measurements, with `--quickjs` |

The function extracts are inspection fragments, not standalone modules. Hybrid
artifacts are generated only when that compiler supports the source. Use a fresh
output directory when changing source programs; old artifacts are not cleaned up.

The CLI always emits and runs both IR variants. Select `scalar.wasm` for scalar
replacement or `typed.wasm` for allocating native records. The Rust API exposes
the same choice as `Comparison.scalar` and `Comparison.typed`; both are generated
from the same checked IR and use the same Wasm emitter.

## Typed IR and record representations

The owned IR in `src/ir.rs` separates checking and provenance from Wasm emission
in `src/lower.rs`. It represents numeric/string operations, calls, local bindings,
assignments, loops, records, field reads, and collections. Each object literal has
a distinct provenance ID; signature annotations have separate provenance nodes.
Structural shapes are interned independently in `src/shapes.rs`.

Actual value flow through calls, returns, annotations, and collection elements
connects provenance nodes into layout groups. Matching field names and types must
agree exactly: TypeScript's structural width subtyping is rejected here. Equal
shapes alone do not merge unrelated allocation sites or their escape decisions.
Connected native records share a Wasm layout even when literal field order differs;
initializers still execute in their original source order.

For example:

```ts
const record = { value: multiplyAdd(6, 7, 1) };
const alias = record;
const next = multiplyAdd(alias.value, 2, 0);
console.log("roundtrip: " + next); // roundtrip: 86
```

The compiler tracks each record's own fields and their value origins through
immutable aliases. All property writes, getters/setters, mutable record bindings,
and passing records to unknown code remain forbidden. Numeric `let` bindings can
change independently: storing one in a record captures its current numeric value.
These restrictions preserve the representation facts, even inside loops. Known
functions can accept and return immutable records with their native references
intact; nested record fields use the same provenance rules.

Before emitting any Wasm, the compiler finds records passed whole to the runtime
and marks their connected provenance groups generic. In this subset, the only
supported whole-record runtime boundary is `console.log(record)`. Exposure can
occur through a function parameter or a collection element. Escaping a parent
also marks its nested records generic. Escaping a child does not force an
otherwise closed parent to be generic.

That decision applies from creation, including uses before the escape. There is
no late conversion or record copying: aliases keep referring to the same object.
In the allocating path, closed records use immutable GC structs with `f64`
numeric fields, runtime string references, and references to native or generic
child records as appropriate.
Field initializers execute in source order. Each evaluation of a literal in that
path still allocates a fresh object.

`examples/records.ts` demonstrates a native parent containing a generic child:

```ts
const leaf = { value: 7 };                    // generic: logged through alias
const parent = { leaf: leaf, label: "value=" }; // native
const other = { value: 5 };                   // native
const alias = parent.leaf;
console.log(alias);
console.log(parent.label + (parent.leaf.value + other.value));
```

All four paths print `[object Object]` followed by `value=12`. `record-plan.txt`
shows one generic and two native sites; `scalar-plan.txt` shows the same generic
child with the two closed records eliminated. Its aliases retain the same generic
reference:

```sh
./scripts/cargo.sh run --locked -- examples/records.ts target/records
```

For numeric fields of generic records, the compiler still emits
`ref.cast (ref $Number)` and `struct.get $Number $value` after the property lookup.
Wasm retains its cast check, but the accepted language establishes the expected
representation statically. A violation would indicate a compiler/runtime bug;
this is not a policy of accepting unproven values and checking them at runtime.

## Scalar replacement

The pass in `src/scalar.rs` removes closed record allocations from the owned IR.
For example, the loop's:

```ts
const record = { value: multiplyAdd(i, 2, 1) };
total += multiplyAdd(record.value, 1, 0);
```

becomes the equivalent of:

```ts
const savedValue = multiplyAdd(i, 2, 1);
total += multiplyAdd(savedValue, 1, 0);
```

The pass saves field values when each literal is evaluated, including reads from
mutable numeric locals. Later updates cannot change the saved value. Aliases and
nested records share compile-time field descriptions; repeated references to a
child do not re-run its initializers or exponentially expand its fields.

Initializers for unused fields and discarded records still execute. Expression
effects stay at their original position, preserving argument order, arithmetic
operand order, and every evaluation of loop conditions and updates. An explicit
sequence expression in the IR carries those effects through Wasm emission.

Local records that neither reach generic code nor require materialization are
eligible. Records crossing function boundaries or stored in collections, and
their descendants, stay materialized. They can remain native; retention alone
does not require generic representation. This conservative pass does not perform
interprocedural scalar replacement. Mutation, identity comparisons, and closures
remain forbidden. Generic records stay generic, including when referenced from
an eliminated parent.
This pass removes record containers, not string/helper allocations or effects
inside their initializers. It does not add runtime type tests.

## Loop benchmarks

```sh
./scripts/cargo.sh run --locked -- examples/roundtrip.ts target/roundtrip
./scripts/cargo.sh run --release --locked -- examples/loop.ts target/scalar-records --bench workload 10000
./scripts/cargo.sh run --release --locked -- examples/loop.ts target/scalar-numeric --bench numeric 10000
```

`workload` creates a record each iteration, stores the result of a numeric call,
reads the field into another numeric call, and accumulates the result.
`numeric` performs the same calculation without the object boundary. Both return
the square of the iteration count for these inputs. The normal top-level program
prints `loop: 100` using ten iterations; the benchmark invokes the selected
function separately with the requested iteration count.

Each benchmark saves `benchmark.txt` with all timing samples and reports:

- Wasmtime compilation and instantiation/top-level execution separately.
- By default, the median of nine workload calls after two warmups. `--warmup`,
  `--samples`, and `--batch` can change this protocol. Batched samples report
  elapsed time divided by calls per sample, and every returned value is checked
  outside the timed interval. Result buffers are allocated before timing.
  The timed binary has no
  fuel or allocation counters. No forced GC occurs between calls; normal GC work
  during execution remains part of the timing.
- Fuel for one workload call in a separate metered instance, excluding startup.
- Number and total GC allocations in another instrumented instance, subtracting
  counts before the workload. These count executed `struct.new`/`array.new`
  instructions and their variants, not bytes, live objects, or host allocations.
  The counting copy does not contribute to reported fuel or elapsed time.
  Fuel and allocation counts always describe one workload call, even when
  timing uses batches.

All available benchmark entries expose one `f64` parameter and result; other
signatures are rejected for `--bench`. The JAWSM entry wrapper
boxes the argument and unboxes the result, directly calling the original JS function;
its body and internal dynamic calls are unchanged. The direct entry bypasses
dynamic lookup for that single call. Startup and every measured return value are
checked for agreement. A fuel-limited preflight runs before unmetered timing.

These are small compiler experiments on the current machine. Run optimized builds
for timing; debug builds include unoptimized Wasmtime host/GC code. Timings depend
on workload, GC behavior, system load, and which representation boundaries remain.

One optimized run on 2026-10-23, with 10,000 iterations per call, gave:

| Object loop, excluding startup | Original JAWSM | Old hybrid | Native records | Scalar replaced |
| --- | ---: | ---: | ---: | ---: |
| Returned value | 100,000,000 | 100,000,000 | 100,000,000 | 100,000,000 |
| Median time, ms | 47.265 | 37.119 | 3.371 | 0.024 |
| Wasmtime fuel | 45,709,813 | 3,800,011 | 360,011 | 340,011 |
| Boxed-number allocations | 200,006 | 10,000 | 0 | 0 |
| All GC allocations | 1,470,046 | 90,000 | 10,000 | 0 |

Scalar replacement meets the zero-allocation target and takes about 140 times
less elapsed time than allocating native records for this workload on this
machine. The function body has two calls to `multiplyAdd`, a saved `f64` local,
and no record construction, field access, or object/property helper calls. The
allocating and scalar variants use the same emitter; their difference is the IR
optimization. Comparisons with the older hybrid path also include the IR
emitter's removal of redundant numeric temporary locals.

In a separate run, the numeric-only control returned the same 100,000,000 with
zero allocations in all three specialized paths and a median of 0.024 ms each.
Original JAWSM took 45.523 ms. The scalar object loop matches the numeric control
at the report's precision, closing the gap that motivated this experiment. This
supports eliminating temporary records here; it does not isolate collector time
from other allocation/field-access costs or establish results for arbitrary
TypeScript programs or JavaScript engines.

Most module bytes are still the shared runtime: this run produced 156,946 bytes
for original JAWSM, 155,240 for each allocating specialized path, and 155,211 with
scalar replacement. Unused runtime code is not removed yet.

## QuickJS comparison and performance target

Add `--quickjs` to run the exact tsrs-emitted JavaScript with only a benchmark
export appended, as in the Deno runner. Use `qjs` on PATH or set
`FERROSCRIPT_QJS` to an executable. Both external references can be enabled
together with `--quickjs --deno`.

For a reproducible local reference, the build script downloads the upstream
[QuickJS 2026-06-04 release](https://bellard.org/quickjs/), verifies the archive's
SHA-256, and builds with the upstream `-O2` flags plus LTO. It needs GCC, Make,
curl, tar, xz, and sha256sum; it installs nothing globally. The measurements below
use GCC 15.2.0 on this machine.

```sh
bash scripts/build-quickjs.sh
export FERROSCRIPT_QJS="$PWD/target/tools/quickjs/quickjs-2026-06-04/qjs"
./scripts/cargo.sh run --release --locked -- examples/retained.ts target/quickjs-retained-1000 \
    --bench workload 1000 --quickjs --deno --warmup 200 --batch 25
./scripts/cargo.sh run --release --locked -- examples/retained.ts target/quickjs-retained-10000 \
    --bench workload 10000 --quickjs --deno --warmup 200 --batch 25
./scripts/cargo.sh run --release --locked -- examples/loop.ts target/quickjs-numeric \
    --bench numeric 10000 --quickjs --deno --warmup 200 --batch 25
./scripts/cargo.sh run --release --locked -- examples/loop.ts target/quickjs-temporary \
    --bench workload 10000 --quickjs --deno --warmup 200 --batch 25
```

QuickJS uses the same input, warmups, samples, batch size, and result validation
as Wasmtime and Deno. It uses the standard library's
[`os.now()`](https://bellard.org/quickjs/quickjs.html) timer, which uses
`CLOCK_MONOTONIC` in this Linux build. Process startup, module compilation,
top-level execution, and validation are outside timing. Normal allocation and
collection costs remain inside; no forced collection occurs between calls.
Samples include each runtime's call and result-buffer overhead. QuickJS fuel and
allocation counts are not measured. The CLI records the engine's reported version,
executable, result bits, protocol, and all samples in `quickjs-benchmark.json`.

The runner is for trusted benchmarks: QuickJS's CLI has no Deno-style permission
sandbox. The Ferroscript compiler's accepted language is unchanged, and all
TypeScript checking/emission still uses TypeScript 7.1.0-beta.

Release results on 2026-10-23, using 200 warmups and nine samples of 25 calls:

| Workload | Ferroscript with scalar pass, ms | QuickJS, ms | QuickJS / Ferroscript | Deno/V8, ms |
| --- | ---: | ---: | ---: | ---: |
| 1,000 retained records | 0.026820 | 0.220477 | 8.22× | 0.005267 |
| 10,000 retained records | 0.299014 | 2.207076 | 7.38× | 0.039107 |
| Numeric loop, 10,000 iterations | 0.024587 | 0.445076 | 18.10× | 0.005621 |
| Temporary-record loop, 10,000 iterations | 0.024363 | 0.866569 | 35.57× | 0.005524 |

All outputs and benchmark results matched. The retained workloads still allocate
1,009 and 10,013 GC objects respectively in both native variants, with zero number
boxes; scalar replacement removes none of their stored records. Ferroscript is
already faster than QuickJS on these supported workloads, including the allocating
retained path. This is evidence for the throughput target, not a general ranking:
the compiler accepts a much smaller language, and the results do not cover
string-heavy code, generic runtime helpers, startup, memory, or host interaction.
Those are useful next measurements; closing the V8 gap is not required.

## Test262 implementation campaign

![Test262 progress](docs/test262-progress.svg)

The implementation ledger is [`tests/test262-campaign.json`](tests/test262-campaign.json).
Each measured checkpoint is a separate file in [`tests/test262-progress/`](tests/test262-progress),
committed with the implementation; earlier checkpoints remain in the frozen
[`tests/test262-progress.json`](tests/test262-progress.json). Feature branches do not
edit the campaign ledger or the rendered chart, so parallel branches cannot
conflict over them; the integrator updates both after merging
([agent workflow](docs/agent-workflow.md)). The chart separates different test selections,
adapter protocols and timeout budgets. Pre-git samples are labelled reference results;
they do not describe the current source tree. An incomplete full run is never plotted
as a complete coverage result. The complete `language/statements/throw` family improved from 26/28 to 28/28
after fixing Array constructor argument handling. This is a family result, not
a whole-suite score.

```sh
# Debug correctness loop (the empty hardening variable avoids a local Nix C configure issue).
RUSTC_WRAPPER= NIX_HARDENING_ENABLE='' scripts/cargo.sh build --features http
python3 scripts/test262.py --ferro target/debug/ferroscript --timeout 60 \
  --sample-per-group 0 --group 01-environment --shard-count 8 --shard-index 0 \
  --output target/test262-environment-0 --jobs 4

# Record a completed Ferro-only run before each implementation checkpoint commit.
python3 scripts/test262-progress.py record --report target/test262-environment-0 \
  --label 'Environment shard 0'

# Integrator only, after merging: re-render to recover introducing commit IDs.
python3 scripts/test262-progress.py chart --output docs/test262-progress.svg
```

For a longer conformance run, the dedicated `test262` Cargo profile optimizes
Ferro and its dependencies while keeping the large generated JAWSM builder
unoptimized. It produces the same kind of structured outcomes as the debug
build but reduces per-test setup time:

```sh
RUSTC_WRAPPER= NIX_HARDENING_ENABLE='' scripts/cargo.sh build --profile test262 --bin ferroscript
python3 scripts/test262.py --ferro target/test262/ferroscript --timeout 90 \
  --sample-per-group 0 --output target/test262-full --jobs 2
```

The `test262` profile is independent of the normal debug and release profiles.
On memory-constrained build hosts, use `CARGO_BUILD_JOBS=1`; this limits concurrent
Rust compiler processes, not the `--jobs` used to execute Test262 variants.

The generated JSON alongside the SVG includes the introducing commit for each
measurement. Append-only measurements retain raw status counts and source/report
identifiers. `--merge-results DIR...` combines disjoint completed shards after
checking executable, adapter, suite, relevant harness files and timeout identity;
`--reuse-results DIR` resumes an interrupted shard. Both reject overlapping result
keys. Completed reports include a digest of `results.jsonl`; changed result rows
are rejected. Report snapshots can be relocated, including between CI jobs;
their recorded digests are still checked against the original output metadata.
Older reports without this digest remain reusable but are labeled
`legacy-unhashed`, since their original rows cannot be verified.

The default adapter uses `ferroscript test262 compile REQUEST.json OUTPUT.wasm`
and `ferroscript test262 run OUTPUT.wasm` for structured phase/outcome reporting.
Use `--adapter legacy` for older binaries. Runtime-negative and raw-negative tests
are now measured by the structured path; module loading and advanced host hooks
remain blocked until their implementation groups land. Never merge legacy and
structured results into a single score.

## ECMAScript conformance baseline

[`scripts/test262.py`](scripts/test262.py) inventories a pinned Test262 checkout
and runs the existing general JavaScript CLI. It does not build Rust, use the
native TypeScript subset, or exercise the separate HTTP/WHATWG runtime. The
default is **Ferro only**. Test262 revision and archive/metadata-parser hashes
are recorded in [`tests/test262-pin.json`](tests/test262-pin.json).

```sh
# Fetch and verify the pinned suite, then take the initial stratified sample.
python3 scripts/test262.py --fetch --output target/test262-new-baseline --jobs 6

# Inventory all tests without executing them.
python3 scripts/test262.py --inventory-only --output target/test262-new-inventory

# Run every selected core/Annex B test (considerably longer).
python3 scripts/test262.py --sample-per-group 0 --output target/test262-full --jobs 6

# Rerun one feature family or exact test; always use a fresh output directory.
python3 scripts/test262.py --path built-ins/Array --sample-per-group 0 \
  --output target/test262-arrays

# Reuse completed, verified results after an interruption.
python3 scripts/test262.py --output target/test262-resumed \
  --reuse-results target/test262-new-baseline --jobs 6

python3 scripts/test-test262.py
TEST262_INTEGRATION=1 python3 scripts/test-test262.py
```

Python 3.12+, `curl`, GNU `time`, and an existing `target/release/ferroscript`
are required. There are no third-party Python dependencies: the pinned suite's
own metadata parser is used. The archive and extracted files are verified before
each run. Tests execute in fresh processes with a 20-second timeout per compile
or execution phase, six workers in the commands above, and one native compilation
worker per process. Core dumps are disabled. Timed-out process groups are killed
and reaped. These parallel runs measure conformance, not throughput or latency.

The default selection takes up to eight files from each **category × negative
phase** stratum, ranked by a fixed hash seed. Large language expression/statement
families are split into subcategories; built-ins are grouped by their top-level
name. Small groups are included in full. This is an initial, repeatable coverage
sample, **not a statistically representative estimate of the whole suite or a
percentage of the ECMAScript specification**. `--sample-per-group 0` removes the
sampling cap. Proposed features, `Intl`, staging and harness self-tests remain
visible in the inventory and can be selected explicitly with `--scopes`.
Proposal classification follows the pinned `features.txt`; it is not a mapping
to a particular published ES edition. Annex B is reported separately from core.

The adapter honors strict/sloppy flags, preserves raw source bytes, loads stock
harness includes in order, and requires exactly one successful async completion
with no asynchronous failure marker. Expected parse errors count as successful
only for recognized frontend syntax diagnostics. Arbitrary compiler errors,
panics, invalid Wasm and runtime failures never satisfy a parse-negative test.
Script bodies and upstream harness files are unchanged; ordinary scripts receive
the mandated strict prefix when applicable, `print`/`$262.global` bindings and a
readiness marker. The marker distinguishes failed harness initialization from
an exception raised after the test body starts.

Some adapter capabilities are still **unmeasured**: module execution with proper
global harness setup and loading, runtime-negative exception constructor/phase
observation, raw negative phase observation, agent capabilities and advanced
`$262` hooks such as `createRealm`, `evalScript` and `detachArrayBuffer`. These
are recorded as `harness-blocked`, not passes or evidence that the corresponding
engine feature is entirely absent. Host-hook detection is conservative and also
sees references in comments, strings and included helpers. A
`harness-setup-failure` is different: the engine actually failed while initializing
an upstream helper, so the test body's assertions were not reached.

Each output directory contains:

- `inventory.jsonl`: every test's source hash, flags, includes, features, scope
  and negative-test metadata; fixture files are excluded from standalone tests.
- `selection.json`: the exact selected files and required strict/sloppy variants.
- `results.jsonl`: append-only per-variant outcomes, diagnostics and separate
  compiler/execution process timing and peak RSS.
- `report.json`: status counts by category, feature, mode, scope and positive/
  negative phase, plus files whose **every selected variant** passed. Feature
  groups overlap and must not be summed into a total.
- `runner.py` and `pin.json`: snapshots used to generate the report. Source,
  helper and executable hashes are retained. Reuse checks all helpers used by
  each result, adapter semantics, source/executable hashes, suite revision and
  timeout settings. Completed result files are checked against their digest;
  the chart groups reports by harness identity.

Common ECMAScript initialization now lives in `src/ecmascript/`: the existing
HTTP JSON parser/stringifier, string primitives, promise microtask queue and
async-function continuations are shared by scripts, the REPL and HTTP. The
HTTP module retains request/response, transport and WHATWG behavior. Shared
helpers remain guest-owned; moving them introduces no per-request host calls.

The global `Function` now exposes the actual callable `Function.prototype`,
including inherited `call`, `apply` and `bind`. Dynamic `Function(...)` source
compilation remains unsupported and throws `TypeError`. This is prototype and
callable-object support, not a complete Function implementation. JSON and Promise
also retain their existing subset limitations (including JSON reviver/replacer
and Promise iterable/species behavior). Async generators and `for await` are
explicitly rejected by the shared promise backend; synchronous generators remain
available. REPL async-function restrictions are unchanged. An existing CLI
expression-printing bug can misquote nested quotes in a single expression;
statement cells (for example assigning parsed JSON before printing it) avoid
that bug. This reproduces with the pre-change binary too.

The initial probe below predates this shared initialization: standalone `JSON`
and `Promise.resolve` were missing then. Other missing families such as RegExp,
Reflect, Proxy, weak collections and typed arrays require separate implementation.
Mere presence of a constructor is not proof of correct semantics.

### Initial sampled result (2026-10-26)

The final Ferro-only report is `target/test262-ferro-baseline/report.json`.
It covers **2,140 files, 207 categories and 3,962 variants**, using the existing
jemalloc CLI binary with SHA-256
`ba117f65b7d92611f143d3ff11c639773558c77a79a2bbe1511009f99449a2df`.
No Rust code or production runtime defaults were changed. Of these files,
908 pass every selected variant. The complete inventory contains 53,616 files:
46,732 core, 1,060 Annex B, 843 proposal-tagged, 3,382 `Intl`, 1,483 staging and
116 harness self-tests, with no metadata parsing errors.

| Selected variant outcome | Count |
| --- | ---: |
| Pass | 1,742 |
| Runtime exception / failed assertion | 1,152 |
| Async completion reported failure | 30 |
| Invalid source accepted instead of the expected parse error | 48 |
| Compiler panic | 420 |
| Other compilation / Wasm validation failure | 72 |
| Unexpected syntax rejection | 47 |
| Explicit unsupported compiler operation | 24 |
| Upstream helper initialization failed before the test body | 225 |
| Unmeasured adapter limitation | 202 |
| **Total** | **3,962** |

The positive and negative results must be read separately:

| Test kind | Selected variants | Passed |
| --- | ---: | ---: |
| Positive semantic tests | 2,874 | 832 (29.0%) |
| Expected parse errors | 1,012 | 910 (89.9%) |
| Expected runtime/resolution errors | 76 | Unmeasured |

The combined sample pass rate is 44.0%, heavily influenced by parser-negative
successes. **Neither 44.0% nor 29.0% is an ES conformance percentage.** The
denominators retain adapter-blocked and helper-failed cases; the default sample
also deliberately gives small feature categories more weight than their file
count in the suite. Positive language tests pass 692/1,739; positive built-in
tests pass 129/969; positive Annex B tests pass 11/166. These are sample outcomes,
not feature-completeness claims.

The initial baseline identified these next steps (the shared initialization and
Function prototype work are measured separately below):

- **Shared built-in initialization:** standalone JSON and promise helpers lag
  the HTTP runtime. Bring common ES behavior into the shared runtime before
  duplicating implementations or optimizing individual benchmarks.
- **Function object/prototype support:** 203 of 225 helper-initialization failures
  report missing `Function`; the remaining 22 report missing typed-array
  constructors. Fixing these prerequisites would allow more assertions to run,
  but would not automatically make the tests pass.
- **Unimplemented syntax and dynamic compilation:** compiler panic sites include
  literal-string `eval` (120 variants), regexp literals (76), labelled statements
  (49), spread expressions (26), `with` (24), tagged templates (23), optional
  chaining (18), exponentiation (16), and dynamic imports (16). These counts
  identify the first failure reached, not every missing feature in each test.
- **Existing semantics need work too:** sampled failures include boxed-number
  coercion (`new Number(1) * null`) and Date-to-primitive behavior during addition.
  A constructor's presence and successful numeric benchmarks do not exercise
  these cases.

The 202 adapter-blocked variants include 63 module cases, 58 remaining expected
runtime-error cases, 10 raw negatives and 71 host-hook-dependent cases. Modules
take precedence in this classification, so some expected-error cases appear in
the module bucket. The runner preserves these reasons individually.

Validation includes 18 runner unit tests, 14 live Ferro adapter cases covering
intentional success/failure, error phases, async completion and fresh-process
isolation, and final source/binary/hash accounting. An earlier mixed-engine run
was stopped on request; 1,846 completed Ferro variants were verified and reused,
and the remaining 2,116 were run with Ferro only. The final report contains no
QuickJS results. No timeout or output-limit event occurred in this sample.

### Shared built-ins follow-up (2026-10-26)

`target/test262-shared-builtins-complete/report.json` reruns the **same 3,962
variants**, with unchanged test-source hashes, selection, adapter and timeout
settings. It contains Ferro results only. An interrupted run contributed 1,144
hash-verified results; the remaining 2,818 completed in the resumed run.
`target/test262-shared/comparison.json` records every gained/lost pass and status
transition; `validation.json` records checks and executable hashes.

| Measure | Before | After |
| --- | ---: | ---: |
| Passing variants | 1,742 | 1,774 |
| Positive semantic passes / 2,874 | 832 (29.0%) | 864 (30.1%) |
| Parse-negative passes / 1,012 | 910 | 910 |
| Files passing every selected variant | 908 | 923 |
| Harness initialization failures | 225 | 22 |
| Compiler panics | 420 | 420 |
| Sampled JSON positive passes / 16 | 0 | 8 |
| Sampled Promise positive passes / 16 | 0 | 8 |

There are **40 newly passing variants and eight regressions**, for a net gain
of 32. All eight losses contain async-generator or `for await` syntax, which the
shared promise backend now rejects explicitly instead of mixing incompatible
legacy and guest promise representations. They are recorded as regressions,
not removed from the denominator. Supporting async iteration on the shared
backend remains follow-up work.

All 203 missing-Function helper failures are removed; the remaining 22 concern
typed-array constructors. Most unblocked tests still fail their body assertions:
this improves visibility into missing semantics more than the aggregate score.
The sample remains a category-balanced diagnostic, **not an ES coverage percentage**.

Validation passed 53 Rust integration tests (one benchmark intentionally ignored),
18 adapter unit tests plus the 14-case live Ferro adapter test, and shared JSON,
Promise and Function behavior across REPL cells. HTTP checks include concurrent
async request ownership and a 3 MiB streamed response, with no application host
calls in the relevant guest-only cases. The CLI was linked directly against the
Cargo-built release library after the normal ThinLTO link exhausted workspace
disk space; this is a correctness run, not a throughput comparison.

The allocation model is unchanged for HTTP reactions: flat microtask records,
lazy pending-reaction storage and cleared completed roots remain in place. Shared
initialization adds fixed realm state and helper code; it adds no new per-request
host crossings. A minimal `print(1 + 2)` Wasm artifact grows from 268,705 to 335,122
bytes (+64.9 KiB), while `examples/http/app.js` grows from 616,991 to 619,249 bytes
(+2.2 KiB). These are portable Wasm sizes, not native code or live RSS; no claim
of improved throughput or process memory follows from this extraction.

## Zoo: local benchmarks, coverage, and TypeScript ports

[JavaScript engines zoo](https://github.com/ivankra/javascript-zoo) runs locally.
Its committed `bench/*.js` files include their own timing harness. Building the
website or every engine is unnecessary. The Python harness needs PyYAML; SciPy
is optional for statistical comparisons.

The local trial uses revision `a17d4e0aabe52719fab1074f4b566d16d08a563c` and
the eight-benchmark `-7` selection: Richards, DeltaBlue, Crypto, RayTrace,
EarleyBoyer, RegExp, Splay, and NavierStokes. These are the default website
selection. At this revision the individual files use the Octane harness;
`-7` selects these eight and excludes latency sub-scores from aggregation.
It does not run the separate historical merged `v8-v7.js` file.

```sh
# From the Ferroscript repository root; clone/setup once.
git clone https://github.com/ivankra/javascript-zoo.git target/tools/javascript-zoo
git -C target/tools/javascript-zoo checkout a17d4e0aabe52719fab1074f4b566d16d08a563c
python3 -m venv target/tools/zoo-venv
target/tools/zoo-venv/bin/python -m pip install PyYAML
mkdir -p target/zoo-local

# Use the QuickJS executable built above. Run engines sequentially.
target/tools/zoo-venv/bin/python target/tools/javascript-zoo/harness/bench.py \
    -7 -r 1 -t 120 -C quickjs -o target/zoo-local/quickjs.json \
    target/tools/quickjs/quickjs-2026-06-04/qjs

# Deno needs classic-script semantics for these older JS programs.
target/tools/zoo-venv/bin/python target/tools/javascript-zoo/harness/bench.py \
    -7 -r 1 -t 120 -C default -o target/zoo-local/deno.json \
    "deno run --quiet --no-config --no-check --allow-read $PWD/scripts/zoo-deno.mjs"
```

`scripts/zoo-deno.mjs` executes the unchanged source through `node:vm` as a
classic script. This preserves sloppy-mode global `this` instead of loading the
benchmark as a strict ES module. Zoo's own code controls timing. This adapter
also avoids Zoo's Deno configuration placing flags before the `run` subcommand.
No TypeScript compiler is involved in either engine's raw JavaScript run.

One local smoke run on 2026-10-23, with one repetition per benchmark:

| Engine | Completed stock benchmarks | Geometric-mean score, higher is better |
| --- | ---: | ---: |
| QuickJS 2026-06-04 | 8/8 | 2,142.49 |
| Deno 2.8.0 / V8 14.9.207.2-rusty | 8/8 | 77,001.51 |
| Ferroscript strict TS7 entry point / TypeScript 7.1.0-beta | 0/8 accepted unchanged | No score |

The Ferroscript attempts fail during strict checking: the common harness has
undeclared host globals and untyped function boundaries, and the workloads also
require language features absent from the native subset. No workload executes in
those attempts. Logs and excerpts are in `target/zoo-local/ferroscript-*.log`
and `ferroscript-coverage.json`; `summary.json` records the selected scores and
revision. This is a benchmark acceptance count, **not an ECMAScript conformance
percentage**. These one-pass scores demonstrate local execution; use repeated
runs on the same machine for performance conclusions. Do not compare their
absolute numbers to Zoo's hosted ranking across different hardware or versions.

The later standalone JavaScript runner below is separate from this strict
TypeScript acceptance result. Its workload coverage is reported in the generic
benchmark sections below.

Zoo's columns measure distinct things:

- **Target** is the engine's stated ECMAScript target. Ferroscript checks/emits
  with ES2024 libraries/settings, but only accepts its documented strict TS7
  subset. It does not implement all of ES2024, nor even all earlier editions.
- **Coverage** comes from separate conformance tests. ES1–5 tests and weighted
  compat-table tests are separate from the benchmark score; Test262 is another
  available harness. The [Test262 baseline](#ecmascript-conformance-baseline)
  now records a scoped sample; it does not establish full-suite conformance.
- **Score** is a geometric mean of selected available numeric benchmark scores.
  Zoo's UI omits missing/failed scores from that mean, so always report the
  number completed and compare the same benchmark selection across engines.

Plain JavaScript does not inherently prevent native lowering: Ferroscript already
infers numbers and local record shapes. Explicit TypeScript annotations supply
additional boundary information, but do not by themselves prove safe array
indexing, aliasing, or mutation. Renaming these files to `.ts` is insufficient.

Useful milestones for native lowering from inspecting the workloads:

| Benchmark | Main missing capabilities |
| --- | --- |
| NavierStokes | Typed port now supported; stock closures, callbacks and constructor API still unsupported |
| RayTrace | Math operations, conditionals, method dispatch, collections and nullable hit results |
| Richards / DeltaBlue | Mutable object graphs, nullable references, dispatch, indexed collections |
| Splay | Recursive mutable trees, allocation-heavy payloads, random-number helpers |
| Crypto | Correct JS bitwise/integer semantics, indexed buffers, methods |
| RegExp | A regex implementation and substantially more string/array support |
| EarleyBoyer | Closures, variadic calls, dynamic tagged values, allocation/GC |

### Stock Navier–Stokes: generic JavaScript baseline

`vendor/javascript-zoo/bench/navier-stokes.js` is the **unchanged, 29,900-byte**
upstream script at revision `a17d4e0aabe52719fab1074f4b566d16d08a563c`.
Its SHA-256 is
`f6788c96f00aa61f9dbdca113e1e57b08572a643b281d3a7b940f8f974179d47`.
The embedded upstream license is retained. Both engines receive exactly the
same bytes, including the complete Octane timing, validation, and scoring harness.

```sh
./scripts/cargo.sh build --release --locked --bin js -j 2
target/release/js vendor/javascript-zoo/bench/navier-stokes.js target/zoo-navier-artifacts

# Three fresh processes per engine, alternating execution order.
python3 scripts/bench-zoo-navier.py --skip-build --output target/zoo-navier-current

# Additional assertions after the complete stock harness: success, >=17 frames,
# the actual frame-15 checksum of 77, and exactly one completed suite.
./scripts/cargo.sh test --release --locked --test javascript \
    stock_navier_reaches_checksum_and_reports_a_score -j 2 -- --ignored --nocapture
```

The comparison script accepts `--quickjs PATH` (or `FERROSCRIPT_QJS`),
`--repetitions N`, `--timeout SECONDS`, and `--output DIRECTORY`. `--no-bindings`
disables the binding pass; `--compare-bindings` adds that same-binary control
as a third variant and rotates execution order. The script verifies the
input hash and Ferroscript's saved input, rejects errors and missing/non-numeric
scores, and saves stdout, stderr, commands, binary hashes, generated WAT/Wasm,
and `comparison.json` under `target/zoo-navier-stock`. An existing generated
module can also run with `target/release/js --run-wasm path/to/program.wasm`.

This diagnostic path uses the patched JAWSM JavaScript compiler and Wasmtime 50,
with **no native TypeScript lowering**. `compile_javascript` and the `js` CLI are
separate from the strict TS7 APIs. Supporting this benchmark does not imply
general JavaScript compatibility or relax the native compiler's static checks.

The local JAWSM patch fixes short-circuiting, integer conversions, chained
assignment values, assignment evaluation order, discarded expressions in loops,
and top-level/sloppy `this`. Ferroscript supplies the clock, Math operations, and
number formatting used by the harness. Date support is limited to its timestamp
operations; calendar construction and parsing remain unsupported. The original
JAWSM prelude is unchanged. Native-only modules retain their existing imports.

Timing is controlled by the original JS harness: one-second warmup, one-second
measurement windows until at least 16 measured iterations, and continuous solver
state. Compilation and setup are excluded from the score. Fuel instrumentation
is disabled. Process wall time is reported separately and includes startup.

Initial release comparison on 2026-10-23, before the binding optimization below:
three fresh processes per engine with execution order alternating between
repetitions; higher scores are better:

| Engine | Individual stock NavierStokes scores | Median score |
| --- | --- | ---: |
| Ferroscript generic JS / Wasmtime 47.0.0 | 31.3, 31.8, 31.7 | **31.7** |
| QuickJS 2026-06-04 | 3,509, 3,393, 3,567 | **3,509** |

All six runs exited successfully with empty stderr. QuickJS scores **110.69×**
higher on this generic path. Ferroscript took approximately 80–81 seconds per
process, QuickJS approximately 2 seconds. Those wall times are not the score:
the original harness measures at least 16 iterations even for a slow engine.

The separate post-harness audit confirmed **17 executed frames, checksum 77,
success=true, and one completed suite**. That baseline CLI binary passed the same
assertions; its hash matches the binary in the comparison report. Audit output is
in `target/zoo-navier-stock/audit/validation.json`; timed samples and artifacts
are in `target/zoo-navier-stock/comparison.json` and `artifacts/`.
That baseline passed 39 regular tests and the additional stock audit, formatting,
and Clippy. Its report, artifacts, and executable were preserved in
`target/zoo-navier-before-bindings` before optimizing the compiler.

This establishes a real stock baseline, distinct from the native typed port
below. It is **1/8 stock benchmarks completed**, not an eight-benchmark aggregate
or a conformance percentage. This initial compiler boxed numbers and used dynamic
scope/property lookup in the solver; no native typed optimization was measured.

### Generic JS binding optimization

On the unchanged stock Navier benchmark, this pass improves the median score
from **31.9 to 40.3** with the same release binary: **1.26× throughput**, or
**20.8% less time per frame**. QuickJS's median is **3,386**, still **84.0×**
higher. Removing dynamic binding lookup helps, but leaves a large performance gap.

`compile_javascript` and the `js` CLI now enable a binding pass after hoisting.
`src/bindings.rs` analyzes generated functions and their closure references.
Uncaptured function bindings use Wasm `anyref` locals. Captured bindings now use
fixed slots in a shared owning `Scope`; descendants cache that owner when called.
The scope packs immutable binding metadata alongside mutable values, avoiding a
separate GC object for each variable. Mutation remains visible to siblings and
escaping closures, including when the scope's backing array grows. Values still
use JAWSM's generic JS representation. The historical measurements below predate
this compact scope layout.

Functions with no captured bindings reuse their parent environment. Empty loop
scopes and unused `arguments` objects are removed. Optimized and unoptimized
descendants share the same scope storage. Global names retain dynamic lookup
and global-object behavior.

The original pass optimized functions containing only `var`, parameter, and
function bindings. It now also handles observed `arguments`, materializing the
object at the original declaration point while promoting eligible bindings.
Functions containing `let`/`const` or exception regions retain their scopes but
can cache mutable function-level and known outer binding owners and slots. Any
name shadowed in the function retains its original lookup. Nullable caches retain
the original lookup before initialization and validate the cached slot's name.
Async/generator suspension and unfamiliar scope operations
keep the original translation. All references participate in capture analysis.
This does not add general ECMAScript compatibility or fix existing block-binding
limitations. The native TS7 pipeline and its JAWSM comparison path keep their
existing optimization choices.

Hoisting now preserves bare `var x;` without assigning undefined, deduplicates
var declarations, and initializes function declarations after parameters. New
regressions check shared/escaping closures, multiple instances, nested captures,
shadowing across functions, recursion, hoisting, loop control, errors, and
optimized/unoptimized boundaries. They run with the pass enabled and disabled;
the two successful assertion programs also pass on QuickJS.

```sh
./scripts/cargo.sh build --release --locked --bin js -j 2
python3 scripts/bench-zoo-navier.py --skip-build --compare-bindings \
    --output target/zoo-navier-bindings

# Operation counts from a separate single-frame diagnostic, not a Zoo score.
python3 scripts/probe-zoo-navier.py
python3 scripts/probe-zoo-navier.py --no-bindings \
    --output target/zoo-navier-bindings-probe-control

# Directly select the original binding path with the same runtime/fixes.
target/release/js --no-bindings input.js artifacts
```

Measured on 2026-10-23 with Wasmtime 47.0.0 and QuickJS 2026-06-04, three fresh
processes per variant, rotating order, after this project's builds and tests
finished. No allocation counters or fuel instrumentation were enabled:

| Variant | Individual stock scores | Median |
| --- | --- | ---: |
| Ferroscript, pass disabled | 31.9, 32.3, 31.5 | **31.9** |
| Ferroscript, pass enabled | 40.3, 39.9, 40.5 | **40.3** |
| QuickJS | 3,346, 3,386, 3,435 | **3,386** |

All nine runs exited successfully with empty stderr. The enabled pass took
63.0–64.0 seconds per process, versus 78.8–80.7 seconds with it disabled. The
original saved baseline was 31.7; the same-binary control isolates the pass
from the accompanying hoisting fixes. Samples, commands, hashes, and both
modules are in `target/zoo-navier-bindings/comparison.json` and its artifact
directories. The separate audit in `target/zoo-navier-bindings-audit` confirmed
17 frames, checksum 77, success, and one completed suite using the same binary.
All 42 default tests passed (five ignored), along with formatting and Clippy.
This remains one stock benchmark, with no full Zoo aggregate score.

The probe preserves all original solver/harness definitions and replaces only
the automatic timing invocation with original setup and one original frame.
Counters reset at frame entry; reporting snapshots them before allocating.
They count executed allocation instructions and runtime operations, not sampled
CPU time. Both modes completed the frame successfully. Raw results and generated
WAT are in `target/zoo-navier-bindings-probe{,-control}`.

| First-frame operation | Pass disabled | Pass enabled |
| --- | ---: | ---: |
| Scope allocations | 897,514 | 2 |
| Dynamic variable reads | 15,278,367 | 9 |
| Dynamic variable writes | 4,548,210 | 3 |
| Scope-map lookups | 122,411,148 | 14 |
| Scope-map key comparisons | 173,258,897 | 299 |
| All GC allocations | 41,092,338 | 38,376,796 |
| Number boxes | 9,581,044 | 9,578,581 |

The module optimizes 114 functions, with 336 local bindings and 60 captured
bindings in 11 environment layouts. Most remaining allocations are unrelated
to scope creation; almost all number boxes remain. These counts do not predict
the timing speedup on their own.

An additional allocation-site counter found **22,238,088** hint-string objects
created inside `ToPrimitive` during that optimized frame, more than half of its
remaining allocations. At that stage the runtime allocated an empty hint before
checking whether the input was already primitive. The following change removes
that work. The counter does not establish its percentage of CPU time.

### Primitive coercion and numeric runtime fast paths

The full unchanged stock benchmark improves from **40.5 to 182** median score
with these changes: **4.49× throughput**, about **77.7% less time per frame**.
QuickJS scores **3,544**, still **19.5×** higher on this generic JS workload.

The runtime now returns primitive values before looking up coercion hooks or
allocating a hint. `+`, `-`, `*`, `/`, and relational comparisons use an early
numeric path when both values are already numbers. Other inputs retain ordered
coercion. `IsLessThan` no longer creates unused empty strings and arrays on each
call. These are local runtime changes; no new type inference or value
representation was introduced.

The coercion regression fixture also exposed related pre-existing defects:
the `"default"` hint was truncated, null hooks were treated as noncallable,
unordered numeric comparisons made `<=`/`>=` true, and static strings could
fall through to numeric comparison. The fixes follow
[ToPrimitive/GetMethod](https://tc39.es/ecma262/multipage/abstract-operations.html#sec-toprimitive)
and [IsLessThan](https://tc39.es/ecma262/multipage/abstract-operations.html#sec-islessthan).
`tests/fixtures/coercion.js` checks signed zero, NaN/infinities, strings, booleans,
null/undefined, object hooks and getters, receiver identity, left-to-right
evaluation/coercion, and exceptions. The same fixture runs on QuickJS and through
Ferroscript with the binding pass enabled and disabled.

Use the short runner while iterating, then the stock and typed runners for a
candidate change. `js --compile-only` writes artifacts without executing them;
the short runner can reuse those modules in a single saved release host:

```sh
python3 scripts/bench-navier-short.py --prepare-only --output target/navier-short
target/debug/js --compile-only target/navier-short/input.js target/navier-short/candidate
python3 scripts/bench-navier-short.py --output target/navier-short \
    --variant candidate=target/navier-short/candidate/program.wasm

# Include a saved pre-change executable as a full-stock control.
python3 scripts/bench-zoo-navier.py --skip-build \
    --baseline-runner target/navier-runtime-before/js --output target/zoo-navier-runtime

# The existing typed runner accepts smaller counts for quick iteration.
FERROSCRIPT_QJS=target/tools/quickjs/quickjs-2026-06-04/qjs \
    target/release/navier target/navier-typed-short \
    vendor/javascript-zoo/bench/navier-stokes.js 5 3 5

python3 scripts/probe-zoo-navier.py --output target/navier-runtime-probe
python3 scripts/profile-zoo-navier.py target/navier-runtime-probe/plain/program.wat
```

The short driver preserves the solver definitions, replacing only the automatic
Zoo invocation. Defaults are one warmup and three one-frame samples, continuous
state, and a guest millisecond clock. Setup and density checks are outside timing.
Each variant must match QuickJS's frame count and two density sums; this is a
smoke check, with the full frame-15 checksum and typed snapshots checked separately.
It is a derived workload, not a Zoo score. `--variant NAME=PATH` accepts a CLI
executable or saved Wasm with an identical `input.js` beside it.

Initial short comparison using the same saved release host for all Wasm variants:

| Runtime stage | Median ms/frame |
| --- | ---: |
| Binding pass, before these runtime changes | 3,567 |
| Primitive fast return only | 1,433 |
| Primitive plus numeric paths/comparison allocation removal | 796 |
| QuickJS | 44 |

Raw samples are in `target/navier-runtime-short/comparison.json`. These three
samples per variant are for screening changes; full benchmark results are
reported separately. The saved primitive-only runtime source and Wasm allow
the effects of the two stages to be examined independently.

Full stock comparison on 2026-10-23, three fresh processes per variant with
rotating order, using the pinned unchanged source and Wasmtime 47.0.0:

| Variant | Individual stock scores | Median |
| --- | --- | ---: |
| Before runtime changes (binding pass enabled) | 40.3, 40.5, 40.7 | **40.5** |
| Primitive/numeric runtime fast paths | 181, 182, 182 | **182** |
| QuickJS 2026-06-04 | 3,444, 3,544, 3,578 | **3,544** |

All nine runs succeeded with empty stderr. Current processes took 15.2–15.3
seconds, versus 62.7–63.4 seconds for the saved executable. Process time includes
compilation/startup; the guest score excludes them. Neither fuel nor profiling
was enabled. `target/zoo-navier-runtime/comparison.json` records commands, raw
scores, binary hashes, and both generated modules. This is one Zoo benchmark,
not an aggregate score for the suite.

Separate first-frame operation counts:

| Executed operation | Before | Primitive only | Combined |
| --- | ---: | ---: | ---: |
| All GC allocations | 38,376,796 | 16,138,708 | 9,579,328 |
| Number boxes | 9,578,581 | 9,578,581 | 9,578,581 |
| Primitive hint boxes | 22,238,088 | 0 | 0 |
| String objects | 2,186,460 | 2,186,460 | 0 |
| I32 arrays | 4,372,920 | 4,372,920 | 0 |
| Calls to `ToPrimitive` | 22,238,088 | 22,238,088 | 0 |

The combined runtime removes about 75% of these allocations. Numbers account
for almost all remaining allocations; only 485,047 boxes follow literal
`f64.const` instructions, so pooling constants alone addresses about 5% of the
remaining number boxes. Counts are in `target/navier-runtime-probe-{before,primitive,numeric}`.
They count executed Wasm instructions, not bytes or native CPU time.

`profile-zoo-navier.py` adds a callable frame export to an uninstrumented saved
one-frame module and invokes the existing profiler. Epoch samples are biased
toward guest function-entry/loop safe points and exclude native GC frames. They
are recorded separately from uninstrumented timing.

The combined runtime's 20-frame profile collected 15,518 guest samples:

| Function | Share of guest samples |
| --- | ---: |
| `get_property_or_array_value` | 22.53% |
| `mul` | 13.67% |
| `increment_number` | 13.44% |
| `add` | 11.71% |
| `set_property_or_array_value` | 9.90% |
| `new_number` | 6.19% |

Array access and arithmetic/boxing helpers are the next areas to investigate.
`ToPrimitive` is absent from the hot profile. These percentages describe guest
samples, not total CPU time: native GC costs remain unmeasured. The profile is
saved in `target/navier-runtime-profile/stderr`.

Fresh TypeScript Navier measurements used TS 7.1.0-beta, 200 warmup frames,
nine samples of 25 frames, and the saved pre-change and current release runners:

| Variant | Before, median ms/frame | After, median ms/frame |
| --- | ---: | ---: |
| Native Wasm, allocating-record lowering | 4.048462 | 4.085161 |
| Native Wasm, scalar-replacement lowering | 4.043026 | 4.079239 |
| Original JS on QuickJS | 41.673764 | 41.956324 |
| TS7-emitted port on QuickJS | 64.619535 | 63.186508 |

The native path remains around **4.0–4.1 ms/frame**. Its roughly 0.9% median
increase has overlapping sample ranges: scalar lowering ranged from
4.013–4.191 ms before and 4.033–4.156 ms after. These generic runtime changes
provide no demonstrated improvement for native code, which already uses direct
numeric operations. All 15 native function bodies per lowering variant are
unchanged after canonicalizing generated control-label names. The emitted JS
and captured state snapshots are byte-identical before and after. In the fresh
run, native scalar execution is **15.49× faster** than the same TS7-emitted port
on QuickJS; that comparison is separate from the stock Zoo score.

Both typed variants passed exact-bit state checks at frames 1, 15, and 30,
covering 304,212 native/port values and 50,700 original-JS density values.
Their separately counted first frame still executes **zero GC allocations**
and zero number-box allocations, with unchanged fuel use. Reports and artifacts
are in `target/navier-runtime-typed-{before,after}`.

A separate stock audit using the final release executable completed 18 frames,
passed the original checksum of **77**, and asserted harness success and one
completed suite. Its score is excluded from the comparison. The default test
suite passed **43 tests**, with five ignored optional/expensive tests; the stock
audit was run separately. Formatting and Clippy checks also passed. Consolidated
results are in `target/navier-runtime-results.json`, and the stock audit is in
`target/navier-runtime-audit/validation.json`.

### Numeric array access and helper inlining

The next runtime change adds a direct path for an already-numeric, integral
index within an array's length. Reads load dense storage and translate the hole
sentinel to undefined; writes update the existing slot. The checks precede the
float-to-integer conversion. Growth, nonnumeric keys, and other receivers keep
the generic path and its existing compatibility limits. This is not a broader
implementation of JavaScript array/property semantics.

`src/numeric_helpers.rs` replaces `new_number` calls with the same fresh
`struct.new` allocation and inlines numeric increment/decrement at their call
sites. Nonnumeric updates keep the original helper. This removes call overhead
without introducing type inference or changing the value representation. It
does **not** eliminate Number allocations or mutate shared boxes. The pass runs
after JAWSM's control-flow transforms and applies independently of the binding
optimization. Its constructor precondition fails visibly if the runtime helper
ever changes beyond a plain fresh allocation.

`tests/fixtures/array-numbers.js`, shared with QuickJS, covers dense accesses,
holes, growth/shrinkage, stored null/undefined/booleans, numeric-string and
fractional keys, aliases, prefix/postfix updates, signed zero, NaN, infinities,
fractions, and the binary64 integer precision boundary. Ferroscript runs it with
the binding pass enabled and disabled.

Saved pre-change release executables are in `target/navier-access-before`.
The short comparison uses a single saved release host for both generated modules:

```sh
python3 scripts/bench-navier-short.py --output target/navier-access-combined-screen \
    --runner target/navier-access-before/js \
    --variant before=target/navier-access-short/before/program.wat \
    --variant combined=target/navier-access-short/combined/program.wasm --repetitions 3
python3 scripts/bench-zoo-navier.py --skip-build \
    --baseline-runner target/navier-access-before/js --output target/zoo-navier-access
FERROSCRIPT_QJS="$PWD/target/tools/quickjs/quickjs-2026-06-04/qjs" \
    target/release/navier target/navier-access-typed-after \
    vendor/javascript-zoo/bench/navier-stokes.js 200 9 25
```

The short comparison's nine measured frames per variant (three processes,
rotating order) gave medians of **791 ms before** and **740 ms after**:
**1.069× throughput**, or about 6.4% less frame time. QuickJS measured 43 ms.
These are screening results for the derived driver, not Zoo scores.

Separate first-frame counters use the same saved release host and matching
one-frame drivers:

| Executed operation | Before | After |
| --- | ---: | ---: |
| GC allocations | 9,579,328 | 9,579,328 |
| Number boxes | 9,578,581 | 9,578,581 |
| `new_number` helper calls | 9,578,581 | 0 |
| `increment_number` helper calls | 3,271,674 | 0 |
| `ToNumber` calls | 4,638,970 | 196,610 |
| Computed property reads | 3,427,784 | 3,427,784 |
| Computed property writes | 1,014,576 | 1,014,576 |

The allocation count is unchanged: inlining moves the allocation instruction to
its caller. Eliminating helper calls alone gives a much smaller benefit than
the previous removal of unnecessary allocations. The counters do not establish
how much CPU time native garbage collection takes. Reports are in
`target/navier-access-probe-{before,after}/counts.json`.

Full unchanged stock comparison on 2026-10-23, three fresh processes per variant
in rotating order, using Wasmtime 47.0.0 and QuickJS 2026-06-04:

| Variant | Individual stock scores | Median |
| --- | --- | ---: |
| Saved pre-change executable | 182, 183, 184 | **183** |
| Array access and numeric helper inlining | 194, 199, 197 | **197** |
| QuickJS | 3,185, 3,245, 3,585 | **3,245** |

This is **1.077× throughput** (about **7.7% faster**), or **7.1% less time per
frame**. All nine runs succeeded with empty stderr and the exact pinned input.
QuickJS scores 16.5× higher in this comparison; its own run-to-run spread means
changes in that ratio across historical runs should not be attributed solely to
Ferroscript. These results cover Navier only, not Zoo's aggregate score. Raw
results and generated artifacts are in `target/zoo-navier-access`.

The stock Wasm module grows from 227,082 to 233,729 bytes (**2.9%**) from the
extra fast paths and inlining. A separate final-release audit completed 18
frames, passed checksum **77**, and asserted harness success. The audit score
is excluded from the timing comparison.

Fresh TS 7.1.0-beta measurements, with 200 warmup frames and nine samples of
25 frames per variant:

| Variant | Before, median ms/frame | After, median ms/frame |
| --- | ---: | ---: |
| Native Wasm, allocating-record lowering | 4.010878 | 3.958640 |
| Native Wasm, scalar-replacement lowering | 4.386976 | 3.962203 |
| Original JS on QuickJS | 43.125056 | 43.565623 |
| TS7-emitted port on QuickJS | 68.171350 | 66.331918 |

The native path remains around **4 ms/frame**. Its 15 native function bodies
per variant are unchanged after normalizing generated control-label names.
The slower scalar control had a wide 4.079–4.950 ms sample range; these timing
differences are not evidence of an improvement in native lowering. Both variants
retain identical first-frame fuel use (50,246,769) and **zero GC/Number-box
allocations**. Exact-bit checks passed at frames 1, 15, and 30, and snapshots
and TS7-emitted JS are byte-identical before and after. Artifacts and all samples
are in `target/navier-access-typed-{before,after}`.

The separate 20-frame guest profile collected 14,044 samples. Array reads and
writes now account for 39.07% and 11.23% of guest samples, with `mul` and `add`
at 15.54% and 15.41%. The inlined helpers disappear as standalone frames. Those
shares cannot be compared as CPU-time savings: inlining changes the sampling
locations, function-entry/loop safe points bias the samples, and native GC is
excluded. The measured gain and allocation counts are the stronger evidence.
The profile is in `target/navier-access-profile/stderr`.

The default suite passed **44 tests**, with five optional/expensive tests
ignored; the full stock audit ran separately. QuickJS passed both semantic
fixtures, and formatting and Clippy checks passed. Consolidated results are in
`target/navier-access-results.json`.

### Inferred numeric locals in ordinary JavaScript

`src/numeric_locals.rs` adds a conservative representation pass to the generic
JS compiler. It proves that every assignment to a candidate local is numeric
and that each read follows initialization. Proven locals and intermediate
arithmetic use Wasm `f64`; generic calls, captures, and array storage retain
boxed values. This works on the unchanged JavaScript source without TypeScript
annotations. It does not extend the strict native frontend's accepted language.

The analysis iterates until numeric facts stabilize. Parameters and captured
cells keep their generic representation. Initialization facts do not flow out
of structured blocks, and unsupported control flow leaves the entire function
on its existing path. Exception handling and conditionals with live operand
stack values are currently excluded. The module's leading comments report
promoted locals, transformations, and reasons functions were skipped.

Known numeric operands use direct arithmetic or guarded helpers with the
original coercion path as fallback. Proven numeric array keys use an `f64`
entry point and box only when the dense-array fast path fails. Conversion order,
operand evaluation order, and binary64 arithmetic are retained. The compiler
checks the current `sub`/`mul`/`div` helpers' Number-only return contract; future
BigInt support must update the analysis rather than silently invalidate it.

Assignment-result temporaries connected to a property store retain a shared,
immutable Number box. This avoids boxing the same result again when the
assignment expression also updates another variable. Pure numeric compound
assignments still use `f64`. The runtime's `ToInteger` was also fixed to return
a fresh value: `Array.at(index)` previously could truncate the caller's Number
box in place, changing other aliases of a primitive value.

Use `--no-numbers` to disable this pass independently of `--no-bindings`:

```sh
target/release/js --no-numbers input.js artifacts-without-numeric-inference
target/release/js input.js artifacts-with-numeric-inference
```

The shared QuickJS/Ferroscript fixture `tests/fixtures/numeric-locals.js` covers
uninitialized vars, conditional and zero-trip-loop assignments, type changes,
numeric aliases, prefix/postfix updates, coercion and exception order, bitwise
conversions, indexed updates, NaN, signed zero, and the precision boundary.
It runs with all four combinations of binding/numeric optimization. Additional
checks verify that a numeric loop boxes only its return and that an assignment
result shares its required box across escapes.

The separate allocation probe now attributes Number boxes to their allocating
functions as well as recording totals. These are executed instruction counts,
not CPU-time estimates. Specialized numeric-index entries have separate read
and write counters; generic-entry counts alone no longer represent all accesses.

The final stock comparison on 2026-10-23 used the pinned, unchanged Zoo script,
Wasmtime 47.0.0, QuickJS 2026-06-04, and three fresh processes per variant in
rotating order:

| Variant | Individual stock scores | Median |
| --- | --- | ---: |
| Saved compiler before numeric inference | 200, 196, 198 | **198** |
| Numeric inference and shared assignment boxes | 456, 445, 453 | **453** |
| QuickJS | 3,644, 3,602, 3,307 | **3,602** |

This is **2.288× throughput**, or **56.3% less time per frame**. QuickJS's lead
in this comparison falls from **18.19× to 7.95×**. All nine runs completed with
the exact pinned input and empty stderr. This remains one completed Zoo
workload, not an aggregate score or a conformance claim. The Wasm module shrinks
slightly, from 233,729 to 232,967 bytes. Raw results and artifacts are in
`target/zoo-navier-unbox`.

The separate short driver, using one saved release host for all Wasm variants,
measured **759 ms/frame before**, **380 ms with numeric inference**, and
**325 ms with shared assignment boxes**; QuickJS measured **42 ms**. These are
medians of nine samples per variant across three rotating processes. Frame
counts and both density sums matched exactly. The intermediate inference
variant already includes the integer conversions needed by advection.
These screening measurements are in `target/navier-unbox-screen`.

| First-frame allocation counter | Before | After |
| --- | ---: | ---: |
| All GC allocations | 9,579,328 | 3,796,073 |
| Number boxes | 9,578,581 | 3,795,326 |

Number boxes fall **60.4%**. Generic and partly specialized `add` helpers still
allocate 2,741,904 boxes, **72.2% of those remaining**. This points to numeric
knowledge through generic array reads and addition as the next opportunity;
the count is not a measurement of GC CPU time. The final release probe and its
per-function breakdown are in `target/navier-unbox-probe-release`.

The TypeScript port was measured separately with 200 warmups and nine samples
of 25 frames. Native allocating-record and scalar variants measured
**3.960170** and **3.954537 ms/frame**; original JS and the TS7-emitted port on
QuickJS measured **40.946861** and **60.632888 ms/frame**. Native execution still
allocates **zero GC objects and zero Number boxes per frame**. All 15 native
function bodies per variant are unchanged after normalizing control-label
names; input TS, emitted JS, and frame-1/15/30 snapshots are byte-identical to
the preceding native run. Exact-bit checks cover 304,212 native/port values and
50,700 original density values, with checksum **77**. This is evidence that the
generic improvement preserves the native path, not a new native speedup.
Artifacts are in `target/navier-unbox-native`.

That numeric-local checkpoint covered **53 distinct passing tests** across the full default suite
and final generic reruns, plus passing Clippy, formatting, and QuickJS fixture
checks. Five optional/expensive tests remain ignored in the default suite; the
stock checksum/harness audit ran separately. Consolidated results, hashes, and
audit details are in `target/navier-unbox-results.json`.

### Unboxed dynamic addition results

`src/addition_pairs.rs` extends the numeric pass to intermediate additions whose
inputs are not statically known to be numbers. For an expression such as
`(a + b + c) * scale`, each addition executes at its original position, but its
result travels between arithmetic helpers as two Wasm values: an `f64` payload
and a nullable reference. A null reference marks a numeric result; a nonnull
reference carries a String. This representation needs no heap allocation.

The compiler verifies that the current generic `add` helper returns only
nonnull Numbers or Strings, or throws. Unknown inputs, including JS undefined
and null, keep their ordinary representation and cannot be confused with the
internal numeric marker. Changes to the runtime's return contract fail
compilation until the analysis is updated. This includes future BigInt addition
support; it must be accounted for explicitly.

Only an arithmetic or comparison consumer that understands this representation
can select it. Other uses retain the boxed result. Inputs with known numeric
types still use the existing direct `f64` path. Guards select numeric arithmetic
for unknown inputs when they are Numbers; other cases reconstruct any needed
boxes and invoke the original coercion helper. Operand evaluation, conversion,
exceptions, and floating-point operation order are preserved. There is no
reassociation, whole-expression numeric assumption, or change to array storage,
captured values, or the generic calling convention.

This runs within the numeric pass, after JAWSM's control-flow transformations.
Its internal helpers use Wasm multi-value returns. `--no-additions` disables it
independently while retaining numeric locals and the earlier optimizations;
`--no-numbers` disables both:

```sh
target/release/js --no-additions input.js artifacts-before-addition-pairs
target/release/js input.js artifacts-with-addition-pairs
```

`tests/fixtures/addition-pairs.js` is checked against QuickJS and with all four
combinations of binding/addition optimization. It covers numeric and string
chains/trees, mixed types, comparisons, undefined/null/booleans, coercion hooks,
mutation during coercion, exceptions before later operands, generic escapes,
signed zero, NaN, infinities, and precision-sensitive grouping. An instrumented
execution test counts Number allocations inside `(a+b+c)*2`: **three before,
one after**, including its escaping return and excluding arguments/reporting.

The final unchanged-stock comparison on 2026-10-23 used three fresh processes
per variant in rotating order, Wasmtime 47.0.0, and QuickJS 2026-06-04:

| Variant | Individual stock scores | Median |
| --- | --- | ---: |
| Saved compiler before addition pairs | 456, 455, 454 | **455** |
| Addition pairs | 1,196, 1,192, 1,191 | **1,192** |
| QuickJS | 3,353, 3,634, 3,562 | **3,562** |

This is **2.620× throughput**, or **61.8% less time per frame**. QuickJS's lead
in this comparison falls from **7.83× to 2.99×**. All nine runs used the exact
pinned input, completed successfully, and produced empty stderr. This is still
Navier only, not the eight-benchmark Zoo aggregate. Raw scores, hashes, and
generated modules are in `target/zoo-navier-add`.

The fixed-frame screen, using one saved release host and nine samples per
variant, measured **314 ms/frame before**, **316 ms with only additions disabled
in the new compiler**, and **120 ms with additions enabled**; QuickJS measured
**40 ms**. Density sums and frame counts matched. This isolates the new pass
from the earlier numeric-local optimization. See `target/navier-add-screen`.

| First-frame allocation counter | Before | After |
| --- | ---: | ---: |
| All GC allocations | 3,796,073 | 1,126,457 |
| Number boxes | 3,795,326 | 1,125,710 |
| Number boxes in addition helpers | 2,741,904 | 72,288 |

Total Number allocations fall **70.3%**, and addition-helper Number allocations
fall **97.4%**. Array-access counts are unchanged. These are executed allocation
counts, not estimates of GC CPU time. Reports and per-function attribution are
in `target/navier-add-probe-release`.

A separate repeated-`a+b+c` control uses 200,000 iterations, 10,000 warmups,
three samples per process, and three rotating process repetitions. Numeric
inputs measured **231 → 118 ms**, and string inputs **1,168 → 1,169 ms**. That
string control shows no meaningful regression; it does not establish performance
for every coercion-heavy workload. Inputs, modules, and samples are retained in
`target/navier-add-micro`.

The stock Wasm module grows from 232,967 to 235,261 bytes (**0.98%**), and the
release JS executable grows by 16,160 bytes (**0.06%**), with no new dependencies.
A separate stock audit passed checksum **77** through frame **26** and asserted
harness success. Its score is excluded from the comparison.

Fresh TypeScript 7.1.0-beta measurements used 200 warmup frames and nine samples
of 25 frames. Native allocating-record and scalar variants measured
**3.988099** and **3.979542 ms/frame**; original JS and the emitted port on
QuickJS measured **40.680771** and **59.612630 ms/frame**. Native frame allocation
counts remain **zero**. All 15 native function bodies per variant, input TS,
emitted JS, and saved frame-1/15/30 state are unchanged (control labels normalized
when comparing function bodies). Exact-bit checks passed for 304,212 native/port
values and 50,700 original density values. Artifacts are in
`target/navier-add-native`.

At that checkpoint the full default suite passed **55 tests**, with five optional/expensive tests
ignored; Clippy, formatting, and the QuickJS semantic fixture also passed.
The separate 20-frame guest profile is in `target/navier-add-profile`; it retains
safe-point bias and excludes native GC. Consolidated results, validation,
source hashes, and binary hashes are in `target/navier-add-results.json`.

### Checking generality with RayTrace and Richards

The generic JavaScript runner also exercises the unchanged Zoo RayTrace and
Richards sources. They are vendored beside NavierStokes from the same pinned
revision. RayTrace mixes floating-point arithmetic with constructors, prototype
methods, and temporary objects; Richards dispatches tasks through mutable object
graphs. Neither workload has TypeScript annotations or benchmark-specific
compiler rules.

RayTrace exposed general compatibility bugs before it could produce a valid
score. Constructors now install the instance prototype before invoking the body,
ignore primitive return values, and preserve explicitly returned objects and
their prototypes. Function values count as objects in these operations. Loose
equality now recognizes object identity; strict equality handles mixed Symbol
operands without an invalid Wasm cast. Symbol property reads on strings avoid
numeric-index conversion. The runtime adds `Math.max` and string-separator
`String.prototype.split`, including custom `Symbol.split` hooks. Number remainder
now uses binary floating-point long division, preserving fractions, subnormals,
signed zero, coercion order, and exceptional values. BigInt remainder remains
explicitly unsupported.

These additions do not establish full ECMAScript support. The string polyfill
retains JAWSM's existing receiver/call semantics; in particular, nullish receivers
passed with `.call` still undergo its global sloppy-mode substitution. There is
no RegExp engine. The strict native TypeScript subset is unchanged.

`tests/zoo.rs` runs each unmodified workload body once in all three numeric
optimization modes. RayTrace checks **2321**; Richards checks **2322 queued
packets and 928 holds**. The complete original harness is used separately for
performance, with no changes to the input source:

```sh
python3 scripts/bench-zoo-generalization.py --repetitions 5
# Add --skip-build when target/release/js is already current.
```

The script verifies source hashes, compiles all modules before timing, and runs
fresh Wasmtime/QuickJS processes serially in rotating order. Its three compiler
variants share all compatibility fixes and earlier binding/runtime optimizations:
`numbers-off` disables numeric-local inference and addition pairs;
`additions-off` disables only addition pairs; `optimized` enables both.
It saves raw output, modules, hashes, scores, and load averages in
`target/zoo-generalization/comparison.json`. Scores describe the generic path,
not native TS lowering or an eight-benchmark Zoo aggregate.

Five fresh processes per variant on 2026-10-23, with Wasmtime 47.0.0 and
QuickJS 2026-06-04 (higher scores are better):

| Workload | Numeric passes off | Numeric inference only | Both numeric passes | QuickJS | Combined gain | QuickJS lead |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| RayTrace | 79.3 | 82.0 | **82.1** | 3,083 | **3.53%** | **37.55×** |
| Richards | 275 | 275 | **277** | 1,511 | **0.73%** | **5.45×** |

These are medians. Richards's 0.73% difference is smaller than the observed
run-to-run variation: the baseline spans 269–279 and the optimized runs 276–284.
There is no clear Richards speedup. Addition pairs alone change the medians by
0.12% and 0.73%, respectively, with no meaningful demonstrated improvement.
RayTrace's modest gain comes almost entirely from the earlier numeric inference.
All 40 runs passed the stock checks with empty stderr. The machine was shared
and not CPU-isolated; this project's builds and tests finished before timing.
Together with the Navier audit, three of Zoo's eight selected stock workloads
are now verified on the generic runner. The other five were not assessed here.

A separate one-workload probe measures executed allocation instructions, not
CPU time. Script initialization precedes the counters; the complete workload,
including per-invocation scene construction and built-in checks, remains intact.
Reporting allocations are excluded.

| Workload | Number boxes, numeric passes off | Number boxes, numeric passes on | Total GC allocations, off → on |
| --- | ---: | ---: | ---: |
| One RayTrace scene | 997,832 | 817,254 | 5,337,237 → 5,156,659 |
| One Richards simulation | 43,520 | 40,483 | 84,484 → 81,447 |

Addition pairs remove **no further allocations** in either workload. Numeric
inference removes **18.1%** and **7.0%** of Number boxes respectively, but just
**3.4%** and **3.6%** of total allocations. RayTrace's multiplication/addition
expressions can already use inferred numeric results; Richards often stores its
arithmetic results immediately in object fields. Neither has NavierStokes's
volume of eligible dynamic addition intermediates.

The optimized probes also record over 72,000 scope allocations per RayTrace scene,
and 1,467,111 variable-map key comparisons per Richards simulation. These are
potential next targets, not CPU-time attribution. Inputs, instrumented WAT,
per-function Number counts, and raw output are retained in
`target/zoo-generalization-allocations-full`. `probe-zoo-navier.py` now accepts an
entry function name in its reusable `instrument` function; its Navier CLI and
default behavior are unchanged.

Separate guest profiles suggest property/name lookup, property-key conversion,
and scope/arguments construction as the next areas to investigate. RayTrace's
most sampled helper is `get_data_offset_str`; Richards's are `propertymap_get`
and `variablemap_get`. Profiles are in `target/zoo-generalization-profile`
(`raytrace/full.stderr` and `richards/stderr`). They have Wasm entry/loop
safe-point bias and exclude native GC, so the sample percentages are **not CPU
time shares**. Consolidated results and validation hashes are in
`target/zoo-generalization-results.json`.

Validation passed **60 default tests**, with five optional tests ignored, plus
Clippy, formatting, and the four new/extended semantic fixtures on QuickJS.
The native-path regression tests pass. A separate unchanged-harness Navier
audit reached frame 24 with checksum **77**; its score is excluded because it
ran concurrently with correctness tests. Logs are in
`target/generalization-full-tests.log`, `target/generalization-clippy.log`, and
`target/generalization-navier-audit.stdout`.

### Faster generic property and variable lookup

The generic backend now accelerates lookup in three places, without relying on
TypeScript annotations or recognizing benchmark functions:

- A compile-time hash index resolves dynamic UTF-16 strings to existing static
  name IDs. Hash collisions compare the complete string; names absent from the
  index retain the per-object interner path.
- Two 512-entry caches remember property-map and variable-map slot indices.
  Every hit checks the current map's bounds and live key before reading its
  current value. A miss uses the existing scan. The caches retain no objects,
  descriptors, values, prototype results, or missing-property results.
- Argument construction and array-like argument copying use canonical names
  for indices 0–31. Larger indices retain the formatting path. Property access
  still uses the normal lookup and getter behavior.

The slot arrays require 4 KiB of payload per instance and two startup GC
allocations. The immutable name index uses eight bytes per bucket, with a
power-of-two capacity at least twice the number of static strings; the small
index-offset table uses another 128 bytes, plus any missing numeric names.
Immutable lookup settings are specialized into the generated code. Static data
and scratch memory no longer overlap when a module's name table grows beyond
the old fixed scratch address.

`js --no-lookups` disables these three optimizations. Its runtime still includes
the accompanying correctness fixes: ordinary property deletion now evaluates
the receiver and key once, avoids invoking getters, respects configurability,
and compacts map entries. Computed global-object properties now take the object
path. These fixes do not establish full ECMAScript coverage; identifier,
private-field, and super-reference deletion remain unsupported.

`tests/lookups.rs` checks mutations, getters, prototype shadowing, Unicode and
embedded-zero names, interner collisions, global updates, and argument copying
across the 32-index boundary with lookup and binding optimization toggled. A
second case checks 1,200 names with collisions and scratch writes. The shared
fixture also runs on QuickJS.

For an unchanged-source comparison against a saved compiler:

```sh
python3 scripts/bench-zoo-generalization.py --skip-build --compare-lookups \
  --baseline-runner target/lookup-before/target__release__js \
  --benchmarks raytrace richards navier-stokes \
  --repetitions 3 --output target/zoo-lookups
```

The saved compiler and current compiler produce separate modules, all executed
by the same release host. The current compiler's disabled variant is a separate
control: it includes compatibility changes and is not a substitute for the
actual saved baseline.

Three fresh processes per engine/variant on 2026-10-23, with all builds/tests
finished before timing, gave these unchanged Zoo scores (higher is better):

| Workload | Saved compiler | New, lookups disabled | New default | QuickJS | Gain over saved compiler | QuickJS lead |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| RayTrace | 80 | 65 | **117** | 3,059 | **46.3%** | **26.15×** |
| Richards | 271 | 263 | **318** | 1,514 | **17.3%** | **4.76×** |
| NavierStokes | 1,184 | 1,103 | **1,203** | 3,567 | **1.6% (within variation)** | **2.97×** |

All 36 runs passed. RayTrace's saved-compiler scores span 78.5–81.2; all three
new-default runs score 117. Richards spans 269–275 before and 316–318 afterward.
NavierStokes's ranges overlap (1,144–1,211 before; 1,128–1,207 afterward), so
these runs establish no meaningful improvement there. This remains a shared
development machine, with no CPU isolation.

The disabled RayTrace control regresses relative to the saved compiler. The
cause is unresolved; its measured operation counts match the saved baseline.
Comparing only the new toggle would claim an 80% gain, so the reported gain is
the more conservative **46.3% against the actual saved compiler**. The complete
default change includes both lookup acceleration and the runtime fixes above.
Raw output, hashes, load averages, and module sizes are in
`target/zoo-lookups/comparison.json`. Default Wasm modules grow by 19,594 bytes
for RayTrace and 11,402 bytes each for Richards and NavierStokes; there is no
additional engine dependency. These are three individual workload scores, not
an eight-workload Zoo aggregate.

One complete workload invocation, with initialization and reporting excluded,
gives the following executed-operation counts. These are deterministic counts,
not time shares; the two startup cache allocations are excluded.

| Operation | RayTrace before → after | Richards before → after |
| --- | ---: | ---: |
| GC allocations | 5,156,659 → 3,428,696 (**−33.5%**) | 81,447 → 81,447 |
| Number boxes | 817,254 → 493,037 (**−39.7%**) | 40,483 → 40,483 |
| Variable-map key comparisons | 2,466,279 → 235,096 (**−90.5%**) | 1,467,111 → 41,315 (**−97.2%**) |
| Property-map key comparisons | 3,916,827 → 2,368,653 (**−39.5%**) | 1,321,838 → 591,031 (**−55.3%**) |
| Dynamic-to-static name lookups | 327,025 → 2,808 (**−99.1%**) | 0 → 0 |

The small-index path eliminates most of RayTrace's repeated argument-key
formatting and interning, including the temporary Numbers, strings, and arrays.
Richards benefits from shorter map searches without changing its allocations.
The caches remain bounded hints: workloads with continually changing layouts
can miss and fall back to scanning. The hash table accelerates names present in
the module; purely dynamic names still use the existing interner. No constant-time
lookup or universal speedup is claimed. Raw counters and the reproducible driver
are in `target/lookup-counts`.

Validation passes **62 default tests**, with five optional tests ignored, plus
Clippy and formatting. The lookup fixture passes both QuickJS and the final
release runner. The typed Navier–Stokes regression run remains allocation-free
during updates: **3.960 ms/frame** for native records and **3.955 ms/frame** for
the scalar variant (200 warmups, nine samples of 25 continuous frames).
Reference validation is bit-for-bit at frames 1, 15, and 30, with checksum 77.
QuickJS measures 42.874 ms/frame for the original JS and 58.656 ms/frame for the
TS7-emitted port in this separate fixed-work harness; these are not Zoo scores.
Native artifacts are in `target/lookup-native`; the consolidated report is
`target/lookup-results.json`.

### Direct argument buffers for `.apply`

`Function.prototype.apply` now fills its final `JSArgs` buffer directly. The
previous path called `array_from`, allocated a temporary JavaScript Array with
its property map and interner, then copied its elements into another buffer.
Plain object argument lists now avoid eight allocations per call: two
element arrays, the Array object, its PropertyMap and Interner, and their three
backing arrays. The final call buffer remains independent of the source.

The implementation follows the array-like access order in
[Function.prototype.apply](https://tc39.es/ecma262/multipage/fundamental-objects.html#sec-function.prototype.apply)
and [CreateListFromArrayLike](https://tc39.es/ecma262/multipage/abstract-operations.html#sec-createlistfromarraylike):
it checks callability first, treats nullish argument lists as empty, reads and
normalizes length once, and reads indexed properties in ascending order.
It does not consult `Symbol.iterator`. Array holes can resolve inherited
properties, explicit `undefined` shadows them, and indexed getters can change
later elements or resize the source before subsequent reads. Getter errors
propagate before the target function is invoked.

This runtime supports at most **65,536 arguments per `.apply` call**. Longer
normalized lengths raise `RangeError` before index reads or buffer allocation;
fractional, negative, NaN, and infinite lengths cannot reach an unchecked Wasm
integer conversion. This is an implementation limit, not an ECMAScript length
limit. The generic runner retains its other existing coverage and call/receiver
limitations. This change does not yet eliminate materialized `arguments`
objects or ordinary call buffers.

`tests/apply.rs` runs a shared semantic fixture with binding and lookup passes
enabled/disabled, and checks the argument limit separately. The shared fixture
also passes QuickJS; it covers getters, coercion order, source mutation,
inheritance, holes, ignored iterators, invalid inputs, forwarding, and overridden
`.apply` methods.

One complete RayTrace scene now performs **2,895,944 GC allocations**, down
from 3,428,696: **532,752 fewer (15.54%)**, exactly eight for each of its 66,594
`.apply` calls. Array-object allocations fall from 66,597 to 3, element-array
allocations from 133,198 to 10, and PropertyMap/Interner allocations each fall
from 201,191 to 134,597. Number boxes, scopes, materialized `arguments` objects,
and final call buffers remain unchanged. Richards performs no `.apply` calls;
its allocation counts remain unchanged. These are executed-operation counts,
excluding initialization and reporting, not time shares. Inputs, instrumented
modules, and a reproducible driver are saved in `target/apply-counts`.

For an unchanged-source comparison with the compiler saved before this change:

```sh
python3 scripts/bench-zoo-generalization.py --skip-build --compare-baseline \
  --baseline-runner target/apply-before/target__release__js \
  --benchmarks raytrace richards navier-stokes \
  --repetitions 3 --output target/zoo-apply
```

This comparison mode runs only the saved compiler, current compiler, and
QuickJS. Both compilers' Wasm output runs through the same release execution
host. Inputs remain the pinned, unmodified Zoo scripts; all modules compile
before serial timing runs in rotating order.

Three fresh processes per engine/variant on 2026-10-23 gave these medians
(higher Zoo scores are better):

| Workload | Saved compiler | Direct `.apply` | QuickJS | Change |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 118 | **134** | 2,986 | **+13.6%** |
| Richards | 317 | 310 | 1,487 | −2.2%, within observed variation |
| NavierStokes | 1,194 | 1,191 | 3,488 | −0.3%, within observed variation |

RayTrace scores span 117–118 before and 131–134 afterward. QuickJS remains
22.28× ahead on this workload. The initial Richards ranges overlap (312–317
before, 294–320 afterward). Because its allocation and lookup counts are
unchanged, a separate seven-process recheck used the same already-compiled
modules in alternating order: **both medians were 316**. It establishes no
meaningful Richards change. The NavierStokes ranges also overlap (1,080–1,202
before, 1,129–1,210 afterward). These measurements come from a shared development
machine without CPU isolation; this project's builds and tests completed before
timing. All 27 primary runs and 14 Richards recheck runs passed. This is not an
aggregate Zoo score.

Each generated module grows by 1,393 bytes. Primary results, source/module
hashes, raw output, and load averages are in `target/zoo-apply`; the Richards
recheck is in `target/apply-richards-repeat`.

Validation passes **64 default tests**, with five optional tests ignored, plus
Clippy and formatting. The final release runner and QuickJS both pass the shared
`.apply` fixture. Typed Navier–Stokes remains at **3.978 ms/frame** for native
records and **3.962 ms/frame** for scalar lowering, with zero GC allocations
during updates. Bit-for-bit reference validation passes at frames 1, 15, and 30,
including checksum 77. Native artifacts are in `target/apply-native`; the
consolidated report is `target/apply-results.json`.

### Guarded forwarding of `arguments`

An ordinary function with no formal parameters and a body consisting only of
`return target.apply(receiver, arguments)` (or its expression-statement form)
can now forward its incoming argument buffer without constructing an arguments
object. The other operands must be literals, binding reads, or named property
chains. Functions with other argument uses, formal parameters, computed keys,
calls in those operands, suspension, or arrow-function semantics stay on the
ordinary path. This is a general syntax/proof rule, with no benchmark names.

The resolved method is checked against the original builtin `.apply` **by object
identity**. A matching call checks the target and argument limit, copies into
one fresh `JSArgs` buffer, and invokes it directly. That copy remains necessary:
incoming buffers can be reused by callers, and suspended callees can retain
their own arguments. An overridden or getter-provided method instead receives
a newly materialized arguments object with the original receiver. That object
can escape or be mutated. Property getters still run in source order.

The binding pass can then remove the wrapper's unused scope and variable map.
`js --no-forwarding` disables this transformation; disabling binding optimization
also disables it. The generated WAT reports how many functions qualified.

This change also fixes ordinary call evaluation: capture the callee and method
receiver before evaluating arguments, preserve that receiver if an argument
reads the same function from another object, and raise TypeError for nullish
method receivers before argument evaluation. Constructor prototype lookup still
happens after argument evaluation. Materialized arguments now have a
non-enumerable, writable, configurable `length`, and `Object.keys` filters out
non-enumerable own properties. These fixes do not establish complete arguments,
strict-mode, object-enumeration, or call semantics.

For one complete RayTrace scene, excluding startup/reporting:

| Executed allocation or call | Before | After |
| --- | ---: | ---: |
| Total GC allocations | 2,895,944 | **1,507,611 (−47.94%)** |
| Materialized arguments objects | 67,989 | 1,395 |
| Scopes | 72,167 | 5,573 |
| PropertyMaps (also Interners) | 134,597 | 68,003 |
| JSArgs buffers | 292,221 | 225,627 |
| Number boxes | 493,037 | 358,454 |
| Generic `.apply` calls | 66,594 | 0 |
| Guarded forwarding calls | 0 | 66,594 |

Removing an unused initial Number allocation in arguments construction accounts
for 67,989 of the savings; with forwarding disabled, the current runtime performs
2,827,955 allocations. Richards stays at 81,447 allocations in all three variants.
The scene checksum remains 2321. Counts and the reproduction driver are in
`target/forward-counts`; these are operation counts, not allocation sizes or CPU
time shares.

Three fresh, serial processes per variant on 2026-10-24, using unchanged pinned
Zoo scripts and the same Wasmtime 47 release host, gave these medians:

| Workload | Saved direct-apply compiler | Forwarding | QuickJS | Change |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 136 | **262** | 3,001 | **+92.6%** |
| Richards | 309 | 310 | 1,488 | +0.3% |
| NavierStokes | 1,159 | 1,183 | 3,383 | +2.1% |

RayTrace ranges are 136–138 before and 257–263 afterward; QuickJS's remaining
lead is **11.45×**. The smaller Richards/Navier changes are not established gains
on this shared machine. Builds and tests finished before timing, run order
rotated, and all 27 runs passed. No aggregate Zoo score is claimed.

```sh
python3 scripts/bench-zoo-generalization.py --skip-build --compare-baseline \
  --baseline-runner target/forward-before/target__release__js \
  --benchmarks raytrace richards navier-stokes \
  --repetitions 3 --output target/zoo-forward
```

Raw measurements, hashes, module sizes, and load averages are in
`target/zoo-forward`; Wasm grows by 1,676 bytes for RayTrace, 1,443 for Richards,
and 1,386 for NavierStokes. The final compiler and native runner from this
milestone are preserved in `target/coverage-before`.

All **67 default tests pass**, with five optional tests ignored, plus Clippy and
formatting. The forwarding fixture covers builtin guards, overrides/getters,
escaping objects, independent calls, constructors, and rejected optimization
forms; the call fixture covers evaluation order and receiver preservation.
The final release runner and QuickJS both pass these fixtures and the `.apply`
fixture. Typed Navier stays at **3.987 ms/frame** (native records) and **3.981 ms/frame**
(scalar), with zero update allocations and bit-exact validation at frames 1,
15, and 30, including checksum 77. Artifacts are in `target/forward-native`;
the consolidated report is `target/forward-results.json`.

### Expanding Zoo coverage

The coverage audit uses the same pinned Zoo revision and distinguishes compilation,
a checked workload invocation, and a complete stock timed run. DeltaBlue already
passed its chain/projection checks. Splay's 8,000-node tree also passed its size,
ordering, and uniqueness checks; its full harness additionally needed `Math.round`
to report latency. Crypto exposed compiler and library gaps before its original
RSA encrypt/decrypt check could pass.

The compiler fixes apply to ordinary JavaScript programs:

- Tarnik's instruction cursor now recognizes integer shifts as binary operations.
  The old unary stack effects split initializers incorrectly during var hoisting.
  The small `tarnik-ast` subtree is vendored at the original pinned revision;
  provenance and the local patch are in `vendor/tarnik-ast/FERROSCRIPT.md`.
- Missing `for` conditions mean an unconditional loop. Bitwise assignments
  (`&=`, `|=`) are distinguished from logical assignments (`&&=`, `||=`), whose
  right operands can be skipped. Ordinary binary bitwise operations evaluate
  both operands before coercing either.
- Literal strings and property names retain their UTF-16 code units, including
  lone surrogates. Builtin methods receive explicit nullish `this` values for
  their own receiver checks; ordinary sloppy functions retain global-this
  substitution. This does not implement complete strict-mode or bound-function
  semantics.

Runtime additions include `Math.round`, `Math.min`, `Math.random`, `parseInt`
(also exposed as the same `Number.parseInt` function), `String.prototype.charAt`,
`charCodeAt`, and `String.fromCharCode`. Character operations use UTF-16 units
and perform coercions in order. The Math implementations preserve NaN, infinities,
and signed zero; random values come from the Rust host's `rand` generator and
remain replaceable by Zoo's deterministic generator.

`Math.round` follows the [rounding rules](https://tc39.es/ecma262/multipage/numbers-and-dates.html#sec-math.round),
including negative zero and values adjacent to half-integers. Integer parsing
follows [parseInt's coercion and prefix rules](https://tc39.es/ecma262/multipage/global-object.html#sec-parseint-string-radix).
Small exact integers take a numeric fast path; larger values use the existing
base-2^24 integer limbs and one final ties-to-even rounding to binary64. This
also supports explicit `Number(BigInt)` conversion. Implicit BigInt-to-number
conversion raises TypeError, and unary negation now handles numeric coercion
and BigInt. Whitespace trimming now checks the trailing index correctly and
recognizes ECMAScript whitespace and line terminators.

`js --run-wasm-metered module.wasm` provides a diagnostic run with the existing
100-million-instruction fuel limit. Use ordinary `--run-wasm` for guest timing;
fuel instrumentation is excluded from all reported scores.

New unchanged sources and their hashes are listed in `vendor/javascript-zoo`.
The measurement script supports `--current-only` and records both Splay throughput
and `SplayLatency` separately. Earley–Boyer still stops at dynamic `eval`, and
RegExp at unsupported regular-expression literals. This remains partial
ECMAScript coverage, not a claim of ES2024 conformance or an aggregate Zoo score.

The first coverage run (2026-10-24) completed all six stock workloads, with
three fresh processes per engine and no overlapping builds. Higher is better:

| Workload | Before coverage changes | Coverage baseline | QuickJS | QuickJS / coverage |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 266 | 193 | 3,013 | 15.61× |
| Richards | 308 | 303 | 1,495 | 4.93× |
| Navier–Stokes | 1,188 | 1,194 | 3,526 | 2.95× |
| DeltaBlue | — | 314 | 1,384 | 4.41× |
| Splay throughput | — | 588 | 5,427 | 9.23× |
| Crypto | — | 281 | 1,705 | 6.07× |

Splay latency scored 603 versus QuickJS's 12,235. These are individual workload
scores, not a suite aggregate. This run exposed a substantial RayTrace regression;
the heap-sizing diagnosis below explains most of it, with final runtime
measurements pending.
The small Richards/Navier differences do not establish a performance change.
Raw results are in `target/zoo-coverage-regression`, `target/zoo-coverage`, and
`target/coverage-results.json`.

Validation passed 76 tests with five optional tests ignored, plus Clippy and
formatting. Both native TypeScript Navier variants retain exact IEEE-754 state
at frames 1, 15, and 30 and checksum 77; their medians were 4.027 and 3.975 ms/frame,
with zero timed-frame GC allocations. An independent 216-case integer-parsing
check agrees with Python integer-to-binary64 conversion and QuickJS.

A separate allocation audit counts one original workload invocation, excluding
setup and reporting: DeltaBlue creates 435,553 GC objects; Splay's 80 tree
modifications create 147,126; Crypto encrypt/decrypt creates about 13.7 million.
About 99% of Crypto's objects are Number boxes, with 12.1 million in `am3` alone.
Crypto's random padding can change these counts between runs. These are executed
allocation instructions, not allocation bytes or CPU-time attribution.

### Unboxed integer conversions

The existing numeric-local proof now also feeds `ToInt32` directly with an `f64`.
This removes a temporary Number box and the redundant `ToNumber` dispatch. The
unboxed helper is derived from the runtime's actual integer-conversion body;
its parameter, result, local type, and conversion prefix are checked before the
pass applies. Unknown and mixed values retain their existing coercions and
side effects. This is a general representation optimization, with no workload
names or cryptography-specific rules.

An initial three-process stock comparison on 2026-10-24 raised Crypto's median
from **282 to 500 (+77.3%)**. QuickJS scored 1,761, narrowing its lead from 6.24×
to **3.52×**. RayTrace was 193 before and 194 after; this does not recover the
separate coverage regression noted above. All 77 tests pass, with five optional tests ignored; Clippy and formatting
also pass. The remaining stock medians were:

| Workload | Before integer conversion pass | After | QuickJS |
| --- | ---: | ---: | ---: |
| Richards | 299 | 307 | 1,520 |
| Navier–Stokes | 1,198 | 1,273 | 3,605 |
| DeltaBlue | 313 | 319 | 1,411 |
| Splay throughput | 569 | 568 | 5,794 |

Navier's advection loops also use integer conversion; its three after samples
(1,252–1,277) exceed the before range (1,193–1,199). The smaller Richards and
DeltaBlue differences overlap their sample ranges and do not establish gains.
Splay throughput and latency are effectively unchanged in this run. Modules from both compilers use the same release
Wasmtime host; `--compiler` in `bench-zoo-generalization.py` allows compiler and
execution-host binaries to be selected independently and records both hashes.

For a reproducible allocation comparison, a separate driver fixes `Math.random`
only while the original Crypto RNG pool is initialized, then calls the original
Zoo RNG reset and encrypt/decrypt workload. No timing score uses this driver.
Number boxes fall from **13,524,929 to 5,797,718 (−57.1%)**; total GC allocations
fall from 13,668,586 to 5,941,375. Exactly 7,727,211 conversions use the unboxed
path. Other counted operations and allocations are unchanged. The boundary
fixture checks signed/unsigned wraparound, fractions, nonfinite values, signed
zero, and mixed objects with coercion side effects; a numeric recurrence loop
now needs only its final return box.

Raw results are in `target/zoo-integer-screen`, `target/integer-counts`, and
`target/integer-results.json`.

### Copying collector heap growth

A separate diagnostic exposed a large sensitivity to heap sizing. Forcing one
1 MiB temporary array allocation during startup, outside the timed workload,
raised the coverage build's first stock RayTrace score from 195 to 1,558. The
pre-coverage build also improved, from 264 to 1,594. These are diagnostic single
runs, not the final runtime comparison, and the extra allocation is not part of
the compiler or the production runtime.

Wasmtime 47's copying collector divides physical capacity between two
semi-spaces. Its failed allocation requests already include space for both
copies, but the growth decision used the unscaled live-object size. That lets
the active half remain nearly full: a small increase in library objects can
cause much more frequent collection even when the timed allocation count is
unchanged. The relevant upstream code is the
[copying collector](https://github.com/bytecodealliance/wasmtime/blob/39d67168cdb6911ffdc961381314b6fed62e3c93/crates/wasmtime/src/runtime/vm/gc/enabled/copying.rs)
and the [heap-growth decision](https://github.com/bytecodealliance/wasmtime/blob/39d67168cdb6911ffdc961381314b6fed62e3c93/crates/wasmtime/src/runtime/store/gc.rs).

The local Wasmtime 47 patch converts live bytes to required physical capacity
before growth decisions, accounting for the other semi-space. Actual allocated
bytes remain available separately, and collectors without that reserve retain
their previous behavior. Growth remains adaptive and obeys the embedder's
memory limits; no fixed benchmark heap size is installed.

At the time of this experiment, the published 47.0.0 crate was vendored in `vendor/wasmtime`, retaining its license
and normalized manifest. `ferroscript-provenance.json` records the original file
hashes and source revision; `ferroscript.patch` contains the four-file change.
Only the source of the pinned Wasmtime package changes in `Cargo.lock`.
A retained-array/allocation-churn regression test fails on the unpatched runtime
and passes with the patch. A second test verifies collection still succeeds when
the memory limiter prevents growth. All **79 tests pass**, with five optional
tests ignored; Clippy and formatting also pass.

The release comparison runs each unchanged stock workload in three fresh
processes per engine, using **identical Wasm bytes** for the old and patched
hosts. The harness reuses compiled artifacts because the upstream WAT serializer
currently emits globals in hash-map order. No builds or tests overlap timing.
The integer-conversion optimization is enabled in both variants:

| Workload | Unpatched Wasmtime | Patched Wasmtime | Speedup | QuickJS | QuickJS / patched |
| --- | ---: | ---: | ---: | ---: | ---: |
| RayTrace | 193 | 1,281 | 6.64× | 2,998 | 2.34× |
| Richards | 302 | 393 | 1.30× | 1,494 | 3.80× |
| Navier–Stokes | 1,256 | 2,709 | 2.16× | 3,389 | 1.25× |
| DeltaBlue | 317 | 349 | 1.10× | 1,386 | 3.97× |
| Splay throughput | 596 | 905 | 1.52× | 5,460 | 6.03× |
| Crypto | 502 | 892 | 1.78× | 1,734 | 1.94× |

Splay latency rises from 606 to 837; QuickJS scores 11,867. These remain individual
scores from six of the eight selected workloads, not a complete Zoo score.

The space/time tradeoff is visible in Splay: median peak process RSS rises from
**1.03 GiB to 1.99 GiB**, versus QuickJS's 143.5 MiB. The other five patched runs
peak at roughly 32–43 MiB, with changes of about −1 to +5 MiB versus the old host.
These are GNU time's whole-process peaks, including JIT compilation and setup;
they do not measure the guest heap alone. Per-object metadata remains a large
source of memory overhead and is the next target.

Raw scores, module/host hashes, process metrics, diagnostics, and validation are
in `target/zoo-gc-growth` and `target/gc-growth-results.json`. Native TypeScript
Navier–Stokes retains exact state at frames 1, 15, and 30, checksum 77, and zero
frame GC/Number allocations. Its typed/scalar medians are **3.990/4.001 ms/frame**
versus QuickJS original/TS7-port medians of 43.600/66.386 ms/frame; artifacts are
in `target/gc-native`.

### Lazy object metadata

Property maps now allocate their symbol entries and dynamic-name interner on
first use. Empty maps share zero-length backing arrays, and object literals
reserve space from their number of definitions. Later insertions still grow
the arrays normally. Object-rest coverage also caught and fixed an interner
clone loop that did not advance, shared mutable property descriptors between
copies, and symbol-key classification errors.

Executed GC allocation counts fall from **1,507,567 to 1,304,540** per RayTrace
scene (−13.5%), **145,286 to 118,486** per Splay invocation (−18.4%), and
**435,553 to 403,526** per DeltaBlue invocation (−7.4%). Richards changes only
slightly, from 78,455 to 78,335. These count allocations, not allocated bytes;
setup and reporting are excluded.

Three fresh-process runs per variant use the same GC-corrected release host
and unchanged pinned Zoo sources:

| Workload | Before | Lazy metadata | QuickJS |
| --- | ---: | ---: | ---: |
| RayTrace | 1,283 | 1,535 | 3,062 |
| Richards | 394 | 404 | 1,509 |
| Navier–Stokes | 2,724 | 2,754 | 3,379 |
| DeltaBlue | 338 | 344 | 1,380 |
| Splay throughput | 998 | 1,480 | 5,623 |
| Crypto | 883 | 855 | 1,702 |

RayTrace's 19.6% improvement has disjoint observed ranges. Splay is much
noisier: 636–1,408 before and 991–1,584 after; even QuickJS has one slow sample.
Its peak process RSS remains about **2 GiB**. The small changes in Richards,
Navier–Stokes and DeltaBlue are within run variability, and Crypto's median is
3.2% lower. This change reduces work but does not solve Splay's memory cost.

The dynamic-name/symbol/copy fixture passes with bindings and lookups both on
and off, and its output matches QuickJS. Reports and compiler snapshots are in
`target/metadata-results.json`, `target/metadata-counts`, `target/zoo-metadata`,
and `target/metadata-after`. Complete regression validation is recorded with
the following constant-pooling change.

### Immutable numeric constants

The generic compiler now reuses up to 256 boxed numeric constants per module.
The Wasm `Number.value` field is immutable, so the validator rejects accidental
in-place updates. Pool keys use exact binary64 bits to distinguish signed zero;
nonfinite constants remain unpooled. Wrapper objects and arrays retain their
independent identities. `--no-constants` disables this optimization.

The pass runs after numeric lowering and follows constant values through
temporary locals within a straight-line block. It discards those facts at
control-flow boundaries. Calculated values still use the ordinary allocation
path. This preserves the benefits of unboxed arithmetic while avoiding fresh
boxes for literals stored in arrays, objects, or argument lists.

| One workload invocation | Number boxes before | With constant reuse |
| --- | ---: | ---: |
| Splay | 36,483 | 5,843 |
| RayTrace | 358,414 | 192,199 |
| Richards | 37,491 | 24,534 |
| DeltaBlue | 79,046 | 70,147 |
| Crypto | 5,797,718 | 5,638,615 |

These comparisons already include lazy metadata. Setup and reporting are
excluded; Crypto uses the same diagnostic RNG-pool seed in both variants,
followed by Zoo's original RNG reset. Timed stock sources remain unchanged.
Raw allocation reports are in `target/constants-counts`.

The combined metadata/constant changes pass **84 tests**, with five optional
tests ignored, plus Clippy and formatting. Tests cover signed zero, numeric
aliases, branch/loop invalidation, distinct wrapper objects, the pool-size
bound, and rejecting a mutable Number representation. The semantic fixture
also matches QuickJS. Validation logs use the `target/constants-` prefix.

Fresh-process release medians on unchanged stock sources, with the same host
for both compiler variants (three runs each, seven for Splay):

| Workload | Lazy metadata only | With constant reuse | QuickJS |
| --- | ---: | ---: | ---: |
| RayTrace | 1,542 | 1,552 | 3,038 |
| Richards | 410 | 411 | 1,522 |
| Navier–Stokes | 2,716 | 2,846 | 3,571 |
| DeltaBlue | 342 | 344 | 1,398 |
| Splay throughput | 1,487 | 1,702 | 5,756 |
| Crypto | 860 | 875 | 1,710 |

Splay improves **14.5%**, with disjoint ranges of 1,434–1,514 before and
1,690–1,734 after. Its median peak process RSS falls from **2,075 MiB to
1,055 MiB**, versus QuickJS's 144 MiB. RayTrace and Richards remain essentially
flat despite fewer allocations; Navier–Stokes's median rises 4.8%, while its
observed ranges slightly overlap. Allocation counts alone do not establish
equivalent CPU-time savings.

Raw scores, process peaks, and module/binary hashes are in `target/zoo-constants`
and `target/zoo-constants-splay`; the frozen compiler and host are in
`target/constants-after`. Builds and tests do not overlap timing.
`target/constants-results.json` collects the comparisons and validation.
Native TypeScript Navier–Stokes still matches exact state at frames 1, 15, and
30, with checksum 77 and zero frame allocations. Its typed/scalar medians are
**3.950/3.960 ms/frame**, versus QuickJS original/TS7-port medians of
41.549/58.648 ms/frame (`target/constants-native`).

### Wasmtime inlining and compiler scratch memory

The default host now enables Wasmtime 47's full Cranelift inlining. Three
fresh-process runs per engine, using **identical Wasm bytes** and unchanged Zoo
sources, produced these median scores:

| Workload | Inlining off | Inlining on | QuickJS |
| --- | ---: | ---: | ---: |
| RayTrace | 1,550 | 1,746 | 3,025 |
| Richards | 410 | 454 | 1,518 |
| Navier–Stokes | 2,800 | 3,242 | 3,406 |
| DeltaBlue | 340 | 388 | 1,411 |
| Splay throughput | 1,583 | 1,672 | 5,558 |
| Crypto | 869 | 933 | 1,716 |

This is a throughput choice: the diagnostic screen shows about 1.7–1.9× the
compilation time and about 1.6× the serialized native artifact size. The
intrinsics-only mode provided no useful gain on these workloads.
`target/inlining-results.json` and `target/zoo-inlining` contain the repeated
comparison. Native TypeScript Navier–Stokes still matches exact state and
allocates nothing per frame, at 3.876/3.842 ms per typed/scalar frame
(`target/inlining-native`).

Inlining exposed another Wasmtime memory issue: its Cranelift scratch cache
kept one compiler context per function after compilation. The local
`wasmtime-internal-cranelift` patch bounds that cache to available parallelism.
A live-allocation regression test grows a module from 64 to 512 exported
functions and subtracts the equivalent non-inlining compiler's allocations.
The extra retained allocation grows from 2.6 MB to 20.8 MB without the patch;
with the patch it remains 426 KB. Concurrent compilations and reuse of a
previously compiled module are also tested.

On the same six saved stock modules, the patched diagnostic screen retains
about **89–114 MiB** of process RSS after dropping the guest store, versus
**131–182 MiB** before the patch. Scores remain similar. The bound limits the number of cached contexts, not their individual sizes
or compilation peak memory; the allocator can also retain freed pages. Full
inlining still consumes considerably more memory than disabling it
(roughly 30–38 MiB after store destruction in that screen).
`target/context-cache-results.json` records the comparison; upstream source
hashes and the patch are under `vendor/wasmtime-internal-cranelift`.

For a different memory/startup budget, select the engine mode explicitly:

```sh
target/release/js --run-wasm-inlining no program.wasm
target/release/js --inspect-wasm-inlining yes program.wasm
```

Embedding code can create its own Wasmtime `Engine` and `Module`, then call
`execute_javascript_module(&module)`. Each invocation creates a fresh guest
store, while the compiled module can be reused. This helper requires an
engine with fuel metering disabled. The diagnostic CLI reports compilation
time, execution time, serialized artifact size, and Linux resident memory.

### Empty internal argument buffers

The generic compiler shares a single zero-length `JSArgs` buffer for statically
empty calls. A fixed-length empty array has no elements to mutate; observable
JavaScript `arguments` objects are still created separately for every call.
Nonempty and dynamically sized buffers retain their ordinary allocation path.
The pass also covers empty calls inside the shared runtime, including getters
and conversion hooks. `--no-empty-args` disables it for comparison.

Semantic checks exercise escaped arguments, constructors, reentrant calls,
overridden `.apply`, nonempty calls, and independently suspended generators,
with sharing and binding optimization both enabled and disabled. The fixture
also matches QuickJS. Together with full Wasmtime inlining and the compiler
cache bound, the complete suite passes **87 tests**, with five optional tests
ignored, plus Clippy and formatting (`target/empty-args-full-tests.log`,
`target/empty-args-clippy.log`, and `target/empty-args-fmt-check.log`).

### Captured update references and Crypto correctness

Repeated stock timing exposed an intermittent Crypto round-trip failure. The
translator evaluated property receivers and indices separately when reading
and writing an increment/decrement target. For example, starting with
`a = [10, 20, 30]` and `i = 0`, `a[++i]++` incorrectly produced `i = 2` and
`a = [10, 20, 21]`. JavaScript requires `i = 1` and `a = [10, 21, 30]`.

Updates now use the assignment translator's captured reference, so simple
property receivers and index expressions are evaluated once before the read
and write. This fixes Crypto's rare `x_array[++j]++` carry-propagation path.
The direct regression covers all four increment/decrement forms, used and
unused expression results, side effects, accessors, and getter exceptions.

A deterministic initial RNG pool reproduces the old failure at seed 0,
round 20, with the preceding compiler as well as the empty-buffer compiler.
Disabling numeric optimization, addition pairs, binding optimization, numeric
constants, lookups, or Wasmtime inlining individually does not remove it.
The fix passes **32 pools × 24 encryption/decryption rounds = 768 round trips**,
with output matching QuickJS. The fixed first 21 rounds are now part of the
permanent Zoo regression test. Artifacts are in `target/crypto-failure`.

Earlier Crypto scores record successful individual samples; those checks did
not expose this defect. `target/zoo-empty-args` is an **aborted comparison**,
not a completed performance result. The replacement comparison applies the
reference fix to every variant and changes only the optimization switches.

### String concatenation

Concatenation now copies literal UTF-16 data directly into its result rather
than first materializing temporary heap strings. Dynamic string segments use
Wasm `array.copy`. Both operands still undergo primitive conversion in source
order, and non-string conversions retain their exception behavior. The result
is still a distinct internal string buffer. `--no-strings` selects the previous
conversion/copy path, while preserving correctness fixes.

The accompanying template-literal fix inserts UTF-16 interner data directly,
matching ordinary string literals. Display conversion previously changed lone
surrogates into escape text. Tests cover literal/dynamic operand combinations,
empty strings, embedded NULs, surrogate pairs and lone surrogates, primitive
coercions, conversion hooks, and Symbol errors. Their fixture matches QuickJS.

For a controlled comparison of both allocation optimizations:

```sh
python3 scripts/bench-zoo-generalization.py --skip-build \
  --compare-args-strings --benchmarks raytrace richards navier-stokes deltablue splay crypto \
  --repetitions 4 --process-metrics --output target/zoo-args-strings
```

The complete corrected suite passes **89 tests**, with five optional tests
ignored, plus Clippy and formatting. Logs use the `target/strings-updates-`
prefix. The 768-round Crypto stress check is additional.

The variants are `both-off`, `empty-args-only`, and `optimized`, plus QuickJS.
Four repetitions rotate every engine through every execution-order position.
All use the same corrected compiler and host. Setup and compilation are
excluded from guest scores; process peak RSS includes them.

Four fresh-process repetitions per engine on the unchanged stock sources:

| Workload | Both off | Empty buffers only | Both enabled | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1,747 | 1,753 | 1,744 | 3,054.5 |
| Richards | 455 | 471 | 465 | 1,506.5 |
| Navier–Stokes | 3,193 | 3,204 | 3,198 | 3,554 |
| DeltaBlue | 385.5 | 399.5 | 400 | 1,392 |
| Splay throughput | 1,700.5 | 1,777.5 | 1,987 | 5,534.5 |
| Crypto | 939 | 927 | 934 | 1,715 |

All Ferroscript variants include full inlining, the bounded compiler cache,
and the update-reference fix. Combined gains are **16.8% for Splay**, 3.8% for
DeltaBlue, and 2.2% for Richards; the other medians are essentially flat.
Splay's combined ranges are disjoint: 1,676–1,809 before versus 1,908–2,105
after. Its empty-buffer-only range overlaps the control, so that part of the
Splay gain is less certain. Peak process RSS remains about **1.11 GiB** for
Splay, versus QuickJS's 144 MiB. These changes improve allocation work without
reducing the retained payload's size.

Per workload invocation, Richards falls from 65,378 to 39,149 GC allocations
(−40.1%), DeltaBlue from 394,627 to 316,090 (−19.9%), and Splay from 87,846 to
76,564 (−12.8%). String concatenation removes 5,120 temporary String objects
and 5,120 character arrays in Splay; its string/character-array counts fall
from 10,320/10,400 to 5,200/5,280. Large allocation-count reductions do not
imply equally large time savings. Counts exclude setup and reporting.

Native TypeScript Navier–Stokes matches exact state at frames 1, 15, and 30,
with checksum 77 and zero frame GC/Number allocations. Typed/scalar medians
remain **3.833/3.862 ms/frame**, versus QuickJS original/TS7-port medians of
44.216/61.967 ms/frame. This is a native-port measurement, not a Zoo score.

Reports: `target/args-strings-results.json`, `target/args-strings-counts`,
`target/zoo-args-strings`, and `target/args-strings-native`. Compiler/host
snapshots and source hashes are in `target/args-strings-after`.

A separate hardware profile points to the next costs: own/property lookup
accounts for about 43% of sampled user cycles in Richards and 36% in DeltaBlue;
boxed and unboxed ToInt32 helpers account for about 19% in Crypto. Splay spends
about 60% in the copying collector's forwarding, scanning, kind checks and
collection driver. These are diagnostic samples from one process per workload,
with the first second excluded; setup/teardown may contribute and inlining
can move attribution to a caller. Raw reports are in
`target/args-strings-profiles`.

### Property traversal, nullish equality, and integer conversion

Three small runtime changes follow those profiles. Property lookup returns an
own hit immediately and resolves prototypes only after a miss. Loose equality
handles null/undefined before the other type and coercion cases. ToInt32 uses
guarded i64 truncation followed by i32 wrapping for finite inputs in
`[-2^63, 2^63)`, retaining the modulo/nonfinite path outside that range. The
unboxed numeric helper is derived from the same conversion body.

Three rotated fresh-process repetitions on the unchanged stock scripts, using
the same release Wasmtime host for the preceding and current compilers:

| Workload | Before | After | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1,773 | 1,993 | +12.4% | 3,016 |
| Richards | 473 | 610 | +29.0% | 1,504 |
| Navier–Stokes | 3,245 | 3,239 | −0.2% | 3,406 |
| DeltaBlue | 401 | 459 | +14.5% | 1,400 |
| Splay throughput | 1,979 | 1,972 | −0.4% | 5,452 |
| Crypto | 940 | 1,050 | +11.7% | 1,715 |

The four improving workloads have disjoint before/after ranges. Navier–Stokes
and Splay overlap and are effectively flat. Peak RSS is similar: roughly
92–117 MiB for the smaller Ferroscript workloads and 1.11 GiB for Splay.
These are combined gains; this comparison does not isolate each change.
QuickJS remains ahead on all six medians, and the other two Zoo workloads
remain unsupported. No aggregate Zoo score is claimed.

The full suite passes **91 tests**, with five optional tests ignored, plus
Clippy and formatting. New checks cover 395 binary64 values through boxed and
unboxed integer conversions, nullish equality without coercion hooks, and
inherited methods/getters across property mutation. The string test's
`optimize_strings` option is now correctly passed to the compiler, exercising
both concatenation implementations. Native TypeScript Navier–Stokes retains
exact state at frames 1/15/30 and zero frame GC/Number allocations, at
**3.875/3.881 ms/frame** for typed/scalar variants. QuickJS takes
43.277 ms on the original and 60.993 ms on the TS7 port in this separate test.

Reports and frozen binaries: `target/runtime-fast-paths-results.json`,
`target/zoo-runtime-fast-paths`, `target/runtime-fast-paths-tests`,
`target/runtime-fast-paths-native`, and `target/runtime-fast-paths-after`.

### Skipping absent own properties

Property maps now carry a 64-bit membership filter. After a positive slot hint
misses, an unset bit proves that the key is absent and skips the entry scan.
Insertion sets the bit after resolving the map's interned key; cloning copies
the filter. Deletion leaves stale bits, and collisions use the ordinary scan.
No property value, descriptor, prototype, or guest object is cached. Large or
heavily mutated maps can saturate the filter and lose its benefit. Each map
gains an i64 field; `--no-lookups` disables the filtering along with the other
lookup accelerations.

Four rotated fresh-process runs, comparing the preceding runtime with the
filter on unchanged sources, gave these median scores:

| Workload | Before | Filter | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 1,984.5 | 2,038.5 | +2.7% | 2,982.5 |
| Richards | 604 | 635.5 | +5.2% | 1,484 |
| Navier–Stokes | 3,162 | 3,176 | +0.4% | 3,293 |
| DeltaBlue | 454.5 | 469.5 | +3.3% | 1,367 |
| Splay throughput | 2,031.5 | 2,029.5 | −0.1% | 5,248 |
| Crypto | 1,050.5 | 1,045 | −0.5% | 1,686.5 |

An earlier three-process screen measured +3.1%, +5.3%, and +3.7% on RayTrace,
Richards, and DeltaBlue respectively. The other workloads are effectively
flat; the shared machine produced some wide ranges. Peak RSS stays similar,
including roughly 1.11 GiB for Splay.

Diagnostic counts per invocation show property-key comparisons falling from
591,037 to 389,682 in Richards, 887,496 to 551,770 in DeltaBlue, and 1,870,752
to 1,448,954 in RayTrace. These are operation counts, not CPU-time percentages.
The smaller throughput gains reflect the runtime's remaining costs.

The four-way comparison also tested a narrower internal property-descriptor
parameter type. That experiment showed no compelling incremental benefit and
was reverted. In `target/zoo-property-paths`, **`intermediate` is the retained
filter**, while `optimized` includes the discarded signature change. The
retained source independently passes **91 tests**, with five optional tests
ignored, plus Clippy and formatting. Its snapshot is
`target/property-filter-after`; reports are `target/property-filter-results.json`,
`target/property-filter-final-tests`, and `target/property-filter-counts`.

### Module-local function code tables

Generic JS Function objects now store an i32 code index into a fixed, typed
Wasm function table. Calls use `call_indirect`, avoiding Wasmtime's funcref
interning helpers on GC-field reads. Function objects, captured environments,
receivers, and identity remain separate; closures sharing code still retain
their own state. The compiler checks the private code-reference ABI before
lowering it. `--no-call-table` restores the preceding representation. This
does not provide a cross-module JS callable ABI or change native TS lowering.

Three rotated fresh-process repetitions on unchanged Zoo scripts, with the
same frozen release compiler and host and only that flag changed:

| Workload | Before | Table | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 2,055 | 2,144 | +4.3% | 3,034 |
| Richards | 644 | 680 | +5.6% | 1,513 |
| Navier–Stokes | 3,226 | 3,223 | −0.1% | 3,413 |
| DeltaBlue | 474 | 519 | +9.5% | 1,390 |
| Splay throughput | 2,028 | 2,019 | −0.4% | 5,528 |
| Crypto | 1,053 | 1,060 | +0.7% | 1,689 |

RayTrace, Richards, and DeltaBlue have disjoint before/after score ranges.
The other three workloads are effectively flat. An earlier prototype changed
only the function representation and dispatch in the same emitted WAT; it
also improved those three workloads. Production variants are independently
compiled, so unrelated global serialization order can differ. Measurements
use a shared development machine without CPU isolation.

The full suite passes **93 tests**, with five optional tests ignored, plus
Clippy and formatting. New checks cover closure identity/state, evaluation
order, `.call`/`.apply`/`.bind`, getters, constructors, recursion, exceptions,
and independently suspended generators, with the table on and off. Native
TypeScript Navier–Stokes retains exact state at frames 1/15/30, checksum 77,
and zero frame GC/Number allocations, at **3.827/3.875 ms/frame** for typed/scalar
variants. QuickJS takes 41.517/59.056 ms on the original/TS7 port in that
separate measurement.

Reports and snapshots: `target/function-table-results.json`,
`target/zoo-function-table`, `target/function-table-tests`,
`target/function-table-native`, and `target/function-table-after`.

### Iterative prototype lookup

Property lookup now walks prototypes iteratively. A guarded ordinary-Object
path reads its property map and prototype after one type check; other runtime
kinds retain their existing helpers, including Array.length and primitive
prototype dispatch. Getters still execute after lookup with the original
receiver. This stage preserved the legacy method receiver assignment; the later
explicit-receiver change below removes it.
No property values or prototype results are cached. Deep chains no longer
consume one Wasm call frame per prototype level during lookup.

Three rotated fresh-process repetitions, comparing the preceding function-table
compiler with the new compiler on the same release Wasmtime host:

| Workload | Before | Iterative walk | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 2,156 | 2,188 | +1.5% | 3,065 |
| Richards | 685 | 722 | +5.4% | 1,515 |
| Navier–Stokes | 3,239 | 3,198 | −1.3% | 3,544 |
| DeltaBlue | 523 | 547 | +4.6% | 1,404 |
| Splay throughput | 2,200 | 2,233 | +1.5% | 5,593 |
| Crypto | 1,064 | 1,073 | +0.8% | 1,694 |

Richards and DeltaBlue have disjoint before/after ranges. An earlier experiment
replacing only this function in the same emitted WAT measured +9.5% and +7.3%;
the integrated compiler's smaller gains above are the final result. The other
changes are small, and Navier–Stokes ranges overlap. These runs do not establish
a general Splay or Crypto gain. The six scripts are unchanged; this remains
partial Zoo coverage without an aggregate score.

The full suite passes **94 tests**, with five optional tests ignored, plus
Clippy and formatting. A new fixture covers a 512-level chain, live property
mutation, getters, undefined shadowing, null prototypes, and chains passing
through functions and arrays, with lookup accelerations enabled and disabled.
Six fixtures agree exactly across the preceding runtime, the WAT prototype,
and QuickJS. Fixture development also confirmed preexisting unsupported APIs
and a Number.toString receiver bug; these are recorded in
`target/coverage-next-research.json` and are not claimed as fixed here.

Native TypeScript Navier–Stokes remains exact at frames 1/15/30 with checksum
77 and zero frame GC/Number allocations: **3.828/3.818 ms/frame** for typed/scalar
variants, versus QuickJS's 42.523/61.670 ms for the original/TS7 port.

Reports and snapshots: `target/property-walk-results.json`,
`target/zoo-property-walk`, `target/property-walk-tests`,
`target/property-walk-native`, and `target/property-walk-after`.

### Allocation experiments and descriptor iteration

Two allocation optimizations were measured and discarded. Separating property
keys into an i32 array removed the per-property entry object. It reduced GC
allocation counts by 11.7% in RayTrace, 8.5% in Splay, and 4.9% in DeltaBlue.
However, a five-process repeat using the exact same compiled artifacts gave
only about 3% gains in RayTrace/Richards/DeltaBlue and a **6.0% Splay regression**
(2,032 to 1,911), with similar peak RSS. The original property-entry layout is
 restored. Reports are in `target/packed-property-results.json` and
`target/packed-property-replication`.

A separate WAT-only experiment pooled up to 256 immutable StaticString boxes
at literal sites. Three rotated processes measured **11.6% lower Splay
throughput** (1,999 to 1,767) and no compelling gains elsewhere, again with
similar peak memory. No production string-pooling pass was added. See
`target/string-pool-results.json`. These experiments show why allocation counts
alone are insufficient to select runtime changes; the sampled profiles still
spend most Splay time in GC forwarding and scanning, without establishing the
precise cause of either regression.

The property experiment exposed a separate correctness issue that is fixed
on the original representation: `Object.defineProperties` now retains the
initial string-key list and checks each live own descriptor and its
enumerability after earlier getters may have mutated the source. This avoids
stale slots after growth, deletion, or replacement. The deletion/enumerability
fixture follows the [ECMAScript operation](https://tc39.es/ecma262/multipage/fundamental-objects.html#sec-objectdefineproperties)
and agrees with Deno; the pinned QuickJS uses an ordering shortcut and fails
that fixture. Full descriptor staging before target writes, symbol-key source
iteration, and complete ToObject handling remain separate coverage gaps.

### GC header decoding

The pinned Wasmtime patch also adds an inline hint to `VMGcHeader::kind`.
Its decoder and all validation remain unchanged. The motivation was an
out-of-line decoder accounting for roughly 9% of sampled Splay user cycles.

Three rotated fresh processes per engine, executing identical frozen Wasm
modules, measured Splay throughput from 2,129 to 2,198 (+3.2%) and Crypto from
1,066 to 1,094 (+2.6%). A six-pair repeat with alternating host order measured
Splay medians of **2,098 to 2,203 (+5.0%)**, with all six pairs positive, and
Crypto **1,051.5 to 1,070.5 (+1.8%)**, with five of six pairs positive.
Other stock workloads moved by 0.4–2.5% in the first screen; these small changes
are not established as general gains. Measurements used a shared machine
without CPU isolation. This remains six of eight Zoo scripts, without an
aggregate Zoo score.

The descriptor fix and inline hint pass **96 tests**, with five optional tests
ignored, plus Clippy and formatting. Native TypeScript Navier–Stokes remains
exact at frames 1/15/30, checksum 77, with zero frame GC/Number allocations:
**3.858/3.859 ms/frame** for typed/scalar variants. Reports and frozen artifacts
are in `target/gc-kind-results.json`, `target/gc-kind-replication`,
`target/descriptor-kind-tests`, `target/descriptor-kind-native`, and
`target/descriptor-kind-after`.

### Fused property descriptors and initial GC capacity

String-keyed property maps now store descriptors directly in their existing
entries array. Each descriptor carries a private key, removing the separate
entry object and one pointer load. A key is assigned only once; inserting a
previously keyed descriptor elsewhere copies it, while updating the same slot
preserves descriptor identity. Symbols retain their existing representation.
Unlike the discarded packed-key experiment, this adds no parallel key array.

Single-invocation diagnostic counts, excluding setup and reporting, show
**17.9% fewer GC allocations in RayTrace, 15.7% in Splay, 7.7% in DeltaBlue**,
and 0.25% in Richards. These are allocation operations, not timing or byte
measurements. See `target/fused-property-counts` and `target/fused-crypto-counts`.

The initial stock screen exposed a collector interaction: smaller live graphs
kept Crypto and Richards below a heap-growth threshold. Their heaps remained
at 1 MiB and 512 KiB, respectively, where the preceding layout grew to 2 MiB
and 1 MiB. Crypto regressed 8.1% despite allocating fewer objects. A four-way
comparison with the same frozen modules showed the layout winning on both
workloads when both started with 2 MiB. Trace diagnostics include setup and
timed-loop iteration counts vary, so their raw collection totals are not
per-iteration rates. Reports: `target/fused-stock-gc-diagnostic` and
`target/fused-heap-screen`.

A separate three-process sweep on the fused layout measured:

| Initial GC capacity | Crypto score | Crypto peak RSS, MiB | RayTrace score | RayTrace peak RSS, MiB |
| --- | ---: | ---: | ---: | ---: |
| 2 MiB | 1,321 | 113.7 | 2,617 | 98.1 |
| 4 MiB | 1,480 | 115.5 | 2,700 | 98.6 |
| 8 MiB | 1,555 | 119.1 | 2,730 | 104.0 |
| 16 MiB | 1,577 | 127.4 | 2,732 | 111.0 |

Ferroscript now starts with **8 MiB total GC capacity**, including the copying
collector's reserve. Pages are committed on access; this is neither a fixed
commitment for tiny scripts nor a heap limit. Larger workloads can still grow.
The choice captures most of the observed benefit with less memory than 16 MiB.
Peak RSS includes compilation and setup; measurements used a shared machine
without CPU isolation. The sweep is saved in `target/gc-heap-sweep`.

`ferroscript::runtime_config()` exposes the defaults to embedders. Call
`config.gc_heap_initial_size(bytes)` before constructing an engine to choose
a different capacity, then use `execute_javascript_module`. The CLI permits
the same comparison without recompiling a module:

```sh
target/release/js --run-wasm-gc-heap 0 program.wasm
target/release/js --run-wasm-gc-heap 8388608 program.wasm
```

Descriptor tests also exposed two preexisting correctness bugs now fixed:
dynamic own-property lookup reused stale string-lookup state, and accessor
descriptors incorrectly included `writable`. Descriptor result key order now
also follows [FromPropertyDescriptor](https://tc39.es/ecma262/multipage/ecmascript-data-types-and-values.html#sec-frompropertydescriptor).
The public fixture agrees with QuickJS, and a private-runtime test covers
descriptor reuse across distinct map-local keys. These fixes do not claim
complete descriptor conformance; the earlier staging, symbol-iteration, and
exotic-object gaps remain.

The final release comparison used three rotated fresh processes per variant,
unchanged pinned Zoo scripts, and QuickJS 2026-06-04. The heap-only variant
executes the exact same Wasm bytes as the preceding version with the new host;
the combined variant also uses the fused layout and descriptor fixes:

| Workload | Before | Heap only | Combined | Combined change | QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: |
| RayTrace | 2,189 | 2,627 | 2,749 | +25.6% | 3,047 |
| Richards | 718 | 733 | 759 | +5.7% | 1,504 |
| Navier–Stokes | 3,195 | 3,258 | 3,236 | +1.3% | 3,537 |
| DeltaBlue | 548 | 591 | 612 | +11.7% | 1,379 |
| Splay throughput | 2,168 | 2,149 | 2,445 | +12.8% | 5,378 |
| Crypto | 1,081 | 1,510 | 1,559 | +44.2% | 1,676 |

The heap setting supplies most of the Crypto/RayTrace gain; fusion adds
3.2–4.6% over the heap-only medians on those workloads, Richards, and DeltaBlue,
and 13.8% on Splay. Navier remains effectively flat, with overlapping ranges
and a low baseline outlier. Peak process RSS rises about 3–8 MiB on the smaller
workloads; Splay remains around 1.1 GiB, versus QuickJS's 144 MiB. Ferroscript
reaches roughly 90–93% of QuickJS throughput on RayTrace, Navier, and Crypto,
and 44–50% on the other three. Coverage remains six of eight scripts, with no
aggregate Zoo score.

Validation accounts for **97 passing tests**, with five optional tests ignored,
plus Clippy, formatting, and default/custom-heap CLI checks. The first full run
caught one obsolete hybrid allocation expectation (six objects per iteration
became five); it was corrected and the affected test rechecked. Raw results
and that reconciliation are preserved in `target/fused-property-validation.json`.
Native TypeScript Navier–Stokes remains exact at frames 1/15/30, checksum 77,
with zero frame GC/Number allocations: **3.827/3.836 ms/frame** for typed/scalar
variants, against QuickJS's 43.034/60.812 ms for the original/TS7 port.

Final reports and snapshots: `target/fused-property-results.json`,
`target/zoo-fused-property-final`, `target/fused-property-native`, and
`target/fused-property-after`.

### Explicit receivers for property calls

Property lookup no longer mutates a function's captured `this`. Reading a shared
method through another object therefore cannot change a detached call, and
reading a bound function or arrow does not overwrite its existing capture.
This also removes function-type checks and receiver stores from hot property
reads, including ordinary data-property reads.

Call sites retain the receiver before evaluating arguments. This now includes
private method calls and the currently supported `super.name()` path; super
getters receive the instance as well. Runtime iterator methods and thenable
callbacks pass their receivers explicitly. The existing capture representation
for arrows, bound functions, and internal callbacks remains in place.

Four fixtures cover sloppy/strict detached calls, computed and Symbol keys,
accessors, captured arrows/bound functions called bare, iterators, and private
and super method calls. Existing call, forwarding, apply, descriptor, metadata,
and prototype fixtures also pass differential checks. The pinned QuickJS
2026-06-04 mishandles a getter used as a `super.method()` callee: a minimal case
reports the prototype as receiver. Deno 2.8.0 and Node 24.15.0 agree with
[EvaluateCall](https://tc39.es/ecma262/multipage/ecmascript-language-expressions.html#sec-evaluatecall)
and the new fixture. Reproductions and raw results are saved in
`target/receiver-read-class-reference` and `target/receiver-read-validation-v3`.

This is not full class or function-call conformance. Computed super access,
`super()` construction, home-object tracking, private-name brands, per-function
strictness, bound partial arguments, and bound/arrow functions invoked with an
explicit method receiver retain existing limitations.

The release comparison ran three rotated fresh processes per engine on the
same frozen Wasmtime host and 8 MiB initial heap. All six stock sources are
unchanged; no builds or tests overlapped timing:

| Workload | Before | Explicit receivers | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 2,687 | 2,908 | +8.2% | 3,035 |
| Richards | 760 | 810 | +6.6% | 1,506 |
| Navier–Stokes | 3,229 | 3,161 | −2.1% | 3,471 |
| DeltaBlue | 602 | 645 | +7.1% | 1,369 |
| Splay throughput | 2,420 | 2,600 | +7.4% | 5,468 |
| Crypto | 1,493 | 1,488 | −0.3% | 1,707 |

Splay, Navier, and Crypto received six additional paired processes per variant,
alternating order and reusing the exact saved modules. Splay improved from a
median 2,050.5 to 2,211 (**+7.8%, five of six pairs positive**), though individual
runs varied widely. Navier was flat (3,174.5 to 3,169.5); Crypto moved +2.2%
(1,466 to 1,498.5), with overlapping ranges and mixed pairs. No robust speedup
is claimed for either. The shared machine remains unisolated; the repeated
Splay measurements strengthen the direction of its gain, not a precise bound.

All **101 tests pass**, with five optional tests ignored; Clippy and formatting
pass. Native TypeScript Navier retains exact bits at frames 1/15/30, checksum
77, and zero frame GC/Number allocations: **3.868/3.849 ms/frame** for the
typed/scalar variants. Its QuickJS original/TS7-port references measured
43.133/62.025 ms/frame. Coverage remains six of eight Zoo scripts, without an
aggregate score.

Reports: `target/receiver-read-results.json`, `target/zoo-receiver-read-final`,
`target/receiver-read-replication`, `target/receiver-read-tests`, and
`target/receiver-read-native`. The new frozen baseline is
`target/receiver-read-after`; the preceding baseline remains in
`target/fused-property-after`.

### Two-slot lookup experiment (discarded)

A second guarded property-slot hint removed most rescans, but leaving a hit in
second position reduced first-slot hits and regressed RayTrace and DeltaBlue.
Promoting second-slot hits restored the original first-slot hit counts exactly
in four diagnostic workloads and reduced key comparisons by 13–26%, with no
change in allocation counts. Six differential fixtures passed in both variants.

The promoted version's three-process medians were mixed: RayTrace +3.0%,
Richards −0.2%, DeltaBlue +1.8%, Splay +0.9%, Navier −1.2%, and Crypto −0.5%.
Those results do not justify retaining the extra hint checks and stores. Both
variants were discarded; the single-slot receiver-read baseline was restored.
No full-suite or native-validation claim is made for these experiments.
Reports: `target/two-slot-results.json`, `target/zoo-two-slot-screen`,
`target/zoo-two-slot-lru-screen`, and `target/two-slot-lru-counts`.

### Linear-memory lookup hints

Ferroscript keeps the original single-slot cache policy and moves
its property/variable index hints from two GC arrays into a private 4 KiB
linear-memory region. Cache accesses become ordinary `i32.load`/`i32.store`
instructions. Every hit still checks the live map size and key; values,
descriptors, and misses are not cached. `--no-lookups` retains its full fallback.

The compiler reserves fresh, aligned storage after the immutable name/metadata
segments and before runtime scratch. Defined Wasm memory supplies the initial
zeros separately for each instance. The reservation deliberately bypasses data
blob deduplication: mutable zero-filled cache storage must never alias a
zero-filled string literal. A new regression test checks two such literal
sizes while lookups and number formatting update runtime state; the existing
large-name test also exercises collisions and scratch relocation.

Six differential fixtures pass with hints enabled and disabled. The full suite
passes **102 tests**, with five optional tests ignored; Clippy and formatting
also pass. The zero-filled-literal regression and existing large-name/scratch
checks pass in both cache modes.

The initial screen showed RayTrace +6.5% and DeltaBlue +3.3%. The final release
comparison used three rotated fresh processes per engine, unchanged stock
scripts, and the same frozen Wasmtime host and 8 MiB initial heap:

| Workload | Before | Linear-memory hints | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 2,936 | 3,038 | +3.5% | 3,010 |
| Richards | 819 | 819 | 0.0% | 1,471 |
| Navier–Stokes | 3,252 | 3,223 | −0.9% | 3,530 |
| DeltaBlue | 654 | 673 | +2.9% | 1,392 |
| Splay throughput | 2,502 | 2,730 | +9.1% | 5,365 |
| Crypto | 1,531 | 1,554 | +1.5% | 1,750 |

RayTrace and DeltaBlue have separated before/after ranges in this release run;
their gain also appears in the initial screen. RayTrace is approximately at
QuickJS throughput here, with overlapping engine ranges. Richards and Navier
remain effectively flat. Splay was flat in the earlier screen and remains
variable, so this single +9.1% median is not a stable gain claim. Crypto's gain
is small. The machine is shared without CPU isolation, and coverage remains
six of eight Zoo scripts without an aggregate score.

Native TypeScript retains exact state at frames 1/15/30, checksum 77, and zero
frame GC/Number allocations: **3.845/3.835 ms/frame** for typed/scalar variants.
Reports and frozen artifacts: `target/linear-slot-results.json`,
`target/zoo-linear-slot-final`, `target/linear-slot-native`,
`target/linear-slot-tests`, and `target/linear-slot-after`.

### Guarded own-data reads

Frontend literal property reads now have a compact guarded fast path.
For an ordinary Object with lookup acceleration enabled, it checks the current
slot hint against the live map size and key, then verifies the descriptor is a
data property. A hit returns the live value directly, avoiding the prototype
walker and generic descriptor extractor. It never caches values or assumes a
fixed shape. Missing keys, getters/setters, inherited properties, and other
receiver types use the existing generic path. Method-call lowering is unchanged.

Ten differential fixtures pass with lookup acceleration enabled and disabled,
including descriptor mutation, undefined shadowing, receiver/capture behavior,
coercions, strings, and arrays. The final source also removes the unused
frontend receiver temporary. All **102 tests pass**, with five optional tests
ignored; Clippy and formatting pass.

Three rotated fresh processes per engine, unchanged stock scripts, the same
frozen Wasmtime host, and the same 8 MiB initial heap produced:

| Workload | Before | Own-data shortcut | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 3,041 | 3,327 | +9.4% | 3,056 |
| Richards | 831 | 972 | +17.0% | 1,501 |
| Navier–Stokes | 3,249 | 3,236 | −0.4% | 3,641 |
| DeltaBlue | 669 | 707 | +5.7% | 1,396 |
| Splay throughput | 2,632 | 2,746 | +4.3% | 5,444 |
| Crypto | 1,554 | 1,580 | +1.7% | 1,693 |

The initial screen also showed gains on RayTrace (+10.1%), Richards (+16.2%),
and DeltaBlue (+6.4%). In the final run RayTrace is **8.9% ahead of QuickJS**,
with separated sample ranges; this is a workload-specific result, not general
engine parity. Richards reaches about 65% of QuickJS throughput and DeltaBlue
about 51%. Navier remains flat. Crypto's gain is small, and Splay's samples
remain variable. The machine is shared without CPU isolation; six of eight
Zoo scripts run, with no aggregate score.

Native TypeScript Navier remains exact at frames 1/15/30, checksum 77, with zero
frame GC/Number allocations: **3.841/3.839 ms/frame** for typed/scalar variants.
Reports: `target/own-data-read-results.json`, `target/zoo-own-data-read-final`,
`target/own-data-read-tests`, and `target/own-data-read-native`.
The frozen baseline is `target/own-data-read-after`.

### Method-data lookup experiment (discarded)

A guarded own/immediate-prototype data shortcut for method lookup passed eleven
differential fixtures, including undefined shadowing and getters mutating the
prototype. In a three-process frozen-host screen it gained 2.0% on RayTrace but
lost 3.3% on DeltaBlue; the other results were small or variable. The prototype
was discarded and the validated own-data-read baseline restored. No full-suite
or native-path result is claimed for this discarded variant. Raw results and
source are preserved in `target/method-data-results.json`,
`target/zoo-method-data-screen`, and `target/method-data-validation-v2`.

### Shared object layout prototype (not retained)

The preserved prototype stores default-attribute data fields in per-object value
arrays and shares immutable field layouts. A bounded transition cache has 512
slots; layouts have no parent references. Descriptor operations and unsupported
layout cases materialize independent dictionaries. This reduced allocation
operations in one workload invocation by 27.1% for Splay, 28.2% for RayTrace,
and 6.7% for DeltaBlue.

Two three-process frozen-host screens showed Splay throughput gains of 44.8%
and 41.4%, and RayTrace gains of 4.4% and 3.0%. Richards regressed 3.8% and 6.2%;
Navier regressed 1.7% and 2.3%. Splay peak process RSS remained roughly 1.1 GiB.
These are shared-machine screens, with a visible late disturbance in several
samples of the second screen; they are not a validated release result.

Twelve differential fixtures pass against the retained baseline and QuickJS,
with lookup acceleration enabled and disabled. Full-suite and native TypeScript
validation have not been run for this prototype. The user cleared the continuous
goal, so the experiment was preserved and the exact validated own-data-read
baseline restored. Resolving the Richards/Navier regressions is the next step
if this work resumes. Reports: `target/object-shape-results.json`,
`target/object-shape-counts/report.json`, and
`target/object-shape-validation-v3/report.json`; source and compiler are frozen
in `target/object-shape-validation-v3`.

### Stateful Navier–Stokes port

`examples/navier-stokes.ts` implements the fixed Zoo configuration: 128×128
cells with a one-cell border, six 16,900-element buffers, 20 solver iterations,
and timestep 0.1. It retains the numerical algorithm, injection schedule, state
between frames, and original frame-15 checksum of 77. Setup and inspection run
outside the timed frame updates.

After obtaining the pinned Zoo checkout and QuickJS build above:

```sh
./scripts/cargo.sh build --release --locked --bin navier
FERROSCRIPT_QJS="$PWD/target/tools/quickjs/quickjs-2026-06-04/qjs" \
    target/release/navier target/navier \
    target/tools/javascript-zoo/bench/navier-stokes.js 200 9 25
```

Arguments are output directory, original JS file, warmup frames, samples, and
frames per sample. Each timed variant starts from fresh state, runs 200 warmup
frames, then nine batches of 25 frames without resetting between batches.
Compilation, setup, inspection, and teardown are excluded. Fuel and allocation
counts describe a separate first frame, with instrumentation disabled for timing.

The runner compares the original JS and TS7-emitted port on QuickJS, plus the
same typed source through both native lowering variants. Before timing, it checks
all density cells against the original JS and all six buffers plus control state
against the emitted port at frames 1, 15, and 30, using exact IEEE-754 bits.
The original exposes only its density array; its private velocity buffers are
not directly inspected. Both native variants must also agree in every captured
cell. `benchmark.json`, `snapshots.json`, emitted JS, WAT, Wasm, and the exact
original JS input are retained in the output directory.

Earlier local release run on 2026-10-23, before the runtime changes above,
with QuickJS 2026-06-04 and Wasmtime 47.0.0:

| Variant | Median ms/frame | Observed batch range, ms/frame |
| --- | ---: | ---: |
| Original JavaScript on QuickJS | 41.552061 | 39.194–42.668 |
| TS7-emitted port on QuickJS | 65.377696 | 62.868–69.715 |
| Native Wasm, allocating-record lowering | 3.969746 | 3.966–4.097 |
| Native Wasm, scalar-replacement lowering | 3.966114 | 3.959–3.981 |

Native execution is **10.48× faster than the original on QuickJS** and
**16.48× faster than the emitted port on QuickJS** in this run. The port is
slower on QuickJS, which makes the original control particularly useful. Both
native paths are effectively tied: persistent state cannot be scalar-replaced.
Each native first frame uses 50,246,769 fuel and executes zero GC allocations
and zero number-box allocations. Buffer allocation occurs in setup.

Validation passed for 50,700 original-JS density values and 304,212 native/port
buffer and control values, all bit-identical; the original checksum is 77.
These snapshots cover frames 1, 15, and 30, not every later timed frame. The
timed runs retain the frame-15 checksum failure indicator and reject a failure.
The native scalar module is 163,459 bytes; Wasmtime compilation took 232.90 ms,
startup including setup 0.745 ms, and setup alone 0.387 ms. These single startup
observations are separate from the batched throughput result. The full JAWSM
runtime remains included. Raw samples are in `target/navier/benchmark.json`.

This establishes one executable typed workload. The strict TypeScript entry point
still rejects the eight stock files; the separate generic JavaScript runner above
now completes stock NavierStokes. There is no full eight-benchmark Ferroscript Zoo
aggregate score or measured ECMAScript conformance percentage.

This is a **derived workload**, not an official Zoo score. Structural changes:

- Closures, methods, and callbacks become direct functions with explicit state
  and arguments. The current source retains local reference swaps, and uses named
  constants for the fixed grid, buffer sizes, and iteration count.
- Plain JS arrays become `Float64Array`s. The TS7-emitted-port QuickJS measurement
  controls for this storage change and the source restructuring.
- Increment-heavy index expressions become equivalent affine indices. Arithmetic
  order and the upstream two-field solver's indexing asymmetry are retained.
- Empty display callbacks and their temporary `Field` wrapper allocations are
  omitted. Setup omits the original constructor's redundant allocations and
  resets. These differences are another reason to retain the original-JS control.
- The original port spelled every read `buffer[index] ?? 0`. The current source
  uses ordinary `buffer[index]` reads, `.length` loop bounds, and compound updates.
  Every indexed read and write still needs a static bounds proof.

`compile_stateful` uses a closed setup/step/inspect ABI: the host cannot inject
foreign buffers. Fixed lengths flow through validated calls and immutable record
fields. Range analysis tracks integerness and NaN, widens loop-written locals,
and recognizes guarded indices and canonical induction variables. Connected
allocations with different lengths use the smallest length for bounds proofs.
Buffer contents can mutate through aliases because storage stays fixed and all
elements remain `f64`. Detachment, resizing, buffer methods, and generic-runtime
escape are unsupported. Wasm's bounds checks remain as a runtime backstop.

### Broader native syntax

The native frontend accepts direct fixed-buffer reads, arithmetic compound
updates, and statement-only prefix/postfix increments. Compound buffer updates
evaluate the receiver and index once, read the old value before the right-hand
side, and preserve source order. Numeric and buffer parameters can be reassigned,
as can numeric/buffer `let` bindings. Buffer assignments join provenance across
every possible allocation; swapping in a shorter buffer cannot reuse a larger
buffer's bounds proof. Immutable records still capture the reference at creation.

Numeric constants can be shared with functions when their declarations form an
effect-free prefix of the script. Supported initializers use finite numeric
literals, previously defined constants, parentheses, unary `+`/`-`, and numeric
`+`, `-`, `*`, `/`. Extraction stops before a potentially effectful initializer or
executable statement, so a function cannot read a later constant before it is
initialized. Shadowing these shared names is rejected. Buffer sizes accept
constant expressions using these shared constants or local numeric `const`s;
mutable, dynamic, fractional, negative, nonfinite, and oversized sizes are rejected.

TypeScript 7.1 strict checking and exact optional-property checking remain
enabled. `noUncheckedIndexedAccess` is disabled to let direct `buffer[i]` syntax
reach Ferroscript's stronger bounds analysis. The compiler accepts indexing only
on proven fixed buffers and requires an integral, nonnegative index below every
connected allocation's length. Failed proofs are compile errors. General array
indexing, assertions, and `any` remain rejected. Existing `buffer[i] ?? 0` source
remains accepted only when the same proof makes its fallback unreachable.

The Navier runner accepts an optional final TypeScript source path and saves the
exact source as `input.ts`, allowing the previous and simpler ports to be compared
using one compiler:

```sh
FERROSCRIPT_QJS="$PWD/target/tools/quickjs/quickjs-2026-06-04/qjs" \
    target/release/navier target/navier-natural-old-source \
    vendor/javascript-zoo/bench/navier-stokes.js 200 9 25 \
    target/navier-natural-before/navier-stokes.ts
FERROSCRIPT_QJS="$PWD/target/tools/quickjs/quickjs-2026-06-04/qjs" \
    target/release/navier target/navier-natural-new-source \
    vendor/javascript-zoo/bench/navier-stokes.js 200 9 25 \
    examples/navier-stokes.ts
```

The rewritten port removes 71 `?? 0` wrappers and restores local buffer swaps.
Comparison on 2026-10-23, using the same release compiler and Wasmtime 47.0.0,
with 200 warmup frames and nine samples of 25 frames:

| Execution path | Old explicit source, median ms/frame | Simpler source, median ms/frame |
| --- | ---: | ---: |
| Native allocating-record lowering | 3.962244 | **3.960079** |
| Native scalar-replacement lowering | 3.956395 | **3.960075** |
| TS7-emitted source on QuickJS 2026-06-04 | 64.997770 | 61.753134 |
| Original JS on QuickJS (control in each run) | 42.442186 | 43.576368 |

This expands accepted source forms while retaining approximately **4 ms/frame**
native throughput. Both native variants execute **zero GC allocations and zero
number-box allocations per frame**. Old and new source snapshots are
byte-identical at frames 1, 15, and 30. Each run also checks 304,212 native/port
values, 50,700 original-JS density values, and checksum **77**. The original source
retains identical native function bodies under the expanded compiler after
normalizing generated control-label names.

That syntax-expansion checkpoint passed **50 tests**, with five optional/expensive
tests ignored, plus passing formatting, Clippy, and documentation checks. Its new
tests cover direct-read rejection, shorter-buffer reassignment, initializer
ordering and shadowing, binary64 constants including signed zero, reference
capture, and compound-update evaluation order. Tests that formerly rejected
numeric parameter reassignment and shared numeric constants now exercise the
supported cases and retain rejection coverage for record reassignment and mutable
global reads. Consolidated results are in `target/navier-natural-results.json`;
both source inputs, emitted JS, snapshots, native modules, and all timing samples
are retained in `target/navier-natural-{old,new}-source`.

### Alternative engines: execute the same Wasm

The emitted module requires Wasm GC (including structs, arrays, casts and i31
references), typed function references, and modern exception handling with
`try_table`. The included JAWSM runtime uses these even when the workload itself
does not throw. It is a core module with four custom-wired imports, not a WASI
component. An alternative host must provide the same imports and stateful calls.

`scripts/navier-wasm-deno.mjs` runs the existing binary through Deno's V8 Wasm
engine. This is separate from the earlier Deno comparison that executed emitted
JavaScript. It first validates all 304,212 saved state values, then uses a fresh
instance for the same 200-warmup, nine-by-25-frame timing protocol:

```sh
deno run --quiet --no-config --no-check --allow-read=target/navier \
    scripts/navier-wasm-deno.mjs target/navier/scalar.wasm \
    target/navier/snapshots.json 200 9 25 > target/navier/v8-wasm-benchmark.json
```

On 2026-10-23, V8 14.9.207.2-rusty via Deno 2.8.0 ran the unchanged 163,459-byte
binary at **3.356743 ms/frame** (batch range 3.343–3.375 ms), versus the preceding
Wasmtime 47 result of **3.966114 ms/frame**. This is about **1.18× throughput**,
or **15.4% less elapsed time**, in one local comparison. All state bits and the
checksum matched. The report includes the binary's SHA-256. V8 uses its default
tiering; its reported initial compilation time excludes subsequent optimization
and is not directly comparable to Wasmtime's optimizing compilation time.

Engine survey checked on 2026-10-23:

- **WasmEdge 0.18.1** runs the unchanged module correctly, but measured about
  7.9× slower than Wasmtime on Navier–Stokes (details below). Its
  [feature matrix](https://wasmedge.org/docs/start/wasmedge/extensions/proposals/)
  lists GC in AOT since 0.15 and modern exceptions in AOT since 0.18. It offers
  an LLVM compiler and a [C embedding API](https://wasmedge.org/docs/embed/c/intro/).
- **V8** works for this module, as measured above. It remains a benchmark
  reference only: its embedding footprint rules it out for this project.
- **Wasmer's native backends** are blocked by GC types: its current
  [type-section translator](https://github.com/wasmerio/wasmer/blob/main/lib/compiler/src/translator/sections.rs)
  explicitly uses `into_iter_err_on_gc_types()`. Its V8 backend delegates to V8.
- **Wasmi** still lists GC, typed function references and exceptions as planned
  in its [feature table](https://github.com/wasmi-labs/wasmi#webassembly-proposals).
- **WAMR** has GC support, but its
  [build documentation](https://github.com/wasm-micro-runtime/wasm-micro-runtime/blob/main/doc/build_wamr.md#exception-handling)
  limits exceptions to legacy encoding and classic interpretation, and documents
  remaining GC limitations. It cannot run our current binary unchanged.
- **Wizard** supports the required proposals, but is a Virgil research engine
  whose [stated focus](https://github.com/titzer/wizard-engine#design-and-implementation)
  is experimentation rather than maximum throughput.

Wasmtime is already using Cranelift's default `speed` optimization level, and
timed execution has fuel disabled. The observed zero allocations during the
native first frame mean this comparison principally exercises code generation
and buffer access. Allocation-heavy retained-record workloads need their own
cross-engine comparison before selecting an engine.

### WasmEdge experiment: retain Wasmtime

The pinned WasmEdge **0.18.1** Linux x86-64 SDK was tested through a small C
embedding host, using its LLVM AOT compiler at both `O2` and `O3`. The input is
the exact previous `target/navier/scalar.wasm`, SHA-256
`97531833fb0f8fca418fc70978315e1c31f917af44b8dda3668c35d73d335e51`.
There are no changes to the typed source, Wasm instructions, grid, iteration
count, or engine default in Ferroscript.

Each variant ran in three fresh processes. Each process validated all 304,212
saved values at frames 1, 15 and 30, then used fresh state for 200 warmup frames
and nine batches of 25 frames. Engines ran sequentially with their order rotated
between repetitions; compilation and validation were outside timing. The
Wasmtime measurement was repeated using the same saved binary, with Cranelift's
`speed` setting and fuel disabled for timing.

| Engine / mode | Median of three run medians, ms/frame | All batch means, min–max |
| --- | ---: | ---: |
| Wasmtime 47 / Cranelift | **3.989705** | 3.978–4.075 |
| WasmEdge 0.18.1 / LLVM AOT O2 | 31.617963 | 31.470–32.616 |
| WasmEdge 0.18.1 / LLVM AOT O3 | 31.590897 | 31.487–31.839 |

WasmEdge's best setting is **7.92× slower** here. All nine process runs passed
the full bitwise comparison and checksum 77. Deliberately corrupted snapshots
were rejected by both hosts. A separate interpreter smoke run also passed and
took approximately 165 ms for its single untimed-warmup-free measured frame;
that smoke timing is not part of the AOT comparison.

This is compiled execution: the host explicitly selects `WasmEdge_RunMode_AOT`
and loads the AOT custom section. In WasmEdge's
[pinned GC lowering](https://github.com/WasmEdge/WasmEdge/blob/0.18.1/lib/llvm/compiler/refInstr.cpp),
`array.get` and `array.set` call runtime intrinsics. The generated optimized
LLVM IR retains indirect helper calls in the solver's inner loop. The
[runtime helpers](https://github.com/WasmEdge/WasmEdge/blob/0.18.1/lib/executor/engine/refInstr.cpp)
check the array and index, look up the element storage type, and pack/unpack
values. That is a plausible contributor to the gap and limits LLVM's visibility
into the loop; this is code inspection, not a measured attribution of every
millisecond. Merely using LLVM does not imply faster Wasm GC execution.

Embedding-size comparison (stripped files, excluding shared system libraries):

| Execution package | Size |
| --- | ---: |
| Wasmtime execution host, including Cranelift | **12.56 MiB** |
| WasmEdge C host | 22,544 bytes |
| WasmEdge prebuilt shared library, including LLVM | **60.92 MiB** |

The Wasmtime host has no linked tsrs, Boa, JAWSM compiler, or Tarnik symbols;
this compares execution hosts rather than the full TypeScript compiler CLI.
The WasmEdge library must be counted alongside its small host. This is the full
upstream SDK library, not a custom minimal or AOT-only runtime build; a dedicated
build could be smaller and has not been measured. WasmEdge's AOT artifact adds
native code to the 163,459-byte Wasm, producing 612,797 bytes at O2 and 620,989 at
O3. Its compilation took approximately 2.0 seconds per module on this machine.

Reproduce from the repository root after generating `target/navier`:

```sh
python3 scripts/bench-wasmedge.py
```

The driver downloads and verifies the pinned SDK archive, builds the C host and
release Wasmtime host, compiles both AOT variants, and runs the comparisons. It
uses `CC` (or `cc`) and handles this machine's Nix library search path. Python
with tar extraction filters, a C compiler, and the pinned Rust toolchain are
required. Options include `--input`, `--output`, `--sdk`, `--repetitions`,
`--warmup`, `--samples`, `--batch`, and `--skip-build` for an existing Wasmtime
host. No WasmEdge or V8 dependency is added to Ferroscript's Rust library.

Artifacts: `target/wasmedge/comparison.json` contains every sample, compilation
time, input/SDK hash, and size; per-run JSON and build logs remain beside it.
The C embedding host is `scripts/navier-wasmedge.c`; `src/bin/wasm-bench.rs`
benchmarks existing modules through the current Wasmtime implementation.

**Decision: keep Wasmtime.** This experiment establishes Navier–Stokes
compatibility, not general conformance, exception-path coverage, or sustained
GC behavior under allocation-heavy workloads. It provides no throughput or
measured packaging advantage that would justify switching engines.

## Deno/V8 comparison

With `deno` on PATH, add `--deno` to run the exact `baseline.js` emitted by tsrs:

```sh
# Original short protocol, useful for seeing warmup effects.
./scripts/cargo.sh run --release --locked -- examples/loop.ts target/deno-short \
    --bench workload 10000 --deno

# Longer warmup and batched timing for both Wasmtime and Deno.
./scripts/cargo.sh run --release --locked -- examples/loop.ts target/deno-records \
    --bench workload 10000 --deno --warmup 200 --batch 25
./scripts/cargo.sh run --release --locked -- examples/loop.ts target/deno-numeric \
    --bench numeric 10000 --deno --warmup 200 --batch 25
```

The installed reference is Deno 2.8.0 with V8 14.9.207.2-rusty. Its bundled
TypeScript 6.0.3 checker is **not used**: all inputs are checked and emitted by
tsrs TypeScript 7.1.0-beta first. The runner only adds an export for the selected
function. Deno executes the resulting JavaScript, consistent with its
[documented execution pipeline](https://docs.deno.com/runtime/fundamentals/typescript/).

Both runtimes receive the same input, warmup count, sample count, and batch size.
Every result and startup stdout are checked against the Wasmtime result. Deno
uses `performance.now()`; Rust uses `Instant`. No forced GC occurs between calls.
The timings include the respective JavaScript or Rust-to-Wasm call overhead and
result-buffer writes. They exclude process startup, module loading, top-level
execution, and result validation. No comparable Deno fuel/allocation counts are
reported.

The custom runner matches the Wasmtime protocol explicitly instead of using
[`Deno.bench`](https://docs.deno.com/runtime/reference/cli/bench/), whose sampling
protocol differs. V8 can compile and optimize during execution, so a short
warmup is not evidence of steady-state performance. Raw per-sample timings and
runtime versions are saved in `deno-benchmark.json` and summarized in
`benchmark.txt`.

One release run on 2026-10-23, with 10,000 iterations, 200 warmup calls, and nine
samples of 25 calls each, produced these median times per call:

| Workload | Original JAWSM | Old hybrid | Native records | Scalar replaced | Deno/V8 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Object loop, ms | 47.776 | 36.310 | 3.405 | 0.024 | 0.005532 |
| Numeric control, ms | 45.827 | 0.024 | 0.025 | 0.024 | 0.005606 |

Every path returned 100,000,000. Using the unrounded measurements, Deno was about
4.4 times faster than scalar-replaced Wasmtime in both cases. The similar gap in
the numeric-only control shows that the remaining difference is not specific to
record storage. This comparison does not identify the code-generation cause or
measure V8 allocations.

The two-warmup Deno trial varied from about 0.015 to 0.309 ms per call, with a
0.067736 ms median. That would give a very different impression; its short
protocol was still affected by warmup. The longer, batched run is the more useful
reference here. These are small local measurements, not a broad engine ranking.

## Retained records and collections

`examples/retained.ts` exercises data that must survive beyond local expressions.
A factory returns a two-number `Point`; the workload appends every point to a
collection. A second function traverses the collection, passing each point to a
third function to calculate its weight. The workload traverses the collection
twice, once through an alias, and returns the sum. For a nonnegative integer `n`,
the result is `3*n*n - n`.

```sh
./scripts/cargo.sh run --release --locked -- examples/retained.ts target/retained-1000 \
    --bench workload 1000 --deno --warmup 200 --batch 25
./scripts/cargo.sh run --release --locked -- examples/retained.ts target/retained-10000 \
    --bench workload 10000 --deno --warmup 200 --batch 25
```

These calls use native record references throughout. The collection is a mutable
Wasm GC wrapper holding a buffer reference and initialized length. Its buffer
starts at eight elements, doubles when full, and copies the initialized prefix.
Number buffers store `f64`; record buffers store references. Reallocation updates
the shared wrapper, preserving collection aliases.

Only explicitly typed empty literals, statement-only `push(value)`, `.length`,
and `for (const value of collection)` are supported. Parameters accept only
`readonly T[]`; collection returns, nested collections, and collections in record
fields are rejected. Any `push` inside a `for…of` body is conservatively rejected,
including through aliases. Callees cannot mutate the iterated collection through
readonly parameters, global access, or closures. This makes it safe for iteration
to hold the buffer and length fixed.

Only the initialized prefix is read. Spare native-reference slots are nullable;
iteration casts each initialized element to its proven nonnull type. Wasm still
checks bounds and casts, but accepted source programs cannot supply an uninitialized
element. There are no unchecked indexed reads, holes, deletion, or arbitrary
length changes. Allocation failure remains possible, and growth traps at the
explicit capacity limit of 2^30 elements rather than overflowing.

Scalar replacement cannot remove these retained records. The allocating native
and scalar-pass variants have the same workload fuel and allocation counts. Each
call allocates one struct per point, one collection wrapper, and a logarithmic
number of backing buffers. Original JAWSM compiles the emitted JavaScript using
its existing array and object runtime. The frozen hybrid compiler lacks these
features, so its column is `n/a`.

Release measurements on 2026-10-23 used the same 200 warmups and nine samples of
25 calls for all variants, with no forced collection. Median milliseconds per call:

| Retained points | Original JAWSM | Native records | Scalar pass | Deno/V8 |
| --- | ---: | ---: | ---: | ---: |
| 1,000 | 25.364227 | 0.027516 | 0.026879 | 0.005161 |
| 10,000 | 175.237290 | 0.295246 | 0.295798 | 0.038172 |

All variants returned 2,999,000 and 299,990,000 respectively. Both native variants
performed zero boxed-number allocations and these identical per-call operations:

| Retained points | Native GC allocations | Native fuel | JAWSM GC allocations | JAWSM number boxes |
| --- | ---: | ---: | ---: | ---: |
| 1,000 | 1,009 | 101,262 | 398,297 | 49,028 |
| 10,000 | 10,013 | 1,029,426 | 3,980,297 | 490,028 |

The 10,000-record native run is about 590 times faster than original JAWSM for
this source, while Deno is about 7.7 times faster than either native variant.
The 1,000-record Deno advantage is about 5.2–5.3 times. Native elapsed time grows
roughly with data size across these two points. This supports the native
representation beyond removable temporary objects, but does not establish
general scalability or parity with V8. The benchmark does not measure Deno's
allocations, peak/live memory, or separate collector and generated-code costs.
The V8 gap is diagnostic rather than an acceptance criterion. The QuickJS
comparison above is the primary throughput reference; broader workload coverage
and embedding costs matter more than closing this gap.

## Scaling beyond these benchmarks

The typed IR, native layouts, and proven allocation elimination can support a
larger compiler. Scalar replacement is an established optimization, including in
[Wasm GC toolchains](https://v8.dev/blog/wasm-gc-porting#toolchain-optimizations).
The retained-record experiment additionally exercises native representations
across functions and collection storage, without eliminating the stored records.
It remains a small, homogeneous workload, with no general object mutation,
heterogeneous collections, or dynamic calls.

JAWSM's helpers remain useful for compatibility, but the measurements do not
justify treating the generic path as a high-performance implementation. Wider
language support should preserve native operations wherever proven safe and
benchmark the remaining helpers. QuickJS is the primary throughput target;
Deno/V8 supplies context without imposing performance parity. Rust embedding and
strict static rejection are separate benefits of this design. Broader workloads,
startup, memory, and host-call measurements are still needed to assess the
embedding tradeoffs.

## Profiling the previous object path

A saved pre-change hybrid module was profiled separately for 120 calls of 10,000
iterations. The kernel rejected Linux `perf` sampling, so `src/bin/profile.rs`
uses Wasmtime epoch interrupts to collect guest stack samples at roughly 1 ms
intervals:

```sh
./scripts/cargo.sh run --release --locked --bin profile -- \
    target/scalar-records/hybrid.wasm 10000 120
```

Of 4,240 guest samples, 4,171 (98.37%) landed in `create_propertymap`. In the pinned
JAWSM source this helper allocates property and symbol arrays plus an interner,
even for a one-field object. This supports targeting generic object construction.
It is **not** a measurement that 98% of CPU time goes to property maps: sampling
occurs at Wasm function-entry and loop safe points, can be biased toward them,
and does not sample native GC frames. Timing and allocation counts above are
collected independently without this profiling instrumentation.

## Deliberately small accepted language

- Top-level functions with explicit `number`, `string`, or closed record
  parameters/results, direct calls, and a final return. Readonly collection
  parameters and `Float64Array` parameters/results are also accepted; collection
  results are not. `void` helpers can end without a return.
- Nongeneric, nonrecursive local type aliases for supported types, including
  closed record types with required fields and optional `readonly` modifiers.
  Record fields are immutable regardless of annotation modifiers.
- Immutable `const` bindings with inferred types or supported annotations.
- Numeric `let` bindings/parameters and statement-only `=`, `+=`, `-=`, `*=`,
  `/=`, prefix/postfix `++`/`--`. Fixed-buffer locals/parameters support reference
  reassignment with `=`; records and collections remain immutable bindings.
- An effect-free prefix of numeric `const` declarations can supply shared
  constants to functions. Unknown or mutable global reads remain unsupported.
- Block scopes and `for` loops with declaration initializers, numeric `<`, `<=`,
  `>`, `>=` conditions, update expressions, and block bodies. Nested loops work.
- `if`/`else`, numeric equality/inequality, and short-circuit `&&`/`||` conditions.
- Number and string literals, parentheses, unary numeric `+`/`-`, and binary
  `+`, `-`, `*`, `/`. String concatenation uses the runtime.
- `Math.sqrt(number)` and JavaScript `value | 0` integer conversion.
- Object literals with explicit identifier keys, nested records, immutable
  aliases, and access to known own fields.
- Dense append-only collections of numbers, strings, or immutable records:
  explicitly typed empty literals, `push(value)` statements, `.length`, aliases,
  and `for…of` traversal with a `const` element binding and block body.
- Fixed buffers from `new Float64Array(constantLength)`, `.length`, aliases,
  immutable record fields, proven direct indexed reads, and indexed assignments
  and arithmetic updates. Proven `buffer[index] ?? 0` reads remain supported.
  This is separate from the append-only collection restrictions.
- `console.log` with exactly one argument.

Strict TypeScript diagnostics are required, followed by a separate conservative
IR construction check. Representation facts come from initializers, validated
function signatures, direct calls, closed immutable records, and collection
element types.
Unsupported constructs fail at compile time: there is no catch-all "erase and hope"
path. Generic record representation does not relax those checks.

This currently rejects `any`, assertions, diagnostic suppression directives,
property mutation, structural width subtyping, optional/recursive record fields,
interfaces, unions, optional/default/rest parameters, closures, function aliases,
generics, imports, classes, `while` loops,
`break`/`continue`, early returns, async code, and dynamic calls. Record/collection
parameters cannot be reassigned; shadowing and assignments used as expressions are rejected.
Object coercion, prototype setters, and prototype mutation are also rejected.
Collections reject indexing, nonempty literals, mutation during `for…of`, writable
parameters, return types, nesting, storage in records, and whole-collection logging.

This demonstrates the representation boundary; it does **not** establish
compatibility with arbitrary TypeScript 7 programs or prove the runtime sound.
JAWSM is experimental and retains its upstream semantic and runtime limitations.
Type checking cannot eliminate resource exhaustion or bugs in runtime helpers.

## Compatibility changes and tests

JAWSM emits the older Wasm exception instructions. `src/exceptions.rs` converts
the pinned Tarnik formatter's result-less `try`/`catch` blocks to standard
`try_table`, preserving payloads, propagation, and branch targets. The same
adapter runs on every available path. It is not a general-purpose WAT translator.

The Rust host supplies JAWSM's four imports: captured writes, process exit, and
the poll/timer hooks. The synchronous diagnostic host implements only empty
polling and rejects legacy timers. The HTTP runtime has its own timer scheduler
and does not use that legacy hook.
It calls the synchronous run export with a fuel limit. These core Wasm modules
are not WASI components and require this host wiring.

The 36 standard tests cover fractional arithmetic, record round trips, aliases, numeric
snapshots, nested loops, and zero iterations. Four-way comparisons cover mixed
field types, initializer evaluation order, parent/child escapes, and independent
decisions for equal-shaped sites. Allocation tests verify zero allocations in the
native numeric loop, one struct and zero number boxes per native object iteration,
and no duplicate construction of shared children. The old hybrid object loop is
also checked for nine allocations, including one number box, per iteration.

Scalar replacement tests check zero allocations for both the simple record loop
and a shared nested-record loop. They also cover unused and discarded field
initializers, argument/operand order, condition/update effects, and a shared
record DAG that would expand to over 16 million leaves if flattened naively.
That stress case tests the IR pass directly, avoiding the frozen hybrid
compiler's deep copies of nested record shapes; a smaller DAG executes all four
variants. The discarded-record case compares the three Ferroscript paths because
pinned JAWSM produces invalid Wasm for a parenthesized expression statement whose
value is unused. The CLI still reports that baseline failure for such inputs.

Retained-data tests cover field-order normalization across function boundaries,
nested record calls, generic exposure through collections, collection aliases,
growth and repeated traversal, numeric snapshots, empty collections, unused typed
functions, and numeric/string elements. A 33-record workload must allocate exactly
38 GC objects and zero number boxes in both native variants. Static rejection
cases exercise the collection and exact-shape restrictions.

Buffer tests cover zero initialization, mutation through aliases, state across
calls, differing allocation lengths, rejection of unproven/NaN/fractional indices,
loop-bound and induction-variable mutation, integer conversion at wraparound,
large-number and nonfinite boundaries, and the Navier–Stokes checksum.

Tests also check compile-time rejection cases and exercise normal exception
execution, both tag payloads, catch-all handlers, nested propagation, and numeric
branches through converted blocks. Validation commands:

```sh
./scripts/cargo.sh test --locked
./scripts/cargo.sh clippy --locked --all-targets -- -D warnings
./scripts/cargo.sh fmt --all -- --check
# Optional integration tests when Deno is installed:
./scripts/cargo.sh test --locked --test deno -- --ignored
# Optional integration tests with qjs on PATH or FERROSCRIPT_QJS set:
./scripts/cargo.sh test --locked --test quickjs -- --ignored
deno fmt --check scripts/deno-bench.mjs scripts/quickjs-bench.mjs scripts/navier-bench.mjs
deno lint scripts/deno-bench.mjs scripts/quickjs-bench.mjs scripts/navier-bench.mjs
```

The two optional Deno tests cover execution of tsrs output, result/stdout
mismatches, batched samples, negative zero, NaN, infinity, and rejection of
workload logging or nonnumeric returns.

Two optional QuickJS tests additionally exercise the retained-record source,
result/stdout mismatches, special numbers, batched samples, and rejection of
logging, nonnumeric results, invalid function names, and empty sampling protocols.

The compiler uses a dedicated 16 MiB thread stack for upstream's runtime
generator and a scoped tsrs allocation region. Compiler-owned pointers do not
escape into the returned artifacts.

This milestone deliberately leaves general mutation and wider interoperation
with dynamic code unsupported. Adding them requires further alias and effect
analysis; the current restrictions are part of the representation proof.


## Wasmtime 50 upgrade (2026-10-24)

The runtime now pins Wasmtime **50.0.0**. The vendored crate was refreshed from
its published archive. The copying-collector capacity correction is still
needed and was ported; the small `VMGcHeader::kind` inline hint retains version
50's validated `Option<VMGcKind>` return type. The separate Cranelift compiler
cache-release patch was removed because version 50 implements that behavior
upstream. Patch provenance and the exact diff are in
`vendor/wasmtime/ferroscript-provenance.json` and `ferroscript.patch`.

Before adding HTTP, all **102 tests passed**, with five optional tests ignored.
The native TypeScript Navier–Stokes path retained the exact checksum (77),
frame snapshots, and zero frame allocations, at 3.883 ms/frame in the short
upgrade check. A frozen comparison ran identical pre-upgrade Wasm on the 47
and 50 hosts, with three rotated processes per benchmark:

| Unchanged Zoo workload | Wasmtime 47 median | Wasmtime 50 median |
| --- | ---: | ---: |
| RayTrace | 3294 | 3053 |
| Richards | 966 | 878 |
| NavierStokes | 3223 | 3049 |
| DeltaBlue | 697 | 652 |
| Splay | 2591 | 2404 |
| Crypto | 1546 | 1493 |

These scores are higher-is-better. This short, shared-machine comparison does
**not** establish a performance benefit from the upgrade: its medians were
3–9% lower. The cause is not established. Version 50 is retained for current
runtime support; previous performance tables above describe their original
Wasmtime 47 artifacts. Raw results, hashes, build logs, and the old/new vendored
source snapshots are under `target/wasmtime50-upgrade/`; the comparison is
`target/wasmtime50-upgrade/comparison/report.json`.


## Zoo recheck after HTTP and allocator work (2026-10-26)

The six supported **unchanged JavaScript** Zoo workloads still pass. A fresh
comparison reruns the frozen pre-HTTP Wasmtime 50 host and its original Wasm,
the current unified CLI and newly compiled Wasm, and QuickJS 2026-06-04. These
are generic JavaScript results, without TypeScript annotations or native-subset
specialization. Both Ferro versions use an **8 MiB initial GC heap** for the
main comparison. Scores are higher-is-better; each cell is the median of three
fresh processes with rotated engine order:

| Workload | Pre-HTTP Ferro | Current Ferro | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| RayTrace | 3077 | 2663 | −13.5% | 3007 |
| Richards | 882 | 878 | −0.5% | 1480 |
| NavierStokes | 3070 | 3389 | +10.4% | 3164 |
| DeltaBlue | 669 | 897 | +34.1% | 1359 |
| Splay | 2608 | 3903 | +49.7% | 5558 |
| Crypto | 1482 | 1430 | −3.5% | 1580 |

QuickJS varies on NavierStokes and Crypto in the initial matrix, so a separate
five-process repeat for each of the current 8 MiB/2 MiB and QuickJS controls
adds **30 successful scored processes**:

| Workload | Current, 8 MiB median (range) | Current, 2 MiB median (range) | QuickJS median (range) |
| --- | ---: | ---: | ---: |
| NavierStokes | 3379 (3340–3393) | 3356 (3298–3379) | 3148 (3110–3376) |
| Crypto | 1420 (1417–1433) | 1351 (1328–1360) | 1715 (1695–1724) |

The original results above remain intact. Ferro's NavierStokes median leads
QuickJS by about 7% in both sessions, but their observed ranges overlap; this
is not a confidence bound or an established general advantage. Crypto remains
slower, at 82.8% of QuickJS's score in the repeat. The 2 MiB Crypto cost repeats
at 4.9%. The follow-up uses the same source/executable hashes and CPU affinity,
with newly compiled Wasm shared by the 8/2 MiB controls. The compiler does not
produce byte-identical Wasm between the two sessions; each report records and
checks its own module hashes. Results are in
`target/zoo-current-jemalloc-noise-controls/report.json`.

Splay's separate `SplayLatency` score rises **1868 → 2953 (+58.1%)**; QuickJS
scores 13379. This is a normalized higher-is-better score, not milliseconds.
The large Splay and DeltaBlue gains generalize beyond HTTP, but RayTrace and
Crypto regress. Richards is effectively unchanged. The benchmark does not
identify which intervening compiler/runtime changes caused these differences.
RayTrace's before/after ranges do not overlap (3010–3086 versus 2661–2676), making
it the clearest regression to investigate.

The same matrix also checks the current **2 MiB default** and a frozen current
runtime using the system allocator. All three controls execute identical
current Wasm:

| Workload | System allocator, 8 MiB | jemalloc, 8 MiB | jemalloc, 2 MiB |
| --- | ---: | ---: | ---: |
| RayTrace | 2651 | 2663 | 2609 |
| Richards | 875 | 878 | 883 |
| NavierStokes | 3356 | 3389 | 3386 |
| DeltaBlue | 891 | 897 | 890 |
| Splay | 3863 | 3903 | 3928 |
| Crypto | 1429 | 1430 | 1363 |

The allocator controls differ by only 0.1–1.0% in median score; they reproduce
the larger gains and regressions. This does not establish a meaningful CPU
benefit from jemalloc. The 2 MiB setting stays within about 1% of 8 MiB on four
workloads, but loses 2.0% on RayTrace and 4.7% on Crypto. These are initial heap
sizes, not memory limits.

The runner records **peak process RSS**, including Wasmtime's native compilation,
setup and execution, separately from the JS-to-Wasm compiler process:

| Workload | Pre-HTTP, 8 MiB | System, 8 MiB | jemalloc, 8 MiB | jemalloc, 2 MiB | QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: |
| RayTrace | 336.3 MiB | 325.5 MiB | 351.2 MiB | 344.6 MiB | 3.5 MiB |
| Richards | 308.1 MiB | 298.6 MiB | 323.4 MiB | 315.6 MiB | 3.5 MiB |
| NavierStokes | 314.7 MiB | 307.8 MiB | 333.6 MiB | 331.5 MiB | 5.7 MiB |
| DeltaBlue | 332.9 MiB | 323.9 MiB | 349.9 MiB | 344.0 MiB | 3.7 MiB |
| Splay | 1310.8 MiB | 1306.4 MiB | 1054.5 MiB | 1053.4 MiB | 144.1 MiB |
| Crypto | 394.9 MiB | 388.7 MiB | 423.5 MiB | 413.3 MiB | 3.8 MiB |

These high-water measurements cannot distinguish compilation scratch space,
live guest data, retained GC capacity or allocator retention. They do not
measure guest-only memory or steady-state HTTP RSS. Splay's peak falls about
252 MiB with jemalloc versus the current system-allocator control; the other
five peaks increase about 25–35 MiB. Broad Zoo process-memory parity with QuickJS
is not established. No forced GC or trimming is used.

JS-to-Wasm compilation takes 0.43–0.76 seconds per source with 51–69 MiB peak
RSS. Current Wasm files are 324–496 KiB, versus 232–403 KiB before HTTP; each
grows about 89–96 KiB. Wasm file size does not measure native compiled code size.

The initial matrix contains **90 successful scored processes**. The checked-in
Zoo revision remains `a17d4e0aabe52719fab1074f4b566d16d08a563c`; source, Wasm and
executable hashes are checked. The runner reuses existing Rust executables,
compiles all JavaScript sources before the timed runs, and executes serially
with CPU affinity `2,3`. No builds or profilers overlap measurements. This is a
shared development host, so affinity is not exclusive CPU isolation. EarleyBoyer
and RegExp remain unsupported: these results are not a full Zoo aggregate score.

Reproduce the matrix with existing artifacts:

```sh
python3 scripts/bench-zoo-cli.py \
  --cli target/release/ferroscript \
  --system-cli target/http-idle-native-trim/ferroscript \
  --previous-runner target/wasmtime50-upgrade/frozen/target__release__js \
  --previous-artifacts target/zoo-own-data-read-final \
  --output target/zoo-current-recheck
```

Use a fresh output directory. Omit the optional system/previous controls to
compare the current CLI at 8/2 MiB with QuickJS. Raw results, score ranges,
per-process resource usage and hashes are in
`target/zoo-current-jemalloc/report.json`.


## Persistent HTTP applications

The optional `http` feature adds a persistent application worker, an HTTP/1.1
listener, and pooled outbound HTTP/HTTPS requests. Each worker owns one Wasmtime
Store and application instance. Requests share the worker's globals; increasing
`--workers` creates independent application instances, not shared JavaScript
state. Network waits do not occupy the guest worker.

```sh
./scripts/cargo.sh run --release --locked --features http --bin ferroscript-http -- \
  --listen 127.0.0.1:8080 examples/http/app.js
curl http://127.0.0.1:8080/fixed
curl -H 'content-type: application/json' -d '{"name":"reader","count":41}' \
  http://127.0.0.1:8080/json
```

`examples/http/generated.js` produces a response incrementally;
`examples/http/proxy.js` forwards uploads and downloads to a local server on
port 8081. The Rust API is `http::start(ServerConfig)` followed by
`Server::shutdown()`. Startup prints a JSON record with the bound address and
compilation/initialization times. Application logs go to stderr. The CLI enables
`/__ferroscript/metrics`; library callers opt into that endpoint explicitly.

A minimal handler can use async/await (`examples/http/async.js` includes error handling):

```js
serve(async function (request) {
  const value = await request.json();
  return Response.json({ name: value.name, total: value.count + 1 });
});
```

| Capability | Current implementation |
| --- | --- |
| Server | HTTP/1.1, persistent connections, configurable workers, concurrency limit, request/body deadlines |
| Outbound client | Pooled HTTP/HTTPS, response headers available before body consumption, concurrent requests and uploads |
| Request/Response | URL/method/status/headers, byte/text/JSON consumption, body-use tracking |
| Headers | Case-insensitive names, validation, append/set/get/delete/has/forEach; repeated pairs retained |
| Promises | Asynchronous reactions, thenable adoption, rejection, `then`/`catch`/`finally`, `resolve`/`reject`/`all` |
| Async functions | Plain-value/thenable awaits, success and rejection resumptions, nested calls, loops, and `try`/`catch`/`finally` across suspension |
| Owned bytes | Packed Wasm GC `ByteBuffer`, checked reads/writes, sharing views, explicit copy/concatenation |
| Text | UTF-16/UTF-8 conversion in Wasm, replacement of malformed input, initial UTF-8 BOM handling |
| JSON | Guest structural parser/serializer, Unicode escapes, cycles/depth checks, safe `__proto__` keys |
| Streaming | Pull-based incoming bodies, outbound uploads, response downloads, and generated `ReadableStream` bodies |
| Cancellation | AbortController, AbortSignal.abort/timeout/any, reasons, incoming request abort notification, disconnect cleanup |
| URLs | HTTP(S) URL parsing and mutation, relative resolution, live URLSearchParams; IDNA explicitly unsupported |
| Timers | setTimeout/clearTimeout, callback arguments, ordered per-worker scheduling, startup and response-independent lifetime |
| Collections | Guest Map/Set with hashed lookup, GC-stable identity, insertion order, mutation-aware iteration and compaction |
| Execution limits | Wasmtime epoch interruption, QuickJS interruption, and a guest microtask budget |

The `ReadableStream` subset accepts `start`, `pull`, and `cancel`; its controller
has `enqueue`, `close`, `error`, and `desiredSize`. Chunks are `ByteBuffer` values.
It allows one queued chunk and rejects producers that ignore backpressure.
Readers support `read`, `cancel`, and `releaseLock`. Views larger than 64 KiB
are split for transport. Streamed bodies can exceed the buffered-body limit.
`ByteBuffer.slice` is a **sharing view**; use `.copy()` when independent bytes
are needed.

### Where work executes

Application code, promise scheduling, headers, JSON structure, text codecs, URL
operations, collections and timer callbacks execute inside Wasm. Packed GC byte
arrays own body data, so retained buffers remain valid after subsequent requests
and GC. Current modules use compact binary packet metadata. Small packets use
reusable linear-memory staging; the Wasmtime host negotiates bulk GC-array
transfers for input packets and output bodies of at least 4 KiB. Transfers happen
at the existing dispatch boundary, without additional application imports.
Outgoing bodies retain their bytes as an emission-time snapshot. Large views
share their backing array until a later application write copies it; all
JavaScript views continue sharing the writable owner. Small views copy instead
when sharing would retain more than twice their length. Raw internal arrays
also copy because their aliases cannot be redirected. Bulk ABI version 2 carries
the snapshot offset and length; the host still accepts version 1 modules. The
linear-memory protocol remains available for older modules and other embedders;
legacy modules use JSON packet metadata. Body bytes remain raw in every mode.
Rust owns socket readiness, HTTP framing, connection pooling, and TLS through
Hyper/Tokio and Reqwest. A buffered request normally requires one dispatcher
entry. Streams cross at chunk/pull/completion boundaries, rather than once per
byte or object property.

Correct decimal conversion is an explicit exception. The inherited runtime's
float formatting/parsing is insufficient for JSON. Small integer tokens and safe-integer formatting
remain in Wasm; decimal/exponent/long-number parsing uses Rust's float parser,
and non-safe-integer formatting uses the existing tsrs/Dragonbox ECMAScript
formatter. Those calls are counted as application host calls. This preserves
values such as 0.5, 1.2345678901234567, and the smallest subnormal. Moving these
numeric conversions into Wasm remains future work.

The old `cabi_realloc` placeholder is replaced by aligned, reusable page-backed
linear storage with checked reallocation and free. Reallocation preserves the
old payload, and freed blocks can be reused without growing memory repeatedly.
Blocks currently are not split or coalesced. HTTP body ownership uses Wasm GC,
independently of this canonical-ABI allocator. This HTTP implementation uses a
custom core-Wasm packet ABI; it is not a WASI HTTP component adapter.

### Supported subset and limits

The initial HTTP entry point accepts classic JavaScript through the generic
compiler. It does not yet connect HTTP handlers to the native TypeScript
lowering path. The HTTP compiler supports `async`/`await`, promise chains, and
`Promise.all`. Async generators and `for await...of` remain rejected before
execution; consume streams using `await reader.read()` in an ordinary loop.
This is a focused HTTP API, not full Fetch/Web Streams or ES2024
compatibility. It does not add module loading, WebSockets, a TLS listener,
HTTP/2 serving, automatic redirects, cookies, body cloning/teeing, BYOB readers,
or custom stream queuing strategies. The outbound client can negotiate HTTP/2
and TLS. Empty bodies use the runtime's empty body object.

Buffered body helpers and individual `ByteBuffer` allocations are limited to
16 MiB. Transport chunks are at most 64 KiB, metadata is limited to 64 KiB and
256 header pairs, and command staging has a 2 MiB bound. JSON has a depth limit
of 128 and a numeric-token limit of 16 KiB; reviver/replacer/indent options are
rejected. Text encoding currently caps the input at 5,592,405 UTF-16 code units.
There are at most 64 active fetches per incoming request. Streaming is the path
for larger bodies. The transport controls framing and connection headers,
including Content-Length and Transfer-Encoding.

### Async execution

The HTTP compiler uses a dedicated continuation pass instead of JAWSM's legacy
await transformer. Each async invocation owns a Wasm GC frame containing its
parameters, locals, and suspended expression values. Ordinary control-flow
edges use Wasm tail calls; `await` registers success and rejection continuations
with the existing guest promise queue. No Rust future or host import is needed
per await. An awaited rejection enters the same exception handler as a throw
at that location. Returns, throws, breaks, and continues preserve their pending
completion while a finalizer runs, including a finalizer that itself awaits.

Startup drains queued microtasks before accepting requests, and `serve()` must
have registered a handler by that checkpoint. Outbound `fetch` currently
requires an active incoming request; startup/background fetches reject instead
of creating unowned I/O. Network-dependent application initialization is not
implemented by this request-scoped interface.

Promise reactions retain their incoming request's owner. A different request
can resolve a promise without transferring ownership of subsequent fetches or
stream reads. Disconnects reject pending fetches and allow suspended handlers
to execute their catch/finally cleanup. Forced CPU interruption remains a Wasm
trap and cannot guarantee JavaScript cleanup.

The optional QuickJS reference bridges its native async job queue with the guest
HTTP promise queue and uses promise hooks to preserve request ownership. A
[small vendored QuickJS patch](vendor/rquickjs-sys/FERROSCRIPT.md) extends those
hooks to native async resumptions and promise reaction jobs. The
async integration tests exercise both engines when `http-quickjs` is enabled.
The dedicated lowering is currently installed by `http::compile_http`; the
generic command-line JavaScript compiler still has the inherited async path.
General frontend/language-subset restrictions continue to apply.

Run the HTTP async regressions against both Wasm and the optional QuickJS reference:

```sh
./scripts/cargo.sh test --locked --features http-quickjs -j 2 --test http_async -- --test-threads=2
```

### HTTP measurement

Build the optional embedded QuickJS-NG reference and the separate load generator:

```sh
./scripts/cargo.sh build --release --locked -j 2 --features http-quickjs \
  --bin ferroscript-http --bin http-bench
python3 scripts/bench-http.py --seconds 3 --repetitions 3 --concurrency 8
```

Use `--application examples/http/app-async.js` to run the equivalent routes with
async/await. The default `examples/http/app.js` retains the original promise chains.

The harness starts fresh servers in rotated order and runs each measurement
serially. It covers fixed responses, headers, a 1 KiB echo, a 1 KiB JSON
transformation, a 1 MiB streaming echo, an upstream proxy, and two parallel
upstream calls. It checks response contents before timing. Native Rust supplies
predefined buffered reference handlers; embedded **QuickJS-NG 0.16.2** runs the
same application and guest HTTP library, including the JS JSON/text library,
through the same Rust transport. This is distinct from the Bellard QuickJS
2026-06-04 used in earlier Zoo comparisons. Deno is an external reference with
its own transport and native web APIs; it adds no V8 dependency to Ferroscript.

Reports include requests/sec, p50/p95/p99/max completed-request latency, server
CPU time, resident/peak memory, startup cost, and binary/source hashes. These are
closed-loop loopback measurements on a shared development machine, not capacity
or tail-latency guarantees under open-loop arrivals. Allocation-instrumented
runs use `--count-allocations` separately; their timing is not compared with
normal runs.

Counter definitions matter:

- `dispatches`: host-to-guest event entries.
- `guest_nanoseconds`: time inside the Wasm dispatch call. Host-side bulk GC-array
  allocation/copying is excluded; server CPU and end-to-end throughput include it.
- `application_host_calls`: explicit application imports/callbacks. Wasm text,
  headers, JSON structure, and integer arithmetic do not call Rust per operation.
- `host_calls`: Wasmtime call-hook transitions, including runtime/GC libcalls;
  for QuickJS, emitted-command callbacks. It is not just network API calls.
- `boundary_bytes`: logical encoded input/output packet volume, including bulk
  bodies in place of their descriptors, not total allocator or socket copying.
  Earlier pilot reports called this `host_copy_bytes`.
- `guest_copy_bytes`: explicit Wasm bulk-byte copies and staging copies;
  it excludes semantic UTF conversion and does not measure QuickJS internal copies.
- `bulk_input_packets` / `bulk_output_bodies`: transfers using the optional
  GC-array transport. `bulk_copy_bytes` counts bytes copied through Wasmtime's
  bulk APIs; it excludes Wasm snapshot or copy-on-write detach copies, counted in
  `guest_copy_bytes`. Sharing a snapshot adds no guest byte copies. These bulk
  counters are zero for the linear fallback and QuickJS.
- `gc_allocations` / `number_allocations`: executed guest GC allocation sites,
  available in separate instrumented runs. GC allocation totals also include
  input arrays allocated by the bulk host path. Rust allocations are not counted.

The local Deno 2.8.0 reference failed the 1 MiB direct request-body streaming echo
correctness check (a short response with an incorrect length), including an
independent Python-client reproduction. The harness records that failure and
omits its throughput; it does not score a truncated response. Its other routes
remain useful reference measurements.

### Initial HTTP results (2026-10-24)

The first feature delivery was measured with one application worker, eight
concurrent clients, three rotated repetitions, and two seconds per route after
warmup. The application is byte-for-byte identical in the frozen before/after
artifacts. These are median requests/second; the native and Deno references
have the different implementations described above.
These frozen measurements predate the async continuation pass and remain the
initial HTTP baseline; they are not fresh performance measurements of async handlers.

| Workload | Wasm before | Wasm now | QuickJS-NG now | Native Rust now | Deno now |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fixed response | 1,266 | 1,990 | 4,320 | 155,729 | 118,212 |
| Headers | 1,246 | 1,719 | 4,294 | 148,484 | 131,168 |
| Echo, 1 KiB | 1,118 | 1,363 | 3,914 | 138,996 | 100,644 |
| JSON transformation, 1 KiB | 134 | 168 | 793 | 135,875 | 87,215 |
| Streaming echo, 1 MiB | 118 | 247 | 1,119 | — | Failed content check |
| One upstream request | 185 | 661 | 1,831 | — | 25,474 |
| Two parallel upstream requests | 335 | 440 | 1,388 | — | 17,104 |

The retained fixes are direct Wasm UTF-8 conversion and TCP_NODELAY on accepted
sockets. Correctness and feature changes also landed between these snapshots,
so this is not an isolated attribution experiment. Fixed responses improved
1.57×, streaming echo 2.09×, and upstream requests 3.58×. QuickJS remains faster
on every route. JSON is particularly slow; reaching 2,000 requests/second on a
minimal response does not establish that rate for application workloads.

Separate allocation-instrumented runs measured these guest allocation sites
per completed request; their timings are excluded from the table above:

| Workload | GC allocations before → now | Number boxes before → now |
| --- | ---: | ---: |
| Fixed response | 31,720 → 18,853 | 8,044 → 4,629 |
| JSON transformation, 1 KiB | 253,077 → 157,799 | 63,289 → 36,050 |

Those are reductions of roughly 41% and 38% in total guest allocations, but the
remaining counts are still substantial. Fixed and JSON requests each need one
dispatcher entry and zero explicit application host calls in this workload.
The first repetition spent approximately 0.50 ms and 5.86 ms respectively in
the guest. Together with the native transport reference, this points to guest
execution and allocation as the main remaining cost, rather than repeated
application imports. A detailed profile is still needed to divide that cost
between metadata handling, JSON, object access, and other runtime work.

The current Wasm CLI process used about 406–419 MiB RSS across these routes;
the fixed-response QuickJS process used about 12 MiB. The Wasm process also
compiles the application in-process, so this is not an isolated measurement of
the guest heap. Its memory footprint remains an open issue. No capacity or
production-readiness claim is implied by these short loopback runs.

Raw performance reports are `target/http-baseline/report.json` and
`target/http-after-benchmark/report.json`; allocation reports are in
`target/http-{before,after}-allocations/`. Frozen binaries, source snapshots,
and hashes are in `target/http-before/` and `target/http-after/`.
`target/http-comparison.json` joins the results and validation records.

Validation passed the full feature-enabled regression suite (119 passed,
five optional tests ignored), followed by all 17 HTTP tests after the final
cleanup and logging changes. Formatting, Clippy with warnings denied for the
project, the default-feature all-target check, and the release build also
passed. HTTP coverage includes persistent state and retained bytes, malformed
UTF-8, JSON decimal round trips, parallel requests, a 3 MiB streamed upload and
download, generated streams, cancellation/deadlines, repeated failed-fetch
cleanup, response framing, and logging beyond the legacy scratch-buffer size.

### HTTP after async/await support (2026-10-24)

The async feature did not materially improve throughput on these workloads.
The old frozen build and the current build were rerun on the identical original
application, followed by an equivalent async/await application on the current
build. All runs used the same frozen load generator, one worker, eight clients,
two-second measurements after warmup, and three repetitions. Both variant and
engine order rotated; runs were serial. These are median requests/second:

| Workload | Old Wasm, chains | Current Wasm, chains | Current Wasm, async | Current QuickJS, async |
| --- | ---: | ---: | ---: | ---: |
| Fixed response | 2,000 | 2,019 | 2,034 | 4,410 |
| Headers | 1,761 | 1,760 | 1,719 | 4,338 |
| Echo, 1 KiB | 1,396 | 1,407 | 1,410 | 3,900 |
| JSON transformation, 1 KiB | 172 | 172 | 173 | 824 |
| Streaming echo, 1 MiB | 254 | 256 | 254 | 1,156 |
| One upstream request | 705 | 676 | 672 | 1,871 |
| Two parallel upstream requests | 471 | 443 | 440 | 1,321 |

The current Wasm promise-chain application stayed within about 1% of the old
build on the first five routes. The upstream routes regressed by 4.1% and 5.9%
respectively. That regression also occurs without any async application
functions, so it is associated with shared changes made during the feature
work; the responsible change has not been isolated. Guest time per request
increased from about 1.41 to 1.47 ms for one upstream call and from 2.11 to
2.23 ms for two calls.

Changing the current application from chains to async/await changed throughput
by -2.3% to +0.7% across routes. These short shared-machine measurements do not
establish small differences as gains or regressions. The whole alternate handler
is async, including its fixed-response path. All Wasm and QuickJS response checks
passed, and Wasm recorded zero explicit application host calls on every route.
QuickJS remains roughly 2.2–4.8 times faster on the async application.

The current Wasm process used approximately 410–425 MiB RSS with chains and
441–459 MiB with the async application. These process measurements include
in-process compilation; they do not isolate continuation-frame memory. Median
compile time was about 1.28 s for chains and 1.34 s for async. Native Rust and
Deno controls were rerun on the original application; Deno again failed the
streaming echo correctness check in all three repetitions, so that route has
no throughput result.

The comparison, individual repetitions, CPU/latency/memory data, frozen inputs,
and reproduction script are in `target/http-async-benchmark/`; the combined
report is `comparison.json`. The earlier frozen reports remain unchanged.

### Catalog workload, connections, and sustained load (2026-10-24)

[`examples/http/catalog.js`](examples/http/catalog.js) ports the catalog from
the adjacent Perry checkout's `examples/wasi_http_component/app.ts`. It preserves
the data, three filtering passes, sorting, class, map/reduce aggregation, JSON
responses, and error behavior for the tested request subset. The two engines
run the identical application. At the time of this measurement, missing URL,
collection, case-conversion and URI APIs used application-local helpers; their limits and reproduction commands
are documented in [`catalog.md`](examples/http/catalog.md). This uses the
current generic JavaScript HTTP backend, not native TypeScript lowering.
No compiler or runtime optimization was made for this measurement.

All 34 fixtures matched the original TypeScript application under Deno byte for
byte on both Wasm and QuickJS. They cover Unicode, malformed UTF-8/query escapes,
duplicate query parameters, sorting, aggregates, status codes, response headers,
and trailing newlines. Connection checks verify 34 requests on the same socket
and explicit connection closure. Payload checks run before and after every
server load; timed traffic also checks status success and aggregate body size.

The controlled comparison uses three repetitions of three seconds per case,
350 ms warmup, a **fresh server for every condition**, and rotated execution
order. Both engines have two server CPUs available (2,3); oha uses separate CPUs
(6,7). Runs are serial, closed-loop HTTP/1.1 on a shared development host.
QuickJS uses the same Rust transport and JavaScript HTTP/JSON/text libraries;
this is not an independently optimized QuickJS server using native JSON for
all serialization. Median requests/second:

| Route | Workers | Clients | Wasm, reuse | QuickJS, reuse | Wasm, new connection | QuickJS, new connection |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Filtered products | 1 | 1 | 930 | 2,318 | 902 | 1,967 |
| Inventory statistics | 1 | 1 | 1,322 | 2,952 | 1,196 | 2,464 |
| Filtered products | 2 | 32 | 2,009 | 4,999 | 1,881 | 4,471 |
| Inventory statistics | 2 | 32 | 2,752 | 6,605 | 2,500 | 5,738 |

QuickJS is approximately 2.2–2.5 times faster with connection reuse in these
short windows. At 32 clients and two workers, connection reuse improves Wasm
throughput by 6.8% for products and 10.1% for statistics. The reused-connection
p99 medians are 19.3 ms and 22.0 ms for Wasm, versus 12.0 ms and 7.4 ms for
QuickJS. These are saturation latencies, not service-level guarantees.

Sustained load reveals a separate problem. Two 30-second products runs per
engine, using two workers and 32 persistent connections, produced nearly
identical trends:

| Engine | First five seconds, RPS | Final full five-second window, RPS | Entire run, RPS |
| --- | ---: | ---: | ---: |
| Wasm | 1,997 | 1,428 | 1,633 |
| QuickJS | 5,054 | 5,071 | 5,067 |

Wasm guest execution cost grows from approximately 981 to 1,379 microseconds
per request. Thus the short-run throughput is **not a steady-state result**.
A strong candidate is dynamic-property bookkeeping: `__fsRequests` adds and
deletes a numeric request-ID property for every request, while JAWSM's
`propertymap_delete` removes the property but retains its name in the interner.
`get_or_create_interned_string` scans that retained history linearly. This code
path explains why request-history growth is plausible; a fix-and-rerun is still
needed to establish how much of the slowdown it causes. No such fix is included
in this benchmark change.

An initial 96-trial matrix kept each server alive across multiple conditions.
It exposed this history dependence, but can confound connection-mode and
worker comparisons. Those exploratory results are preserved separately and
are not pooled into the fresh-server table above. The sustained checks all
passed, with no HTTP errors or response-content changes.

The compiled catalog, including its generic JavaScript runtime and HTTP
libraries, is **380,010 bytes (371 KiB)**, or **222,972 bytes (218 KiB)** after
stripping custom sections. Both modules validate. This is a core Wasm module
requiring the Ferroscript embedding, not a standalone WASI HTTP component.
The release comparison host is 38,905,296 bytes (37.1 MiB), including optional
embedded QuickJS. Process RSS across the short and sustained runs is roughly
421–448 MiB for Wasm and 13–16 MiB for QuickJS. Wasm RSS includes memory retained
after in-process compilation; it is not a measurement of the guest heap alone
or of a host loading a precompiled module.

Reproduction and evidence:

- `scripts/bench-http-catalog.py --fresh-case` runs controlled comparisons;
  `scripts/bench-http-catalog-soak.py` measures sustained connection reuse.
- `target/http-catalog-fresh-1/report.json` and
  `target/http-catalog-fresh-32/report.json` contain the 48 controlled trials,
  validations, raw oha references, hashes, CPU/RSS/runtime counters, and medians.
- `target/http-catalog-soak/report.json` contains the four continuous runs and
  their five-second windows. `target/http-catalog-benchmark/report.json` keeps
  the original 96 exploratory trials.
- `target/http-catalog-artifact/` holds the Wasm files, frozen server binary,
  sizes/hashes, and analysis script. `target/http-catalog-comparison.json`
  collects the controlled and sustained results without mixing their protocols.

### Catalog bookkeeping, JSON primitives, and isolated compilation (2026-10-24)

The follow-up fixes the request-history slowdown and brings this catalog close
to QuickJS throughput. The application is unchanged. Three general runtime
changes and a stronger QuickJS control were measured:

- `propertymap_delete` now removes a deleted dynamic name from the map-local
  interner, releases its reference, and resets the negative-key counter when
  the interner becomes empty. Retained names track live properties instead of
  all previously completed request IDs. The backing array can retain capacity
  needed for peak live concurrency. This fixes dynamic property churn generally,
  including HTTP request, body, and pending-response registries.
- Native profiles after that fix attributed 38.7% of sampled guest cycles to
  JSON string quoting and 24.1% to string parsing, including their callees.
  Both operations now use Wasm primitives with unboxed loop counters and
  exactly sized output arrays. They preserve escape handling, UTF-16 surrogate
  behavior, and parse-error positions. The parser and encoder around these
  primitives remain in JavaScript. No extra calls into Rust are introduced.
- `--isolate-compilation` compiles in a child process, loads its serialized
  module through a private pipe, and waits for the child to exit before serving.
  This separates compiler peak RSS and elapsed time from serving-process
  measurements. Embedders can also supply `ServerConfig.prepared_module`.
- `--quickjs-native-json` enables QuickJS's built-in JSON for both packet
  metadata and application JSON. The historical default still uses the shared
  JavaScript JSON library. Both modes run the identical catalog and Rust HTTP
  transport; the native-JSON control is the stronger comparison after adding
  Ferroscript's Wasm string primitives.

The final controlled runs used the same protocol as above: three three-second
samples per condition, fresh servers, 350 ms warmup, server CPUs 2,3 and client
CPUs 6,7, one load at a time. Tests and builds finished before these measurements.
Median RPS with connection reuse:

| Route | Workers | Clients | Previous Wasm | Current Wasm | QuickJS, shared JSON | QuickJS, native JSON |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Filtered products | 1 | 1 | 930 | 2,430 | 2,285 | 2,873 |
| Inventory statistics | 1 | 1 | 1,322 | 3,437 | 2,671 | 3,613 |
| Filtered products | 2 | 32 | 2,009 | 5,904 | 5,071 | 6,697 |
| Inventory statistics | 2 | 32 | 2,752 | 8,819 | 6,584 | 8,250 |

With 32 clients, Wasm improved 2.94 times on products and 3.20 times on
statistics. Against QuickJS's native JSON it is 11.8% behind on products and
6.9% ahead on statistics in these medians. These are short shared-machine
measurements, with noticeable variation in some cases; they establish that
this workload is close to QuickJS, not a general engine ranking. One-worker
products ranged from 1,424 to 2,703 RPS. At 32 clients, opening a new connection
for every request produced 5,160/6,716 RPS for Wasm products/statistics, versus
5,853/7,322 for QuickJS native JSON. Reused-connection p99 medians were
10.04/6.09 ms for Wasm and 8.72/8.12 ms for QuickJS native JSON; these are
closed-loop saturation latencies.

The bookkeeping-only build held approximately 1,932 RPS throughout a separate
30-second products run, with five-second windows between 1,914 and 1,955 RPS.
This removed the old downward trend before the JSON optimization. After both
changes, two 30-second runs per engine with two workers and 32 persistent
clients produced:

| Engine | First five seconds, RPS | Final full five-second window, RPS | Entire run, RPS |
| --- | ---: | ---: | ---: |
| Previous Wasm | 1,997 | 1,428 | 1,633 |
| Current Wasm | 5,751 | 5,944 | 5,871 |
| QuickJS, shared JSON | 5,017 | 4,878 | 4,971 |
| QuickJS, native JSON | 6,483 | 6,555 | 6,474 |

Sustained Wasm throughput is 3.60 times the previous result and 9.3% below the
native-JSON QuickJS control. Both final Wasm runs stopped accumulating RSS
after the initial rise: approximately 32.6 to 32.7 MiB and 32.1 to 32.3 MiB from
the first five-second snapshot to the end. No continuing decline was observed
within these 30-second runs; they are not a multi-hour soak.

Separate allocation diagnostics measured products at 33,021 to 11,118 guest
allocations per request and statistics at 21,727 to 7,056, comparing the
bookkeeping-only build with the final build. That is 66–68% fewer allocations,
with one dispatch and zero explicit application host calls per request in both
builds. Final native profiles put the quote and string-parser wrappers at
0.73% and 0.38% of sampled cycles including callees. Remaining costs include
the surrounding JSON encoder, header construction, query handling, and dynamic
variable/property access. Profiles execute guest dispatch directly without
TCP and are diagnostic; their timings are not HTTP throughput results.

Memory figures now distinguish compilation from serving. Medians after the
30-second products runs (two workers and 32 clients):

| Process | RSS, MiB | PSS, MiB | Private dirty, MiB |
| --- | ---: | ---: | ---: |
| Wasm, compiler child has exited | 32.51 | 30.38 | 22.04 |
| QuickJS, shared JSON | 13.22 | 11.17 | 3.72 |
| QuickJS, native JSON | 12.99 | 10.95 | 3.63 |
| Wasm, compilation in serving process (one control run) | 434.76 | 432.62 | 411.64 |

These are complete host-process measurements, including Rust, executable code,
transport, and all guest workers. PSS apportions shared resident pages; neither
RSS nor PSS is a guest-heap measurement. The compiler child still peaks at a
median **442.18 MiB** (440.47–443.29 MiB across 24 compilations) and takes
**1.378 seconds** including serialization and process overhead. Loading its
module in the parent takes a median **1.77 ms**. Isolation removes retained
compiler memory from serving; it does not remove cold compilation time or the
transient peak. Compiler RSS is measured per child, not as aggregate startup
memory across child and parent. The in-process control served 5,835 RPS, close
to the isolated runs, while retaining about 402 MiB more resident memory.

The final catalog is **383,448 bytes (374 KiB)** of core Wasm, or **224,977 bytes
(220 KiB)** stripped: only 3,438/2,005 bytes larger than before. Its serialized
Wasmtime native-code module is 3,151,208 bytes (3.01 MiB). The release comparison
host, including optional QuickJS, is 39,182,656 bytes (37.4 MiB). These are
different artifacts; the small Wasm module still requires its embedding.

All 72 final short trials and seven sustained runs passed response and load
checks. The 34 correctness fixtures still match the frozen original TypeScript
catalog under Deno. The Rust suite passed **136 tests**, with five existing
optional tests ignored. New regressions check bounded interner storage under
churn, native/fallback JSON strings and errors, and prepared-module state,
deadlines, and recovery. Default and HTTP-only builds, Clippy, formatting, and
raw/stripped Wasm validation also passed.

Reproduction commands and profiling usage are in
[`examples/http/catalog.md`](examples/http/catalog.md). Evidence is preserved
under `target/http-catalog-tuning/`: `run.py` runs the frozen comparison,
`analyze.py` produces `comparison.json`, the `fresh-*` and `native-json-*`
directories contain individual trials, and `soak/`, `native-json-soak/`, and
`in-process-soak/` contain sustained measurements. `bookkeeping-soak/` isolates
the first fix; `profile-bookkeeping/`, `profile-final/`, and `allocations/`
hold diagnostics. `final/` and `source-sha256.json` identify the exact artifacts
and source, with test/build logs alongside them. Earlier reports are unchanged.

### Catalog header, array-length, and substring primitives (2026-10-24)

The next batch implements the three profiled candidates and removes the
temporary empty body created for each incoming request. The catalog source
remains unchanged, and the optimizations apply to the runtime libraries:

- Header names are validated and ASCII-lowercased in one Wasm scan, with one
  output buffer allocated only when case conversion is needed. Header values
  are validated and their trim bounds determined in one scan. Already
  normalized inputs are reused. The JS wrappers preserve coercion and errors,
  and pass primitive strings through without an empty-string concatenation.
- `setArrayLength` calls a guarded Wasm helper for real arrays, avoiding the
  temporary property-descriptor object and associated JS lookups. It reuses
  the existing conversion and resize path. Array-like objects retain the JS
  fallback, including setters. JAWSM currently synthesizes array length as
  always writable; this change does not add read-only array-length support.
- The HTTP `String.slice` wrapper normalizes indices as before, then copies
  UTF-16 code units into one exactly sized buffer. GC strings use `array.copy`;
  literals use unboxed loads from linear memory. Full-length slices return the
  input string. QuickJS's adapter now captures its built-in slice before the
  shared wrapper is installed, giving that control efficient substring copying
  too. The QuickJS results below also enable native JSON.
- Incoming requests receive their actual body in the constructor options,
  avoiding construction and replacement of a disposable empty body.

The previous frozen build was rerun as a control on the same host. The protocol
remains three three-second samples per condition, 350 ms warmup, fresh servers,
server CPUs 2,3 and client CPUs 6,7, serial loads, and isolated compilation.
Median RPS with two workers and 32 clients:

| Route | Connections | Previous Wasm, rerun | Current Wasm | QuickJS, native JSON and slice |
| --- | --- | ---: | ---: | ---: |
| Filtered products | Reused | 5,765 | 8,177 | 6,785 |
| Inventory statistics | Reused | 8,707 | 14,080 | 8,705 |
| Filtered products | New per request | 5,245 | 7,331 | 6,082 |
| Inventory statistics | New per request | 7,516 | 10,758 | 7,539 |

With connection reuse, Wasm improves **41.8% on products and 61.7% on
statistics**, and exceeds the current QuickJS control by **20.5% and 61.7%**.
Median server CPU cost falls from 340 to 239 microseconds per products request
and from 225 to 136 microseconds per statistics request. Reused-connection p99
medians are 8.61/5.21 ms for Wasm and 9.97/6.92 ms for QuickJS. These are
closed-loop saturation latencies, not an open-loop SLA.

With one worker and one persistent client, the current Wasm medians are
3,586/5,470 RPS for products/statistics, versus 3,024/3,807 for QuickJS. These
one-client results have no newly rerun old-build control. The short runs show
shared-host variation: the previous products control includes a 3,403 RPS
outlier, and current statistics spans 12,244–14,285 RPS. All repetitions and
ranges remain in the reports; these results concern this catalog workload.

Two 30-second products runs per mode, with two workers and 32 persistent
clients, confirm the gain under sustained load:

| Engine | First five seconds, RPS | Final full five-second window, RPS | Entire run, RPS |
| --- | ---: | ---: | ---: |
| Previous Wasm, rerun | 6,026 | 6,062 | 6,090 |
| Current Wasm | 9,130 | 9,108 | 9,200 |
| QuickJS, native JSON and slice | 7,180 | 7,214 | 7,199 |

Current sustained throughput is **51.0% above the previous build and 27.8%
above QuickJS**. Individual Wasm runs produced 9,211 and 9,188 RPS. Their RSS
rose slightly during initial load and then stabilized near 33 MiB. End-of-run
memory medians, after the compiler child has exited:

| Engine | RSS, MiB | PSS, MiB | Private dirty, MiB |
| --- | ---: | ---: | ---: |
| Previous Wasm, rerun | 32.10 | 29.94 | 22.03 |
| Current Wasm | 32.94 | 30.79 | 22.07 |
| QuickJS | 13.13 | 11.03 | 3.68 |

These are entire serving-process figures, not guest heap alone. Compiler peak
RSS is separately about 448 MiB, versus 443 MiB for the control; median cold
compiler time is 1.52–1.58 seconds across the new one-/32-client matrices,
versus 1.43 seconds for the control. Parent module loading is about 1.9 ms.
Isolation continues to separate retained compiler memory from serving, without
eliminating compilation cost.

The new native profile puts `Headers` construction at **3.11%** of sampled
cycles including callees, down from 17.25%, and `setArrayLength` at **2.19%**,
down from 11.51%. These inclusive percentages overlap with other callers and
must not be summed. The profile runs direct guest dispatch without TCP;
profiling and allocation diagnostics completed before throughput measurements.
Separate instrumentation counts products at **11,118 to 7,908 allocations per
request** and statistics at **7,056 to 4,653**, reductions of 28.9% and 34.1%.
Number boxes fall from 3,048 to 1,972 and from 1,877 to 916 respectively. Both
builds use one dispatch and zero explicit application host calls per request.

The catalog module is **388,183 bytes (379 KiB)**, or **227,649 bytes (222 KiB)**
after stripping all custom sections: increases of only 4,735 and 2,672 bytes.
The serialized Wasmtime native-code module is 3,198,472 bytes (3.05 MiB), and
the comparison host including optional QuickJS is 39,205,424 bytes (37.4 MiB).
The Wasm remains a core module requiring the Ferroscript embedding.

All **60 short trials and six sustained runs** passed their response and load
checks. The 34 oracle fixtures still match the original TypeScript catalog.
The complete debug suite passed **138 tests**, with five existing optional
tests ignored, by running Cargo's 48 test executables in bounded parallel
batches. All 31 HTTP tests were also rerun successfully after the final
primitive-string coercion adjustment. New regressions cover header validation
over all byte values, UTF-16 slice bounds and coercion order, actual use of the
native paths, descriptor-free array mutators, and array-like setters. Default
and HTTP-only builds, Clippy, formatting, and both Wasm validations passed.

Evidence is under `target/http-catalog-primitives/`. `comparison.json` collects
the measurements; `run.py` and `analyze.py` reproduce the frozen comparison and
analysis. `baseline-32/`, `current-32/`, and `current-1/` preserve short trials;
`baseline-soak/` and `current-soak/` preserve sustained runs. `profile-final/`
and `allocations/` hold diagnostics. `final/`, `source-sha256.json`, test logs,
and `check.py` identify the artifacts, sources, and verification. Earlier
reports and interrupted partial test/build logs remain preserved separately.

### Initial HTTP GC heap sweep (2026-10-24)

The HTTP host now accepts `--gc-heap-mib N`, an initial Wasmtime GC capacity
per worker. The default remains 8 MiB. This setting permits growth and works
with isolated compilation. Embedders can use `ServerConfig.gc_heap_initial_bytes`
or configure the prepared module's engine. Metrics expose actual per-worker
and aggregate GC/linear-memory capacities after each dispatch; these are not
live-object counts or RSS.

`scripts/bench-http-heaps.py` compares initial heaps on the unchanged catalog.
This run used two workers, 32 clients with HTTP/1.1 connection reuse, three
ten-second samples per route/setting, 350 ms warmup, fresh server processes,
rotated settings/routes, server CPUs 2,3, and client CPUs 6,7. One frozen release
binary served every condition. Compiler children exited before measurement;
no builds or tests ran concurrently with these loads. QuickJS enables its
native JSON and captured native slice. The host is still a shared development
machine, and this remains a small stateless catalog workload.

Throughput medians use three trials per route. RSS/PSS medians pool the six
end-of-load samples for each setting and include the entire serving process:

| Initial GC heap per worker | Serving RSS, MiB | PSS, MiB | Products RPS | Statistics RPS |
| --- | ---: | ---: | ---: | ---: |
| 8 MiB | 33.95 | 31.99 | 9,013 | 14,585 |
| 4 MiB | 25.81 | 23.84 | 8,879 | 14,532 |
| 2 MiB | 21.78 | 19.83 | 8,538 | 14,075 |
| 1 MiB | 19.94 | 17.99 | 7,811 | 12,709 |
| QuickJS reference | 13.97 | 12.12 | 7,062 | 8,956 |

Every observed Wasm heap stayed at its configured capacity, including startup,
warmup, and the two-second load samples. Linear memory remained 4.125 MiB per
worker at all settings; its capacity includes lazily resident packet staging
buffers. GC capacities above already include the copying collector's two
semispaces. They should not be doubled or added to process RSS.

Compared with 8 MiB, **4 MiB saves 24.0% of RSS** with a 1.5%/0.4% reduction
in products/statistics throughput. **2 MiB saves 35.9% of RSS** with a
5.3%/3.5% reduction, while remaining 20.9%/57.2% faster than this QuickJS
control. **1 MiB saves 41.3%**, but loses about 13% of throughput. Products
p99 medians are 5.96, 5.95, 6.02, and 6.93 ms for 8/4/2/1 MiB, versus
7.98 ms for QuickJS; these are closed-loop saturation latencies. Individual
8 MiB statistics trials ranged from 13,771 to 14,837 RPS, so small throughput
differences should not be treated as precise universal percentages.

Two further 30-second products runs per heap size confirm the 2 MiB tradeoff:

| Heap per worker | Products RPS | Serving RSS, MiB | PSS, MiB |
| --- | ---: | ---: | ---: |
| 8 MiB | 9,052 | 33.77 | 31.79 |
| 2 MiB | 8,583 | 21.24 | 19.29 |

The individual 2 MiB runs achieved 8,591 and 8,575 RPS, versus 9,046 and 9,057
at 8 MiB: a repeatable 5.2% throughput reduction. Actual GC capacities stayed
at 2 and 8 MiB per worker throughout, with no increasing serving-memory
trend. These four fresh-process runs passed another 1,058,286 timed requests.

The memory reduction is almost exactly the removed GC capacity: changing
two workers from 8 to 2 MiB removes 12 MiB of capacity and about 12.18 MiB
of RSS. Private dirty pages fall from 22.16 to 10.13 MiB. This attributes a
large part of the previous excess to resident guest heap capacity rather than
an irreducible embedding cost. Subtracting GC capacity leaves about 18 MiB
of serving RSS in this setup, including Rust HTTP infrastructure, generated
code, touched linear-memory pages, and runtime metadata; it is not a measure
of Wasmtime alone. Compiler peaks remain separate at approximately 449 MiB.

Smaller heaps also increase runtime slow-path traffic: products' Wasmtime
host-call-hook events rise from 0.077 per request at 8 MiB to 0.342 at 2 MiB
and 0.797 at 1 MiB, with zero explicit application host imports in all cases.
This is consistent with more frequent collection; these hooks count runtime
libcalls and are not a dedicated GC counter. Guest time rises from 216 to
228 and 250 microseconds per products request respectively.

For this application, 2 MiB is a useful memory/performance compromise and
4 MiB preserves almost all measured throughput. The runtime-wide default
remains unchanged pending evidence from larger live sets and other workloads.
For example:

```sh
target/release/ferroscript-http --isolate-compilation --workers 2 \
  --gc-heap-mib 2 examples/http/catalog.js
```

All 30 matrix trials passed their payload/status/byte-count checks, covering
3,177,971 timed requests. The 34 fixtures matched the original TypeScript in
Deno before and after each load. All 31 targeted HTTP/async/heap tests passed,
including growth beyond the initial capacity and preservation through module
serialization. Default and HTTP-only checks, Clippy, formatting, and four
invalid-CLI-input checks passed. Existing vendored JAWSM warnings remain.

Evidence is under `target/http-heap-sweep/`: `matrix/report.json` preserves
raw measurements, commands, startup metadata, validations, and memory samples;
`matrix/summary.json` contains the checked aggregate results. `sustained/`
contains the corresponding four longer runs and checked summary. `analyze.py`
checks load accounting, capacities, and idle request bookkeeping. `final/`
holds the frozen binary, application, lockfile, and source hashes, with build,
test, and verification logs alongside the reports.


### Standard APIs and an async gateway

The HTTP runtime now supplies HTTP(S) `URL`/`URLSearchParams`,
`setTimeout`/`clearTimeout`, composed abort signals and deadlines, and core
`Map`/`Set`. Parsing, encoding, hashing, collection storage and timer callbacks
stay in Wasm; Rust handles waiting and networking. Collections also work in the
generic JavaScript compiler. The existing typed lowering path is unchanged.

[`gateway.js`](examples/http/gateway.js) demonstrates parallel upstream fetches,
JSON merging, deduplication, a cancellable retry and deadline cleanup using these
APIs. [`gateway.md`](examples/http/gateway.md) specifies coverage, limits and
benchmark reproduction. [`bench-http-gateway.py`](scripts/bench-http-gateway.py)
compares the same application with QuickJS using concurrent persistent clients,
delayed upstreams, and both 2 MiB and 8 MiB initial Wasm heaps per worker.
Compiler memory is isolated from serving memory; allocation diagnostics are
separate from timed measurements.

The gateway matrix completed 223,505 timed requests with all checks passing.
With two workers and 32 persistent clients, immediate-upstream medians were
**1,138 RPS for Wasm versus 1,561 for QuickJS**; five-millisecond upstream delays
produced 1,038 versus 1,572 RPS (Wasm's 2 MiB initial setting). The 8 MiB setting
was similar. This richer workload is CPU-bound at these client counts, and
QuickJS is faster. URL unchanged-text fast paths removed about 11% of total
guest allocations; URL processing remains a substantial cost.

The resulting module is **556.4 KiB Wasm** (4.55 MiB serialized native code).
Serving RSS is roughly 37–52 MiB for Wasm at 32 clients versus 18 MiB for QuickJS;
at 128 clients it is about 122 versus 31 MiB. Both initial heap settings grow
under concurrency, reaching the same combined 96 MiB GC capacity at 128 clients.
The separately measured compiler peaks around 646 MiB RSS and exits before
serving. Full latency, memory, limits and reproduction details are in
[`gateway.md`](examples/http/gateway.md); raw evidence is under
`target/http-features/`.

Thirty-second gateway runs at 128 clients added 107,800 validated requests.
Ending RSS was 124 MiB for the 2 MiB initial setting, 155 MiB for 8 MiB initial,
and 33 MiB for QuickJS. The larger-initial-heap run underwent another growth
step around second 16 (128 MiB combined GC capacity). Resource gauges returned
to zero after every run; the observed heap growth is retained in the report,
not interpreted as proof of a long-term memory bound.

### HTTP allocation paths (2026-10-24)

The HTTP runtime now uses Wasm primitives for URL character operations, lazy
search-parameter creation/query serialization, direct incoming request/response
construction with owned header pairs, and zero/single-chunk buffered-send fast
paths. Version 2 packets replace JSON metadata with bounded compact fields
encoded and decoded inside Wasm. The host reuses its input packet buffer and
continues to support older JSON-metadata artifacts. Application host calls remain
zero; neither benchmark application needs TypeScript annotations or code changes.

Fresh before/after measurements completed **108 trials and 2,660,151 timed
requests**, with compilation isolated and allocation instrumentation disabled.
Median RPS from three five-second trials, two workers, 32 persistent HTTP/1.1
clients and 2 MiB initial Wasm heaps per worker:

| Workload | Before | After | Change | Current QuickJS |
| --- | ---: | ---: | ---: | ---: |
| Catalog products | 8,126 | 10,541 | +29.7% | 7,226 |
| Catalog statistics | 13,287 | 21,644 | +62.9% | 9,201 |
| Gateway, immediate upstreams | 1,110 | 1,593 | +43.5% | 1,616 |
| Gateway, 5 ms upstream delay | 1,017 | 1,492 | +46.7% | 1,609 |

The full matrix also covers 8 MiB initial heaps and 128 gateway clients. Gateway
throughput improves 27–47% overall and reaches roughly QuickJS throughput with
immediate upstreams; delayed cases remain 7–11% behind. Separate instrumentation
measures about 33% fewer gateway allocations, and 28%/45% fewer catalog
products/statistics allocations. URL-only probe allocations fall about 32%.

This improves execution cost without consistently reducing serving memory.
The catalog remains around 22/34 MiB RSS at 2/8 MiB initial heaps. The gateway's
30-second, 128-client runs end near 156 MiB RSS with 128 MiB combined GC capacity,
versus 33 MiB RSS for QuickJS. Resource gauges settle to zero, but these short
runs do not establish a long-term memory bound. The gateway module grows only
about 15 KiB to 571.2 KiB Wasm; isolated compiler peak RSS is about 665 MiB.

All 69 targeted regression tests and Clippy/format/feature checks passed,
including live URL mutation, encoding edge cases, async streaming/cancellation
and the CLI. An artifact compiled by the old build also passed under the new
host. Full results and reproduction are in [catalog.md](examples/http/catalog.md#http-allocation-optimization-rerun-2026-10-24)
and [gateway.md](examples/http/gateway.md#allocation-optimization-rerun-2026-10-24);
raw reports, binaries, hashes and emitted artifacts are in
`target/http-web-allocations/`.

### HTTP live memory diagnosis (2026-10-24)

Repeated load/drain/GC measurements found no per-request leak in the measured
guest live set or outstanding Rust allocations. Across 360,000 load requests,
the gateway with two instances settled at **321.1 KiB of live guest data after
GC**, despite retaining **128 MiB of GC capacity** and about **159 MiB RSS**.
With one instance, the corresponding figures were 161.5 KiB live, 64 MiB
capacity and 93.4 MiB RSS. These are drained measurements, not peak live memory
during concurrent traffic.

In the primary two-worker run, live guest bytes and outstanding Rust allocations
were exactly stable from 20,000 through 80,000 requests. The latter measured
5.869 MiB. A control with no intermediate forced collections reached the same
321.1 KiB live guest set. GC reclaimed objects for reuse without shrinking
capacity or RSS; the small initial heap settings are not hard memory limits.

The opt-in diagnostic allocator excludes mapped memory, direct C allocations
and allocator caches/fragmentation, so these finite runs do not prove absence
of every possible leak. They do locate the main footprint in retained guest
heap capacity. [The detailed report](examples/http/gateway.md#live-memory-and-retention-diagnosis-2026-10-24)
contains the controls, limitations and reproduction with
[`diagnose-http-memory.py`](scripts/diagnose-http-memory.py). Raw evidence and the
instrumented binary are in `target/http-memory-cycles/`.

### HTTP bulk string search and splitting (2026-10-24)

The HTTP runtime now executes `String.prototype.indexOf` and string-separator
`split` through Wasm helpers with unboxed UTF-16 scans. Observable coercion and
custom split handlers remain supported; explicit nullish receivers now reject
correctly. Application source and type annotations do not need changes. QuickJS
keeps its own native search/split implementations for the comparison.

The clean rerun completed 108 timed trials and 3,541,729 validated requests.
Medians of three five-second runs, two workers, 32 persistent clients and
2 MiB initial GC heaps per worker:

| Workload | Before RPS | After RPS | Gain | QuickJS RPS |
| --- | ---: | ---: | ---: | ---: |
| Gateway, no upstream delay | 1,728 | 2,621 | +51.6% | 2,031 |
| Gateway, 5 ms upstream delay | 1,613 | 2,522 | +56.3% | 2,040 |
| Catalog products | 11,055 | 14,485 | +31.0% | 7,887 |
| Catalog stats | 22,014 | 27,100 | +23.1% | 9,887 |

QuickJS uses its improved native-search reference. At 128 clients, gateway
throughput improves 44–49% across the heap/delay settings, though QuickJS still
has better p99 latency in the zero-delay case. Full gateway allocation counts
fall about 39%, and the isolated URL probe allocates 66% fewer incremental
objects. The equal-request memory control finishes at 155.55/155.82 MiB RSS
before/after, with identical GC capacity. Forty-six targeted tests and the
relevant build/Clippy checks pass.

Raw results and hashes are in `target/http-string-search-quiet/`; earlier
database-contended timing results remain separate and are excluded here.
[Implementation, diagnostic evidence and rerun commands](examples/http/gateway.md#bulk-string-search-and-split-2026-10-24)
are documented with the gateway workload.

### HTTP bulk URL parsing and builtin normalization (2026-10-24)

The next pass moves HTTP slice normalization, Math extrema and URL host/port
scans into Wasm, and extends generic JS binding optimization to observed
`arguments` and safe mutable cells in functions with exception/lexical scopes.
The application sources and benchmark harnesses are unchanged. QuickJS keeps
its native slice implementation for the reference.

All 108 timed trials passed, covering 4,311,302 requests. Medians of three
five-second trials with two workers, 32 persistent clients and 2 MiB initial
GC heaps per worker:

| Workload | Before RPS | After RPS | Gain | QuickJS RPS |
| --- | ---: | ---: | ---: | ---: |
| Gateway, no delay | 2,637 | 3,728 | +41.3% | 2,047 |
| Gateway, 5 ms delay | 2,539 | 3,283 | +29.3% | 2,071 |
| Catalog products | 14,550 | 19,307 | +32.7% | 7,921 |
| Catalog stats | 27,191 | 31,072 | +14.3% | 9,932 |

At 128 clients, gateway throughput improves 41–56% across the heap/delay
settings. Full gateway allocations fall 35.1%, and the isolated URL probe's
incremental allocations fall 73.4%. All new bulk work stays inside Wasm.
107 distinct tests and the relevant formatting/build/Clippy checks pass.

There is a memory tradeoff: the equal-work delayed 128-client control rises
from about 127 to 159 MiB RSS, with retained GC capacity rising from 96 to
128 MiB. A reverse-order repeat reproduces it. The settled live guest set
remains about 327 KiB, and the zero-delay control stays near 157–158 MiB RSS
before/after. Fewer allocations do not guarantee smaller retained heaps.

[Implementation, complete results and memory controls](examples/http/gateway.md#bulk-url-parsing-numeric-builtins-and-broader-binding-optimization-2026-10-24)
are documented with the gateway workload. Frozen binaries, source snapshots,
profiles, all raw trials and `comparison.json` are in `target/http-bulk-runtime/`.


### HTTP continuation, URL and GC growth pass

The next pass adds guarded method lookup, bulk Wasm URL path/query operations,
flat promise jobs, smaller async frames with reference cleanup, and a GC growth
recheck after a required collection. Full TCP profiles, JSON POSTs and a 1 MiB
streaming proxy expand the measurements beyond the small gateway response.
These apply to ordinary JavaScript; no special TypeScript annotations are needed.

At two workers, 32 clients and 2 MiB initial heaps per worker, median gateway
throughput improves 3,688 → 3,844 RPS (+4.2%; QuickJS 2,044). JSON POSTs improve
1,195 → 1,210 (+1.3%; QuickJS 904). Catalog throughput is essentially unchanged.
The 1 MiB proxy remains around 328 RPS versus QuickJS 848; this pass does not
close that gap.

Memory and collection frequency matter at 128 clients. An equal-work delayed
gateway control reduces runtime RSS 159.92 → 95.24 MiB and total retained GC
capacity 128 → 64 MiB. Its settled live guest set remains about 328–330 KiB.
The smaller heap can cost throughput: the delayed 128-client median falls 4%.
At equal capacity (64 MiB initial per worker), throughput instead improves
6.3% without upstream delay and 3.9% with delay, at similar RSS. The initial
heap default is unchanged.

Gateway allocations fall 3.7%, but numeric boxes rise slightly and the new
workloads’ total counts barely change. The proxy profile puts about 65% of
self CPU samples in packet ingress/egress code containing bytewise transfers;
bulk byte movement is a stronger next target than further URL tuning.

The gateway Wasm grows only 0.43% to about 594 kB. Compiler peak RSS is still
around 674 MiB and is measured separately from serving memory. 68 targeted
tests and 180 timed trials (5,215,857 requests) pass. See
[the detailed gateway report](examples/http/gateway.md#continuation-url-and-gc-growth-pass)
for per-workload throughput, runtime/QuickJS memory, caveats and reproduction.
Raw data, source/binary hashes, profiles and controls are in
`target/http-runtime-dispatch/`.

### HTTP bulk byte transfers (2026-10-25)

HTTP packets of at least 4 KiB now enter Wasm directly as packed GC byte arrays
through Wasmtime 50's bulk API. Large outgoing bodies use Wasm `array.copy`
snapshots and bulk extraction at the existing return boundary. This removes
the byte-by-byte transport loops without adding application imports or extra
per-chunk transitions. Small packets and older modules retain the linear-memory
path. Mutable buffer snapshots, retained views, trap cleanup and the logical
2 MiB output limit are preserved.

Three repeated HTTP/1.1 keepalive runs, two workers and 2 MiB initial heaps:

| 1 MiB streaming proxy | Before RPS | Bulk RPS | Speedup | QuickJS RPS |
| --- | ---: | ---: | ---: | ---: |
| 32 clients | 325 | 723 | 2.22× | 855 |
| 128 clients | 300 | 621 | 2.07× | 739 |

Whole-server CPU per request falls from 5.94 to 2.48 ms at 32 clients and from
6.31 to 2.98 ms at 128. Fresh CPU profiles put the old packet-copy functions
at about 68% of self samples before and below 1% after. Generated Wasm grows
by 895 bytes. Fixed-work controls retain exactly the same measured guest live
bytes as before; settled RSS is 94.7 MiB at 32 clients and 322.6 MiB at 128,
with stable idle collections and drained request/I/O bookkeeping.

Most small-packet controls change by roughly 1% or less. The 128-client,
zero-delay gateway falls 9% with variable grown heap capacities; an additional
equal-capacity comparison measures a smaller 1.6% loss. The bulk improvement
is workload-dependent. All 56 targeted tests and 132 timed trials pass, covering
3,048,332 measured requests.

[Implementation, complete measurements and reproduction](examples/http/gateway.md#bulk-http-byte-transfer-2026-10-25)
are documented with raw reports, frozen binaries and profiles in
`target/http-bulk-copy/`.

### HTTP staging copies and scoped locals (2026-10-25)

The next pass removes two incoming body staging copies, avoids zeroing outgoing
Rust buffers immediately before filling them, and extends binding optimization
to uncaptured, unshadowed function variables in functions with lexical or
exception scopes. The HTTP event dispatcher now has 3 dynamic declaration sites
instead of 29, with 26 bindings promoted to Wasm locals. Captured cells, catch
and lexical scopes, emission-time byte snapshots and the packet ABI remain
intact. The two checked GC-array host helpers are recorded in the Wasmtime
fork's patch; no new guest imports or unsafe Rust were added.

Three-round medians, two workers, 2 MiB initial GC heaps and persistent HTTP/1.1:

| Workload | Clients | Before RPS | After RPS | Change | QuickJS after |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 MiB proxy | 32 | 720 | 866 | +20.4% | 866 |
| 1 MiB proxy | 128 | 620 | 658 | +6.0% | 777 |
| Gateway, 0 ms upstream | 32 | 3,675 | 4,153 | +13.0% | 2,037 |
| Catalog products | 32 | 19,074 | 19,844 | +4.0% | 7,895 |
| Catalog statistics | 32 | 30,829 | 33,071 | +7.3% | 9,872 |
| JSON POST | 32 | 1,222 | 1,235 | +1.1% | 907 |

QuickJS also receives the shared Rust network-buffer improvement. Ferroscript
matches its proxy throughput at 32 clients but still trails at 128. The updated
128-client proxy uses half the grown GC capacity (16 rather than 32 MiB total).
A separate equal-capacity comparison improves **611 → 726 RPS (+18.9%)**,
about 94% of QuickJS's 774 RPS. It starts both workers at 16 MiB; the initial
heap default was not changed.

Proxy GC allocations fall **22%** and gateway allocations **5%**. Timed proxy
RSS falls **98.89 → 96.06 MiB** at 32 clients and **298.62 → 268.69 MiB** at
128, excluding the compiler. Fixed-work retention controls drain successfully
and retain stable, slightly smaller live sets through idle collections. The
proxy Wasm shrinks by 5,856 bytes. All **70 targeted tests and 156 timed trials**
pass, covering **3,229,215 measured requests**.

[Complete results, heap controls and implementation](examples/http/gateway.md#incoming-copies-output-initialization-and-scoped-locals-2026-10-25)
are documented with frozen builds and raw evidence in `target/http-copy-scopes/`.

### HTTP allocations and idle GC memory

The HTTP Promise library now avoids executor/resolver closures for internal
continuations and allocates reaction lists lazily. The default HTTP GC growth
policy keeps a 50% live-capacity target below 8 MiB per Store and uses 65% at or
above that threshold. This preserves throughput for small heaps while allowing denser
larger heaps. `--gc-target-percent N` overrides it uniformly.

On Linux, idle workers collect once and discard unused GC backing pages after
one second without application events and with no active requests. Virtual
reservations, logical capacity and live application state remain intact.
`--gc-idle-ms N` changes the delay; `0` disables reclamation. Both controls are
available in `ferroscript serve` and `ferroscript-http`.

Linux CLI and HTTP server builds use `tikv-jemallocator` by default, with background threads
and 1,000 ms dirty/muzzy decay. This releases eligible free native pages without
waiting for the HTTP server to become completely idle. Wasmtime GC reclamation
is separate. Build with `--no-default-features --features http` to use the system
allocator instead. `_RJEM_MALLOC_CONF` overrides jemalloc's startup policy.
The allocator is installed by the CLI and HTTP executable; embedding the Rust
library leaves allocator selection to the host. Other platforms use `System`.

In a system-allocator build, `--native-heap-idle-ms 1000` additionally opts into
native page reclamation on Linux/glibc. It waits for requests, streams, fetches and
timers to drain and for worker idle GC to finish, then calls `malloc_trim(0)`
once on a blocking thread. The default is `0` (disabled). This is process-wide:
it returns free glibc pages, without reducing live data or Wasm heap capacity.
It never pauses admission, so resumed traffic can overlap allocator work and
fault discarded pages back in. Pending background timers prevent trimming.
The metrics endpoint reports call counts, calls that released pages, total time
and maximum time under `native_idle_trim*`; the release count is not bytes.
See [native idle trimming and its benchmark](examples/http/idle-native-trim.md).
Jemalloc builds reject this glibc-only option; use allocator background decay.

With two workers, three-round HTTP medians improve 859 → 904 RPS for the
32-client one-MiB proxy, 657 → 712 at 128 clients, and 3,311 → 3,833 for the
128-client zero-delay gateway. Loaded RSS is not uniformly lower. In separate
fixed-work burst/idle controls, final idle gateway RSS falls 95.75 → 32.62 MiB
(QuickJS 31.43), and proxy RSS falls 289.53 → 254.55 MiB (QuickJS 250.83).
The first proxy request after idle costs about 1.6 ms more than with reclamation
disabled. These are local workload measurements, not general engine parity.

See [the complete results and tradeoffs](examples/http/gateway.md#promise-allocation-and-gc-retention-2026-10-25)
and the frozen reports in `target/http-gc-retention/`. All 49 targeted tests and
120 timed trials pass; compiler memory is excluded from serving RSS.

### HTTP allocation ownership and resident memory (2026-10-25)

Native heap profiling found 225.8 MiB of the proxy's 232.2 MiB malloc peak in
HTTP read buffers. Bounded incoming reads, an outbound buffer cap and prompt
release of empty buffer views reduce that transport footprint for both engines.
The JavaScript runtime now defers function property maps/prototypes, pools
immutable literals and ASCII characters, and avoids synthetic descriptors on
ordinary array-length reads. An untouched callback avoids seven metadata objects
(288 bytes on the current GC layout). Application source and GC policies remain
the same.

Three alternating-order rounds, two workers per engine, 2 MiB initial GC heaps,
keepalive and isolated compilation produced these medians. Catalog uses 32
clients; the other rows use 128. QuickJS also gets the transport fixes.

| Workload | Ferro RPS before → after | Ferro RSS before → after | QuickJS RPS | QuickJS RSS |
| --- | ---: | ---: | ---: | ---: |
| Gateway, no delay | 3,766 → 4,060 | 92.0 → 61.3 MiB | 2,026 | 30.7 MiB |
| Gateway, 5 ms delay | 3,678 → 4,048 | 79.6 → 63.3 MiB | 2,037 | 30.4 MiB |
| 1 MiB proxy | 703 → 695 | 274.4 → 116.9 MiB | 715 | 85.7 MiB |
| JSON POST | 1,236 → 1,379 | 26.2 → 26.1 MiB | 905 | 18.7 MiB |
| Catalog products | 19,996 → 21,464 | 22.7 → 22.4 MiB | 7,946 | 13.9 MiB |
| Catalog statistics | 33,788 → 35,234 | 22.8 → 22.4 MiB | 9,985 | 13.8 MiB |

At 32 proxy clients, Ferro RSS falls 95.4 → 46.1 MiB, with a 9.8% throughput
cost. The smaller buffers also cost QuickJS throughput. Guest allocation bytes
per request fall 24.5% for gateway, 39.5% for JSON, 11.5% for catalog products,
12.4% for an empty response, and 3.5% for the proxy (excluding host-created input
arrays). Allocation traffic and resident memory are different measurements.

QuickJS memory parity is not yet reached. The small Wasm handlers still touch
4 MiB of GC capacity plus about 4 MiB of generated code and adjacent read-only
image pages. Property/closure storage, string conversions and scalar boxing are
remaining allocation targets. The pass completes 106 targeted tests and 120
timed trials totaling 3,144,009 validated requests. Resource gauges drain and
frozen source/binary hashes are verified.

[Full profiling evidence, tradeoffs, ranges and reproduction](examples/http/gateway.md#allocation-ownership-and-resident-memory-2026-10-25)
include the new [`profile-http-memory.py`](scripts/profile-http-memory.py) driver.
Raw evidence is in `target/http-memory-attribution/`, starting with
`comparison.json`, `memory-summary.json`, `validation.json` and `provenance.json`.


The [allocation reduction checkpoint](examples/http/gateway.md#allocation-reduction-checkpoint-2026-10-25)
reduces guest allocation traffic by roughly 25–27% for JSON, catalog and gateway,
with 77 targeted tests and 30 validated screening trials. QuickJS RSS parity
remains unachieved; `target/http-memory-parity/checkpoint.json` records the
measurements and next allocation targets.

The [compact binding storage follow-up](examples/http/gateway.md#compact-binding-storage-2026-10-25)
removes per-variable GC objects, reducing the live graph with 128 suspended
gateway requests by 10.2%. At 32 gateway clients, smaller heaps save about
4 MiB RSS with a 5% throughput cost; matching larger initial heaps largely
removes that cost. Longer proxy controls show unchanged performance at 32
clients and 1.6% more throughput at 128, with 0.22 MiB more RSS. The change is
retained under the accepted performance/memory tradeoff. All 140 targeted tests,
the staged memory diagnostic and 141 timed trials pass. QuickJS process-RSS
parity remains unachieved; allocation traffic, live data, retained heap pages
and compiled code are reported separately.

The [smaller property-map follow-up](examples/http/gateway.md#smaller-property-maps-and-code-size-controls-2026-10-25)
reduces ordinary maps from 64 to 48 GC bytes and the 128-request suspended
gateway graph by another 3.72%. Same-host controls show small stats/JSON RSS
savings, but delayed gateway throughput falls 1.9% and RSS rises 0.95 MiB;
this is a mixed result, not a general RSS improvement. Disabling compiler
inlining saves 1.1–1.9 MiB RSS in a separate screen but costs 7.4–9.7%
throughput, so defaults remain unchanged. All 144 targeted tests, the staged
census and 162 timed trials pass. QuickJS RSS parity remains unachieved;
temporary argument arrays are the next measured allocation target.

The [scalar-call follow-up](examples/http/gateway.md#scalar-call-arguments-and-the-remaining-rss-gap-2026-10-25)
passes eligible small argument lists directly in Wasm parameters, preserving a
general fallback for escaping or observable argument buffers. Ordinary JS needs
no changes. Guest allocation traffic falls 17–25% across the small HTTP cases;
the large proxy saves about 2% including incoming body buffers. Longer controls
show about 2.9% more stats throughput and 2.8% more gateway throughput, with
0.62 and 0.21 MiB more RSS. JSON throughput is roughly unchanged with 0.70 MiB
more RSS; stats p99 rises by 0.08 ms. The measured tradeoff is retained.
Across 138 timed trials, only the 128-client proxy falls within the revised
5–10% QuickJS RSS target (7.7% extra). Other cases remain 20–56% higher:
lower allocation traffic has not reduced their resident GC capacity, and the
calling adapters add some compiled code.
All 185 targeted tests, the staged memory census, CLI checks, formatting and
source/binary audit pass.

The [bounded array-storage follow-up](examples/http/gateway.md#bounded-array-storage-and-practical-rss-parity-2026-10-25)
reuses backing capacity, clears truncated references and shares zero-length
storage while preserving array identity. Guest allocation traffic falls another
4–7%; the large proxy saves about 0.5% including host input buffers. The live
128-request gateway graph shrinks 2.05%, but resident GC capacities remain
unchanged. Same-host controls show roughly 1% more throughput, mixed latency
and small RSS changes. Additional JSON controls beat the original baseline by
10.1% in throughput with lower p99, at 0.72 MiB more RSS. The tradeoff is retained.
All 189 targeted tests pass; 144 timed trials validate 8.77 million requests.
Only proxy/128 has median RSS within 10% of QuickJS, at 9.8% extra, and its
individual rounds range from 7.3% to 14.3%. Other cases remain 21–55% higher;
broad practical RSS parity remains unachieved.

The [compiled-backing and heap follow-up](examples/http/gateway.md#compiled-file-backing-and-smaller-heap-controls-2026-10-26)
finds another 0.52–0.72 MiB of resident compiled-file backing outside process
RSS. The profiler now measures it without double-counting clean aliases or
private copies. Discarding compiled-image mappings lowers RSS while retaining
the backing, so that change is rejected. Forty-five repeated heap trials show
that 1 MiB initial heaps save about 2 MiB on catalog/JSON at a 1.5–3.9% throughput
cost; gateway retains the same final capacities. The 2 MiB default and production
runtime remain unchanged. Practical QuickJS memory parity is still unachieved.

The [inlining and error-helper controls](examples/http/gateway.md#inlining-budget-and-cold-error-controls-2026-10-26)
reduce compiled size by lowering the inlining budget, but save only about
0.7–2.6 MiB RSS while losing throughput. Selectively outlining error construction
does not establish a useful alternative: compiled modules grow about 1%, and
longer JSON controls do not repeat the initial latency improvement. Sixty
validated timing trials and four separate residency profiles leave production
defaults unchanged. Practical QuickJS memory parity remains unachieved.


The [fractional-heap controls](examples/http/gateway.md#fractional-heap-controls-and-async-lifetime-audit-2026-10-26)
leave heap defaults unchanged: smaller diagnostic heaps do not reach the full
QuickJS memory target and show performance tradeoffs. The
[native async lifetime improvement](examples/http/gateway.md#native-async-bindings-and-suspension-lifetimes-2026-10-26)
is retained. Eligible async bindings use Wasm locals/frames, and unused frame
references are released before await while preserving closures and exception
paths. The pending gateway graph shrinks 12–19%; throughput improves 0.8–3.8%
across gateway cases, with mixed RSS changes of −0.8 to +1.2 MiB. All 191 targeted
tests pass. Ninety-six timed trials validate 3.31 million requests, including
longer JSON controls with one retained slow outlier. Only proxy/128 reaches the
10% QuickJS RSS tolerance (6.1% extra); other cases remain 18.5–54.2% higher.
The short gateway residency profile delays heap growth, but sustained runs still
retain the same GC capacity. Broad practical memory parity remains unachieved.


The [native async capability and bounded-name-cache follow-up](examples/http/gateway.md#native-async-capabilities-and-bounded-name-reuse-2026-10-26)
removes resolver closures from compiled async frames and makes the existing
128-name cache tolerate collisions without increasing its retention bound.
The pending gateway live graph shrinks 4.3%; sustained GC capacity stays unchanged.
Longer gateway/proxy controls gain about 1.5% throughput with 5–6% lower p99 and
modest RSS increases. Stats is 0.5% slower; JSON throughput is unchanged with
higher median p99. Two broader observer optimizations are rejected after measured
regressions. All 194 targeted checks pass, and the final candidate validates
8.03 million requests across 144 timing trials. Only proxy/128 reaches the 10%
QuickJS RSS tolerance (9.6% extra); the other cases remain 25–57% higher.

The [ordinary-serving residency profiles](examples/http/gateway.md#ordinary-serving-memory-attribution-2026-10-26)
separate the remaining gap without forced GC or allocation instrumentation.
Compiled Wasm mappings contribute 3.9–4.6 MiB, plus 0.5–0.8 MiB of resident
backing outside RSS. Anonymous memory adds most of the other difference;
native executable residency differs by only 0.03–0.33 MiB in these profiles.
Normal idle GC releases much of the heap capacity after traffic stops, but the
continuous-load gap remains. Thirty-two profiles validate 1.02 million requests;
runtime code and benchmark results are unchanged.

The [truthiness follow-up](examples/http/gateway.md#truthiness-simplification-and-the-10-memory-target-2026-10-26)
removes repeated Boolean conversion and branch checks. Longer controls gain
about 7% JSON, 6.6% products and 4.7% stats throughput, with small mixed RSS
changes. All 195 targeted checks and five CLI checks pass; 180 timing trials
validate 15.79 million requests. A 1 MiB heap saves about 2 MiB on small cases
but worsens JSON tail latency, so defaults stay unchanged. At the measured
2 MiB setting, RSS remains 11.6–56.1% above QuickJS across the matrix; the
optional 1 MiB proxy/128 median is within 10%, but broad practical memory parity
remains unachieved. Whole compiled images shrink less than 1%.

The [selective-inlining follow-up](examples/http/gateway.md#smaller-compiled-helpers-with-selective-inlining-2026-10-26)
keeps large helpers shared while preserving small-callee inlining. Compiled
images shrink 24–26%, and full-matrix median RSS falls about 1–2 MiB. Longer
controls show 0.3–3.6% more throughput with 0.8–1.9 MiB less RSS; JSON/32 p99
rises 1.42 ms, so latency results remain mixed. Separate profiles confirm
0.9–1.2 MiB less resident compiled code/data with unchanged GC capacities.
The change passes 195 runtime checks and five CLI checks; 132 production timing
trials validate 8.66 million requests. Only proxy/128 meets the 10% QuickJS RSS
tolerance on the full-matrix median (8.1% extra); other cases remain 19–50%
higher. Broad practical memory parity remains unachieved.


### Detailed HTTP memory profiles

The opt-in `--memory-details` flag on `serve` and `ferroscript-http` exposes
read-only per-worker memory snapshots and GC event counters. The HTTP benchmark
scripts accept the same flag for guest/compiled/host residency accounting.
See [HTTP memory measurements](examples/http/memory-details.md) for the full
field definitions, fresh-process workload matrix, optional final live-object
census, and separate Rust allocator diagnostics. Capacity, occupied bytes,
resident pages and live objects are reported separately.

[Native allocators and Wasmtime memory controls](examples/http/allocator-comparison.md)
compares glibc, mimalloc v3 and jemalloc with separate native allocation profiles.
It also tests Wasmtime GC growth limits and the existing unused-page release hook,
and distinguishes kernel-discardable pages from allocator-retained free blocks.
