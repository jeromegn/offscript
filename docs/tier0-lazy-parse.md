# Boa parsing on demand: leaf-body checkpoint

Work starts from main/integration `520005ee`. Both `agent/tier0-phase1` and
`test262/trunk` were already ancestors at session start. Tiering remains opt-in.
This lane changes preparation, not native helper generation. It does not yet
complete the requested oxc-only preparation path.

The first checkpoint omits interpreted ordinary leaf bodies from Boa's syntax
and scope walks. oxc already validates the complete script and emits their
executable bytecode. For each eligible leaf its semantic pass supplies unique
root/nested binding names, external references, strictness and canonical names.
The temporary Boa shell contains whitespace at those body ranges; it preserves
Unicode scalar columns and every line terminator. Its empty bodies are replaced
with compact binding/reference summaries before Boa's shell scope analysis.
These summaries are compiler metadata and must never execute as native bodies.
Selection must accept every summary, and lowering must emit all their stubs
without a blocked candidate. Otherwise compilation retries the original source.
The original source is retained for descriptors, toString and native promotion.
Tier 1 already parses the original function range in `compile_lazy_unit`, on
the compiler/background worker, against the fixed tier-0 Scope metadata.

Initial units and independent/stateful classic lazy script units share the path.
Off and zero continue using the original parser; ordinary eager/module/eval
compilation is unchanged. Positive-tier identity advances to v40. No wire
format, runtime Function/Scope/frame or native creation ABI changes.

The initial guard keeps methods, arrows, named function expressions, non-simple
parameters, native islands, destructuring pattern helpers, private/lexical
contexts, class field/static initializer code and `with` subtrees in Boa.
Diagnostics from oxc retain the original Boa validation/error path. Explicit
eager profiles and function-probe instrumentation retain the full source path.
The shell is used only when omitted interiors cover at least one eighth of
the source. Per-script profiling found that a handful of small callbacks in
large JSON payloads cannot repay the shell and position-index source scans.
Units without hidden names also keep the original single static-name sort.
Bodies whose emitted code is less than one eighth of their interior source
also retain the original parse: bulk string literals parse more cheaply than
source-sized whitespace. The existing bytecode supplies this decision without
another literal-payload scan. Both guards preserve bytecode selection.
The retry is conservative across the complete unit; shrinking such retries to
the relevant source range is remaining work. Native hooks may run again on a
late preparation retry, so callers should keep compiler hooks repeatable.

Cost model: oxc work is once per script; each eligible body receives one
additional facts walk, with sets bounded by its unique names. Summary strings,
vectors, address sets and the at-most-source-sized shell are preparation-only.
The source is not cloned into a second Program, and no new runtime cache,
per-call object, host crossing or Store root is introduced. `boa_summary_bytes`
counts vector/string capacity (excluding allocator overhead and temporary set
nodes), while `boa_elided_source_bytes` counts original body interiors, excluding
the parameters/braces that Boa still parses. Full peak RSS and phase timing,
not allocation counts alone, are needed to assess memory benefit.

## Frozen checkpoint, 2026-11-05

Production source is `afa1c4b5`, following the density guard `d2a6702a` and the
initial implementation `cd025e10`. Detailed performance is frozen at the density
guard; the measured tiered initial Wasm remains byte-identical after the final
range-identity correction. A fresh three-repeat quick total confirms
**12.729127G instructions / 1.565218 s**, within 0.01% of the frozen guarded
instruction count; its timing belongs to that later batch.
Both integration `agent/tier0-phase1` and `test262/trunk` remain ancestors; their
final merges were already up to date. Nothing is pushed or changed in Bowser or
another worktree. The [machine-readable receipt](benchmarks/tier0-lazy-parse-2026-11-05.json)
contains raw counter/time repeats, source hashes, layouts, native sizes, rejected
precursors, passing-set hashes and binary provenance.

All measurements use CPU 14, one compiler and one Rayon thread, release builds,
and three source-cold processes. Only the shared runtime and fixed engines are
cached. Instructions are `perf stat instructions:u`. This is a script/embedding
probe, with the existing quick-engine configuration, rather than a Bowser
navigation. Independent snapshots use Variant::Script, as the existing replay
probe; the Browser embedding tests separately exercise the real Browser API.

### Combined cold load and disjoint phases

The following paired totals include the load-end check and one promotion.
The final unpaired CLI wall samples varied from 2.138 to 4.103 seconds while
instructions stayed within 0.07%; they are retained as noisy observations.
Fresh alternating controls and candidates give these medians; they do not
establish a universal navigation-latency improvement.

| Paired load | Before instructions / seconds | After instructions / seconds |
| --- | ---: | ---: |
| Actual Full CLI | 14.7954G / 2.1132s | 14.0063G / 1.8680s |
| Quick host probe | 13.5105G / 1.8384s | 12.7281G / 1.6722s |

QuickJS-NG compile-only eval of the identical combined source is **1.5635G / 0.1492s**. No script is run. The reference window excludes context creation, file I/O and disposal, and includes `JS_Eval` with `JS_EVAL_FLAG_COMPILE_ONLY`. It links the repository's rquickjs-sys 0.14.0 fork used by the differential tooling.

Full embedding: independent phase medians, with seconds measured in each phase's own process batch. Phase seconds are not additive.

| Phase | Before instructions / seconds | After instructions / seconds |
| --- | ---: | ---: |
| parse syntax | 3.0306G / 0.5221s | 2.2919G / 0.3489s |
| parse scopes | 0.4455G / 0.1061s | 0.3975G / 0.0651s |
| tier0 whole-script parse/scopes/emission | 0.9516G / 0.1803s | 1.0023G / 0.1944s |
| native | 6.0918G / 0.6097s | 6.0746G / 0.5735s |
| execute | 0.2230G / 0.0322s | 0.2233G / 0.0312s |
| runtime | 0.0560G / 0.0104s | 0.0560G / 0.0106s |
| instantiate | 0.0046G / 0.0010s | 0.0045G / 0.0007s |
| frontend | 8.3904G / 1.4905s | 7.6191G / 1.2328s |
| lazy parse | 0.0001G / 0.0001s | 0.0001G / 0.0001s |

Boa syntax plus scopes: **3.476071G → 2.689384G (-22.63%)**. The oxc aggregate includes the additional compact-facts walk. Its parse/scopes/emission breakdown is retained in the receipt. `lazy parse` is the one promoted function's source-range parse, not a whole-page parse.

Quick embedding: independent phase medians, with seconds measured in each phase's own process batch. Phase seconds are not additive.

