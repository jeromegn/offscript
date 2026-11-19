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
