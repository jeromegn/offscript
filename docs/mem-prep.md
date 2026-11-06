# Packed leaf preparation (default off)

Base: `397eeeb4`. Enable on independent tier-0 preparation with
`FERROSCRIPT_PREPARSE_SCRATCH=1`. No serialized-unit format change.

This step removes repeated work from the existing ordinary synchronous leaf
preparser. It does **not** yet implement nested-function or arrow preparsing.

## Implementation and cost model

The scratch parser starts at the body, cloning the already parsed simple
parameter header rather than lexing/parsing that header again. The shared
deferred eligibility scan also collects identifier pointers, static property
names and lexical context. After validation, a linear identifier pass extracts
free read/write facts; there is no second fact-collection AST walk.
Unsupported layouts fail eligibility before a separate semantic pass.

A valid, unsupported leaf transfers a deep clone of its full body into the
main arena, avoiding another grammar parse. Invalid/incomplete parses, children,
classes and attempts exceeding the 32 KiB source window retain eager retry.
Strict-only validation failures transfer the original body and use the outer
checker's actual strictness, preserving sloppy scripts. Regex validation stays on.

Accepted bodies retain packed scope records, not declaration/assignment AST
witnesses. Records contain declaration spans/names/flags, distinct free names
with read/write flags and reference IDs, and this/new.target bits. The outer
semantic builder installs these facts without checking the omitted interior
again. It still checks function headers and resolves references against the
real enclosing scope. The function catalog consumes the same records.
The body AST retains its source range and own-strict directive. First-call
emission still reparses original source. Packet consumers are engine-only;
never execute an omitted AST body directly.

Packets are source ordered; parser rewind truncates packets alongside names
and deferred-body records. Names borrow original source where possible;
escaped identifiers are independently copied into the main arena. Scratch
references never escape: fallback bodies use CloneIn into the main arena.
Packets and their buffers die with preparation. Scratch AST reuse remains
script-local, capped at 2 MiB after an attempt; semantic pooling retains the
existing 64 MiB per-thread budget, two-second idle release and host release API.

Diagnostic accounting includes packed-vector capacity separately from arena
and semantic capacity. Fallback clones retain their main-arena allocation
attribution. Each eligible body still allocates temporary identifier/name
buffers and invokes the semantic builder independently. There is no new
unbounded cache or persistent root.

## Validation

Focused `scratch_summaries` Rust tests cover captures, root bindings, lexical
context, static names, cold early errors, strict-sensitive fallbacks, regex,
private names, escaped identifiers and source-budget fallback.
The JS regression adds parameter/var aliasing, root let/const declarations,
and coalesced read/write free-name uses.

With scratch enabled and `FERROSCRIPT_CHECK_ENCODE=1`, filtered independent
`tier0-preparse` corpus passes at inf and 2, both optimization settings
(four cases each; zero regressions). The inf run reports zero native bodies,
contexts and promotions. Function and arrow Test262 directories pass all
1,426 variants at each optimization setting. The single whole-module JS regression passes both optimization settings.

## Measurement and next step

Release-probe comparison against the saved parent, CPU 10, three alternating
samples per mode; preparation counters and whole-process wait4 RSS/faults.
Two serial runs, six-sample medians combined. [Counters and attribution](benchmarks/mem-prep-packed.json).

| Parent default → candidate scratch | Instructions G | Prep faults | Peak KiB |
| --- | ---: | ---: | ---: |
| base.js | 1.0014 → 1.0721 (+7.1%) | 26,238 → 24,819 (−5.4%) | 139,972 → 134,120 (−4.2%) |
| typescript.js | 1.6156 → 1.7676 (+9.4%) | 38,900 → 36,014 (−7.4%) | 173,456 → 165,062 (−4.8%) |

Process minor faults fall 4.5%/6.4%. Cycles are noisy: second-run scratch
medians are +4.7%/+4.5%; first-run base.js is +43.2%, with default also
22.2% below parent. Do not infer a cycle win from pooled TypeScript samples.
Default instructions move −0.03%/−0.36%; default faults/RSS stay approximately
flat. **The option still misses both targets and must remain off.**

Scratch still accepts 2,984/7,121 functions, covering 467,074/2,301,224 source
bytes on base.js/TypeScript. Main AST use falls 6.1/11.5 MiB, but packed
vectors consume 0.74/1.98 MiB. Semantic capacity falls only 0.18/0.77 MiB.
19.6/21.2 MB of deferred body AST remains materialized. Removing leaf AST
bytes therefore cannot establish a 15% whole-process RSS reduction.

Candidate parse-window instructions rise 207.9M → 309.3M and
283.0M → 506.7M, while outer scopes fall 154.9M → 134.0M and
208.5M → 173.8M. Scratch validation/collection and aborted parent attempts
in the parse window overwhelm the reduced outer walk. This phase evidence
supports amortizing validation across subtrees; it does not isolate how much
comes from semantic-builder setup versus speculative parser prefixes.

Prepared unit sizes remain 1,608,157/2,488,052 bytes in default and scratch.
Probe text shrinks 2,584 bytes; combined text/data/BSS shrinks 4,136 bytes.

The 15% memory target requires removing parent interiors, not just packing
leaf facts. Current nested deferred creation plans still inspect AST binding
witnesses and child creation sites to construct immutable Scope layouts and
creator tables (`emit_body`, plan mode). Their replacement needs scope packets
for nested lexical environments plus explicit child records; discarding parent
statements now would silently drop bindings and creators. Preserve the eager
fallback until that consumer exists. The separate semantic-builder invocation
per leaf and aborted parent prefixes also limit the instruction win.

Integrator Test262 selection, option exported:
`language/statements/function`, `language/expressions/arrow-function`,
`language/statements/class`, `language/eval-code`.
