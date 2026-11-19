# Constructing objects with non-default data descriptors

## The page operation

The wrapper has an element-specific prototype, a fixed handle and four configurable metadata fields. All five fields are own, non-enumerable and non-writable. The engine-only study loads the operations from the embedder's `wrapper-work/primitives.html` into a child document realm of a Browser Store. It supplies ordinary JS functions for the DOM constructors. The object prototypes have the requisite identities and the measured loop makes no DOM calls. Each row uses the fixture's callback, including its descriptor factory and receiver indexing where present. Each setup, including population of every prefix property, finishes before counting starts.

Measurements use this thread's hardware `instructions:u`, on CPU 2. Each sample contains 8,192 operations. The page tables give the median of five samples following warm-up, rounded to whole instructions. The reference uses the production sources at `f22b4f5ed2`. The native column uses lazy units with a promotion threshold of two and measures after warm-up. The interpreter column disables promotion with an infinite threshold. Both use the production Wasmtime module-wide inlining setting and the existing 1 MiB initial-heap benchmark configuration. The built-ins themselves use the same Wasm in both tiers. The embedder measured a browser with promotion enabled at a different revision, so its default-tier raw totals need not match the promoted engine-only measurement.

## Where one define spent its instructions

The stage counts bracket calls during one warmed, 8,192-operation batch of the baseline runtime. Allocation stages include collection work when it occurs during that call. Each pair of markers uses the private Browser console import and the page-thread PMU. Back-to-back markers calibrate the crossing on each batch. Counts are inclusive of calls made inside that particular stage. Adding a parent to its children would count work twice. The totals in the page table come from a separate run with all markers removed.

| Baseline stage, one fresh receiver and literal string key | Promoted | Interpreter |
| --- | ---: | ---: |
| fs_define_property | 3,058 | 3,114 |
| ToPropertyKey | 241 | 241 |
| Has enumerable | 154 | 154 |
| Has configurable | 154 | 154 |
| Has writable | 154 | 154 |
| Has set | 154 | 154 |
| Has get | 161 | 161 |
| Has value | 97 | 97 |
| Get value | 89 | 89 |
| Apply descriptor | 1,704 | 1,760 |
| Look up existing string-keyed own property | 398 | 398 |
| Store string-keyed descriptor | 628 | 684 |
| Three string-to-name lookups inside own lookup/store | 288 | 288 |
| Test extensibility | 79 | 79 |
| Check indexed prototype invalidation | 73 | 73 |
| Check String wrapper virtual property | 33 | 33 |
| Read the three builtin arguments | 42 | 42 |

For `{value:i}` each absent field walked the ordinary descriptor and its prototype. Only the present field triggered Get. The six Has calls and one Get together cost 963 instructions per operation in each tier. At the same position, a symbol cost 98 for key conversion, 73 for the own lookup and 928/277 for the symbol store, including initial symbol-table allocation. Strings use ToString, canonical name resolution, string-exotic checks and the string-key store. Symbols use identity. Loading or constructing the key in the surrounding JS contributes to the complete row.

Of the 3,058/3,114 instructions inside the define helper, key conversion, the ordered descriptor reads and descriptor application account for 2,908/2,964. The remaining roughly 150 cover the surrounding tests, flag handling and return. The vector argument reads take place in the caller of this helper.

A separately returned descriptor literal cost 179/930 instructions above the identity callback. The call-protocol probes below measure return, packing and dispatch separately.

## Create and bulk conversion

In baseline one-argument create, allocating the empty object took 60/59 instructions and checking the prototype took 27. The rest included resolving the global and its method, evaluating the prototype, entering the built-in, reading its arguments, setting the prototype and returning.

For five fresh descriptors the baseline materialized the source descriptor bag to iterate its dictionary (5,535/685). Resolving the keys cost 404, looking up their properties cost 558 and fetching their values cost 194. Five descriptor snapshots cost 5,818/5,817 and five applications cost 8,642/8,707. Two-argument create allocated an argument vector and called the bulk builtin internally. That call cost 17,782/17,844, including 5,917/5,848 for conversion and 8,752/8,950 for apply.

## Guarded operations

- Ordinary descriptors with compact layouts expose their data fields by slot. The packed result records which fields are present, the three boolean attributes and the slots of value, get and set. A descriptor accessor, exotic object, unrecognized shape, invalid getter/setter, or mixed data/accessor descriptor uses the ordered generic conversion. A null prototype needs no inherited reads. For an ordinary terminal prototype, the first conversion checks all six names, then records the map identity and the existing structure-change epoch. Every hit validates both. Changing the watched prototype or its own prototype invalidates the proof. Epoch exhaustion disables reuse.
- The append accepts an extensible ordinary receiver and a missing own key. A matching transition out of the receiver's current shape proves absence and supplies both slot and attributes. Existing properties go through the ordinary compatibility rules, including SameValue and presence-sensitive flag changes. Symbols use their identity and existing symbol storage. Arrays, typed arrays, proxies, the global object and intrinsic prototypes keep their specialized behavior.
- Native and interpreter call sites resolve the public callee before evaluating the arguments. A known Object constructor slot validates the live descriptor, including its key and accessor bits. The intrinsic guard checks the resolved function's code. For simple `{value:…}` and `{value:…, configurable:true}` literals the site can pass the value and attributes directly, including a relocatable canonical key when known. On guard failure it reconstructs the fresh descriptor with the original prototype, contents and key order, then calls the already-resolved function with its original receiver. The interpreter retains its original call or tail-call instruction for this case. The prefix handlers share an out-of-line function so their temporary references do not increase the interpreter stack frame during unrelated recursive calls.
- One-argument create allocates with the validated prototype. For an empty ordinary target and a compact enumerable string-keyed bag of plain data descriptors, bulk definition builds a candidate shape and private values array. It publishes them only after every conversion succeeds. Staging also covers a descriptor that aliases the target. Sources with effects use the generic two-pass conversion, in own-key order, with each source property rechecked before Get. Numeric own keys precede other strings, and symbols follow strings. A later failure during the apply phase retains earlier successful definitions, as the ordinary algorithm requires.
- The interpreter can reuse its existing global read row for a captured global lexical such as the prototype or tag. The row's name and epoch, the scope bounds, binding metadata and initialization state must all agree. It reads the current slot value. This adds no cache rows.

Each Store adds four i32 globals, 16 bytes of logical state, for the parent proof and two constructor slot hints. Wasmtime reserves a 16-byte VMGlobalDefinition per defined global, or 64 bytes total in the instance. These slots contain no GC references and are released with the runtime. The source/descriptor shape, its existing transition cache and the per-map value array have their existing lifetimes and limits. The bulk values array is bounded by the compact shape limit of 64 fields. On failure it becomes garbage, and on success the receiver owns it. A candidate prefix transition can outlive an unsuccessful bulk conversion in the existing Store-wide table, bounded by 32,768 transitions and 262,144 key/attribute words. No per-wrapper or per-realm cache was added.

## Page-thread instructions per operation

| Operation | Native before | Native after | Interpreter before | Interpreter after |
| --- | ---: | ---: | ---: | ---: |
| loop control | 815 | 815 | 1,606 | 1,540 |
| prototype control | 1,045 | 1,045 | 2,254 | 2,120 |
| object access control | 1,148 | 1,148 | 2,464 | 2,331 |
| Object.create | 1,680 | 1,225 | 3,277 | 2,618 |
| define `_handle` | 5,259 | 2,432 | 9,416 | 6,614 |
| define nodeType | 5,309 | 2,193 | 9,418 | 6,591 |
| define tagName | 5,302 | 2,420 | 9,535 | 6,694 |
| define localName | 5,552 | 2,466 | 9,580 | 6,699 |
| define namespaceURI | 5,931 | 3,458 | 9,921 | 9,518 |
| define 1 string fixed | 5,428 | 2,844 | 9,630 | 6,770 |
| define 1 string configurable | 5,766 | 2,953 | 9,839 | 6,928 |
| define 1 string assignment flags | 5,875 | 3,141 | 10,407 | 7,577 |
| define 1 symbol fixed | 4,524 | 3,038 | 9,024 | 7,295 |
| define 1 symbol configurable | 4,953 | 3,226 | 9,163 | 7,403 |
| define 1 symbol assignment flags | 4,710 | 3,297 | 10,007 | 7,782 |
| define 5 string fixed | 5,585 | 2,480 | 9,290 | 6,688 |
| define 5 string configurable | 5,951 | 2,535 | 9,812 | 6,919 |
| define 5 string assignment flags | 6,245 | 2,783 | 10,064 | 7,560 |
| define 5 symbol fixed | 4,864 | 3,125 | 8,740 | 6,947 |
| define 5 symbol configurable | 4,755 | 3,233 | 8,903 | 7,189 |
| define 5 symbol assignment flags | 5,338 | 3,237 | 9,222 | 7,747 |
| Object.create + five defines | 20,526 | 3,326 | 27,272 | 6,846 |
| Object.defineProperties | 21,589 | 5,837 | 26,999 | 10,894 |
| Object.create with descriptors | 21,233 | 5,603 | 26,361 | 10,492 |
| Object.create with pooled descriptors | 22,012 | 3,524 | 23,728 | 5,056 |
| literal `__proto__` | 2,541 | 2,541 | 4,106 | 3,772 |
| Map.get hit | 1,469 | 1,469 | 3,235 | 3,104 |
| Map.get miss | 1,536 | 1,536 | 3,302 | 3,170 |
| Map.set | 2,304 | 2,304 | 4,164 | 3,967 |
| WeakMap.set direct | 2,779 | 2,779 | 4,399 | 4,132 |
| WeakMap.set captured | 5,882 | 5,480 | 7,322 | 7,081 |
| WeakMap.set bound | 2,800 | 2,800 | 6,425 | 4,092 |
| metadata tuple | 1,385 | 1,385 | 3,640 | 3,446 |
| Object.create + five defines + Map + WeakMap | 35,237 | 14,340 | 45,571 | 23,957 |

