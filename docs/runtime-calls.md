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
also passed both 10-case Rust corpora. Final raw-guard corpora are queued.
A misplaced Rust filter selected unrelated ignored probes; stopped and corrected;
no Test262 cases ran. agents.py check and diff whitespace checks pass.

Next: eliminate small bound-construction argument vectors, preserving receiver,
new.target substitution, argument order and the wide/general fallback.
Numeric call-argument boxes and split-result spills remain. Startup, resident
memory and faults still need broader work; these call wins do not solve them.
