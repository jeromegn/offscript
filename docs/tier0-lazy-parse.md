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

Validation and measurements will be frozen below before the checkpoint commit.
Scratch stays in `target/tier0-lazy-parse/`. The compile-only reference links
the repository's exact QuickJS-NG through `rquickjs-sys`, the same fork behind
`rquickjs` in the differential tooling. Its acknowledged perf window includes
`JS_Eval(... JS_EVAL_FLAG_COMPILE_ONLY)` and excludes context creation, file I/O,
compiled-value disposal and execution. `examples/tier0_prepare.rs` measures the
independent snapshot/cache-key/compile/native/link path without executing the
script, with fixed runtime/engines prepared before the measured window.

Next checkpoint: extend source facts to other leaf kinds and to native
creation/island boundaries, then eliminate the remaining outer-script Boa
shell. Full oxc-only preparation needs direct catalogs/selection and exact
native-context reconstruction from these facts, in coordination with the
separate no-native lane. No QuickJS-speed or full on-demand-Boa completion
claim is made by this first checkpoint.
