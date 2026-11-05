# Tier 0 template/context lane

Starts at `f48a8487`. The integration branch is `agent/tier0-phase1`; no
`test262/trunk` merge is intended for this lane. Tiering remains opt-in.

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
