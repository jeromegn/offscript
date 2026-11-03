# Cold page compilation

The controlled input is YouTube's 10,775,508-byte public `kevlar_base_module,
kevlar_main_module,kevlar_base_sync_mod_chunk` bundle. Source SHA-256:
`8cf1da9fc43736ee089a614e7bfbbc119cbb7ea4daad42727afe6ea0b2a65a66`.
The input is saved outside the repository; neither the source nor generated
artifacts are committed. Measurements use Bowser's production native compiler
(OptLevel::None, Backtracking allocator, fuel/epoch/GC/exceptions enabled,
parallel compilation), with fresh engines and no module/function/artifact cache.
Linux cgroups impose 8 GiB memory and zero swap.

## Cause and change

One generated function was 1,228,806 Wasm bytes with 2,695 finalized locals.
The native profile attributed 194 s to this function, including 192 s in register
allocation. Most other functions took milliseconds or less.

Protected-region outlining treated every read anywhere outside the region as
an exceptional observation. Reusable constructor scratch was read later, but
overwritten before that later read. This unnecessarily kept many statement
runs together. Backwards liveness now follows normal and exception edges
separately, including catch fallthrough, outer handlers, branch destinations
and conservative loop backedges/raw-code handling. Locals actually observable
after an exception still cannot be written in an outlined helper. A barrier
statement is kept alone rather than stranding an otherwise safe run.

Long comma expressions are lowered iteratively and expose stack-neutral operand
boundaries; long `var` lists expose initializer boundaries. Both retain original
evaluation order and exclude suspending/derived/resource-managed contexts.
The other outlining validity checks remain in force.

## Results

| Metric | Before | After |
| --- | ---: | ---: |
| Frontend worker, one replay | 40.09 s | 38.97 s |
| Native compiler, quiet replay | 195.13 s | 3.41 / 3.42 / 3.51 s |
| Combined frontend + median native | 235.22 s | 42.39 s |
| Wasm bytes | 46,179,647 | 46,272,449 |
| Native bytes | 238,291,528 | 215,072,320 |
| Defined functions | 79,343 | 79,493 |
| Largest Wasm body | 1,228,806 bytes | 211,328 bytes |

Native compilation is about 57 times faster; the combined bundle compile is
about 5.5 times faster. Frontend timings are single replays and include process
startup/output transfer; they are effectively unchanged at this precision.
This is one bundle, not whole-page latency. Later downloads, other scripts,
linking and execution remain separate costs. The first profile was collected
while a frontend replay ran; the unprofiled native repeats above ran sequentially
before other tests/builds. First after-replay cgroup peak was 3,516,833,792 bytes;
the before/after native-repeat cgroup peaked at 5,982,916,608 bytes. Neither hit
its limit or recorded an OOM.

The before frontend produced the exact Wasm recovered from the previous cache
(`ddd8d8c19d7f27d37ce4ac7e905468edeaddc04e2aaddaf3eb16e278ae7feb7b`).
The after Wasm hash is
`b84c40065a3998cef622724e1d1a65c3233594803a4619e6dd6af26471990bfd`.

## Regression coverage

`large-minified-sequences.js` checks initializer hoisting, evaluation order,
exceptions, surrounding expression operands, this/arguments and closures.
`large-protected-constructions.js` checks repeated construction, new.target,
catch/finally observations and an early return with a surviving closure.
Both run with optimized and unoptimized options. The independent-script unit
test also executes these paths through relocatable modules and checks that
the generated functions stay bounded. Outliner unit tests distinguish dead
scratch, handler reads, post-catch reads/overwrites, rethrows and branch targets.

The changes only apply to marked large bodies. Ordinary bodies have no liveness
pass or new outlined calls. Production register allocation and security checks
are unchanged. Remaining cold time is predominantly parsing/lowering/emission.