| Phase | Before instructions / seconds | After instructions / seconds |
| --- | ---: | ---: |
| parse syntax | 3.0305G / 0.4656s | 2.2920G / 0.3490s |
| parse scopes | 0.4455G / 0.0807s | 0.3971G / 0.0690s |
| tier0 whole-script parse/scopes/emission | 0.9516G / 0.1791s | 1.0023G / 0.2047s |
| native | 4.7800G / 0.4459s | 4.7692G / 0.4670s |
| execute | 0.2812G / 0.0332s | 0.2816G / 0.0350s |
| runtime | 0.0560G / 0.0103s | 0.0560G / 0.0113s |
| instantiate | 0.0045G / 0.0007s | 0.0045G / 0.0007s |
| frontend | 8.3960G / 1.4210s | 7.6200G / 1.3073s |
| lazy parse | 0.0001G / 0.0001s | 0.0001G / 0.0001s |

Boa syntax plus scopes: **3.476089G → 2.689062G (-22.64%)**. The oxc aggregate includes the additional compact-facts walk. Its parse/scopes/emission breakdown is retained in the receipt. `lazy parse` is the one promoted function's source-range parse, not a whole-page parse.

### Independent scripts next to QuickJS

These are compile-only snapshot/cache-key -> compile_lazy_script_snapshot ->
native compilation -> link_lazy_script_unit measurements in a fresh Store.
Fixed runtime/engine creation and empty-realm setup are outside the counters;
metadata serialization/restoration and script execution are also outside.
Before and QuickJS are frozen controls from the initial serial batch on CPU 14;
after is the final guarded batch. The three largest/changed scripts additionally
have paired before/after validation in the receipt. Shared-host wall times vary;
these per-script batches support instruction comparisons, not a stable latency
claim for every row. Each cell is G instructions / seconds, before → after.

Full independent units:

| Script | QuickJS compile-only | Frontend | Native | Link | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| dom-shim.js | 0.0025G / 0.0003s | 0.1202G / 0.0145s → 0.1208G / 0.0180s | 0.2242G / 0.0188s → 0.2242G / 0.0216s | 0.0011G / 0.0002s → 0.0011G / 0.0002s | 0.3454G / 0.0359s → 0.3459G / 0.0404s |
| base.js | 1.5879G / 0.1403s | 9.3866G / 1.8099s → 8.6735G / 2.1349s | 6.4119G / 0.6129s → 6.4120G / 0.6641s | 0.1099G / 0.0154s → 0.1099G / 0.0170s | 15.9105G / 2.4141s → 15.2013G / 2.9277s |
| inline0.js | 0.1370G / 0.0064s | 0.1629G / 0.0168s → 0.1630G / 0.0178s | 0.0361G / 0.0042s → 0.0361G / 0.0042s | 0.0027G / 0.0004s → 0.0026G / 0.0004s | 0.2018G / 0.0211s → 0.2018G / 0.0225s |
| inline1.js | 0.0369G / 0.0017s | 0.0635G / 0.0085s → 0.0634G / 0.0089s | 0.0098G / 0.0014s → 0.0098G / 0.0014s | 0.0002G / 0.0001s → 0.0002G / 0.0001s | 0.0735G / 0.0099s → 0.0734G / 0.0107s |
| inline2.js | 0.0048G / 0.0003s | 0.0534G / 0.0074s → 0.0533G / 0.0080s | 0.0081G / 0.0012s → 0.0081G / 0.0012s | 0.0006G / 0.0001s → 0.0006G / 0.0001s | 0.0620G / 0.0086s → 0.0620G / 0.0095s |
| intersection-observer.min.js | 0.0032G / 0.0003s | 0.0700G / 0.0106s → 0.0663G / 0.0101s | 0.0258G / 0.0031s → 0.0258G / 0.0031s | 0.0003G / 0.0001s → 0.0003G / 0.0001s | 0.0960G / 0.0134s → 0.0924G / 0.0126s |
| network.js | 0.0091G / 0.0009s | 0.1203G / 0.0155s → 0.1117G / 0.0145s | 0.1581G / 0.0157s → 0.1582G / 0.0152s | 0.0008G / 0.0002s → 0.0008G / 0.0002s | 0.2792G / 0.0306s → 0.2706G / 0.0297s |
| scheduler.js | 0.0051G / 0.0006s | 0.0856G / 0.0120s → 0.0789G / 0.0111s | 0.0581G / 0.0064s → 0.0580G / 0.0062s | 0.0005G / 0.0001s → 0.0005G / 0.0001s | 0.1441G / 0.0183s → 0.1374G / 0.0173s |
| spf.js | 0.0254G / 0.0024s | 0.2477G / 0.0294s → 0.2253G / 0.0262s | 0.3986G / 0.0372s → 0.3984G / 0.0371s | 0.0020G / 0.0004s → 0.0020G / 0.0003s | 0.6484G / 0.0673s → 0.6260G / 0.0637s |
| web-animations-next-lite.min.js | 0.0353G / 0.0030s | 0.2600G / 0.0311s → 0.2380G / 0.0276s | 0.3889G / 0.0331s → 0.3889G / 0.0333s | 0.0021G / 0.0004s → 0.0020G / 0.0004s | 0.6512G / 0.0653s → 0.6292G / 0.0618s |
| webcomponents-sd.js | 0.0458G / 0.0042s | 0.3463G / 0.0421s → 0.2981G / 0.0337s | 0.2616G / 0.0254s → 0.2616G / 0.0241s | 0.0030G / 0.0005s → 0.0030G / 0.0005s | 0.6109G / 0.0671s → 0.5630G / 0.0573s |

Quick independent units:

