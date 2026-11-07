# Preparation storage: eager-compile RSS regression repair

Branch `agent/prep-wall`; resumed from `411f22cb` and merged trunk `6dafff16`
in `ee6a6574`. Deliverable: repair batch 141's eager-compile RSS rejection
without reverting compact body/name storage or early preparation releases.

## Cause and fix

The surviving edit marks `tarnik_ast::Name::from(&str)` `#[inline(never)]`.
The shared TLS/cache lookup otherwise appears at thousands of literal-name
construction sites in the generated native runtime builders. The rejected
branch's ELF text was 79,297,111 bytes versus 71,803,123 on main 7df96858;
this one annotation brings it to 71,797,747 bytes. Disassembly retained in
`target/prep-fix/body-asm.txt` shows repeated TLS/cache sequences in builders.
The change reduces executable residency, rather than retaining less heap.

This is the shared helper on the ordinary eager path; no eager-only capacity
reservation or retained pool was added by sessions 13–15. The earlier session's
controlled main rebuild reproduced the text difference in unchanged jawsm
builder code. The precise optimizer decision that exposed the duplication is
not established; suppressing expansion at the conversion boundary removes it.

Frequency: each literal name built for the native runtime. Lookup, canonical
identity, cache bounds, ownership and release remain unchanged. The added
function call replaces each duplicated lookup sequence. There are no new
allocations, copies, conversions, queues, roots or cache entries.

The merge retains trunk's `PlacementCatalog` retirement and this branch's
borrowed placement keys/dense body table. No unit bytes or cache ABI changed.

## Measurements

Release CLI, CPU 14, seven alternating samples, whole-process wait4 and separate
perf runs. Values are medians; `faults` means process minor faults. Before/after
here differ only by the annotation, on the pre-merge head `411f22cb`.
Main is the controlled rebuild of 7df96858. Raw samples and binaries are in
`target/prep-fix/cli-final-raw.json` and `ferroscript-{main-7df96858,before,after}`.

| Eager compile | Main RSS KiB | Before | After | Before → after faults |
| --- | ---: | ---: | ---: | ---: |
| crypto | 124,248 | 126,524 | 120,420 | 22,723 → 22,626 |
| splay | 112,888 | 115,024 | 109,204 | 19,871 → 19,777 |

Crypto before → after: user/sys 452.8/66.3 → 463.3/68.5 ms;
instructions 2.9617G → 2.9679G; cycles 2.269G → 2.341G.
Splay: user/sys 381.1/49.8 → 375.7/50.5 ms;
instructions 2.4410G → 2.4465G; cycles 1.801G → 1.793G.
Wasm output is byte-identical for both programs across all three binaries.
No compile speedup is claimed; RSS falls 4.8–5.1% against the rejected branch.

After merging trunk, seven fresh alternating samples against the same main
and before binaries (`cli-resumed-raw.json`) give:

| Eager compile | Main RSS KiB | Before | Merged fix | Main → merged faults |
| --- | ---: | ---: | ---: | ---: |
| crypto | 122,784 | 126,456 | 120,688 | 22,603 → 22,441 |
| splay | 111,384 | 114,828 | 111,688 | 19,754 → 20,264 |

Crypto main → merged: user/sys 435.5/56.7 → 403.3/56.5 ms;
instructions +0.83%, cycles +4.01%. Splay: 328.6/42.6 → 317.3/52.1 ms;
instructions +0.86%, cycles −2.90%. Output remains byte-identical.
This comparison includes trunk's allocator/parser changes; the controlled
pre-merge comparison above isolates this fix. Shared-host timing is noisy.

Base.js preparation, pre-merge controlled release probe, Bowser configuration,
CPU 14, five alternating samples, cached runtime, cold script:

| Whole process | Main | Before | After |
| --- | ---: | ---: | ---: |
| Peak RSS KiB | 88,124 | 86,368 | 84,464 / 84,624 |
| Minor faults | 21,409 | 19,656 | 19,708 / 19,715 |
| User ms | 137.7 | 109.5 | 135.7 / 113.0 |
| System ms | 46.6 | 33.9 | 39.9 / 32.9 |

After has two independent comparisons (main / before); don't combine their
noisy timing samples. Relative to main, RSS −4.2%, process faults −7.9%.
Preparation-window Bowser faults 17,970 → 17,105 (−4.8%);
instructions 850.69M → 851.22M (+0.06%), cycles 561.33M → 559.17M.
Isolating the annotation: window faults 17,099 → 17,102, instructions
851.28M → 851.18M, cycles 487.40M → 491.35M. The tier0 wins survive.
Receipts: `{main,fix}-{rss,window}-final*` under `target/prep-fix/`.

## Validation and handoff

Fresh merged-head base.js measurements (same CPU, five alternating samples):
peak RSS 86,760 → 80,120 KiB (−7.7%), process faults 21,483 → 19,383 (−9.8%),
user/sys 157.55/48.95 → 155.44/43.74 ms. Bowser total-window faults
17,982 → 16,490 (−8.3%), instructions 850.57M → 862.16M (+1.36%), cycles
564.44M → 556.53M (−1.4%). CLI-window faults 18,010 → 16,493, instructions
850.61M → 862.21M, cycles 599.34M → 601.00M. This includes intervening trunk
changes. Receipts: `resumed-base-{rss,window}*` in the same scratch directory.

Merged-head encode-checked linked corpus at threshold 2: four cases,
30 interpreter entries, six promotions, zero failures. Both release targets
build. The vendor-only unit command was rejected by the wrapper's mandatory
root-crate feature; it executed no tests. The encode-checked independent corpus
at threshold infinity passes four cases with zero regressions and zero native
contexts/bodies/promotions. The ordinary name-storage JS regression passes
both default and unoptimized configurations (two cases). `git diff --check`
and `scripts/agents.py check --path .` pass. No checkpoint, full corpus, Zoo
gate or perf gate was run.
Integrator Test262 directories: `language/expressions/function`,
`language/statements/function`, `language/statements/block`,
`language/literals/string` (the prior storage changes remain in this branch).

Risk: disabling inlining adds a call to every name conversion; measured eager
instructions rise about 0.2% against before. Native output is unchanged.
Remaining costs: the packed payload and body placement still grow/copy.
Read `/data/ferro-agents/agents/mem-retained/docs/fault-sites.md`: this lane owns
placement growth (~934 window faults), packed append (~930), raw-data copying
(~618), and the data map (~255). Next session should size/write packed output
in final storage, with a general native fallback. No new optimization was
started after repairing this rejection, in keeping with one deliverable.
