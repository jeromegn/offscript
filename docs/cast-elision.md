# Type checks the compiler already knows the answer to

Lane: cast-elision. Status: implemented, measured against trunk `864012ef`.
Code: `vendor/wasmtime-internal-cranelift/src/translate/cast_facts.rs` and its
callers in `code_translator.rs`, `func_environ/gc.rs` and `bounds_checks.rs`
(recorded in that crate's `ferroscript.patch` and provenance), and
`narrow_casts` in `src/late_cleanup.rs`. Regression: `tests/js/cast-facts.js`.

## What a check cost

Every `ref.cast` and concrete `ref.test` compiled to a full subtype check.
For an `anyref` operand against one of the runtime's struct types (all of
them final), Wasmtime emitted, per site, about 22 x86-64 instructions with
six loads and four branches:

```
test r,r; je            null?
test r,1; jne           i31?
mov [vmctx+8]; mov [+0x20]          GC heap base
mov 0xb0000000; and [heap+r]; cmp; jne   VMGcKind is a struct?
mov [heap+r+4]                      the object's type index
mov [vmctx+0x28]; cmp [+idx]; sete; movzx   equal to the expected index?
test; je                            the `if` on the result
```

and a `ref.cast` the same plus a trap. Three things made most of these
checks unnecessary:

- **Nullable to its own type.** The `wasm!` DSL lowers `x as T` from a
  `Nullable<T>` to `ref.cast (ref $T)`, and lowering reads nullable locals
  (`$constructor-1`, argument arrays, `$global_scope`) the same way. The
  check only needs the null test.
- **Re-casts after a test.** The DSL's idiom is
  `if ref_test!(x, T) { ... x as T ... }`, which tests `x` and then checks it
  again at every use (`strict_equal` checks both operands twice on its
  Number path).
- **Accesses of non-null references.** `struct.get`, `struct.set`,
  `array.get`, `array.set` and `array.len` null-check their reference even
  when its type is non-nullable (an upstream TODO in `translate_struct_get`).

A GC array element access took about 17 instructions: the index check, then
the array's byte size computed with a 64-bit multiplication whose high half
traps, two overflow-checked additions and the object's end, to check that
the object lies in the GC heap, then the load.

### Census