| Script | QuickJS compile-only | Frontend | Native | Link | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| dom-shim.js | 0.0025G / 0.0003s | 0.1201G / 0.0144s → 0.1207G / 0.0153s | 0.2018G / 0.0164s → 0.2017G / 0.0202s | 0.0011G / 0.0002s → 0.0010G / 0.0003s | 0.3231G / 0.0316s → 0.3235G / 0.0328s |
| base.js | 1.5879G / 0.1403s | 9.3897G / 1.5405s → 8.6762G / 1.7454s | 5.0462G / 0.4412s → 5.0464G / 0.4701s | 0.1099G / 0.0152s → 0.1099G / 0.0180s | 14.5462G / 1.9942s → 13.8297G / 2.3033s |
| inline0.js | 0.1370G / 0.0064s | 0.1629G / 0.0169s → 0.1630G / 0.0175s | 0.0249G / 0.0027s → 0.0248G / 0.0028s | 0.0026G / 0.0004s → 0.0026G / 0.0004s | 0.1905G / 0.0201s → 0.1905G / 0.0208s |
| inline1.js | 0.0369G / 0.0017s | 0.0635G / 0.0083s → 0.0633G / 0.0092s | 0.0076G / 0.0010s → 0.0076G / 0.0011s | 0.0002G / 0.0001s → 0.0002G / 0.0001s | 0.0713G / 0.0095s → 0.0712G / 0.0103s |
| inline2.js | 0.0048G / 0.0003s | 0.0533G / 0.0076s → 0.0533G / 0.0081s | 0.0065G / 0.0010s → 0.0065G / 0.0009s | 0.0006G / 0.0001s → 0.0006G / 0.0001s | 0.0605G / 0.0085s → 0.0604G / 0.0091s |
| intersection-observer.min.js | 0.0032G / 0.0003s | 0.0700G / 0.0101s → 0.0662G / 0.0097s | 0.0201G / 0.0024s → 0.0201G / 0.0024s | 0.0003G / 0.0001s → 0.0003G / 0.0001s | 0.0903G / 0.0126s → 0.0867G / 0.0119s |
| network.js | 0.0091G / 0.0009s | 0.1204G / 0.0151s → 0.1118G / 0.0144s | 0.1033G / 0.0104s → 0.1033G / 0.0104s | 0.0008G / 0.0002s → 0.0008G / 0.0002s | 0.2244G / 0.0263s → 0.2158G / 0.0251s |
| scheduler.js | 0.0051G / 0.0006s | 0.0855G / 0.0115s → 0.0789G / 0.0106s | 0.0399G / 0.0044s → 0.0399G / 0.0044s | 0.0005G / 0.0001s → 0.0005G / 0.0001s | 0.1259G / 0.0161s → 0.1193G / 0.0153s |
| spf.js | 0.0254G / 0.0024s | 0.2477G / 0.0291s → 0.2256G / 0.0268s | 0.2610G / 0.0252s → 0.2610G / 0.0253s | 0.0020G / 0.0004s → 0.0020G / 0.0004s | 0.5109G / 0.0550s → 0.4887G / 0.0517s |
| web-animations-next-lite.min.js | 0.0353G / 0.0030s | 0.2602G / 0.0317s → 0.2379G / 0.0291s | 0.2606G / 0.0233s → 0.2606G / 0.0236s | 0.0020G / 0.0004s → 0.0020G / 0.0003s | 0.5229G / 0.0547s → 0.5007G / 0.0528s |
| webcomponents-sd.js | 0.0458G / 0.0042s | 0.3462G / 0.0442s → 0.2983G / 0.0327s | 0.1771G / 0.0171s → 0.1771G / 0.0167s | 0.0030G / 0.0005s → 0.0030G / 0.0005s | 0.5264G / 0.0622s → 0.4784G / 0.0504s |

The rejected first implementation increases inline0 preparation by about 10%
and inline2 by about 8%. Isolated inline0 windows attribute 16.275M instructions
to the added summary/index walk and another 3.33M to the repeated name-prefix
sort. Inline2 combines a large bulk string with a small instruction stream.
Source-coverage and bytecode-density guards, plus skipping the empty hidden-name
sort, restore both totals to within 0.1% of their paired controls. The precursor
and the interrupted intermediate gate are retained, and are not claimed as final
gate passes. These guards keep the original parser, not native execution: the
source functions still receive the existing bytecode selection.

### Native promotion, code and memory

Before background base load has one request per repeat: median worker **16.712 ms**, page-thread enqueue/snapshot/install **1.422 ms**. After background base load has one request per repeat: median worker **17.291 ms**, page-thread enqueue/snapshot/install **1.631 ms**. The native worker already reparsed the original function range before this
change; skipping the leaf's preparation parse removes duplicate work without
adding a new worker parse. The source-range parser costs about 0.091M instructions
and 0.09 ms for this small load-time promotion. This is not a large-function
promotion measurement, and active frames still have no OSR.

The actual-source census still has **15,451 base.js functions, all 15,451 interpreted initially**, zero initially native source functions, and one source promotion through load. The combined source elides **3,045 ordinary leaf bodies / 643,623 interior bytes** from Boa. Summary vector/string capacity is **2,088,436 bytes**, excluding allocator overhead, temporary sets and the separate shell/index/proof tables.

| Initial unit footprint | Before Full | After Full | Before quick | After quick |
| --- | ---: | ---: | ---: | ---: |
| Native function bodies | 2,234 | 2,232 | 2,234 | 2,232 |
| Native body bytes | 1,285,653 | 1,281,119 | 1,467,146 | 1,464,644 |
| Wasm code bytes | 307,407 | 306,557 | 307,407 | 306,557 |
| Native text bytes | 1,552,384 | 1,548,288 | 1,736,704 | 1,736,704 |
| Serialized bytes | 12,742,424 | 12,738,248 | 13,037,768 | 13,037,680 |
| Unit Wasm bytes | 10,616,747 | 10,615,735 | 10,616,747 | 10,615,735 |

No native generation pass changes here. Every native name-family count stays
the same except the existing class recipe outliner, which coalesces 10 shared
recipe bodies into 8; the class/creation site families remain present. The
remaining native code is still the separate no-native lane's work. Serialized
images, Wasm/data and guest linear copies overlap and are not additive RSS.

Actual 64-bit layouts are Summary 128, Catalog 344, Body 400 and Program 184
bytes. Body/Program, runtime Function/Scope/frame layouts and shared runtime code
receive no new fields. DynamicState remains 712 bytes in the test build and
EmbeddingState 160. The proof/name tables die with preparation; incomplete
packets are released before the one permitted retry. Source and existing native
unit/data pins retain their Store/host-cache lifetimes. The new shell is bounded
by source length, and the summary/proof tables by source functions/names.

The quick background probe's mixed compile/load peak RSS changes from
**399.33–399.78 MiB** to
**361.78–362.11 MiB**.
Separate phase diagnostics end Boa syntax at 306 → 261 MiB RSS (308 → 263
MiB phase peak); the oxc aggregate ends at 136 → 139 MiB. Those isolated phase
observations are instrumented and are not substituted for the ordinary counter
windows. This establishes lower mixed compiler/load memory in these runs,
not lower steady guest heap. Source/request copies, bytecode/property cells,
compiler/name caches and native/data retention remain existing costs.

### Correctness and remaining work

