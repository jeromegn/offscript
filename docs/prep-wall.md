# Packed placement after compact wire

Branch: `agent/prep-wall`. Session baseline: `8d575829`, merged from
`test262/trunk` before work. The compact v2 relocation wire is already on
trunk. This session changes payload construction, with identical unit bytes
and the existing `tier0-compact-link-wire-lib-fix-v108` cache identity.

## Change and cost model

Large direct units previously retained thousands of owned raw segments,
then copied every segment into the final contiguous payload. Leaf headers
also needed an intermediate allocation. Base's baseline diagnostic reports
15,174 raw segments, 3,874,095 raw bytes, and a 16,384-entry segment capacity.

At 128 descriptors or more, placement now reserves its final payload after
body sizes are known, flushes existing staged segments, and places subsequent
bodies directly. Leaf headers are written into final storage without a
separate block. Packed addresses also allow direct root/operand patching.
Smaller scripts and native/general placement retain their existing paths.

The forecast includes aligned bytecode, the directory, distinct late literals,
and a setup allowance derived from binding counts. Literal sizing borrows
code units and resolves each distinct spelling once. This temporary set dies
before payload allocation; no new cache or process-lifetime retention exists.
Unexpected late/private-eval data retains ordinary growable storage. Final
payload capacity is trimmed, and immutable unit ownership remains unchanged.
The guest still needs its independent mutable data copy.

## Measurements

Release builds through `agent-cargo.sh rustc --profile release`. Baselines are
local copies of the supplied main probe/CLI at `8d575829`; candidate binaries
and final measurements are under `target/prep-pack-next/`. CPU 19, shared
measurement flock, one compiler/Rayon thread. Earlier experiments and strict
quiet samples remain under `target/prep-pack/`.

Five preparation-window medians, main -> final, Bowser configuration:

| Source | Unit Wasm bytes | Instructions | Window faults |
| --- | ---: | ---: | ---: |
| base.js | 285,280 -> 285,280 | 872,088,852 -> 874,930,162 (+0.33%) | 14,532 -> 14,403 (-129) |
| typescript.js | 355,897 -> 355,897 | 1,323,222,716 -> 1,327,014,493 (+0.29%) | 18,699 -> 18,723 (+24) |

Seven-pair `rss-measure.py` results, main -> final:

| Source | Least RSS KiB | Median process faults |
| --- | ---: | ---: |
| base.js | 75,456 -> 74,812 | 17,953 -> 17,865 |
| typescript.js | 100,884 -> 100,728 | 25,096 -> 25,144 |

No resident-memory win is claimed: RSS differences are below host noise.
The preceding sizing variant also reduced base preparation-window faults
(14,557 -> 14,405), with TypeScript approximately neutral. Instruction cost
increases slightly because the forecast adds a distinct-literal pass.

Seven-run `vs-quickjs.py`, final / QuickJS-NG; **timings are contaminated**:

| Case | Least RSS KiB | Faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: |
| base.js | 74,972 / 35,740 | 17,866 / 8,602 | 128.38 / 141.65 | 39.53 / 19.92 |
| typescript.js | 100,440 / 67,736 | 25,140 / 16,640 | 205.58 / 206.29 | 47.72 / 33.77 |
| page | 66,320 / 35,964 | 16,484 / 8,651 | 149.06 / 151.65 | 44.54 / 17.90 |

Mean sibling activity during preparation/RSS/head-to-head was 14.6%/11.7%/
11.4%. A strict quiet retry stopped after 73 attempted processes with an
incomplete cohort (no accepted base samples); discard it for timing claims.
The sys-time target is **not achieved**, and no CPU/wall speedup is claimed.

Probe `.text + .rodata`: 47,336,368 -> 47,357,552 bytes (+0.045%);
CLI: 60,451,808 -> 60,460,128 (+0.014%). Payload data remains 4,445,732
bytes for base and 5,591,928 bytes for TypeScript, separate from unit Wasm.

## Validation and next step

- Final library suite: 423 passed, 0 failed, 20 ignored (128.23 s).
- Encode-checked filtered corpus, threshold 2: 12 variants, 416 interpreter
  entries, 2 compilations, zero failures; both optimization variants.
- Independent filtered corpus, infinity: 12 variants, zero regressions and
  no below-threshold native compilation.
- Focused whole-module JS regressions: 6 passed across default/unoptimized.
- Packed-data byte oracle includes 400 leaf bodies and 160 Unicode/surrogate
  bodies, comparing bytes, names, relocations, sites and nonzero descriptor IDs.
- `git diff --check` and `scripts/agents.py check --path .` pass.
- No checkpoint gates, full corpora or Test262 were run in this lane.

Corpus filters: `tier0-packed-placement,tier0-packed-leaf-headers,`
`tier0-name-indices,tier0-linked-units.js,tier0-direct-tagged-templates.js,`
`tier0-direct-regexp-literals.js`.
Integrator Test262 directories: `language/expressions/function`,
`language/statements/class`, `language/expressions/template-literal`.

This is a small base fault reduction, with a measured instruction tradeoff;
TypeScript is essentially neutral on faults. Refresh fault attribution before
further packing changes: removing this copy eliminated only 129 window faults,
while guest payload copies, canonical-name ownership and fixed runtime costs
remain. There is no evidence that additional wire compression closes the
remaining roughly 20 ms base / 27 ms page observed sys gap to QuickJS.
