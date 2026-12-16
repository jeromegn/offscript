# String `+` chains, literal loose equality and typeof predicates

Server-side rendering builds HTML with chains of `+`, and minified libraries
compare against string literals with `==`. Preact's renderer is an example:

```js
fe = fe + " " + he + '="' + k(de + j) + '"';
var ve = "</" + W + ">", me = fe + ">";
"key" == o ? ... : "ref" == o ? ...
if ("object" != w) return "function" == w ? ...
```

Before this change, each `+` called the general `add`, and each `+` made a new
string. The attribute line above made four intermediate strings. Each `==`
against a literal called `loose_equal`.

## `+` chains (`crates/wasm-runtime/src/oxc.rs`, `oxc_string_chain`)

The compiler flattens a left-associative run of `+` into operands
`op0 ... opN`. It then finds the first operand that is certainly a string:

- a string literal;
- a template literal;
- `typeof x`;
- a sum that has one of these as an operand.

From that operand on, every `+` is a string concatenation. The steps are:

- **Operands before the anchor.** These are summed by ordinary `add`, so
  `1 + 2 + "px"` is `"3px"`. When the anchor is not the first operand, it must
  be a literal. This is because the sum before it is converted only after the
  anchor is evaluated.
- **Conversion order.** Each other operand is converted as `+` converts it:
  `ToPrimitive` with the default hint (so `valueOf` runs first), then
  `ToString`. The concatenation helper converts its arguments in order.
  - An operand converts itself first, with `$fs_add_empty_string`, when a later
    non-literal part of the same call is evaluated after it. Conversions and
    their exceptions therefore happen in the same order as with binary `+`.
  - Literal parts cannot observe the order.
- **Literals.** Adjacent literals are joined at compile time. Empty literals
  are dropped.
- **Calls.** The parts go to `$fs_string_concat2`, or to
  `$fs_string_concat_parts` with a count of three to five parts. Each takes scalar
  arguments, so no argument array is allocated.
  - A chain of more than five parts converts the first five in one call.
  - Unused argument slots are padding: `null` is also `undefined`, so the
    count, not a null test, says which parts are present.
  - Each later call then takes the running result and up to four more parts.
- **Compound assignment.** `s += <string-valued expression>` uses
  `$fs_string_concat2` instead of `add`.
- **Suspending functions.** Generators and async functions keep `add`, whose
  operands are saved in locals across a suspension. The fused calls keep
  earlier parts on the operand stack while later parts are evaluated, and a
  suspension cannot preserve them.

`fs_string_concat_parts` (`crates/wasm-runtime/src/wasm.rs`) computes the total
length and the widest unit kind (ASCII, Latin-1 or UTF-16). It then takes the
first of these paths that applies:

1. **In-place append.** If the first part owns spare capacity and the result
   fits, the remaining parts are written into that capacity. Ownership passes
   to the result, as in `fs_string_concat`.
2. **Short result** (under 64 units). The parts are written into one new array.
   When the last part is at most four units, the allocation's alignment
   padding is exposed to an owner, so the next short append is in place.
   Examples of such last parts are a closing quote or bracket.
3. **Long append.** If the first part is flat and at least as long as the rest,
   the result gets the same growth room as `fs_string_concat`. Loops that
   append to a long text therefore stay linear.
4. **Otherwise.** The parts are joined one `fs_string_concat` at a time. Long
   prepends keep their ropes and the rope depth bound.

`fs_string_concat` now checks for an empty right operand before the owner
append. With `var j = ""`, `de + j` returns `de` without calling
`fs_string_append_short`.

## Loose equality with non-numeric literals (`loose_text_operands`)

`x == "lit"` and `x != "lit"` take a fast path when `ToNumber("lit")` is `NaN`.
The compiler accepts a literal only if it meets all of these conditions:

- it is non-empty;
- it has no leading or trailing white space;
- it contains no ASCII digit;
- it is not `"Infinity"` with an optional sign.

`"NaN"` is accepted. It converts to `NaN`, which equals no number.

