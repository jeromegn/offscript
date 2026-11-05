# Tier 0 template/context lane

Starts at `f48a8487`. The integration branch is `agent/tier0-phase1`; no
`test262/trunk` merge is intended for this lane. Tiering remains opt-in.
Final merged checkpoint: `75163e8c` merges integration `d06bc112`, measured at
`8b246b86`; the [merged receipt](benchmarks/tier0-templates-merged-2026-11-05.json)
and final section of [the tiering design](tiered-execution.md) supersede the
historical development checks and failure below. Current positive cache family
is `tier0-classes-templates-v20`.

Tagged templates evaluate tags, receivers, substitutions and calls in bytecode.
A native helper only gets the site's frozen cooked/raw arrays. Each helper and
native body retains the existing local global cache. Its first lookup consults
a Store-owned list keyed by the lazy namespace, script index and absolute UTF-16
position of the opening backtick. Hot batch positions subtract the wrapper and
add the original source offset. Namespace rebasing follows linked lazy scripts.
An initial site uses sharing only after an actual stub has reserved a namespace;
empty programs cannot collide at namespace zero. Ordinary native templates keep
the existing path when tiering is off or zero.

The list materializes one immutable GC node per evaluated shared site, retaining
only the arrays, numeric identity and next node. Identity requires those arrays
to live with the script; the Store already owns its instantiated units. There
is no source/Scope/Function capture, per-call map, JS wrapper, host crossing or
copy of a template array. Repeated evaluations use the native local cache; list
search is only on the first visit in each initial/hot module. A template-only
leaf does not allocate a Scope. A large number of distinct evaluated sites can
make first-visit lookup quadratic; this is a remaining cost to measure before
replacing the list with a bounded-lifetime index.

Delete evaluates references without reading getters, preserves optional-chain
short circuit and uses the existing strictness-aware property/identifier
helpers. Named deletes guard ordinary objects and read compact-map flags
directly, avoiding transient static/dynamic key strings and compact Property
descriptors. Proxies, string wrappers and other references use the general path. Exponentiation and its compound assignment use the existing runtime
numeric helper. Ordinary new.target reads constructor metadata; native islands
that observe it initialize their borrowed context lazily. Arrows requiring
lexical constructor context retain the existing conservative fallback; import.meta
belongs to module execution, where this classic-script tier is not offered.

Selected methods now continue the child-selection traversal in positive-tier
mode. Self-contained for-in statements retain their fast native helper. Loops
whose return or outward branch cannot fit that helper use bytecode with the
existing live enumeration iterator and ordinary interpreter cleanup. That slow
path allocates enumeration state once per loop, preserves per-iteration lexical
cells and does not read an iterator return method.

A separate body environment is materialized only where parameter reads/closures
would observe body bindings incorrectly. Parameter initializers execute first;
body vars and lexicals occupy a child layout, with parameter-redeclaring vars
copying the initialized value once. Parameter-created closures retain the original
cells. Body children receive that extra layout through the existing immutable
owner metadata. Uncaptured bindings are cleared with the ordinary scope cleanup.
Var-name scratch is collected only for non-simple parameters needing analysis.

Development evidence: the first template/context and existing template-identity
fixtures pass in both compiler configurations at infinity (222 entries, zero
compilations) and 2 (38 entries, 28 compilations). The expanded parameter fixture
plus parameter-TDZ regression passes at infinity (288 entries, zero compilations).
These are intermediate checks; the final checkpoint receipt supersedes them.

The load-cost probe adds paired optional compiler phase observers. The default
cost is a relaxed atomic check per compile phase, never per interpreted operation.
The probe uses process-wide acknowledged perf windows, so Wasmtime workers and
hot-batch compilation are counted. Source compilation, native compilation,
instantiation and load execution are measured separately; overlapping compiler
subphases must be subtracted rather than added to their enclosing total.