The guarded shipping off/2 and unoptimized-2 selection each passes **3,656/3,656
variants across 2,044 files**, with identical passing sets and zero losses.
Passing-set SHA-256: `86589abfe5724981db690498f5e1bdc3314b2900442fd2905bc3092d9796254b`. Shipping reports were recorded only with `test262-progress.py record`.

Linked corpus at inf: **694/694** across shipping and unoptimized options, 4,808,408 entries, 0 compilations, zero failures and empty register windows.

Linked corpus at 2: **694/694** across shipping and unoptimized options, 6,829 entries, 3,215 compilations, zero failures and empty register windows.

All ten non-ignored script-unit embedding tests, both threaded background tests,
three preparation proofs, six ordinary whole-module fixture cases and six
selected independent-unit cases at 2 pass. The new boundary fixture also passes
0 and infinity in both options, including captures across parent/child tier-up,
arguments aliases, strict receivers, new.target, Unicode spans/toString, class
context fallbacks and nested concise arrows sharing an end with a returned
ordinary function. The prior compiler reproduces an assertion panic on that
last fixture; matching the complete `(start, end)` range fixes it. The expanded
selection includes `language/expressions/arrow-function`. All seven default-off minimal/Zoo Wasm files remain
byte-identical; the release perf gate is skipped under the user's waiver.

| Guarded warmed Zoo, setup-subtracted, three warmups and three repeats | Instructions vs eager |
| --- | ---: |
| raytrace | -0.2703% |
| richards | +4.4085% |
| navier-stokes | +0.0370% |
| deltablue | +2.2625% |
| splay | +1.0867% |
| crypto | +0.0237% |

The range-fixed build reran all six Zoo workloads. All timed windows have zero
interpreter entries and zero compilations;
the 5% instruction gate passes. The final off/0/infinity/2 full Test262 matrix
remains the separate integration gate before main, per the user's checkpoint
rule.

This is a partial checkpoint. Preparation still spends about 2.69G instructions
in the Boa shell and about 4.77G in quick native compilation. Next, extend
oxc-owned facts to method/arrow identities, lexical class/private contexts and
native island boundaries, then replace pointer-keyed Boa selection and the
remaining shell with a direct oxc catalog/Scope plan. Parse only the smallest
required native enclosing range against that fixed layout. The measured
~1.00G oxc pipeline versus ~1.56G QuickJS combined compile-only work supports
that direction; it is not a prediction of a fully working frontend's total
latency. Native removal stays with the other lane. Keep source diagnostics,
reflection, aliases, mapped arguments, eval/with and class initialization on the
correct general fallback while extending coverage. Stop here for this checkpoint.


## Reproduction and next-session handoff

Build through `scripts/agent-cargo.sh`; release passthroughs must hold a host
build slot, as in `docs/agent-workflow.md`. The QuickJS reference is the small
standalone crate `bench/tier0/qjs-compile`; build it through the same wrapper
with `--manifest-path`, `--release --offline` and an in-worktree `--target-dir`.
The main tools are:

```sh
# Source-cold combined phase windows; choose cli or bowser.
python3 bench/tier0/load-cost.py --probe AFTER/tier0_load_cost \
  --source target/tier0-lazy-parse/page.js --work target/repeat-phases \
  --cpu 14 --repetitions 3 --config bowser --shared-engines
# Complete fresh before/after independent-unit and QuickJS comparison.
python3 bench/tier0/prepare-measure.py --reference BEFORE/tier0_prepare \
  --candidate AFTER/tier0_prepare --quickjs QJS/tier0-qjs-compile \
  --work target/repeat-independent --cpu 14 --repetitions 3 \
  /data/ferro-agents/bench/youtube/*.js
# Current targeted conformance selection, compared with an off run.
FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 FERROSCRIPT_TIER_THRESHOLD=2 \
  scripts/agent-test262.sh --paths-from bench/tier0/lazy-parse-test262-paths.txt
```

Runtime/compiler entry points are `Catalog::prepare`, `parse_tiered_scripts`,
`prepare::Summary`, `compile_unit_inner`, and the Script-only prepared branch of
`compile_dynamic_tracked_inner`. The normal catalog parser remains available
without summary construction, and both late-fallback paths release incomplete
compiler packets before reparse. Preserve the complete-range match through
concise arrows when extending kinds. The ordinary leaf proofs intentionally
assert actual elision and absence of a whole-source retry; the payload proofs
assert parser fallback while bytecode selection remains enabled.

The next architectural work is direct oxc-owned selection/context metadata,
including constructor and private-name environments, native-island capture
layouts and method/arrow identity. Keep this separate from removing initial
native code. The current leaf mask is an incremental bridge whose whole-source
scan explains the density guards; it is not the final oxc-only frontend.

## Native-frontier continuation, 2026-11-05

This continuation starts from `daed6f5a`, merges no-native integration `f9028554`
and eval integration `f3935df4`, followed by `232f6e2f` and Test262 trunk
merge `670a2d07` before the final combined gates. Production is `8df555c8`. The measurement control is an archived
`f9028554` source tree inside this worktree; no other worktree or Bowser source
is read or changed. Tiering remains opt-in. Positive-tier program identity is
`tier0-oxc-native-frontiers-v43`; ordinary off compilation keeps its
existing path and key.

Selection and lowering now use `(script slot, original Span)` identities rather
than parsed-body addresses. Reconstructed and cloned native fragments can use
the same identities, while equal text in distinct script slots stays distinct.
The existing pointer-keyed type-hint table is unrelated and retains its own AST
lifetime. Ordinary lazy immediately-invoked-function selection also uses spans.

The oxc semantic lifetime records method ranges, simple parameters, ordinary and
arrow headers, own/nested bindings, external references, strictness, canonical
names, and lexical `this`, `new.target`, `super` and private-name witnesses.
Witnesses are compiler metadata: the verification barrier must select every
summary and emit its stub, or discard the preparation packet and retry the
original source. They never execute. Constructor field hooks, private-name
environments and lexical arrow cells still come from the enclosing native class
context, and bytecode/native captures use the existing immutable oxc Body Scope
layouts. Native promotion reparses the original function against those layouts.

A factory with a complete tree of simple ordinary/arrow child plans reconstructs
its creation AST directly from the catalog. Other interpreted bodies retain only
the smallest native creation/island ranges: class and object setup, regexp and
tagged-template sites, native/suspending child creation, and any remaining
native statement boundaries. The source renderer copies those ranges once into
compact parser input, preserving their enclosing function/class syntax. Metadata
blocks isolate independent lexical declarations without executing those blocks;
native helper selection borrows the actual interpreter environment. The native
fragments retain their original initialization, ordering and identity behavior.