`ref.cast`, `ref.test` and `br_on_cast` sites by the operand's validated type
(from wasmparser's validator) against the target. "Pattern-redundant" counts
casts of a local that an enclosing `ref.test`/`if` or an earlier cast of the
same local in the same frame already proved (a syntactic lower bound of what
the Cranelift facts below find).

| Category | `print(1)` whole module, before | after | Unit runtime, before | after |
| --- | ---: | ---: | ---: | ---: |
| cast, nullable to own type | 2,924 | 29 | 5,272 | 39 |
| cast, no-op (operand already a subtype) | 17 | 15 | 21 | 19 |
| cast, abstract (`anyref`) to concrete | 1,544 | 1,544 | 1,735 | 1,735 |
| of which pattern-redundant | 737 | 737 | 760 | 760 |
| cast to an abstract type (`i31ref`, ...) | 46 | 46 | 60 | 60 |
| test, abstract to concrete | 1,452 | 1,452 | 1,513 | 1,513 |
| test against `null`, `i31ref` and other abstract types | 1,021 | 1,021 | 1,227 | 1,227 |
| test, nullable to own type | 4 | 4 | 4 | 4 |
| `br_on_cast_fail` | 3 | 3 | 3 | 3 |
| `ref.as_non_null` | 4 | 2,582 | 27 | 5,260 |

Every cast and test target is a final type, so no check ever reached
Wasmtime's `is_subtype` libcall.

What Cranelift does with the unit runtime's sites after this change, counted
per function translation (4,706 for the runtime's functions: Wasmtime's
inliner translates some callees again, so these exceed the site counts
above; the Wasm already has the narrowed casts):

| Site | Answered statically | Answered by an earlier test or cast | Checked |
| --- | ---: | ---: | ---: |
| `ref.cast` | 34 (+45 null tests) | 1,231 | 1,490 |
| `ref.test` | 4 null tests | 1 | 4,136 (most against `null`) |
| `ref.as_non_null` | | 3,993 | 4,774 |
| struct/array null checks | 25,808 | 50 | 90 |
| `VMGcKind` header checks | 3,711 skipped | | 0 |

A typical program unit (app-objects) has 30 casts (19 answered by facts),
54 tests, 364 struct/array accesses (all statically non-null) and 37
`ref.as_non_null` (16 answered).

## Changes

1. **Narrowing at the source** (`late_cleanup::narrow_casts`). The last
   cleanup before encoding looks at the instruction before each `ref.cast`:
   a `local.get`/`local.tee` (the function's declared type), `global.get`,
   `struct.get` or `array.get` (the field's or element's declared type) or
   another cast. A cast to the operand's own non-null type becomes
   `ref.as_non_null` (one byte instead of three or four); a cast to the
   operand's own nullable type, or of a non-null operand to its own type, is
   dropped. It runs after every pass that models the stack, so no pass sees
   the new instruction; tarnik-ast gains `WatInstruction::RefAsNonNull` for
   printing, encoding (`src/encode.rs`) and its own stack model. The text
   and tree encodings still agree (`FERROSCRIPT_CHECK_ENCODE=1`).

2. **Static types in Cranelift.** Before validating a cast, test or
   `br_on_cast`, the translator records the validator's type of its operand
   in canonical form; the target is canonicalized the same way, and
   wasmparser's own `is_subtype` decides. When the operand is a subtype of
   the target, a cast emits nothing and a test is the constant 1; when only
   its non-null version is, they become a null test. This also covers code
   whose casts the source narrowing cannot see (calls' results, units,
   modules from other producers).

3. **Facts from earlier tests** (`cast_facts.rs`). Keyed by SSA value, so a
   local's value read again with `local.get` matches, and any reassignment
   or a read at a join (a loop header, a block's end) is a new value with no
   facts. A fact holds where the point that established it dominates, which
   structured control flow makes a matter of scopes:
   - after a cast, `ref.as_non_null` or a struct/array access that did not
     trap, and after a `br_on_cast_fail`'s fall-through: the rest of the
     current frame;
   - in the consequent of an `if` on a `ref.test` of the value, in the
     alternative of one on its `i32.eqz`, and after a `br_if` on the
     `i32.eqz`;
   - after an `if` when only one of its arms reaches the `end` and no branch
     targets its label (the DSL's `if !ref_test!(x, T) { return ...; }`
     guards).
   Facts are pushed on a stack cut back to its length at a frame's entry
   when the frame ends or an `if` turns to its `else`. A `try_table`'s catch
   clauses branch to enclosing labels, whose code follows the frames whose
   facts were dropped. Each fact scope records its frame's kind, and every
   `if`, `else` and `end` checks the scopes against the control stack (count
   and innermost kind): a frame pushed or popped elsewhere, say after a
   Wasmtime upgrade, fails the function's compilation with an error instead
   of leaving facts in force.

4. **No header kind check for final types.** An `anyref` may be a host
   `externref`, whose header holds the reserved type index, so Wasmtime
   checked the object's kind before comparing type indices. For a final
   expected type the comparison is an equality with a registered index,
   which the reserved one never equals, so the kind check is skipped.

5. **Null checks of struct and array accesses** are skipped when the
   reference's validated type is non-nullable or a fact says it is non-null;
   an access that did not trap is a fact for later ones.

6. **GC array elements** (`array_elem_addr`). When the GC heap's
   reservation and guard region cover the 32-bit index space (the condition
   under which its field accesses need no bounds check), the element's start
   `array_ref + base_size + index * elem_size` is computed in 64 bits, where
   it cannot overflow, and must be below 4 GiB; the element then ends in
   bounds or in the guard. One comparison replaces the size computation's
   three overflow checks. The Wasm-visible `index < length` check is
   unchanged, and a corrupt length still traps with `TRAP_GC_HEAP_CORRUPT`
   before any access outside the GC heap. In `fs_interner_index_insert`'s
   probe loop, the element read went from 17 instructions to 8, and the
   function became a leaf without a stack frame for spills.

   Against Spectre v1, the address never uses the 64-bit sum: if both the
   index check and this check were mispredicted, an access at the GC heap
   base plus that sum could reach up to 68 GiB beyond it. It is the base
   plus the sum's low 32 bits (equal to the sum whenever the check passes;
   one 32-bit `lea` on x86-64), or, for a constant index whose offset plus
   the element fits in the guard region beyond 4 GiB
   (`bounds_checks::index_space_slack`, 32 MiB here), the base plus the
   reference plus that offset, which the load folds in as it does for struct
   fields. Every speculative address then stays inside the reservation and
   guard, as the general path's 32-bit arithmetic keeps it.

The facts cost a hash lookup per cast, test, `if`, `br_if` and `i32.eqz` and
an entry per established fact, freed with the function. Ferroscript's own
compile gains the narrowing walk (+0.1% instructions below); Wasmtime
compiles less code.

## Results

Release builds (`cargo build --release`), trunk `864012ef` against this
branch, user-space instructions. Loaded host (load 30 to 80 on 32 CPUs).

### Zoo (`scripts/perf-gate.py --cpus 20,21 --repetitions 1`)

| Workload | Instructions | Score | Output bytes | Compile instructions |
| --- | ---: | ---: | ---: | ---: |
| richards | -39.0% | +45.8% | -0.5% | +0.1% |
| deltablue | -35.6% | +37.1% | -0.5% | +0.1% |
| raytrace | -31.4% | +60.9% | -0.5% | +0.1% |
| crypto | -31.0% | +39.5% | -0.4% | +0.1% |
| splay | -29.0% | +11.1% | -0.6% | +0.1% |
| navier-stokes | -27.5% | +25.5% | -0.5% | +0.1% |
| minimal program | | | -0.6% (939,070 to 933,205) | +0.1% |

(The final branch, with the Spectre clamp of change 6. Before the clamp:
richards -38.6%, deltablue -35.3%, raytrace -31.4%, crypto -29.8%, splay
-29.4%, navier-stokes -27.6%.)

### Benchmark-lane workloads

`scripts/bench.py run --quick`, both CLIs as engines in one run (`ferro`
and `ferro-t262`), interleaved, five repetitions; per iteration; digests
equal.

| Workload | Instructions | Cycles | Unit native code |
| --- | ---: | ---: | ---: |
| app-objects | 2.597 G to 1.743 G (-32.9%) | -23.3% | -8.5% |
| app-classes | 1.023 G to 0.724 G (-29.2%) | -25.6% | -7.8% |
| app-functional | 1.551 G to 1.152 G (-25.7%) | -28.5% | -7.9% |
| app-json | 6.574 G to 4.873 G (-25.9%) | -16.8% | -5.0% |
| app-text | 3.494 G to 2.816 G (-19.4%) | -16.8% | -6.0% |
| micro-props | 140.3 M to 99.8 M (-28.9%) | -38.4% | -5.6% |
| micro-strings | 405.6 M to 308.5 M (-23.9%) | -25.6% | -7.0% |
| micro-calls | 101.2 M to 78.2 M (-22.7%) | -18.0% | -4.6% |
| micro-arrays | 88.4 M to 69.0 M (-22.0%) | -10.1% | -11.9% |
| tooling-typescript-transpile (three repetitions) | 5.199 G to 3.662 G (-29.6%) | -26.1% | -5.7% |

These are before the Spectre clamp, which adds 0.1-0.8% instructions to
them (app-objects 1.750 G, app-classes 0.728 G, micro-arrays 69.5 M,
micro-props 99.9 M, micro-strings 310.7 M; interleaved with the unclamped
build) and leaves their units' native code unchanged.

The separately compiled runtime: Wasm 1,453,177 to 1,442,632 bytes (-0.7%),
native code 11,918,272 to 11,488,088 bytes (-3.6%; 11,520,856 before the
clamp, whose constant offsets now fold). The TypeScript unit
(9 MB of source): Wasm 15,342,820 to 15,212,014 bytes (-0.9%), native code
102.4 to 96.5 MB; Wasmtime's compile of it on one CPU took 81.8 s with a
3,358 MiB phase peak before and 44.2 s with 1,503 MiB after (one compile
each on a loaded host: less CLIF per cast, and the inliner retains every
function's CLIF). Ferroscript's own compile of it: 93.92 G to 93.83 G
instructions. Its run's peak RSS fell from 139 to 121 MiB.

### Which part did what

Parts added one at a time, instructions per iteration against trunk, all
test262-profile builds (their Cranelift output is the release build's, and
they share the host code); the Cranelift parts were switched with a
temporary environment variable that is not in this branch:

| Parts | app-objects | richards | deltablue | micro-props | micro-arrays |
| --- | ---: | ---: | ---: | ---: | ---: |
| trunk | 2,606 M | 111.1 M | 196.3 M | 140.4 M | 89.3 M |
| source narrowing | -5.7% | -4.7% | -4.8% | -3.8% | -1.3% |
| + facts | -10.2% | -15.2% | -13.7% | -12.2% | -9.7% |
| + no kind check | -14.0% | -19.6% | -19.9% | -19.0% | -15.8% |
| + no null checks on accesses | -18.5% | -24.3% | -24.0% | -22.9% | -17.6% |
| + array elements (this branch) | -32.8% | -31.7% | -29.3% | -28.8% | -21.8% |
| every remaining cast unchecked (unsound, measurement only) | -34.2% | -33.6% | -32.0% | -33.0% | -24.2% |

The static-type shortcut adds nothing on top of the source narrowing, which
already turned those casts into null tests; without the narrowing, the
Cranelift parts but the array change (release builds, interleaved with
trunk) measured -18.6% on app-objects, -24.3% on richards and -22.9% on
micro-props, the same as with it: both remove the same checks, and the
narrowing also saves the bytes. The last row skips every `ref.cast` check
this branch still performs: they are worth 1.4-4.2% of these workloads'
instructions.

## Correctness

`tests/js/cast-facts.js` runs values of every type through the same
comparisons, property reads, guards and `try` blocks, checks that casts of
the wrong receiver still throw, and reads arrays and strings at both ends
(its expected counts are Node's). On the final branch:

- the full Test262 selection (91,698 variants) in the shipping
  configuration: 91,595 pass, and every variant's status equals the trunk
  statuses (`trunk-status.json`) exactly; before the review follow-ups, the
  same held except one variant that fails either way (a crash on trunk, a
  timeout on the loaded host). The stratified sample (559 variants) passes
  in both configurations, as did, before the follow-ups, 27,242 files
  (53,209 variants) of built-ins and language directories in both;
- the merge gate's tests: `--lib`, `js_regressions` in both configurations
  (428 cases) and the native integration tests;
- `js_regressions` in both configurations with Wasmtime's inliner on
  (the harness compiles without it, as does the Test262 executor, while the
  CLI's whole modules and runtime inline): 428 cases pass.

### Stress tests

`src/wasm_cast_checks.rs` (library tests) runs hand-written Wasm with
Wasmtime's inliner on and off and at the quick tier's optimization level:
values of seven kinds (final and non-final structs, i31, null) through
`ref.test`/`if` chains, guards that return, branch out of an `if` or
`br_if`, arms that reassign the tested local, inner loops, `br_on_cast`
and `br_on_cast_fail` chains, nullable locals and `try_table` handlers,
with copying collections forced through a host call and by allocation
between each test and the cast that relies on it (701 per run), and GC
array reads at both ends for element sizes 1 to 8. Every result is
compared with a Rust model, and every cast, null check and index check
that must fail is checked for its trap. Four deliberately unsound variants
of the facts, built separately, each fail it in every configuration (facts
not dropped at a frame's end, the after-`if` rule ignoring branches to the
`if`'s label, `i32.eqz` not negating a test, accesses skipping null checks
of nullable references), the first three with wrong values rather than a
missing trap. `tests/js/cast-facts-stress.js` does the same from
JavaScript through the runtime (expected values from Node).

`tests/wasm-cast-review/*.wat` are the 34 modules of an independent review
of this change (facts across `if`/`else`, `br_if`, `br_table`, `br_on_*`,
`try_table` catches, loops with parameters, `select`, stored test results,
nested promotion, internalized externrefs against the skipped kind check,
moving GC, inlining, array indices at the edges). Each file's first line is
the outcome trunk's Wasmtime gives it, and the same library tests run them
under the three configurations.

## Remaining costs

- About 1,490 casts and 1,500 concrete tests of an `anyref` remain in the
  runtime, each a null test, an i31 test, two loads of the GC heap base (in
  branches that do not dominate each other, so they are not shared), the
  header's type index and the expected index, and a comparison. A test's
  result is materialized as 0 or 1 and branched on again by its `if`;
  translating `ref.test` followed by `if`/`br_if` as one branch should save
  about four instructions per test (not measured; the translator reads one
  operator at a time).
- Facts are only positive: after `ref.test` fails nothing is recorded, and
  a test against `null` does not make the value non-null in its
  alternative.
- Array accesses keep the Wasm-visible bounds check and a length load per
  access; loops over one array reload the length.
