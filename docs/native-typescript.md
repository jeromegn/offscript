# Native TypeScript

Offscript compiles TypeScript in two ways. This guide covers the **native
mode**: a strict, statically proven TypeScript subset that compiles straight to
unboxed WebAssembly GC code. It also explains how to inspect what the compiler
produced and how to embed it from Rust.

For the Web APIs available to JavaScript-mode programs, see
[`web-platform.md`](web-platform.md); for engine-level measurements, see
[`benchmarks.md`](benchmarks.md).

## Two TypeScript modes

| | Native mode (default for `.ts`) | Checked JS mode (`--mode js`) |
| --- | --- | --- |
| Command | `offscript run app.ts` (or `--mode native`) | `offscript run --mode js app.ts` |
| Language | A strict subset, proven statically | All of TypeScript, checked by TypeScript 7 (`tsrs`) |
| Values | Unboxed `f64`, immutable GC `struct`s, fixed GC `array`s, scalar-replaced locals | ES2025+ values on the generic Wasm GC backend |
| Types | Determine the representation; never checked at run time | Become run-time-guarded hints (`--no-type-hints` disables them) |
| Programs | One file; `console.log` for output | Multi-file ES modules, `async`, HTTP `serve`, `--node-compat`, Web APIs |
| Outside the subset | Compile error | — |

Native mode **never silently falls back** to dynamic JavaScript. If the
compiler cannot prove a construct, it rejects the program with an error that
names the construct (for example `parameter requires an explicit type` or
`property mutation is forbidden`); `any`, type assertions and dynamic code are
not escape hatches. Use `--mode js` for anything outside the subset.

Use native mode for numeric kernels, simulations and data-structure-heavy code
where you want predictable, allocation-free hot loops. Use `--mode js` for
applications.

## How native lowering works

The pipeline is: TypeScript 7 checking (`src/frontend.rs`) → an owned typed IR
with value provenance (`src/ir.rs`, shapes in `src/shapes.rs`) → static bounds
proofs (`src/bounds.rs`) → scalar replacement (`src/scalar.rs`) → Wasm GC
emission (`src/lower.rs`) on a small native runtime (`src/native_runtime.rs`).

### Unboxed numbers

`number` is an IEEE-754 double. Parameters, locals, returns and arithmetic stay
in Wasm `f64` values, with no number boxes and no helper calls:

```ts
function multiplyAdd(value: number, scale: number, offset: number): number {
    return value * scale + offset;
}
```

lowers to (simplified):

```wat
(func $multiplyAdd (param $value f64) (param $scale f64) (param $offset f64) (result f64)
  local.get $value
  local.get $scale
  f64.mul
  local.get $offset
  f64.add)
```

`number` is never narrowed to an integer and never fused into a multiply-add.
`value | 0` is accepted as the JavaScript `ToInt32` idiom.

### Records as Wasm GC structs

Each object literal is an allocation site with its own provenance. Value flow
through calls, returns, annotations and collection elements connects sites into
**layout groups**, and each group gets one Wasm GC `struct` type:

```ts
type Point = { x: number; y: number; label: string };
const p: Point = { label: "origin", x: 0, y: 0 };
const q = p;                 // alias: the same struct reference
console.log(q.label + (q.x + q.y));
```

Allocating, a site emits `struct.new` with immutable `f64` fields for numbers,
references for strings, and references for nested native or generic child
records. Field reads are `struct.get`. Connected sites share a layout even when
literal field order differs, but initializers still run in source order. Shapes
must match exactly: TypeScript's structural width subtyping is not accepted
between connected sites.

### Escape analysis at runtime boundaries

Before emitting any code, the compiler finds records passed whole to the
runtime (in this subset, `console.log(record)`) and marks their whole layout
group **generic**: an ordinary JavaScript object from creation. There is no late
conversion or copying, so every alias keeps referring to the same object.
Escaping a parent also makes its nested records generic; escaping a child does
not affect an otherwise closed parent. `examples/records.ts` shows a native
parent holding a generic child.

### Scalar replacement

Records that never reach generic code, are not passed to or returned from
functions, and are not stored in collections are **eliminated** entirely. Their
fields become Wasm locals:

```ts
for (let i = 0; i < iterations; i++) {
    const record = { value: multiplyAdd(i, 2, 1) };
    total += multiplyAdd(record.value, 1, 0);
}
```

