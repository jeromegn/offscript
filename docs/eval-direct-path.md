# Eval code on the direct oxc-to-data path

Lane: op-survey. Branch `agent/op-survey`, from `61264356` (main with the
fixed-cost work of `docs/eval-unit-fixed-cost.md`). Commits `16616d5b`
(indirect eval), `f633eb8d` (caller-independent direct eval) and `58c0e7bc`
(decide eligibility before registering source text: the first commit
registered the source of an eval it then sent to the unit path, and the
dropped hold kept that text for the process; the library test
`eval_namespace_promotes_through_existing_background_queue` caught it). Counts are
user-space instructions (`perf stat -e instructions:u`), release CLI, one
primed cache directory per workload and mode, `FERROSCRIPT_TIER_DETERMINISTIC=1`
for tiered counts, N minus 0 iterations, median of three.

## Expectation

`new Function` already went from source to interpreter data without the unit
pipeline: 0.45 M instructions per KB, no Wasm module, no Cranelift. Eval
paid 1.7 M per KB plus about 4.6 M per unit, and octane-code-load's two
library evals per iteration (about 130 KB) also compiled native roots with
Cranelift (about 30% of the workload). Moving code-load's evals onto the
`new Function` path should cost about 0.45 M x 130 KB = 58 M per iteration
for preparation plus about 20 M to run the code, so roughly 80 M against
203 M: code-load from 39.8 G to about 16 G. It came to 10.4 G (52 M per
iteration): the large jQuery source takes the streaming preparer, which is
cheaper per KB than the 11.7 KB micro suggests.

## Design

The direct path is `units::compile_direct_source` -> `tier0::direct::prepare`
-> `tier0::direct::emit_showing`, the same code classic scripts and Function
constructors use: oxc parse with function-body preparse, a data-only root
recipe and root bytecode, every function body deferred to tier 0's first-call
emission, descriptors in a lazy namespace for later promotion to native code.
The unit is linked as a data root (`link_unit_with_root`), released with the
existing release passes, and kept in the existing same-source reuse map. No
second front end: eval differs from a script only in how its root
instantiates declarations, which `emit_showing` now takes as an `EvalCode`:

- `Indirect`, sloppy indirect eval code: EvalDeclarationInstantiation with a
  global variable environment. The root runs the script's validation passes
  (`fs_validate_global_var`, `fs_validate_global_function`: SyntaxError for a
  global lexical conflict, TypeError when CanDeclareGlobalVar/Function fails),
  then sets `$fs_eval_configurable` and declares, so `fs_declare_binding`'s
  eval wrapper (`dynamic::install_eval_declarations`) makes configurable,
  deletable global properties; it clears the flag before any eval code runs
  (functions the code calls declare their own vars normally). The compact
  table form is `fs_tier0_eval_bindings`, generated beside
  `fs_tier0_script_bindings`. The eval entry (`fs_tier0_eval_root`) already
  restores strictness, the completion global and the flag on return and throw.
- `Direct`, direct eval code that declares nothing (no top-level binding at
  all, including Annex B copies) and reads nothing from its caller (no
  unresolved identifier reference anywhere, no top-level `this`), with a
  sloppy caller. Such code evaluates the same as indirect eval code in any
  caller. `prepare_code` bails out right after scope analysis when either
  test fails, before emitting bytecode.

Cached and static variable slots (`docs/variable-slots.md`): the caller of a
direct eval is still marked dynamic, as before. Indirect eval code on the
direct path is global code whose enclosing environment is always the global
one, so its global sites go through the epoch-validated global records, as a
script's do, and sites inside its functions cache only within the eval code's
own environments; code with any dynamic scope falls back (below). Direct
eval code on this path has no free names, so nothing it reads resolves in its
caller. Functions created on this path live in the eval unit's lazy
namespace, like `new Function`'s: first-call emission, promotion to native
code and release are the existing ones (the tier-up batch cache of
`docs/tier-up-batching.md` excludes eval and Function namespaces; nothing here
depends on it or changes that).

Completion values come from the script root's completion register (loops,
`try/finally`, labelled breaks and empty completions are the emitter's,
checked against node below).

### What takes which path