The factory and receiver control evaluates the captured key and invokes the descriptor factory on a fresh indexed receiver, then returns the receiver. Direct fixed puts the descriptor literal at the define site. Direct pooled reads an existing descriptor.

## Controls using the same page driver

| Operation | Native before | Native after | Interpreter before | Interpreter after |
| --- | ---: | ---: | ---: | ---: |
| descriptor literal | 994 | 994 | 2,536 | 2,472 |
| pooled descriptor | 1,085 | 1,078 | 2,344 | 2,204 |
| factory only | 1,980 | 1,980 | 6,151 | 5,798 |
| factory and receiver | 1,460 | 1,460 | 5,536 | 5,352 |
| read define method | 1,069 | 1,069 | 2,392 | 2,334 |
| read create method | 1,069 | 1,069 | 2,392 | 2,334 |
| direct fixed | 5,807 | 1,506 | 7,989 | 2,997 |
| direct pooled | 5,596 | 2,142 | 8,578 | 3,709 |

## Tight loops with local operands

| Operation | Native before | Native after | Interpreter before | Interpreter after |
| --- | ---: | ---: | ---: | ---: |
| loop | 31 | 31 | 546 | 546 |
| receiver | 106 | 106 | 787 | 788 |
| create | 664 | 213 | 1,473 | 955 |
| define | 4,706 | 926 | 6,427 | 1,466 |
| five | 19,184 | 1,898 | 24,860 | 4,742 |
| literal | 1,273 | 1,289 | 2,417 | 2,331 |

The kernel receives its prototype and receiver array as parameters and keeps the last result in a local. The receiver row reads an element of the same array. The five-field kernel uses local or constant input values. Each row includes its own loop.

## Instruction budgets

These are candidate instructions above the fixture’s identity loop.

| Operation | Native | Native target | Interpreter | Interpreter target |
| --- | ---: | ---: | ---: | ---: |
| Object.create | 410 | <250 | 1,078 | <500 |
| define `_handle` | 1,617 | <300 | 5,074 | <700 |
| direct fixed | 690 | <300 | 1,457 | <700 |
| Object.create + five defines | 2,511 | <2,000 | 5,306 | <4,500 |

The input-only factory/receiver callback itself costs 644/3,813 above the fixture loop in native/interpreter. The prototype-only callback costs 230/581. Even reading and returning the indexed receiver alone costs 333/791 above the identity callback. Both that control and the factory/receiver control exceed the single-define budgets in both tiers. In the interpreter the prototype-only control also exceeds the create budget. Subtracting the prototype control gives 180/497 for the additional cost of calling create.

With local operands, the corresponding deltas over that kernel’s own loop are 182/409 for create, 896/920 for define, 1,867/4,196 for five. With these operands, create and five defines meet the requested budgets in both tiers. The single define misses in both. On the full page callback, all three exceed budget. The five independent public defines cost 785/3,074 more than the fixture’s prototype-and-fields literal after the change. The latter uses default attributes.

The eager quick-native control compiled every JS body before running the page.

| Operation | Eager native before | Eager native after |
| --- | ---: | ---: |
| loop control | 719 | 719 |
| Object.create | 1,529 | 1,086 |
| define `_handle` | 5,311 | 2,762 |
| direct fixed | 5,854 | 1,366 |
| Object.create + five defines | 20,400 | 3,124 |
| Object.defineProperties | 21,703 | 5,971 |
| Object.create with descriptors | 21,337 | 5,721 |
| literal `__proto__` | 2,185 | 2,185 |

In both versions, all 42 promotion-enabled rows had zero interpreter entries in the final measured batch.

## Call entry and allocation

In a diagnostic runtime, private Wasm loops call the actual reference builtins with their function objects and dispatch metadata. During those loops the builtin immediately returns argument zero. Each row gives raw instructions per iteration. “Direct” calls the builtin with a prebuilt JSArgs. “Dispatch” uses the generic function call with those same arguments. “Packed” constructs the vector before dispatch. “Scalar” uses the scalar frontend. The runtime routines serve both tiers.

| Builtin and arity | Loop | Return first argument | Pack and return first | Direct | Dispatch | Packed | Scalar |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| defineProperty(3) | 4 | 19 | 69 | 128 | 195 | 300 | 122 |
| create(1) | 4 | 19 | 56 | 108 | 266 | 295 | 220 |
| create(2) | 4 | 19 | 62 | 111 | 268 | 304 | 221 |
| defineProperties(2) | 4 | 19 | 62 | 108 | 265 | 301 | 218 |

For the three-argument define, packing a fresh vector and returning argument zero costs 50 instructions above returning argument zero from a prebuilt vector. Generic dispatch with prebuilt arguments costs 67 more than direct entry. The per-stage profile also counted three actual vector reads in the single-define baseline. A scalarized body can avoid a vector. The interpreter additionally evaluates bytecode operands and dispatches the call instruction. The instrumented loops isolate ABI costs and have a different outer loop from the JS fixture.

A full GC between retained-heap readings removed temporary descriptors, argument arrays and previous values arrays. All 10,000 wrappers had pointer-identical shapes before and after. In both versions they retained **88 bytes per wrapper**, exactly the same as the five-field ordinary literal. This is the 48-byte object and its 40-byte allocation for values. Non-default attributes reside in the shared shape. The first such attribute already kept the object compact on the baseline. The dictionary materialization in the bulk profile was on the descriptor bag. The saving in this change is work per operation and short-lived allocation traffic.

## Reproduction

The ignored Rust tests live in `src/realms/name_workloads.rs`. For the reference, build the same measurement code against the six production sources from `f22b4f5ed2`. Use a separate runtime cache for each arm and for each instrumented runtime. Run them with the repository's cargo wrapper, an isolated cache per instrumented build, and a bounded foreground timeout. For `wrapper_define_cost`, point `FS_WRAPPER_FIXTURE` at the external primitives HTML. Set `FS_WRAPPER_ROW` to a single name or a pipe-separated selection for a shorter run. Use `FERROSCRIPT_RETIRE_PROBE_FULL_ENGINE=1` for the production inliner and `RUST_MIN_STACK=8388608`. Set the tier threshold to 2 for warmed promotion, leave it unset for an eager quick-native comparison, and set `FERROSCRIPT_TIER_THRESHOLD=inf` for interpreter. `wrapper_inner_cost` has no external inputs. `FS_DEFINE_TRACE=1` enables the call-boundary markers for the page study. `FS_DEFINE_PARTS=1` with `wrapper_dispatch_cost` runs the call-protocol probes for all four signatures. Neither switch adds instrumentation to a production build.

From the worktree, the promotion-enabled page measurement runs as follows. The Cargo wrapper places the executable inside the configured memory-limited test scope.

```sh
export FS_WRAPPER_FIXTURE=/data/tmp/bowser-claude/wrapper-work/primitives.html
export FERROSCRIPT_CACHE_DIR="$PWD/target/define-page-cache"
export FERROSCRIPT_AGENT_BUILD_MEMORY_MAX=20G FERROSCRIPT_AGENT_TEST_MEMORY_MAX=8G
export FERROSCRIPT_RETIRE_PROBE_FULL_ENGINE=1 RUST_MIN_STACK=8388608
FERROSCRIPT_TIER_THRESHOLD=2 timeout 1800 scripts/agent-cargo.sh test --lib -- \
  realms::tests::name_workloads::wrapper_define_cost --exact --ignored --nocapture
```

## Receiver-brand controls

The eight JS-only rows from the handoff’s receiver fixture use its local callback and original loop. A five-field ordinary wrapper stands in for the DOM element. Each sample runs the complete 8,192-iteration inner loop once. The private fields, WeakMap, own captured methods and symbol come from the fixture.

| Operation | Native before | Native after | Interpreter before | Interpreter after |
| --- | ---: | ---: | ---: | ---: |
| Public own handle | 337 | 337 | 2,177 | 2,177 |
| WeakMap get through Reflect.apply | 1,420 | 1,420 | 3,994 | 3,996 |
| WeakMap has through Reflect.apply | 1,419 | 1,419 | 3,990 | 3,991 |
| WeakMap get through captured own method | 822 | 822 | 3,146 | 3,147 |
| WeakMap has through captured own method | 830 | 830 | 3,142 | 3,143 |
| Private-field brand | 1,083 | 1,083 | 3,660 | 3,656 |
| Private-field read | 1,122 | 1,122 | 3,677 | 3,673 |
| Own symbol read | 702 | 702 | 2,613 | 2,612 |

## Builtin instruction sweep

The repository’s builtin sweep measures a warmed CLI and subtracts its matched base loop and zero-iteration startup. These are incremental user instructions per operation. The native CLI runs the sweep’s normal eager mode, and the interpreter CLI uses an infinite threshold. This harness and the page driver have different controls.

