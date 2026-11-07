# Bowser floor: opt-in ELF startup linking

Local control: `75b47ba4`, after the required `test262/trunk` merge.
**The 24 MiB / 1.2k-fault target remains unmet. No dependable peak-RSS or
broad runtime speed win is established.** This deliverable supplies the
embedding final-link configuration and reduces ELF relocation input size.

## Floor split first

A warmed print preparation snapshot, taken at the probe's JSON write before
its live objects are dropped, contains approximately:

| Resident category | MiB |
| --- | ---: |
| Host executable text | 12.6 |
| Native Wasm executable mappings | 5.9 |
| System executable mappings | 1.7 |
| Anonymous heap/stacks, excluding guest GC | 4.3 |
| Guest linear memory and GC | 0.7 |
| Other mapped data, including private COW pages | 8.9 |

This is mapping residency, not peak RSS or requested allocation bytes. Guest
linear memory includes file-backed COW initialization. Scratch LD_PRELOAD
code copies `/proc/self/smaps` on the first stdout write; benchmarks do not
load that observer. Native artifact residency varies between snapshots.

The optional engines are already lazy in the library. The probe explicitly
uses RegExp, Intl, Temporal and normalization in a throwaway Store; removing
that work would change the workload. Native artifacts already use file-backed
mapping. The public owned `Runtime.wasm` image still costs about 1.5 MiB / 366
faults according to the earlier attribution in `docs/fault-sites.md`.

## Change and adoption

`FERROSCRIPT_HOST_STARTUP_LAYOUT=all` opts package examples into the existing
CLI startup placement script. Default CLI placement is unchanged. An
independent `FERROSCRIPT_ELF_RELR=1` opts package targets into packed relative
relocations; it defaults off because deployment loaders must support DT_RELR.
Both retain the optimized x86-64 Linux guards. Cargo tracks both environment
variables, including their removal. No runtime allocations, ownership,
identity, cache lifetime, Wasm format or lazy-cache identity changes.

Dependency link arguments do not propagate to an embedding executable.
**Bowser must adopt the final-link flags in `docs/embedding-startup-layout.md`
for the candidate numbers below to apply.** The probe source and its warming,
compilation and measurement work are unchanged.

Instruction and fault profiles were collected. An experimental extension of
312 placement hints did not produce a repeatable additional benefit and was
reverted. The shipped linker script is unchanged.

## Measurements

All scratch and frozen binaries are in `target/bowser-layout/`. Builds use
`agent-cargo.sh` with the release-equivalent overrides in `build.sh`; the
candidate additionally sets both opt-ins above. Measurements pin CPU 15 under
its host measurement lock, with one compiler/Rayon thread, warm fixed caches
and cold script preparation. Compilation is excluded from runtime metrics.
The supplied main binaries were frozen from the `9dc1de08` probe/CLI links;
main-relative differences also include merged changes, not just this patch.

`rss-measure.py`, 15 interleaved repetitions, median faults / least peak KiB:

| Source | Local control | Candidate |
| --- | ---: | ---: |
| print(0) | 2,209 / 31,916 | 2,175 / 29,612 |
| base.js | 16,562 / 72,044 | 16,534 / 69,468 |
| typescript.js | 23,611 / 97,464 | 23,741 / 95,308 |

An earlier 11-pair run gave faults 2,207→2,107, 16,560→16,531 and
23,764→23,580. RSS minima were 32,000→33,216, 71,952→64,952 and
97,428→95,444 KiB. Small-script RSS can vary by 2–3 MiB; these minima do not
prove a peak-RSS reduction. Print/base fault reductions are small; TS varies.
Paired repeat user+sys ms: 11.2→11.1, 129.8→131.5, 204.8→205.7.

Seven-run `vs-quickjs.py`, faults / least peak MiB:

| Workload | Supplied main | Local control | Candidate | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| print preparation | 2,071 / 34.5 | 2,148 / 34.6 | 2,095 / 32.3 | 232 / 15.6 |
| base preparation | 16,437 / 72.7 | 16,515 / 71.9 | 16,447 / 71.5 | 8,603 / 34.9 |
| TS preparation | 23,484 / 97.7 | 23,560 / 96.8 | 23,494 / 96.6 | 16,638 / 66.2 |
| CLI page | 16,357 / 64.7 | 16,408 / 65.1 | 16,406 / 65.0 | 8,651 / 35.0 |

Candidate / QuickJS median wall seconds: print .013/.001, base .161/.159,
TS .248/.239, page .189/.174. Cross-run clocks vary; no speed win claimed.

Three Bowser `prepare-measure.py` total windows, control→candidate:
base instructions 878,405,388→878,399,006; TS 1,335,107,798→1,335,180,662.
Cycles 581,562,217→587,348,846 and 931,702,067→950,149,619; user-window faults
13,046→13,045 and 17,243→17,078. Wasm stays 285,282 / 355,899 bytes,
with 4,096-byte entry text. Startup linking does not reduce preparation work.

A later paired resident snapshot is 32,852→29,956 KiB: executable mappings
19,996→18,108; mapped data 8,024→7,012; anonymous mappings 4,832→4,836.
Host text specifically is 12,668→10,752 KiB. This supports a reduction in
resident file pages at that instant, separate from the noisy process peaks.
Probe ELF shrinks 934,304 bytes; CLI ELF shrinks 1,786,392 bytes. Probe dynamic
relocation records shrink 947,808→13,104 bytes; CLI 1,811,616→25,144 bytes.
The relocated pointer pages remain; packing cannot remove their write faults.

## Validation, risk and next step

The filtered independent corpus at threshold 2 passes for `regexp-engine.js`
and `intl-number-format.js`, both default and unoptimized compiler options,
with both ELF opt-ins enabled. The page harness and all measurement commands
complete successfully. `agents.py check --path .` and `git diff --check` pass.
No checkpoint gates, full corpora or Test262 were run. Suggested lane-check
directories: `built-ins/RegExp/prototype/test` and
`intl402/NumberFormat/prototype/format` (Intl requires the intl402 scope).

Risk: RELR requires a compatible deployment loader; it is never enabled by
default. Placement hints may miss another compiler's symbols safely.
Next: expose an embedding metadata/borrowed-image API that avoids the owned
runtime Vec on native-cache hits, preserving the existing public mutable Vec
API. That directly targets the attributed 366 faults / 1.5 MiB; callers must
adopt it. Retain the warming workload and measure peaks as well as end residency.
