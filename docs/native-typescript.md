# Native TypeScript Subset (Experimental)

> **Status: Experimental.** Accepts a small, single-file numeric and record
> subset of TypeScript and rejects unsupported constructs at compile time.
> `.ts` and `.mts` files compile as full TypeScript 7 by default
> (`offscript run app.ts`); this subset is opt-in with `--mode native`.

Offscript's **native mode** (`offscript run --mode native kernel.ts`) compiles
a strict, statically proven TypeScript subset directly to unboxed WebAssembly
GC. See also [`web-platform.md`](web-platform.md) (Web APIs of the default
mode) and [`benchmarks.md`](benchmarks.md).

## Native mode vs. default TypeScript

| | Native mode (`--mode native`, opt-in) | Default TypeScript (`--mode js`) |
| --- | --- | --- |
| Command | `offscript run --mode native kernel.ts` | `offscript run app.ts` |
| Scope | Strict statically proven subset; single file; `console.log` | Full TypeScript via TS7 (`tsrs`); ES modules, `async`, `serve`, Web APIs, `--node`, `node_modules` |
| Representation | Unboxed `f64`, immutable GC `struct`s, fixed GC `array`s, scalar-replaced locals | Generic ES2025+ Wasm GC values; types become guarded hints (`--no-type-hints` disables) |
| Unsupported code | Hard compile error (never silently falls back) | — |

Use native mode for numeric kernels, simulations, and allocation-free hot loops;
use the default mode for applications. `any`, type assertions, and dynamic constructs
are rejected rather than treated as escape hatches.

## Lowering pipeline

`src/frontend.rs` (TS7 check) → `src/ir.rs` & `src/shapes.rs` (typed IR +
provenance) → `src/bounds.rs` (static bounds proofs) → `src/scalar.rs` (scalar
replacement) → `src/lower.rs` & `src/native_runtime.rs` (Wasm GC).

- **Unboxed `f64` numbers:** parameters, locals, returns, and arithmetic stay in
  Wasm `f64` without boxing or integer narrowing (`value | 0` lowers as JS
  `ToInt32`):

  ```ts
  function multiplyAdd(value: number, scale: number, offset: number): number {
      return value * scale + offset;
  }
  ```

  ```wat
  (func $multiplyAdd (param $value f64) (param $scale f64) (param $offset f64) (result f64)
    local.get $value  local.get $scale  f64.mul  local.get $offset  f64.add)
  ```

- **Records as Wasm GC `struct`s:** connected object-literal sites share a
  **layout group** (one GC `struct` type with immutable fields; `struct.new` /
  `struct.get`). Field order may differ across literals while initializers still
  run in source order, but shapes must match exactly (no width subtyping).
- **Escape analysis:** records passed whole to the runtime (e.g.
  `console.log(record)`) mark their layout group **generic** (JS objects from
  creation, preserving alias identity). Escaping a parent marks nested children
  generic; escaping a child leaves a closed parent native (`examples/records.ts`).
- **Scalar replacement:** non-escaping local records (never passed/returned or
  stored in collections) are eliminated into Wasm locals. Field values are
  captured at literal evaluation and side effects remain in source order.
- **Fixed `Float64Array` & bounds proofs:** `new Float64Array(CONST)` lowers to
  a fixed Wasm GC `f64` array (`array.get`/`array.set`). Every index must be
  **statically proven** in bounds via loops, affine expressions (`j * STRIDE + i`),
  or guards (`if (at >= 0 && at < SIZE)`). Unproven indices fail compilation
  with no runtime check fallback (see [`examples/navier-stokes.ts`](../examples/navier-stokes.ts)).
- **Classes & recursive structs:** classes with explicitly typed fields, a full
  constructor, and methods compile to native structs (including recursive
  `T | null` references). Class fields support plain `=` mutation; object
  literals are immutable.

## Supported vs. rejected