| Eval | Before (`61264356`) | After |
| --- | --- | --- |
| indirect, one expression, first 128 distinct | data-only expression path | same |
| indirect, sloppy, no top-level `let`/`const`/`class` | unit pipeline | **direct path** |
| indirect, strict code | unit pipeline | unit pipeline |
| indirect, top-level lexical declarations | unit pipeline | unit pipeline |
| indirect, may start with a directive (first token a string literal) | unit pipeline | unit pipeline |
| indirect, a direct eval or `with` anywhere inside (a dynamic scope) | unit pipeline | unit pipeline |
| indirect, root the direct emitter cannot represent | unit pipeline | unit pipeline |
| direct, sloppy caller, declares nothing, no free names, no `this` | unit pipeline | **direct path** |
| direct, anything else (caller variables, `var`, `this`, `arguments`, strict caller, errors) | unit pipeline | unit pipeline |
| `new Function` and friends | direct path | same |

The same applies in all three modes (eval-only tiering is the default).
Counts with `FERROSCRIPT_LAZY_STATS=1` (`ferroscript-eval-path:` lines), on the merged head:

| Program | Direct path | Unit pipeline |
| --- | ---: | ---: |
| octane-code-load (200 iterations) | 400 indirect | 0 (400 before) |
| tooling-uglify | no eval (its DEFNODE uses `new Function`) | - |
| web-like snippets (`target/evalfix/web.js`) | 40 indirect, 70 direct | 20 indirect (strict or `let`), 1 direct (reads a local) |

The web snippet: 50 top-level `eval('(' + json + ')')`, 20 of the same in a
function, 20 library chunks and 20 IIFEs through a global eval alias, 10
strict and 10 `let` chunks, `new Function`, and 20 direct evals reading a
local. Before, all 131 compiled evals took the unit pipeline.

### Exactness of the fallback

Each exclusion falls back to the unchanged unit path:

- Strict eval code needs its own variable environment; top-level lexical
  declarations need a fresh declarative environment per evaluation. Neither
  is modelled by the script root.
- A directive's value is the completion; script preparation drops directive
  prologues. `may_start_with_directive` is a conservative token scan.
- Code with a direct eval or `with` inside: the direct emitter's global-name
  placement assumes nothing can add a binding between a site and the global
  scope. The same holds for classic scripts prepared this way, and is wrong
  there: in `run --tiered` (any threshold), a closure in a function whose
  direct eval adds a `var` still reads the outer global:

  ```js
  var dynamicOuter = 10;
  function directShadow() {
      var before = function () { return dynamicOuter; };
      eval('var dynamicOuter = 12');
      return before();           // 12; tiered scripts give 10
  }
  print(directShadow());
  ```

  This is a pre-existing bug in tiered script preparation (main has it); eval
  code avoids it by falling back.
- Direct eval: any preparation error falls back, because a direct eval
  context permits `new.target`, `super` and `arguments` that the script goal
  rejects; the unit path reports the right errors. Large (> 1 KiB) direct eval
  code that mentions a declaration keyword is not tried at all, so declaring
  library code does not parse twice.

## Semantics covered, and how

`tests/js/eval-indirect-paths.js` (65 cases plus checks) and
`tests/js/eval-direct-paths.js` (44 cases plus an async check) hold node's
outcome for every case (generated with node v26 running the file as a
classic script; QuickJS agrees on every case). They cover:

- completion values: expressions, empty code, `var` only, loops with none,
  some, `break` and `continue` iterations, `for-in`, labelled breaks, `if`
  without else, `switch` fallthrough and no match, `try`, `catch`,
  `try/finally`, blocks, function declarations;
- indirect declarations: configurable, enumerable, writable global
  properties, deletion, Annex B block functions, redeclaration, a function
  shadowing a var, generators and async functions, vars staying local to
  functions, closures over eval globals, global `let` conflicts (SyntaxError),
  non-configurable globals blocking function declarations (TypeError),
  repeated sources redeclaring, a deleted eval binding no longer read by code
  that read it before, and its redeclaration;
- direct eval in the caller's variable environment (and deleting what it
  declares), parameters, function declarations, private lexical declarations,
  strict callers and strict code, `this` in functions and methods,
  `arguments` and mapped writes, `new.target`, `super` property access, class
  field initializers (and `arguments` there: SyntaxError), parameter
  defaults (including a default declaring a var), arrows and their `this`, a
  generator suspended across eval, an async function awaiting before eval,
  lexical conflicts in the function and in a block (SyntaxError), catch
  parameters, syntax errors, eval inside eval, aliased eval (indirect),
  shadowed eval, closures created by eval called 2,000 times after the call
  returned, a closure created before the eval seeing the var it adds, cached
  and static variable sites in a loop around an eval that adds a shadowing
  var midway, a hot loop of evals adding vars, `with`;
