# Overnight correctness sweep

Full baseline: `41c09d51`, merged from trunk before testing. Later merged
`3b1c4b94` (class discovery and function probes) in `8025cc2c`.
Reference frozen in `target/full-check/reference.json` from
`/data/ferro-agents/trunk-status.json`: 91,698 variants, 91,595 passes.
All scratch/evidence is under `target/full-check/`; Test262 report directories
are printed in the corresponding logs under `target/test262-agent/`.

## Checks

| Selection | Result |
| --- | --- |
| All Test262 scopes, tier threshold 2, both optimizer settings | In progress against frozen original executable |
| All Test262 scopes, non-tiered, unoptimized | 102,994 variants; 96,830 passes; 13 reference differences |
| All Test262 scopes, non-tiered, shipping | 102,994 variants; 96,845 passes; **zero lost reference passes** |
| Encoded full tier 0 corpus at 2 | 976 cases pass; 13,302 interpreter entries; 4,545 promotions; 576.85 s |
| Independent full corpus at inf | 976 cases pass; zero inherited failures/regressions; 67.32 s |
| Native JS regressions, both settings | 976 pass, zero failures |
| All integration targets compile | Pass after initializer repairs |
| All integration targets execute | Completed; 31 failing targets, being repaired |
| Annex B language after catch/global fixes | 890/895 pass, both settings; five if-clause cases subsequently fixed |
| Merged class/arrow/Annex B directories | 10,173 variants; default complete, shipping in progress; two tier-specific arrow eval losses |

Commands use `scripts/agent-cargo.sh` and `scripts/agent-test262.sh` only.
Full Test262 selection adds `--scopes core annexB proposals intl402 staging
harness`; native JS uses `FERROSCRIPT_JS_VARIANTS=default,unoptimized`.
Full integration run explicitly used `FERROSCRIPT_AGENT_ALL_TESTS=1`.
Corpus filters must follow `--` in the Cargo wrapper. The initial misplaced
filter ran unrelated ignored tests; that attempt was discarded. The pinned
suite was fetched through the Test262 wrapper before the actual runs.

Long Test262 runs use validated `--reuse-results` checkpoints and frozen copies
of the original executable. Tiered runs resumed with eight workers. The final
44 non-tiered unoptimized variants resumed individually to avoid one long
batch. `compare.py` lists every reference-pass/current-fail variant and every
matching-setting non-tiered-pass/tiered-fail variant, without truncation, in
`*-reference-regressions.json` and `*-non-tiered-regressions.json`.

## Fixes and evidence

| Change | First bad first-parent merge | Evidence / validation |
| --- | --- | --- |
| Four stale `JavascriptOptions` literals use `UNOPTIMIZED` | `10238939` (source bisect) | `bisect-options*.log`; four integration targets pass |
| Three stale conformance `Request` literals use defaults | `3e3b4916` (source bisect) | `bisect-request*.log`; three targets pass; all targets compile |
| Annex B catch copies and suppressed-binding typeof | `c7ab4043` (runtime bisect) | `bisect-annexb*.log`; encoded focused tests pass both settings |
| Math.imul installs its int32 dependency independently | `10ce99a6` (source bisect) | `bisect-int32*.log`; five targets / nine mixed-option tests pass |
| Correct global function classification | `c7ab4043` (runtime bisect) | `bisect-global*.log`; global-shadow encoded selection passes |
| Simple catch metadata uses Param flags for direct eval | `c7ab4043` (source bisect) | `catch-eval-{before,fixed}.log`; 6/6 combined cases pass |
| Classify top-level declarations from root syntax, not Oxc scope ancestry | Same declaration admission | `global-if-fixed.log`; 8/8 cases pass, 46 entries, 16 promotions |
| Mandatory optional-chain links use checked named reads | `3f712167` (runtime bisect) | `bisect-optional*.log`; Rust optional target 2/2 and native JS 2/2 pass |

Each runtime fix has `tests/js/` coverage. Runtime bisections restored only
compiler sources and built library/selected integration targets; source tests
and running frozen Test262 binaries stayed stable. New cache identities prevent
reuse of stale tiered/native descriptors.

Integration expectation maintenance is separate from runtime repairs. Old
checks rejected now-supported syntax, required a particular parser's diagnostic
prefix, omitted permitted sloppy-function legacy properties, demanded exact
floating approximations, or rejected supported regexp syntax. Updated checks
execute supported cases and preserve invalid-syntax rejection. Reruns have 63
passing tests; the remaining optional-chain failure is now fixed separately.
`native-supported-syntax.js` passes both native settings.
[String.replace coercion order](https://tc39.es/ecma262/2025/multipage/text-processing.html#sec-string.prototype.replace),
[Math.hypot approximation](https://tc39.es/ecma262/2025/multipage/numbers-and-dates.html#sec-math.hypot),
and [forbidden function extensions](https://tc39.es/ecma262/2024/#sec-forbidden-extensions)
are the normative basis for those test corrections.

## Cost review

- Catch metadata now uses existing Param flags; temporary catch-layout tracking
  was removed. No extra runtime object or copy is introduced.
- Global declaration classification scans root statements once. A compact,
  sorted name-ID vector replaces the BTreeSet and is converted to relocated
  keys in place. Scope tables still retire before placement; no name copies or
  new caches. Metadata lifetime is this program's preparation/placement.
- The int32 helper installs once only when an imul fast path is emitted. No new
  per-call work; dead-code elimination removes unused paths.
- Optional links retain the known-non-null fast read. Mandatory links use the
  existing checked/cache-aware reader with the same call count and no new
  allocations. Broader performance/RSS effects are not measured; no gain claimed.

## Remaining work

Finish both frozen tiered sweeps and publish complete variant comparisons.
Repair the two arrow direct-eval environment losses, the 13 optimizer-specific
argument/generic-array differences, and remaining integration failures.
Current integration diagnostics: `integration-diagnostics.json` and
`integration.log`. Some failures are additional stale test assumptions; others
are real whole-module runtime defects (spread hoisting, Promise metadata, etc.).
Finish merged-directory checks at shipping settings and validate new class/probe
JS cases. Rerun affected checks after repairs and run `scripts/agents.py check
--path .`. Main moves require only relevant directory rechecks.

Eval environments: first bad `c7ab4043`; `bisect-eval-env*.log`.
Final reference-loss selection: 148/148 shipping passes; unoptimized 135/148
(the remaining 13 also fail non-tiered). Focused encoded/inf: 10/10 each.
Bulk lexical layout initialization avoids repeated declaration lookup/growth.
Quiet CPU 18, one warmup + three interleaved repetitions, inf runtime:
4 bindings: median 64 -> 56 ms; 64 bindings: 109 -> 77 ms. Process peak RSS
54,516 -> 50,136 KiB and 54,832 -> 50,432 KiB respectively; includes fixed
engine/code and retained capacity, not live data alone. `scope-measure.json`.
