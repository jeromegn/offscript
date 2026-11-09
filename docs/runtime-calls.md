# Function-call runtime lane

Session 9: required trunk merge resolved in 7d49e1fb, preserving both frontend
and call-specific lazy cache identities. Raw data and scripts are under
`target/runtime-calls/session9` and `target/runtime-loop-work/calls9-*`.
No Test262 runs. Supplied-main binaries are frozen in session9/main.

## Strictness-independent named calls

Named direct calls now select a separate guard when the existing body analysis
proves AGNOSTIC. The guard still checks actual code identity, realm, PLAIN and
AGNOSTIC marks. Rebinding, foreign realms and other callees retain the ordinary
fallback. Context-sensitive targets keep the existing guard unchanged.
The specialized guard is local to units that need it and is inlined; it adds
no argument copies, objects, persistent roots or unbounded caches.
The lazy cache identity changes because generated unit bodies change.

Ready runtime, primed units, 200,000 calls, median of three instructions:u
samples on CPUs 20–29. Before/after are isolated runtime-loop builds.

| Driver | Before M | After M | Saved/call |
| --- | ---: | ---: | ---: |
| Sloppy caller / strict identity | 65.930 | 42.329 | 118.00 |
| Strict caller / sloppy identity | 65.728 | 41.916 | 119.06 |
| Sloppy caller / strict receiver | 65.731 | 42.327 | 117.02 |
| Strict caller / sloppy receiver | 67.931 | 42.939 | 124.96 |
| Sloppy caller / strict closure factory | 104.394 | 77.574 | 134.10 |
| Strict caller / sloppy closure factory | 104.399 | 77.583 | 134.08 |

Same-strictness identity/closure controls save about 2–3 instructions/call.
Arithmetic and property-write controls remain within 0.05 instructions/call.
Runtime Wasm and native text are byte-identical: 1,577,567 B and 8,630,272 B.
This is a call-site optimization; it does not claim an RSS reduction.

## Guarded method calls

Class installation sites now provide static property-name hints for anonymous
methods. Property reads still run once; the guard tests the value they return,
its code/realm/markers and that it is not a lexical-this arrow. A successful
call passes the actual receiver and captured scope. Other values keep the
ordinary dispatch. Conflicting method-name hints are discarded.
Context-sensitive methods are selected only for callers with proved matching
strictness; the initial unconditional trial added 37–40 instructions/call to
mismatches and was rejected. Anonymous dynamic object methods remain general.

Same fixed-work method, compared with the first guard commit:

| Driver | Before M | Final M | Saved/call estimate |
| --- | ---: | ---: | ---: |
| Named method, sloppy, no arguments | 90.915 | 80.329 | 52.93 |
| Named method, strict, no arguments | 86.315 | 69.126 | 85.95 |
| Class method, strict, no arguments | 92.429 | 74.646 | 88.91 |
| Class method, strict, one argument | 119.033 | 102.654 | 81.90 |
| Static method, strict, no arguments | 187.999 | 170.407 | 87.96 |
| Captured method, strict, no arguments | 160.024 | 143.441 | 82.91 |

Mismatch/dynamic controls are within 0.13 instructions/iteration. Counts include
fixed process work, so per-call estimates include small compilation differences.
Method names are materialized only after unambiguous candidates survive. The
borrowed strictness index is created on first eligible method site. Both are
compiler temporaries; cached units add no retained JS roots or instance fields.
Runtime Wasm/native text remain unchanged.

## Current profile and validation

The profile matrix was captured before editing runtime behavior. Scalar call
entries remain prominent: zero- through three-argument entries account for
about 1.8% of sampled guest instructions in the first 19 completed profiles.
Isolated 20-workload matrix: 226.303371 -> 226.311741G (+0.0037%, flat).
Warm page: +0.12%; startup: -0.10%. Twelve final optimized/unoptimized JS variants pass. Encode-checked threshold-2
corpus: eight cases, 170 entries, 102 compilations, zero failures. Independent
inf corpus: eight cases, zero regressions. Release receipts and the final
matrix will be added when complete. No unprimed runtime timing is included.

The new JS regression covers opposite-strictness calls, receivers, closure
captures, numeric returns, throws/budget restoration, context-sensitive writes,
arguments observers, bound/proxy/non-callable replacement and captured scopes.
Existing inherited-name unit coverage recognizes both guard variants.

## Next costs

Numeric argument boxing, padded scalar ABI stack slots and construction
metadata remain. Sharing construction metadata requires an aliasing proof:
`super()` mutates it. Cross-unit method calls, ambiguous names and dynamic object methods still use
the general dispatcher; their callers lack a static code/name association.
The previous generic forwarding prototype taxed arguments observers; choose a
separate entry at bind time before retrying it.
