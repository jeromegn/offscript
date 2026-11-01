# Experimental bounded lazy coalescing

This opt-in experiment applies one general rule to deferred bodies. It has no
source-name, benchmark or library detection and introduces no training visit,
prepared image, extra JavaScript execution or background compiler. Defaults are
unchanged. It is not a promotion of the rejected prepared-capsule experiment.

## Policy and total-cost hypothesis

`FERROSCRIPT_LAZY_COALESCE=1` requests a process-level policy, captured once on
first use like the existing Full-tier override. Any explicit
`FERROSCRIPT_LAZY_BATCH_BYTES` environment setting disables that request,
including an explicit 65536. Both identity and grouping consult the same stable
selector and the caller's actual `LazyOptions.batch_bytes`; a programmatic
nondefault size always disables the policy for that program. Changing the
environment after first use does not change a live process's policy.

After normal selection, translation and default 64 KiB batching, coalescing
requires all of the following:

- more than one existing group;
- at most 512 deferred functions, all from one script, with disjoint ranges in
  the existing source-sorted batch order;
- a checked sum of positive function source lengths at most 256 KiB;
- the default 64 KiB batch size and explicit policy opt-in.

Computed method names can contain separately selected nested functions whose
source ranges overlap the method. Such programs conservatively retain ordinary
batching. One shared ordered-membership predicate governs production, flagged
decoding and unselected cache loading, so this fallback can still hit its cache.

The selected groups become one group, retaining every original function ID,
source interval, free binding and stub. That group compiles with the engine's
Full tier. Every other program keeps its existing groups and quick compiler
behavior. `FERROSCRIPT_LAZY_TIER=full` still explicitly requests Full for every
program, including ineligible ones.

Full-selected batches also retain the guarded loop-global readers described in
[Deferred loop readers](lazy-loop-records.md). Quick batches skip that optional
pass and its metadata; this does not alter the coalescing or tier decision.

The offline ordinary-program census found Acorn's 361 bodies / 183,105 source
bytes in three requested groups; merging them adds no bodies on that measured
workload. Network's single group is unchanged. Base's 11,468 bodies exceed both
limits and retain 64 KiB batching, avoiding the previously observed large
whole-program overfetch from a blanket 256 KiB threshold. None of these input
names appears in the selection implementation.

Prior measurements of explicit Full/256 KiB Acorn motivated this hypothesis:
75.01617G first-visit instructions versus 75.02978G eager, and 22.98199G later
versus 22.99884G eager, with all measured first-visit compilation charged. Those
are measurements of the existing explicit configuration, not this new policy.
They also showed about 4.4 MiB more peak RSS than Full/64 KiB despite fewer native
code bytes. This policy still requires its own same-binary total-cost and memory
comparison across all three workloads before acceptance.

A different small application can call one function and never call the other
coalesced bodies. The policy deliberately permits that bounded overfetch, up to
512 bodies / 256 KiB, and can increase its first-call stall. It does not remove
per-body parsing, lowering or compilation. It aims to reduce repeated module
setup, emission, metadata, native compiler setup, linking and publication when
multiple nearby groups would otherwise be requested. Any gain must cover all
extra Full-tier compilation, including bodies not actually called.

## Identity, tier selection and compatibility

`Program.coalesced` is immutable after compilation or validated decoding. Both
`lazy_native_cache::Cache::new` and native compilation use `Program::full_tier()`:
coalesced OR the existing explicit Full override. Quick compiler settings remain
in quick keys; engine/build/placement/name/type checks are unchanged. There is
no per-call eligibility scan, new cache or new root.

The source input key adds a versioned policy domain only when the stable process
selector and actual passed options permit coalescing. Even an ineligible opt-in program gets that policy
key, because warm lookup cannot parse the source to decide eligibility first.
Its grouping and tier remain ordinary. Function and batch metadata plus the
actual selection flag enter the descriptor/native digest; the native key also
binds the effective tier explicitly. An old ordinary artifact cannot satisfy a
policy lookup, nor can a policy artifact satisfy an ordinary lookup.

