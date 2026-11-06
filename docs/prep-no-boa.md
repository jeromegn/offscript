# Class correctness follow-up

Branch `agent/prep-no-boa`, based on `69e0fa3d`. No merges or lazy-emission
changes. The pre-existing Cargo.lock ordering edit is left uncommitted.

## Semantics

Direct preparation now binds plain `this` arrows in derived constructors to
the shared lexical cell, including nested arrows. It stops at ordinary
function boundaries. The same decision drives creation recipes, bytecode
closure instructions and native body contexts. Reads before `super()` throw;
reads after binding (including from instance initializers) see the receiver.

Native method promotion substitutes only the already-evaluated computed key
in its parse wrapper. A temporary oxc parse locates the expression, trying
ordinary, generator and async-generator syntax to distinguish contextual
expressions from `await`/`yield` identifiers. UTF-16 offsets and line breaks
are preserved. The original source, callable identity, name, accessor kind,
parameters and body remain authoritative. This fixes keys containing `yield`
without evaluating their expression again. Header inspection skips comments.
The regression also checks accessors, static methods, reflection, header
trivia, an `await` identifier and a supplementary Unicode key.

The tiered lazy cache identity changes to v61-class-context.

## Library assertions

- Both Function ABIs now use the shared data entry, including throwing scripts.
- The direct-preparation regexp child has bytecode: every directory entry is
  nonzero, replacing the obsolete expectation of a native child entry.
- The factory fixture has two descriptors (interpreted factory and native-only
  child). Its five interpreter entries include the two script entry calls,
  plus three factory calls; generator bodies retain their existing fallback.
- The one-shot loop has three interpreter entries (script, loop, drain), with
  exactly zero native translation attempts.
- The contextual class script uses one whole-script preparation descriptor
  instead of preselected native constructor stubs. Native preparation is now
  charged when that script runs (exactly one translation at infinity). The
  fallback fixture likewise charges its existing native-only duplicate-parameter
  body at first use (exactly one). Other infinity fixtures require zero.
  Profiling is enabled before execution: zero heat promotions, exact first-use
  counts, and every below-threshold compiled descriptor must have a zero
  bytecode entry. Bytecode-backed functions can never compile below threshold.

## Cost and lifetime review

Plain methods scan only their header without allocating. Only computed-method
native compilation parses an extra temporary wrapper (up to three syntax
goals); it disables identifier hashing because only key spans are used.
Padding allocates once with bounded key-sized capacity. No source cache or
persistent metadata is added. Existing three-slot lexical cells are shared by
arrows needing derived-this TDZ; ordinary receiver arrows keep their fast path.
The ancestor check performs only catalog reads and stops at the first
non-arrow owner. No performance or resident-memory improvement is claimed.
Eager bytecode emission, native compilation and final data copies remain costs.

## Validation

Full library: 340 passed, zero failed, 19 ignored. Both compiler settings pass
six linked cases at each threshold: infinity has 1,184 interpreter entries and
zero compilations; threshold 2 has 200 entries and 74 compilations. The same
six independent cases pass at each threshold, with zero native compilation at
infinity. Selection: the two reported fixtures plus
`tier0-class-computed-suspension.js`. The new fixture also passes ordinary
whole-module regression execution in both compiler configurations.
Both complete Test262 selections at threshold 2: 16,617 passed of 16,645
variants in each optimization setting. All twelve reported variants pass in
both settings. The same 28 variants fail with tiering off (14 files; checked
in both settings), so neither selection loses any passing variant.
Stable reports under `target/test262-agent/`:
`20261106T093134.995674925Z` (unoptimized) and
`20261106T093136.156232503Z` (optimized). Worktree check passes.

Directories for lane-check: `language/expressions/class` and
`language/statements/class` (including `subclass`). The six reported files
must retain all twelve passing sloppy/strict variants at threshold 2.

The inherited nonpassing set contains double-super fields, one private field
assignment order case, and private-name direct eval. Keep these visible.

Next: integrator runs lane-check, then carries these local fixes into lazy
emission. No broader front-end or selection changes belong to this follow-up.
