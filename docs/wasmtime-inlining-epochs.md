# Small-callee inlining in large functions and bounded-entry epoch checks

Three changes in the Wasmtime 50 fork (`/data/wasmtime-offscript-ssr`, branch
`offscript-ssr-perf`, commit `9dbaf173362616589ccd9dc70377a662e07932bc`, on
top of `e9253ca69afe21f10babec0852ff0c62c99ea0b6`) reduce call and
interruption overhead in compiled JavaScript:

1. Large functions inline small callees.
2. Functions that only Wasm calls, and that run for a bounded time, skip
   their entry epoch check.
3. The epoch counter's address is a read-only `vmctx` field.

Offscript's own sources do not change. `Cargo.toml` points the Wasmtime git
dependency at the fork worktree with a
`[patch."https://github.com/jeromegn/wasmtime.git"]` section. Before merging,
that section must be replaced by the fork commit's `rev`.

## 1. Small callees in large callers (`crates/wasmtime/src/compile.rs`)

`should_inline` has always said that small callees (`inlining_small_callee_size`,
50 CLIF values) "are often worth inlining regardless of the size of the
caller". It checked the 2,000-value sum threshold first, though. As a result,
a caller over 2,000 values inlined nothing, not even one-value helpers.
`prepare_inlining_output` also finished such callers before inlining began.

The callers this excluded are a program's largest functions, which are often
its hottest. Preact's `_renderToString` (`fs_scalar_body_z`, called about 160
times per request) is one. Their calls to runtime helpers such as
`cast_ref_to_i32_bool`, `is_string`, `fs_loose_nullish`, `fs_typeof_is_*`,
`fs_intrinsic_isArray_1` and `fs_box_number` stayed out of line. Each such call
paid for the call itself, the spills around it, the stack map and the callee's
prologue.

The checks now run in this order:

1. **Array-ABI caller:** never inline into it.
2. **Inlining mode:** apply the mode's intra- and inter-module rules.
3. **Small callee:** a callee of at most 50 values is inlined when the caller
   has fewer than `INLINING_SMALL_CALLEE_CALLER_CEILING` (32,768) values.
4. **Sum threshold:** for larger callees, the 2,000-value sum threshold
   applies.
5. **Callee ceiling:** the 250-value callee ceiling applies after that.

`prepare_inlining_output` finishes a function at translation only in two
cases:

- it is at the caller ceiling;
- it is over the sum threshold and has no call that could be inlined.

Other functions over the callee ceiling are dropped after translation and
translated again in their call-graph stratum, as such functions already were.
Their IR is therefore not held while earlier strata compile. Each such
function costs one more translation, which shows in the compile numbers
below. Peak memory for the SSR compile was not measured separately; the Zoo
compiles in the perf gate stayed within ±3% peak RSS.

The 32,768-value ceiling bounds compile time and memory for very large
generated functions.

The pretranslation cache's inlining key moves from
`inlining-prepared-module-v2` to `v3`, so old exact-module entries are not
reused.

### Choosing the cutoff

Callers over the sum threshold were tested with a separate, lower small-callee
limit (a temporary experiment hook, since removed). Measured on the SSR
workload below, with bounded-entry checks on:

