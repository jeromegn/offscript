# Nested subtree summaries (preparser still off)

Base: main `de21a758`, merged into the leaf-summary lane. Combined tiered cache
identity: `tier0-packed-retained-oxc-native-prep-pool-subtree-plan-v75`.
Enable independent tier-0 preparation with `FERROSCRIPT_PREPARSE_SCRATCH=1`;
unset it to disable. This is a stable intermediate step, **not the full
syntax-only preparser and not ready to become the default**.

## Current implementation

The bounded scratch grammar driver accepts nested ordinary functions, block
arrows and concise arrows inside accepted subtrees. Top-level block arrows
also use the driver. Child records preserve source ranges, declaration versus
expression kind, explicit names, simple parameters and strict directives.
The main arena retains only headers and synthetic child creation sites, plus
scope packets. Original executable parent statements are discarded.

A single fact scan per function collects its references, names, lexical context
and immediate children. Eligibility for the complete subtree is checked before
its one semantic validation pass. An unsupported descendant therefore cannot
cause a full parent semantic check followed by another child check on retry.
Accepted children reuse their eligibility facts after validation. The outer
semantic pass checks headers and resolves coalesced external uses against real
ancestors. The catalog consumes those same packets to compute capture facts.

Leaf locals need no outer semantic symbols or catalog bindings: descendants
cannot capture them. First-call parsing reconstructs their bindings. Their
spellings still enter the exact static-name prefix. Plain names borrow source
spans; escaped identifiers and decoded property strings get independent copies.

Deferred parents retain packed binding entries and explicit child ranges,
instead of a symbolic Body, emitter maps and parallel layout vectors.
Placement expands them after static names/descriptors have been placed and
parsing's arenas have gone. This allocation lifetime is guarded by the same
opt-in setting. Disabled preparation retains the original creation-plan path.
A layout oracle compares the expanded representation against that path.

The driver still builds a **temporary AST and semantic tables in scratch**.
It is bounded to a 32 KiB source window, 64 nested summarized functions and
the existing expression-depth guards. Classes, methods, async/generator
children, non-simple headers, eval/with, contextual/private operations and
nested lexical layouts retain eager fallback. Unsupported child headers abort
speculation early. An unsupported parent retries in the outer parser, so
its supported children can still be summarized independently. This can repeat
grammar work; there is no offset skip cache yet. Strict-only validation failures
also retain the actual enclosing checker's eager path.

## Ownership and remaining costs

Packets are source ordered. Parser checkpoints truncate summaries, names and
scope packets together. No scratch pointer escapes: fallback bodies use CloneIn,
while successful packets carry owned decoded spellings or source offsets.
Scratch AST reuse is script-local and capped at 2 MiB after an attempt. Existing
semantic/catalog pooling keeps its 64 MiB thread budget, two-second idle release
and explicit host release API. This step adds no persistent roots.

Creation-plan arrays are packed; scope packets still have per-body vectors and
small AST headers. Eligibility scans cache subtree facts only for an attempt.
All of this dies during preparation. Accounting now counts CompactString's
actual inline/heap layout and avoids counting nested source ranges twice.
Lower arena use does not itself establish lower resident memory.

## Validation

The scope/capture tests cover nested functions and arrows, root captures,
strict-sensitive fallback, unused descendant early errors, regex/private names,
escaped spellings and source-window fallback. The JS subtree regression adds
hoisting/aliases, closure mutation, lexical this/arguments/new.target, exact
source reflection and cold descendant errors. Eval checks are feature guarded.

The layout oracle passes 982 base.js and 1,540 TypeScript parent plans, comparing
code, child sites, names, storage order/flags, release policy and calling flags
with the original syntax-driven builder. Focused direct execution/tier-up tests
pass with preparsing both disabled and enabled.

