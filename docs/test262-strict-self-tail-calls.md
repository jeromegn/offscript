# Strict named-function self tail calls

Strict named function expressions can now replace the current Wasm frame for a
direct self call in return position. The binding must be unshadowed. Calls
inside protected exception-handler bodies, `for...of` bodies or resource scopes retain
ordinary call behavior so that observable cleanup is preserved. This is a
limited implementation: mutual recursion and other call targets still need
proper tail-call support.

The matched pinned tail-call selection covered 34 variants. The baseline had
30 runtime crashes and four compiler-unsupported variants; the candidate
passed 17, with 13 runtime crashes and the same four compiler-unsupported
variants. All changes were crashes becoming passes, including both fixed-sample
stack-overflow cases. Four focused runtime tests passed on the integrated
candidate, covering 100,000 recursive calls, argument evaluation and fresh
`arguments`, strict and sloppy receivers, shadowing, exceptions, and cleanup.
The fixed 559-variant sample improved from 454 to 456 passes: its two former
runtime crashes passed, and every other status matched. This sample is a
regression indicator, not a full-suite conformance percentage.

A subsequent extension propagates tail position through conditional branches,
the right side of comma expressions, and the selected right side of logical
and nullish-coalescing expressions. A structural scan leaves ordinary return
lowering unchanged when there is no supported self-tail call. In the same
34-variant selection, this raised passes from 17 to 24, with six runtime crashes
and four compiler-unsupported variants remaining. All seven changed variants
moved from runtime crash to pass. Five focused runtime tests passed, including
short-circuit values and side-effect order; the fixed sample remained at
456/559 with no status changes.

For the extension, three small programs without a newly supported tail
expression emitted byte-identical Wasm on both revisions. Five small programs
using the newly supported forms produced 161–199 fewer bytes each, out of
roughly 1.16 MB per module. An eight-pair ordinary-recursion process probe had
overlapping time ranges: median 2.295 s before and 2.298 s after. Each process
included Wasmtime compilation, so this does not isolate guest execution or
establish a runtime change.

A further extension guards non-spread dynamic calls and tagged-template calls
by exact current-function identity. It captures the callee, receiver and
arguments before the guard; a different target follows the ordinary call path.
The existing exception, iterator and resource barriers remain in force. On the
matched 34-variant selection this raised passes from 24 to 27, with three
runtime crashes and four compiler-unsupported variants remaining. The fixed
sample stayed at 460/559 with no status changes. These are targeted
measurements, not overall conformance. The complete pinned Proxy directory
(311 files, 607 variants) also retained all baseline statuses, including 508
passes.

In a six-pair, guest-timed microbenchmark against the Proxy-enabled baseline,
one million strict non-self return calls took 1–4.5% longer at the median across
zero to four arguments. The nonmatching scalar-call path retains the scalar
ABI and does not allocate an argument array for the guard. A separate no-tail
control showed no measurable slowdown. The hot benchmark's Wasm size decreased
from 1,197,361 to 1,196,717 bytes; these measurements do not establish general
application performance or code size. Live Wasm memory and allocation traffic
were not measured.

The compiler scans candidate function bodies when selecting the scalar call
ABI. A function with a direct self tail call keeps the generic ABI, allowing
Wasm `return_call` to discard its previous frame. Each call still creates fresh
argument and scope state; reusing mutable state would require an escape proof.
The additional compiler scan's time and temporary memory were not measured.
For two small individually compiled probes, ordinary loop/branch code produced
identical 1,158,623-byte Wasm binaries on both revisions; a strict self-tail
recursive counter decreased from 1,158,023 to 1,157,843 bytes. These probes do
not establish general application-size effects.

A quiet, alternating six-pair process probe ran byte-identical precompiled
Wasm for an ordinary loop and branch workload. Median wall time was 2.631 s on
the baseline and 2.626 s on the candidate; median process peak RSS was 822,464
and 820,986 KiB respectively. Differences were within the observed run
spread, so these results do not establish a performance or memory change. Wall
time includes CLI startup and Wasmtime compilation. Live Wasm memory and
allocation traffic were not measured.

Tail calls are also enabled in a `catch` with no corresponding `finally`, and
in a `finally` body, when no enclosing handler or cleanup must still observe
the call. Calls in protected try bodies and under enclosing cleanup barriers
remain ordinary calls. In the same 34-variant selection, the three remaining
runtime crashes became passes: 27 to 30 passes, with the four unsupported
variants unchanged. The fixed 559-variant sample stayed at 460 passes with no
status changes. Seven focused Rust tests passed, including 100,000 nested
calls, cleanup ordering, overridden completions, argument exceptions, and
exceptions observed by enclosing handlers. This changes eligibility at compile
time and uses the existing tail-call path; no new per-call allocation is
introduced by the barrier change. Runtime memory and performance were not
independently measured for this extension.
