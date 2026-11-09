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

## Current profile and validation

The profile matrix was captured before editing runtime behavior. Scalar call
entries remain prominent: zero- through three-argument entries account for
about 1.8% of sampled guest instructions in the first 19 completed profiles.
Isolated 20-workload matrix: 226.303371 -> 226.311741G (+0.0037%, flat).
Warm page: +0.12%; startup: -0.10%. The new regression also passes through
the compiled CLI. Whole-module and library checks are queued for shared test
slots. Release receipts will be added when complete. No unprimed runtime
timing is included.

The new JS regression covers opposite-strictness calls, receivers, closure
captures, numeric returns, throws/budget restoration, context-sensitive writes,
arguments observers, bound/proxy/non-callable replacement and captured scopes.
Existing inherited-name unit coverage recognizes both guard variants.

## Next costs

Numeric argument boxing, padded scalar ABI stack slots and construction
metadata remain. Sharing construction metadata requires an aliasing proof:
`super()` mutates it. Method calls still generally use the generic dispatcher;
most anonymous methods lack a static code/name association for direct guards.
The previous generic forwarding prototype taxed arguments observers; choose a
separate entry at bind time before retrying it.