| Supported | Rejected (use the default mode) |
| --- | --- |
| Top-level `const`/`let`, constant numeric globals | Imports, multiple files |
| Typed function declarations, direct calls, recursion | `any`, `unknown`, type assertions, `eval`/`Function` |
| `number`, `string`, `null`, `T \| null` (`===`/`!== null` narrowing), record types, `type` aliases | Closures, arrow functions, reading mutable outer vars from functions |
| `+ - * / <<`, unary `+/-`, `x \| 0`, `Math.sqrt`, string+number concat, comparisons, `&&`/`\|\|`, ternary | Property mutation on object literals, getters/setters, computed or private members |
| `if`/`else`, counted `for` loops, `for...of` over dense arrays, `++`/`--`/`+=`/`-=`/`*=`/`/=` | `while`/`do`, `switch`, exceptions, `async`, generators |
| Immutable object literals, nested records, aliases | Structural width subtyping between connected records |
| Typed arrays (`push` on locals, `length`, `readonly` params) | Non-constant `Float64Array` lengths or unproven indices |
| `new Float64Array(CONST)` with statically bounded indexing | Other typed arrays and built-ins beyond `Math.sqrt` |
| Classes (typed fields, full constructor, methods), `console.log(x)` (1 arg) | Multi-arg `console.log`, Web/Node APIs |

## Inspecting compiler passes (internal)

Compiler developers can compare the native lowering stages with the internal
`offscript compare FILE.ts OUT_DIR [--bench FUNCTION N]` command. It compiles
one file four ways — the TypeScript 7 output through the generic JavaScript
backend (`baseline`), a legacy `f64` + generic-object pass (`hybrid`),
allocating native structs and arrays (`typed`), and scalar-replaced locals
(`scalar`) — checks that all four print the same output, and writes the IR,
plans and `.wat` of each stage. It is a development aid, not part of the
supported CLI surface.

Stage breakdown for `examples/loop.ts` (2026-10-23, `--bench workload 10000`):

| Stage | Median | Fuel | Number boxes | GC allocations |
| --- | ---: | ---: | ---: | ---: |
| Generic JS backend (`baseline`) | 47.265 ms | 45,709,813 | 200,006 | 1,470,046 |
| Native records (`typed`) | 3.371 ms | 360,011 | 0 | 10,000 |
| Scalar replaced (`scalar`) | 0.024 ms | 340,011 | **0** | **0** |

## Rust embedding API

```rust
use offscript::{RunOptions, StatefulEntrypoints, capture_state, compile_stateful};

let src = std::fs::read_to_string("examples/loop.ts")?;
let artifact = offscript::compile_native(&src)?; // or compile_native_linked(&src)
let out = offscript::run_native_program_auto(&src, RunOptions::default())?;

// Stateful simulations (closed native state; host resets/steps/inspects exact f64 bits):
let sim = compile_stateful(
    &std::fs::read_to_string("examples/navier-stokes.ts")?,
    StatefulEntrypoints { setup: "setup", step: "step", inspect: "inspect" },
)?;
let snapshots = capture_state(&sim.scalar, &[0, 1, 2], 8)?;
```

| Function | Purpose |
| --- | --- |
| `compile_native(src)` / `compile_native_linked(src)` | Self-contained or runtime-linked scalar-replaced `Artifact { wasm, wat, .. }` |
| `run_native_program(src, linked, opts)` / `run_native_program_auto(src, opts)` | Compile (or reuse cache) and run; returns stdout |
| `compile(src)` / `compile_for_benchmark(src, fn_name)` | All variants (`Comparison`) + IR and plans (as the internal `offscript compare` prints) |
| `benchmark(&artifact, BenchmarkOptions)` | Runs the `--bench` protocol |
| `compile_stateful(src, StatefulEntrypoints)` / `capture_state(&artifact, frames, values)` | Closed native simulation (`NativeProgram` with `typed` & `scalar` artifacts) |
