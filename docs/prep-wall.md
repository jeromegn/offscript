# Compact Wasmtime string interning at process startup

Branch `agent/prep-wall`, session base `a450607c` after merging
`test262/trunk`. The <=4 ms CLI CPU / <=7 ms Bowser probe wall targets remain
unmet. This session changes process/module startup, not per-script execution.

## Change and cost

Wasmtime's `StringPool` now indexes strings with `hashbrown::HashTable<Atom>`
and its existing randomized fast default hasher. Each bucket holds a four-byte
Atom; comparisons read the owned string through that Atom and check full string
equality. Previously deserialization sorted an Atom vector with full string
comparisons, while insertion materialized a separate borrowed-key hash map.

The new path hashes each decoded string once, skips sorting and the later map
conversion, and directly retains the first occurrence of duplicate strings.
Duplicate-heavy arbitrary input transfers boxes into a right-sized pool so
input-count reservation does not persist. Ordinary insertion uses the same index. Clones reserve once and still own their
strings independently. Borrowed `'static` keys, lifetime transmutes and the
manual destruction order are removed. Fallible index reservation precedes
insertion into string storage; no additional persistent cache or roots exist.

Memory tradeoff: an immutable pool previously used four bytes per index entry.
The new table uses four bytes per bucket plus one control byte, empty buckets
and a short control suffix; power-of-two sizing and 7/8 maximum occupancy give
roughly 5.7–11.4 bytes per live entry for larger unique-string pools. Mutable pools formerly stored a string
slice and Atom per bucket, so their index gets smaller. Boxed string payloads,
per-string allocation and serde UTF-8 validation remain. This is a structural
cost account; only the whole-process RSS measurements below assess peak memory.

The serialized sequence, Atom numbers/order, duplicate interning, name lookup,
clone independence and mutable behavior remain compatible. No unit/native
serialization format change or cache identity bump is required. The randomized
fast hasher is not cryptographic and does not provide SipHash's attack resistance.
Bowser must use the same patched `wasmtime-environ`; no new linker flag is needed.
Existing default RELR deployment requirements remain in
`docs/embedding-startup-layout.md`.

## Measurements

Release CLI/probe built through `scripts/agent-cargo.sh rustc --profile release`.
The probe uses default features, matching supplied main and same-source controls.
Receipts and controls are under `target/startup-atoms/`; measurements use CPU 14
and its shared flock. Each executable seeds its own absolute-path runtime cache.
`*-compacted*` receipts are the final matching-default, runtime-warm results;
`*-warm*` is the repeated window before duplicate-capacity compaction.
Earlier probe-native-allocator and relative-cache-path RSS runs are invalid and
excluded. The first CLI-only CPU 15 comparison is valid separately.

101 randomized interleaved repetitions on CPU 14 (medians; wall includes
spawnrss/taskset overhead):

| Workload/metric | Supplied main | Same-source before | Candidate |
| --- | ---: | ---: | ---: |
| CLI print(0), wall ms | 9.244 | 8.720 | 8.213 |
| CLI print(0), CPU ms | 8.231 | 7.690 | 7.203 |
| Bowser print(0), wall ms | 15.932 | 15.619 | 15.784 |
| Bowser print(0), CPU ms | 14.757 | 14.440 | 14.647 |

CPU 15's earlier 101-run CLI-only comparison was 10.734 / 10.125 / 9.695 ms CPU.
The earlier CPU 14 window was 7.679 -> 7.528 ms CLI CPU and 15.594 ->
15.201 ms probe wall. CLI CPU improves 2–6% across windows; probe wall/CPU
results are mixed, so no probe timing win is claimed.

Whole-process user instructions, 21 repetitions:

| Workload | Supplied main | Same-source before | Candidate |
| --- | ---: | ---: | ---: |
| CLI print(0) | 37.585M | 31.928M | 29.204M |
| Bowser print(0) | 75.676M | 69.601M | 66.767M |

This change saves **8.5% CLI / 4.1% probe** instructions against its same-source
control. Main-to-candidate differences also include previously landed changes.

`prepare-measure.py`, three repetitions, Bowser total window:
base.js **919.496M -> 906.682M** instructions; TypeScript
**1,386.449M -> 1,365.530M** (supplied main -> candidate).

Nine interleaved page repetitions, runtime warm and script units cold:

| Metric | Supplied main | Same-source before | Candidate |
| --- | ---: | ---: | ---: |
| Wall median, ms | 192.818 | 192.040 | 203.321 |
| CPU median, ms | 190.448 | 187.502 | 196.860 |
| User instructions | 1,225.282M | 1,209.776M | 1,205.494M |
| Least peak RSS, KiB | 65,800 | 66,284 | 67,740 |

An earlier nine-run page window gave control/candidate wall 170.967 /
169.435 ms and CPU 168.909 / 166.701 ms. Page timing is inconsistent; its
same-source instruction reduction repeats at 0.35%.

`rss-measure.py`, seven interleaved repetitions: base.js main/control/candidate
least peak RSS was 61,164 / 63,660 / 63,176 KiB; TypeScript was
85,424 / 87,984 / 87,524 KiB (control and main measured in separate windows).
No material RSS change is claimed; these differences are within host noise.
The initial seven-run TypeScript CPU medians were inconsistent. A 21-run
randomized comparison gave main/control/candidate CPU medians of
186.1 / 182.0 / 188.5 ms for base and 382.6 / 399.1 / 371.8 ms for TypeScript.
There is no repeatable TypeScript CPU regression; timing noise remains large.
No broad preparation CPU win is claimed.

`vs-quickjs.py`, seven-run final candidate/QuickJS wall medians: print(0)
17/2 ms, base.js 150/216 ms, TypeScript 263/266 ms, page 180/187 ms.
Separate head-to-head windows are noisy; they do not establish a page timing
win over main. Use the interleaved comparisons for attribution.

CLI/probe file sizes fall by 29,736 / 19,448 bytes against the same-source
control. CLI RELA remains 142 dynamic + 51 PLT entries; RELR is 2,545 words
covering 71,378 locations (before: 2,546 words / 71,362 locations). No loader
policy change or new loader-time benefit is claimed.

## Checks and handoff

- Focused Rust regressions cover empty/Unicode strings, duplicate Atom order,
  growth, mutable insertion, clone independence after source drop and postcard
  byte-for-byte round trips. The first invocation missed the wrapper's `--`
  separator and started unfiltered tests; it was stopped, not treated as a gate.
- Test262 `built-ins/Reflect/apply`: 18/18 variants pass both unoptimized and
  optimized. Use this directory for lane-check.
- No checkpoint gates or full corpus runs were requested or performed.
- Both focused string-pool regressions pass after duplicate compaction.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Next: profile remaining CLI sys CPU (about 4.2 ms in the final startup window)
and module metadata allocation. String storage still allocates one box per
decoded name; investigate contiguous storage only with construction/clone/
insertion and peak-RSS evidence.
Loader flags and relocation policy were already delivered in the previous
session; this patch leaves them unchanged.
