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

Try a [typed array example](https://offscript.run/docs/native-typescript/)
or run the sample in the repository.

```sh
offscript run --mode native bench/native-typescript/loop.ts
```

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

## Rust embedding API

```rust
use offscript::{RunOptions, StatefulEntrypoints, capture_state, compile_stateful};

let src = std::fs::read_to_string("bench/native-typescript/loop.ts")?;
let artifact = offscript::compile_native(&src)?; // or compile_native_linked(&src)
let out = offscript::run_native_program_auto(&src, RunOptions::default())?;

// Stateful simulations (closed native state; host resets/steps/inspects exact f64 bits):
let sim = compile_stateful(
    &std::fs::read_to_string("bench/native-typescript/navier-stokes.ts")?,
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