| limit for callers over 2,000 values | instructions/request | native code | compile instructions |
|-------------------------------------|----------------------|-------------|----------------------|
| 0 (old behavior)                    | 3,068,796            | 6,954,448   | 138.5 G              |
| 25                                  | 3,054,603            | 6,945,754   | 138.9 G              |
| 35                                  | 3,053,195            | 6,960,263   | 139.3 G              |
| 50 (kept: the tunable's value)      | 3,036,012            | 7,042,205   | 142.1 G              |

A limit of 50 saves 1.1% more instructions than 35. It costs 1.2% more code
than 35, but the code is still 5.1% smaller than the base, so the single
existing tunable stays the limit.

## 2. Bounded-entry epoch checks (`crates/environ/src/non_collecting.rs`)

Without the change, every Wasm function starts with an epoch check: four loads
and a compare. Entry checks plus loop-header checks bound the work between two
checks by the straight-line length of a function body. Without entry checks, a
loop-free tree of calls (`f0` calls `f1` ten times, `f1` calls `f2` ten times,
and so on) could run for exponential time.

### Which functions qualify

`bounded_entry_functions` proves which defined functions can skip the entry
check. A function qualifies when both of these hold:

- **The host cannot enter it.** It is not exported and not the start
  function. Without `Config::offscript_host_entries_for_exports_only`, it must
  also not escape. With that setting, a non-exported function in a table or
  `ref.func` is reached only from Wasm, because a host call to it aborts.
  Offscript sets this. Owned continuations (`cont.new`) turn the
  exports-only rule off.
- **One call does at most `MAX_WORK` (1,024) operators** before it returns or
  enters a function that checks. In detail:
  - its body has no `loop`, no indirect or `call_ref` call, and no
    stack-switching instruction;
  - its own operators, plus the bound of each direct callee that also skips
    its check, stay within 1,024. These callees are non-collecting functions,
    which already skip it, or other functions proven here;
  - a callee that keeps its check adds nothing to the count, because entering
    it checks;
  - a call to an import disqualifies the function, because the import might be
    another module's unchecked function;
  - recursion disqualifies the function whose call closes the cycle, so every
    cycle keeps at least one check.

### Why this stays bounded

A function that keeps its check executes at most its own operators between
checks. Each of its calls adds at most 1,024 more, whether direct or indirect.
This is the same factor the existing non-collecting analysis already allows.

The analysis reuses that analysis's gate:

- no fuel, guest debugging or wmemcheck;
- one of Offscript's collectors;
- and, for this analysis, epoch interruption must be on.

`OFFSCRIPT_BOUNDED_ENTRY=0` turns it off. That variable is a measurement hook
and is not part of the engine's cache key.

### Bulk operations

Bulk operations such as `array.new` with a dynamic length, `memory.fill` or
`array.copy` check the epoch after their work. A function that skips its entry
check still defines the state those checks read:

- the counter's address, a read-only load that is removed when unused;
- a cached deadline of zero.

The first such check therefore always takes the full path, which loads the
real deadline.

### Tried and rejected

Three variants were measured on the SSR workload and rejected:

- **A lower work bound of 256 or 512.** It was 0.2–0.4% worse.
- **Making a large callee keep its check so that its caller can skip one.**
  This was 0.3–2.3% worse. A demoted helper that is later inlined copies its
  check into every caller.
- **Allowing loops.** Loop headers check anyway, so the first iteration's
  full check would cost what the entry check saves.

The SSR program has 10,351 functions. Of these:

- 3,641 qualify. They include `fs_equal_literal`, `fs_loose_equal_literal`,
  `fs_loose_nullish`, `fs_typeof_is_*`, `fs_intrinsic_isArray_1`,
  `fs_box_number` and `new_number`;
- another 834 non-collecting functions already skipped the check.

Without the exports-only rule, only about 450 functions qualify, because
8,892 functions are named by element segments.

`fs_read_named_property_at` and `fs_read_method_at` keep their checks. Their
miss paths reach more than 1,024 operators of other unchecked helpers.

## 3. `VMContext::epoch_ptr` is read-only (`crates/environ/src/vmctxtypes.rs`)

`epoch_ptr` is set together with `store_context` (already `readonly
can_move`) when an instance joins its store, and never changes afterwards.
Marking it `readonly can_move` has two effects:

- GVN and LICM share the address load between an inlined callee's entry check
  and its caller's;
- an unused load is removed.

The counter it points to and the store's deadline remain ordinary mutable
loads. The type-ID array and `store_context` loads were already `readonly
can_move`. The GC heap base is read-only only when the heap cannot move,
which was already correct.

## Measurements

### Setup

- **Workload:** Hono 4.13, Zod 3.25 and Preact 10 SSR (`GET
  /ssr?category=compute`, a 3,489-byte body). Every variant produced the same
  body.
- **Build:** the application was compiled with `offscript compile --runtime
  http` and a fresh cache directory for each variant.
- **Server:** one worker, pinned to CPU 12.
- **Load:** `http-bench` with one connection, pinned to CPUs 13–14.
- **Metric:** `perf stat -e instructions:u,cycles:u` over the server process
  for 3 s, after a 2 s warm-up, divided by the number of requests.
- **Variants:** "base" is the fork at `e9253ca`, built through the same path
  patch. "final" is `9dbaf17`.

Instruction counts are the median of 5 runs and varied by less than 0.03%.
Other agents loaded the host, so cycle counts varied by 5–10% between runs.
The cycle figures in the table come from the quieter runs: 3 runs of each
build, for base and final (the 50-value limit).

| metric                                   | base       | final      | change |
|------------------------------------------|------------|------------|--------|
| instructions/request                     | 3,235,600  | 3,036,334  | -6.2%  |
| cycles/request (quiet runs)              | ~1,130,000 | ~1,100,000 | ~-2.5% |
| native code (serialized module)          | 7,422,026  | 7,042,205  | -5.1%  |
| compile instructions (frontend + Wasmtime) | 140.06 G | 142.07 G   | +1.4%  |

### Contribution of each change

With the bounded-entry analysis turned off (`OFFSCRIPT_BOUNDED_ENTRY=0`), the
final build measures:

- 3,206,457 instructions/request (-0.9% against base);
- 7,544,181 bytes of native code (+1.6%);
- 146.79 G compile instructions (+4.8%).

| change                       | instructions/request | native code | compile instructions |
|------------------------------|----------------------|-------------|----------------------|
| small-callee inlining        | -0.9%                | +1.6%       | +4.8%                |
| bounded-entry epoch checks   | -5.3%                | -6.7%       | -3.2%                |

Inlining alone grows code by 1.6%. Bounded entry more than offsets that:
neither inlined helpers nor out-of-line ones carry an entry check any more.

### Correctness checks

- **Wasmtime fork:** `cargo test -p wasmtime-environ --features compile --lib`
  passes 50 of 51 tests. The new tests in `non_collecting::tests` cover:
  - internal straight-line helpers;
  - a loop;
  - an import call;
  - an indirect call;
  - mutual recursion, where exactly one function keeps its check;
  - a 10^6-call tree, where no unchecked path exceeds the bound.

  The one failure, `module_artifacts::tests::func_locs`, fails the same way
  at `e9253ca`.

  `cargo test -p wasmtime-internal-cranelift --lib` passes 8 of 8.

  The workspace `disas` test target does not build at `e9253ca`: the `winch`
  crate and a no-`std` `wasmtime-environ` do not compile.

- **Standalone probe** (built against the fork, not committed):
  - A 10^9-call tree of internal loop-free functions was interrupted 200 ms
    after the epoch moved. This held both with and without the exports-only
    rule.
  - An exported `struct.new` function traps on entry after the epoch moves.
  - In the optimized CLIF, `$new` (`struct.new`) has no epoch loads, and a
    looping function keeps its check. In `$fill` (`array.new`), the check after
    the bulk operation goes straight to the full path.

- **Offscript `scripts/agent-cargo.sh test --lib`:** 947 tests pass and 7
  fail. The same 7 fail at the base fork commit:
  - three `precompiled` round trips reject this worktree's symlinked `target`
    directory;
  - `feature_use` (two tests), `collection_layout` churn and `web_platform`
    standalone rooting fail with the same values.

  `http::prepared::tests::precompiled_engine_runs_gc_code_and_preserves_epoch_deadlines`
  passes.

- **Integration tests:**
  - `--test http_suite` passes 64 of 64, including the request timeout and
    epoch tests.
  - `--test js_regressions` passes 1,036 of 1,036, both unoptimized and with
    `OFFSCRIPT_JS_VARIANTS=default`.

- **New regression test:** `tests/js/large-function-small-helpers.js` runs a
  function of more than 2,000 values. It uses typeof, nullish and loose
  literal tests, `Array.isArray`, number boxing and named reads, plus a
  4^6-leaf call tree of small loop-free functions. Its output matches Node.

### Gates

- **`scripts/perf-gate.py`:** run with `--reference` set to the base CLI,
  on CPUs 12–15, with a host load average of about 37. It passed.
  - Zoo instructions: crypto -4.2%, raytrace -0.4%, navier-stokes -0.2%,
    the others -0.1 to 0.0%.
  - Output size: unchanged.
  - Compile instructions: unchanged.
  - Compile seconds: wall-clock times moved between -14% and +18% in both
    directions while compile instructions were unchanged. A first run had
    flagged `richards.compile_seconds` at +22%; the second run measured
    +12.6% and passed.
- **Test262, optimized** (`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`): the selection
  was `language/expressions/{typeof,equals,does-not-equals,call}`,
  `language/statements/for-of`, `built-ins/Array/isArray` and
  `built-ins/JSON/stringify`.
  - 2,000 of 2,005 variants pass.
  - The 5 failures also fail with the base CLI: the four `tco-non-eval-*`
    tests and `head-await-using-fresh-binding-per-iteration`.

## Remaining costs

- **Translating twice.** Each function between 250 and 32,768 values that has
  an inlinable call is now translated twice. This is most of inlining's
  +4.8% compile instructions.
- **Unchecked IC wrappers.** `fs_read_named_property_at` and
  `fs_read_method_at` still check on entry. Their miss paths call many
  unchecked helpers. A finer bound, such as keeping checks on the miss paths
  while the wrapper stays unchecked, needs a better cost model. Making large
  callees keep their check was measured and is worse (see section 2).
- **Calls from Wasm only.** The analysis does not prove anything for functions
  the host can enter (exports). Those keep their checks.
