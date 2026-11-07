# Preparation memory: avoid repeated table growth

Branch `agent/mem-prep`; reference `6dafff16` (trunk with the previous
header-list win). Recovered changes were saved as `1c3fbed4`, then trunk
merged as `73176feb`. Scratch receipts: `target/mem-prep-session13/`.
No runtime/unit format, cache identity, pool policy or generated Wasm changes.

## Cost and implementation

- Count binding/reference construction in the parser, including imported scope
  packets and cloned fallback bodies. Feed those counts to compiler-mode
  semantic reservations instead of guessing symbols/references from bytes.
  This adds constant work per identifier and avoids a second AST counting walk.
  Speculative parsing and aliases can over-count; capacities remain hints and
  stores grow normally. Scope capacity retains its bounded source/arena hint.
- Reserve declaration maps when importing validated scope packets. Reserve
  catalog names from the known distinct, disjoint root bindings/unresolved
  spellings, with the existing small-script allowance for nested locals.
- Reserve summary tables before filling large scripts: source bytes / 128,
  capped at 32,768 initial entries per table. Ordinary and scratch parses keep
  empty tables allocation-free. The cap bounds the initial reservation, not
  valid script size; normal vector growth remains the fallback.
- Materialize summary directive/child/scope statement lists at their known
  final sizes. Old arena-vector buffers cannot be freed until arena reset;
  exact construction avoids touching both abandoned and final buffers.
- Import static names one at a time. `HashSet::extend` used the packet name
  count as a capacity hint even though many thousands of names repeat.
  The set now grows only for distinct spellings.
- After catalog capture analysis, drop summary reference vectors before
  reachable emission. Semantic IDs/captures already own their results;
  creation plans consume only packet declarations. No borrowed reference node
  is used after this boundary. This releases a second reference representation
  while the eager AST remains alive. The allocator may retain freed pages.

Ownership stays script-local. No source, AST node, extra cache or reusable
capacity enters the warm pool. Counts and capacity metadata do not change
parse order, symbol assignment, property order, reflection or aliasing.
Generated AST builder hooks count only parser construction; ordinary AST
builders retain their existing node-ID behavior.

## Attribution and remaining copies

Read `/data/ferro-agents/agents/mem-retained/docs/fault-sites.md` and its
per-path tables. The acknowledged base window assigns 9,668 faults to this
lane. Important paths: materialize_summary 595; its scope-vector growth 221;
FunctionCatalog::build_inner 575; catalog function construction 300;
static-name set reserve/rehash 254; semantic name binding 206;
parse_statement_list_item memmove 241 and parse_function memmove 220.
These are faulting paths, not exclusive allocation sizes or savings estimates.

`parser_parse::summarize_function` clones parameter syntax into a bounded
scratch arena for full-grammar validation. If a validated body cannot be
summarized, its AST is cloned into the main arena; this includes generated
Expression/MemberExpression clone_in paths. The scratch arena is reset for
**each** body and retained only up to 2 MiB during this script. Unsupported
nested parents already reparse through the outer parser so eligible children
still receive summaries. Replacing every clone with eager reparsing would add
another grammar pass and can reintroduce growing AST lists; no win is claimed.

## Focused evidence

Matched release probes against `6dafff16`, CPU 11, one compiler/Rayon thread,
System/glibc, Bowser configuration and seeded fixed-runtime caches. Counts are
acknowledged preparation windows; process faults/RSS and user/sys time are
wait4 medians. Builds/tests were stopped for the experiments. Shared-host
cycles/time remain noisy. These are focused experiments, not checkpoint gates.

| Workload | Window faults | Process faults | Peak RSS KiB | User/sys ms |
| --- | ---: | ---: | ---: | --- |
| Cold base, 7 pairs | 17,483 -> 17,060 | 20,927 -> 20,493 | 84,192 -> 83,972 | 177.71/55.83 -> 168.94/47.64 |
| Cold TS, 7 pairs | 23,455 -> 22,053 | 29,968 -> 28,477 | 112,288 -> 108,644 | 211.27/61.47 -> 205.53/61.58 |
| Twice base, 5 pairs | 21,743 -> 21,803 | 25,361 -> 25,341 | 96,184 -> 94,504 | 443.99/69.57 -> 471.99/61.76 |
| Twice TS, 5 pairs | 30,834 -> 29,912 | 37,644 -> 36,692 | 137,684 -> 133,184 | 694.53/109.81 -> 695.07/121.89 |

