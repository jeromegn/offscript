# Equality, type tests and branches in a linked Browser realm

The [follow-up on the integration head](#equal-text-and-realm-reuse-after-integration-at-40042430) covers equal text in separate allocations, realm reuse and cold compilation. The original baseline below is 93dce983. The ignored library test `equality_operand_costs` runs a separately linked script in a Browser child realm. Each callback consumes live operands selected outside the loop. The control receives the same operands and a precomputed answer, takes the same side exit on a sentinel and writes its result to the same array. A value row returns the result. A branch row takes one of two integer-returning arms. The counter covers only entry execution. Setup, collection, compilation and installation between turns are outside the interval. Each figure subtracts the control from the median of three 8,192-iteration samples. The promoted run uses threshold 2 and a host-driven background worker. The interpreter run uses threshold infinity. Use `FERROSCRIPT_BRAND_RELEASE=1` and optionally `FERROSCRIPT_EQUALITY_ROW=eq/literal-` with the test.

The [operand measurements](benchmarks/equality-operands.csv) include equality and inequality, five quoted `typeof` names against seventeen input kinds, both branch directions, truth conversion, operand-returning logical operators, nullish coalescing, array detection and prototype chains. For an operand-returning expression used as a condition, the control branches on an already computed Boolean with the same outcome. Negative differences are possible when the test consumes a predicate directly and the control loads and tests a callback argument. These are increments over a complete callback, not disassembled instruction counts for the Wasm operator.

## What executes

| Expression | Before | After |
| --- | --- | --- |
| General strict equality | Runtime call. The small-integer pair test precedes Object, Number, text and the other heap kinds. Identical strings pass several type tests before reaching reference equality. | A linked native unit with a call gets a local common path. Two immediate Numbers compare their decoded values. Remaining references are narrowed to the Wasm equality hierarchy. Identical nonnumeric references settle immediately, as do distinct ordinary Objects. Numbers keep IEEE equality, including a boxed NaN and signed zero. Distinct strings and BigInts go to the complete runtime operation. Tier zero tests the small-integer pair and then the Number pair. It can settle identical nonnumeric operands and distinct ordinary Objects before calling general equality. |
| String against a literal | The compiler supplies a UTF-16 offset and length. Separately placed lazy bodies can carry a second copy of the same text. | An enumerated key with the same canonical offset decides equality in the local predicate. Otherwise the runtime checks the two string representations, lengths, equal offsets and contents as appropriate. First placement can use the Store's existing name address for a comparison literal of up to 64 UTF-16 units. A miss stays private and does not enlarge the name table. |
| Strict null, undefined, Boolean | The operand is compared to the corresponding immediate. A promoted lazy function can lose the compile-time proof that `undefined` is the unshadowed binding. | Undefined is the null Wasm reference. JS null and Booleans are distinct i31 values. Promotion preserves the no-shadow proof only for ordinary script with no dynamic scope and no binding called undefined. Direct eval, with and shadowed names keep ordinary lookup. |
| Loose null | A value can be undefined, null or a host-defined IsHTMLDDA callable. Other objects need no primitive conversion. | The local predicate tests the null reference, then the i31 null sentinel. A Function goes through the host-aware runtime path. General loose equality and its coercion order are unchanged. |
| Typeof compared with a literal | The runtime can derive a complete kind and ask for a Function's typeof string, even when only one kind is of interest. Tier zero can perform an environment lookup for a statically known parameter. | The literal chooses the test for number, string, symbol, bigint or Boolean. Object and function have ordinary fast paths. The stock runtimes recognize the flag on their falsy callable. The public custom-target builder still consults the target's typeof hook for any Function, so a host can choose its own marker. Scope-aware typeof remains in use for a potentially absent name. Simple parameters use their known storage. |
| Materialized and conditional truth | A canonical Boolean could be converted again, including between two logical negations and before a conditional jump. | Common predicates produce i32 for a condition and an i31 for a materialized Boolean. A second adjacent Not reuses the conversion. In the interpreter an adjacent Null and strict or loose comparison can also consume the saved left operand in one dispatch. An inverted branch changes direction. Comparisons share a continuation which can return the Boolean or take a forward conditional directly. A taken backedge still reaches the original heat and interruption checks. The complete conversion handles zero, NaN, empty strings, zero BigInt and host-defined callables. Logical operators still return and short-circuit their original operands. |
| instanceof | Creating any additional realm disabled the ordinary fast path. | The fast path checks the constructor's actual realm tag against the current tag. It checks the actual prototype and the intrinsic hasInstance descriptor. Bound functions, custom hooks, accessors and proxies retain general dispatch. The ordinary prototype walk still costs more for three links than for one. |
| Array.isArray | Each loop tested for a proxy and obtained the same record again before examining the target. | The intrinsic checks the Array representation first, then reads each proxy record once and checks revocation before unwrapping. It retains the special handling of Array.prototype. Calling the intrinsic from JavaScript still incurs lookup and call costs. |

The following paths explain why the same syntax produces different instruction counts.

| Input or expression | Tests and fallback |
| --- | --- |
| Two ordinary objects, functions, symbols or the same dynamic string | In a linked unit the integer check fails, both operands narrow to equality-comparable references, and reference equality runs. On an identical reference a Number check protects NaN. A distinct ordinary Object returns false. Other distinct references continue in the runtime. The interpreter has already attempted the pair-of-Numbers path when it reaches its identity test. |
| Two Numbers | The immediate pair uses signed integer values without a heap load. The general Number arm reads both doubles and uses IEEE equality. An identical reference to a boxed NaN must reach that arm. JavaScript Number wrapper objects still compare by object identity. |
| Two distinct strings or BigInts | Equal text at two addresses must be compared by length and UTF-16 contents, including rope contents. Equal BigInts can have distinct digit arrays. A failed reference guard does not prove inequality for either kind. Testing a single literal provides the offset and length at compile time and avoids constructing its JS string on the comparison path. |
| Booleans and null | A strict Boolean/null literal checks for the i31 representation and the expected payload. Other JS values cannot be equal to it. An unshadowed undefined literal instead tests the null reference. For loose null, the canonical undefined and null arms precede the special host callable case. |
| Typeof | An integer or boxed number satisfies the same Number test. An ordinary string or static string satisfies the string test. Function, including callable proxy, uses the callable test with the host exception. The object kind includes null, ordinary objects and several other GC representations. The undefined kind includes the absent global and the host exception. A potentially undeclared identifier uses the typeof-specific name lookup rather than throwing a ReferenceError. |
| Boolean or small integer as a condition | The null reference is falsy. Clearing bit one of the i31 payload separates false/null from true. Immediate Numbers test their decoded integer against zero. An ordinary Object is truthy. The slower arms check the double magnitude, string length or BigInt digit count. No JS Boolean heap object is needed. |
| Logical expressions | A conditional negation flips the branch direction. An adjacent second Not consumes the same conversion. Short-circuit AND/OR first test the left operand, then preserve or replace it with the evaluated right operand. Nullish coalescing checks only the two nullish representations. It must preserve false, zero and the empty string. A condition on the final expression may require a further truth test. |
| Interpreter continuation | Strict and loose comparisons, Not and type tests with Boolean results can consume Return or a forward conditional. A register-to-register Less feeding JumpFalse can compare two small integers and advance directly. Other ordered comparisons and taken backedges retain the ordinary dispatcher, including heat accounting. The saved accumulator remains available at a join. |

The changes add no interpreter opcode or per-site feedback storage. Local predicates are emitted on demand. The interpreter takes a register-only entry for existing type-test, literal-comparison and nullish operations when the rest of the function qualifies. None reads the original argument vector. The cold fallbacks preserve string contents across independent allocations, mixed numeric representations, overridden hasInstance and ordinary JavaScript coercions.

The earlier 82-instruction same-string figure in the JSX study used a different callback and control. In this experiment the baseline value row costs 70. Subtracting one experiment's control from the other experiment's test would mix callback, operand and result-storage costs.

For reproducing the two PMU runs, set the threshold separately on each invocation.

```sh
FERROSCRIPT_BRAND_RELEASE=1 FERROSCRIPT_TIER_THRESHOLD=2 scripts/agent-cargo.sh test --lib -- equality_operand_costs --ignored --nocapture
FERROSCRIPT_BRAND_RELEASE=1 FERROSCRIPT_TIER_THRESHOLD=inf scripts/agent-cargo.sh test --lib -- equality_operand_costs --ignored --nocapture
```

The semantic regression in `tests/js/equality-operands.js` uses Node's output and covers boxed/immediate numbers, NaN, signed zero, independent strings, a rope, BigInts, symbols, an undeclared identifier, a shadowed undefined, revoked proxies, custom and bound constructors and observable getters. Browser embedding tests exercise eval's shadowed undefined after promotion and foreign constructors before and after installing a hasInstance getter. A public custom-target test supplies its own host callable and selects its own marker for the three operations affected by IsHTMLDDA.

## Remaining costs

A literal gives the compiler a useful fact before either operand has a concrete Wasm type. A general callback receives two `anyref` arguments. Guest values include immediate Numbers, heap Numbers, immutable strings with multiple representations and internalized host references. Wasm `ref.eq` accepts equality-comparable references, and even identical boxed NaN compares false. A single unconditional `ref.eq` would give the wrong answer. On two unequal string allocations the new identity guard misses and a runtime call still compares their UTF-16 units. Reaching the identity target on untyped arguments would require moving a trustworthy representation proof to the caller or making a guarded lower-level comparison cheaper. A per-site operand history has a per-comparison update and storage cost on polymorphic code. This change uses compile-time facts and allocates no such history.

A branch can consume an i32 immediately. Returning a Boolean to a JavaScript caller requires the canonical i31 representation and result transport. A type test on an ordinary object is one Wasm type check in the local fast path, but a generic `typeof x === 'object'` has other successful representations, including arrays and JavaScript null. A string has two Wasm types. Loose null must honor a host's falsy callable. Reaching the same instruction budget across all operand kinds would require a cheaper common representation classifier, while preserving those distinctions.

Tier zero still loads bytecode operands and register values, maintains the accumulator, and transfers control to the next handler. Equality against the name `undefined` in a deferred body can require ordinary binding resolution. Propagating its scope proof into that bytecode or consuming a comparison with a known global slot would address a different cost from the equality helper itself. A method such as Array.isArray also pays for ordinary method selection and the call. The table isolates the entire language operation in the linked caller.

The promoted branch on two small integers meets the 15-instruction goal at 11 instructions. Returning the same comparison takes 15. Canonical string-literal equality reaches 20 as a value and 9 as a condition. A strict undefined test on an object reaches 4, and loose null on the same object reaches 5 as a condition and 14 as a value. A branch directly on an ordinary object reaches 2, compared with 18 to return its Boolean conversion. Several tier-zero materialized results still exceed twice the promoted budget.

There are costs on the fallback paths. Comparing equal text in separate allocations rises from 162 to 192 promoted and from 208 to 242 interpreted as a value. A promoted comparison on two doubles rises from 109 to 120. Branches on ordinary object identity also add three or four promoted instructions. Choosing a single fast path for a site whose parameters have no known kind changes the order in which these inputs reach their answer. The operand table includes these cases alongside the application measurements.

For the application measurements, the runner pins the CLI to CPU 12, primes its private compilation cache and subtracts a zero-iteration run of the same workload. The table gives the median of three user-mode instruction differences. Each candidate digest matched its reference. Application Wasm sizes are complete runtime-linked units, including their name and relocation sections. Native compilation is measured separately on the already emitted Wasm with a warm runtime cache, one Cranelift worker and alternating binaries.

The broad integer-ordering experiment increased interpreted typed-array work by 1.30%. Restricting the fast path to the existing register-bound loop form reduced it by 0.35% against the baseline. The retained version improved all sixteen interpreted workloads and fifteen native workloads. The application geometric means fell 1.267% promoted and 0.928% interpreted. Native typed-array instructions increased 0.029%. The largest relative unit increase was 552 bytes (0.91%) for app-proxy. Adding three independently named typeof helpers would have grown the proxy unit by 1.49%. One shared predicate for the three kinds kept that unit inside budget.

### Why standalone and linked truth conversion differ

Standalone Cranelift can inline the original truth-conversion helper into both its runtime callers and the page code. A linked unit instead crosses an instance boundary unless it carries its own common predicate. Applying the linked strategy to the standalone helpers regressed the fixed RayTrace driver. Replacing individual bodies in that driver isolated the difference. All four modules below ran in the same candidate engine, on CPU 12, with the gate's 8 MiB heap and setup subtraction.

| Whole RayTrace driver | User instructions |
| --- | ---: |
| Reference module | 783,598,637 |
| Candidate with linked truth bodies installed in whole output | 819,844,775 |
| Replace just strict equality and inequality with their reference bodies | 819,849,161 |
| Replace just truth conversion and logical negation with their reference bodies | 783,606,553 |

Whole compilation now retains the original truth-conversion and negation bodies. Shared runtime installation opts into the linked versions before installing host extensions. The final gate counted 783,583,901 → 783,592,344 instructions on RayTrace. Splay's score was 5,338 → 5,327. All six workloads passed.

## Measured instructions

The columns give baseline → candidate instructions per operation after subtracting the matched control. Complete operand combinations are in the CSV.

| Expression / input | Promoted value | Tier 0 value | Promoted branch | Tier 0 branch |
| --- | --- | --- | --- | --- |
| eq / object-same | 49 → 35 | 95 → 69 | 28 → 32 | 95 → 75 |
| eq / object-other | 49 → 33 | 95 → 81 | 28 → 31 | 95 → 85 |
| eq / function | 82 → 33 | 128 → 69 | 61 → 32 | 128 → 75 |
| eq / string-same | 70 → 33 | 116 → 69 | 49 → 32 | 116 → 75 |
| eq / string-copy | 162 → 192 | 208 → 242 | 141 → 192 | 208 → 248 |
| eq / rope | 162 → 192 | 208 → 242 | 141 → 192 | 208 → 248 |
| eq / double | 109 → 120 | 87 → 85 | 88 → 120 | 87 → 91 |
| eq / integer | 37 → 15 | 60 → 41 | 16 → 11 | 60 → 47 |
| eq / integer-other | 37 → 15 | 60 → 41 | 16 → 12 | 60 → 45 |
| eq / literal-canonical | 44 → 20 | 376 → 82 | 20 → 9 | 376 → 82 |
| eq / literal-copy | 170 → 182 | 370 → 209 | 146 → 177 | 370 → 209 |
| ne / literal-short | 40 → 51 | 310 → 130 | 13 → 41 | 310 → 136 |
| eq-true / true | 30 → 13 | 64 → 24 | 6 → 4 | 64 → 30 |
| eq-undefined / object | 56 → 4 | 162 → 150 | 38 → -7 | 162 → 154 |
| eq-null / object | 27 → 9 | 68 → 53 | 3 → 1 | 68 → 53 |
| loose-null / object | 38 → 14 | 102 → 68 | 14 → 5 | 102 → 68 |
| typeof-string / string | 51 → 17 | 244 → 64 | 27 → 8 | 244 → 70 |
| typeof-number / integer | 71 → 6 | 264 → 57 | 47 → -5 | 264 → 63 |
| typeof-undefined / undefined | 61 → 4 | 254 → 85 | 37 → -7 | 254 → 91 |
| typeof-object / object | 84 → 12 | 277 → 106 | 60 → 2 | 277 → 112 |
| typeof-function / function | 249 → 15 | 442 → 67 | 225 → 5 | 442 → 73 |
| instanceof / hit-1 | 768 → 212 | 799 → 245 | 769 → 216 | 799 → 245 |
| instanceof / hit-3 | 816 → 246 | 847 → 279 | 817 → 250 | 847 → 279 |
| instanceof / miss-1 | 783 → 221 | 814 → 254 | 784 → 225 | 814 → 254 |
| instanceof / miss-3 | 855 → 272 | 886 → 305 | 856 → 276 | 886 → 305 |
| array / array | 328 → 328 | 780 → 762 | 337 → 337 | 774 → 756 |
| truth / object | 113 → 18 | 160 → 57 | 19 → 8 | 160 → 31 |
| truth / true | 94 → 10 | 141 → 46 | -1 → -1 | 141 → 0 |
| truth / integer | 105 → 14 | 152 → 50 | 10 → 3 | 152 → 24 |
| operand / object | -1 → -1 | 0 → 0 | 13 → 2 | 47 → 25 |
| operand / true | -1 → -1 | 0 → 0 | -1 → -1 | 0 → 0 |
| operand / integer | -1 → -1 | 0 → 0 | 5 → -2 | 25 → 4 |
| coalesce / null | 31 → 14 | 254 → 91 | 44 → 18 | 301 → 116 |

### Linked Browser loops

| Body over control | Promoted | Tier 0 |
| --- | --- | --- |
| React factory | 5,910 → 5,542 | 16,764 → 16,383 |
| React without own queries | 3,394 → 3,080 | 11,529 → 11,364 |
| Redux factory | 5,857 → 5,490 | 15,793 → 15,398 |
| Redux without own queries | 3,332 → 3,026 | 10,882 → 10,707 |
| Class update | 1,539 → 1,538 | 4,634 → 4,377 |
| Class update, alternating | 2,826 → 2,541 | 7,492 → 6,884 |

### Application units

| Workload | Native user instructions | Tier 0 user instructions | Unit Wasm bytes | Native compilation, CPU ms |
| --- | --- | --- | --- | --- |
| app-async | 8,525,416,913 → 8,345,060,692 (-2.12%) | 15,200,371,626 → 15,005,441,493 (-1.28%) | 123,637 → 124,160 (+0.42%) | 294.3 → 297.4 |
| app-classes | 9,253,962,928 → 9,102,264,908 (-1.64%) | 21,959,191,444 → 21,847,436,904 (-0.51%) | 116,801 → 117,243 (+0.38%) | 242.8 → 255.3 |
| app-eventloop | 4,739,547,237 → 4,612,189,084 (-2.69%) | 13,769,408,027 → 13,556,909,228 (-1.54%) | 94,644 → 95,213 (+0.60%) | 189.2 → 196.6 |
| app-functional | 11,318,077,546 → 11,236,923,911 (-0.72%) | 33,970,092,461 → 33,842,787,892 (-0.37%) | 88,317 → 88,898 (+0.66%) | 165.4 → 169.4 |
| app-generators | 44,960,003,978 → 44,873,022,871 (-0.19%) | 48,348,614,308 → 48,074,375,843 (-0.57%) | 145,103 → 145,755 (+0.45%) | 287.8 → 292.2 |
| app-json | 16,259,640,548 → 16,074,633,541 (-1.14%) | 21,441,306,432 → 21,270,661,766 (-0.80%) | 64,260 → 64,667 (+0.63%) | 105.8 → 108.5 |
| app-mapset | 7,694,347,500 → 7,598,554,180 (-1.24%) | 19,356,964,668 → 19,199,090,674 (-0.82%) | 80,214 → 80,669 (+0.57%) | 138.3 → 140.9 |
| app-number | 11,357,639,842 → 11,320,384,570 (-0.33%) | 35,311,799,559 → 35,020,266,605 (-0.83%) | 64,904 → 65,483 (+0.89%) | 106.4 → 111.0 |
| app-objects | 8,792,772,701 → 8,714,735,941 (-0.89%) | 17,566,812,450 → 17,404,361,442 (-0.92%) | 65,136 → 65,514 (+0.58%) | 116.1 → 118.1 |
| app-proxy | 15,467,733,564 → 15,264,853,834 (-1.31%) | 30,902,787,664 → 30,625,822,920 (-0.90%) | 60,656 → 61,208 (+0.91%) | 118.0 → 114.6 |
| app-templating | 7,724,309,421 → 7,688,284,850 (-0.47%) | 14,974,555,268 → 14,882,061,621 (-0.62%) | 81,784 → 82,247 (+0.57%) | 146.1 → 148.3 |
| app-text | 7,389,059,227 → 7,380,868,916 (-0.11%) | 14,152,946,692 → 14,039,222,084 (-0.80%) | 70,435 → 70,936 (+0.71%) | 121.5 → 125.1 |
| app-typedarray | 12,790,050,524 → 12,793,778,528 (+0.03%) | 35,639,887,835 → 35,514,253,588 (-0.35%) | 75,877 → 76,215 (+0.45%) | 140.1 → 138.4 |
| app-vdom | 7,501,126,712 → 7,293,177,941 (-2.77%) | 21,161,351,470 → 20,669,660,426 (-2.32%) | 111,814 → 112,536 (+0.65%) | 250.8 → 272.2 |
| zoo-richards | 7,132,992,446 → 6,828,544,068 (-4.27%) | 22,251,652,934 → 21,828,522,525 (-1.90%) | 91,887 → 92,170 (+0.31%) | 204.3 → 225.4 |
| zoo-deltablue | 9,127,593,449 → 9,099,467,167 (-0.31%) | 28,748,733,512 → 28,665,822,259 (-0.29%) | 121,735 → 122,229 (+0.41%) | 280.7 → 290.5 |

Each application used five alternating candidate and reference compilations on CPU 12. Only app-async crossed a 15% difference in the initial sample. Ten more pairs brought its median difference to +1.1%. The table uses all samples for each workload and reports CPU time in milliseconds. The geometric mean of the candidate-to-reference ratios changed by +2.91%. The range was -2.9% for app-proxy to +10.3% for zoo-richards.

### Built-in sweep

| Operation | Native | Tier 0 |
| --- | --- | --- |
| array.isArray | 326 → 326 | 854 → 851 |
| string.compare-lt | 431 → 431 | 778 → 778 |
| string.equal-computed | 244 → 257 | 306 → 308 |
| string.equal-literals | 40 → 52 | 112 → 113 |
| class.instanceof-hit | 413 → 412 | 467 → 464 |
| class.instanceof-miss | 463 → 462 | 467 → 465 |
| arith.compare-mixed | 10 → 10 | 167 → 166 |
| arith.typeof-number | 90 → 1 | 124 → 101 |
| bigint.compare | 945 → 944 | 1136 → 1137 |
| syntax.typeof-object | 76 → 46 | 125 → 136 |
| syntax.nullish | 57 → 37 | 91 → 91 |
| syntax.loose-equal-mixed | 331 → 331 | 368 → 379 |
| syntax.strict-equal-mixed | 133 → 152 | 171 → 199 |
| intl.Collator-compare | 5935 → 5805 | 6467 → 6345 |

### Zoo landing gate

The reference executable is cand-93dce983-ferroscript. Percentages compare the reported candidate and reference statistics.

| Zoo workload | Run instructions | Score | Compile time | Compile instructions | Output bytes | Run peak RSS |
| --- | --- | --- | --- | --- | --- | --- |
| raytrace | +0.00% | +0.30% | +1.33% | +0.05% | +0.01% | -1.83% |
| richards | +1.26% | +4.25% | +0.78% | +0.05% | +0.01% | +0.11% |
| navier-stokes | -0.00% | -2.66% | +0.69% | +0.05% | +0.01% | +0.52% |
| deltablue | +0.01% | +1.61% | +0.22% | +0.06% | +0.01% | +1.15% |
| splay | -0.00% | -0.21% | -0.07% | +0.07% | +0.01% | +0.12% |
| crypto | -0.00% | -1.92% | +1.42% | +0.05% | +0.01% | -1.27% |

## Verification

At `feb3c556c`, all 1,856 default and unoptimized JavaScript regression cases passed, along with 731 library tests and 29 CLI tests. The minimal-feature helper sweep, worktree check, vendor replay and six-workload Zoo gate passed. The encoded interpreter corpora reported the following results.

- `tier0 corpus: threshold=2 cases=1856 interpreter_entries=133224 compilations=10034 failures=0`
- `tier0 corpus: threshold=4294967295 cases=1856 interpreter_entries=26872803 compilations=0 failures=0`

The second run used `FERROSCRIPT_TIER_THRESHOLD=inf`. The corpus prints this threshold as the maximum u32 value.

## Equal text and realm reuse after integration at 40042430

The linked Browser test compares a new right-hand string on each of 8,192 iterations. Setup parses escaped JSON outside the counter. Using a non-ASCII Latin-1 unit or a BMP unit above 255 gives each operand fresh one- or two-byte storage, including at length one. No earlier successful comparison can have shared that right operand's backing. The paired control reads the same array, calls through the same signature and returns the expected Boolean. The original five-unit row instead exercises two surviving String records whose backing can be shared after warmup. Both cases matter in a page.

On the merged equality branch before this repair, comparing distinct dynamic strings added exactly 30 promoted instructions and 34 interpreted instructions against 40042430. That difference held for all widths and lengths, including a mismatch in the first unit. The linked native guard tested for immediate Numbers, narrowed both operands to equality-comparable references, compared identity, rejected the ordinary-Object case and tail-called the runtime. The interpreter also checked for boxed Numbers. The runtime restarted its immediate-Number, Object and boxed-Number dispatch, narrowed both operands to String and compared their identities again. Its call to `fs_string_equals` included another identity test. Its length, cached-hash and backing checks are part of the original content comparison. No hash computation or canonical-name lookup accounts for the extra 30 instructions.

A miss now enters a shared runtime continuation. For two dynamic strings it passes the typed operands directly to `fs_string_equals`. Changing only that destination took 46 instructions off the promoted pair and 45 off the interpreted pair. The control, identity and small-integer rows stayed at their measured values. A literal comparison has its own cause. After the local canonical-name check failed, the old continuation narrowed the operand to String again and rechecked that same name hint.

A syntactic literal still gets a unit-local positive check for a matching relocated name. A miss passes the value, address and length to one runtime helper. The runtime checks the actual length once and passes it through to the byte or UTF-16 comparison. A mismatch at the first unit returns immediately. A one-unit string takes one load from each backing. A rope is flattened on demand and compared using its updated backing and start. None of this makes a hash table or adds state to a string, site, Store or realm.

`realm_equality_sites_across_retirement` uses the same linked entry in the root and child of a Browser Store, and also calls the root's warmed function on the child's bundle of values. It checks results against an independent truth table and a fresh Store, in the interpreter and after actual background installation. Each realm has a distinct host-marked IsHTMLDDA callable, string wrapper, object and generated string. The first child retires down to one live Realm. The replacement child uses the same relocatable script snapshot but a different enumeration key. The test verifies that deliberately different Store name placements really did produce different positive canonical offsets. The [realm cache audit](realms.md) records which facts belong to the source, which belong to a Store and which live on the primitive string.

To reproduce the text rows in the existing library target, select `equality_text_costs --ignored --nocapture`, set `FERROSCRIPT_BRAND_RELEASE=1`, and run separately with `FERROSCRIPT_TIER_THRESHOLD=2` and `inf`. Set `FERROSCRIPT_EQUALITY_LOADED_LITERAL=1` to load the literal into a binding and exercise the general operator in both operand orders. All four operand forms, including the one-unit first/last cases, are in the [text measurements](benchmarks/equality-text.csv).

A split that put a loaded left-hand literal behind a second call gave the five-unit row 145/196, but added up to 12 interpreted instructions over the parent when a variable held the literal on the left. Keeping both string representations in a single runtime entry gives 156/207 and improves every measured operand order. Against 40042430, independently allocated dynamic pairs save 6 promoted and 1 interpreted instruction at every measured width, length and mismatch position. A syntactic literal saves 4–15 promoted and 169–180 interpreted. For a literal loaded into a variable, the savings are 11–22 and 6–17 with the literal on the left, and 14–25 and 9–20 on the right. The larger differences for a syntactic literal in tier 0 include the previously landed equality specialization.

Each cell gives instructions over the matched control in the order **integration parent → merged equality before this repair → final**.

| Storage | UTF-16 units | Result | Two values, promoted | Two values, tier 0 | Against literal, promoted | Against literal, tier 0 |
| --- | --- | --- | --- | --- | --- | --- |
| latin1 | 1 | equal | 188 → 218 → 182 | 234 → 268 → 233 | 112 → 122 → 97 | 312 → 151 → 132 |
| latin1 | 1 | first | 176 → 206 → 170 | 222 → 256 → 221 | 112 → 122 → 97 | 312 → 151 → 132 |
| latin1 | 1 | last | 176 → 206 → 170 | 222 → 256 → 221 | 112 → 122 → 97 | 312 → 151 → 132 |
| latin1 | 8 | equal | 297 → 327 → 291 | 343 → 377 → 342 | 217 → 227 → 211 | 417 → 256 → 246 |
| latin1 | 8 | first | 176 → 206 → 170 | 222 → 256 → 221 | 120 → 130 → 114 | 320 → 159 → 149 |
| latin1 | 8 | last | 274 → 304 → 268 | 320 → 354 → 319 | 207 → 217 → 201 | 407 → 246 → 236 |
| latin1 | 64 | equal | 1081 → 1111 → 1075 | 1127 → 1161 → 1126 | 1029 → 1039 → 1023 | 1229 → 1068 → 1058 |
| latin1 | 64 | first | 176 → 206 → 170 | 222 → 256 → 221 | 120 → 130 → 114 | 320 → 159 → 149 |
| latin1 | 64 | last | 1058 → 1088 → 1052 | 1104 → 1138 → 1103 | 1019 → 1029 → 1013 | 1219 → 1058 → 1048 |
| utf16 | 1 | equal | 196 → 226 → 190 | 242 → 276 → 241 | 121 → 131 → 109 | 321 → 160 → 144 |
| utf16 | 1 | first | 184 → 214 → 178 | 230 → 264 → 229 | 117 → 127 → 109 | 317 → 156 → 144 |
| utf16 | 1 | last | 184 → 214 → 178 | 230 → 264 → 229 | 117 → 127 → 109 | 317 → 156 → 144 |
| utf16 | 8 | equal | 311 → 341 → 305 | 357 → 391 → 356 | 219 → 229 → 215 | 419 → 258 → 250 |
| utf16 | 8 | first | 184 → 214 → 178 | 230 → 264 → 229 | 117 → 127 → 113 | 317 → 156 → 148 |
| utf16 | 8 | last | 289 → 319 → 283 | 335 → 369 → 334 | 215 → 225 → 211 | 415 → 254 → 246 |
| utf16 | 64 | equal | 1151 → 1181 → 1145 | 1197 → 1231 → 1196 | 1003 → 1013 → 999 | 1203 → 1042 → 1034 |
| utf16 | 64 | first | 184 → 214 → 178 | 230 → 264 → 229 | 117 → 127 → 113 | 317 → 156 → 148 |
| utf16 | 64 | last | 1129 → 1159 → 1123 | 1175 → 1209 → 1174 | 999 → 1009 → 995 | 1199 → 1038 → 1030 |

For comparison, these rows use the original warmed operands.

| Value result | Promoted | Tier 0 |
| --- | --- | --- |
| string-copy | 162 → 192 → 156 | 208 → 242 → 207 |
| string-same | 70 → 33 → 33 | 116 → 69 → 69 |
| object-same | 49 → 35 → 35 | 95 → 69 → 69 |
| integer | 37 → 15 → 15 | 60 → 41 → 41 |
| literal-canonical | 44 → 20 → 20 | 376 → 82 → 82 |
| literal-copy | 170 → 182 → 166 | 370 → 209 → 199 |

#### Linked Browser loops

| Instructions over control | Promoted, parent → final | Tier 0, parent → final |
| --- | --- | --- |
| factory-10 | 5,910 → 5,542 | 16,764 → 16,395 |
| factory-no-own | 3,394 → 3,080 | 11,529 → 11,368 |
| redux-10 | 5,857 → 5,490 | 15,793 → 15,404 |
| redux-no-own | 3,332 → 3,026 | 10,882 → 10,701 |
| update-5 | 1,539 → 1,538 | 4,634 → 4,373 |
| changed-5 | 2,826 → 2,541 | 7,492 → 6,873 |

#### Application instructions, output and compilation

| Unit | Native instructions | Tier 0 instructions | Unit bytes, parent → before → final | Native compile CPU ms, parent → before → final |
| --- | --- | --- | --- | --- |
| app-async | -2.12% | -1.28% | 123,637 → 124,160 → 124,171 | 307.3 → 319.6 → 360.8 |
| app-classes | -1.63% | -0.48% | 116,801 → 117,243 → 117,250 | 233.0 → 257.2 → 238.7 |
| app-eventloop | -2.67% | -1.61% | 94,644 → 95,213 → 95,223 | 221.6 → 243.8 → 262.1 |
| app-functional | -0.45% | -0.37% | 88,317 → 88,898 → 88,910 | 237.1 → 232.1 → 176.1 |
| app-generators | -0.23% | -0.67% | 145,103 → 145,755 → 145,766 | 363.4 → 370.2 → 369.6 |
| app-json | -1.18% | -0.87% | 64,260 → 64,667 → 64,677 | 168.0 → 177.3 → 169.6 |
| app-mapset | -1.24% | -0.78% | 80,214 → 80,669 → 80,687 | 217.2 → 193.6 → 221.2 |
| app-number | -0.30% | -1.01% | 64,904 → 65,483 → 65,495 | 133.0 → 120.2 → 110.0 |
| app-objects | -0.86% | -0.94% | 65,136 → 65,514 → 65,526 | 153.7 → 176.0 → 115.8 |
| app-proxy | -0.99% | -0.82% | 60,656 → 61,208 → 61,218 | 110.3 → 109.3 → 105.5 |
| app-templating | -0.47% | -0.67% | 81,784 → 82,247 → 82,257 | 202.9 → 200.9 → 200.9 |
| app-text | -0.08% | -0.88% | 70,435 → 70,936 → 70,946 | 151.8 → 183.7 → 181.4 |
| app-typedarray | +0.03% | -0.36% | 75,877 → 76,215 → 76,233 | 172.8 → 181.6 → 192.1 |
| app-vdom | -2.75% | -2.23% | 111,814 → 112,536 → 112,541 | 334.1 → 335.8 → 233.4 |
| zoo-richards | -4.27% | -1.91% | 91,887 → 92,170 → 92,170 | 206.1 → 308.0 → 292.9 |
| zoo-deltablue | -0.31% | -0.24% | 121,735 → 122,229 → 122,241 | 419.4 → 406.7 → 399.1 |

Promoted instruction geometric mean -1.23%, worst +0.03%.

Tier 0 instruction geometric mean -0.95%, worst -0.24%.

#### Which units cost the compiler more?

Eight cold compilations per variant and unit used a warm runtime cache and a single compilation worker on CPU 12. The binaries were interleaved and their order rotated and reversed. The two compiler-instruction columns below use the same Wasmtime engine for every input Wasm and count only compilation on its calling thread. The inlining-off column is a diagnostic. Application execution and the linked Browser tables use their ordinary production settings.

| Revision | Median compile CPU, geometric change | Compiler instructions, inlining on | Compiler instructions, inlining off |
| --- | --- | --- | --- |
| Merged equality before repair | +5.14% | +2.13% | -0.25% |
| Extra per-unit literal miss and second import | +1.31% | +2.18% | -0.23% |
| Final shared runtime miss | -1.25% | +2.13% | -0.25% |

Before repair, the three largest measured CPU increases were zoo-richards +49.44%, app-text +21.01%, app-objects +14.51%.
With the shared miss, the three largest measured CPU increases were zoo-richards +42.14%, app-text +19.50%, app-eventloop +18.28%.

Before repair, the largest unit increase in bytes was app-vdom (+722 B). The largest proportional increase was app-proxy (+0.91%).
After repair, the largest unit increase in bytes was app-vdom (+727 B). The largest proportional increase was app-proxy (+0.93%).

| Unit | Local fast predicate bodies | Static calls to those bodies | Additional Wasm function-body bytes | Native guest function bytes, parent → final |
| --- | --- | --- | --- | --- |
| app-async | 6 | 35 | 324 | 368,341 → 374,041 |
| app-classes | 5 | 41 | 267 | 342,557 → 345,857 |
| app-eventloop | 6 | 115 | 349 | 265,881 → 271,845 |
| app-functional | 7 | 46 | 365 | 222,509 → 225,698 |
| app-generators | 8 | 58 | 414 | 470,291 → 471,972 |
| app-json | 7 | 35 | 350 | 130,990 → 134,275 |
| app-mapset | 5 | 41 | 298 | 197,181 → 198,313 |
| app-number | 4 | 25 | 259 | 162,744 → 164,458 |
| app-objects | 6 | 80 | 336 | 154,255 → 156,570 |
| app-proxy | 8 | 58 | 339 | 138,975 → 143,009 |
| app-templating | 7 | 45 | 392 | 160,451 → 161,074 |
| app-text | 6 | 72 | 369 | 151,129 → 153,534 |
| app-typedarray | 3 | 17 | 249 | 183,403 → 183,046 |
| app-vdom | 8 | 161 | 410 | 305,589 → 316,667 |
| zoo-richards | 4 | 68 | 214 | 273,634 → 274,346 |
| zoo-deltablue | 5 | 100 | 372 | 362,891 → 364,807 |

The earlier +2.91% aggregate came from a different branch point. Its largest increases were Richards (+10.3%), app-vdom (+8.5%) and app-classes (+5.1%). The emitted unit has at most one local function per needed fast predicate. Each comparison site calls that function; the native compiler may inline it. For example, app-vdom has 161 static calls to eight such bodies. Richards has no local strict-equality or string-literal body. Its 68 calls use four predicates for truth, quoted `typeof` and loose null. Its entire Wasm code section was byte-identical before and after this string repair.

The tested alternative put the String-to-memory miss in the unit. It kept two imported functions for literal misses. In app-proxy this took the local literal body from 48 to 80 bytes and pushed more function indices into a longer encoding; the complete unit reached 61,385 B (+1.20%). Sharing the miss in the runtime kept the site's positive path, removed the second import and brought app-proxy to 61,218 B from 60,656 B on the integration parent (+0.93%). There is one copy of the content fallback across linked units and one local literal predicate per unit that needs it. It allocates no site cell or runtime feedback.

Outlining keeps the identity and canonical-literal rows unchanged and recovers the code size of the local literal miss. It does **not** recover the compiler work of inlining the fast predicates. Across all 16 units, the final change and the merged equality code before repair each needed 2.13% more compiler instructions than the integration parent. Turning off inlining for this experiment put the change at −0.25%. The largest working-compiler instruction increases were app-vdom (+5.11%), app-proxy (+4.06%) and app-eventloop (+3.19%). All 16 sums of native guest function sizes were identical before and after the repair. For Richards, every byte of the native text section also matched. A further reduction would need to change which positive checks are inlined or how the compiler handles those checks.

Cold CLI CPU time was more variable. The geometric mean was +5.14% before repair and −1.25% after repair against the integration parent. Resampling the eight paired rounds within each of the sixteen units gives a 95% interval of −7.39% to +6.38% for the latter ratio. The independent single-engine run measured −1.47% geometric mean thread CPU time. In particular, its Richards medians were 178.5, 178.7 and 178.9 ms for parent, before repair and final, and its compiler instruction difference was +1.04%. The cold CLI's +42.14% Richards median did not repeat in that run. Compiler instructions are the repeatable evidence for the remaining cost.

The compiler probe is `equality_unit_compilation_costs --ignored --nocapture` in the library target. Point `FERROSCRIPT_EQUALITY_COMPILE_UNITS` at a JSON array of groups of already emitted files. Each group holds the same application from the binaries being compared. The test primes the compiler, rotates and reverses the order, and counts only single-threaded module compilation. Set `FERROSCRIPT_EQUALITY_NOINLINE=1` for the inlining-off comparison.

#### Six-workload landing gate

All 54 comparisons passed against the supplied `cand-40042430-ferroscript`. The fixed whole-program Richards driver retained its original +1.26% instruction difference. The measured linked application version of Richards improved by 4.27%. The gate and the application table use different drivers and compilation paths.

| Workload | Run instructions | Score | Compilation CPU | Wasm bytes |
| --- | --- | --- | --- | --- |
| raytrace | +0.00% | +2.36% | +2.14% | +0.01% |
| richards | +1.26% | -0.31% | -2.30% | +0.01% |
| navier-stokes | -0.00% | +0.10% | +3.06% | +0.01% |
| deltablue | +0.02% | +1.22% | -1.67% | +0.01% |
| splay | +0.00% | +6.81% | -1.25% | +0.02% |
| crypto | -0.00% | -0.76% | +1.68% | +0.01% |

#### Merged-head verification

| Check | Result |
| --- | --- |
| JavaScript regressions | 1860 passed, 0 failed across default and unoptimized builds. |
| Library | 738 passed, including the cross-realm retirement and fresh-Store differential test. |
| CLI | 29 passed. |
| Encoded interpreter corpus, 2 | 1,860 passed, 133,254 interpreter entries, 10,046 compilations. |
| Encoded interpreter corpus, inf | 1,860 passed, 26,890,187 interpreter entries, 0 compilations. |
| Agent worktree check | Passed. |
| Vendor replay | Changed JAWSM tree reproduced byte-for-byte from 40042430. The broader patch-only replay has two inherited discrepancies, detailed below. |
| Zoo gate | 54/54 comparisons passed against cand-40042430-ferroscript. |

The archive and patch checksums matched for all five provenance-tracked crates. Wasmtime, its internal Cranelift crate and reqwest replayed directly. The cranelift-frontend patch at 36305a630 predates two changes to its safepoint source and its accompanying notes on the integration parent. The wasmtime-environ patch omits `src/module_exports.rs` and `src/non_collecting.rs`. Both files are listed with hashes in its provenance manifest. Replaying the intervening frontend revisions and supplying the two manifest-verified blobs from c73f0435b reproduced the checked-in sources. Both discrepancies also occur at 40042430. This branch's vendor changes are confined to JAWSM.

## Integration with primary and extended dispatch

The merge with 6fc36775 keeps both dispatch tables and the equality branch's single shared continuation. The logical operation selects a handler and operand length. Its assigned wire number selects an entry in the primary or extended table. The generated epilogue for Equal, NotEqual, LooseEqual, LooseNotEqual, Not, TypeofLiteral and TestNamedFunction branches to the predicate continuation. Those seven operations currently have primary encodings. All other handlers keep their dispatch-branch epilogues or existing fall-through.

The continuation reads the first byte of the next instruction. It can consume primary Return, JumpFalse or JumpTrue. A taken backedge goes through the ordinary branch handler. An escape returns to the dispatcher with the program counter still on the escape. Only the extended dispatcher advances past it. The Null and double-Not lookaheads and the LoadForLess/Less/JumpFalse path use checked primary wire bytes. Compile-time assertions cover the adjacent branch numbers, the two loose comparison numbers and the fixed-width fall-through. Deferred literal placement uses the same primary ApplyStringLiteral byte as the emitter. The merge retains the dispatch branch's wire assignment and stored-record versions.

The regression `equality_dispatch_resumes_at_the_extended_prefix` checks the emitted register operand and both bytes that follow it, then runs the program in the interpreter. In one case the extended byte selects Prototype and has the same numeric value as primary Return. In the other it selects WithEnter and has the same numeric value as primary JumpFalse. The true and false inputs reach the correct handlers in both cases.

### Comparison instructions

Fresh measurements on 58a9eee15 and the merged binary used the same linked Browser harness, 8,192 iterations, and a matched control. Counts are instructions per evaluation over control. The promoted run used threshold 2 with host-driven installation and the interpreter run used threshold infinity. All **836** comparisons per tier had the same integer instruction count on both branches. The [complete table](benchmarks/equality-dispatch.csv) includes the 764 operand/branch comparisons and all 72 independent text comparisons.

| Comparison as a value | Promoted, equality → merged | Interpreted, equality → merged |
| --- | ---: | ---: |
| Same string reference | 33 → 33 | 69 → 69 |
| Same object reference | 35 → 35 | 69 → 69 |
| Two small integers | 15 → 15 | 41 → 41 |
| Equal text in separate allocations | 156 → 156 | 207 → 207 |
| Equal canonical literal | 20 → 20 | 82 → 82 |

### Dispatch fixtures in the interpreter

These rows use the dispatch branch's checked Browser child fixtures. Counts include the loop and call, with counters for opcode frequency disabled. All 25 medians stayed within the requested tolerance or improved. The empty loop saved 26 instructions per iteration and the declaration-call loop saved 25. Both execute the fused small-integer Less/JumpFalse loop test.

| Fixture | 6fc36775 | Merged |
| --- | ---: | ---: |
| empty | 163.3 | 137.3 |
| declare | 533.3 | 508.3 |
| top-empty | 666.6 | 666.6 |
| top-declare | 1,223.6 | 1,223.6 |
| brand-control | 658.4 | 654.4 |
| brand-key-only | 676.4 | 671.4 |
| brand-map-hit | 1,836.4 | 1,828.4 |
| brand-object-index | 1,301.4 | 1,293.4 |
| brand-public | 711.4 | 706.4 |
| brand-symbol | 1,428.4 | 1,419.4 |
| cb-target | 510.4 | 483.4 |
| op-absent | 398.3 | 372.3 |
| op-add | 934.4 | 910.4 |
| op-allocate | 435.3 | 409.3 |
| op-dense | 266.3 | 240.3 |
| op-dict | 311.3 | 285.3 |
| op-local | 210.3 | 183.3 |
| op-local-write | 242.3 | 216.3 |
| op-method | 463.3 | 439.3 |
| op-one | 281.3 | 255.3 |
| op-own | 259.3 | 233.3 |
| op-two | 289.3 | 263.3 |
| op-write | 305.3 | 279.3 |
| r1-call | 533.3 | 508.3 |
| r1-empty | 316.3 | 289.3 |

The dispatch study also measured complete checked application runs in the interpreter. All 16 used fewer instructions on the merged head, with a geometric mean change of -0.95%. The table gives millions of user instructions per driver execution, using the median from three fresh Stores.

| Dispatch application | 6fc36775 (M) | Merged (M) | Change |
| --- | ---: | ---: | ---: |
| app-async-1 | 272.194 | 269.120 | -1.129% |
| app-classes-1 | 540.187 | 526.176 | -2.594% |
| app-eventloop-1 | 708.162 | 698.141 | -1.415% |
| app-functional-1 | 1,213.808 | 1,210.073 | -0.308% |
| app-generators-1 | 1,296.098 | 1,289.628 | -0.499% |
| app-json-1 | 1,580.746 | 1,572.451 | -0.525% |
| app-mapset-1 | 1,526.353 | 1,519.432 | -0.453% |
| app-number-1 | 1,981.494 | 1,964.565 | -0.854% |
| app-objects-1 | 604.919 | 599.185 | -0.948% |
| app-proxy-1 | 1,043.127 | 1,034.746 | -0.803% |
| app-templating-1 | 3,185.932 | 3,179.074 | -0.215% |
| app-text-1 | 1,643.588 | 1,632.131 | -0.697% |
| app-typedarray-1 | 5,616.684 | 5,601.739 | -0.266% |
| app-vdom-1 | 1,578.774 | 1,548.456 | -1.920% |
| handlebars-1 | 2,930.788 | 2,867.091 | -2.173% |
| tooling-acorn-1 | 11,122.094 | 11,082.494 | -0.356% |

### Dispatch merge checks

The merged build passed 1,862 JavaScript cases (default and unoptimized), 742 library tests and 29 CLI tests. Both encoded interpreter corpus runs passed.

| Tier threshold | Cases | Interpreter entries | Compilations | Failures |
| --- | ---: | ---: | ---: | ---: |
| 2 | 1,862 | 133,264 | 10,048 | 0 |
| inf | 1,862 | 26,890,201 | 0 | 0 |

The worktree check passed. Reapplying the complete JAWSM delta to the tree at 6fc36775 reproduced every vendored JAWSM file byte-for-byte. The six-workload gate passed all 54 comparisons against `cand-6fc36775-ferroscript`.