| Row | Native before | Native after | Interpreter before | Interpreter after |
| --- | ---: | ---: | ---: | ---: |
| `object.keys` | 807 | 807 | 1,108 | 1,116 |
| `object.values` | 960 | 960 | 1,260 | 1,269 |
| `object.entries` | 1,573 | 1,572 | 1,874 | 1,883 |
| `object.fromEntries` | 5,793 | 5,792 | 6,093 | 6,102 |
| `object.assign` | 2,283 | 2,283 | 2,716 | 2,726 |
| `object.assign-2-sources` | 3,267 | 3,267 | 3,974 | 3,987 |
| `object.create-proto` | 655 | 209 | 954 | 462 |
| `object.create-null` | 637 | 221 | 936 | 443 |
| `object.create-descriptors` | 5,069 | 1,444 | 6,414 | 2,859 |
| `object.defineProperty-value` | 4,118 | 4,088 | 5,081 | 5,210 |
| `object.defineProperty-getter` | 3,923 | 3,205 | 4,974 | 4,419 |
| `object.defineProperties` | 8,007 | 1,828 | 10,006 | 3,842 |
| `object.getOwnPropertyNames` | 867 | 867 | 1,167 | 1,176 |
| `object.getOwnPropertyDescriptor` | 1,723 | 1,723 | 2,113 | 2,122 |
| `object.getOwnPropertyDescriptors` | 8,705 | 8,705 | 9,007 | 9,015 |
| `object.getOwnPropertySymbols` | 661 | 660 | 961 | 969 |
| `object.getPrototypeOf` | 520 | 520 | 820 | 829 |
| `object.setPrototypeOf` | 1,379 | 1,379 | 1,955 | 1,967 |
| `object.freeze` | 1,316 | 1,315 | 2,356 | 2,367 |
| `object.isFrozen` | 530 | 530 | 830 | 839 |
| `object.seal` | 1,314 | 1,314 | 2,354 | 2,365 |
| `object.isSealed` | 528 | 528 | 828 | 837 |
| `object.preventExtensions` | 837 | 836 | 1,374 | 1,385 |
| `object.hasOwn` | 983 | 983 | 1,321 | 1,331 |
| `object.hasOwnProperty` | 405 | 404 | 738 | 741 |
| `object.propertyIsEnumerable` | 1,011 | 1,011 | 1,417 | 1,418 |
| `object.is` | 528 | 528 | 966 | 974 |
| `object.literal-3` | 282 | 282 | 926 | 928 |
| `object.literal-computed-key` | 821 | 821 | 1,037 | 1,038 |
| `object.literal-getter` | 2,333 | 2,333 | 4,204 | 4,217 |
| `object.getter-read` | 506 | 506 | 1,121 | 1,121 |
| `object.setter-write` | 1,187 | 1,187 | 1,666 | 1,666 |
| `object.spread` | 837 | 837 | 1,007 | 1,008 |
| `object.spread-plus` | 995 | 995 | 1,207 | 1,209 |
| `object.rest` | 1,942 | 1,941 | 2,753 | 2,758 |
| `object.destructure-3` | 383 | 383 | 874 | 878 |
| `object.delete` | 1,126 | 1,126 | 986 | 990 |
| `object.in-literal-key` | 266 | 266 | 428 | 428 |
| `object.in-variable-key` | 286 | 286 | 393 | 394 |
| `object.for-in-5` | 1,180 | 1,180 | 15,510 | 15,529 |
| `object.for-in-inherited` | 15,984 | 15,982 | 17,164 | 17,187 |
| `object.optional-chain-hit` | 119 | 119 | 179 | 178 |
| `object.optional-chain-miss` | 35 | 35 | 96 | 94 |
| `object.optional-call` | 194 | 194 | 268 | 266 |
| `object.computed-read` | 278 | 278 | 389 | 390 |
| `object.computed-write` | 383 | 383 | 469 | 471 |
| `object.integer-keys-enumerate` | 790 | 790 | 1,090 | 1,099 |
| `object.dictionary-50-read` | 484 | 484 | 584 | 585 |
| `object.toString` | 1,356 | 1,356 | 1,714 | 1,722 |
| `object.valueOf-coercion` | 1,065 | 1,065 | 1,735 | 1,735 |
| `object.toString-coercion` | 2,293 | 2,292 | 3,001 | 3,001 |
| `object.megamorphic-8` | 290 | 290 | 301 | 299 |

The sweep’s `object.defineProperty-value` cycles through eight computed keys of the same receiver. Steady-state calls redefine existing properties and run the compatibility checks. The interpreter changed from 5,081 to 5,210 instructions on this workload. The fresh-wrapper results above time appends.

## Landing gate

The gate compared the candidate CLI to the supplied `main-95b48a8d-ferroscript`, alternating arms on the same CPUs with eleven score repetitions. Fixed-work instructions exclude compilation and startup.

| Zoo workload | Instructions before | Instructions after | Score before | Score after | Wasm byte change |
| --- | ---: | ---: | ---: | ---: | ---: |
| raytrace | 887,623,358 | 888,264,373 | 6,512.00 | 6,540.00 | +2,806 |
| richards | 677,143,614 | 677,141,741 | 3,396.00 | 3,393.00 | +2,806 |
| navier-stokes | 1,640,716,107 | 1,640,716,254 | 7,339.00 | 7,289.00 | +2,806 |
| deltablue | 859,575,980 | 859,875,944 | 3,355.00 | 3,379.00 | +2,798 |
| splay | 664,628,749 | 664,734,234 | 5,843.00 | 5,843.00 | +2,806 |
| crypto | 848,598,188 | 848,551,158 | 3,712.00 | 3,647.00 | +2,806 |

All gate metrics passed.

## Correctness checks

The JS regression suite passed all 909 scripts. The library suite passed 711 tests (42 ignored), and the CLI suite passed 29.

At threshold two, the encoding-checked interpreter corpus passed all 1,818 cases, with 132,450 interpreter entries and 9,685 compilations. At infinite threshold, the encoding-checked interpreter corpus passed all 1,818 cases, with 26,808,171 interpreter entries and 0 compilations. The corpus includes recursion through proxy traps and coercion, which exercise the interpreter stack with unrelated code.

## Second round: receiver, descriptor producer and bulk installation

The comparison below starts at `f981f7ea7`, the first-round implementation merged with `origin/main` at `2dcafdb7`. The Browser Store runs the classic script in a document realm. The **page** columns time the original `sink = row.operation(i)` driver. The **local** columns run the same operation body directly in a loop with its operands as parameters and a local sink. Both drivers call the real descriptor factory where the page does, and prepare fresh receivers outside the counter. The local kernel returns its last result. Each entry gives before and after user-mode instructions per iteration, including the relevant loop. Subtract the control **in the same column and arm** to compare overheads. Returning a Number and returning an object also have different call paths.

### What the indexed receiver measures

The supplied HTML declares `objects` and `sink` with top-level `let`. `proto`, `tag`, `local` and `ns` are top-level `const`. The callback receives the index as a parameter. Its array is in the global *declarative environment*, separate from the global object's own properties. The harness reads the operation from the row, binds its receiver, calls it and writes the result to the live lexical sink. Reading an array in a local loop removes that boundary.

Before this round, a linked binding hint could hold a global object's data-property record. It could not hold the location of a global lexical binding. Each promoted read of `objects` repeated the runtime name-cache probe and lexical-slot checks across an import. A linked hint now stores either the actual property record or a tagged lexical slot in the same GC reference word. A hit checks the active epoch and the slot's live metadata and initialization. Writes also check the binding's flags. The reference of an assignment is still resolved before evaluating its right-hand side.

The dense array path checks the Wasm array type, the index representation and unsigned bounds, the element backing, and the actual cell's hole marker. A present reference cell loads directly. A hole may resolve on the prototype, a proxy may trap, and a computed key may run conversion code. Those cases retain their existing operations. An unboxed numeric index is range-checked without allocating a Number. A boxed index can use the small-integer representation. The dense hit neither interns a key nor looks up the string representation of the index. Small linked callers now contain the guarded load in their own Wasm module. Bytecode can read the index, or both operands, straight from their registers.

The interpreter already executed a scope-free identity callback from the caller's argument window. Consequently the difference between `i => i` and `i => objects[i]` included entering and leaving an interpreter frame. A source-ordered, scope-free arrow that reads a live cached binding, indexes a present dense cell, materializes a simple data descriptor, or directly returns an intrinsic prototype allocation can now use that same window. The call still checks function identity, realm, depth, register-window capacity and heat. The shortcut only reads an already-validated data location. A cold cache, TDZ, getter, replacement method, invalid prototype, missing element or key coercion returns to the ordinary bytecode before any user code or observable effect. A legitimate undefined result may also take that path. The callee still counts as an interpreter entry.

### Factory descriptors and redefinition

On the merged baseline, the promoted factory define cost 1,617 above the identity callback. The indexed receiver accounts for 333. Evaluating the captured key and calling the descriptor factory on that receiver added 311 in the matched input-only callback. Consuming the descriptor added the remaining 973. The corresponding interpreter differences were 791, 2,991 and 1,292. The controls preserve operand order. Their differences include the generated code for forwarding or discarding the result.