Default policy-off descriptors retain `FSLAZY01` bytes exactly. Unselected
policy-on descriptors use the same format with their distinct policy key.
Selected descriptors use `FSLAZY02` followed by flag byte 1, then the existing
payload. Unknown flags and unsupported magic fail closed. Before trusting a
selected record, decoding checks the function limit, source/byte limits, one
complete group, valid batch IDs, source order and nonoverlap; count equality and
nonoverlap prove complete unique membership. It also checks that the ordinary
64 KiB partition would have more than one group. Full-input cache loading checks
the caller's actual options: a selected record is rejected when policy is off,
and an eligible unselected legacy record is rejected when policy is on. The
latter bounded check happens once at load, never on batch calls.

Legacy descriptor-only recovery remains available. Its implicit unselected state
uses the existing explicit Full/quick override behavior; versioned selected
records validate their own bounded state before selecting Full. The private
native store still enforces its ownership and compatibility rules. Old external
FSLAZY01-only diagnostic readers reject the new magic safely and must be updated
before interpreting a selected descriptor; no existing runner is modified here.

## Allocation and API accounting

The Program adds one private bool within existing padding: the selected layout
test measured 176 bytes before and after on this 64-bit host. `LazyOptions`
retains exactly its existing three public fields and 24-byte layout; existing exhaustive Rust
literals and entrypoints remain compatible. No new public configuration object
or per-host API is introduced for this process-level experiment.

The merge temporarily allocates one exact-capacity ID vector, at most 2,048
bytes, then releases the old batch vectors and replaces their outer vector with
one entry. Deferred Function descriptors and source ownership do not grow. The
compiler already owns the AST/module for a group: this policy can increase that
simultaneously live group from roughly 64 KiB to 256 KiB of source. Source-byte
limits are not heap limits or RSS predictions. Wasmtime optimization, body
complexity and retained IR still matter.

The existing arena request uses 16,384 + 3*body_bytes, at most 802,816 bytes under
this policy before existing retry logic. A fresh region rounds that to 13 Wasm
pages. Actual emitted data, spare arena capacity and runtime names determine real
growth. Native/metadata file limits, failed-growth handling and compatible
fallbacks are unchanged. Bounded overfetch does not imply a memory improvement.

## Validation status

Focused `lazy_coalesce` tests cover exact byte/function boundaries, one existing
group, no functions, script boundaries, explicit batch overrides, malformed and
legacy descriptors, complete membership, source/configuration isolation, layout,
and real cold then native replay in fresh stores with optimized and unoptimized
settings. The execution fixture covers captures, mutation, reflection, eval and
an uncalled body that would throw if executed. It deliberately proves that
compiling an extra body does not execute it.

The final five `lazy_coalesce` library tests passed (3.08 s), including isolated
processes for policy-off/on and explicit batch/Full controls. The semantic
fixtures checked both optimized and unoptimized configurations: the ordinary
nonoverlapping case compiles once then records one native hit and zero attempts
in a fresh store; the computed class-method/nested-function case proves a real
selected overlap, keeps ordinary FSLAZY01 batching, compiles twice then records
two native hits and zero attempts in a fresh store under either policy setting.
Layout remains Program 176 bytes and LazyOptions 24 bytes.

The first five-test passing run is retained as pre-fix evidence. Source review
identified the overlap producer/decoder mismatch before publication; production,
decoding and expected-policy loading now share the same nonoverlap predicate.
The final log is
`/data/ferro-agents/lazy-parity-20261101/native/bounded-full/correctness-v2.log`.
The ordinary JavaScript reflection control passed again on the corrected source
in default and unoptimized modes (two cases, `js-reflection-v2.log`). The
protected-path and whitespace checks passed.
Independent source review is pending at this draft. No release or policy
benchmark has run. The ordinary policy is opt-in until total first-visit and
cached-visit instruction counts, actual batch coverage and memory are measured
under the same configuration for every workload.
