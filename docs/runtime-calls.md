# Function-call runtime lane

## Current session

Starts at 8ab4a6b9, with the previous call-family wins already integrated.
Frozen main is 3759cba8; same-profile session-start comparisons isolate new work.
No Test262, merges, pushes or protected-path edits. Scratch stays in target/.

Runtime-loop builds use scripts/runtime-loop.sh and agent-cargo. Runtime and
unit caches are primed untimed before every measurement. Micro counts are
three-run perf instructions:u medians on CPUs 20–29; each driver makes 200k
calls (100k constructors/method calls). Matrix counts are one pass per build.
Sampled helper shares are estimates, not exact call counts. Whole-process
counts are compared only within the same host build profile.
Raw data: target/runtime-calls/session4 and target/runtime-loop-work/calls4-*.

## New changes

The mapping-handle prologue resolves the arguments binding once, creates the
same mapping as before, and passes that handle to parameter installation.
It avoids five repeated arguments-binding lookups in the five-formal driver.
The temporary nullable handle is cleared before body execution. Existing
scope-based helpers remain available to the interpreter. Duplicate formals
still map only their last position, and missing actuals stay unmapped.
Environment analysis retains the mapped-arguments escape marker. The lazy
cache identity is bumped for the new generated prologue/imports.

| Actual arguments, five formals | Start / mapping-handle M instructions | Saved per invocation |
| --- | ---: | ---: |
| 0 | 541.438 / 412.068 | 646.85 |
| 1 | 620.633 / 492.657 | 639.88 |
| 2 | 647.241 / 519.863 | 636.89 |
| 3 | 674.173 / 547.402 | 633.86 |
| 4 | 699.981 / 573.807 | 630.87 |

Constructor/class/method controls are +0.01–0.02%; bound controls +0.01%,
effectively flat. Matrix: 254.069720 -> 254.074500G (+0.0019%, flat).
Warm page +1.17% varies with tiering; cold-page repetitions follow at release.
Native text remains 8,585,216 bytes; image +536 B and portable Wasm +220 B.
Release, memory and final checks follow below.
New mapping helper: 334 native bytes, 32-byte stack reservation. Create mapping:
1,041 bytes / 96-byte reservation. General scope map: 868 bytes / 64 bytes.

The shorter split-result wrapper experiment was rejected: identical runtime
native text SHA-256 d5180f620337a351, unchanged frames (112 bytes for arity 0/1;
128 bytes for arity 4), and less than 0.11 instruction/call difference.
The uncommitted experiment is kept only as a patch in the session scratch dir.

The non-null prologue guard skips all parameter-installation calls when no
mapping exists, and gives the inner helper a non-null reference. This saves
135.06 instructions/invocation with zero actuals, and 23.02–23.06 with 1–4.
Five-formal totals after both changes: 385.057 / 488.049 / 515.260 / 542.792 /
569.196M instructions at actual arities 0–4. The inner helper shrinks from
334 to 297 native bytes, with the same 32-byte stack reservation.
Its ABI change bumps the lazy identity again. Encode-checked CLI aliasing
regression passes; whole-module and linked corpus checks are queued.

The guarded first-slot lookup saves another 91.96–92.00 instructions per
invocation. It checks a local scope, the first binding key and the stored
ArgumentsObject before bypassing normal lookup. Other layouts (including
interpreter activations), globals and shadowed values retain normal reads.
Final runtime-loop totals are 366.665 / 469.657 / 496.860 / 524.397 / 550.802M
at actual arities 0–4. Creation helper grows 1,041 -> 1,505 native bytes;
its 96-byte stack reservation and the 8,585,216-byte text section are unchanged.
Encode-checked CLI aliasing assertions pass. Release and broader tests follow.

The host prologue builder extends its grouped instruction body from fixed
arrays rather than building a temporary Vec per mapped formal. That removes
five explicit temporary Vec constructions for a five-formal function; no
isolated host CPU/RSS benefit is claimed. Runtime Wasm and native text hashes
are identical before/after this cleanup, and micro deltas are under 0.1
instruction/call. The full final runtime-loop matrix is 254.085249G (+0.0061%
versus session start, effectively flat).

## Correctness and memory audit

Ten focused whole-module default/unoptimized variants pass. Direct CLI aliasing
regressions pass, including independent activations, actual/formal mismatches,
duplicates, shadowed arguments, mutation, delete and accessor detachment,
strict functions and default parameters. Filtered tier-0 checks are in progress.

No new allocation, copy, map, cache, object field or long-lived root is added.
The arguments snapshot, mapping and slot array retain the existing ownership
and sizes. Formal-slot lookups, incoming JSArgs and the independent escaping
snapshot remain. Lower transient work alone does not establish lower RSS.

## Previous work

cf11ee76 bulk call/invoke suffix copy; fb6a342d scalar small apply;
762d61cc fixed native argument initialization; 979b5be5 fixed snapshots;
1a8e6b62 direct local mapped reads. Detailed prior measurements and validation
are preserved in 9e20976b:docs/runtime-calls.md. Startup/RSS still trail QuickJS;
the overnight all-axes objective remains open.