The baseline trace gives a finer breakdown of that last step. Reading the descriptor layout took 116 instructions in either tier and extracting its value took 17. The receiver operation took 466 promoted and 599 interpreted. **Inside** those numbers, string-to-name lookup took 138 in either tier and named append took 214 and 347. The promoted append spent 156 growing the empty values array. The rest of the 973/1,292 covers resolving the public method, the guarded call, operand handling and returning the receiver. Returning a fresh descriptor directly took 994/2,473 including the driver. Returning it through a second factory call took 1,405/3,554. These matched whole-callback differences and the nested trace measure different boundaries.

A materialized `{value}` or `{value, configurable:true}` now starts in its final shared shape, with a fresh values array. The intrinsic reads the actual current shape, value and configurable field. It checks the descriptor parent and the watched prototype proof, the receiver and its current transition. Repeated short flat keys or static strings can use their validated canonical address. The first append to an empty backing allocates its normal four slots already containing the first value. For an existing writable data property with matching attributes, the engine updates its live slot. A descriptor lacking `value` preserves the old value. Other attribute changes, accessors, exotic objects, frozen receivers and failed guards retain the full descriptor algorithm.

The factory result remains a real, independently mutable JavaScript object. Eliding it across a separately compiled call would require proving or guarding the producer's actual function and closure, inlining its value evaluation at the same position, and materializing the descriptor if the public consumer was replaced. A producer that exposes the descriptor to user code, calls a getter with access to it, or changes the return in a `finally` block needs the ordinary object. This implementation specializes construction and consumption on either side of the call.

### Bulk definitions and prototype allocation

A small map of simple descriptor literals evaluates the field values in source order. It creates the ordinary inner descriptors and outer map in their final shapes. A promoted literal site can reuse its own immutable outer shape after a successful construction, since its linked keys and order are fixed. The two-argument intrinsics still resolve the live public callee before their arguments. The installer checks an empty extensible ordinary receiver and an own enumerable data-property map with no symbol side storage. It walks the map's ordered values once on a warm match, validates each descriptor's actual shape, parent and current flags, and fills the result values array. The receiver gets its shape and values only after all conversions succeed. A differing descriptor resumes conversion from the verified prefix. An observable conversion or invalid descriptor returns to the general algorithm with the receiver untouched.

The reused bulk plan contains the source and output **shapes**. Replacing descriptors on a bag, mutating their values, and changing the object prototype are all observable on subsequent calls. The pooled fixture gives its descriptors null prototypes. A null chain supplies its own proof that no inherited descriptor fields exist. The single-field and bulk readers both recognize it.

An empty ordinary object with an explicit prototype has the same nine fields and allocation size as one created by `{}`. The allocation writes the supplied prototype directly. In the baseline local kernel, `{}`, `{__proto__:p}` and `Object.create(p)` took 112, 168 and 219 instructions promoted, or 697, 907 and 955 interpreted, including the loop. The public call pays for the constructor binding, reading the current `create` method, and checking the callee and prototype. A small promoted caller can allocate after those guards in its own module. The bytecode return shortcut also removes the page callback's frame where its reads and allocation cannot execute script.

### Memory and cache ownership

The document-realm retention test fills a rooted array of 10,000 fresh wrappers after warm-up, collects before and after filling, and compares the actual Wasm shape references. Each wrapper retains **88 bytes**, the same as the five-field literal and the merged baseline. Each of the 10,000 wrappers has the same shape. Attribute words live in the shared layout.

The Store adds four nullable shape hints, two nullable string references and one name offset. Together they account for 28 logical bytes or 112 bytes of Wasmtime global slots. The descriptor and bulk hints reference immutable shapes already owned by the bounded transition table. The single key hint retains either a two-word static-string object or a flat string of at most 64 code units with a backing array of at most 64 elements. It cannot retain a rope or a large substring backing. Replacement releases the previous key reference. Store destruction releases the hints. No per-realm state is added.

Each participating native unit may cache up to four descriptor map shapes, one nullable GC global per site, at most 64 bytes of Wasmtime global slots. Each site handles two to six literal fields. Units without these sites add zero such globals. Linked lexical locations use the existing per-selected-name binding record, with the same reference width. A unit can now select its own lexical names. Each selected name costs one nullable global, filled on demand, shared among all its sites and cleared by the existing unit-root collection mechanism. The slot holds a property record or a small integer index. Unit release removes its globals and helpers. The interpreter's leaf markers reuse the first byte of qualifying bytecode and hold no object references. Bulk staging takes one output array bounded by the compact 64-key limit. On success the receiver owns it, and on failure the collector can reclaim it.

### Receiver and call controls

The inner kernel takes its array as a parameter. The local row copies the parameter to a local binding, the captured row closes over the array and the two top-level rows read the classic script's lexical environment. Each column includes its loop. Against returning the parameter, loading its indexed element fell from 76 to 32 promoted instructions and from 242 to 209 interpreter instructions. The additional promoted cost of reading just the top-level binding instead of the parameter fell from 217 to 54. The interpreter's matched additional binding cost stayed near 78.

| Loop body | Promoted | Interpreter |
| --- | ---: | ---: |
| loop | 36 → 36 | 546 → 546 |
| receiver | 112 → 68 | 788 → 755 |
| local | 118 → 74 | 788 → 755 |
| captured | 116 → 72 | 831 → 795 |
| topConst | 330 → 120 | 864 → 833 |
| topLet | 330 → 120 | 864 → 833 |
| topOnly | 254 → 91 | 622 → 624 |
| capturedOnly | 40 → 40 | 589 → 586 |
| paramOnly | 36 → 36 | 546 → 546 |
| globalSink | 411 → 91 | 1,086 → 1,002 |
| callback | 203 → 210 | 998 → 999 |
| emptyObject | 112 → 112 | 697 → 698 |
| literalProto | 168 → 168 | 907 → 906 |
| create | 219 → 169 | 955 → 970 |
| define | 788 → 663 | 1,466 → 1,331 |
| five | 2,261 → 2,104 | 5,111 → 5,035 |
| literal | 900 → 900 | 2,040 → 2,039 |

The next controls use the same 8,192-element prebuilt dense reference array. The global sink is a top-level `let`. With the same object result, changing the sink from local to global cost 377 → 62 promoted and 480 → 396 interpreted. With a global sink, calling the identity through `row.operation(i)` instead of storing `i` directly added 142 → 142 promoted and 441 → 440 interpreted. Within that method driver, changing the result from the index to the top-level array added 231 → 70 and 562 → 24. Adding the element read to that last operation added 103 → 35 and 210 → 54. These differences include result handling and the code generated for the individual callback. They explain why charging the entire page difference to an array load overstates its cost.

| Matched driver | Promoted | Interpreter |
| --- | ---: | ---: |
| local identity loop | 281 → 116 | 658 → 660 |
| global sink identity | 674 → 510 | 1,138 → 1,056 |
| local sink object | 248 → 83 | 622 → 624 |
| global sink object | 626 → 145 | 1,102 → 1,020 |
| direct identity call | 802 → 637 | 1,554 → 1,473 |
| method identity call | 816 → 652 | 1,579 → 1,496 |
| method binding only | 1,046 → 722 | 2,141 → 1,520 |
| method indexed let | 1,150 → 757 | 2,351 → 1,574 |
| method indexed const | 1,152 → 757 | 2,351 → 1,574 |
| method indexed capture | 944 → 712 | 2,302 → 2,118 |
| method indexed parameter | 930 → 699 | 2,359 → 2,163 |
| parameter indexed local sink | 322 → 115 | 864 → 833 |
| parameter indexed global sink | 712 → 497 | 1,344 → 1,229 |
| top let indexed global sink | 924 → 551 | 1,420 → 1,307 |
| method prototype only | 1,046 → 722 | 2,141 → 1,520 |
| method create proto | 1,297 → 949 | 2,640 → 1,755 |

### Complete page and local results

Each cell is merged baseline → final, rounded to whole instructions. The lower-case `define 1` and `define 5` labels come from the embedder's first- and fifth-position single-property cases. `Object.create + five defines` times a complete wrapper. The five supplemental controls at the end compare factory calls, fresh and pooled descriptor maps, and applying an already-built map. To reproduce the local column use the same page fixture and set `FS_WRAPPER_LOCAL=1` for `wrapper_define_cost`.