For such a literal, `$fs_loose_equal_literal` does the following:

| Operand | Result |
| --- | --- |
| String | units compared with `fs_equal_literal` |
| `undefined`, `null`, Boolean, Number, Symbol, BigInt | `false` without a call |
| anything else (objects, functions, including HTMLDDA ones) | `loose_equal`, so `ToPrimitive` runs as before |

## typeof predicates

`typeof x == "kind"` now calls a one-argument helper, and the kind is no longer
an argument:

| Kind | Helper |
| --- | --- |
| `"undefined"` | `$fs_typeof_is_undefined` |
| `"object"` | `$fs_typeof_is_object` |
| `"boolean"` | `$is_boolean` |
| `"function"` | `$fs_typeof_is_function` |

Each helper tests the common representation first and then falls back to
`fs_typeof_is`. `fs_typeof_is` keeps its host `typeof` hooks, such as the
HTMLDDA ones. `src/equality.rs` adds unit-local copies (`unit_predicate`) for
linked units.

## Booleans in branches

- **`boolean_i32`** (`src/late_cleanup.rs`). These names are now recognized as
  leaving 0 or 1:
  - `is_boolean`, `fs_typeof_named_function(_at)`;
  - the new typeof helpers;
  - `fs_loose_equal_literal`.

  The `ref.i31` wrap and `cast_ref_to_i32_bool` disappear when the result
  feeds a branch.
- **`comparison`**. `fs_query_in(_at)`, which implements `"key" in object`,
  returns `new_boolean`'s i31, so a branch reads it with `i31.get_u`.
- **Minified constants.** `!0`, `!1` and `void <literal>` compile to their
  immediates. `!0 === x` and `void 0 !== x` therefore take
  `immediate_comparison` (`fs_is_immediate`, `ref.test null`) instead of
  `logical_not` plus `strict_equal`.
- **Runtime truthiness** (`cast_ref_to_i32_bool`, both runtime variants). It
  now tests `$Array` and `$Function` right after `$Object`. It no longer casts
  to Number, String, StaticString and BigInt before reaching them. Hosts that
  make HTMLDDA functions falsy still prepend their test.

`strict_equal` keeps its small-integer test first. With immediate small
integers, the engine compiles that test to a tag check. Moving the reference
comparison ahead of it would add work to integer comparisons.

## Measurements (2026-12-16)

All counts are `perf stat -e instructions:u`.

**HTTP benchmark.** One worker pinned to CPU 8, client on CPUs 24 and 25, using
the Hono + Zod + Preact application. The SSR output (3,489 bytes) is
byte-identical before and after.

| Route | Before | After |
| --- | --- | --- |
| `/ssr?category=compute` | 3.707M per request | 3.440M (−7.2%) |
| `/json` | 348.7K | 348.9K (unchanged) |
| `/fixed` | 163.2K | 163.1K (unchanged) |

**Preact attribute-loop micro-benchmark.** 14,845 → 11,912 instructions per
iteration.

### Zoo splay and heap sizing

The Zoo splay result depends on heap sizing. Its payload line is
`'String for key ' + tag + ' in leaf node'`, and the change makes it allocate
one string instead of two. The table shows splay's instructions for 60 runs
minus setup, with the GC heap set by `--gc-heap-mib`. The gate subtracts a
setup-only run from the 60-run total; the table shows that value.

| `--gc-heap-mib` | Before | After |
| --- | --- | --- |
| 2 (default) | 1708M | 1617M |
| 4 | 1656M | 504M |
| 8 (perf gate) | 541M | 1728M |
| 32 | 541M | 504M |

- **The change itself.** Once collections stop dominating, the work drops by
  about 7% (541M to 504M).
- **Heap growth.** With less garbage, the heap fills at later points in the
  program. The growth collections therefore land on larger live sets.
  - At 8 and 16 MiB this costs more full-collection marking and sliding.
  - The setup-only run gets cheaper (2496M to 1752M), but the full run gets
    more expensive.
  - Peak RSS is lower (222 MB to 201 MB), and the gate's wall-clock score
    improved.
