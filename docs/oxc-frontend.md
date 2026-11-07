# Oxc frontend lane

Branch `agent/oxc-frontend`, based on `test262/trunk` `31efb628`; nothing pushed.

## Deliverable

The compiler interner now belongs to `crates/interner`. Root lowering, JAWSM,
the remaining compatibility AST/parser, tests and examples use
`ferroscript_interner` directly. Deleted `vendor/boa-interner` and its Cargo
patch/dependencies; `boa_gc` also leaves the lockfile. Stable buffer storage
retains its upstream MIT/Unlicense attribution.

Symbols use `NonZeroU32` rather than `NonZeroUsize`: `Sym`, `Option<Sym>` and
transparent identifiers occupy four bytes instead of eight on this host.
Common symbol IDs and insertion order remain unchanged. One declarative table
generates common constants, UTF-8 perfect-hash entries and static UTF-16 arrays.
Common UTF-16 lookup narrows at most sixteen ASCII units on the stack, replacing
the lazy UTF-16 hash set and its allocated lookup storage. General Unicode,
including lone surrogates, retains the previous dual-encoding interning path.
New static names borrow both immutable encodings instead of copying them into
owned buffers; a pointer-identity unit test guards that allocation contract.
The startup linker selectors and tiered frontend cache identity are updated.

This is the shared-interner portion of the Boa deletion. Callable tiered eval
still requires the compatibility AST/outliner; shared AST types and the
remaining Boa AST/parser crates are not removed in this commit.

## Cost and measurements

Per new dynamic identifier, the interner still allocates/converts both encoded forms,
uses two lookup maps and stores bytes in pinned growing buffers. The maps and
buffers live only as long as their compiler owner. No new cache, source pass,
root, host/Wasm crossing or retained request state is introduced. Compact
symbols reduce vectors and some AST/map layouts; padding can hide savings in
other layouts. The static common UTF-16 table avoids a process-global mutable
allocation. These are expected compiler costs, not proof of an RSS win.

All measurements use locked CPU 14, one compiler/Rayon thread, cached fixed
runtimes and cold script units; seed/runtime compilation is outside the perf
windows. Both local binaries use the agent wrapper's test262 profile with
release defaults, root/dependency/JAWSM opt-level 3, thin LTO, sixteen codegen
units, and disabled debug assertions/overflow checks. Supplied main is measured
separately; the matched local pair isolates this change. Commands, raw samples
and frozen `*-release-{before,final}` binaries are in `target/oxc-session43/`.

Release-settings CLI `.text*`: 45,951,936 -> 46,160,720 bytes, **+208,784
(+0.454%)**. ELF file: 86,128,912 -> 86,345,872 bytes (+216,960). Compact
symbol storage does not imply smaller generated host code; this is a measured
code-size cost, and no resident-memory saving is inferred from it.

Three-sample median instructions from `prepare-measure.py` (millions):

| Source/configuration | Local control -> lane | Change |
| --- | ---: | ---: |
| base / Bowser | 879.042 -> 878.845 | -0.0224% |
| TypeScript / Bowser | 1,335.339 -> 1,335.341 | +0.0001% |
| base / CLI | 878.886 -> 878.821 | -0.0074% |
| TypeScript / CLI | 1,335.464 -> 1,335.315 | -0.0111% |

Preparation cost is effectively flat. Supplied main / lane Bowser counts are
859.859M / 878.877M (+2.212%) and 1,306.883M / 1,335.264M (+2.172%). The
matched pre-change trunk already has that gap. Build configuration and merged
trunk differences are not isolated by the supplied-main comparison; do not
attribute that gap to this interner change or claim a fresh CPU recovery.
The approximately 880M local baseline is also present in `docs/mem-retained.md`.

Seven interleaved `rss-measure.py` runs, least RSS and median minor faults:

| Source | Peak KiB control -> lane | Faults control -> lane |
| --- | ---: | ---: |
| print(0) | 33,540 -> 34,212 | 2,165 -> 2,142 |
| base | 73,636 -> 74,304 | 16,522 -> 16,499 |
| TypeScript | 98,764 -> 99,484 | 23,726 -> 23,702 |

Seven-run `vs-quickjs.py`; cells are least MiB / median minor faults:

| Workload | Supplied main | Local control | Lane | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| print(0) preparation | 34.2 / 2,108 | 35.2 / 2,109 | 34.5 / 2,103 | 15.7 / 232 |
| base preparation | 73.2 / 16,761 | 74.2 / 16,473 | 73.2 / 16,468 | 34.9 / 8,603 |
| TS preparation | 98.1 / 23,787 | 98.9 / 23,518 | 98.2 / 23,663 | 66.2 / 16,638 |
| page | 64.7 / 16,495 | 64.7 / 16,408 | 64.9 / 16,588 | 35.1 / 8,653 |

No general RSS/fault win is claimed: RSS shifts are below the host's 2–3 MiB
noise floor, and separate seeded runs move some fault counts in opposite
directions. Local control/lane page wall medians are both 0.208s (QuickJS
0.180/0.182s). The substantial process-memory and latency gaps remain.

The historical `d2ea9b4b` preparation instruction regression was already
recovered before this session by compact relocation encoding/decoding; see
prior lane commits `9e435c1e` and successors. This change does not claim that
recovery again.

## Correctness

- Final release-settings root `--lib`: 439 passed, 21 ignored, zero failures.
- Interner unit tests: eleven pass with all optional features enabled.
- `oxc-interner-symbols`: both whole-module compiler settings pass. Covers
  Unicode identifiers, string keys, lone/paired surrogates, key order, captures
  and callable indirect eval behind feature detection.
- Encode-checked linked corpus at threshold 2: ten variants, 64 interpreter
  entries, 19 compilations, zero failures.
- Encode-checked independent corpus at infinity: ten variants, no heat
  promotions/first-use native contexts/first-call native bodies, zero failures.
- Corpus filter: `oxc-interner-symbols,oxc-tiered-leaf-eval,tier0-eval-functions,tier0-direct-eval`.
- Test262 `language/identifiers` and `built-ins/eval`: 555/555 variants pass
  at each optimizer setting, threshold 2.
- Protected-path check and `git diff --check`: pass.

## Integration and next step

Symbols now cap the interner at `u32::MAX` names; exhaustion still fails
rather than wrapping a symbol. Shared AST/parser APIs remain temporary adapters.

Lane-check directories: `language/identifiers`, `built-ins/eval`.

Port callable tiered eval's creation/island outliner to Oxc while preserving
interpreter-only execution at an infinite threshold. Then migrate the shared
JAWSM AST types and delete `vendor/boa-ast` and `vendor/boa-parser` plus Cargo
entries. Deferred native bodies and module loading already use Oxc.
