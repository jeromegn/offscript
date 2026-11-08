# Process startup: packed names with an Atom hash index

Branch `agent/prep-wall`; merged `test262/trunk` at `3863e959` with merge
`fdd3434b`. The inherited `6c17b763` index implementation is reconciled with
trunk's contiguous decoded-name storage in this session. The <=4 ms CLI CPU /
<=7 ms Bowser probe wall targets remain unmet.

## Change and cost

Wasmtime `StringPool` retains trunk's contiguous decoded text and per-name end
offsets, replacing its sorted Atom vector and mutable borrowed-key map with
`hashbrown::HashTable<Atom>`. Full string equality resolves collisions; the
existing randomized fast default hasher hashes each decoded name once. Ordinary
insertion uses the same index. Deserialization no longer sorts names, and first
insertion no longer converts the entire pool to a borrowed-key map. Unsafe
lifetime extensions and manual destruction order disappear.

Clones independently copy packed text, offsets and later boxed names, then
rebuild their Atom index. Packed storage survives cloning even after insertion.
Arbitrary duplicate-bearing serialized sequences use the general interning
fallback, retaining first-occurrence Atom order and capacity proportional to
unique names. The temporary packed input and partial index are then released.
Fallible reservation precedes mutation; there are no new caches or roots.

Storage tradeoff: the immutable index grows from four bytes per name to four
bytes per hash bucket plus control bytes and unused buckets. At 7/8 occupancy
with power-of-two sizing this is roughly 5.7–11.4 bytes per name for large pools.
The previous mutable map stored a string slice plus Atom per bucket. Packed
text and `usize` end offsets are unchanged. Later insertions still allocate one
box per name; serde still validates UTF-8. RSS below measures the whole process,
including allocator capacity and temporary copies, rather than inferring it
from allocation counts.

Serialized bytes, Atom IDs, string ordering, lookup, cloning and mutation stay
compatible. No unit format/cache identity change is needed. Bowser must copy
the patched `wasmtime-environ` and its `hashbrown` default-hasher feature. RELR
is already the optimized Linux x86-64 package default; downstream final-link
requirements remain in `docs/embedding-startup-layout.md`.

## Measurements

Release CLI and default-feature probe built with `scripts/agent-cargo.sh rustc
--profile release`. Same-source control is the merge result before the combined
index change. Supplied main is `92eb6800`. All measurements use CPU 14 and its
shared flock, warm per-executable runtime caches, and scratch under
`target/startup-packed/`. Short-script windows randomize executable order.

101 repetitions per window; medians, milliseconds:

| Metric | Main | Control | Candidate |
| --- | ---: | ---: | ---: |
| CLI wall, first / repeat | 9.152 / 9.252 | 8.856 / 8.844 | 7.991 / 8.268 |
| CLI CPU, first / repeat | 8.122 / 8.208 | 7.807 / 7.820 | 6.924 / 7.255 |
| Bowser wall, first / repeat | 15.799 / 16.230 | 15.406 / 15.855 | 14.081 / 14.866 |
| Bowser CPU, first / repeat | 14.635 / 15.055 | 14.219 / 14.682 | 12.961 / 13.729 |

Against the same-source control, CLI CPU improves 7–11% and Bowser wall 6–9%.
Whole-process user instructions, 21 repetitions: CLI **37.429M -> 28.088M**
(-25.0%); probe **74.007M -> 64.533M** (-12.8%). Main counts are
37.584M / 75.674M. Repeated counters agree within 0.01%.

`prepare-measure.py`, three repetitions, Bowser preparation window:
base.js **909.183M -> 909.108M**, TypeScript **1,369.807M -> 1,369.733M**.
CLI windows also change less than 0.02%; these windows exclude startup work.

Page, runtime warm and script units cold, 21 interleaved repetitions:

| Metric | Main | Control | Candidate |
| --- | ---: | ---: | ---: |
| Wall median, ms | 176.835 | 173.682 | 172.975 |
| CPU median, ms | 174.446 | 171.403 | 170.921 |
| User instructions | 1,225.133M | 1,210.970M | 1,201.206M |
| Least peak RSS, KiB | 66,228 | 65,928 | 67,080 |

The earlier nine-run page window gives control/candidate 186.709 / 173.217 ms
wall and 1,211.002M / 1,201.217M instructions. Instruction savings repeat at
0.81%; page timing is noisy. Page RSS gaps are 3.0 MB then 1.1 MB; no memory
improvement or repeatable material regression is claimed.

`rss-measure.py`, seven interleaved repetitions, control -> candidate least
peak RSS: base.js **64,304 -> 63,972 KiB**, TypeScript **88,292 -> 88,264 KiB**.
A separate main comparison gives **63,432 -> 60,764 KiB** and
**87,484 -> 85,344 KiB**. These differences are within host RSS noise.

`vs-quickjs.py`, seven repetitions, candidate / QuickJS median wall ms:
print(0) probe **14 / 2**, base.js **146 / 169**, TypeScript **243 / 248**,
page **180 / 181**. The short-script target remains well behind QuickJS.

CLI/probe files shrink **42,472 / 23,384 bytes** against control. CLI relocation
tables remain 142 RELA entries plus 51 PLT entries and 2,546 RELR words,
covering 71,412 -> 71,417 relative locations. `LD_DEBUG=statistics`, 101
interleaved `--version` runs: median loader startup cycles are 93,820 ->
96,250 (main 96,142). This microsecond-scale difference gives no evidence of
a loader improvement; there is no new relocation policy.

## Checks and next step

Focused checks cover packed Unicode/empty/NUL names, duplicate ordering,
round-trip bytes, clone independence after source drop and hash-index growth.
The packed-storage regression now inserts 4,096 later names before cloning.

Four focused Rust regressions pass (`string_pool` and `decoded_module_strings`
filters). Test262 `built-ins/Reflect/apply`: 18/18 variants pass both without
optional optimizations and with `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`. Use this
directory for lane-check. `scripts/agents.py check --path .` and
`git diff --check` pass.
No checkpoint gates or full corpora are run by this lane.

Next: profile remaining startup costs after landing. CLI sys CPU remains about
4 ms and Bowser about 7 ms in these windows. Decoded packed-name hash indexing
still eagerly hashes every name; investigate demand-driven lookup only with
lookup-frequency measurements and bounded, thread-safe ownership semantics.