With preparsing and encode checking enabled, the filtered `tier0-preparse`
linked and independent corpora pass at inf and 2 (six cases each, covering both
optimization settings). Independent inf execution reports no native bodies,
contexts or promotions. Function and arrow Test262 directories pass all 1,426
variants in both optimization settings. The integrator's checkpoint scripts were not invoked.

## Measurements and decision

Measurements use the release preparation
probe and release CLI against the integrator's saved `de21a758` binaries, CPU 10,
two serial batches of three counter samples. Primary RSS/fault figures are
whole-process wait4 medians of three;
preparation counters use `bench/tier0/prepare-measure.py` with
`--events instructions:u,cycles:u,page-faults --phases total --details none`.
The RSS helper needs an absolute --work path to retain its runtime cache.
Page samples use `bench/tier0/e2e.py --shared-engines --policies tiered`.
Wall times on this shared host are too noisy to interpret.

| Main → option on | Instructions G | Prep faults | Peak KiB | Process faults |
| --- | ---: | ---: | ---: | ---: |
| base.js | 0.8917 → 0.9833 (+10.3%) | 24,465 → 21,575 (−11.8%) | 109,876 → 101,480 (−7.6%) | 28,724 → 25,837 (−10.1%) |
| typescript.js | 1.3932 → 1.6403 (+17.7%) | 36,705 → 32,706 (−10.9%) | 148,372 → 135,928 (−8.4%) | 44,017 → 40,267 (−8.5%) |

Repeating counters reproduces instructions within 0.03 percentage points.
Cycle regressions range +4.7–5.0% / +8.6–9.9% across the two batches.
Default-off instructions move +0.54% / +0.65%, cycles +1.17% / +1.59%,
RSS +0.78% / +0.53%; process faults stay within 0.2%.

Release page main/on/off: instructions 1.2307G / 1.3233G / 1.2325G;
peak RSS 143,184 / 134,736 / 144,836 KiB. On saves 5.9% page RSS but
costs 7.5% instructions. The guarded default stays within 1.2% for page RSS.
Generated unit lengths remain 1,608,109 / 2,406,692 bytes; host probe text
increases 0.67%. Scratch **misses both preparation targets and remains off**.

One-sample phase attribution puts parse at 207M → 353M / 282M → 635M,
outer scopes at 155M → 125M / 208M → 159M, reachable emission at
203M → 178M / 254M → 214M instructions. This isolates the combined grammar,
validation and fact-collection cost, not individual causes within that window.
Base/TypeScript still retain about 16.6/17.2 MB of deferred body arena.
Scope packets add 1.24/2.77 MB; packed creation plans add 0.15/0.32 MB.
The result supports removing parent interiors and AST/semantic construction;
packing leaf facts and headers alone cannot deliver the 25% RSS target.

## Next session

1. Add an offset-keyed skip cache and partial-subtree reuse, so failed parents
   do not cause repeated grammar work. Keep parser rewind and context keys exact.
2. Replace scratch AST construction and per-subtree semantic setup with the
   shared grammar's syntax-only handler. Write declaration/reference/capture
   facts directly into flat packed arrays and reuse bounded scratch buffers.
3. Replace remaining header AST consumers and root-only layouts with explicit
   scope/child records, including nested lexical environments and contextual
   creation sites. Evict all deferred parent interiors; preserve the general
   fallback until each context has equivalent validation and storage metadata.
4. Recheck first-call cost and page retention. Require >=25% lower preparation
   faults/RSS on both large scripts, no instruction/cycle regression, and lower
   page peak RSS before enabling by default.
5. Before defaulting, run the full linked and independent corpora at inf and 2
   plus Test262 function, arrow-function, class, eval-code, statements/let,
   statements/const and annexB/language directories. The integrator runs gates.

Integrator selection for this step, with the option exported:
`language/statements/function`, `language/expressions/arrow-function`,
`language/statements/class`, `language/eval-code`, `language/statements/let`,
`language/statements/const`, `annexB/language`.