becomes the equivalent of:

```ts
for (let i = 0; i < iterations; i++) {
    const savedValue = multiplyAdd(i, 2, 1);
    total += multiplyAdd(savedValue, 1, 0);
}
```

Field values are saved when the literal is evaluated, so later updates of a
`let` cannot change them. Initializers of unused fields and discarded records
still execute, in their original order; effects stay where they were. The pass
removes record containers, not string allocations inside initializers.

### Fixed `Float64Array` buffers and bounds proofs

`new Float64Array(n)` with a constant length lowers to a fixed Wasm GC
`array` of `f64`; reads and writes are `array.get` / `array.set`. Every index
must be **statically proven** in bounds. `src/bounds.rs` tracks numeric ranges
through loops, affine index expressions (`i + 1`, `j * STRIDE + i`) and guards:

```ts
const SIZE = 130 * 130;

function addFields(x: Float64Array, s: Float64Array, dt: number): void {
    for (let i = 0; i < x.length; ++i) {
        x[i] += dt * s[i];       // proven: 0 <= i < x.length
    }
}

function inspect(s: Simulation, index: number): number {
    const at = index | 0;
    let value = 0;
    if (at >= 0 && at < SIZE) { value = s.dens[at]; }  // proven by the guard
    return value;
}
```

No run-time check replaces a failed proof: `values[n]` with an unknown `n`,
`values[8]` on an 8-element buffer, a negative or fractional index all fail
compilation. [`examples/navier-stokes.ts`](../examples/navier-stokes.ts), a port
of Octane's NavierStokes, runs its whole 128 × 128 fluid solver this way.

### Classes and recursive structs

Classes with typed fields, an explicit constructor and methods compile to
native structs, including recursive and nullable references:

```ts
class Box {
    value: number;
    next: Box | null;
    constructor(value: number, next: Box | null) {
        this.value = value;
        this.next = next;
    }
    sum(): number {
        const next = this.next;
        if (next === null) return this.value;
        return this.value + next.sum();
    }
}
console.log(new Box(2, new Box(3, null)).sum()); // 5
```

Class fields accept plain `=` assignment; object-literal records are
immutable.

## Supported subset

**Supported**

- Top-level `const` / `let` bindings and constant numeric globals.
- Function declarations with explicitly typed parameters and return types;
  direct calls to known functions and methods, including recursion.
- `number`, `string`, `null`, `T | null` (narrowed with `=== null` /
  `!== null`), object-literal record types and `type` aliases.
- Arithmetic `+ - * /`, `<<`, unary `-` and `+`, `value | 0`, `Math.sqrt`,
  string concatenation with numbers.
- Comparisons `< <= > >= === !== == !=`, `&&`, `||` in conditions, and the
  conditional operator.
- `if` / `else`, counted `for` loops (declaration, `<`/`<=`/`>`/`>=`
  condition, increment), and `for ... of` over proven dense collections.
- `++`, `--`, `+=`, `-=`, `*=`, `/=` on mutable locals and proven buffer
  elements.
- Immutable object literals, nested records and aliases.
- Arrays with an explicit element type, `push` on local collections, `length`;
  collection parameters must be `readonly`.
- `new Float64Array(constant length)`, `buffer.length` and statically
  bounded indexing.
- Classes with explicitly typed fields, an explicit constructor that
  initializes every field, and methods.
- `console.log(value)` with exactly one argument.

**Rejected (use `--mode js`)**

- Imports and multiple files.
- `any`, `unknown`, type assertions, `eval` and `Function`.
- Property mutation on object-literal records, getters and setters, computed or
  private members.
- Closures, arrow functions, and reading mutable outer variables from a
  function.
- `while` / `do` loops, `switch`, exceptions, `async` and generators.
- Buffer indexing without a static bounds proof; non-constant buffer lengths.
- Typed arrays other than `Float64Array`, and most built-ins (`Math.sqrt` is the
  supported `Math` function).
- Structural width subtyping between connected records.

## Inspecting IR, WAT and benchmarks (`offscript compare`)

`offscript compare` compiles one native source through every available path,
checks that their output agrees, and writes the intermediate artifacts:

```sh
offscript compare examples/loop.ts target/inspect
offscript compare examples/loop.ts target/inspect --bench workload 10000
```

