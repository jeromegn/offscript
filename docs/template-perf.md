# TodoMVC template performance

Baseline `d6b40792`, release CLI built with `scripts/agent-cargo.sh rustc --release
--locked --offline --features test262-cache --bin ferroscript`, Node 24.16.0.
The external Handlebars 4.0.5 fixture renders 20,000 rows in 300 renders per
repetition. Every engine returned a total length of 7,564,000 code units.
The harness runs the same classic script in Node via `vm.runInThisContext`.
The control keeps the library, template construction, rows, the empty render
that triggers compilation, and three repetitions, with the three timed loops
disabled. Counts are paired work minus control divided by three. The table
reports medians from seven process pairs per mode, pinned to CPU 3. Times
come from the in-guest clock for the render loops. First repetition includes
any promotion or demand compilation during that loop. Peak RssAnon is sampled
every 4 ms from the benchmark process. Initial host one-minute load was 23–27
for the original comparison and 14–15 for the added tiered mode. The final
comparison after merging main records activity on the pinned core and its
SMT sibling.

| Engine/mode | Instructions (M) | Cycles (M) | Median ms | First ms | Peak RssAnon (KiB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Native script | 1,768.5 | 590.2 | 101.46 | 140.48 | 22,176 |
| Plain `--lazy` | 1,894.0 | 628.1 | 108.84 | 147.27 | 21,404 |
| `--tiered` (default threshold) | 1,791.6 | 639.8 | 113.56 | 160.08 | 22,988 |
| Interpreter only | 3,246.9 | 1,054.0 | 200.94 | 200.94 | 17,032 |
| Node | 425.5 | 160.9 | 31.86 | 38.72 | 24,000 |
| Node `--jitless` | 875.1 | 271.1 | 52.63 | 52.63 | 19,104 |

The CLI's `--lazy` compiles ordinary deferred bodies on first call. The third
row uses `--tiered`, which sets the normal script threshold to 1,000. The
interpreter-only row uses `--lazy` with `FERROSCRIPT_TIER_THRESHOLD=inf`.
Native mode still starts supported `Function` constructor code as bytecode by
default. It uses the eval-only threshold of 1,000 and can promote during the
turn. `--no-eval-tier0` is the control for eager dynamic code.

Node's `Handlebars.precompile` shows a generated specification with a main
function, a row function, and two constant-output child functions. For every
row the row function uses direct property reads, two `if.call` calls, four
escape calls (id, helper result, and title twice), and a left-associated
concatenation chain. Each title tests for special characters and replaces two
matches with an entity-returning callback. Id and stringified priority only
test. Priority zero bypasses the string test. In 20,000 rows that makes
76,080 tests and 80,000 replacement callbacks. The generated code uses
direct property reads. Native
`Array.isArray` is selected and the installed `isFunction` uses `typeof`.
Their `Object.prototype.toString.call` fallbacks do not run for these inputs.

The library's `each` creates one data frame per render, mutates it per row, and
creates a block-parameter array and an options object for the row call. The two
`if` calls also create options/hash objects and ask for program wrappers per
row. Program wrapping sets metadata on short-lived functions. The wrapper
uses `arguments.length`, an indexed argument, and array concatenation to pass
block parameters. Library compile/delegation paths use `apply`, but direct
calls and function metadata account for more of the timed work. Outer slice
runs only 200 times per repetition. The copy loop's `hasOwnProperty.call`
runs in data-frame and compiler construction.

## Attribution before changes

Fixed-period native profile at 8,000,013 instructions, frame-pointer call
chains and the Wasmtime perf map. Eleven work/control pairs produce 7,287
net samples. Eleven throttling records in this initial capture make the
shares approximate. Group by the leaf, with regex replacement's ancestors
including its callback. About 19.5 percentage points of the property category
sit under program wrapping. Leaf leaders include `fs_string_concat` (4.38%),
`fs_regex_load_subject` (3.36%), regex-engine function 100 (3.17%),
`fs_regexp_replace_global_function` (2.84%), `fs_string_write` (2.37%),
`get_property_or_array_value` (2.36%), `fs_set_named_after_own_miss` (2.24%),
`propertymap_set` (2.18%), and `fs_call_scalar_flip` (1.88%). The rest includes
guest bodies (5.76%), host work (4.10%), GC (0.32%), bytecode helpers (1.54%)
and uncategorized samples (12.71%). The interpreter capture puts around 42%
in bytecode helpers, 21% in property and shape work and 14% in regex.

The isolated loops add a used result to a checksum. Each uses 15,000
iterations, three samples after priming, subtracting a loop with a small
integer accumulator update. Shares apply to groups, so a second operation in a
group does not have a separately inferred share.

| Operation | Native workload share | Ferro instructions/op | Node jitless instructions/op |
| --- | ---: | ---: | ---: |
| Property/shape work, closure with three metadata writes and reads | 30.38% (19.49% under wrapping) | 9,409 | 1,142 |
| RegExp replace, two matches and callback | 16.41% | 7,837 | 6,015 |
| RegExp replace, two matches and string | | 6,344 | 3,319 |
| Call/arguments protocol, `call` on a local function | 9.94% | 725 | 978 |
| `apply` from a function's `arguments` | | 3,523 | 2,778 |
| RegExp test and compiler regexes, hit | 8.93% | 2,309 | 1,501 |
| RegExp test, miss | | 2,008 | 778 |
| String addition/copying, concatenation chain for one row | 7.16% | 8,278 | 1,542 |
| Append a row to a large result | | 982 | 237 |
| Arrays, slice 50–57 elements | 2.74% | 1,285 | 1,038 |
| `hasOwnProperty.call` | part of property/call work | 973 | 381 |
| `Object.prototype.toString.call` | fallback absent here | 1,055 | 345 |
| Copy four named properties by `for in` with own check | part of property/call work | 9,076 | 4,128 |
| Options object/closure literal | part of property work | 1,010 | 1,580 |

The largest avoidable identified costs are function metadata storage followed
by regex and string copying. Unnecessary descriptor creation and compact-map
conversion occur when a closure gains ordinary named properties. RegExp can
visit four cached subjects, copy UTF-16 into the engine's linear memory and
allocate bounds and callback arguments for small replacement sets. Row
concatenation repeatedly scans and copies UTF-16 literals. Large appends already
grow a single owner buffer geometrically, with bounded spare capacity. These
paths have different frequency and allocation costs. Faster `hasOwnProperty`
or `apply` alone would reach little of this fixture.

Raw measurements, profile maps and driver scripts stay under
`target/template-perf/`. The third-party library stays outside the source tree.

An unthrottled confirmation at 16,000,019 instructions produced 6,947 native
and 9,121 interpreter samples after control subtraction. Native shares were
30.19% properties (20.20% under wrapping), 15.68% regex replacement, 10.16%
call protocol, 9.76% other regex, 7.17% string addition, and 2.43% arrays.
Interpreter shares were 40.84% dispatch/helpers, 20.44% properties, 9.40%
regex replacement, 5.15% other regex and 4.58% string addition. The buffers
dropped no samples in these captures.

## Keep ordinary function metadata compact

Program wrappers use ordinary closure properties. Before this change, the
first named store could build the function metadata through three or five
shape transitions and then force a dictionary when adding an own key. The
metadata for ordinary constructible closures now starts from one of two
lazy, agent-owned shapes. Per-function arity, name and prototype still belong
to that function and its realm. Named writes check the compact slot and its
attributes. Missing keys use the existing prototype walk before growing the
map. Proxies, accessors, unsupported metadata kinds, non-extensible maps and
shape-budget exhaustion retain their observable assignment rules. Both
versions of the runtime setter use the same guard.

The initial experiment changed only the base setter and missed the runtime's
lazy-data override. It saved 0.12% in native and was effectively flat in the
other modes. With both setters and shared metadata shapes, five alternating
release pairs on CPU 3 at load 5.2–6.7 gave these counts.

| Mode | Before (M) | After (M) | Change | Peak RssAnon before → after (KiB) |
| --- | ---: | ---: | ---: | ---: |
| Native | 1,768.49 | 1,639.80 | −7.28% | 22,152 → 21,804 |
| Tiered | 1,788.81 | 1,659.59 | −7.22% | 22,980 → 22,632 |
| Interpreter | 3,246.93 | 3,113.04 | −4.12% | 17,036 → 16,624 |
| Plain lazy | 1,893.92 | 1,764.35 | −6.84% | 21,448 → 20,968 |

Three alternating pairs of cost-study workloads with synchronous tiering in
both binaries. Counts are work minus the zero-iteration control.

| Workload | Before (M) | After (M) | Change |
| --- | ---: | ---: | ---: |
| app-objects | 9,357.972 | 9,361.761 | +0.040% |
| app-templating | 8,770.177 | 8,770.269 | +0.001% |
| app-functional | 13,997.994 | 13,997.523 | −0.003% |
| app-text | 7,517.066 | 7,517.445 | +0.005% |
| tooling-acorn | 11,377.653 | 11,375.868 | −0.016% |

The own-property fixture matched Node in native, tiered and interpreter-only
execution. The first gate passed 53/54 metrics. Splay score fell 8.35% while
instructions rose 0.30%. Its five scores ranged 5,321–7,522 on the reference
and 5,484–6,894 on the candidate. An unchanged-binary retry with eleven
timing runs cleared Splay (+6.50%). It overlapped a second gate on the same
cores and flagged minimal compilation (+19.42%), Navier–Stokes compilation
(+21.84%) and Crypto score (−11.69%). A third run, with eleven score
repetitions and five compile runs, passed 54/54 metrics at a starting host
load of 4.8 and under 2.5% activity on its pinned cores and SMT siblings.
Its worst score drop was 3.86%, compile-time increase 1.59%, and size
increase 0.073%. All three receipts are retained.

## Match short character classes and replace small match sets

A validated, positive ASCII class containing only literal members has an
exact four-word bitmap. The captureless record's vacant metadata slot holds
that bitmap. There is no new record field or per-match cache. The fast scan
uses the subject's units directly for up to 64 units. Ranges, escapes,
inversion, case folding, Unicode modes, complex strings and larger match
sets use the existing matcher. Non-global, non-sticky built-in test only
skips lastIndex conversion when its value is already a Number. Overridden
exec and observable conversions take the general path. On the engine path,
an exact hit on the most recent subject can skip the other buffer slots.

Small global functional replacements copy up to two captureless ranges into
locals before calling JavaScript. Each callback and its result coercion run
in order. The runtime uses the scalar callback entry and allocates the
exact result after it knows both replacements, or returns the single
existing string when it accounts for all output. Large and grouped results
retain their existing bounds list. The builtin paths no longer allocate an
unused JS result array. The regression includes re-entrant replacements and
lastIndex mutation, custom exec, named groups, sticky/Unicode fallback,
coercion errors, and more than one engine batch.

Five alternating CPU 3 pairs against the property binary. Another gate was
using the measurement core and the host load reached 33–37 during these
pairs. The instruction counts give the comparison for this stage. Use the
final paired run for elapsed times.

| Mode | Before (M) | After (M) | Change | Peak RssAnon before → after (KiB) |
| --- | ---: | ---: | ---: | ---: |
| Native | 1,639.72 | 1,430.08 | −12.79% | 21,828 → 21,376 |
| Tiered | 1,657.08 | 1,448.85 | −12.57% | 22,632 → 22,188 |
| Interpreter | 3,113.04 | 2,915.11 | −6.36% | 16,628 → 16,232 |
| Plain lazy | 1,767.02 | 1,553.86 | −12.06% | 21,156 → 20,568 |

| Workload | Before (M) | After (M) | Change |
| --- | ---: | ---: | ---: |
| app-objects | 9,361.759 | 9,363.200 | +0.015% |
| app-templating | 8,770.310 | 8,338.787 | −4.920% |
| app-functional | 13,997.560 | 13,841.598 | −1.114% |
| app-text | 7,517.448 | 7,506.169 | −0.150% |
| tooling-acorn | 11,376.189 | 11,381.132 | +0.043% |

The RegExp fixture matched Node in all three modes.
The gate against the property binary passed all 54 metrics. Its largest
score reduction was 1.76%, compile-time increase 6.47%, and output growth
0.154%.

## String experiments

The append loop amortizes copying by growing its existing owner buffer. The
remaining string cost is concentrated in the row expression. It repeatedly
concatenates short literals and dynamic values that arrive in different string
representations. Two experiments against the RegExp stage tested ways to
reduce those copies. Both matched Node on concatenation order, primitive
conversion, thrown operands, and UTF-16 code units.

| Experiment | Native instructions | Tiered | Interpreter | Plain lazy | Native peak RssAnon (KiB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Fuse 4–16 literal-led parts | +2.593% | +2.702% | +0.992% | +2.382% | 21,468 → 22,244 |
| Append longer one-byte pieces to the owner buffer | +0.347% | −0.085% | +0.010% | −0.053% | 21,400 → 21,356 |

The fuser preserved `+` coercion order, but staged the converted parts and
inhibited existing buffer reuse. It reduced instructions 0.471% on
app-templating and raised app-text peak anonymous memory by 804 KiB. Its gate
passed. The longer byte append is neutral on the five cost-study workloads
(within 0.025%). Its contested gate flagged Raytrace score (−14.60%), while
Raytrace instructions moved by less than 0.001%. Neither experiment is
included in the change. Shortening
the chain without extra references or copied representations remains the
prerequisite for revisiting it.

## Prove absence on the ordinary function prototype chain

On a compact function's missing key, guard the actual two-link prototype
chain against the running realm's `%Function.prototype%` and
`%Object.prototype%`. Both maps' live absence filters must prove the key
is missing. The store then uses its existing compact insertion. Modified
chains, inherited properties, and filter collisions fall through to the
prototype walk. There is no cached claim about mutable intrinsic objects
and no new retention. A frozen receiver keeps the ordinary rejection path.

Five alternating CPU 5 pairs against the RegExp stage. CPU 5 and its
sibling were below 6% busy before the run. The fixture checks an inherited
accessor, a read-only property on `Object.prototype`, deleting that property,
and changing the prototype chain. It matches Node in all three modes.

| Mode | Before (M) | After (M) | Change | Peak RssAnon before → after (KiB) |
| --- | ---: | ---: | ---: | ---: |
| Native | 1,427.78 | 1,363.18 | −4.52% | 21,396 → 21,416 |
| Tiered | 1,445.30 | 1,409.05 | −2.51% | 22,292 → 22,248 |
| Interpreter | 2,915.11 | 2,874.80 | −1.38% | 16,240 → 16,224 |
| Plain lazy | 1,553.87 | 1,510.88 | −2.77% | 20,748 → 20,632 |

Three alternating pairs on the same five cost-study workloads kept every
instruction difference within 0.001%. App-templating was 8,338.786 →
8,338.784 million instructions. The gate passed all 54 metrics. The largest
score reduction was 0.60%, compile-time increase 2.06%, and output growth
0.032%.

## Promotion during one render turn

A diagnostic build counted per-function bytecode entries at the interpreter
loop and recorded batch publication before the CLI settled the turn. One
repetition makes 20,000 calls to the generated row body. The probe used one
run with the tier cache disabled, one cache-filling run, four warmed runs, and
a synchronous control. Every run produced the same 7,564,000-unit checksum.
The probe was removed before correctness and performance checks. Its counts
describe the observed schedules (CPU 3, host load 7.1–9.9).

| Mode and configured threshold | Cache disabled | Cache-filling run | Four warm runs | Synchronous publication |
| --- | ---: | ---: | ---: | ---: |
| Native script, dynamic 1,000 | 3,815 | 5,607 | 5,051–6,119 | 999 |
| Plain lazy, dynamic 1,000 | 3,303 | 5,095 | 5,051–5,607 | 999 |
| Tiered script and dynamic, 1,000 | 7,911 | 9,173 | 5,351–5,863 | 999 |
| Lazy with explicit 10,000 | 15,000 | 14,351 | 14,351–15,119 | 9,999 |
| Interpreter only | 20,000 | 20,000 | | |
| Native with eager dynamic code | 0 | 0 | | |

The threshold is the entry that requests compilation. With managed workers,
the function continues interpreting while its batch waits, compiles and is
linked. Pending entries poll at intervals of 256 calls. Publication patches
future entries and leaves active frames executing their original code. On
the synchronous path the threshold entry can call the compiled body.
[Background tier-up](tier0-background-tierup.md)

The generated main body stays interpreted for all 301 calls, including the
initial empty render. Template setup, data initialization and the outer
render wrapper also stay below the threshold. The two constant-output `if`
bodies enter 10,000 times each. At threshold 1,000 their native bodies
published within the turn. At threshold 10,000 their batches were pending
at the end of each asynchronous run, and all 10,000 entries interpreted.
Threshold 10,000 left the inner program wrapper's bytecode body below its
own threshold. Publication of its outer wrapper creates native inner
closures on future calls. In ordinary tiered script code, `escapeExpression`,
the replacement callback, `helpers.if`, `program`, the program wrappers,
the row loop in `each`, and the registered helper all got native code within
the default-threshold turn. Batches can promote siblings early. For example,
`each` itself rode the batch containing its row loop after just 34 interpreted
entries in one warmed run.

`new Function` uses the same native optimizer and publication mechanism as
ordinary deferred bodies, with a separate dynamic namespace and an
interpreter-first default even in native scripts. Plain `--lazy` demand
compiles ordinary script functions on first call. With `--tiered`, both
kinds accrue heat, but the dynamic row waits for a fresh native compile in
each Store. The ordinary script can reuse the persistent native tier cache.
In one warm default-threshold turn the cached script batches took 1.3 and
4.0 ms from request to installation. The generated row's fresh batch took
41.3 ms and published after 5,607 interpreted entries. The row's
arity still exceeds the four-argument scalar call protocol on the wrapper
path. Initially the compiled wrapper enters the bytecode trampoline with
that argument vector. After publication it calls the native body with the
same call protocol. With both bodies interpreted, the tier-0 dispatcher can
enter an eligible cold callee directly and use the general call when its
code slot turns native. [Dynamic code policy](eval-tier0-policy.md)

## Comparison after merging main

Reference `894d700f` and candidate `a55bbf5d` use the same release build
command. Nine alternating work/control pairs per mode ran on CPU 5. The
core and its SMT sibling were at 1% and 2% activity in the quiet check.
One-minute host load was 4.5–5.0 during measurement. Times are medians of
the reported render-loop time across the three repetitions in each process.
Peak RssAnon is the largest sample across all work runs, including
initialization.

| Mode | Instructions (M) before → after | Change | Cycles (M) before → after | Median ms before → after | First ms before → after | Peak RssAnon (KiB) before → after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native | 1,766.7 → 1,361.3 | −22.95% | 593.9 → 461.6 | 104.55 → 77.28 | 141.58 → 116.07 | 22,160 → 21,448 |
| Tiered | 1,786.8 → 1,409.6 | −21.11% | 600.9 → 479.8 | 105.27 → 80.64 | 142.95 → 120.05 | 22,992 → 22,328 |
| Interpreter | 3,247.1 → 2,875.0 | −11.46% | 998.5 → 877.6 | 192.44 → 168.31 | 192.44 → 168.80 | 17,032 → 16,260 |
| Plain lazy | 1,894.3 → 1,513.5 | −20.10% | 628.5 → 503.1 | 109.98 → 85.50 | 146.11 → 123.29 | 21,216 → 20,560 |
| Node | 427.6 | | 158.5 | 31.66 | 37.85 | 24,984 |
| Node `--jitless` | 874.0 | | 268.5 | 52.69 | 52.76 | 19,100 |

The earlier nine-pair CPU 3 runs are retained. At host load 23.0–28.6 with
an idle core and sibling before the run, native time was 116.78 → 85.46 ms.
The four instruction reductions were 22.91%, 21.06%, 11.46%, and 20.14%
in table order. A second CPU 3 run at host load about 5 overlapped a gate
occupying that core. Its instruction reductions were within 0.36 percentage
points of the CPU 5 results. The timing table uses the lower-load idle core.

Removing per-call replacement temporaries and reducing function metadata
allocation lowers peak anonymous memory in all four modes. The regular
expression changes retain at most one four-word bitmap per qualifying
record and two replacement values in the small-match path. The function
change retains two initial shapes per agent. Both share the Store's existing
GC lifetime and shape budget. A replacement's result buffer is exact, and
returning a sole existing replacement uses the ordinary bounded string
representation.

| Cost-study workload | Instructions (M) before → after | Change |
| --- | ---: | ---: |
| app-objects | 9,357.185 → 9,362.424 | +0.056% |
| app-templating | 8,771.231 → 8,339.787 | −4.919% |
| app-functional | 13,997.950 → 13,841.364 | −1.119% |
| app-text | 7,517.025 → 7,506.180 | −0.144% |
| tooling-acorn | 11,377.081 → 11,380.351 | +0.029% |

These three-pair instruction comparisons used synchronous tiering and
work-minus-control on CPU 3 at host load 32–38.

## Isolated operations and remaining cost

The same native microbenchmarks after merging main. The Node column uses
the initial jitless runs.

| Operation | Before instructions/op | After instructions/op | Node jitless instructions/op |
| --- | ---: | ---: | ---: |
| Function metadata, three named writes and reads | 9,409 | 4,101 | 1,142 |
| Short character class test, hit | 2,309 | 1,456 | 1,501 |
| Short character class test, miss | 2,008 | 1,366 | 778 |
| Two-match functional replacement | 7,837 | 4,821 | 6,015 |
| Two-match string replacement | 6,344 | 6,293 | 3,319 |
| Short row concatenation | 8,278 | 8,280 | 1,542 |
| Append a row to the aggregate result | 982 | 985 | 237 |

The final fixed-period profiles subtract 17 native and 11 interpreter
work/control pairs. They yielded 4,335 and 5,930 net samples at 16,000,019
instructions per sample, without throttling or lost records.

| Group | Native share | Interpreter share |
| --- | ---: | ---: |
| Properties and shapes | 27.45% | 18.06% |
| Call and arguments protocol | 13.75% | 2.73% |
| RegExp replacement and callbacks | 13.63% | 6.46% |
| String addition and copying | 10.10% | 4.86% |
| Other regex work | 2.98% | 1.26% |
| Bytecode interpreter | 2.15% | 48.11% |

Program wrapping now accounts for 13.54% of native samples in the property
group. Remaining closure creation and property transitions still cost more
than the isolated V8 loop. Calls through the row wrapper pass seven values
and use the general argument vector. Its `arguments` observations and extra
array work remain visible after the property and regex changes. The focused
scalar `.call` loop already beat the jitless comparator before the changes.
The generated row still builds a left-associated string chain. The two
measured alternatives to the existing string representation were discarded.
In interpreter-only mode nearly half of the remaining instructions execute
in the bytecode loop and helpers. These costs and the dynamic compilation
delay account for much of the remaining template gap.

## Correctness checks

| Check | Result |
| --- | --- |
| Two new fixtures, native, threshold 2 and `inf` | Six exact Node matches |
| Complete rendered HTML for empty, one-row and 100-row lists | 40,852 output bytes match Node in each mode |
| `scripts/agent-cargo.sh test --test js_regressions` | 903 passed |
| `scripts/agent-cargo.sh test --lib` | 678 passed, 32 ignored |
| `scripts/agent-cargo.sh test --test cli` | 28 passed |
| Interpreter corpus at 2 with encoder cross-check | 1,806 passed, 132,267 bytecode entries, 9,638 compilations |
| Interpreter corpus at `inf` with encoder cross-check | 1,806 passed, 26,807,388 bytecode entries, zero compilations |
| `python3 scripts/agents.py check --path .` | Passed |

The checks ran one at a time under 24 GiB scopes with timeouts. The two
corpus commands completed in 856 and 143 seconds. Logs and the complete
per-command status list are in `target/template-perf/`.

The repository performance gate passed **54/54 metrics** against `894d700f`
with eleven score repetitions and five compile runs on CPUs 2 and 3. Before
starting, those cores and their SMT siblings were each below 3.5% active.
Host load was 29.7 at the start and fell to about 5.3 near the end.

| Gate metric | Largest adverse change |
| --- | ---: |
| Zoo score | −3.27%, Raytrace |
| Fixed-iteration instructions | +0.30%, Splay |
| Compile time | +2.14%, Richards |
| Compile instructions | +0.24%, Splay |
| Output size | +0.26%, minimal |
| Compile page faults | +2.99%, DeltaBlue |
| Compile peak RSS | +1.22%, DeltaBlue |
| String append scaling at 4× input | 3.994× instructions |
