# Direct-call library test repair

Both failures found after squashing round 2 at `449d550a` were stale test
expectations. Runtime behavior is unchanged by this repair.

`fs_lazy_install_code` accepts packed-record metadata, not `Function.strict`.
Its mask intentionally admits `PLAIN` (32), `AGNOSTIC` (64), and
`SCALAR_ENTRY` (128), so an argument of -1 stores 224. The compiler's
`compact_body_installs` first strips incoming Function flags, then adds 128
only for a non-fallback scalar table entry when feedback is enabled. The test
now checks this publication rule for constant and relocatable code indices,
both feedback modes, and nonzero table offsets. The registry test checks every
combination of the three bits, masks unrelated bits, preserves code zero and
large codes, and checks replacement and missing entries.

All packed-record consumers were inspected:

- `fs_lazy_scalar_code` masks `PLAIN | SCALAR_ENTRY` before comparison. It
  returns only a code index, and never compiles a missing entry.
- `fs_lazy_enter` masks `PLAIN` for call-budget accounting and copies only
  `PLAIN | AGNOSTIC` when healing a closure.
- `fs_new_lazy_function_at` likewise copies only `PLAIN | AGNOSTIC` into a
  newly created Function. The closure test checks both creation and healing
  with all packed flags present, including preservation of incoming strictness
  and source flags.
- `fs_tier0_deferred` uses only the low code word. `fs_lazy_body` removes the
  installed sentinel and returns the packed record unchanged.
- Rust's batch drain and unit linker consume only `fs_lazy_scalar_code`'s
  integer result; no Rust production code decodes the packed flag word.
  Realm classification recognizes the registry type but does not read flags.

There is no comparison of the complete packed flag word with `PLAIN` or
`PLAIN | AGNOSTIC`, and scalar metadata cannot reach Function flag consumers
through either closure-publication route.

The feedback test previously used one-function batches and drained requests
before installing the target. Round 2 intentionally leaves such external
targets generic (`compiled_call_targets` requires an already installed PLAIN
scalar entry). It now keeps the caller and recorded target in the same batch
and asserts their membership. Source-byte-offset assertions still cover the
callback parameter, Unicode prefix, and constructor. Target replacement and
forced GC still happen before native compilation. The assertion checks an
actual guard call in the emitted callback body. The emitted helper is now
`fs_local_direct_target` (or its agnostic variant when proved): validated
non-arrow feedback no longer needs the static method guard's receiver check.

The changes add only tests and comments. They add no runtime allocations,
copies, conversions, caches, host crossings, or retained data. Existing sparse
and dense GC-allocation bounds and the 48-byte ordinary closure-allocation
check remain in place. No runtime speed or resident-memory improvement is
claimed.

The four focused tests pass. The registry test measured 440 bytes for one
sparse partial page and its directory, and 8,360 bytes for 1,003 dense records
including GC headers. Closure creation still allocates exactly 48 bytes.
These are guest GC-heap measurements, not process resident-memory measurements.

The full library suite ran in the foreground with a log at
`target/dc-tests-lib.log`:

```sh
systemd-run --user --scope -q -p MemoryMax=24G -p MemorySwapMax=0 -- timeout 3000 scripts/agent-cargo.sh test --lib
```

```text
test result: ok. 509 passed; 0 failed; 24 ignored; 0 measured; 0 filtered out; finished in 180.68s
```

The extra passing test is the scalar-publication matrix.
`python3 scripts/agents.py check --path .` and `git diff --check` pass.
No Test262, push, or merge was performed.