A sparse source map restores every function/class span and tagged-template
position before scope analysis. It restores scalar columns across non-ASCII,
CRLF and Unicode line separators, with one shared original-source index. Sparse
UTF-8/UTF-16/scalar prefix corrections avoid repeatedly decoding the prefix of
a long minified line. Source descriptors and toString continue using the exact
original source. Parser or scope errors retry original source for its diagnostic.
The existing final selection/stub proof also retains its whole-unit fallback.

Non-simple/rest parameter headers, pattern-helper bodies, field/static/with
subtrees, explicit eager profiles, oxc diagnostics and function instrumentation
retain their general parser path. The small-body and bulk-literal density guards
also remain. Native fragments are parsed together in their lexical scaffolding;
this is not a parser/arena per island. Boa still analyzes compact metadata and
native fragments. This checkpoint is not a claim of an entirely Boa-free frontend
or of reaching the approximately 1 G-instruction oxc-only preparation target.

The added regression is `tests/js/tier0-lazy-context.js` with exact stdout. It
covers named self-bindings, methods/accessors/computed names, constructors,
private and super contexts, lexical arguments/new.target, old closures across
promotion, Unicode reflection, native lexical-class fragments and stable template
sites. Focused preparation proofs run both compiler configurations at 0, 2 and
infinity and reject any whole-source retry. A sparse-position proof also covers
CRLF and both Unicode line separators. A fifth proof compares the original and
prepared arrows' this/new.target/super/private flags. Private and super witnesses
use a null operand so they do not invent a syntactic `this` use. The regression
also reads another object's private field before `super()`, then crosses
constructor tier-up; a private-only arrow must not acquire an unnecessary derived
receiver cell.

All new maps, sets, headers, fragment ranges, source-map anchors and synthetic
ASTs are preparation-local and bounded by source/functions/names. Facts walks
borrow unique names until materialization rather than allocate a String on every
identifier occurrence. Metadata vectors reserve their final sizes; method range
recovery uses one compact end index, with exact range lookup for other functions.
The original source index is reused through restoration. No runtime Function,
Scope, interpreter frame or Program field, queue, request root, host crossing or
per-call allocation is added. Native code and shared runtime changes in this
continuation belong to the merged no-native/eval lanes. Detailed measurements,
checks, remaining costs and the final source receipt follow below.

### Frozen native-frontier measurements

Source `8df555c8`; three fresh processes per phase/script, CPU 2, one compiler and Rayon thread. Only runtime/fixed engines are cached. Each cell is instructions / seconds. Phase windows are independent and seconds are not additive. Wall times are shared-host observations.

| Load | Before | After |
| --- | ---: | ---: |
| Full CLI | 8.7674G / 1.7289s | 7.1526G / 1.2165s |
| Quick embedding | 8.6093G / 1.3203s | 6.9884G / 1.1319s |

QuickJS-NG combined compile-only: **1.5635G / 0.1412s**. No execution; context creation, file I/O and disposal are outside its window.


cli embedding:

| Phase | Before | After |
| --- | ---: | ---: |
| parse syntax | 2.2894G / 0.3403s | 0.7212G / 0.1072s |
| parse scopes | 0.3965G / 0.0628s | 0.2823G / 0.0410s |
| tier0 whole-script parse/scopes/emission | 1.0268G / 0.1842s | 1.2195G / 0.2336s |
| frontend | 7.1457G / 1.6220s | 5.5306G / 0.9345s |
| native | 1.2991G / 0.1253s | 1.2956G / 0.1218s |
| execute | 0.2353G / 0.0337s | 0.2351G / 0.0337s |
| runtime | 0.0585G / 0.0109s | 0.0586G / 0.0106s |
| instantiate | 0.0033G / 0.0006s | 0.0033G / 0.0006s |
| tier0 native shell | 0.0163G / 0.0009s | 0.0161G / 0.0034s |
| tier0 source positions | 0.0000G / 0.0000s | 0.0995G / 0.0086s |
| tier0 binding summaries | 0.1049G / 0.0146s | 0.1307G / 0.0251s |
| tier0 Boa fallback | 0.0000G / 0.0000s | 0.0000G / 0.0000s |
| lazy parse | 0.0001G / 0.0001s | 0.0001G / 0.0001s |

bowser embedding:

| Phase | Before | After |
| --- | ---: | ---: |
| parse syntax | 2.2892G / 0.3237s | 0.7219G / 0.1102s |
| parse scopes | 0.3962G / 0.0628s | 0.2822G / 0.0428s |
| tier0 whole-script parse/scopes/emission | 1.0268G / 0.1862s | 1.2196G / 0.2363s |
| frontend | 7.1439G / 1.2523s | 5.5344G / 0.9658s |
| native | 1.1064G / 0.0978s | 1.1007G / 0.0985s |
| execute | 0.2998G / 0.0326s | 0.2928G / 0.0355s |
| runtime | 0.0585G / 0.0110s | 0.0586G / 0.0126s |
| instantiate | 0.0033G / 0.0006s | 0.0033G / 0.0006s |
| tier0 native shell | 0.0163G / 0.0010s | 0.0161G / 0.0033s |
| tier0 source positions | 0.0000G / 0.0000s | 0.0995G / 0.0088s |
| tier0 binding summaries | 0.1049G / 0.0222s | 0.1307G / 0.0260s |
| tier0 Boa fallback | 0.0000G / 0.0000s | 0.0000G / 0.0000s |
| lazy parse | 0.0001G / 0.0001s | 0.0001G / 0.0001s |

cli independent API units (compile/link only):