| File | Contents |
| --- | --- |
| `baseline.js` | JavaScript emitted by TypeScript 7 |
| `program.ir.txt` | Typed IR, structural shapes and value provenance |
| `record-plan.txt` | Representation, layout group, retention and fields per literal site |
| `scalar.ir.txt` | IR after scalar replacement |
| `scalar-plan.txt` | Scalar-replaced / native / generic decision per literal site |
| `{baseline,hybrid,typed,scalar}.wat` / `.wasm` | Full modules (`baseline`: the generic JavaScript backend; `typed`: allocating native records; `scalar`: after scalar replacement) |
| `*-function-N.wat` | Per-function extracts for comparison |
| `hybrid-unavailable.txt` | Why the frozen hybrid compiler could not take this source, when it could not |
| `benchmark.txt` | Timing samples, fuel and allocation counts, with `--bench` |

The console summary reports Wasm bytes, Wasmtime fuel and call sites per
function for each variant. `--bench FUNCTION N` calls an exported
`(number) => number` function and reports compile and instantiate time
separately, the median of timed samples (`--warmup`, `--samples`, `--batch`),
fuel for one call, and the **number of executed GC and number-box
allocations**. `--quickjs` and `--deno` run the same emitted JavaScript in
those engines for reference.

One optimized run of `examples/loop.ts` (2026-10-23, `--bench workload 10000`):

| Variant | Median time | Fuel | Number boxes | All GC allocations |
| --- | ---: | ---: | ---: | ---: |
| Generic JavaScript backend | 47.265 ms | 45,709,813 | 200,006 | 1,470,046 |
| Native records (`typed`) | 3.371 ms | 360,011 | 0 | 10,000 |
| Scalar replaced (`scalar`) | 0.024 ms | 340,011 | **0** | **0** |

These are single-machine numbers for a small kernel; see
[`benchmarks.md`](benchmarks.md) for the engine-wide suite.

## Rust embedding API

```rust
use offscript::RunOptions;

let source = std::fs::read_to_string("examples/loop.ts")?;

// Compile only the scalar-replaced native variant.
let artifact = offscript::compile_native(&source)?;           // Artifact { wasm, wat, .. }
let linked = offscript::compile_native_linked(&source)?;      // unit for this build's cached runtime

// Compile and run, reusing cached native code for identical source.
let stdout = offscript::run_native_program(&source, false, RunOptions::default())?; // false: whole module
let stdout = offscript::run_native_program_auto(&source, RunOptions::default())?;   // pick whole or linked
```

| Function | Purpose |
| --- | --- |
| `compile_native(source) -> Result<Artifact>` | Self-contained scalar-replaced native module |
| `compile_native_linked(source) -> Result<Artifact>` | Small unit linked against this build's separately cached runtime |
| `run_native_program(source, linked, RunOptions) -> Result<String>` | Compile (or reuse) and run; returns stdout |
| `run_native_program_auto(source, RunOptions) -> Result<String>` | As above, choosing whole or runtime linking from the cache state |
| `compile(source) -> Result<Comparison>` / `compile_for_benchmark(source, function)` | Every variant plus IR and plans, as `offscript compare` writes them |
| `benchmark(&artifact, BenchmarkOptions)` | The `--bench` protocol |
| `compile_stateful(source, StatefulEntrypoints) -> Result<NativeProgram>` | Closed native state with `setup` / `step` / `inspect` entry points |
| `capture_state(&artifact, frames, values) -> Result<Vec<StateSnapshot>>` | Run `step` and record `inspect` values as exact `f64` bits |

The stateful API runs simulations such as `examples/navier-stokes.ts`. The host
can reset, step and inspect the state but cannot inject a foreign record or
buffer that would violate the compiler's proofs:

```rust
use offscript::{StatefulEntrypoints, capture_state, compile_stateful};

let program = compile_stateful(
    &std::fs::read_to_string("examples/navier-stokes.ts")?,
    StatefulEntrypoints { setup: "setup", step: "step", inspect: "inspect" },
)?;
// Exact bits of inspect(state, 0..8) after frames 0, 1 and 2.
let snapshots = capture_state(&program.scalar, &[0, 1, 2], 8)?;
```

`NativeProgram` carries both the allocating (`typed`) and scalar-replaced
(`scalar`) artifacts, the emitted JavaScript, and the IR and record plans.