| Operation | Promoted page | Promoted local | Interpreter page | Interpreter local |
| --- | ---: | ---: | ---: | ---: |
| loop control | 815 → 654 | 64 → 64 | 1,539 → 1,456 | 584 → 584 |
| prototype control | 1,045 → 723 | 28 → 28 | 2,120 → 1,499 | 548 → 548 |
| object access control | 1,148 → 758 | 106 → 61 | 2,331 → 1,554 | 790 → 758 |
| Object.create | 1,225 → 879 | 212 → 164 | 2,618 → 1,668 | 958 → 972 |
| define _handle | 2,432 → 1,546 | 1,619 → 1,119 | 6,614 → 5,138 | 4,029 → 2,586 |
| define nodeType | 2,193 → 1,316 | 1,167 → 644 | 6,591 → 5,656 | 4,004 → 3,152 |
| define tagName | 2,420 → 1,378 | 1,394 → 706 | 6,695 → 4,875 | 4,115 → 2,693 |
| define localName | 2,466 → 1,378 | 1,440 → 707 | 6,699 → 5,197 | 4,168 → 2,238 |
| define namespaceURI | 3,458 → 2,365 | 2,429 → 1,689 | 9,519 → 7,545 | 4,630 → 3,038 |
| define 1 string fixed | 2,844 → 1,828 | 1,808 → 1,140 | 6,771 → 5,228 | 4,223 → 2,812 |
| define 1 string configurable | 2,953 → 1,901 | 1,915 → 1,207 | 6,929 → 4,914 | 4,124 → 2,436 |
| define 1 string assignment flags | 3,141 → 2,599 | 2,093 → 1,901 | 7,577 → 7,571 | 5,309 → 5,143 |
| define 1 symbol fixed | 3,039 → 2,440 | 1,952 → 1,668 | 7,295 → 5,579 | 4,646 → 4,033 |
| define 1 symbol configurable | 3,226 → 2,847 | 2,372 → 2,074 | 7,404 → 6,140 | 4,467 → 2,980 |
| define 1 symbol assignment flags | 3,297 → 2,790 | 2,220 → 2,003 | 7,783 → 7,860 | 5,072 → 4,974 |
| define 5 string fixed | 2,479 → 1,576 | 1,453 → 904 | 6,687 → 5,239 | 3,602 → 2,943 |
| define 5 string configurable | 2,535 → 1,594 | 1,509 → 924 | 6,919 → 5,309 | 4,302 → 2,455 |
| define 5 string assignment flags | 2,783 → 2,258 | 1,757 → 1,588 | 7,561 → 7,275 | 5,282 → 4,991 |
| define 5 symbol fixed | 3,125 → 2,545 | 2,089 → 1,860 | 6,759 → 6,631 | 4,455 → 3,269 |
| define 5 symbol configurable | 3,233 → 2,636 | 2,191 → 1,945 | 6,994 → 6,106 | 4,463 → 3,564 |
| define 5 symbol assignment flags | 3,237 → 2,741 | 2,162 → 2,020 | 7,614 → 7,656 | 5,354 → 5,329 |
| Object.create + five defines | 3,326 → 2,413 | 1,752 → 1,584 | 6,846 → 6,698 | 4,661 → 4,518 |
| Object.defineProperties | 5,837 → 2,490 | 4,844 → 1,801 | 10,894 → 6,202 | 9,278 → 4,664 |
| Object.create with descriptors | 5,604 → 2,404 | 4,614 → 1,721 | 10,492 → 5,825 | 8,876 → 4,288 |
| Object.create with pooled descriptors | 3,524 → 1,769 | 2,124 → 1,009 | 5,122 → 3,778 | 3,336 → 2,138 |
| literal __proto__ | 2,541 → 1,732 | 910 → 910 | 3,772 → 3,700 | 2,004 → 2,002 |
| Map.get hit | 1,469 → 1,145 | 484 → 484 | 3,104 → 2,991 | 1,556 → 1,519 |
| Map.get miss | 1,536 → 1,212 | 560 → 560 | 3,170 → 3,065 | 1,631 → 1,594 |
| Map.set | 2,304 → 1,752 | 1,076 → 1,035 | 3,966 → 3,755 | 2,375 → 2,304 |
| WeakMap.set direct | 2,776 → 2,060 | 1,295 → 1,258 | 6,214 → 3,917 | 2,406 → 2,335 |
| WeakMap.set captured | 5,477 → 4,436 | 3,818 → 3,777 | 6,759 → 6,662 | 4,806 → 3,291 |
| WeakMap.set bound | 2,797 → 2,082 | 1,317 → 1,272 | 4,089 → 3,878 | 2,366 → 2,296 |
| metadata tuple | 1,385 → 910 | 353 → 353 | 3,785 → 3,374 | 1,782 → 1,784 |
| Object.create + five defines + Map + WeakMap | 14,337 → 12,468 | 15,539 → 14,776 | 23,638 → 23,747 | 22,362 → 17,549 |
| descriptor literal | 994 → 771 | 230 → 173 | 2,472 → 1,550 | 1,008 → 710 |
| pooled descriptor | 1,078 → 755 | 58 → 58 | 2,204 → 2,126 | 632 → 632 |
| factory only | 1,980 → 1,198 | 727 → 643 | 5,879 → 4,938 | 2,684 → 1,810 |
| factory and receiver | 1,459 → 1,006 | 612 → 538 | 5,322 → 4,512 | 3,198 → 1,484 |
| read define method | 1,069 → 917 | 267 → 278 | 2,333 → 2,254 | 837 → 838 |
| read create method | 1,069 → 917 | 267 → 278 | 2,333 → 2,254 | 837 → 838 |
| direct fixed | 1,505 → 1,002 | 494 → 335 | 2,997 → 2,719 | 1,469 → 1,334 |
| direct pooled | 2,142 → 1,190 | 882 → 432 | 3,709 → 3,617 | 2,069 → 2,120 |
| bare factory | 1,405 → 955 | 424 → 297 | 3,554 → 2,512 | 2,013 → 1,041 |
| bare descriptor bag | 3,627 → 2,089 | 2,854 → 1,474 | 8,166 → 5,136 | 6,586 → 3,688 |
| bare pooled bag | 1,045 → 723 | 28 → 28 | 2,120 → 1,499 | 548 → 548 |
| apply pooled bag | 3,528 → 1,719 | 2,364 → 1,199 | 5,167 → 3,730 | 3,401 → 2,109 |
| create pooled bag | 3,294 → 1,632 | 2,132 → 1,101 | 4,741 → 3,330 | 2,999 → 1,734 |

For the factory's `_handle` row, the final 891 promoted instructions over the page control divide into 104 for the indexed receiver, 248 more for evaluating the inputs and returning the factory descriptor, and 539 more to consume it and return the receiver (rounded independently). The corresponding interpreted differences are 97, 2,959 and 626. The nested layout, name lookup and general append markers fall below 0.01 calls per operation after warm-up. The remaining factory premium over the inline literal is 543 promoted or 2,419 interpreted. It includes creating and returning the descriptor across a real JavaScript call.

With local operands, `Object.create(p)` and the prototype literal take 169 and 168 promoted instructions in the inner kernel. With bytecode they take 970 and 906. On the page the public create is 225/212 over control, within the 250/500 targets. The page inline single define is 348/1,262 over control versus the 300/700 targets. The local form is 271/750. The page includes the callback, indexed receiver, binding reads and global sink. Even with local operands the interpreted operation executes bytecodes for receiver evaluation and the guarded intrinsic, including appending to fresh storage. Create plus five is 1,759/5,242 over page control against 2,000/4,500. The local form is 1,521/3,935. The page wrapper still calls its enclosing factory with captured inputs.

On the page, applying a **prebuilt** bag including receiver creation costs 1,719/3,730 versus 2,413/6,698 for five calls. With a **fresh** bag, `defineProperties` is 77 instructions above five separate defines in promoted code and 496 below in the interpreter. With local operands the same fresh-bag row costs 217/146 more than five calls. The JavaScript constructs six fresh objects and performs the public method lookup before bulk installation. The two-argument create avoids one public call and beats the five calls on the full page in both tiers. Wrapper retention remains 88 bytes with one shared shape for 10,000 objects in both tiers.

The interpreted page row that also writes to both Map and WeakMap rose from 23,638 to 23,747 instructions (+0.46%), while its local-operand version fell from 22,362 to 17,549. The two page rows defining a symbol with assignment flags also rose slightly. The string-field wrapper, targeted computed-key redefinition and bulk rows improved in both tiers.

### Object builtin sweep after round two

The repository sweep uses matched CLI loops with startup subtracted. All 104 results had the same output digest as the baseline. In the eight-key `object.defineProperty-value` loop, the first-round append guard sent existing keys through the full descriptor algorithm. Compatible writable own data redefinitions now update the verified slot. The interpreter fell from 5,209 to 2,788 instructions, below its 5,081 before the first round. Eager native fell from 4,088 to 1,834.

