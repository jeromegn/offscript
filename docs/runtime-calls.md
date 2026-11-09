# Function-call runtime lane

Session 7 starts at 3f4ba738, resolving the requested trunk conflict while
preserving both lane reports. No Test262 runs. Scratch, inputs and receipts:
`target/runtime-calls/session7`, `target/runtime-loop-work/calls7-*`.

| Change | Isolated instructions saved | Memory effect |
| --- | ---: | --- |
| 06f63b79: constructor handoff before reading its record | 33.9–34.1 per construction | No layout, cache or allocation change |
| Selected bound wrappers own only their call-depth level | 61–68 per call; 59 per construction | No new object field, allocation or retained root |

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

## Bound execution context

Only the wrappers already selected for scalar forwarding gain PLAIN/AGNOSTIC
flags. A no-op runtime marker is enabled only when scalar lowering installs
the counted entries, so configurations without that pass retain their original
protocol and budget accounting. A counted entry holds one budget level across the forwarding call and
returns it normally; existing caller landing pads restore it on exceptions.
The generic ABI has the same prologue, including vector fallback. A reserved
budget local prevents automatic double counting. Target dispatch still handles
current_function, home object, strictness, receiver conversion and realm entry.
Wide prefixes and zero-prefix arguments observers keep their original entry.

200,000 calls; same precompilation, CPU and three-sample protocol as above.
`calls7-boundcall-before` (deduplicated constructor lookup) versus
`calls7-boundcall-context`:

| Driver | Before M | After M | Saved/outer call |
| --- | ---: | ---: | ---: |
| Bound, no prefix | 177.397 | 164.999 | 61.99 |
| Bound, one prefix | 179.203 | 166.808 | 61.97 |
| Bound, four prefixes | 176.813 | 164.614 | 60.99 |
| Arguments observer | 337.406 | 325.002 | 62.02 |
| Generic/wide actual list | 348.890 | 335.346 | 67.72 |
| Two bind layers | 234.829 | 210.019 | 124.05 |
| Wide prefix control | 298.757 | 298.761 | -0.02 |
| Method control | 160.796 | 160.799 | -0.01 |

Construction drivers save another approximately 59 instructions per selected
wrapper; unchanged entries remain flat. Twelve default/unoptimized JS variants
pass, covering arguments aliasing and snapshots, strict/sloppy/arrow receivers,
wide lists, construction, exceptions and repeated stack overflows with recovery.
A relative-capacity regression also verifies that bound recursion consumes both
a wrapper and a target level with scalar lowering enabled and disabled.

## Next work

Final matrix, release, Zoo, preparation/page/startup and filtered tier 0 checks
are in progress. Numeric argument boxes, scalar ABI spills and the QuickJS
startup/RSS/fault gap remain. Metadata reuse needs an aliasing proof: derived
super() mutates current_constructor, so unrestricted sharing is unsafe.
