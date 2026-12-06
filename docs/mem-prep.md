# WP4: remove the compatibility frontend

Base: `bf60c1d4`, after merging `test262/trunk`. WP1's `487f1bf1` is
present: backend scripts and callable eval both use checked oxc syntax;
there is no route into a compatibility parser or translator.

## Change and cost model

Removed both vendored parser/AST crates, jawsm's compatibility lowering,
its default feature, and every `boa_*` dependency/patch/lock entry. All
surviving dependency versions are preserved; Cargo metadata has zero Boa
packages. Removed the engine's catalog adapter, outliner, summary/shell
reconstruction, translator fields and owned source/position reconstruction
buffers. Symbol insertion uses `add_identifier_symbol` directly.

Deletion count: 62,583 removed; 62,267 net fewer lines.
The two vendor crates account for 48,526 deleted lines and jawsm's lowering
for 11,136. No protected runner, adapter, gate or agent script was changed.

The expected benefit is fixed compiler/code/build cost. Ordinary preparation
already bypassed this code. The obsolete coverage collector still allocated
a set per script and inserted every lazy stub despite its always-empty
catalog vector; that recurring work is gone. Diagnostics retain their empty
`scripts`/`coverage` arrays. No production allocation, copy, conversion,
cache, retained root or Wasm crossing was added. Unit/cache formats did not
change. There is no measured runtime RSS win from removing this dead code.

Position, page-determinism and layout tests now use owned types and production
oxc preparation. Constructor tests check its complete-bytecode policy.
Parser-only integration tests were removed; new JavaScript cases cover mapped
arguments in eval-computed method keys and immutable resource bindings.
Existing cleanup/async-disposal cases exercise the active implementation.

`git grep -i boa` also matches words such as "scoreboard" and "KeyboardEvent".
Actual remaining names are historical documentation/receipts and provenance
comments for the owned interner and Temporal. `src/` contains no Boa references.
The current briefing and vendored parser/regex notes were corrected.

## Correctness

Receipts: `target/wp4/` (local scratch only).

- Library: **456 passed, zero failures**, 20 ignored; two corpus tests selected
  separately. Earlier migration-helper failures are fixed in the final run.
- `tests/js`, default + unoptimized: **1,112 passed, zero failures**.
- Modified `mapped_arguments` integration target: **2 passed**.
- Encode-checked threshold-2 corpus: **16 cases**, 147 interpreter entries,
  37 compilations, zero failures, both compiler configurations.
- Encode-checked independent corpus at `inf`: **16 cases**, zero regressions,
  zero heat promotions or first-use/first-call native compilations.
- Test262: `language/eval-code/direct` and
  `language/expressions/tagged-template`, **384 variants per setting** at
  threshold 2: **382 pass / 2 existing failures** in both configurations.
  Zero missing keys, status changes or pass losses against both the merged
  baseline binary and latest full-check reports. The failures are both modes
  of `tagged-template/cache-eval-inner-function.js`.
- Eager Test262 selection also matches before/after exactly: 378/384 passes
  per setting. Its four additional failures are not threshold-2 regressions.
- `scripts/agents.py check --path .` and `git diff --check`: passed.

## Measurements

Release CLI/probe, CPU **14** under its host-wide measurement lock, one compiler
and Rayon thread, warmed fixed runtime and cold script units. Three preparation
counter samples / five process-RSS samples; RSS is the least high-water mark,
instructions/cycles/faults/CPU are medians. CPU 15 was occupied; no samples from
that blocked attempt were taken. Tools: `rss-measure.py`, `prepare-measure.py`
and `vs-quickjs.py`. All scratch stays in this worktree.

Isolated removal, merged `bf60c1d4` -> candidate (Bowser configuration):

| Source | Instructions G | RSS MiB | Process faults | User+sys ms |
| --- | --- | --- | --- | --- |
| base.js | 0.859817 -> 0.859822 | 59.797 -> 59.871 | 9,941 -> 9,937 | 125.6 -> 125.3 |
| typescript.js | 1.265377 -> 1.265126 | 80.996 -> 81.238 | 16,996 -> 17,146 | 199.3 -> 202.2 |

Instructions are unchanged (+0.0006% / -0.0198%). Cycles: 480.48 -> 480.43M
and 785.81 -> 785.64M. Phase faults: 7,032 -> 6,906 / 11,068 -> 11,148.
RSS deltas are below the host's ~3 MiB noise floor; no memory improvement is
established. Wasm sizes remain **285,282 / 355,904 B**, native shells **4,096 B**.

Against published main probes `ee320280` (includes the merged WP1 change):
base instructions 0.862220 -> 0.859956G; TypeScript 1.271602 -> 1.265205G.
RSS 57.406 -> 57.602 / 78.273 -> 78.625 MiB; process faults
10,035 -> 10,009 / 17,241 -> 17,215. These do not isolate this deletion.

| Host binary | File bytes before -> after | Delta | ELF text+data+bss delta |
| --- | --- | --- | --- |
| CLI | 80,665,728 -> 80,628,040 | -37,688 (-0.047%) | -53,220 B |
| Probe | 57,729,896 -> 57,659,528 | -70,368 (-0.122%) | -65,428 B |

Rust builds used the same release targets through `agent-cargo.sh rustc`,
retaining a shared build slot, CPU mask and 4 GiB scope:

| Rust rebuild | Outer wall s | User+sys s | Cargo CLI / probe s |
| --- | --- | --- | --- |
| Before | 158.1 | 551.0 | 105 / 52.11 |
| After, source/feature invalidation | 330.9 | 792.8 | 187 / 72 |
| Identical-source cached repeat | 219.3 | 8.8 | 8.29 / 1.39 |

First measured deltas: **+172.7 s wall (+109.2%), +241.8 s CPU (+43.9%)**.
Outer wall time includes slot waiting: the cached repeat spent ~210 s outside
Cargo. Both repeated ELF files are SHA-256 identical to the measured candidate.
Cache state and invalidation dominate these incremental receipts; comparable
clean-build cost remains unproven. No Rust build-speed win is claimed.

Head-to-head (five samples), Offscript / QuickJS-NG: preparation base **0.132 /
0.167 s**, TypeScript **0.206 / 0.241 s**; page **0.158 / 0.177 s**. Page RSS
**63.8 / 35.1 MiB**, faults **11,377 / 8,678**. Small floor **27.4 / 3.5 MiB**,
1,630 / 259 faults. The remaining fixed-engine footprint needs investigation.

## Integrator follow-up

Binding lane rules reserve full corpora, full Test262 and checkpoint gates
for the integrator; none was run here. Full-suite zero pass losses remain
unproven for this commit. Latest full-check reference: `751d8218`, 102,994
variants per setting, 96,874 unoptimized / 96,875 shipping passes. Reports:
`20261108T144152.727970352Z` / `20261108T144152.727546081Z`; include its focused
Atomics recoveries when comparing. Run the complete corpora and both Test262
settings, then the standard performance gate. Suggested directories are above.

Risks: external consumers of removed compatibility APIs and behavior outside
the focused selections. Validate clean Rust build cost separately. The small
floor and page RSS gaps support profiling fixed runtime/Wasmtime mappings
before broader architecture changes; removal alone does not close them.