The first real load exposed a policy cost absent while the outer IIFE was
native: a back-edge synchronously compiled the entire IIFE during its only
invocation. The untimed development dump records 8,784,820 Wasm code bytes /
22,265 machine bodies for that batch and a 56,845,592-byte serialized native
artifact. The active invocation cannot use that body because there is no OSR.
Back-edges now saturate the heat counter; the next entry compiles before
executing, exactly as entry heat does. One-shot code never pays for unused
native promotion. A dedicated regression verifies 20,000 loop iterations,
exact output, one interpreter entry and zero host compilations at threshold 2.
This is a tier policy correction, not OSR or a default-policy change. Positive
cache identity is v19.

The first shipping targeted selection is 1,390 files / 2,376 variants, including
all requested syntax directories, delete, exponentiation/compound assignment,
new.target, for-in, method definitions, function-code and default-parameter
fixtures. Off/0/infinity/2 each pass all 2,376 variants. This first matrix
precedes the final no-OSR policy correction; the final receipt identifies its
reruns explicitly.

The complete ordinary JS run has 649 passes / 1 failure across 325 scripts in
both configurations. The optimized variant of tier0-statement-islands.js has
an existing native field-capture defect: loopFields creates three classes whose
fields all read the final loop value 3, rather than distinct 0/1/2 cells.
The saved earlier compiler reproduces those exact three differing output rows
with --link whole. This file has no tagged template and its native compiler
path is unchanged by this lane. The failure is retained, not removed from the
corpus or rebaselined. It prevents a claim that default-off gates are green;
class/iteration storage is outside this lane's requested changes.

## Merged checkpoint

The class lane's field-initializer escape-analysis correction fixes that old
failure without changing this lane's Scope storage. The merge retains both
opcode sets, one guarded new.target handler, class constructor classification,
actual constructor metadata for islands and the template-only leaf helper.
The native-child fallback regression now uses a generator (its previous regex,
try and delete constructs became interpretable). The existing template-site
boundary test compares its exact stdout instead of applying the generic `ok`
marker assertion.

Final correctness: library 306 passed / 0 failed / 16 ignored; ordinary JS
660/660; linked corpus 660/660 at infinity and 2 in both compiler variants.
The expanded targeted Test262 selection is 2,376/2,376 at off, 0, infinity and 2,
plus the same passing set in an unoptimized infinity run. Full matrix and
samples are left for continuation under the lighter checkpoint rule; the merged
class/template directory union is recorded in the benchmark manifests. Minimal
and six Zoo default Wasm outputs are byte-identical to the initial checkpoint,
so the explicit waiver applies to the release perf gate.

Cold load on CPU 10, three repetitions, threshold 1000: 66.793 G instructions /
6.851 s, versus same-build eager 157.626 G / 15.116 s and starting checkpoint
91.216 G / 9.467 s. Initial base.js native source functions are 949, plus one
tier-up through load; native bytes including implicit constructors are
9,605,881. The 6,547-binding outer IIFE is interpreted with zero compiled body
bytes or outer tier-ups. Its native-attributed census bytes are explicitly
mini-islands: 4,787 creation helpers / 308,343 native bytes and 1,369 expression
helpers / 1,372,533 bytes. This attribution changed with the incoming class
lane and is not a reappearance of the compiled outer body.

Zoo's worst instruction increase is Richards +4.408%, with three warmups and
zero timed interpreter entries/compilations for every program. The cold two-second
gate remains unmet. Wasmtime compilation is 40.612 G instructions and the Rust
frontend 21.800 G, together 93.44% of cold instructions; whole load execution is
only 0.241 G / 31.95 ms. Remaining native blockers are suspension 4.970 MB,
constructor context 1.896 MB (overlapping super calls 1.725 MB), selection /
derived arrows 0.381 MB. Their inclusive sizes must not be added together.

The changed path was checked for repeated work and retention: template objects
retain one immutable Store node per evaluated site and reuse existing native
local caches; first visits in new modules still search the list. There is no
per-call template map/array copy or host crossing. Separate body environments
are allocated only when parameter/body semantics need them. Named ordinary
deletes avoid key-string and descriptor materialization; general exotics retain
the existing fallback. Native helper code and bytecode are both counted in the
receipt, separately from process RSS. Broader first-site indexing, helper
compression and shared-frontend work need profiling rather than speculative
changes in this checkpoint.