| Object sweep row | Eager native | Interpreter |
| --- | ---: | ---: |
| object.keys | 807 → 807 | 1,116 → 1,080 |
| object.values | 960 → 961 | 1,269 → 1,234 |
| object.entries | 1,573 → 1,563 | 1,882 → 1,837 |
| object.fromEntries | 5,792 → 5,792 | 6,102 → 6,066 |
| object.assign | 2,283 → 2,285 | 2,726 → 2,694 |
| object.assign-2-sources | 3,267 → 3,271 | 3,987 → 3,960 |
| object.create-proto | 209 → 150 | 462 → 477 |
| object.create-null | 221 → 205 | 443 → 456 |
| object.create-descriptors | 1,444 → 1,309 | 2,859 → 2,594 |
| object.defineProperty-value | 4,088 → 1,834 | 5,209 → 2,788 |
| object.defineProperty-getter | 3,205 → 3,247 | 4,419 → 4,445 |
| object.defineProperties | 1,828 → 801 | 3,843 → 1,758 |
| object.getOwnPropertyNames | 867 → 867 | 1,176 → 1,140 |
| object.getOwnPropertyDescriptor | 1,723 → 1,723 | 2,122 → 2,086 |
| object.getOwnPropertyDescriptors | 8,705 → 8,705 | 9,015 → 8,979 |
| object.getOwnPropertySymbols | 660 → 660 | 969 → 934 |
| object.getPrototypeOf | 520 → 520 | 829 → 793 |
| object.setPrototypeOf | 1,378 → 1,378 | 1,966 → 1,934 |
| object.freeze | 1,315 → 1,315 | 2,367 → 2,332 |
| object.isFrozen | 530 → 530 | 839 → 803 |
| object.seal | 1,313 → 1,313 | 2,365 → 2,330 |
| object.isSealed | 528 → 528 | 837 → 801 |
| object.preventExtensions | 836 → 836 | 1,385 → 1,350 |
| object.hasOwn | 983 → 984 | 1,331 → 1,297 |
| object.hasOwnProperty | 405 → 406 | 741 → 706 |
| object.propertyIsEnumerable | 1,011 → 1,011 | 1,418 → 1,382 |
| object.is | 528 → 528 | 974 → 938 |
| object.literal-3 | 282 → 282 | 928 → 929 |
| object.literal-computed-key | 821 → 817 | 1,038 → 1,042 |
| object.literal-getter | 2,333 → 2,333 | 4,218 → 4,215 |
| object.getter-read | 506 → 506 | 1,121 → 1,121 |
| object.setter-write | 1,187 → 1,187 | 1,667 → 1,670 |
| object.spread | 837 → 838 | 1,008 → 1,010 |
| object.spread-plus | 995 → 996 | 1,209 → 1,213 |
| object.rest | 1,941 → 1,995 | 2,758 → 2,825 |
| object.destructure-3 | 383 → 383 | 878 → 888 |
| object.delete | 1,126 → 1,126 | 990 → 995 |
| object.in-literal-key | 266 → 266 | 428 → 428 |
| object.in-variable-key | 286 → 285 | 394 → 397 |
| object.for-in-5 | 1,180 → 1,180 | 15,529 → 15,559 |
| object.for-in-inherited | 15,982 → 15,990 | 17,187 → 17,223 |
| object.optional-chain-hit | 119 → 119 | 178 → 178 |
| object.optional-chain-miss | 35 → 35 | 94 → 95 |
| object.optional-call | 194 → 194 | 266 → 267 |
| object.computed-read | 278 → 286 | 390 → 420 |
| object.computed-write | 383 → 384 | 471 → 475 |
| object.integer-keys-enumerate | 790 → 790 | 1,099 → 1,063 |
| object.dictionary-50-read | 484 → 490 | 585 → 615 |
| object.toString | 1,356 → 1,355 | 1,722 → 1,686 |
| object.valueOf-coercion | 1,065 → 1,065 | 1,735 → 1,735 |
| object.toString-coercion | 2,292 → 2,292 | 3,001 → 3,001 |
| object.megamorphic-8 | 290 → 292 | 299 → 300 |

### Round-two gate and correctness checks

The six-workload Zoo gate compared the final CLI with the requested main binary at `2dcafdb7` on CPUs 2 and 3, alternating the two executables over 11 score runs. All 54 comparisons passed. The largest fixed-work instruction increase was 1.09% on DeltaBlue. The largest score decrease was 3.28% on Splay. The minimal Wasm module grew by 5,927 bytes (+0.56%). String append used 3.99 times the instructions for four times the work.

| Zoo workload | Reference instructions | Final instructions | Reference score | Final score | Wasm byte change |
| --- | ---: | ---: | ---: | ---: | ---: |
| RayTrace | 888,167,564 | 888,792,420 | 6,447.00 | 6,332.00 | +5,927 |
| Richards | 677,160,397 | 679,499,546 | 3,364.00 | 3,354.00 | +5,927 |
| NavierStokes | 1,640,723,572 | 1,646,622,726 | 7,368.00 | 7,325.00 | +5,927 |
| DeltaBlue | 859,827,932 | 869,180,200 | 3,326.00 | 3,306.00 | +5,925 |
| Splay | 664,738,403 | 664,745,465 | 5,892.00 | 5,699.00 | +5,927 |
| Crypto | 848,515,797 | 851,281,570 | 3,596.00 | 3,575.00 | +5,935 |

All 910 JavaScript regressions and 29 CLI tests passed. The first library run flagged two assertions that counted only object-property binding records. After updating the expected counts for the newly selected lexical slots, the complete library suite passed 714 tests with 42 ignored. The encoding-checked corpus passed all 1,820 cases at each threshold. Threshold two recorded 132,492 interpreter entries and 9,724 compilations. Infinite threshold recorded 26,808,991 entries and zero compilations. The agent-worktree check passed.

## Round three. Null-prototype descriptors and captured intrinsics

The child-realm reference is the integrated interpreter and descriptor runtime at `9be0ce70`. The embedder captures the Object functions before page script runs. Its descriptors have a null prototype so that a page getter on `Object.prototype` cannot contribute any of the six descriptor fields. Both choices previously took the wrapper off the cheapest path.

### From the literal to the receiver

Both the native translator and the bytecode emitter use the same syntax check. A data-property initializer named `__proto__` with a literal `null` sets the descriptor's prototype. The name can be quoted. A computed key, shorthand, method, spread, duplicate property or accessor takes the general expression path. The parser rejects duplicate prototype directives. The elided null-prototype form accepts exactly one `value` with any subset of literal-boolean `writable`, `enumerable` and `configurable` in any order. The value can be an identifier (including shorthand `value`), string, number, boolean or null literal. Expressions such as calls and anonymous functions keep their usual evaluation and name inference. Ordinary-prototype elision retains its two shapes, `{value:v}` and `{value:v, configurable:true}`. Accessor elision would need to carry both evaluated functions and their presence, preserve naming and evaluation order, check callability, and install an accessor slot. Accessor descriptors continue through the existing conversion.

The literal's recipe stores the attribute values, prototype and original order of the fields. Order also records which flags were present, including explicitly false flags. The common fixed and configurable forms have implicit field order. An inline call first resolves its callee and receiver and evaluates the arguments in source order. A matching intrinsic and receiver transition can append the value immediately. A null-prototype recipe skips the epoch and identity checks on the realm's Object prototype. An ordinary literal still validates that prototype. A compatible existing writable data slot can be updated directly when its attributes already agree. Otherwise the slow call reconstructs the descriptor with its original prototype, present fields and order, and passes it to the already resolved function. Proxies, frozen objects, incompatible existing attributes, and changed callees retain their normal behavior.

A factory-created or reused descriptor carries its prototype on the object. The matched append checks the live prototype, layout, key and slot values on every use. For a null prototype the field lookup ends at the descriptor. Changing a pooled value is therefore visible immediately. In bulk conversion, the first ordinary descriptor needs the ordinary prototype proof. An all-null-prototype batch needs none. The intrinsic's ordinary entry also uses the matched append, so a caller arriving with an already materialized descriptor reaches the same receiver transition.

The three-argument literal optimization accepts a bare callee or a member, including a renamed or computed member. The intrinsic's code identity controls the append. For materialized arguments in promoted code, a monomorphic call site can reuse the interpreter's observed callee to select the guarded helpers for `create(p)`, `create(p, bag)`, `defineProperty(o, k, d)` or `defineProperties(o, bag)`. A different callee at that site still receives the original arguments and receiver. In the interpreter, a small callback returning a captured create or a holder member applied to a captured prototype can return directly from the caller's register window. It checks the bindings and the live callable. A compact holder's shape and cached own-data slot prove that reading its current value cannot run a getter. On a cache miss it resumes ordinary execution before any JS side effect. Other direct calls can reach the builtin through its normal dispatch.

The change adds no cache fields to a Store, realm, wrapper, descriptor or call site. The call-site feedback already contains the monomorphic function code. Compilation temporarily holds at most one observation per existing call site and a list of matching offsets for the function being translated. The list is cleared between functions and freed with the translator. A general recipe occupies one 32-bit bytecode operand where needed. Its field count is bounded at four. A failed literal guard allocates the fresh descriptor only when the call needs it.

An embedder can keep `const put = Object.defineProperty, make = Object.create` or save either function under its own member name, then use `put(o, k, {__proto__:null, value:v, configurable:true})`. The separate call/apply/bind lowering can supply the resolved target, receiver and scalar arguments to the same builtin. Eliding an inline descriptor at a forwarding call additionally requires preserving its recipe until the resolved target is checked. This round adds no forwarding transformation.

### Child-realm wrapper measurements

The first two columns run the actual non-DOM census callbacks in one Store, in the row order below. The last two start each row in its own identically configured child-realm Store. Both include the page loop, callback and sink. Each number is the median retired user instructions per iteration across five 8,192-operation batches after a discarded warm-up. Setup and PMU reads are outside the interval. The paired numbers give integration baseline → final. Point `FS_WRAPPER_FIXTURE` at the census wrapper HTML from the handoff. Use `FS_WRAPPER_ROW` to run one isolated row and `FS_WRAPPER_GC=1` to see per-batch instruction and collection counts. The public create and single pooled-descriptor controls are additional matched probes. All promoted census rows recorded zero interpreter entries in the final measured batch.