| Script | QuickJS | Frontend, before → after | Native, before → after | Link, before → after | Total, before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js | 1.5879G / 0.1461s | 7.9244G / 2.2039s → 6.3800G / 1.4627s | 1.1550G / 0.1212s → 1.1549G / 0.1067s | 0.1030G / 0.0191s → 0.1027G / 0.0188s | 9.1879G / 2.2287s → 7.6399G / 1.6138s |
| dom-shim.js | 0.0025G / 0.0003s | 0.1216G / 0.0238s → 0.1224G / 0.0238s | 0.2103G / 0.0204s → 0.2103G / 0.0183s | 0.0010G / 0.0003s → 0.0010G / 0.0002s | 0.3328G / 0.0380s → 0.3337G / 0.0524s |
| inline0.js | 0.1370G / 0.0068s | 0.1650G / 0.0279s → 0.1679G / 0.0261s | 0.0213G / 0.0029s → 0.0214G / 0.0031s | 0.0026G / 0.0005s → 0.0026G / 0.0010s | 0.1889G / 0.0259s → 0.1918G / 0.0345s |
| inline1.js | 0.0369G / 0.0017s | 0.0659G / 0.0152s → 0.0664G / 0.0141s | 0.0099G / 0.0017s → 0.0099G / 0.0022s | 0.0002G / 0.0002s → 0.0002G / 0.0002s | 0.0759G / 0.0134s → 0.0766G / 0.0176s |
| inline2.js | 0.0048G / 0.0003s | 0.0557G / 0.0111s → 0.0560G / 0.0113s | 0.0081G / 0.0019s → 0.0082G / 0.0017s | 0.0006G / 0.0002s → 0.0006G / 0.0002s | 0.0644G / 0.0164s → 0.0648G / 0.0162s |
| intersection-observer.min.js | 0.0032G / 0.0004s | 0.0686G / 0.0123s → 0.0670G / 0.0185s | 0.0252G / 0.0046s → 0.0253G / 0.0034s | 0.0003G / 0.0001s → 0.0003G / 0.0001s | 0.0941G / 0.0167s → 0.0926G / 0.0191s |
| network.js | 0.0091G / 0.0010s | 0.0954G / 0.0207s → 0.0907G / 0.0177s | 0.0299G / 0.0040s → 0.0301G / 0.0069s | 0.0006G / 0.0002s → 0.0006G / 0.0002s | 0.1260G / 0.0237s → 0.1213G / 0.0249s |
| scheduler.js | 0.0051G / 0.0006s | 0.0752G / 0.0174s → 0.0731G / 0.0154s | 0.0086G / 0.0016s → 0.0087G / 0.0017s | 0.0004G / 0.0002s → 0.0004G / 0.0001s | 0.0842G / 0.0207s → 0.0822G / 0.0195s |
| spf.js | 0.0254G / 0.0025s | 0.1769G / 0.0353s → 0.1640G / 0.0304s | 0.0342G / 0.0046s → 0.0343G / 0.0043s | 0.0017G / 0.0005s → 0.0017G / 0.0003s | 0.2127G / 0.0423s → 0.1999G / 0.0365s |
| web-animations-next-lite.min.js | 0.0353G / 0.0032s | 0.2085G / 0.0414s → 0.1831G / 0.0354s | 0.1008G / 0.0103s → 0.1009G / 0.0116s | 0.0018G / 0.0005s → 0.0018G / 0.0004s | 0.3113G / 0.0560s → 0.2854G / 0.0584s |
| webcomponents-sd.js | 0.0458G / 0.0071s | 0.2723G / 0.0408s → 0.2484G / 0.0383s | 0.0847G / 0.0091s → 0.0847G / 0.0139s | 0.0028G / 0.0006s → 0.0028G / 0.0005s | 0.3600G / 0.0465s → 0.3358G / 0.0552s |

bowser independent API units (compile/link only):

| Script | QuickJS | Frontend, before → after | Native, before → after | Link, before → after | Total, before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| base.js | 1.5879G / 0.1461s | 7.9301G / 1.7176s → 6.3914G / 1.7598s | 0.9610G / 0.0840s → 0.9614G / 0.1083s | 0.1030G / 0.0177s → 0.1027G / 0.0218s | 8.9945G / 1.8643s → 7.4443G / 1.5554s |
| dom-shim.js | 0.0025G / 0.0003s | 0.1216G / 0.0168s → 0.1224G / 0.0240s | 0.1906G / 0.0167s → 0.1906G / 0.0225s | 0.0010G / 0.0002s → 0.0010G / 0.0003s | 0.3132G / 0.0360s → 0.3140G / 0.0449s |
| inline0.js | 0.1370G / 0.0068s | 0.1649G / 0.0281s → 0.1678G / 0.0337s | 0.0135G / 0.0020s → 0.0135G / 0.0020s | 0.0026G / 0.0005s → 0.0026G / 0.0005s | 0.1811G / 0.0265s → 0.1840G / 0.0299s |
| inline1.js | 0.0369G / 0.0017s | 0.0659G / 0.0119s → 0.0664G / 0.0161s | 0.0076G / 0.0014s → 0.0077G / 0.0042s | 0.0002G / 0.0003s → 0.0002G / 0.0002s | 0.0737G / 0.0130s → 0.0743G / 0.0183s |
| inline2.js | 0.0048G / 0.0003s | 0.0557G / 0.0135s → 0.0560G / 0.0159s | 0.0065G / 0.0016s → 0.0066G / 0.0012s | 0.0006G / 0.0002s → 0.0006G / 0.0002s | 0.0629G / 0.0121s → 0.0632G / 0.0118s |
| intersection-observer.min.js | 0.0032G / 0.0004s | 0.0686G / 0.0151s → 0.0670G / 0.0148s | 0.0194G / 0.0035s → 0.0195G / 0.0054s | 0.0003G / 0.0001s → 0.0003G / 0.0002s | 0.0884G / 0.0141s → 0.0869G / 0.0175s |
| network.js | 0.0091G / 0.0010s | 0.0954G / 0.0209s → 0.0907G / 0.0179s | 0.0239G / 0.0031s → 0.0239G / 0.0031s | 0.0006G / 0.0002s → 0.0006G / 0.0002s | 0.1199G / 0.0284s → 0.1151G / 0.0268s |
| scheduler.js | 0.0051G / 0.0006s | 0.0752G / 0.0160s → 0.0731G / 0.0127s | 0.0068G / 0.0016s → 0.0069G / 0.0013s | 0.0004G / 0.0001s → 0.0004G / 0.0001s | 0.0823G / 0.0150s → 0.0803G / 0.0167s |
| spf.js | 0.0254G / 0.0025s | 0.1770G / 0.0335s → 0.1639G / 0.0356s | 0.0276G / 0.0035s → 0.0277G / 0.0062s | 0.0017G / 0.0005s → 0.0017G / 0.0004s | 0.2064G / 0.0423s → 0.1933G / 0.0391s |
| web-animations-next-lite.min.js | 0.0353G / 0.0032s | 0.2086G / 0.0419s → 0.1829G / 0.0428s | 0.0862G / 0.0121s → 0.0863G / 0.0139s | 0.0018G / 0.0005s → 0.0018G / 0.0004s | 0.2968G / 0.0546s → 0.2712G / 0.0530s |
| webcomponents-sd.js | 0.0458G / 0.0071s | 0.2726G / 0.0380s → 0.2482G / 0.0443s | 0.0731G / 0.0089s → 0.0732G / 0.0074s | 0.0028G / 0.0007s → 0.0028G / 0.0005s | 0.3486G / 0.0452s → 0.3242G / 0.0509s |