- the direct path's own cases: JSON literals, self-contained closures, a
  strict caller's octal literal (SyntaxError on the unit path), `new.target`.

`tests/js/eval-distinct-units.js` (from the fixed-cost work) adds more than
128 distinct expressions, hot eval functions and 150 distinct `Function`
constructors.

Where they run: the whole-module `js_regressions` harness has no dynamic
compiler, so these files guard their eval cases with
`typeof globalThis.eval === 'function'` and print their success line either
way. The cases execute in `tier0_js_corpus` (linked units, both compiler
configurations, thresholds inf and 2) and `tier0_independent_js_corpus`, and
under the CLI in native, interpreter-only and tiered modes; there they print
`ok` only if every case matched node.

Two direct-eval cases fail on main on both paths and are left out of the
tests: `eval("super()")` in a derived constructor (ReferenceError: the
receiver is not bound) and `eval("this.#x")` (TypeError: dynamic compilation
not supported).

## Results

Measured on the merge of this branch with main `77ad11da` (`7b4b73a9`)
against `77ad11da` itself (built from a clean worktree). Micro-loops,
instructions per eval (`target/evalfix/mk.py`); `ind_tiny` is past the
128-entry expression cache. node v26.13.0 `--jitless` and QuickJS-NG 0.16.2
were measured once on the same loops.

| Operation | native before | after | tiered before | after | interp. before | after | node --jitless | QuickJS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| indirect `1 + i`, distinct, past the cache | 4.61 M | **113 K** | 4.63 M | 114 K | 4.63 M | 114 K | 34 K | 22 K |
| indirect `1 + i`, first 128 (expression path) | 122 K | 124 K | 125 K | 125 K | 125 K | 125 K | 124 K | 20 K |
| direct `1 + i`, distinct | 5.09 M | **119 K** | 5.08 M | 120 K | 5.09 M | 121 K | 28 K | 18 K |
| indirect 1.2 KB of function declarations | 7.02 M | **821 K** | 7.03 M | 822 K | 7.03 M | 823 K | 287 K | 714 K |
| indirect 11.7 KB | 25.10 M | **5.52 M** | 25.10 M | 5.52 M | 25.09 M | 5.52 M | 2.50 M | 6.99 M |
| direct 11.7 KB (declares in the caller: unit path) | 25.71 M | 25.75 M | 25.70 M | 25.75 M | 25.72 M | 25.74 M | 2.50 M | 6.61 M |
| indirect 11.7 KB, same source repeated | 872 K | 574 K | 872 K | 574 K | 872 K | 575 K | 185 K | 7.04 M |
| indirect `1 + 2` repeated (expression cache hit) | 3.7 K | 3.8 K | 4.5 K | 4.6 K | 4.5 K | 4.6 K | 0.5 K | 18.6 K |
| indirect `3 + 4` repeated, past the expression cache | 6.8 K | 4.7 K | 7.6 K | 5.5 K | 7.6 K | 5.5 K | 1.1 K | 18.7 K |
| direct `1 + 2` repeated | 9.7 K | 7.4 K | 10.5 K | 8.2 K | 10.5 K | 8.2 K | 1.1 K | 17.0 K |
| `new Function` small | 173 K | 173 K | 175 K | 174 K | 176 K | 176 K | 49 K | 33 K |
| `new Function` 11.7 KB | 5.36 M | 5.37 M | 5.36 M | 5.37 M | 5.36 M | 5.37 M | 2.20 M | 7.79 M |

Indirect eval now costs 0.46 M instructions per KB, `new Function`'s rate,
against 1.7 M; the fixed part of a qualifying eval is about 110 K.

Workloads (G instructions, N minus 0):

| Workload | native | tiered | interpreter only |
| --- | --- | --- | --- |
| octane-code-load | 39.69 -> **10.45** (-73.7%) | 39.75 -> **10.50** | 39.80 -> **10.49** |
| tooling-uglify | 5.152 -> 5.152 | 6.420 -> 6.420 | 13.081 -> 13.081 |
| tooling-acorn | 10.528 -> 10.528 | 13.250 -> 13.250 | 31.502 -> 31.502 |
| zoo-richards | 7.810 -> 7.810 | 8.399 -> 8.399 | 27.876 -> 27.876 |
| app-objects | 10.548 -> 10.548 | 10.874 -> 10.874 | 20.818 -> 20.818 |

