# Runtime allocation and shapes lane

## Current session

Merge 7c84daa1 resolves runtime-perf.md by preserving both lanes’ evidence.
Substring bulk-copy threshold 16 -> 4: RegExp -0.4265%, 20-case aggregate
-0.00964%; focused 5/8/16-unit slices -5.78/-11.96/-24.92%. Runtime/code
sizes and allocation counts unchanged. CLI linked/tiered regressions pass;
Cargo run queued behind shared unit slots. Artifacts: alloc-current-baseline,
alloc-substring-bulk and alloc-substring-bulk-probes in target/runtime-loop-work.

Small slices now share their one-byte backing only within the same physical
allocation bucket. 10k held matches remove 10k allocations / 240–320k live bytes;
100k held matches save 4.1–6.4% instructions, nonmatches add 0.1–0.2%. Matrix
+0.00249%, native size unchanged, raw Wasm +41 B. Six encode-checked threshold-2
cases pass; iteration RSS rises despite lower faults, so no process RSS win is
claimed. Artifacts: alloc-small-slices, alloc-small-slice-{probes,census}.

Interned names reuse strings within the exact-copy allocation bucket. At 10k
held objects: six-unit keys save 20k allocations / 560k live bytes; 71-unit
views save 20k / 1.2M. Matrix -0.00096%; native size unchanged. Five repeats:
71-unit ASCII -0.25%, wide +2.35%; 127-unit wide -16.64%. Matching faults
-28–50%; nonmatches +0.3–0.5% instructions. GC host work accounts for the
wide-71 tradeoff; no blanket speed claim. Expanded JS variants and six
independent inf cases pass. Artifacts: alloc-intern-{padding,long-probes,repeat,
long-census,census,profiles}.

## Delivered

* 4d2fe2da: initialize small application array literals once after evaluating
  their values; preserve existing capacities and growth.
* 40004c75: reuse the existing empty primitive for empty template results.

Non-spread application literals of 1–16 elements evaluate values in order, then
initialize their backing with array.new_fixed and allocate the wrapper last.
Elisions/spare cells keep the hole marker. Empty/large literals, spreads and the
runtime prelude retain their prior lowering. At most 16 value locals are live
per literal; they are cleared after construction. No cache, extra allocation,
root or host/Wasm crossing is introduced. Lazy-unit identity is v14 for the new
constructor ABI; the helper is registered as scope-safe.

Only the empty branch of fs_template_concat returns the existing flat empty
primitive. It has zero length/start and no owner or rope state. Boxed Strings
remain independent. Bootstrap and other empty constructors are unchanged. Other
empty producers often already return pooled StaticStrings and get no new win.

## Isolated results

Session starts at 9efd0e41. Own runtime-loop builds, runtimes primed untimed,
CPUs 20–29, two exact process counts; 15 Zoo drivers + three PLB kernels + page
and startup. Initial/final: alloc-next-baseline / alloc-empty-templates.

| Workload | Initial G | Final G | Change |
| --- | ---: | ---: | ---: |
| splay | 4.794504 | 4.750276 | -0.922% |
| pdfjs | 3.930178 | 3.928223 | -0.050% |
| regexp | 4.413283 | 4.413274 | -0.000% |
| code-load | 5.760981 | 5.807392 | +0.806% |
| page | 0.450108 | 0.445908 | -0.933% |
| startup | 0.026824 | 0.026854 | +0.114% |

The 20-case aggregate is effectively flat (+0.0017%). Five-count repeats put
Splay -0.92%; page scheduling varies around flat. CodeLoad's +0.81% remains a
small regression; it includes dynamic compilation. No score exception requested.
100,000 ten-element constructions: 171.634 -> 160.330M (-6.59%); with two
appends: 313.421 -> 297.064M (-5.22%). Widths 5–9 improve about 5–7% in these
focused cases; smaller widths have different gains.

Whole-module census: 10,000 held ten-reference arrays keep 46,323 allocations,
25,754 live objects and 1,322,144 live bytes. Splay keeps 5,129,689 allocations /
340,160 live bytes; binarytrees10 keeps 347,191 / 238,920. Bulk initialization
saves stores/checks, not allocations or retained backing bytes.