| Operation | Promoted, ordered | Interpreter, ordered | Promoted, isolated | Interpreter, isolated |
| --- | ---: | ---: | ---: | ---: |
| loop | 645 → 645 | 1,163 → 1,162 | 645 → 645 | 1,163 → 1,162 |
| receiver control | 704 → 704 | 1,903 → 1,904 | 704 → 704 | 1,903 → 1,904 |
| create public | 918 → 918 | 1,474 → 1,481 | 918 → 918 | 1,410 → 1,417 |
| create captured | 1,173 → 895 | 2,543 → 1,450 | 1,147 → 872 | 2,542 → 1,386 |
| create private member | 933 → 933 | 2,272 → 1,479 | 932 → 932 | 2,271 → 1,415 |
| create bound | 1,531 → 1,530 | 2,966 → 2,901 | 1,529 → 1,529 | 2,965 → 2,966 |
| define captured inline | 2,962 → 916 | 6,674 → 2,897 | 2,976 → 916 | 4,784 → 2,995 |
| define captured factory | 3,045 → 2,097 | 7,395 → 6,936 | 3,119 → 2,119 | 7,430 → 6,830 |
| define private member inline | 2,841 → 943 | 6,467 → 2,416 | 2,948 → 943 | 4,697 → 3,083 |
| define private member ordinary | 952 → 957 | 2,418 → 2,427 | 952 → 957 | 3,090 → 3,094 |
| define public ordinary | 938 → 943 | 2,420 → 2,429 | 937 → 942 | 3,092 → 3,096 |
| member prefix 5 | 7,944 → 2,311 | 14,314 → 6,346 | 8,197 → 2,373 | 14,707 → 6,476 |
| ordinary member prefix 5 | 2,351 → 2,376 | 6,353 → 6,409 | 2,414 → 2,438 | 6,483 → 6,539 |
| captured prefix 5 | 8,442 → 2,055 | 14,990 → 6,179 | 8,693 → 2,117 | 15,383 → 6,310 |
| materialized pool | 1,662 → 1,174 | 3,494 → 3,513 | 1,659 → 1,171 | 3,560 → 3,577 |
| pooled | 2,538 → 1,717 | 4,212 → 3,659 | 2,535 → 1,713 | 4,276 → 3,724 |
| create apply | 1,736 → 1,736 | 3,498 → 3,499 | 1,797 → 1,797 | 3,627 → 3,628 |
| define apply inline | 5,415 → 4,462 | 8,392 → 7,659 | 5,349 → 4,466 | 8,265 → 7,605 |
| define bound inline | 3,101 → 2,535 | 4,983 → 3,827 | 3,022 → 2,520 | 4,968 → 3,866 |

Against the ordered indexed receiver control of 704, a promoted inline null define cost 212 extra through a capture and 239 through the private holder. The ordinary public define cost 238 extra. Captured and holder create differed from direct create by −23 and +14 instructions. Five private null defines plus create saved 65 instructions over five ordinary defines in promoted code and 63 in the interpreter.

The one ordered interpreter median above its comparison budget was captured inline, 468 above public ordinary. The per-batch collection counters explain the difference. Four of its five samples collected, including its median of 2,897. Three of the five public ordinary samples finished without a collection, including its median of 2,429. The collection-free captured, holder-null and ordinary-public callbacks cost 2,328, 2,416 and 2,429. On fresh matched Stores, captured and holder null were 101 and 13 cheaper than ordinary public. The factory row still includes a real JavaScript call, descriptor allocation and return. Updating a pooled descriptor and constructing a full five-field wrapper cost 1,717 promoted or 3,659 interpreted in the ordered run.

Across 10,000 retained five-field wrappers the incremental post-GC live heap was **88 bytes per wrapper** before and after, equal to the five-field prototype literal. The probe inspected all 10,000 shape references and found one shared layout in each population, in each tier.

### Earlier controls on the integrated interpreter

The following two tables repeat the local kernels and the matched page driver used in round two. The indexed receiver measured 69 promoted or 480 interpreted in the local kernel on both builds. The ordinary inline define kernel increased from 745 to 1,007 promoted instructions in this run. The corresponding ordinary public define in the census rose from 938 to 943. In a diagnostic repeat of that kernel, the five samples cost 662, 1,007, 342, 342 and 1,524. The second and fifth samples collected. Its repeat median was 662. The table retains the original uninstrumented medians.

| Operation | Promoted | Interpreter |
| --- | ---: | ---: |
| loop | 37 → 37 | 347 → 347 |
| receiver | 69 → 69 | 480 → 480 |
| local | 74 → 74 | 480 → 480 |
| captured | 73 → 73 | 528 → 528 |
| topConst | 116 → 116 | 562 → 562 |
| topLet | 116 → 116 | 562 → 562 |
| topOnly | 82 → 82 | 416 → 416 |
| capturedOnly | 41 → 41 | 396 → 396 |
| paramOnly | 36 → 36 | 347 → 347 |
| globalSink | 85 → 85 | 814 → 814 |
| callback | 205 → 205 | 691 → 690 |
| emptyObject | 112 → 112 | 490 → 490 |
| literalProto | 168 → 168 | 709 → 709 |
| create | 165 → 165 | 771 → 783 |
| define | 745 → 1,007 | 1,027 → 1,033 |
| five | 2,067 → 2,092 | 4,573 → 4,627 |
| literal | 900 → 900 | 1,813 → 1,813 |

| Operation | Promoted | Interpreter |
| --- | ---: | ---: |
| local identity loop | 112 → 112 | 414 → 414 |
| global sink identity | 499 → 499 | 821 → 821 |
| local sink object | 79 → 79 | 416 → 416 |
| global sink object | 128 → 128 | 823 → 823 |
| direct identity call | 622 → 622 | 1,167 → 1,166 |
| method identity call | 645 → 645 | 1,214 → 1,213 |
| method binding only | 707 → 707 | 1,261 → 1,261 |
| method indexed let | 743 → 743 | 1,315 → 1,315 |
| method indexed const | 743 → 743 | 1,315 → 1,315 |
| method indexed capture | 705 → 705 | 1,923 → 1,924 |
| method indexed parameter | 689 → 689 | 1,872 → 1,874 |
| parameter indexed local sink | 106 → 106 | 549 → 549 |
| parameter indexed global sink | 488 → 488 | 956 → 956 |
| top let indexed global sink | 535 → 535 | 1,038 → 1,038 |
| method prototype only | 707 → 707 | 1,261 → 1,261 |
| method create proto | 925 → 925 | 1,496 → 1,503 |

The 47 page and local rows below repeat the round-two operations with an independently written script providing the same receiver counts, field positions, descriptor flags, map operations and factory/pooled controls. The prior external primitives fixture is outside this round's file scope. Set `FS_WRAPPER_FIXTURE=bench/objects/wrapper-primitives.html` to repeat this matrix and set `FS_WRAPPER_LOCAL=1` for its local column. These comparisons use identical source on both builds. They provide a separate series from the historical absolute counts. The census table above uses the embedder's actual wrapper fixture.