Final warmed Zoo, setup-subtracted, three warmups and three repeats:

| Workload | Instruction change |
| --- | ---: |
| raytrace | -0.2413% |
| richards | +4.4094% |
| navier-stokes | +0.0371% |
| deltablue | +2.3733% |
| splay | +1.0864% |
| crypto | +0.0292% |

### Measured costs, memory and remaining work

cli Boa syntax/scopes: **2.6859 G → 1.0035 G (-62.64%)**.
bowser Boa syntax/scopes: **2.6854 G → 1.0041 G (-62.61%)**.

The oxc aggregate rises **1.0268 → 1.2195 G**, including facts/frontier construction. Other frontend work still costs approximately **3.308 G** by subtraction: selection, lowering, passes, placement and metadata encoding remain. Full native compilation remains about **1.296 G**. These phase differences establish where the remaining work is; they do not predict a finished oxc-only frontend's latency.

The combined source keeps **15,602/15,602 functions interpreted initially**, with zero source-function fallback categories and one source promotion through load. Boa elides **3,077 → 9,067 bodies**, **649,163 → 2,169,095 original bytes**. Native ranges/header text are excluded from the final elided-byte count. Summary vector/string capacity grows **2,104,871 → 9,471,629 bytes**, excluding allocator/set-node/AST overhead. More compact facts trade preparation memory for fewer expression AST nodes.

| Initial combined unit | Before Full | After Full | Before quick | After quick |
| --- | ---: | ---: | ---: | ---: |
| Native functions | 390 | 390 | 390 | 390 |
| Native body bytes | 251,740 | 253,054 | 307,572 | 308,602 |
| Wasm code bytes | 66,368 | 66,587 | 66,368 | 66,587 |
| Native text bytes | 344,064 | 344,064 | 405,504 | 405,504 |
| Serialized bytes | 11,307,352 | 11,307,208 | 11,385,248 | 11,385,112 |
| Wasm data bytes | 10,758,156 | 10,758,044 | 10,758,156 | 10,758,044 |
| Unit Wasm bytes | 10,894,408 | 10,894,091 | 10,894,408 | 10,894,091 |

Ordinary source-cold Full CLI peak RSS changes **308.22–318.00 → 288.80–295.26 MiB** across three processes. This is mixed compilation/load memory. No steady guest-heap or incremental guest linear-capacity saving is claimed. Wasm data, serialized images and Store copies overlap and must not be added as independent resident allocations. Native bodies grow slightly while text reservation stays constant; this lane does not claim native-code elimination.

Measured 64-bit host layouts: Summary 264, Catalog 344, Body 400, Program 184, BodyKey 20, SourceIndex 64 and WasmTranslator 3,040 bytes. Catalog/Body/Program and runtime Function/Scope/frame fields are unchanged. The compiler key replaces an 8-byte address; the translator has a script-slot field. DynamicState is 720 bytes in the test build, EmbeddingState 160; incoming eval lifecycle changes are separate from this lane. The compiler-local maps/source indexes/facts die during preparation. Existing source pins, interpreter/data/code buffers, caches and native images keep their established bounded lifetimes.

Small-script benefits are not uniform: quick inline0 preparation is **+1.62% instructions** (0.1811 → 0.1840 G). Sparse scripts can still build facts before the coverage guard discards them. The final cheap-literal rejection avoids a facts walk when no native islands require range discovery; staging all facts until coverage/selection is known remains a measured next step. Tiny script times varied between batches, so their instruction counts carry the comparison.

Final Test262: shipping off and 2 both pass **28,576/28,604 variants across 14,819 files**, with identical passing-set SHA-256 `b3501e35f5ad1eefe71ffe26974be5f6a4c46d805bb943774e8e1be501be1bee`. The same 24 runtime failures and four unsupported compiler variants remain.

Final linked corpus: **710/710 at infinity** in both compiler configurations, 4,809,611 entries / zero compilations; **710/710 at 2**, 7,432 entries / 3,338 compilations, zero failures and empty register windows. All ten non-ignored independent/script-unit tests, three background-module tests (including both threaded tests), five preparation proofs and both ordinary whole-module fixture variants pass.


### Validation and interpretation

The final source remains opt-in. The JS corpus runs at infinity and 2 in both
compiler configurations, with exact stdout and empty register windows. The
script-unit tests include `tests/js/tier0-linked-units.js`, independent/restored
units, Browser linking and background promotion. Both threaded background tests
and both ordinary whole-module variants of the new regression also pass. The
five preparation proofs exercise 0/2/infinity, original binding facts, sparse
Unicode positions, precise arrow lexical flags and absence of a whole-source
retry. The expanded full shipping off/0/infinity/2 Test262 matrix remains the
integration gate before main under the user's checkpoint rule.

Off and threshold 2 have no lost passing variants across the selected function,
arrow, arguments, lexical, class/super, template, iteration and suspension
families. Reports were recorded with `scripts/test262-progress.py record`, not
by editing the aggregate ledgers. The initial 28,604-variant threshold-2 job was
rejected because a later Cargo integration-test build replaced its executable.
Its completed rows are retained as an invalid precursor; final jobs use a frozen
CLI. No rejected report is counted as a gate pass.

All seven paired default-off minimal/Zoo Wasm artifacts remain byte-identical to
the archived integration control. The ordinary release perf gate is skipped
under the user's byte-identity waiver. The separate tiering-on Zoo instruction
gate uses three warmups, three repetitions and setup subtraction; every timed
window has zero interpreter entries and compilations. Its worst increase stays
within 5%.

This is a partial architectural checkpoint. Selection still consumes compact
Boa metadata ASTs, and Boa still analyzes native fragments and synthetic binding
facts. Bodies with non-simple/rest parameters, native pattern helpers, small or
literal-heavy bodies and conservative context fallbacks can retain their original
parse. Native recipes still need frontend/native lowering before their late
conversion to runtime data. QuickJS parity and an approximately 1 G-instruction
complete preparation path remain open.

The next step is a direct catalog selection/binding plan carrying canonical name
IDs, function kinds, free references, lexical/private/constructor context and
native boundary IDs, rather than walking synthetic declarations/references again.
The existing oxc Body already owns the runtime Scope layouts; native islands and
promotion must continue compiling against those exact layouts. `BodyKey` now
survives fragment reconstruction. Keep the original diagnostic fallback and the
selection/stub proof until the direct plan covers every supported context.
Removing native ASTs for setup records requires coordination with the no-native
lane's earlier recipe/data placement, without inventing another runtime wrapper.

