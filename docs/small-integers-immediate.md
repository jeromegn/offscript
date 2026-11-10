# Small integers as immediate Numbers, in the engine

Status (2026-11-09): on by default. Time is neutral on average (−6% to +5%
by workload); bytes allocated fall by up to 69%. The user chose to land it
for the allocation it removes. This replaces the plan in the `agent/claude-smi-phase0` branch's
docs/small-integers.md, which converted about 770 runtime and compiler sites
by hand.

## Design

Heap references are 8-byte aligned and `i31` references have bit 0 set, so a
reference whose low two bits are `10` is free. The vendored Wasmtime treats
such a reference as a value of the Number type (the final struct with one
immutable `f64` field) that is not in the heap: the integer in its upper 30
bits, -2^29 to 2^29 - 1.

| Operation on the Number type | Compiled as |
| --- | --- |
| `struct.new` | exact integer in range (and not -0): shift and tag; else allocate. A value just converted from an `i32` skips the exactness test |
| `struct.get` | bit 1 set: shift and convert; else load |
| `ref.test`, `ref.cast`, `br_on_cast` | `(ref & 3) == 2` first, then the heap test |
| tests against `struct`, `eq`, `any` | an immediate is all three; it is not an `i31` |

Because creation is canonical, equal small integers are the same reference,
and no runtime or compiler source changes for correctness: every existing
`i31` value keeps its meaning. The collector and host skip references with
either low bit set (`VMGcRef::NOT_IN_HEAP_BITS`).

`fs_is_small_integer` and `fs_small_integer_value` are ordinary runtime
functions whose calls the engine compiles to a mask and compare, and a
shift. `strict_equal`, the four relational helpers, `add` and `sub` use them
for an integer path.

Two things had to change outside the engine:
- `fs_inherited_miss`, a Number compared by identity to mean "lookup
  missed", held 0.0, which became equal to every zero (`[5, 0].pop()`
  returned 5). It now holds 0.5.
- The collector stopped the nursery when more than 60% of it survived. Short
  lived Number boxes had diluted that rate; without them tooling-acorn lost
  its nursery (59 minor collections became 7, resident 48 MB became 88 MB).
  The limit is 75% with small integers.

A first encoding (an `i31` with a negative payload) failed 1,431 corpus
cases: the interpreter's handler slots, recipe integers and scope metadata
already use the full `i31` range.

## Measurements

Release builds, native units, instructions per fixed work, main 16c9bef1
against the branch:

| Workload | Change | Workload | Change |
| --- | ---: | --- | ---: |
| app-objects | −4.4% | zoo-splay | −0.7% |
| zoo-crypto | −2.6% | app-text | −0.6% |
| octane-earley-boyer | −2.5% | app-classes | −0.4% |
| tooling-acorn | −1.1% | zoo-deltablue | −0.2% |
| app-number | −0.8% | app-mapset, app-templating | −0.1% |
| zoo-richards | −0.8% | micro-int-math | +0.7% |
| app-vdom | +0.8% | app-json | +0.9% |
| zoo-raytrace | +2.9% | app-functional | +3.8% |
| zoo-navier-stokes | +4.4% | | |

Bytes allocated over the run: app-number 855 MB → 487 MB, zoo-crypto 59 MB →
18 MB, app-objects 536 MB → 387 MB, tooling-acorn 267 MB → 208 MB,
app-functional 892 MB → 769 MB, app-json 1,986 MB → 1,966 MB. GC heap at
exit: app-objects 8.3 MB → 6.9 MB, app-functional 11.8 MB → 8.5 MB,
tooling-acorn 48.2 MB → 45.9 MB, others unchanged.

Checks: `js_regressions` 665 passed, `--lib` 477 passed, the tier 0 corpus at
thresholds inf and 2 and the independent-unit corpus at inf, 1,330 cases
each, no failures.

## Why it is not faster yet

- Allocating a Number was already cheap (an inline bump of about 25
  instructions), so removing it saves little time by itself.
- Code that works in doubles pays for the second form: a branch on every
  read and an exactness test on every creation (navier-stokes, raytrace).
- The compiler's generated numeric code (`fs_pair_*`, `fs_unboxed_*`,
  numeric locals) still converts every operand to `f64` and back, so integer
  code does not yet use the integer.
- app-functional's heap settles 28% smaller, which shrinks its nursery (a
  quarter of the heap) and doubles its full collections.

`FERROSCRIPT_SMALL_INTEGERS=0` turns the feature off in the engine and the
boxing helpers, but the integer paths then call the helpers' bodies, so that
setting is slower than main and is not a baseline.

## Exploiting the integer (2026-11-09, second round)

Three steps on top of the above, instructions against main 16c9bef1:

| Workload | Engine only | + Numbers created inline | + integer paths at call sites | Inline for integer sources only |
| --- | ---: | ---: | ---: | ---: |
| app-number | −0.8% | −4.8% | −6.2% | −3.7% |
| app-objects | −4.4% | −5.4% | −5.4% | −4.8% |
| app-classes | −0.4% | −1.9% | −1.9% | −0.7% |
| tooling-acorn | −1.1% | −1.2% | −1.2% | −1.2% |
| zoo-richards | −0.8% | −1.1% | −1.0% | not run |
| zoo-crypto | −2.6% | +3.0% | +3.0% | −2.6% |
| micro-int-math | +0.7% | +0.9% | +0.9% | +0.7% |
| zoo-raytrace | +2.9% | not run | +2.6% | +2.9% |
| app-functional | +3.8% | +3.2% | +3.3% | not run |
| zoo-navier-stokes | +4.4% | +5.3% | +5.3% | +4.4% |

- **Numbers created inline** (`FERROSCRIPT_INLINE_BOXES=1`): units keep
  `struct.new $Number` instead of calling `fs_box_number`. It helps where
  results are small integers and hurts where they are not (the exactness
  test and the allocation are then inline at every site); unit native code
  grows 4.9%. The default keeps inline creation for values converted from an
  `i32` only.
- **Integer paths at call sites**: a pass made `add`, `sub`, the relational
  helpers and `strict_equal` test for two small integers before calling.
  Almost no effect (unit code rarely calls those generic helpers on its hot
  paths) for 2.4% more runtime Wasm; removed.

The reason is the compiler, not the encoding. Where it can infer a number,
the value already lives unboxed in an `f64` local (numeric locals), and its
specialized helpers (`fs_pair_*`, `fs_unboxed_*`) take and return `f64`. What
is left to box are values crossing a dynamic boundary, and there the call
and the type dispatch cost more than the allocation did. Small integers
remove up to 69% of the bytes allocated and leave time within a few percent
either way.

## Costs of the landed form

Against main 16c9bef1: compiling the tooling-acorn unit takes 1.7% more
instructions and app-vdom's 2.4% more; unit native code grows 0.9%, the
runtime's 0.9% (12.09 MB → 12.21 MB), and unit Wasm is byte-identical.

Host code sees an immediate Number as a reference that is not in the heap:
`VMGcRef::is_i31` is true for it and `as_i31` is `None`. Ferroscript's own
host code reads no Numbers through Wasmtime's API. An embedder that does
(Bowser's bindings, when relocked) must decode the immediate form.
