# Full correctness after Boa removal at aca8f7c0

Merged `test262/trunk`: `0136896c` -> `aca8f7c0` (fast-forward).
Since the previous complete sweep at `6d38b8d1`, this covers remaining Boa
removal (`6f10dc71`), literal/i32 conversion folding (`76ac5d30`), and
borrowed numeric instruction analysis (`dbd56324`). No runtime source changed
in this lane session; this commit records validation only.

## Corpora, integration and libraries

| Check | Result |
| --- | --- |
| Encode-checked corpus, threshold 2, both settings | 1,114 cases; 15,329 interpreter entries; 5,449 compilations; zero failures |
| Independent corpus, threshold inf, both settings | 1,114 cases; zero unchanged off failures or regressions |
| Independent execution counters | All 1,114 rows have zero promotions, native contexts and native bodies |
| JS regressions | 557 scripts per setting; 1,114 cases; zero failures |
| `test --tests` | 332 executables; exit 0; zero failure markers |
| Default-feature library aggregate | 456 passed; 22 ignored; zero failures |
| `test --lib --features http-quickjs,test262-cache` | 465 passed; two pre-existing audit failures; 23 ignored |

The integration invocation checks unoptimized JS fixtures; a separate
`FERROSCRIPT_JS_VARIANTS=default` invocation checks shipping JS.
Both corpora cover both compiler settings. CLI SHA-256 stayed
`d58b7485385d8e3eba0dd22ac6af0d60b3b177699aca79c88d123aef62a4e6e7`.
The cache-corruption isolation repair (`c2c0bcaa`) passed in both full library
runs, including its child. No repeat repair was necessary.

The feature-enabled failures are the same audit assertions documented at
`71c6de16` and reproduced in previous lane sessions:

- `primitive_strings_are_never_an_affix_of_a_trigger` rejects HTTP helper
  `__fsIPv6` because its name ends in a digit.
- `runtime_preludes_never_name_the_regexp_entry_points` rejects `Name("search")`
  in the HTTP URL getter, which does not invoke the RegExp engine.

`src/feature_use.rs` is unchanged by these landings. These obsolete audit
assumptions remain explicitly failing; no selector policy was changed.
Earlier HTTP and async-lowering repairs still pass.

## Full Test262 and comparison

Both settings cover all six scopes (`core annexB proposals intl402 staging
harness`), tier threshold 2, eight workers, batch size 32, timeout 300 seconds.
Each complete report contains 53,616 files / 102,994 variants, no reused
results, zero duplicates and zero missing previous/reference keys.
Frozen trunk reference: `aca8f7c0` (91,698 variants); previous complete lane
reports: `6d38b8d1` (102,994 variants per setting).

| Setting | Passes | Reference / previous pass losses | Passing fallbacks |
| --- | ---: | ---: | ---: |
| Unoptimized | 96,876 | 0 / 0 | 33 |
| Shipping | 96,875 | 1 / 1 | 15 |

The sole loss is shipping strict
`built-ins/Atomics/waitAsync/true-for-timeout.js` (`fail-async`).
Focused tiered runs pass both modes at both settings in two-item batches,
without fallback. This is consistent with the already-documented Atomics
scheduler sensitivity; no semantic regression or causal bisect was established.
There are no gains against the previous full reports. The eight gains against
trunk's reference are eval new.target/super arrows and await-using async-generator
cleanup cases; all already passed the previous full sweep.

Prioritized scopes per setting: eval-code 454 variants; class expressions
8,027; class statements 8,662; Function.prototype.toString 160; Annex B 1,377.
Every scope has zero pass losses. Eval, reflected source and Annex B have
no passing fallbacks. Corpus/JS checks also exercise early errors and positions.

Report IDs (unoptimized / shipping):
`20261108T180241.594581020Z` / `20261108T180241.593581417Z`.
Elapsed: 6992 / 6926 seconds under concurrent correctness load;
these are not performance measurements.

## Tiered recovery and remaining risks

Known class/identifier fallbacks persist: strict expression/statement
`elements/nested-private-indirect-eval-err-contains-newtarget.js` and sloppy
`language/identifiers/val-underscore-via-escape-hex.js`.
Shipping also retains both modes of comments `S7.4_A4_T{2,3,5,6,7}.js` and
`hashbang/eval-indirect.js`. Focused recovery passes 4/4 class variants and
18/18 union-of-fallback variants per setting, without fallback.

The final unoptimized staging Date batch timed out after 300 seconds;
30 passing singleton retries increased its fallback count from 3 to 33.
Focused 32-item Date recovery passes all 32 variants without fallback at both
settings (195 seconds unoptimized / 46 seconds shipping).
All passing fallbacks have genuine multi-item tiered recovery: 33/33
unoptimized and 15/15 shipping, with zero uncovered variants. The Atomics
loss also has two-item recovery. No ordinary singleton retry is counted.
An eight-item Date batch selection also passes all 32 variants per setting
without fallback. The broad Date timeout remains a duration/stability risk.
Focused recovery establishes coverage, not stability of the original batches.
The class/comments/identifier batch failures and Unicode-eval comments costs
remain investigation targets; they are not declared fixed.

## Evidence and next session

Logs, commands, frozen baselines, comparisons and recovery audit:
`target/full-check/session-aca8f7c0/`. Full reports: `target/test262-agent/`.
Previous evidence: `target/full-check/session-6d38b8d1/`.
Scratch and TMPDIR stayed in this worktree. Only agent wrappers built or ran
Test262. No checkpoint/performance gate, stash, push or protected-file edit.
Shipping results recorded with `scripts/test262-progress.py record`:
`tests/test262-progress/c7e1e6eed3650d401a78d4d361949f334b4dec714291c79679e46d54ce89ef26.json`.

No runtime path changed: no new allocation, copy, conversion, cache or retained
capacity; no performance or resident-memory effect is claimed.
Repository checks: `scripts/agents.py check --path .` and `git diff --check`.

Next session: merge trunk, compare full settings and both corpora after frontend
landings, and keep the two obsolete HTTP audit failures explicit.
Integrator selections: `language/eval-code`, `language/{expressions,statements}/class/elements`,
`built-ins/Function/prototype/toString`, `annexB`, `language/comments`,
`language/identifiers`, `built-ins/Atomics/waitAsync`, `staging/sm/Date`.
