# Function-call runtime lane

Session baseline: cd6234cc (reported merge conflict resolved, both reports kept).
Raw artifacts: target/runtime-calls/session6 and target/runtime-loop-work/calls6-*.
No Test262 cases, pushes, stash operations or protected-file edits.

## Constructor eligibility cache

A NewSite already retains one validated, non-deferred constructor and its
metadata. Reuse its identity to avoid validating and walking its bound targets
on every construction. Proxies, bound proxies and derived constructors miss;
prototype lookup and invalidation still run after argument evaluation.
Constructibility and receiver eligibility cannot change for cached functions.
The general DSL body has a checked Function comparison; the runtime guard uses
a non-null eq cast and a tail exit to the original validator/receiver walk.
Null, undefined, non-functions and extern references retain the failure path.
The lazy cache identity changes; no runtime object or argument ABI changes.

Fixed-work perf instructions:u medians, 3 samples, CPUs 20–29; 200k constructions.
Each binary/configuration prepares its runtime untimed and primes units first.

| Driver | Before M | After M | Instructions saved/construction |
| --- | ---: | ---: | ---: |
| ordinary | 241.289355 | 239.122113 | 10.836 |
| class | 268.726741 | 265.557287 | 15.847 |
| bound | 476.921717 | 467.752309 | 45.847 |
| derived | 603.023922 | 606.452068 | -17.141 |
| proxy | 1191.446505 | 1194.072802 | -13.131 |

20-workload matrix: 252.135309 -> 252.238200G (+0.0408%, effectively flat).
Native text +16,384 B (0.19%); runtime portable Wasm +1,388 B. New guard 619 B,
16 B frame; no per-call allocation, argument copy, extra cache or retained root.
Miss overhead is visible on derived/proxy drivers; they keep the general path.
Startup +0.07%, page -0.19% in this single matrix sample; no memory win claimed.
Full-profile top 50 and workload rows: docs/runtime-perf.md.

Validation: 10 default/unoptimized JS variants, plus 10 production CLI
encode-checked threshold-2/inf cases pass. The earlier checked implementation
also passed both 10-case Rust corpora. Final raw guard also passes both 10-case Rust corpora.
A misplaced Rust filter selected unrelated ignored probes; stopped and corrected;
no Test262 cases ran. agents.py check and diff whitespace checks pass.

## Scalar bound construction

Keep ordinary bound calls in their existing entry. Non-null call metadata tail
calls an immutable private reference, preserving ordinary bound-call costs.
For marked targets with at most four combined actual/prefix arguments, the
constructor entry forwards scalar slots, preserves the allocated receiver and
applies bound new.target substitution. Argument-observing/wide targets retain
the original generic ABI. A new metadata object is still required per bind
layer, as before. No metadata identity is exposed to JS.

Fixed-work 100k-construction medians (same rules as above):

| Target, prefix/actual | Before M | After M | Saved/construction |
| --- | ---: | ---: | ---: |
| plain0-0 | 248.285331 | 232.401702 | 158.84 |
| plain0-1 | 255.088974 | 235.299559 | 197.89 |
| plain1-0 | 261.496324 | 233.258254 | 282.38 |
| plain1-1 | 274.368547 | 236.154053 | 382.14 |
| plain1-3 | 285.456637 | 240.759098 | 446.98 |
| plain2-2 | 281.761797 | 234.764009 | 469.98 |
| plain4-0 | 268.809916 | 231.258749 | 375.51 |
| arguments1-1 | 399.405342 | 409.008265 | -96.03 |
| plain4-1 | 280.063473 | 289.172738 | -91.09 |

Eligible plain constructions improve 6.4–16.7%; ordinary bound calls stay flat
(-0.084%/0.002% for zero/one-prefix controls). Constructor misses add 91–96
instructions (up to 3.25% in these drivers); prefixes already using the generic
entry are flat. This preserves the more frequent ordinary-call path at the
cost of the constructor forwarding hop. Combining allocation into the ordinary
entry was rejected: ordinary bound calls +50 instructions and page +1.3%.

Runtime text +8,192 B; portable Wasm +664 B. One immutable function reference
per runtime instance is added. Plain scalar targets avoid the incoming JSArgs
and, for non-empty prefixes, its combined copy; a zero-length incoming vector
was already shared. Real arguments snapshots and their independence are kept.
No object fields, caches, retained argument vectors or persistent JS roots are
added. Resident-memory benefit is unproven; actual peak measurements follow.

Validation: 12 focused JS variants and 14 encode-checked production CLI 2/inf
cases pass; broader checks are running. The fixed-work full matrix and release
validation are underway. No Test262 cases ran.

Remaining: duplicate bound-record lookup on constructor misses, per-layer
metadata allocation, numeric call-argument boxes, split-call spills and receiver
selection. The all-axes QuickJS goal remains open, especially RSS and faults.