200,000 empty-template results, five counts per binary, CPU 28:

| Case | Before M instructions | After M | Change |
| --- | ---: | ---: | ---: |
| Construct and discard | 279.013 | 266.549 | -4.47% |
| Keep every result | 506.089 | 316.473 | -37.47% |

Held faults: 5,366 -> 1,931 (-64.0%). At 10,000 held results, allocations fall
46,322 -> 36,322, live objects 15,753 -> 5,753 and live bytes 602,096 ->
282,096: exactly one 32-byte wrapper per result. At 200,000 results GC capacity
falls 14,811,136 -> 4,194,304 bytes; resident GC bytes fall to 3,481,600.
Full collections fall four -> two; minor collections rise six -> 14. The smaller
live set prevents three heap growths; fewer total collections is not claimed.

Peak RSS medians: 34,020 -> 29,780 KiB. Iteration-host code residency differs:
the discard case's RSS rises despite lower faults. Attribute exact live/heap-byte
savings to pooling; keep whole-process RSS separate. Artifacts:
alloc-empty-template-{memory,census}, alloc-template-repeat, alloc-template-census.

## Release, preparation and QuickJS

Runtime Wasm/native text match across iteration/release builds. Representative
Splay, binarytrees and new-regression unit Wasm files also match. Runtime raw
Wasm grows nine bytes; native text stays 8,593,408 bytes; serialized runtime grows
4,320 bytes (+0.035%). The three-file unit check does not claim all native unit
text was compared. Release/main and current top 50 are in runtime-perf.md.

Bowser preparation versus frozen main, three counts, ready runtimes: base
+0.042%, TypeScript +0.028%, startup -0.106%
instructions. These main comparisons include inherited changes; preparation is
flat. Main CLI SHA256 prefix 7093ff1356d68339. See alloc-template-prepare.

Final instruction head-to-head, ready runtimes, three repetitions, CPU 28:

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base | 0.9338 / 1.6175 | 55.3 / 35.0 | 9941 / 8558 |
| typescript | 1.3519 / 2.2924 | 77.0 / 66.2 | 17155 / 16597 |
| page | 1.1532 / 1.6570 | 63.5 / 35.0 | 11311 / 8610 |

The QuickJS RSS/fault goal remains open. Both quiet CPUs stayed leased; final
wall/cycle/Zoo wall scores are unmeasured. Earlier alloc-session-quiet scores
belong to rejected broad pooling. Zlib's long timed samples were stopped; its
fixed-work counts pass through the complete matrix. No wall-speed claim is made.

## Correctness and audit

469 library tests pass (22 ignored) before the template-only change. After it,
four string-pool unit tests and four focused whole-module variants pass.
Earlier eight variants also cover copy ranges and ropes/owners. Regressions
cover elisions, identity, mutation, append/shrink/regrow, expression/exception
order, nested arrays, spread/size fallbacks and generator suspension.
Encode-checked threshold-2 and independent inf corpora each pass six cases after
the final code; threshold 2 compiles ten native bodies. No Test262 was run.
No unbounded retention, extra copy, runtime cache or new root was introduced.
AGENTS check/diff check pass; all scratch remains under target/runtime-loop-work.

## Rejected work and remaining costs

Typed string-copy dispatch saves only 15 native bytes / 0.02% Splay. Smaller
initial reference-array capacities save 4.4% Splay but regress small append cases
8–10%. Reusing the name cache for literal copies adds lookups for little gain.
An opaque ref.i31 in the first bulk prototype regressed PDF.js 5.6%; structured
W::RefI31 fixes it. Broad empty-constructor pooling repeatedly regressed warm
page instructions about 7%; only the template-specific branch is retained.

Strings still copy linear-memory UTF-16 into GC arrays unit by unit. Binarytrees
still allocates one 24-byte two-reference backing per node. Two inline fields
would add eight bytes to Object and remove that backing, an expected net 16-byte
traffic saving per node; a joint property-access/layout design is needed. This
is an allocation estimate, not a resident-memory measurement. Previous measured
shape/string/padding wins remain in git history e1a48f63 and runtime-perf.md.
No merge, rebase, stash, push, protected-file edit or landing signal this session.
