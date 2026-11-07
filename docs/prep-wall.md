# Preparation emission and placement storage

Branch `agent/prep-wall`, based on `4afda3b4`. This deliverable addresses the
emission/placement rows in mem-retained's fault attribution, preserving the
previous eager-compile name-cache repair.

## Implementation and cost model

Preparation runs once per script, with thousands of descriptors and recipes.
The expensive work was growing/copying packed bytes and relocation vectors,
plus retaining general 128-byte recipe buffers for much smaller records.

- Direct units stage owned raw segments and keep canonical name bytes solely
  in the name map. Finalization releases the map buckets, sorts the required
  name directory, and merges names/raw segments in address order into one
  exactly reserved payload. Only alignment gaps are zero-filled. Each segment
  is copied once; its allocation is released immediately after copying.
- Closure recipe sizes follow descriptor flags and the fixed instruction
  widths. Builders reserve their exact final length, including the terminator;
  debug assertions check that the size model matches emitted code.
- Deferred helpers use an exact 56-byte stride (20-byte descriptor, 35-byte
  recipe, one padding byte) in one block. Their immutable recipe template is
  constructed once with the general builder. Known helper counts also reserve
  the function/context/stub/patch output vectors.
- A direct-only prepass reserves relocation and name-use output, including
  directory entries and the remaining root setup. Debug assertions check
  placement counts. Native candidates can alias and retain incremental sizing.
- Segment patches use a dense descriptor-indexed cache. Sorted direct segments
  need one binary search per patched body; unsorted/hinted input has a correct
  first-match fallback. The cache dies before final assembly.

The old u32-to-PreparedBody map row was already fixed by the dense body table
at the starting head. Static-name map reservation was also already present;
both are retained. Immediate packing and ordinary native segment placement
remain available. No serialized format or cache identity changes.

## Memory accounting

Base.js: final payload 4,445,712 bytes. Staged raw length/capacity is
3,874,095/4,004,958 bytes, versus 5,067,956 capacity before exact recipe sizing.
The segment table has 15,174 entries, capacity 16,384 (32 bytes per entry).
Relocations finish at 174,130 entries/capacity, versus capacity 266,720 before
(16 bytes per entry). Name uses finish at 64,372/capacity 64,372, versus 65,536.
Canonical name keys still own 516,478 bytes, plus their map/directory metadata.

TypeScript: final payload 5,591,928 bytes. Raw length/capacity is
3,705,009/3,805,696 bytes; 13,407 segments, capacity 16,384. Relocations finish
at 225,396/capacity 225,396 versus 262,144 before; name uses at 69,619/capacity
69,619 versus 131,072. Canonical name keys still own 1,826,706 bytes.
The former packed buffer grew to capacity 8,388,608 before final trimming.

These capacities are not summed as a resident-memory saving: their lifetimes
and allocator reuse differ. Final assembly temporarily overlaps remaining raw
segments, the final payload, and the owned name directory. Parsing can still
set process peak RSS. All staging/index storage is request-scoped; the only
new process-lifetime value is the bounded 35-byte recipe template and its
operand offset. No new host/Wasm crossings or source copies are introduced.

## Measurements

Controlled release comparison against the starting head's saved probe, cached
runtime and cold scripts, one compiler/Rayon thread. Final run: CPU 5, nine
alternating samples per input/policy, medians. Whole-process wait4 values:

| Script | RSS KiB before → after | Minor faults | User ms | System ms |
| --- | ---: | ---: | ---: | ---: |
| base.js | 79,280 → 79,856 | 19,385 → 19,196 | 123.11 → 122.65 | 38.88 → 37.84 |
| typescript.js | 108,376 → 108,496 | 29,162 → 28,397 | 187.50 → 193.08 | 56.60 → 53.69 |

Process faults fall 1.0% / 2.6%; RSS changes +0.7% / +0.1%. Warm one-line
floor RSS is 31,528 → 31,684 KiB (+0.5%). RSS is effectively flat, rather
than evidence of a resident-memory saving from lower buffer capacities.

Acknowledged preparation-window counters, separate processes from wait4:

| Script/configuration | Faults before → after | Instructions M | Cycles M |
| --- | ---: | ---: | ---: |
| base.js / CLI | 16,576 → 15,766 | 862.10 → 865.79 | 632.96 → 606.50 |
| base.js / Bowser | 15,964 → 15,982 | 862.03 → 865.79 | 729.39 → 714.10 |
| typescript.js / CLI | 22,633 → 21,869 | 1,347.45 → 1,348.12 | 1,175.27 → 1,128.06 |
| typescript.js / Bowser | 22,639 → 21,869 | 1,347.51 → 1,348.09 | 1,582.35 → 1,600.98 |

Instructions rise 0.44% on base and 0.04–0.05% on TypeScript. Bowser window
faults are flat on base and down 3.4% on TypeScript; CLI faults fall 4.9% /
3.4%. Final cycles range −4.2% to +1.2%; shared-host timings remain noisy.
Earlier CPU 14 samples had a busy test process on SMT sibling CPU 30 and
unstable cycles/RSS floor. Those receipts are retained, including a +6.7%
aggregate Bowser-base cycle result across two seven-sample runs; CPU 5 is the
final repeat, not a claim that every earlier timing improved. Base's old
packed-growth faults are bimodal, so its window saving is configuration-
and allocation-reuse-dependent. Receipts: `rss-quiet.json`, `window-quiet/`,
`rss-exact*.json`, `window-exact*/` under the scratch directory.

Release CLI `size -A`, same build command before/after:

| Section | Before bytes | After bytes |
| --- | ---: | ---: |
| `.text` | 46,842,272 | 46,823,904 |
| `.text.ferroscript_startup` | 1,553,450 | 1,555,930 |
| Combined text | 48,395,722 | 48,379,834 |

Text decreases 15,888 bytes. Probe text also decreases 10,176 bytes. Receipts
and binaries are under `target/emission-faults/`; allocation diagnostics are
separate from performance samples. Initial samples with a relative cache path
were discarded because the runtime cache requires an absolute path.

## Validation and handoff

The packed/segmented byte oracle passes all 28 fixture/mode/id-base
combinations, including immediate and staged packing, nonzero descriptor
bases, Unicode/lone surrogates, captures, classes and named/async/generator
functions. It compares payload bytes and all name, relocation and lazy-site
metadata; staged finalization also releases its segment table.

Encode-checked linked corpus, threshold 2, filtered to
`tier0-named-site-closures`, `tier0-class-body-context`, and
`tier0-eval-expressions`: six cases (default/unoptimized), 193 interpreter
entries, 63 compilations, zero failures. Exact sizing assertions pass.
`git diff --check` and `scripts/agents.py check --path .` pass.
No checkpoint, full corpus, Zoo, perf gate or Test262 run was performed here.

Integrator Test262 directories: `language/expressions/function`,
`language/expressions/class`, `language/literals/string`.

Remaining costs: symbolic bodies still own emission buffers; final packing
still copies raw bytes and names once; canonical-name hashing/ownership and
link-time guest-memory copying remain. The count prepass adds a small operand
walk. Unsorted hinted segments fall back to a search on first use per body.
Next step is integrator lane-check and merge-queue validation, particularly
small-script/eager RSS and the cycles gate under quiet conditions.
