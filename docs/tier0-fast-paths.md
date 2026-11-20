# Tier 0 interpreter: inline fast paths and fewer loop bytecodes

Measured on 2026-11-09, test262-profile builds, linked units, pure tier 0
(`FERROSCRIPT_TIER_THRESHOLD=inf`, `run --tiered`), instructions:u.

## Where the interpreter's time went

Against QuickJS-NG on the same scripts, pure tier 0 ran 2.2–3.0× the
instructions (1.45–2.2× the cycles) on app-objects, app-classes, app-json and
tooling-acorn.

**The loop.** `fs_tier0_loop` was 27–35% of the instructions. Its one
`br_table` dispatch costs about 20 instructions, about 9 of them moving
spilled loop state between stack slots. A register handler (`Load`/`Store`
through the `$fs_tier0_registers` table) costs about 20 more.

**The calls.** Arithmetic, comparisons and branches all called generic
helpers: `add`, `less_than`, `increment_number`, `ToBoolean`, `ToNumeric`.

**The bytecode.** `for (var i = 0; i < N; i++) { t = i; }` compiled to 14
dispatches per iteration:

```text
Load i; Store tmp; Number N; Less tmp; JumpFalse
Load i; Store t
Load i; Numeric; Store tmp2; Increment; Store i; Load tmp2
Jump
```

Every back-edge also called `fs_tier0_backedge`. The empty loop cost 846
instructions per iteration, against QuickJS's 241.

## Changes

**Inline fast paths (`tier0/runtime.rs`).** Each handler takes its common case
inline and calls the same helper otherwise:
- `+ - *`, comparisons and strict (in)equality on two Numbers;
- `++`, `--` and `ToNumeric` on a Number;
- `JumpFalse`/`JumpTrue` on the boolean immediates 0 and 1.

**Fewer bytecodes (`tier0.rs`).**
- A binary operator whose left operand is a register local, and whose right
  operand is a literal or another register read, reads the local in place,
  without a copy through a temporary. Nothing evaluated in between can
  change the local, so the order of evaluation is unchanged.
- An update expression whose value is unused keeps no old value and no
  separate ToNumeric; `increment_number` performs its own. This covers
  expression statements, `for` updates and non-final sequence items.

**Back-edges.** A back-edge counts heat inline, with the same test as
`fs_tier0_backedge`.

**Calls (`vendor/cranelift-codegen/FERROSCRIPT.md`).** The interpreter calls
`fs_call_scalar`, which has eight parameters, so four arguments go on the
stack. Each call stalled on a store that cannot be forwarded to the wider
load after it; Cranelift now stores the arguments as wide as it reloads them.

## Results

Instructions per iteration, before → after:

| Operation | Before | After | QuickJS |
| --- | ---: | ---: | ---: |
| empty loop | 846 | 592 | 241 |
| `t = o.x` | 954 | 700 | 317 |
| `f()` | 2,046 | 1,799 | 528 |
| `t = d + 0.5` | 1,130 | 826 | 289 |

Interpreted-call cycles fell from 2.99 G to 2.47 G (median) with the Cranelift
change; its instruction count is unchanged.

Workloads, pure tier 0, instructions (all outputs identical):

| Workload | Change |
| --- | ---: |
| app-number | −11.0% |
| tooling-acorn | −4.3% |
| zoo-richards | −3.7% |
| app-objects | −2.9% |
| app-classes | −2.6% |
| zoo-deltablue | −2.6% |
| app-json | −1.2% |

The cold tiered YouTube page is flat: 1.143 G → 1.149 G instructions, 0.148 →
0.144 s. It spends about 85% of its time in host-side preparation.

## What remains

- **Boxing.** `new_number` is about a quarter of the empty loop's remaining
  cost. Every result beyond 0–255 allocates; docs/small-integers.md would
  remove it.
- **Interpreted calls**, about 1,200 instructions each against QuickJS's
  287. The shared lazy trampoline and `fs_tier0_run` learn the callee from
  `current_function`, so interpreted functions observe the protocol: never
  marked plain, every call takes `fs_call_scalar_explicit`, and
  `fs_scalar_fallback` builds an argument array. A direct path would pass
  the callee explicitly and give tier 0 a scalar entry.
- **Globals and outer variables** read from a function walk the scope chain
  by name (`get_variable_slow`), about 14% of app-objects. A global-read
  opcode through the global cache would avoid that, but it must not apply
  where a direct `eval` in an enclosing function can shadow the global, and
  functions nested in eval code carry no marker in the emitter today.
- **Dispatch.** Moving the loop's `try` out of the hot path would gain at
  most 1–5% (measured by removing it), so the spilling comes from the
  function's size. A tail-call-threaded design, one small function per
  handler, is the structural option.

## Primary and extended dispatch