Cached tiered page (`shared-bench/page.js`, deterministic, three runs):
244.20 M before, 244.30 M after (+0.04%).

Memory: code-load's peak RssAnon (native, polled) falls from 113 MiB to
47 MiB (tiered 114 -> 48, interpreter only 113 -> 48): no Wasm module or
native root per eval remains.

## Retention

Loops of distinct small indirect evals (`var tN = i; tN + 1`,
`target/evalfix/ret*.js`), each run alone under
`systemd-run --user --scope -p MemoryMax=8G -p MemorySwapMax=0` with a timeout:

| | Before (`77ad11da`) | After |
| --- | ---: | ---: |
| 100,000 evals: instructions | 469.1 G | 12.9 G |
| 100,000 evals: peak RssAnon | 27 MiB | 24 MiB |
| 100,000 evals: linear memory | - | 21.3 MB |
| 1,000,000 evals: peak RssAnon | not run (about 78 min) | 203 MiB |
| linear memory after 20,000 evals | 4.19 MB | 4.65 MB |

**Retention is not bounded, before or after.** Both paths leave each
compiled unit's data in the dynamic arena: about 176 bytes per distinct eval
before and 200 after (bytecode, root recipe, descriptor directory). Units
themselves are released (the reuse map entry, namespace and sources go), but
`dynamic.rs` never reclaims arena data, because a unit's data can hold
canonical names that other code keeps by offset and string literals that
escaped as StaticStrings. A million distinct evals keep about 200 MB; the
faster path makes that reachable in 30 s instead of hours. Bounding it needs
a reclaiming arena: place a unit's new canonical names apart from its code
region, and free the code region once the release pass has freed the unit and
a heap census finds no StaticString, string view, interned key or RegExp
record pointing into it (the release pass already censuses Function code
indices and source descriptors the same way). That is a runtime change I have
not made.

The expression cache keeps its role: at 125 K for a distinct expression it is
no longer cheaper than the direct path (112 K), but its hit (3.8 K) beats the
reuse map's (4.7 K), and its retention is bounded (128 entries, 1 MiB).

## What remains on octane-code-load

52 M instructions per iteration (10.45 G for 200) against node --jitless's
30 M (6.1 G) and QuickJS's 95 M (18.9 G). By a frame-pointer profile: preparation 62% (the streaming preparer for
jQuery's 95 KB about 46%), running the evaluated code and its first-call
body emission about 30%, staging and decoding the source string into the
host 5% (`fs_dynamic_store`, `utf16_string`, the reuse digest). V8's
preparser is the reference for the remaining preparation cost.

## Files

`src/tier0/direct.rs` (`EvalCode`, `eval_eligible`, `prepare_code`, the
eval root's declarations), `src/tier0/direct/stream.rs` (the `independent`
field), `src/tier0/recipes.rs` (`fs_tier0_eval_bindings`), `src/units.rs`
(routing in `compile_dynamic_tracked`, `compile_direct_source`'s eligibility
check and release of unowned holds, `may_start_with_directive`,
`likely_declares`), `tests/js/eval-indirect-paths.*`,
`tests/js/eval-direct-paths.*`.

## Checks

On `7b4b73a9` (this branch merged with main `77ad11da`), test262 profile;
the release CLI was rebuilt at that head for every measurement above:

- `js_regressions`, `FERROSCRIPT_JS_VARIANTS=default,unoptimized`, all
  scripts in 14 filtered batches: 0 failures.
- `scripts/agent-cargo.sh test --lib`: 482 passed, 0 failed, 22 ignored.
- `tier0_js_corpus`, `FERROSCRIPT_CHECK_ENCODE=1`, both variants: threshold
  inf 1,398 cases, 0 compilations, 0 failures; threshold 2 1,398 cases,
  7,265 compilations, 0 failures.
- `tier0_independent_js_corpus`, threshold inf: 1,398 cases, 0 regressions.
- `scripts/agents.py check --path .`: clean.
- Both corpora also passed after each eval-path commit (`16616d5b`,
  `f633eb8d`, `58c0e7bc`) before the merge. Every eval-related `tests/js`
  script passes through the CLI natively, interpreter-only and tiered at 2,
  the same as on `77ad11da` (`tier0-eval-function-environments.js` fails
  under plain `run` on both: a linked-unit fixture).
