# Function-call runtime lane

Session 7 starts at 3f4ba738, resolving the requested trunk conflict while
preserving both lane reports. No Test262 runs. Scratch, inputs and receipts:
`target/runtime-calls/session7`, `target/runtime-loop-work/calls7-*`.

| Change | Isolated instructions saved | Memory effect |
| --- | ---: | --- |
| Bound constructor handoff before reading its record | 33.9–34.1 per construction | No layout, cache or allocation change |

## Cost and validation

The scalar bound entry formerly loaded its closure record, argument vector and
length before handing construction to a separate entry that loaded them again.
Check metadata first; ordinary bound calls retain the original lookup and
constructors do it only once. Wide-prefix functions and zero-prefix functions
observing arguments retain their existing entries. The general fallback,
receiver, argument order, new.target and exception behavior are unchanged.

Fixed-work: 100,000 constructions/case; instructions:u, median of three samples,
CPUs 20–29, no lock. Each binary/configuration precompiles its runtime and primes
units before measurement. Unchanged merged source (v124) is
`calls7-bound-true-before`; candidate (v125) is `calls7-bound-before`.
The initial label “before” already contained the trial; its unit identity caught
this, so it is used only as a candidate, never as a baseline.

| Target/prefix/actuals | Before M | After M | Saved/call |
| --- | ---: | ---: | ---: |
| Plain/0/0 | 232.395 | 229.003 | 33.92 |
| Plain/1/1 | 236.159 | 232.758 | 34.01 |
| Plain/2/2 | 234.762 | 231.355 | 34.07 |
| Arguments/1/1 | 409.014 | 405.616 | 33.98 |
| Plain/4/1 (vector miss) | 289.171 | 285.768 | 34.02 |
| Plain/5/0 (unchanged entry) | 266.695 | 266.698 | -0.03 |
| Arguments/0/0 (unchanged entry) | 323.005 | 323.011 | -0.06 |

All 16 affected cases save 33.9–34.1 instructions/call. Four unchanged-entry
controls differ by at most 0.07 instructions/call. Four focused bound-call and
construction variants pass (default and unoptimized). An initial underscore
filter selected zero cases; the corrected hyphen filter ran all four.

## Next work

The complete isolated matrix is running. Next trial: selected bound wrappers
avoid execution-context setup while retaining their own call-depth level; their
targets keep full context dispatch when needed. Final release, Zoo, page,
preparation and startup checks follow the batch. Numeric argument boxes, scalar
ABI spills and the QuickJS startup/RSS/fault gap remain.