Append an instruction to `enum Op` in `src/tier0.rs` with no wire number and add its handler and operand length in the same logical order. It then has a two-byte encoding. Assign an unused primary number when a dispatch census demonstrates application frequency, or when a documented fixed-width patch needs a one-byte instruction. Count with `FERROSCRIPT_TIER0_OPCODE_COUNTS=1 FERROSCRIPT_TIER_THRESHOLD=inf` on the ignored `tier0_js_corpus` library test and the `interp_props child inf` application fixtures. Compare instruction costs with counting disabled. Preserve the numbers of existing primary instructions. Keep fall-through pairs and one-byte patch families on the same primary path. A new extended handler can use an existing helper when it shares an operation with a primary handler. On a wire change, version the runtime manifest and all independently restorable bytecode records listed below. Relative operand offsets start at the opcode byte immediately before the operands. Absolute jump targets point at the first byte of the complete instruction.

At `40042430` all 256 primary bytes were assigned. Of the 256 logical operations, 223 keep one-byte encodings. The other 33 share escape byte 121 (0x79), leaving **32 free primary bytes** and 223 free secondary bytes. Both `BuildLiteral` and `ApplyStringLiteral` keep their original bytes. `WithReadReference` and `WithReferenceThis` keep primary slots because they were the two most executed candidates in the original corpus census (798 and 730 arrivals). Each table branches directly to its handlers. Only a secondary handler advances the operand cursor past the prefix. The compiler calculates relocations and jump targets as it emits, and the deferred linker patches the same fixed-width primary instructions as before. The logical enum index selects a handler and its operand length independently of its wire representation. Duplicate primary bytes, reuse of the escape, and overflow of either table fail at compile time.

### Stored code

| Consumer | Previous → current | Rejection point |
|---|---|---|
| Runtime manifest, linked units and source-keyed private caches | 19 → 22 → 23 | The loader checks the manifest version. The ABI version also contributes to the runtime fingerprint, lazy source identity and cache filenames. |
| Shared tier-up history | `unit-v19` → `unit-v22` → `unit-v23` | Each lookup and index scan matches the full versioned stem, even when source, engine and function IDs match. |
| Disk tier-up batches and index | `fstierU1/I1` → `fstierU3/I3` → `fstierU4/I4` | The versioned stem isolates files. The record readers also check their own header before consuming executable metadata. |
| Deferred interpreter bodies | `fsbody3` → `fsbody6` | The body index rejects the whole old record before a body can be decoded or placed. |
| Raw linked bytecode directory | `tier0.link.v1/v2` → `tier0.link.v4` | The relocation reader rejects an incompatible directory before returning its offsets. The per-word relocation oracle uses a separately tagged v4 directory. |
| Embedder-owned lazy-unit link record | `fslazy2` → `fslazy4` → `fslazy5` | File and byte-slice restore share the prefix reader, which rejects old metadata before reading its data section. |

ABI 23 also separates the compiler that preserves Annex B catch captures
and linked TDZ names in promoted code. Embedder-owned lazy links contain
the free-name descriptors used for promotion, so restore rejects v4 links
even when passed directly as bytes. The on-disk tier-up reader rejects v3
native batches and their indexes. The root-link ordering is host-side and
sharing the constructor type affects generated Wasm. The interpreter body
encoding and raw relocation directory from the secondary dispatch remain
valid at v6 and v4. The private body cache also uses the versioned unit stem.

The development maps using manifest versions 20–21 and body formats 4–5 are also excluded. The history test inserts old-version batches into one shared history, holding source, engine and digest constant. The stored-body test uses the complete output of `40042430` for a function containing `delete legacyFlag`. Its old single-byte instruction is rejected at the record boundary. Disk batch tests carry valid old checksums. A lazy-link test restores a current record and rejects its previous header.

### Dispatch census

The census counts dispatch-table arrivals. A fused operation that falls straight through to its consumer contributes one arrival. For each of the 14 application workloads, Handlebars and Acorn, the count includes startup in a Browser child realm and one checked driver execution. The corpus runs each program with and without binding optimizations. The diagnostic runtime allocates an instance-owned array of 289 64-bit counters (2,312 bytes of payload, bounded by 4,096 bytes). Counting is opt-in. The default dispatch adds zero bytes of per-Store state. An extended occurrence adds one byte for the lifetime of its enclosing bytecode body.

| Feature | Operations | Extended | App dispatches | Corpus dispatches | App extended | Corpus extended |
|---|---:|---:|---:|---:|---:|---:|
| Literal values and arithmetic / comparison | 45 | 0 | 72,159,799 | 212,384,886 | 0 | 0 |
| Branches, returns and exceptions | 10 | 0 | 29,698,516 | 51,312,908 | 0 | 0 |
| Registers, binding resolution and environments | 50 | 8 | 100,980,882 | 415,939,679 | 0 | 8,149 |
| Objects, properties, enumeration and descriptors | 46 | 4 | 41,770,401 | 79,798,729 | 0 | 589 |
| Calls, closures, arguments and tiering | 46 | 7 | 15,243,084 | 43,215,340 | 0 | 643 |
| Destructuring, iterators, generators, disposal | 35 | 10 | 1,504,507 | 426,045 | 0 | 276 |
| Classes, super and private elements | 24 | 4 | 162,207 | 399,821 | 0 | 213 |

