# Function-call runtime lane

Session starts at 22f652e2 (395a75f5 merged with test262/trunk); the reported
runtime-perf.md conflict is resolved with both lanes' evidence preserved.
No Test262 runs, pushes, stash operations, or gate-script edits.
Raw artifacts: target/runtime-calls/session5 and target/runtime-loop-work/calls5-*.

## Closure initialization

`fs_new_function_at` now initializes builtin/strict/source in `struct.new`,
rather than allocating an ordinary Function then changing those three fields.
The realm branch runs before allocation. A shared-layout guard preserves the
composed fallback for other Function layouts and generates identical helpers
for runtimes and independently linked units. No ABI or object-layout change.

Each creation still allocates one 48-byte Function. No new copy, cache,
retained root, or per-call allocation. Disassembly: helper 415 -> 320 native
bytes; frame 80 -> 48 bytes. This reduces repeated stores and spills, not the
live object count. No resident-memory saving is established.

Runtime precompiled and script units primed separately per binary/configuration;
three perf instructions:u medians, parallel CPUs 20–29, fixed 200,000 creations.
The session-start runtime-loop binary isolates this change.

| Driver | Before M instructions | Fused M | Saving/creation |
| --- | ---: | ---: | ---: |
| Ordinary closure | 140.517168 | 137.515950 | 15.006 |
| Capturing closure | 159.709284 | 156.708005 | 15.006 |
| Arrow | 203.288654 | 200.281000 | 15.038 |
| Object method | 338.676530 | 335.674182 | 15.012 |

Focused default/unoptimized regressions cover captures, arrow/strict receivers,
constructor return values, independent prototypes/property maps, function
name/length/source, and garbage collection. Linked drivers also pass.
Full 20-workload same-profile matrix: 253.806371 -> 253.808644G
(+0.00090%, flat); PDF.js -0.025%, TypeScript -0.004%, page -0.005%.
Runtime native text stays 8,597,504 B; portable Wasm +23 B. Linked encode-
checked CLI regression passes at thresholds 2 and inf. agents.py check passes.
The focused threshold-2 Rust corpus passes 4 cases (36 interpreter entries,
16 compilations, zero failures). Release/memory measurements are in progress.

## Constructor receiver dispatch

The bound-target walk now checks the proxy record inside the bound loop.
An ordinary constructor tests it only once after that loop. Proxies carrying
bound flags still stop before their scope is treated as a bound record.
No allocation, representation, cache, root or retained-capacity change.

Three warm instruction medians, 100k constructions, against the fused-closure
binary: ordinary `new P(i)` 142.373635 -> 141.877639M (-0.35%, 4.96/call);
class construction 165.944405 -> 164.643193M (-0.78%, 13.01/call). Method/scalar
controls differ by <=0.031 instruction/call. Native helper 293 -> 308 B;
portable Wasm and total native text are unchanged. Full matrix versus the
previous commit: 253.808644 -> 253.800660G (-0.0031%, flat); page -0.95%.

Sixteen focused default/unoptimized cases pass, including source metadata,
prototype/cache mutation, classes, nested bound/proxy constructors, revoked
proxies, argument forwarding and new.target substitution. New encode-checked
CLI case passes at thresholds 2 and inf.

## Constructor validation

Successful `fs_require_constructor` validation now has one cast/flag check and
a frameless return. An immutable function reference tails into the original
error body; identical failure branches share one copy. Call analysis follows
that exact cold body, preserving its effects and the previous protocol marks.
A Rust regression checks both observing and non-observing cold bodies. The
lazy cache identity includes constructor-guard-cold-exit-v1.

Three warm instruction medians, 100k constructions, versus receiver-dispatch
commit: ordinary 141.877639 -> 140.687412M (-0.84%, 11.90/call); class
164.643193 -> 163.449044M (-0.73%, 11.94/call). These include small startup
variation; unrelated controls differ by <=0.16 instruction/call.
Guard code: 3,238 -> 148 B; hot frame 112 -> 0 B; cold error code 1,548 B.
Full matrix 253.800660 -> 253.782961G (-0.0070%, flat): EarleyBoyer -0.27%,
RayTrace -0.21%, TypeScript -0.03%. Page +0.38% in this adaptive warm run.

Fixed cost: one immutable function reference per runtime instance; native
text +8,192 B (0.095%), portable Wasm +91 B, serialized image +8,488 B versus
the previous commit. Inlining the shorter guard expands some runtime callers.
No per-call allocation, argument copy, object field or growing cache is added.
Eighteen default/unoptimized focused cases and linked encode checks at 2/inf
pass. Earlier full library suite: 469 passed, 22 ignored. Final rerun pending.

## Mapped formal slots

`fs_map_argument` first checks the ordinary formal position (index + 1) and
its actual binding key in a local scope; all mismatches use variablemap_get.
Duplicate names, arguments shadowing, global aliases and alternate layouts
retain general resolution. No new allocation, copy, cache or lasting root.

Fixed five-formal drivers, 200k calls, three warm instruction medians:
actuals 0/1/2/3/4 save approximately 0/20/35/50/65 instructions per call.
Arity 4: 549.344403 -> 536.340865M (-2.37%). Reading/writing aliased formals
saves 65/call (-2.09%/-1.21%). Native text and serialized image are unchanged;
portable Wasm +80 B. Both 40-actual encode-checked CLI variants pass (2/inf);
14 focused default/unoptimized variants cover mapped/unmapped objects,
shadows, duplicates, large scopes, detachments, captures and collection.

## Inherited work and remaining costs

Earlier commits optimized small and wide call/apply forwarding, bound-argument
concatenation, native argument vectors, snapshots, and mapped-argument prologues.
See 395a75f5 for the previous full handoff and archived calls4-* artifacts.
Mapped prologues saved 746–874 instructions per compiled call versus that
session's frozen main, and 909–1,011 per interpreted call versus its transitional
wrapper path. Those are inherited results, not this session's saving.

Remaining: numeric call-argument boxing, split-call root spills, formal-slot
lookup, escaping snapshots and duplicate constructor checks. The all-axes
QuickJS goal remains open, especially peak RSS and page faults.
