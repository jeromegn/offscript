# Page-host and standalone corpus results

The page test links classic scripts into an independently built Browser runtime. A document's scalar, tuple and text-result imports are in the runtime image. A private closure retains the original logging function, reflect apply and own-property operation. Before author code runs, the host roots the closure and removes its temporary global names. Each invocation checks the typed result fields independently of the script's output. A root-realm membership site reads a present computed key, invokes a child which reads an absent computed key, then reads the original key again. The adjacent reads use the original string objects. This detects a cached string restored beside a different realm's canonical offset.

Each applicable script runs as classic text, indirect eval and the body of a Function constructor. For each form, the host runs three visits in one Store, one more visit in a new Store sharing the same history, and a synchronous promotion control. The root is live when the child returns. Child roots leave scope, the Store collects, and unused script units are released before the replacement child gets the same host document id. The engine allocates its internal realm tag. A failure breaks that Store's sequence. Independent fresh-Store, synchronous and other source-form controls still run. A script without a stdout file must finish without an uncaught exception. The tests compare all bytes when an oracle exists.

At thresholds 2 and 300 the defaults/template case also holds its compiler worker until the training child has been retired. The old ticket must reject installation after the worker finishes. The fresh Store must install a history batch and the script must produce its digest. The suite does not assume that a busy worker finishes at any particular instruction. The `inf` pass leaves script and dynamic functions interpreted according to their normal eligibility rules.

The standalone test builds the public crate as an external dependency with default features disabled. The public target compiler produces an eager module for each source. The host links the documented imports, owns its console and enables shared memory. A WAT-only producer also runs through `finish` without installing the JavaScript runtime. That configuration exposes dangling runtime helper calls that a complete JavaScript target can mask. The three threshold settings change the page test. Standalone compilation uses the same native path each time.