The extended operations accounted for **0 of 261,519,396** dispatches across the 16 Browser applications and **9,870 of 803,477,408** in the interpreter corpus at infinite threshold (0.00123%). The application counts for `BuildLiteral` and `ApplyStringLiteral` were 88,087 and 1,041,747 respectively. Feedback aliases that patch a single opcode byte remain primary regardless of their count at infinite threshold.

The 1,860-case integrated corpus exercised `with` more heavily than the selection corpus. Its most frequent extended operations were `WithEnter` (3,738), `WithTypeofName` (3,500), `WithWrite` (596), `Prototype` (589) and `DirectEval` (523).

### Matched interpreter measurements

The reference is `40042430`. Both builds used a linked Browser child realm, a pinned page thread and infinite promotion threshold with counters disabled. The micro rows give user instructions per iteration, median of three 8,192-iteration batches.

| Interpreter loop or property fixture | Before | After |
|---|---:|---:|
| declare | 534.3 | 533.3 |
| empty | 164.3 | 163.3 |
| top-declare | 1,224.6 | 1,223.6 |
| top-empty | 667.6 | 666.6 |
| brand-control | 661.4 | 658.4 |
| brand-key-only | 678.4 | 676.4 |
| brand-map-hit | 1,838.4 | 1,836.4 |
| brand-object-index | 1,303.4 | 1,301.4 |
| brand-public | 713.4 | 711.4 |
| brand-symbol | 1,431.4 | 1,428.4 |
| cb-target | 512.4 | 510.4 |
| op-absent | 398.3 | 398.3 |
| op-add | 934.4 | 934.4 |
| op-allocate | 434.3 | 435.3 |
| op-dense | 267.3 | 266.3 |
| op-dict | 311.3 | 311.3 |
| op-local | 210.3 | 210.3 |
| op-local-write | 242.3 | 242.3 |
| op-method | 466.3 | 463.3 |
| op-one | 282.3 | 281.3 |
| op-own | 259.3 | 259.3 |
| op-two | 290.3 | 289.3 |
| op-write | 305.3 | 305.3 |
| r1-call | 534.3 | 533.3 |
| r1-empty | 317.3 | 316.3 |

Each application row gives millions of user instructions per checked execution, median of three fresh Stores.

| Workload | Before (M) | After (M) | Change |
|---|---:|---:|---:|
| app-async-1 | 272.390 | 272.194 | -0.072% |
| app-classes-1 | 540.477 | 540.187 | -0.054% |
| app-eventloop-1 | 708.072 | 708.162 | +0.013% |
| app-functional-1 | 1,214.681 | 1,213.808 | -0.072% |
| app-generators-1 | 1,297.000 | 1,296.098 | -0.070% |
| app-json-1 | 1,580.843 | 1,580.746 | -0.006% |
| app-mapset-1 | 1,527.594 | 1,526.353 | -0.081% |
| app-number-1 | 1,981.750 | 1,981.494 | -0.013% |
| app-objects-1 | 605.378 | 604.919 | -0.076% |
| app-proxy-1 | 1,043.193 | 1,043.127 | -0.006% |
| app-templating-1 | 3,183.394 | 3,185.932 | +0.080% |
| app-text-1 | 1,645.126 | 1,643.588 | -0.093% |
| app-typedarray-1 | 5,620.583 | 5,616.684 | -0.069% |
| app-vdom-1 | 1,579.382 | 1,578.774 | -0.039% |
| handlebars-1 | 2,932.145 | 2,930.788 | -0.046% |
| tooling-acorn-1 | 11,119.093 | 11,122.094 | +0.027% |

The inherited-method call, identity callback and symbol-read callback are each three instructions cheaper, one instruction outside the requested absolute tolerance. Each of the other listed totals stayed within two instructions, with a largest increase of one. The declaration call still costs 370 instructions above its loop control. A version sharing a cold exit brought the micro rows within two but increased the event-loop workload by 0.396%. The independent switches kept all 16 workloads within 0.1%.

Single-stepping an extra iteration reproduced all three differences. The inherited-method loop went from 466 to 463 instructions, one fewer in `LoadForLess` and two fewer in `ProbeCallee`. The callback control went from 661 to 658 and the symbol read from 1,431 to 1,428. All changes in those traces were inside `fs_tier0_loop`. Each executed three fewer x86-64 `mov` instructions. Changes in `add` and `lea` counts offset each other. None of the three executed the prefix.

The Browser runtime Wasm grew by 242 bytes (2,177,944 → 2,178,186). Its native dispatch function shrank by 896 bytes (136,576 → 135,680). The complete serialized runtime shrank by 4,096 bytes (15,161,256 → 15,157,160). The compiler emits both branches directly in Wasm. A differential instruction trace of an unqualified delete attributed 11 instructions to the prefix and 25 to the `DeleteName` handler.

The JavaScript regressions passed 930 cases, the library passed 736 with 52 ignored, and the CLI passed 29. The encode-checked corpus passed 1,860 cases at each threshold, with 10,024 compilations at threshold 2 and zero at infinity. The agent worktree check passed. All 54 gate comparisons passed against `cand-40042430-ferroscript`. Each of the six Zoo programs produced byte-identical Wasm.