Cold preparation instructions: base 853.597 -> 855.141 M (+0.18%), TS
1338.022 -> 1338.507 M (+0.04%). Cycles: base 662.857 -> 685.120 M (+3.36%),
TS 1424.348 -> 1176.234 M (-17.42%, noisy). Twice-script cycles rose
4.22%/3.35%; this is a remaining gate risk, not a CPU speedup claim.
A separate five-pair cold run shows base/TS process faults
20,928 -> 20,413 / 29,944 -> 28,478, RSS
87,468 -> 85,512 / 115,332 -> 110,036 KiB, cycles +3.61%/-1.51%.
Base cold RSS benefit varies; its warm fault count is effectively flat.

Phase samples explain part of the win: TypeScript semantic-window faults
4,196 -> 3,704. Base parse faults 6,534 -> 6,478 but semantic faults
2,101 -> 2,147; catalog windows are flat. Other gains occur after catalog
(name import and buffer release). These windows are separate processes and
must not be added to estimate a peak. Small dom-shim instructions rise 0.26%;
faults fall in both cold series, while cold RSS varies in direction. No
small-script RSS win is claimed. Probe ELF text shrinks 2,056 bytes; emitted
unit/entry sizes are unchanged. Page-load results remain for the integrator.

## Streaming top-level design

The eager top-level AST is already released when `direct::prepare` returns,
**before setup and placement**. It remains live during reachable emission;
base's arena was about 21 MB before this patch. The new reference-buffer
release is a safe first lifetime cut at that emission boundary.

A full streaming design needs a declaration/fact pass followed by bounded
statement-range parsing/emission. The first pass must validate the whole
script and fix hoisting, scopes, captures, declaration conflicts, static names,
class/private environments and deferred-function spans. The second pass can
parse a top-level range in a scratch arena, emit owned bytecode/creation plans,
then reset it. Root emitter state and fixups survive between ranges; AST and
local semantic IDs must map to stable catalog identities. A later syntax error
must still reject the script before any execution.

Simply resetting today's main arena after a statement is invalid: the parser,
root body, later semantic traversal and reachable-function visitors still
borrow its nodes/lists. Root lexical declarations affect earlier statements;
functions/classes/default parameter expressions carry nested scopes and
context. Implement an explicit range-emitter/catalog-ID interface first,
with the current whole-AST path as the general fallback. Compare actual
peak RSS/faults as well as live bytes: allocator dirty-page retention can
hide a reduction in AST payload. Per-body scratch reset is already present;
per-body arena ownership transfer would need a separate lifetime/ownership
change and can retain excessive minimum arena chunks.

## Correctness and handoff

- Pool/semantic reuse: eight focused Rust tests pass.
- Syntax-only summary test passes without constructing scratch AST/semantics.
- New `tier0-preparse-scope-capacity` regression covers many declarations,
  duplicate var aliases, mutable captures, shadowed lexical bindings,
  receiver/arguments capture and lexical new.target.
- Independent inf-threshold corpus: new regression and header-list regression,
  both optimization settings pass. No native compilation below threshold.
- Linked threshold-2 encode-checked selection: both regressions and both
  optimization settings pass. Both whole-module variants of the new test pass.
- Test262 threshold 2, both optimization settings: 928/930. The same two
  known failures: arrow-function/eval-var-scope-syntax-err.js and
  arrow-function/scope-body-lex-distinct.js. Reports `20261107T001700.253351768Z`
  and `20261107T002258.475723779Z` under `target/test262-agent/`.
- Integrator directories: `language/statements/let` and
  `language/expressions/arrow-function`.

`scripts/agents.py check --path .` and `git diff --check` pass.
Integrator runs checkpoint measurements and the page; no checkpoint gate or
full corpus was run here. Next step: assess this patch's fault/RSS effects,
then implement the range-emitter interface if eager AST residency remains
material. No claim of beating QuickJS-NG's page faults is made.