| Operation | Promoted page | Promoted local | Interpreter page | Interpreter local |
| --- | ---: | ---: | ---: | ---: |
| loop control | 645 → 645 | 64 → 64 | 1,163 → 1,162 | 347 → 347 |
| prototype control | 706 → 706 | 28 → 28 | 1,240 → 1,240 | 349 → 349 |
| object access control | 743 → 743 | 61 → 61 | 1,295 → 1,295 | 483 → 483 |
| Object.create | 853 → 853 | 158 → 158 | 1,410 → 1,417 | 773 → 785 |
| define `_handle` | 2,008 → 2,027 | 1,485 → 1,506 | 5,537 → 5,563 | 2,271 → 2,294 |
| define nodeType | 2,071 → 2,088 | 1,422 → 1,439 | 4,321 → 4,350 | 2,888 → 2,914 |
| define tagName | 1,343 → 1,360 | 689 → 706 | 3,727 → 3,755 | 2,329 → 2,354 |
| define localName | 1,962 → 1,978 | 1,312 → 1,329 | 3,112 → 3,140 | 2,193 → 2,218 |
| define namespaceURI | 2,331 → 2,348 | 1,663 → 1,680 | 3,878 → 3,906 | 2,299 → 2,325 |
| define 1 string fixed | 1,305 → 1,320 | 1,488 → 1,503 | 3,683 → 3,709 | 2,371 → 2,394 |
| define 1 string configurable | 3,660 → 3,677 | 3,012 → 3,029 | 5,431 → 5,459 | 1,609 → 1,634 |
| define 1 string assignment flags | 4,821 → 4,814 | 4,166 → 4,159 | 7,914 → 7,923 | 4,764 → 4,770 |
| define 1 symbol fixed | 1,695 → 1,695 | 1,041 → 1,041 | 4,671 → 4,685 | 5,545 → 5,556 |
| define 1 symbol configurable | 2,961 → 2,961 | 2,308 → 2,308 | 4,822 → 4,836 | 5,589 → 5,600 |
| define 1 symbol assignment flags | 3,510 → 3,503 | 2,852 → 2,845 | 6,490 → 6,497 | 7,406 → 7,410 |
| define 5 string fixed | 2,377 → 2,392 | 1,722 → 1,737 | 3,889 → 3,914 | 2,332 → 2,354 |
| define 5 string configurable | 2,402 → 2,419 | 1,748 → 1,765 | 3,273 → 3,301 | 2,322 → 2,347 |
| define 5 string assignment flags | 3,073 → 3,067 | 2,420 → 2,414 | 5,980 → 5,989 | 4,304 → 4,310 |
| define 5 symbol fixed | 3,307 → 3,307 | 2,639 → 2,639 | 4,416 → 4,430 | 2,978 → 2,990 |
| define 5 symbol configurable | 3,385 → 3,385 | 2,713 → 2,713 | 4,464 → 4,479 | 3,286 → 3,297 |
| define 5 symbol assignment flags | 3,272 → 3,264 | 2,605 → 2,596 | 6,266 → 6,273 | 5,057 → 5,061 |
| Object.create + five defines | 2,376 → 2,401 | 1,548 → 1,573 | 6,439 → 6,495 | 4,043 → 4,097 |
| Object.defineProperties | 2,429 → 2,448 | 1,767 → 1,785 | 5,954 → 5,986 | 4,430 → 4,462 |
| Object.create with descriptors | 2,353 → 2,371 | 1,695 → 1,713 | 5,573 → 5,593 | 4,040 → 4,059 |
| Object.create with pooled descriptors | 1,675 → 1,693 | 1,024 → 1,043 | 3,344 → 3,365 | 1,724 → 1,744 |
| literal `__proto__` | 1,691 → 1,691 | 981 → 981 | 3,446 → 3,447 | 1,803 → 1,803 |
| Map.get hit | 1,128 → 1,128 | 485 → 485 | 2,760 → 2,761 | 1,294 → 1,294 |
| Map.get miss | 1,185 → 1,185 | 455 → 455 | 2,925 → 2,926 | 1,385 → 1,385 |
| Map.set | 1,691 → 1,691 | 1,003 → 1,003 | 3,427 → 3,428 | 1,878 → 1,878 |
| WeakMap.set direct | 2,027 → 2,027 | 1,258 → 1,258 | 3,702 → 3,704 | 2,079 → 2,078 |
| WeakMap.set captured | 2,664 → 2,666 | 3,548 → 3,548 | 6,423 → 6,424 | 2,970 → 2,970 |
| WeakMap.set bound | 2,045 → 2,045 | 1,272 → 1,272 | 3,589 → 3,591 | 1,970 → 1,969 |
| metadata tuple | 1,052 → 1,052 | 619 → 616 | 4,391 → 4,393 | 3,233 → 3,234 |
| Object.create + five defines + Map + WeakMap | 7,540 → 7,565 | 8,842 → 8,867 | 18,205 → 18,263 | 15,252 → 15,308 |
| descriptor literal | 762 → 770 | 173 → 181 | 1,291 → 1,299 | 473 → 481 |
| pooled descriptor | 740 → 740 | 58 → 58 | 1,854 → 1,855 | 418 → 418 |
| factory only | 1,171 → 1,179 | 430 → 438 | 4,617 → 4,626 | 1,423 → 1,429 |
| factory and receiver | 990 → 998 | 332 → 340 | 3,329 → 3,338 | 1,109 → 1,115 |
| read define method | 902 → 902 | 272 → 272 | 2,016 → 2,017 | 649 → 649 |
| read create method | 902 → 902 | 272 → 272 | 2,016 → 2,017 | 649 → 649 |
| direct fixed | 975 → 980 | 329 → 334 | 2,478 → 2,487 | 1,030 → 1,036 |
| direct pooled | 1,146 → 1,153 | 418 → 425 | 3,372 → 3,379 | 1,850 → 1,854 |
| bare factory | 938 → 946 | 297 → 305 | 2,216 → 2,225 | 753 → 761 |
| bare descriptor bag | 2,059 → 2,059 | 1,449 → 1,449 | 4,875 → 4,876 | 3,458 → 3,458 |
| bare pooled bag | 706 → 706 | 28 → 28 | 1,240 → 1,240 | 349 → 349 |
| apply pooled bag | 1,628 → 1,646 | 897 → 915 | 3,757 → 3,789 | 1,856 → 1,887 |
| create pooled bag | 1,552 → 1,570 | 1,054 → 1,067 | 3,023 → 3,043 | 1,468 → 1,487 |

### Object builtin sweep and landing checks

The Object sweep used the same two CLI executables as the gate, in eager native and interpreter modes. All 104 result digests matched. The largest increase was the single ordinary descriptor with `enumerable:true` passed to two-argument create, 1,309 → 1,367 eager-native instructions (+4.4%) and 2,594 → 2,653 interpreted (+2.3%). This row uses the materialized bulk path. The figures subtract startup and include the loop.

<details>
<summary>Instructions per operation for the 52 Object rows</summary>

| Object sweep row | Eager native | Interpreter |
| --- | ---: | ---: |
| object.keys | 807 → 807 | 1,104 → 1,104 |
| object.values | 960 → 960 | 1,257 → 1,257 |
| object.entries | 1,573 → 1,573 | 1,871 → 1,871 |
| object.fromEntries | 5,792 → 5,793 | 6,090 → 6,090 |
| object.assign | 2,283 → 2,283 | 2,716 → 2,716 |
| object.assign-2-sources | 3,267 → 3,267 | 3,980 → 3,980 |
| object.create-proto | 150 → 150 | 477 → 490 |
| object.create-null | 205 → 205 | 456 → 467 |
| object.create-descriptors | 1,309 → 1,367 | 2,594 → 2,653 |
| object.defineProperty-value | 1,834 → 1,826 | 2,787 → 2,791 |
| object.defineProperty-getter | 3,247 → 3,287 | 4,504 → 4,557 |
| object.defineProperties | 801 → 811 | 1,759 → 1,769 |
| object.getOwnPropertyNames | 867 → 867 | 1,164 → 1,164 |
| object.getOwnPropertyDescriptor | 1,723 → 1,723 | 2,110 → 2,110 |
| object.getOwnPropertyDescriptors | 8,705 → 8,705 | 9,003 → 9,003 |
| object.getOwnPropertySymbols | 660 → 660 | 958 → 958 |
| object.getPrototypeOf | 520 → 520 | 817 → 817 |
| object.setPrototypeOf | 1,379 → 1,378 | 1,958 → 1,958 |
| object.freeze | 1,315 → 1,316 | 2,356 → 2,356 |
| object.isFrozen | 530 → 530 | 827 → 827 |
| object.seal | 1,313 → 1,314 | 2,354 → 2,354 |
| object.isSealed | 528 → 528 | 825 → 825 |
| object.preventExtensions | 836 → 837 | 1,374 → 1,373 |
| object.hasOwn | 984 → 984 | 1,321 → 1,321 |
| object.hasOwnProperty | 405 → 405 | 638 → 638 |
| object.propertyIsEnumerable | 1,011 → 1,011 | 1,313 → 1,313 |
| object.is | 528 → 528 | 962 → 962 |
| object.literal-3 | 282 → 282 | 929 → 929 |
| object.literal-computed-key | 817 → 817 | 1,042 → 1,043 |
| object.literal-getter | 2,333 → 2,333 | 4,278 → 4,277 |
| object.getter-read | 506 → 506 | 1,158 → 1,158 |
| object.setter-write | 1,187 → 1,188 | 1,944 → 1,944 |
| object.spread | 837 → 837 | 1,009 → 1,009 |
| object.spread-plus | 995 → 995 | 1,212 → 1,212 |
| object.rest | 1,940 → 1,940 | 2,769 → 2,767 |
| object.destructure-3 | 383 → 383 | 843 → 843 |
| object.delete | 1,126 → 1,126 | 619 → 617 |
| object.in-literal-key | 266 → 266 | 428 → 428 |
| object.in-variable-key | 285 → 285 | 396 → 397 |
| object.for-in-5 | 1,180 → 1,180 | 15,547 → 15,547 |
| object.for-in-inherited | 15,990 → 15,990 | 17,209 → 17,209 |
| object.optional-chain-hit | 119 → 119 | 163 → 163 |
| object.optional-chain-miss | 35 → 35 | 94 → 93 |
| object.optional-call | 194 → 194 | 314 → 313 |
| object.computed-read | 285 → 285 | 401 → 400 |
| object.computed-write | 384 → 384 | 475 → 475 |
| object.integer-keys-enumerate | 790 → 790 | 1,087 → 1,087 |
| object.dictionary-50-read | 489 → 489 | 596 → 595 |
| object.toString | 1,355 → 1,355 | 1,714 → 1,714 |
| object.valueOf-coercion | 1,065 → 1,065 | 1,721 → 1,721 |
| object.toString-coercion | 2,292 → 2,292 | 3,000 → 3,000 |
| object.megamorphic-8 | 292 → 292 | 331 → 332 |

</details>

The six Zoo workloads passed all 54 gate comparisons against the requested `cand-9be0ce70-ferroscript`. The largest absolute change in fixed-work instructions was 0.0042% on RayTrace. The minimal Wasm and each Zoo module grew by 406 bytes. The largest score decrease was 3.24% on RayTrace across 11 alternating samples per executable.

| Zoo workload | Reference instructions | Final instructions | Reference score | Final score | Wasm byte change |
| --- | ---: | ---: | ---: | ---: | ---: |
| RayTrace | 888,817,353 | 888,780,056 | 6,640.00 | 6,425.00 | +406 |
| Richards | 681,430,262 | 681,430,726 | 3,280.00 | 3,255.00 | +406 |
| NavierStokes | 1,643,197,052 | 1,643,217,602 | 7,067.00 | 7,109.00 | +406 |
| DeltaBlue | 869,344,102 | 869,341,232 | 3,187.00 | 3,276.00 | +406 |
| Splay | 664,751,562 | 664,739,185 | 5,892.00 | 5,729.00 | +406 |
| Crypto | 849,999,073 | 850,025,052 | 3,680.00 | 3,610.00 | +406 |

All 912 JavaScript regressions, 715 library tests and 29 CLI tests passed. The library left 42 diagnostics or extended tests ignored. The encoding-checked interpreter corpus passed all 1,824 cases at each threshold. Threshold two recorded 132,574 interpreter entries and 9,764 compilations. Infinite threshold recorded 26,810,531 entries and zero compilations. The agent-worktree check passed.