### Reproduction and next-session handoff

Production entry points are `tier0::Catalog::prepare`, `tier0::prepare::Summary`,
`script_frontend::parse_tiered_scripts`, `lazy::Select::consider`,
`jawsm::lazy::BodyKey` / `translate_lazy_stub`, and the prepared branches of
`units::compile_unit_inner` and `compile_dynamic_tracked_inner`. The source
renderer keeps native boundaries in enclosing syntax; `Summary::body` moves
those native AST nodes into the metadata packet and synthesizes complete simple
child trees directly. `Shell::restore_positions` returns the one sparse original
index reused by restoration. Current name/range tables die during preparation.

Scratch, frozen binaries, controls, failed build attempts, rejected conformance
precursors and raw repeats stay under `target/lazy-parse2/`. The archived control
is `before-src` at `f9028554`. Build only with `scripts/agent-cargo.sh`. Release
probes use its `rustc --release` passthrough under a build slot through the small
in-worktree `build-driver` launcher, which inherits the wrapper's normal compiler
environment; no caller changes `RUSTC_WRAPPER` or `CARGO_TARGET_DIR`. Both measured
sides use release optimization, thin LTO and `CARGO_INCREMENTAL=0`. A first
archived-source/current-source build reused stale dependency outputs and was
rejected; the selected release dependencies were rebuilt before measurement.

The `measure-merged.sh`, `merged-report.py`, `identity-merged.py` and
`diagnostics-merged.py` scratch tools retain the exact final commands. They use
CPU 2, excluded from the agent build/test CPU pool. Per-script control samples
come from the same-profile serial control batch; final candidate and QuickJS
samples are source-identical fresh processes on that CPU. Times on the shared
host varied substantially; instruction counts are the primary comparison, and
these are embedding probes rather than measured Bowser navigations.

The [machine-readable receipt](benchmarks/tier0-lazy-frontiers-2026-11-05.json)
and [compressed passing set](benchmarks/tier0-lazy-frontiers-2026-11-05-passing.json.gz)
retain all phase/script counters and times, code footprints, layouts, passing-set
hashes, byte-identity checks, Zoo samples and exact binary provenance. No Bowser
or other worktree is changed and nothing is pushed.

## Direct-catalog continuation (2026-11-05, working receipt)

This continuation starts at checkpoint `15305fea`. Production changes are
`b89642c4`, ASCII indexing `f42d6be6`, lean parameter evidence `5dc9eafc`, and the
native-boundary correction `257ce814`. Integration `15305fea` is an ancestor;
the Test262 trunk merge is `b32a9877` (`dcf3ff59`). The no-native lane was inspected
through `b687df3f`, including its early setup encoder and deferred source/data
placement. This lane leaves that placement and native ASTs alone. Tiering remains
opt-in, with positive-tier program identity `tier0-oxc-direct-selection-v44`.
Default-off identities, embedding APIs and serialized formats are unchanged.

Complete reconstructed summary trees now retain an interned selection plan:
own declarations, conservative free-reference evidence, canonical names and
source child identities. Simple parameters must belong to the root binding set;
that guard lets selection reuse the declaration evidence without allocating a
second parameter-ID vector. Selection reuses its sorted identifier vector for
the final captures, avoiding repeated eligibility/name/declaration walks, three
per-function hash tables and another sort. Parents with native fragments read a
planned child's identifiers without revisiting its synthetic statements. Native
boundaries keep their existing island IDs, and constructors keep their existing
kind/initializer proof. Unsupported headers and fragment trees retain general
AST selection. The original diagnostic fallback and selection/stub proof remain.

Ordinary reference witnesses can be omitted only when native binding analysis
still has the evidence it needs. The oxc facts now retain each resolved capture's
binding-owner Scope ID. A capture owned by a verified summarized function uses
that Body's existing immutable layouts. Native function owners keep their Boa
reference witnesses; block/class captures and class self-names stay conservative.
Arguments, this, new.target, super and private-name witnesses retain their
existing native context behavior. Native islands and promotion still compile
against exactly the layouts the oxc Body owns; this change invents no layouts.

The first broad conformance run exposed four losses in the strict/sloppy variants
of `language/block-scope/shadowing/{dynamic-lookup-from-closure,lookup-from-closure}.js`.
Removing all ordinary references made Boa mark a native ancestor's captured
function-body let/const bindings local, allowing their keys to be renamed while
the interpreter used the original names. Candidate/free-name equivalence alone
did not prove that escape behavior. Those two full pre-correction reports and
an outdated-CLI rerun are rejected, not gate passes. The corrected frozen CLI
passes all 30 variants in the shadowing directory. The new exact-output
`tests/js/tier0-native-binding-witness.js` covers strict/sloppy native parents,
old closures, an interpreted middle function and class self-names; it also runs
through the independent-unit API. The complete final comparisons are recorded
below when finished.

A source-coverage upper bound now precedes preparation-facts construction. Cheap
header and literal-density checks must precede that bound: a large literal IIFE
would otherwise mask sparse callbacks. Such scripts keep the original parser
and bytecode selection without building discarded facts. The phase checks showed
that inline0's residual regression was primarily the source-position index,
rather than facts. ASCII scripts now scan byte line terminators without Unicode
accounting; CRLF, lone CR and empty lines have an explicit regression. Restoration
passes its owned sparse index to selection instead of scanning the source again.
Unicode/scalar/UTF-16 correction behavior remains on the general path.

This is a partial direct-catalog checkpoint. Binding declarations, child headers
and lexical/native context still have synthetic ASTs; native fragments still
need Boa. The selector retains its conservative child-local name evidence.
General native lowering, passes and metadata placement are not eliminated here.
Pending AST borrows, strings, plans, capture-owner maps and source indexes are
preparation-local and bounded by functions and each body's unique names, including
repeated evidence for ancestors. Filtered vectors can retain capacity until their
preparation stage ends. Large final capture vectors shed disproportionate scratch
capacity. No runtime wrapper, Function/Scope/frame field, queue, cache, root or
host/Wasm crossing is added. Resident-memory effects require the measurements;
fewer AST nodes or allocations alone are not an RSS claim.

Final phase/script tables, conformance receipts, layout/code counts and remaining
costs will replace this working receipt before the checkpoint. Scratch stays in
`target/lazy-parse3/`; no Bowser or other worktree is changed and nothing is pushed.
