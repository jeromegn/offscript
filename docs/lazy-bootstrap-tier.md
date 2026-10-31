# Explicit lazy bootstrap tier

`FERROSCRIPT_LAZY_BOOTSTRAP_TIER=quick` compiles the initial `--lazy` program
module through the engine's quick compiler. The default remains full compilation.
This setting is independent of `FERROSCRIPT_LAZY_TIER`, which controls deferred
batches, and does not change eager programs or the shared runtime. The setting
is read once so a process's native lookup and publication use the same tier.

The experiment targets the remaining backend cost before first JavaScript.
A saved 16 KiB-batch diagnostic attributed about 3.97 seconds to bootstrap
Wasmtime compilation and 3.76 seconds to the frontend. Those diagnostic timings
identify a substantial candidate cost; they do not establish a release speedup.
The quick path uses the existing `quick_module` implementation, including its
suppression of module-wide inlining. A custom engine without a quick compiler
falls back to its normal compiler while still following that quick request.

Quick native files have a separate SHA-256 domain binding the requested tier,
engine compatibility hash and actual resolved quick compiler settings, including
`None`. Those settings deliberately do not participate in Wasmtime's compatibility
hash. Reading only an environment variable would miss custom embedder engines.
The unchanged full tier retains its existing filename. Source descriptors and
their verified shared Program identity remain common because the source, AST
passes and Wasm layout are unchanged. Native batch keys and validation are
unchanged. Existing private-file ownership, atomic replacement and size bounds
apply to both bootstrap tiers.

Tier selection and its small cache-key encoding happen once per bootstrap
lookup or publication, not on function calls. No new retained maps or copies of
source/descriptors are added. Both native tier variants may occupy disk if both
are requested; normal cache lifetime and build retirement rules still apply.
Quick compilation may reduce temporary compiler work while increasing native
code size or execution cost. Top-level loops and functions excluded from lazy
selection remain in this module, so large first-use gains must be assessed
alongside warm throughput and memory, including small and unused programs.

The integrated regression uses explicit private tier parameters without changing
process environment. It covers distinct quick compiler configurations and the
no-quick fallback, unchanged full filenames, separate cache hits, shared pinned
Program identity, native serialization/recovery, and learned deferred batches.
Existing closure, recursion, strict receiver, constructor, reflection, generator,
async, private/super and dynamic-eval fixtures run through both bootstrap tiers.
The selected checks passed: 24 lazy library tests, 20 JavaScript variants across
both compiler configurations, and 160 optimized `Function.prototype.toString`
Test262 variants. Four diagnostic CLI visits also selected quick/full through
the public environment setting: each tier compiled separately, then mapped its
own native bootstrap and reused learned batches with identical reflection output.
These used the test profile for functional validation only. Release performance
and memory measurements remain pending.