See the [workflow instructions](agent-workflow.md#page-host-and-standalone-target-corpora) for commands, filters and pool sizes.

## Landing inventory on `40042430`

The comparison key is a fixture, source form and visit, and failure signature.
The standalone key identifies the run or stdout phase. JavaScript exceptions
retain their message. Wasm traps retain the trapping function and reason.
Stdout differences include the first differing byte and a SHA-256 of the
complete output. Each threshold has its own inventory. The WAT-only public
target probe, worker setup and trusted-prelude checks remain unconditional.

| Threshold | Page fixtures failing / run | Distinct page failures | Page test seconds | Peak RSS, MiB |
| --- | ---: | ---: | ---: | ---: |
| 2 | 160 / 925 | 244 | 165.10 | 1262 |
| 300 | 61 / 925 | 112 | 102.95 | 1048 |
| inf | 19 / 925 | 63 | 94.25 | 808 |

The standalone boundary compiled successfully with the custom-target helper
fix. Both the two-argument constructor reductions still observe a duplicate
prototype read. The standalone target is eager and uses the same two
signatures in all three inventories.

## Corpus and controls

The branch adds the host tests on top of `09a506d3` and the merged template fix. Its corpus contains 924 scripts. The Browser runs 920 classic scripts, 909 as indirect eval and 879 as Function bodies. Two documents require blocking `Atomics.wait` and two require server fetch semantics. The 11 eval and 41 Function exclusions affect only those transformed executions. They cover global declaration attributes or visibility, outer `arguments`, and fixture-specific stack coordinates or recursion depth. The source lists filenames and reasons. Two Wasm quota tests run their measured realms in separate Stores since their checked outcome consumes a nonrefundable Store resource. Newly added scripts are eligible in every context by default.

| Page-corpus branch | Failing author scripts | Test loop seconds | Peak RSS, MiB | Installed history offers | Training completions after retirement |
| --- | ---: | ---: | ---: | ---: | ---: |
| Threshold 2 | 158 | 304.81 | 1,310 | 12,523 | 4 |
| Threshold 300 | 60 | 144.34 | 1,037 | 2160 | 3 |
| Interpreter only | 21 | 166.79 | 778 | 0 | 0 |

The failures count distinct scripts. The trusted-prelude check is independent and also failed in children on this branch. The 2 run recorded 5,326 child probes returning `undefined` for both a text result and its saved tuple field while returning the correct scalar status 200. The classic text, indirect eval and Function bodies are each compared with the original oracle. The host does not turn an unexpected mismatch into a skip. Timings in this table are for the four test workers and exclude Cargo and initial runtime compilation. RSS is the test process's Linux high-water mark. Installation totals depend on worker timing.

The standalone run at 2 took 561.35 s and 2.53 GiB with four workers. It ran 909 fixtures and reported four failures. Two of those fixtures, `startup-encoded-descriptors` and `web-assembly-import-scalars`, assert named source frames. The public standalone linker's stack imports deliberately return headers only. The final list includes them alongside `direct-call-feedback` and `error-stack`. Eleven fixtures need Web Crypto, one needs compression, and one needs JSPI. The run at 300 selected 907, skipped 17, and took 481.15 s and 2.56 GiB with four workers. The final default uses six standalone workers. The `inf` run selected the same 907 and took 374.07 s and 2.99 GiB. Both of the latter runs failed two author scripts and the independent WAT-only dependency probe.

The two target failures were `text-decoder` (prototype lookup before label conversion) and `web-assembly-error-prototypes` (the fixture's Wasm error-prototype assertion). These inputs remain in the corpus. The WAT-only module reported an unresolved `$fs_read_prototype_site`. Installing all JavaScript runtime preludes for the ordinary scripted cases can conceal that missing dependency.

The unchanged regression runner passed 924 scripts. The regular library suite passed 723 tests and the CLI suite passed 29. The Script interpreter corpus passed all 1,848 cases at each threshold, with 9,924 compilations at 2 and zero at `inf`.

## Historical controls

Each historical worktree checkout received the same 924 JavaScript inputs and test-only host code. The compiler, runtime and linker came from the indicated revision. The page run used threshold 2. Each standalone test also finished a WAT-only translation. Counts in the two script columns exclude independent prelude and WAT checks.

| Engine | Failing page scripts of 920 | Root key after child lookup | Replayed template | Failing standalone scripts of 907 | WAT-only boundary |
| --- | ---: | --- | --- | ---: | --- |
| `e3c04d30` | 159 | Correct | `ReferenceError: completed` | 2 | Missing prototype reader |
| `d7e54c62` | 160 | Wrong on 5,317 visits with a decoded error | `ReferenceError: completed` | 3 | Missing prototype reader |
| `09a506d3` | 159 | Correct | `ReferenceError: completed` | 2 | Missing prototype reader |
| `09a506d3` plus replay fix | 158 | Correct | Correct in the classic visits | 2 on final standalone selection | Missing prototype reader |

Each historical page run recorded four compiles released after child retirement. The first classic visit following training and a fresh-Store replay both reported the missing `completed` binding. The existing `with-statement.js` also failed in every historical build when the initializer in a replayed Function body failed to write the object property. The template fix removes these two symptoms. Evaluating the whole template fixture as another layer of indirect eval can still hit the separate dynamic entry trap. On `d7e54c62`, `own-query-tail-operand.js` also printed `true//2` in place of `true/entry/2` in both consumers.

The historical page loops took 170 s, 172 s and 191 s on `e3c04d30`, `d7e54c62` and `09a506d3` respectively. With the six-worker standalone pool, the corresponding combined page and target **command** times were 12m02s, 10m44s and 12m40s, including wrapper and build time. All used the wrapper's 8 GiB test scope. The first four-worker calibration on the page-corpus branch took 16m53s including its two builds. That measurement motivated the larger standalone pool.

## Integration results

The scratch merge `79609ee26` contains the test branch, its replay fix and `agent/realm-audit` at `7ed05a870`. Of 929 scripts, 925 ran as classic pages, 914 were eligible for eval, and 884 for the Function constructor. The standalone consumer ran 912. The four page exclusions and 17 standalone exclusions have the same capability reasons as on the test branch.

| Threshold | Page scripts failing | Target scripts failing | Page loop, s | Target loop, s | Both commands | Peak test RSS, GiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | 160 | 2 | 192.61 | 375.03 | 10m35s | 3.10 |
| 300 | 61 | 2 | 115.98 | 378.58 | 8m16s | 3.04 |
| inf | 19 | 2 | 111.31 | 370.36 | 8m06s | 3.01 |

The independent typed result and key-membership checks passed at all three thresholds. The JSON prototype mutation fixture also passed. At threshold 2 the host installed 12,545 history offers, observed four compiles completing after training-child retirement, and compared output in 4,606 classic, 4,377 eval and 4,320 Function visits. The `inf` control recorded zero installations.

The `fs_dynamic_run` trap occurred in 149, 42 and zero fixtures at 2, 300 and `inf` respectively. Three additional fixtures on the audit branch hit it at 2. They were `call-register-inputs`, `call-window-values` and `object-build-and-strings`. The independent WAT-only check also failed at every setting. It is excluded from the two per-script failure columns.

## Reductions on the merged audit build

Put a snippet into its own `.js` file and select its directory with `FERROSCRIPT_HOST_CORPUS_DIR`. Unless a different configuration is specified, use the page command in the workflow at threshold 2. The harness supplies the preceding visits, drops roots and supplies the same Engine and history to the fresh Store. These examples refer to the observed failing phase. A reduction with a throw needs no output file. For output comparisons, put the expected line and a final newline in the matching `.stdout`.

- **Dynamic entry trap.** In a classic script call `(0,eval)("function wait(x){return x+1};class C{#a=1;m(){return this.#a}} for(let i=0;i<400;i++)new C().m()+wait(i)")`. The fresh-Store visit traps at `fs_dynamic_run` with a Wasm `unreachable`. This also occurs in eval of fixtures which contain no explicit eval call since the host wraps that whole text in an eval. A second reproduction uses just twelve iterations of `new C().m()+g()` with `function g(){return 1}` and the same private field. At threshold 2 this signature occurs in 149 audit fixtures. Some of those fixtures have a second failure in another context. The number of independent compiler defects behind these matching stacks remains open.
- **Class source.** Run `function f(){return class X{m(){}}} if(f().toString()!=="class X{m(){}}") throw Error(f().toString());` as a Function body. The result contains `){return class`. A class with a default constructor produces another substring of the enclosing function. In the larger fixtures, an instrumented copy located the first failing assertions at `oxc-eager-script.js` line 17, `tier0-setup-programs.js` line 55 and `tier0-setup-sites.js` line 47. All three compare class source. This comparison still fails with synchronous promotion and with the threshold set to infinity.
- **Large dynamic source.** The classic script `(0,eval)('/*'+'x'.repeat(450000)+'*/ function shortName(){return 1}shortName()')` reports `dynamic compilation failed: name out of bounds`. Constructing the padded text in JavaScript removes the harness's source marshalling from this reproduction. `Function` has the same diagnostic. A padded 140,000-character case in the small-fixture sweep succeeded. The corpus's `large-local-slots` and `tier0-outer-scope` hit this error with ordinary code.
- **Constructor prototype in a child.** Run `function C(){} C.prototype=7; let caught=false; try{void ({} instanceof C)}catch(e){caught=e instanceof TypeError} if(!caught)throw Error("missing TypeError");` in root and child. The root throws the required TypeError in the expression. In the child the expression completes normally. Both original instanceof fixtures exercise this.
- **WebAssembly.JSTag in a child.** In each visit read `const w=WebAssembly,d=Object.getOwnPropertyDescriptor(w,"JSTag");`, compare `d.value instanceof w.Tag`, and delete `w.JSTag` before leaving. The regression and its reduction first make a sloppy assignment to the read-only JSTag. In the child, writable, enumerable and configurable are still false, false and true, and `w.JSTag === d.value` still holds. The Tag check changes from true to false.
- **Catch binding on replay.** In indirect eval run `var out,f;try{throw "a"}catch(err){for(var err in {key:2})out=err;f=()=>err} if(err!==undefined||out!=="key"||f()!=="key") throw Error([out,f(),err].join(","));`. In the fresh Store the diagnostic is `key,,`. The loop saw the key but the escaping closure lost it.
- **TDZ diagnostic.** Run `function fail(){try{early}catch(e){return e.message}let early=2}for(let i=0;i<50;i++)if(fail()!=="early")throw Error("TDZ name "+fail())`. The established engine oracle names the binding. After promotion the first child and the fresh Store returned the text `undefined` for the name. The error class remained ReferenceError.
- **Class heritage in eval.** Indirectly evaluate `class B{} function maker(){return class extends (new.target||B){}} if(Object.getPrototypeOf(new maker)!==maker)throw Error("wrong new.target");`. The class inside `new maker` takes the fallback superclass. This reduces the assertion in `tier0-class-body-context`.
- **Stack frames.** In `error-stack.js`, root and child can disagree about whether to show an Error subclass constructor. A smaller input is `class E extends Error{constructor(){super("message")}} function make(){return new E()} for(let i=0;i<90;i++)make(); console.log(make().stack.split("\\n")[1].includes("make"));` with expected output `true`. At 2 the root matched and the first child printed false. The original fixture also checks dynamic Function names and job frames. Its byte-level mismatch depends on the execution context and tier.
- **Computed method in eval.** In `tier0-preparse-methods.js`, the failing call is `(new computed(4)).created()` at line 49. The class in `computed` chooses the method name using `new.target`. A smaller reproduction uses a two-argument equality checker, the declaration `class K{static read(){return 1}}`, and only lines 40 through 49 of the fixture. The direct call and the ordinary invocation of the computed method succeed. The call of the `created` method through the constructed result fails. Removing the extra class allowed this reduction to pass. The fresh-Store dynamic entry trap can occur independently in both versions.
- **Duplicate constructor type during promotion.** At threshold 2 the compiler emits a second declaration of `$fs_construct_call_type` while promoting `direct-call-feedback.js`. To reproduce the observed smaller case, keep lines 323 through 341 of that fixture, prepend `function dcAssert(ok,msg){if(!ok)throw Error(msg)} var dcCaught=false,dcConstructDepth=0;`, and run the resulting classic script through the worker. This exercises closures returning constructors which read `arguments.callee`, a replacement constructor and a recursive constructor with a budget check. The failure depends on worker timing. In a four-worker reduction sweep, one of three source-comment variants of the shorter constructor sequences triggered the diagnostic. Running the original fixture alone with call tracing enabled produced only the separate fresh-Store eval trap. The compiler diagnostic and the two declarations agree with the unconditional `module.add_type("$fs_construct_call_type", ...)` in `install_construct_entry`.
- **Standalone constructors.** Let `const order=[], T=new Proxy(function(){},{get(t,k,r){if(k==="prototype")order.push(k);return Reflect.get(t,k,r)}});`. Then call `Reflect.construct(TextDecoder,[{toString(){order.push("label");return "utf8"}}],T)`. The standalone target records `prototype,prototype,label`. The corpus expects `prototype,label`. Substituting `WebAssembly.CompileError`, a message with a logging `toString`, and an options object with a logging `cause` getter gives `prototype,prototype,message,cause` instead of `prototype,message,cause`. Separate custom-prototype, primitive-prototype and error-brand checks passed.
- **WAT-only custom target.** On the public compiler thread, call `translate_without_scripts(Default::default())`, `install_host_boundary("embedding_test_console")`, then `finish()`. The audit build fails name resolution at `return_call $fs_read_prototype_site`. This producer takes no author JavaScript.

Four isolated cases that failed with ordinary history passed together with `FERROSCRIPT_TIER_CACHE=0` at threshold 2. The inputs were the eval/class entry trap, the catch closure, the TDZ message and an inherited setter with a class field. This switch also changes portable compilation. The comparison identifies the configuration in which they diverged. The faulty compiler or link step remains open.

The targeted standalone control on `agent/prototype-site-fix` at `ce875e4d` passed both the WAT-only translation and the scripted consumer. Its helper fix is `b7a36065`. The audit merge tested above did not include that commit.

## Failing integration fixtures

Each row is independently selectable with `FERROSCRIPT_HOST_CORPUS_FILTER` and the page command in the workflow. The names identify checked-in reproductions at the scratch merge. A dash means the fixture passed at that threshold. The labels refer to the reductions above. For a failure dependent on worker scheduling, the full four-worker run and the individual trace can differ. The standalone failures and WAT-only producer are listed above the inventory.

| Failing input in `tests/js` | 2 | 300 | inf |
| --- | --- | --- | --- |
| `abort-signal.js` | dynamic entry | dynamic entry | — |
| `arguments-compact-consumers.js` | dynamic entry | dynamic entry | — |
| `arithmetic-pair-locals.js` | dynamic entry | — | — |
| `array-from-fast.js` | dynamic entry | — | — |
| `array-spread-bulk.js` | dynamic entry | — | — |
| `arrow-super-call.js` | dynamic entry | — | — |
| `block-scope-slots.js` | dynamic entry | dynamic entry | — |
| `brand-call-guards.js` | dynamic entry | dynamic entry | — |
| `call-protocol-fast-path.js` | dynamic entry | dynamic entry | — |
| `call-register-inputs.js` | dynamic entry | dynamic entry | — |
| `call-window-values.js` | dynamic entry | dynamic entry | — |
| `class-constructor-locals.js` | dynamic entry | — | — |
| `class-extends-requires-constructor.js` | dynamic entry | — | — |
| `class-field-define-semantics.js` | dynamic entry | — | — |
| `class-field-define-throws.js` | dynamic entry | — | — |
| `class-field-expressions.js` | dynamic entry | — | — |
| `class-field-function-names.js` | dynamic entry | — | — |
| `class-field-runs.js` | dynamic entry | — | — |
| `class-field-shapes.js` | dynamic entry | — | — |
| `class-heritage-constructor.js` | dynamic entry | — | — |
| `class-implicit-constructors.js` | dynamic entry | dynamic entry | — |
| `class-method-definitions.js` | dynamic entry | — | — |
| `class-self-reference-cache.js` | dynamic entry | — | — |
| `class-static-block-var-scope.js` | dynamic entry | — | — |
| `collection-inherited-reads.js` | dynamic entry | dynamic entry | — |
| `collection-method-calls.js` | dynamic entry | — | — |
| `construction-site-cache.js` | dynamic entry | — | — |
| `constructor-fields.js` | dynamic entry | dynamic entry | — |
| `constructor-fields-derived.js` | dynamic entry | — | — |
| `delete-super-reference.js` | dynamic entry | — | — |
| `direct-call-feedback.js` | constructor type, dynamic entry | dynamic entry | — |
| `direct-method-calls.js` | dynamic entry | — | — |
| `empty-add-and-typeof.js` | dynamic entry | — | — |
| `error-stack.js` | dynamic entry, stack | dynamic entry | — |
| `eval-distinct-units.js` | dynamic entry | dynamic entry | — |
| `eval-source-cache.js` | dynamic entry | dynamic entry | — |
| `eval-tier0-policy.js` | dynamic entry | dynamic entry | — |
| `function-compact-metadata.js` | dynamic entry | — | — |
| `function-name-characters.js` | dynamic entry | dynamic entry | — |
| `function-tostring.js` | class source, dynamic entry | class source | class source |
| `function-tostring-lines.js` | class source | class source | class source |
| `generator-class-static-fields.js` | dynamic entry | — | — |
| `generator-conditional-yields.js` | dynamic entry | — | — |
| `generator-yield-in-spread-array.js` | dynamic entry | — | — |
| `independent-address-operands.js` | dynamic entry | — | — |
| `inherited-method-sites.js` | dynamic entry | — | — |
| `instanceof-compact-constructor.js` | instanceof | instanceof | instanceof |
| `instanceof-fast-path.js` | instanceof | instanceof | instanceof |
| `intl-list-format.js` | dynamic entry | — | — |
| `iterator-result-shape.js` | dynamic entry | — | — |
| `json-reviver-define.js` | dynamic entry | — | — |
| `large-local-slots.js` | name bounds | name bounds | name bounds |
| `lazy-recovery-fallback.js` | dynamic entry | — | — |
| `lexical-environments.js` | dynamic entry | — | — |
| `lexical-locals.js` | TDZ name, dynamic entry | — | — |
| `map-set-native.js` | dynamic entry | dynamic entry | — |
| `name-filter-dispersion.js` | dynamic entry | dynamic entry | — |
| `native-array-pattern-elision.js` | dynamic entry | — | — |
| `native-call-arguments.js` | dynamic entry | — | — |
| `native-ops-length.js` | dynamic entry | dynamic entry | — |
| `native-supported-syntax.js` | dynamic entry | — | — |
| `numeric-tail-calls.js` | dynamic entry | dynamic entry | — |
| `object-build-and-strings.js` | dynamic entry | — | — |
| `optional-chain-private-super.js` | dynamic entry | — | — |
| `own-property-queries.js` | dynamic entry | dynamic entry | — |
| `oxc-catch-var-bindings.js` | catch binding | — | — |
| `oxc-class-name-scope.js` | dynamic entry | — | — |
| `oxc-debugger.js` | dynamic entry | — | — |
| `oxc-eager-dynamic-boundary.js` | dynamic entry | — | — |
| `oxc-eager-script.js` | class source, dynamic entry | class source | class source |
| `oxc-early-errors.js` | dynamic entry | — | — |
| `oxc-eval-native-compatibility.js` | dynamic entry | — | — |
| `oxc-function-catalog.js` | dynamic entry | — | — |
| `oxc-function-probes.js` | dynamic entry | — | — |
| `oxc-layout-sources.js` | dynamic entry | — | — |
| `oxc-native-body-context.js` | dynamic entry | — | — |
| `oxc-native-class-bindings.js` | class source | class source | class source |
| `oxc-native-class-bodies.js` | dynamic entry | dynamic entry | — |
| `oxc-native-class-islands.js` | class source | class source | class source |
| `oxc-native-class-suspending-keys.js` | dynamic entry | — | — |
| `oxc-native-construction.js` | dynamic entry | dynamic entry | — |
| `oxc-native-direct-eval.js` | dynamic entry | — | — |
| `oxc-native-named-class-islands.js` | dynamic entry | — | — |
| `oxc-preparation-names.js` | dynamic entry | — | — |
| `oxc-runtime-preludes.js` | dynamic entry | — | — |
| `oxc-tiered-eval-classes.js` | dynamic entry | — | — |
| `parallel-frontend-identities.js` | dynamic entry | — | — |
| `private-logical-assignment.js` | dynamic entry | — | — |
| `regexp-engine.js` | dynamic entry | dynamic entry | — |
| `regexp-fast-paths.js` | dynamic entry | — | — |
| `regexp-lazy-compile.js` | dynamic entry | — | — |
| `regexp-small-replacement.js` | dynamic entry | dynamic entry | — |
| `regexp-test-exec-protector.js` | dynamic entry | — | — |
| `replay-defaults-template.js` | dynamic entry | dynamic entry | — |
| `scalar-self-tail-calls.js` | dynamic entry | dynamic entry | — |
| `set-from-array.js` | dynamic entry | — | — |
| `snapshot-environments.js` | dynamic entry | — | — |
| `static-initializer-new-target.js` | dynamic entry | — | — |
| `strict-self-tail-code-guard.js` | dynamic entry | dynamic entry | — |
| `structured-clone.js` | dynamic entry | dynamic entry | — |
| `text-codec-hook.js` | dynamic entry | — | — |
| `tier0-class-body-context.js` | dynamic entry, heritage | heritage | heritage |
| `tier0-class-constructors.js` | dynamic entry | dynamic entry | — |
| `tier0-class-context.js` | dynamic entry | dynamic entry | — |
| `tier0-class-discovery.js` | dynamic entry | — | — |
| `tier0-class-logical-keys.js` | dynamic entry | — | — |
| `tier0-class-pattern-names.js` | dynamic entry | — | — |
| `tier0-class-recipes.js` | class source | class source | class source |
| `tier0-deferred-compact-leaves.js` | dynamic entry | — | — |
| `tier0-deferred-eligibility.js` | dynamic entry | — | — |
| `tier0-deferred-emission.js` | dynamic entry | — | — |
| `tier0-deferred-factories.js` | dynamic entry | — | — |
| `tier0-deferred-preparation.js` | dynamic entry | — | — |
| `tier0-delete-super-no-native.js` | dynamic entry | — | — |
| `tier0-direct-class-evaluation.js` | class source, dynamic entry | class source | class source |
| `tier0-direct-eval.js` | dynamic entry | — | — |
| `tier0-direct-preparation.js` | dynamic entry | — | — |
| `tier0-direct-suspension-creators.js` | dynamic entry | — | — |
| `tier0-emission-scopes.js` | dynamic entry | — | — |
| `tier0-eval-contexts.js` | dynamic entry | — | — |
| `tier0-eval-dynamic-captures.js` | dynamic entry | — | — |
| `tier0-eval-function-environments.js` | dynamic entry | — | — |
| `tier0-initializer-contexts.js` | dynamic entry | — | — |
| `tier0-lazy-context.js` | dynamic entry | — | — |
| `tier0-lazy-parse.js` | dynamic entry | — | — |
| `tier0-linked-units.js` | dynamic entry | — | — |
| `tier0-outer-scope.js` | name bounds | name bounds | name bounds |
| `tier0-preparse-contextual-ranges.js` | dynamic entry | — | — |
| `tier0-preparse-eager-fallback.js` | dynamic entry | — | — |
| `tier0-preparse-methods.js` | computed method, dynamic entry | computed method | computed method |
| `tier0-preparse-scratch.js` | dynamic entry | — | — |
| `tier0-promotion-global-names.js` | dynamic entry | — | — |
| `tier0-setup-programs.js` | class source, dynamic entry | class source | class source |
| `tier0-setup-sites.js` | class source, dynamic entry | class source | class source |
| `tier0-shared-class-bindings.js` | class source, dynamic entry | class source | class source |
| `tier0-shared-implicit-constructors.js` | class source, dynamic entry | class source | class source |
| `tier0-site-closures.js` | dynamic entry | — | — |
| `tier0-stream-unicode.js` | class source | class source | class source |
| `tier0-suspension.js` | dynamic entry | — | — |
| `tier0-suspension-async.js` | dynamic entry | dynamic entry | — |
| `tier0-template-context.js` | dynamic entry | dynamic entry | — |
| `tier0-wide-argument-streams.js` | dynamic entry | dynamic entry | — |
| `typed-bulk-ops.js` | dynamic entry | — | — |
| `undefined-reads.js` | dynamic entry | — | — |
| `wasm-promise-integration.js` | dynamic entry | — | — |
| `weak-key-cold-state.js` | dynamic entry | dynamic entry | — |
| `weak-keys.js` | dynamic entry | dynamic entry | — |
| `web-assembly-async.js` | dynamic entry | dynamic entry | — |
| `web-assembly-constructors.js` | dynamic entry | — | — |
| `web-assembly-import-order.js` | dynamic entry | — | — |
| `web-assembly-import-scalars.js` | dynamic entry | dynamic entry | — |
| `web-assembly-jstag-lazy.js` | JSTag | JSTag | JSTag |
| `web-assembly-legacy-exceptions.js` | dynamic entry | dynamic entry | — |
| `web-assembly-string-builtins.js` | dynamic entry | dynamic entry | — |
| `web-assembly-values.js` | dynamic entry | — | — |
| `web-global-messaging.js` | dynamic entry | dynamic entry | — |
| `web-platform-combined.js` | dynamic entry | dynamic entry | — |
| `with-statement-proxy.js` | dynamic entry | — | — |
| `with-statement-scopes.js` | dynamic entry | — | — |
| `with-statement-suspension.js` | dynamic entry | — | — |

## Portable compilation and early dynamic replay

The table-entry trap had one precondition that a standalone class-field test
did not expose. A native eval root is compiled against the current end of the
Store's function tables. Its first invocation normally appends its entries
there. A history offer made before that invocation could run the host's installer
first. The installer appended another batch, so the root trapped on its exact
table-length check before executing any declaration. The fix runs the root's
existing idempotent link export immediately before publishing the first
accepted offer. A history miss and a data-only root incur no extra Wasm entry.
The inherited-setter reduction hit this same table check. Its own field has
the expected value once both sets of table entries are linked in order.

Two other failures occurred after code had started executing.

- A catch parameter redeclared with `var` can share its parser symbol with
  the outer var under Annex B. The original catch compiled its reads in the
  active catch scope. Compiling the escaping arrow on its own lost that scope
  in its free-name descriptor. The compiler then read the global var, whose
  value was undefined. The interpreter-only activation, native promotion on
  the second call, and early native replay on the first call distinguish
  this from an installer fault.
- The direct environment-slot rewrite identified a binding by its numeric
  key and reused that number in the cold error edge. In a portable unit,
  the diagnostic must use the destination's canonical name. This also
  matters for lexical renaming, whose private tag can only encode a fixed
  source-name address. A successful read of an initialized slot never takes
  the error edge.

When two specialized constructors landed in the same batch, both adapters
declared the same named function type. The type is now shared by the adapters.
The historical `with-statement.js` initializer uses the literal and relocated
name matcher from the replay fix that landed in e4617b7c.
## Which constants can move

The optimizer sees three kinds of immutable unit imports. Data addresses name keys, string storage and site records. Source addresses identify reflection or stack descriptors. Code indices name entries in Wasm tables. Numeric constants, argument counts, attribute masks, slot numbers, instruction positions and relative lazy ids remain numeric even when they have the same bit pattern as an address. The compile-time identity is for matching and grouping. Keeping the original operand in executable code lets the destination Store choose its value.

| Pass or producer | Operand contract audited |
| --- | --- |
| Object environments, hoisting, bindings, environment slots | Identify a name to choose the operation. Keep the name operand for dynamic lookup and for errors on otherwise direct slot reads or writes. Hoisting tests numeric declaration flags separately. |
| Lexical locals | Private tagged keys encode the source name in their low 21 bits. Select that representation only for a fixed name that fits. Numeric TDZ marker 4 is independent of address placement. |
| Binding metadata and pooled declarations | Fixed keys can be packed with flags into i31 values. For a relocatable key, the unit initializer builds equivalent metadata after linking. |
| Global records, property lookup selection, numeric callee inference, class construction | Group like names by identity. A constructor miss runs the original field definition, including its original key operand. Numeric argument counts, guard flags, shape slot numbers and array indices stay literal. |
| Closure creation, constructor calls, scalar and wide adapters | Identify code indices, retain the linked index in guards, and relocate source-site operands. Scalar argument indices and strictness/arity constants do not move. Builtin declarations in the runtime image have fixed table indices. |
| Tier-0 creator and property recipes, class method tables, shared lazy stubs | The handlers consume descriptors, patch sites and names as data. Record relocations when moving these operands out of the instruction stream. Relative namespace ids become absolute at link. |
| Constant strings, descriptor bags, argument forwarding | Both a literal address and a unit import have a compile-time identity. The length of a static string and a descriptor's attribute bits are numeric. The code that reads `call` or `apply` passes a data-address operand. |
| Source resolution, layout, module record serialization, encoding | Negative source placeholders are markers until the source pass resolves them. Layout hashes do not execute. The record, WAT and binary emitters preserve imported globals. |
| Runtime image builders, configuration specialization, suspension state, cleanup | Fixed image addresses and feature values are established before linking units. Suspension states, value tags, numeric split operands and argument counts are genuine integers. The async Promise lookup belongs to the translated module's name directory. |

### Ratchet on the merge of 40042430

Each count is a fixture/phase/signature row. A fixture can fail in more than
one phase. The baseline ran 925 page fixtures and 912 standalone fixtures.
The additional eval-table regression takes the final counts to 926 and 913.
The WAT-only standalone probe passed on the merged baseline.

| Threshold | Page baseline (fixtures) | Page after fixes (fixtures) | Standalone before and after (fixtures) |
| --- | ---: | ---: | ---: |
| 2 | 244 (160) | 62 (20) | 2 (2) |
| 300 | 112 (61) | 63 (19) | 2 (2) |
| inf | 63 (19) | 63 (19) | 2 (2) |

At 2 the table-entry fault accounted for 183 phases in 149 fixtures. Once
the roots linked in order, fresh-Store visits reached the same outstanding
class heritage, computed method and stack-frame checks already observed in
other phases. Each changed stdout line now has its own exact signature when
the line count agrees. This distinguishes independently varying stack frames
at the same site and keeps new output differences visible.

| Remaining label | Page 2 | Page 300 | Page inf | Standalone, each threshold |
| --- | ---: | ---: | ---: | ---: |
| Class source text inside Function | 32 | 36 | 36 | |
| Large dynamic source, name out of bounds | 12 | 12 | 12 | |
| Primitive prototype in child instanceof | 6 | 6 | 6 | |
| Child WebAssembly.JSTag | 3 | 3 | 3 | |
| Eval heritage with new.target | 2 | 3 | 3 | |
| Eval computed methods with new.target | 2 | 3 | 3 | |
| Realm stack frames | 5 | 0 | 0 | |
| Reflect.construct prototype read | | | | 2 |

The threshold-2 differential compares all executable definitions, including
scalar and constructor adapters, outlined suspension functions, the install
function and the link and run exports. The control uses the same ids, capture
layouts and feedback at data +65,536, table +128 and namespace 16,384.
Ordinary numeric literals are compared as emitted. Only a symbolic relocation
may stand for the corresponding fixed address. Binding metadata needs a
matching linker initializer. Parameter positions, local types and the identity
of every local use are preserved when comparing differently numbered locals.
Loop labels now have deterministic, compiler-local identities, including when
a suspended loop is split into named helper functions.

One real optimization difference is the 700-instruction caller-size cutoff.
For example, `wideActuals` has 32 linked metadata loads. These make its
size estimate 697 or 699 operations depending on call feedback, versus
729 or 731 at fixed placement. The smaller image selects a unit-local named
read. For batches that differ, the checker repeats the fixed compilation with
the observed inlining decisions. Its generated callers and helper definitions
must then agree in full. All comparison storage is temporary per batch.

With the ratchet in verification mode, the threshold-2 run compared 382,979
function definitions across 11,076 portable batches. Eight definition
differences disappeared when the fixed compiler used the same size policy.
There were zero unexplained differences. The page checks at 2, 300 and inf
took 175, 98 and 96 seconds respectively, with peak RSS of 1.09, 1.01 and
0.77 GiB. Counts of compiled batches can vary with worker timing.

The standalone checks at 2, 300 and inf took 468, 504 and 470 seconds, with
peak RSS of 3.21, 2.95 and 3.16 GiB. Both checks together took 10m43s,
10m02s and 9m26s of test execution per threshold. These times exclude Cargo
builds and waiting for a shared build or test slot.

### Secondary dispatch and inline comparisons (merge of d4e166af)

Both corpora ran `equality-operands.js` and `secondary-bytecodes.js` successfully.
The page corpus ran 928 fixtures and skipped 4. The standalone corpus ran 915
and skipped 17. Regenerating all six inventories reproduced every existing
fixture, phase and signature exactly.

| Threshold | Page signatures | Standalone signatures | Page time / peak RSS | Standalone time / peak RSS | Combined time |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2 | 62 | 2 | 203 s / 1.39 GiB | 337 s / 3.13 GiB | 8m59s |
| 300 | 63 | 2 | 120 s / 1.07 GiB | 334 s / 3.24 GiB | 7m34s |
| inf | 63 | 2 | 97 s / 0.79 GiB | 337 s / 3.38 GiB | 7m13s |

The times cover test execution, excluding the Cargo build. At threshold 2
the differential check compared 394,244 bodies across 11,089 batches. Eight
differences disappeared when the fixed compiler used the portable compiler's
inlining decision. Zero differences remained.
