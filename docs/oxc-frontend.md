# Oxc frontend lane

Branch: `agent/oxc-frontend`. Session starts from the required merge of
`test262/trunk`, fast-forwarding to `9ac4339f`.

## Status

**Boa deletion is incomplete.** This session migrates the REPL, feature
selection diagnostics, and frontend sizing probe. The Boa vendor directories
and Cargo dependencies remain necessary for compatibility consumers.

Commit `cc3b55dd`: use oxc for REPL entry parsing and cell lowering.
The second implementation commit moves feature diagnostics and the sizing probe.
No unit format or runtime ABI changed; no lazy cache identity bump is needed.

## Changes

- REPL entry parsing uses oxc for incomplete-input detection and expression
  echoing. It slices the original expression span instead of printing another
  AST, preserving literal spelling and excluding trailing comments/semicolons.
  Multiline detection and echo preparation share one parse.
- REPL cells and runtime preludes use checked oxc lowering. All sources are
  validated before IR emission. Compile-local syntax/arenas are released before
  finalization; source reflection and persistent cell identity stay intact.
- The four `FERROSCRIPT_*_REASONS` flags no longer force Boa lowering.
  Diagnostics use the same oxc feature proofs as ordinary engine selection.
  Reasons distinguish reads, writes, reflection, dynamic code and trigger names.
  Examples use original source text; traversal order/formatting can differ from
  Boa's AST printer.
- Boolean selection and diagnostic collection are separate constant-generic
  instantiations. Ordinary selection retains short-circuiting and avoids reason
  vectors/key copies. A compile-local `OnceCell` shares diagnostic analysis when
  multiple reason flags are enabled. It retains no syntax or global roots.
- Diagnostics retain at most 16 distinct key examples per feature across all
  scripts, with at most 160 Unicode characters per example. Numeric-binding
  proofs remain on demand. Compatibility lowering obtains feature flags from
  oxc, with an extra cold parse; ordinary checked scripts reuse their AST.
- Delete the Boa feature-analysis implementation and its two obsolete manual
  measurement tests. Semantic fixtures now test the oxc diagnostics directly.
  Per-script analysis conservatively includes engines for numeric keys whose
  binding is declared only in a different script; this was already the ordinary
  oxc selector's policy.
- `examples/tier0_frontend.rs` accepts `oxc|tsrs`; its sizing stream now traverses
  oxc syntax and scopes. `bench/tier0/frontend-measure.py` uses that mode; its
  optional standalone parser comparison is labelled `oxc-parser`.

## Focused validation

- REPL integration target: 7/7 pass (state, closures, objects, templates, regex,
  literals, constructors). CLI checked-TypeScript recovery case: pass.
- CLI entry-boundary/expression-source unit test: pass.
- Feature-analysis semantic tests: 23/23 pass. Additional diagnostic-bound test passes and
  checks Unicode truncation, example count and boolean/report agreement.
- Filtered encode-checked tier-0 corpus: `oxc-lazy-closures` and
  `oxc-class-name-scope`, threshold 2, both compiler optimization settings: pass.
- `tier0_frontend` example: `scripts/agent-cargo.sh check --example` passes.
- Rebuilt CLI, whole-module diagnostic fixture, all four reason flags and
  `FERROSCRIPT_OXC_NATIVE_STATS=assert`: output `true true`, expected reasons,
  and native oxc lowering throughout.
- Test262 `built-ins/Function` + `annexB/language/function-code`:
  1,048/1,052 pass at both optimization settings. The four failing variants are
  both modes of `internals/Construct/derived-return-val-realm.js` and
  `derived-this-uninitialized-realm.js`. The supplied main binary reproduces all
  four (8/12 pass in that directory); these are cross-realm constructor issues.
- Test262 `language/expressions/function`: 484/484 pass at both optimization settings.
- Logs and scratch: `target/oxc-*.log`, `target/oxc-frontend-diagnostic.*`, and
  `target/test262-agent/`. No protected runner, adapter, gate or ledger changed.

## Measurements and remaining cost

No checkpoint measurements or release build were run, following the lane
instructions. No measured RSS, fault, ELF-text or compile-time gain is claimed.
The integrator must collect before/after release CLI and `tier0_prepare` ELF
text size, print(0) RSS/faults for both binaries, page RSS and release compile
time against `/data/ferro-agents/probes/{ferroscript,tier0_prepare}-main`
(`9ac4339f`). Removing the feature walker should reduce linked code, but that
expectation still needs measurement. The REPL avoids Boa AST/interner allocation
and AST reprinting; retained Wasm cells remain bounded only by reset/exit, as
before. Diagnostics intentionally pay for one extra checked oxc parse per user
script when requested. Compatibility fallback additionally reparses for feature
flags. Neither is an ordinary checked-script preparation cost.

## Next step and merge selections

Run lane-check and merge gates, including full `--lib`; these checkpoint checks
are reserved for the integrator. Test262 selections:
`built-ins/Function`, `annexB/language/function-code`,
`language/expressions/function`; expand to `language/` and `annexB/language`
when deleting the compatibility fallback.

Next remove/migrate `src/function_probe.rs` (its flag still disables ordinary
oxc eager selection), Boa compatibility parsing in `src/script_frontend.rs`,
backend/module/eval/lazy fallbacks and their AST visitors. JAWSM still exposes
Boa AST helpers and uses Boa's `Interner`/`Sym` even from its oxc emitter; these
shared types must be replaced before removing the dependencies. Remaining
consumers also include catalog adapters, hint/syntax checks and compatibility
AST tests. Do not remove `vendor/boa-*` until that inventory is empty.
