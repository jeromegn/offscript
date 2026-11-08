# Oxc frontend lane

Branch `agent/oxc-frontend`; merged `test262/trunk` first (`4ad6673f`).
Scratch and measurement receipts: `target/oxc-session53/`. Nothing pushed.

## Deliverable

Explicit base constructors in tiered eval now reuse the checked Oxc owner.
Class declarations, expressions, anonymous variable initializers and assignments
keep the existing interpreter island ABI. Constructors receive base-constructor
bytecode and promotion kinds rather than ordinary method kinds. This is another
partial migration; Boa remains linked.

Promotion compiles the original constructor method range. Reflection exposes
the whole class, including before promotion. The Oxc lazy source descriptor now
uses the class endpoints from the existing shared UTF-16 scan; candidate body
ranges stay unchanged. The format and interpreter ABI are unchanged, so no
cache identity bump is needed.

Admission still rejects explicit derived constructors, fields, static blocks,
private names, async/generator methods, direct eval/with inside deferred
callables, super-dependent methods and contextual arrows. Existing guarded
fallbacks remain. Nested ordinary functions, arrows and base classes retain
separate counters, captures and creation recipes.

## Cost model

Work occurs once per dynamically compiled eval source, not per constructor call.
Accepted sources avoid the compatibility AST/interner/scope graph, source shells
and reparses used by its outliner. Constructor classification adds two enum
comparisons per eval callable. Constructor reflection reuses the existing
class-endpoint scan and mutates the compile-local candidate in place; no extra
source copy, endpoint pass, cache, runtime root or unbounded retention is added.
Native helper IR/Wasm and original source retention still remain.

Classic-script preparation does not run eval admission. The previous trivia
change (`be944aed`) removed unused comment/annotation attachment work. This
session initially measured a 2.1% excess against current supplied main, then
found that prior lane measurement recipes used a test262 profile with release
like overrides, whereas the integrator builds with `rustc --release`. Exact
release builds remove that excess without another source optimization. The
historical `d2ea9b4b` increase is not independently isolated; the current matched
release comparison establishes that no preparation-instruction excess remains.

## Checks

`tests/js/oxc-tiered-eval-base-constructors.js` covers all four class island
forms, per-invocation captures, default parameters, arguments, new.target,
Reflect.construct, primitive/object/early returns, call-without-new errors,
nested closures and classes, direct-eval captures, and Unicode class reflection.
It is guarded for ordinary whole-module execution and also passes QuickJS-NG.

Shipping CLI at infinity and threshold 2 (text encoding checked) passes with
Oxc fallback assertions. Logs show Oxc eval routing and zero Boa promotions.
The supplied-main CLI passes the same regression at infinity.

- Library suite: 457 passed, 22 ignored, zero failures.
- Whole-module regression: default and unoptimized both pass.
- Focused assertion corpus: 2 cases, 29 interpreter entries, 14 compilations,
  zero failures; all logged promotions use Oxc.
- Filtered linked corpus, threshold 2 with text encoding checked: 8 cases,
  211 interpreter entries, 103 compilations, zero failures.
- Filtered independent corpus at infinity: 8 cases, zero regressions and no
  unexpected native compilation below threshold.
- Test262 direct + indirect eval: 454/454 variants pass at both settings.
- `scripts/agents.py check --path .` and `git diff --check` pass.

## Measurements

CPU 14 under the shared measurement lock. Supplied-main references resolve to
`ade0590e`, copied locally with SHA-256 receipts. Final probes and CLI use the
integrator's exact commands: `scripts/agent-cargo.sh rustc --release --example
tier0_prepare` and `scripts/agent-cargo.sh rustc --release --bin ferroscript`.
Do not reuse the earlier `build-baseline.log`/`prep-main` test-profile numbers.
Those were a mismatched comparison, despite release-like optimization overrides.

Five paired preparation samples, millions of user instructions:

| Bowser source | Supplied main | Final | Change |
| --- | ---: | ---: | ---: |
| base.js | 866.678 | 866.784 | +0.012% |
| TypeScript | 1,314.655 | 1,314.724 | +0.005% |

CLI configuration: base -0.006%, TypeScript +0.006%. Preparation is effectively
level; this is not a constructor-work performance win.

Five interleaved cold-cache runs of 30 distinct eval base-constructor factories
at infinity: 602.559M -> 592.281M user instructions (-1.71%), 339.986M ->
305.750M cycles (-10.07%), median CPU 81.401 -> 73.939 ms (-9.17%). Process
minor faults 2,940 -> 2,895; least RSS 37.2 -> 35.7 MiB is below the host noise
threshold. Timing varied between measurement passes; instructions are the
stronger evidence. A second five-pair pass confirms 602.557M -> 592.068M
instructions (-1.74%), cycles -5.79%, CPU 61.909 -> 58.479 ms (-5.54%);
faults 2,942 -> 2,895. These full supplied-main comparisons also include the
previous simple-class migration. No runtime constructor-call speedup is claimed.

Seven-run vs-QuickJS final Bowser print(0): **31.0 MiB / 1,589 faults** versus
QuickJS-NG **3.5 MiB / 261 faults**. Page: 0.267 versus 0.258 s; 64.3 versus
35.1 MiB. Absolute wall times varied substantially across measurement passes.
Paired rss-measure reference -> final, KiB / process minor faults:
print(0) 32,588/1,561 -> 32,392/1,575; base 62,892/10,035 -> 62,152/9,923;
TypeScript 86,520/17,679 -> 85,920/17,629. No measured RSS win exceeds 3 MiB.

ELF `.text*` bytes, supplied main -> final: probe 37,010,160 -> 36,995,184;
CLI 47,654,960 -> 47,636,656. Boa is still linked; this is not a large deletion.

Receipts: `prep-release/`, `eval-release{,-repeat}/`, `vsq-release/`, `rss-release.json`,
`size-*-release-final.txt`, `release-{two,inf}.log`, and correctness logs.
No checkpoint gates, full corpora, full Test262, runner/adapter edits, or
protected ledger changes.

Lane-check Test262: `language/eval-code/direct`, `language/eval-code/indirect`.

## Next

Extend Oxc eval descriptors to derived constructors and initializer hooks, then
inherited private/super/lexical-this contexts. Delete the remaining eval shell
and Boa scope adapter after admission is complete. Shared JAWSM AST migration
and vendor/Cargo deletion follow. Module loading, deferred native bodies and
the shared interner already have Oxc/engine owners. Existing separate-eval
template identity and pre-super this-reading eval arrow limitations remain.
