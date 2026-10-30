# Short-circuit logical operators in the Wasm generator

The `wasm!` DSL lowered `a && b` and `a || b` to `i32.and` and `i32.or` of
both operands, so the right operand always ran. Lanes hit this as traps
(`i < n && items[i] == x` indexing past the end, an `f64 as i64` beyond 2^63,
casts after a failed `ref_test!`), as wasted calls and type tests, and `&&`
of two nonzero values could be 0 (`2 & 4`). The generator now evaluates the
right operand only when the left one does not decide the result, as in Rust.
Operands are i32 conditions (zero is false) and the result is 0 or 1.

## Lowering

Tarnik's `if` instruction has no result type, so a logical value passes
through one i32 scratch local per function, `$logical-result`:

```text
a && b:  a  local.tee $r          if  b  local.set $r  end  local.get $r
a || b:  a  local.tee $r  i32.eqz if  b  local.set $r  end  local.get $r
```

Each use reads the local right after its `end`; a nested operator writes it
only inside the outer operator's `if`, which overwrites it afterwards.

- A right operand of at most 8 instructions that cannot trap, call, write or
  branch (locals, globals, constants, arithmetic other than integer division,
  comparisons, conversions other than float-to-int truncation, `ref.eq`, and
  `ref.test` against `null`, `i31ref` or `anyref`) is evaluated
  unconditionally and combined with `i32.and`/`i32.or`, as before. Range tests
  such as `c >= 48 && c <= 57` and `ref_test!(x, null)` stay branch-free.
- `ref.test` of a concrete type is not evaluated eagerly. Wasmtime lowers it to
  null and i31 branches and a header load, and making it eager measured worse
  (below).
- An operand that is not provably 0 or 1 (a call, a flag local, `x & 4`) is
  compared with zero where the result or `i32.and` needs it.
- An `if` without `else`, or a `while`, whose condition is a chain of `&&`
  branches once per operand: `if a && b { .. }` becomes `if a { if b { .. } }`
  and `while a && b` exits at the first zero operand. An eager operand joins
  the preceding operand's branch with `i32.and`. These conditions need no
  scratch local.

The numeric-locals pass checks that `sub`, `mul` and `div` reach their BigInt
results only when both operands are BigInts. Its check now follows the guard
through the nested-`if` and value forms of
`ref_test!(arg1, BigInt) && ref_test!(arg2, BigInt)`.

## Audit

`vendor/jawsm/src/wasm.rs` is the only `wasm!` user in the runtime; the
expansion contains 1,018 `&&`/`||` sites. No right operand assigns a variable
or writes memory. The calls on right operands are predicates and lookups, so
no code relied on them running when the left operand decided the result;
there they were wasted work. The non-0/1 operands I inspected are flag locals
and predicate calls that already hold 0 or 1. With the old lowering, these
sites would trap when the guard was false:

- array indexing guarded by a length or bound (`ToBigInt`, `StringToNumber`,
  `Global_parseInt`/`parseFloat`, `fs_uint8array_index_key`,
  `fs_string_exotic_property`, BigInt limb tests, `string_trim`,
  `JAWSM_CreateCall3`, `Promise_constructor`, `Proxy_revoker`);
- casts guarded by `ref_test!` (`fs_arguments_sync_mapped_index`,
  `fs_arguments_unmap_index`, `Object_assign`, `fs_copy_data_properties`,
  `fs_setter_ignores_iterator_prototype_properties`).

Each was unreachable in practice: an earlier length check or early return,
a defensive bounds check in a callee, or callers that never pass the failing
case. I found no JavaScript program whose result changes.

The hand-written workarounds remain correct and were left in place, with the
comments that still describe the old behavior: `Global_parseInt`,
`StringToNumber`, the replacement-template loops of `fs_regex_substitute` and
`fs_regex_get_substitution`, the `!(a == b)` test in `fs_global_own_property`,
and the early returns in `is_object` and `is_primitive`.

## Tests

`vendor/tarnik/tests/logical_operators.rs` runs generated modules in
Wasmtime 50: trapping right operands (index, `i32.div_s`, `f64` to `i64`) are
not evaluated, operands run left to right only when needed (including nested
and mixed operators), results are 0 or 1 for any nonzero operands, cheap pure
right operands stay branch-free while concrete `ref.test` and casts branch,
and `if`/`while` conjunctions use no scratch local. Against the old lowering,
all five tests fail. Tarnik is not a workspace member; run its tests with
`cd vendor/tarnik && ../../scripts/cargo.sh test --offline --target-dir
../../target/tarnik-standalone` and delete the `Cargo.lock` it creates. `tests/js/runtime-logical-guards.js` covers runtime paths
whose guards changed: mixed BigInt arithmetic and bitwise errors, string
bounds, numeric parsing, integer predicates, canonical numeric keys, mapped
arguments and a Proxy that hides a descriptor. Its output matches the
previous CLI.

## Measurements

Measured on 2026-10-30 against the trunk CLI at `1023893`, with
`scripts/perf-gate.py --cpus 12,13` while other lanes loaded the host
(load average 15–30). Instruction counts are user-space instructions for the
fixed-iteration drivers minus setup; the ranges are two runs of the shipped
CLI and one of an identical-output build.

| Workload | Instructions | Wasm bytes | Compile instructions |
| --- | ---: | ---: | ---: |
| minimal | | +0.9% | +0.7% |
| raytrace | -0.1% to +0.2% | +0.7% | +0.6% |
| richards | -0.6% to -0.9% | +0.8% | +0.6% |
| navier-stokes | -4.5% to -4.6% | +0.8% | +0.6% |
| deltablue | -1.2% to -1.3% | +0.8% | +0.6% |
| splay | -0.6% to -1.0% | +0.9% | +0.7% |
| crypto | -4.0% to -4.4% | +0.7% | +0.6% |

The minimal program grew by 13,343 bytes: 2,950 bytes of code, 1,824 bytes of
local names for the scratch local (114 functions) and 8,569 bytes of label
names. The exception adapter names every `if` (`$fs_control_N`), and the
remaining 215 value-form operators each add one. Label names already take
142 KB of the 1.42 MB minimal module.

Alternatives measured in the same way (instructions):

| Variant | raytrace | richards | navier-stokes | deltablue | splay | crypto | minimal bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| value form only | +0.8% | -0.2% | -2.1% | -0.3% | -0.6% | -3.0% | +1.2% |
| value form, eager concrete `ref.test` | +1.2% | +0.3% | -2.0% | +0.1% | +0.2% | -0.8% | +0.8% |
| shipped: value form and conjunctions | -0.1% to +0.2% | -0.6% to -0.9% | -4.5% to -4.6% | -1.2% to -1.3% | -0.6% to -1.0% | -4.0% to -4.4% | +0.9% |

Wall-clock scores varied by up to 70% between runs of the same binaries on
the loaded host and are not evidence either way; one gate run each reported
deltablue and splay below the 15% score budget, and the other runs did not.
In 32 alternating splay runs on one CPU (16 per CLI), both CLIs were bimodal
(about 1,500 or 2,500, 7 fast runs each), with medians of 1,688 (trunk) and
1,863 (this branch) and best scores of 2,917 and 2,744.

The stratified Test262 sample (559 variants, shipping configuration) matched
every recorded trunk status (502 pass). The merge-gate test binaries passed
with `FERROSCRIPT_JS_VARIANTS=default,unoptimized`.
