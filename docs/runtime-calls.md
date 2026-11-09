# Function-call runtime lane

Session 8 begins with fc61059e: requested trunk merge resolved, both reports
retained. All scratch and raw receipts are under target/runtime-calls/session8
and target/runtime-loop-work/calls8-*. No Test262 runs.

## Source calls without a strictness switch

Source closures reuse the existing AGNOSTIC flag when their bodies neither
read strictness nor dispatch JS calls whose fast paths depend on it. The
second condition preserves one caller switch across nested call/getter/coercion
loops. Runtime helper effects come from the existing graph scan. Protocol
observers are omitted from the new context-name list because they already
reject plain calls. The graph reuses its propagation queue.

The context names stay in mapped manifest text. Only unit compilation builds
a temporary borrowed lookup set; cached-unit processes allocate no owned name
set. The manifest is shared through Arc. Manifest version 15 and lazy cache
identity v130 invalidate older metadata. No JS object field, argument copy,
per-call allocation, growing cache or persistent JS root is added.

Ready runtime, primed units, 200,000 calls, medians of three instructions:u
measurements on CPUs 20–29; no lock needed. These are isolated before/final
same-profile comparisons, not supplied-main attribution.

| Driver | Before M | After M | Saved/call |
| --- | ---: | ---: | ---: |
| Sloppy caller / strict identity | 141.550 | 129.948 | 58.01 |
| Strict caller / sloppy identity | 141.758 | 130.145 | 58.06 |
| Sloppy caller / strict receiver | 141.551 | 129.938 | 58.07 |
| Strict caller / sloppy receiver | 167.358 | 155.744 | 58.07 |
| Sloppy caller / strict closure factory | 158.336 | 146.716 | 58.10 |
| Strict caller / sloppy closure factory | 158.547 | 146.934 | 58.07 |
| Sloppy outer / sloppy getter wrapper | 224.982 | 207.580 | 87.01 |
| Strict outer / sloppy getter wrapper | 236.992 | 219.584 | 87.04 |

Same-strictness, property writes, arithmetic and wide-call controls stay flat
(within 0.13 instructions/call). The first conservative prototype had no gain;
the broader prototype moved switches into nested calls and was discarded.
Only calls8-compact and calls8-context-guards-final represent the final policy.

Twenty-workload policy matrix before the compact-text representation:
249.569622 -> 249.601388G (+0.0127%, flat). Runtime native text stays 8,609,792 B;
portable Wasm +44 B; serialized runtime size unchanged. Final batch checks and
release measurements follow below when available. No RSS win is claimed.

## Correctness

Seven call-protocol Rust tests and eight focused default/unoptimized JS variants
pass. Six encode-checked threshold-2 corpus cases pass (144 interpreter entries,
48 compilations), including the new source-call-strictness.js. The mapped
manifest clone/replacement/eviction regression passes with context text mapped.
An earlier complete library run passed 476 tests with 22 ignored. Final batch
validation will supersede that earlier run.

Remaining costs include numeric argument boxing, padded scalar ABI spills,
wide argument vectors and construction metadata. Sharing constructor metadata
still requires an aliasing proof because derived super() mutates it. Fixed
runtime/image residency remains a separate memory concern.

## Rejected generic forwarding trial

A typed generic frontend for call/apply/bound targets saved 67–90 instructions
per plain-target call, but added 18–40 for arguments observers. A caller marker
guard still added 19–31 on those controls. The trial, including its compiler
whitelist change, was restored before final builds. No generic frontend ships.
The precise miss cost needs native-code inspection; selecting a distinct bound
entry once at bind time could keep existing argument-observing entries intact.
The generic-call-context.js regression remains: explicit receivers, arrows,
throws, proxies, new.target, snapshot independence and 256-argument lists.
