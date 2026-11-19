# JSX element creation and class updates

Against `007d62a1`, the React-style factory went from 14,236 to 9,855 instructions above control after promotion, and from 49,502 to 21,553 in the interpreter. The Redux-style factory followed the same pattern. Eight own-property calls account for about 5,000 promoted instructions per element on these inputs. Both class updates meet the 4,000 / 8,000 targets. All 16 application workloads stayed within the 0.3% instruction budget in each tier.

The ignored library test `jsx_loop_costs` links a script unit in a Browser child realm. The driver cycles through 100 input objects and retains the last 128 results. The React-style factory uses lexical loop variables. The Redux-style factory reuses its loop variable and retains a local reference to the defaults. Each input has four keys, one reserved key and one missing default. Both factories return a six-field element. The class update has two workloads. In the steady workload each fiber has already received the same props in the warm-up. The changing workload alternates props on subsequent visits to each fiber and calls its update callback.

Run each setting separately from the repository root.

```sh
FERROSCRIPT_BRAND_RELEASE=1 FERROSCRIPT_TIER_THRESHOLD=2 \
  scripts/agent-cargo.sh test --lib -- jsx_loop_costs --ignored --nocapture
FERROSCRIPT_BRAND_RELEASE=1 FERROSCRIPT_TIER_THRESHOLD=inf \
  scripts/agent-cargo.sh test --lib -- jsx_loop_costs --ignored --nocapture
```

The unit runs through the embedder's script compiler and linker. With threshold 2 the host finishes the background queue between batches. Each sample counts retired user instructions on the calling thread for 8,192 iterations. The reported value is the median of three warmed samples. Host row selection, explicit GC and background compilation are outside the interval. The code, callback and output ring are identical across the historical builds.

## Identical reductions across revisions

Each pair gives promoted and interpreter-only instructions per iteration, including the driver. The two `no-own` rows omit the input's own-property predicate and replace the reserved object's own-property predicate with a comparison against the only reserved key in these inputs. They produce the same elements for this workload. The candidate runtime in these tables is `2e1d7ccf`. The engine runs the two public methods normally in the full factory.

| Operation | 6eb14d47 | 8f43c6a2 | 007d62a1 | Candidate |
| --- | --- | --- | --- | --- |
| control | 413 / 2,152 | 413 / 1,671 | 345 / 1,538 | 345 / 1,516 |
| factory-10 | 18,986 / 62,718 | 17,379 / 59,644 | 14,581 / 51,040 | 10,200 / 23,069 |
| redux-10 | 18,950 / 62,391 | 17,310 / 59,896 | 14,527 / 51,142 | 10,147 / 22,437 |
| factory-no-own | 11,072 / 52,042 | 11,134 / 51,037 | 9,557 / 43,774 | 5,170 / 16,015 |
| redux-no-own | 11,016 / 51,867 | 11,081 / 51,288 | 9,506 / 43,876 | 5,103 / 15,332 |
| update-5 | 2,968 / 13,485 | 2,838 / 12,224 | 2,559 / 11,114 | 1,908 / 6,236 |
| changed-5 | 5,155 / 18,684 | 5,024 / 17,187 | 4,628 / 15,873 | 3,186 / 9,204 |

From `6eb14d47` to `8f43c6a2` the full React reduction saved 1,607 promoted and 3,074 tier-zero instructions. From there through the call and method-site integrations at `007d62a1` it saved another 2,798 and 8,604. The Redux reductions for those two intervals were 1,640 / 2,495 and 2,783 / 8,754. The steady class update saved 130 / 1,261 then 279 / 1,110. The changing update saved 131 / 1,497 then 396 / 1,314. These are measurements of the repository reductions. The external browser page has different callbacks, guards and controls.

## Which operations cost instructions

Each row subtracts consecutive versions of the same function. The first subtracts the callback control. The increments sum to the independently measured full body above that control. They include register allocation, dispatch, scope lifetime, calls and GC work caused by changing the body. A negative increment can arise when the compiler generates cheaper code for the longer body.

### React factory

| Increment | Before promoted | Before tier 0 | After promoted | After tier 0 |
| --- | --- | --- | --- | --- |
| Call and inputs | 146 | 4,605 | 146 | 2,179 |
| Allocate props | 74 | 215 | 74 | 174 |
| Key coercion and ref | 1,257 | 2,074 | 942 | 1,684 |
| Enumerate four input keys | 963 | 13,818 | 282 | 1,946 |
| Input own query | 3,403 | 5,108 | 3,405 | 4,932 |
| Reserved own query | 2,040 | 3,494 | 2,026 | 3,387 |
| Read three values | 937 | 1,721 | 218 | 968 |
| Add three properties | 2,206 | 2,870 | 1,116 | 1,688 |
| Enumerate defaults | 1,112 | 11,166 | 430 | 1,295 |
| Check, read and write default | 1,736 | 2,292 | 868 | 1,417 |
| Allocate element | 362 | 2,139 | 348 | 1,883 |
| Total above the control | 14,236 | 49,502 | 9,855 | 21,553 |

### Redux factory

| Increment | Before promoted | Before tier 0 | After promoted | After tier 0 |
| --- | --- | --- | --- | --- |
| Call and inputs | 146 | 5,052 | 146 | 2,183 |
| Allocate props | 74 | 215 | 74 | 174 |
| Key coercion and ref | 1,257 | 2,075 | 942 | 1,684 |
| Enumerate four input keys | 963 | 13,515 | 282 | 1,562 |
| Input own query | 3,403 | 5,112 | 3,405 | 4,876 |
| Reserved own query | 2,040 | 3,498 | 2,026 | 3,331 |
| Read three values | 937 | 1,727 | 218 | 950 |
| Add three properties | 2,206 | 2,872 | 1,116 | 1,646 |
| Enumerate defaults | 1,112 | 11,168 | 430 | 1,278 |
| Check, read and write default | 1,682 | 2,232 | 816 | 1,355 |
| Allocate element | 362 | 2,138 | 347 | 1,882 |
| Total above the control | 14,182 | 49,604 | 9,802 | 20,921 |

### Steady class update

| Increment | Before promoted | Before tier 0 | After promoted | After tier 0 |
| --- | --- | --- | --- | --- |
| Call, select input, advance previous props and read flags | 370 | 2,532 | 370 | 2,540 |
| Read receiver, previous props, state and context | 242 | 3,478 | 242 | 401 |
| Store old props and state | 104 | 382 | 104 | 342 |
| Read and test lifecycle methods | 1,137 | 2,501 | 484 | 774 |
| Conditionally call the update callback | 193 | 338 | 196 | 312 |
| Store new instance props and context | 168 | 345 | 167 | 351 |
| Total above the control | 2,214 | 9,576 | 1,563 | 4,720 |

### Class update with changed props

| Increment | Before promoted | Before tier 0 | After promoted | After tier 0 |
| --- | --- | --- | --- | --- |
| Call, select input, advance previous props and read flags | 436 | 2,651 | 436 | 2,659 |
| Read receiver, previous props, state and context | 242 | 3,478 | 242 | 401 |
| Store old props and state | 104 | 382 | 104 | 342 |
| Read and test lifecycle methods | 2,018 | 4,082 | 733 | 1,182 |
| Conditionally call the update callback | 1,289 | 3,397 | 1,141 | 2,753 |
| Store new instance props and context | 194 | 345 | 185 | 351 |
| Total above the control | 4,283 | 14,335 | 2,841 | 7,688 |

## Enumeration, property access and coercion

* **Preparation.** On a compact ordinary receiver, a complete immutable shape supplies the keys. The snapshot contains strings in ordinary key order, with index keys sorted numerically before other strings. Symbols are excluded. A watched identity and mutation epoch establish that a terminal ordinary prototype has no enumerable names. Changing its chain or property descriptors invalidates that proof. A cache miss checks the actual prototype. The record holds two integers and can serve one prototype at a time.
* **Advancing.** Native loops load the next string from the shared array and check the deletion epoch directly. Tier 0 used to allocate a shadow set on entry, hash every visited name and query its descriptor, including the hidden names of Object.prototype. For a complete default-data shape its iterator now retains the receiver, its shape and its ordered snapshot. It reads a key directly while the shape matches. A shape change resumes the descriptor walk at the saved position and seeds the shadow set with the keys already yielded. The original snapshot excludes later own additions. An inherited enumerable chain uses the cursor so deleting an own property cannot discard an unrelated inherited key. Proxy traps, non-enumerable shadows, dictionary receivers, accessors and other exotic behavior keep the general walk. Each captured loop binding still receives its own environment.
* **Names and slots.** A compact key is a canonical positive UTF-16 name offset. The old reader decoded it into a JS string and asked the forward name index to resolve it again on each computed access. Optimized strings already cache their FNV hash. On a warm name this usually paid for a hash-field read, a recent-string lookup and a slot probe. Rehashing all text was a cold cost. A string from the compact snapshot can now carry its name offset and its original slot in the existing optional boxed-length field. Wasm i31 and Number have distinct tags, including with immediate Numbers enabled. Length remains the immutable string length. A slot hint is available for offsets up to 33,554,431 and for slots 0–63. Larger offsets, local dictionary names and strings without this representation use normal lookup.
* **Computed access.** The emitters select a shared read or write helper for an identifier used as the current for-in binding. This syntactic choice gives no authority to bypass property semantics. The helper checks the actual string tag, receiver type, ordinary payload, compact shape, live slot range, descriptor attributes and canonical name before touching a value. A reassigned or shadowed variable, an accessor or a proxy takes the ordinary operation. A slot from one shape can serve another when the actual name matches. Values move as GC references with the normal write barrier. Copying a numeric field between these slots allocates no Number.
* **Fresh props.** The empty object grows a four-slot value array on its first add. The three input fields and one default fit. A repeated positive name can use the immutable layout's existing default-data child transition. Appending requires a complete extensible receiver, an ordinary terminal or absent prototype and proof that assignment cannot invoke a setter or reject the store. The shared append operation updates the size, shape and prototype watchers. An actual inherited setter, read-only property or longer chain takes the normal assignment. The engine reuses its existing bounded layout table.
* **Coercion.** Literal empty-string addition evaluates its other operand once. A string primitive supplies the result directly. A number goes through number-to-string conversion. An object receives the default primitive-conversion hint, and a Symbol still throws. The integer indices, keys and driver counters here fit the signed 29-bit-magnitude immediate Number representation, from −2²⁹ through 2²⁹−1. The box helper still tags a numeric result that crosses from an f64 to a JS value. It allocates a GC box for a value outside the immediate range, a fraction or negative zero. The string for a numeric key remains observable.

* **Local bindings and calls in tier 0.** The four named reads in the update also initialized four body-level lexical bindings. A single let or const used to put the parameters, variables and lexicals of this leaf in a heap Scope. A simple-parameter, ordinary leaf with at most 64 root bindings can instead reserve registers and initialize the lexical range to the existing TDZ sentinel. Reads, writes and const assignment use the checked block-slot instructions. Dynamic lookup, mapped arguments, escaping closures, native scope borrowers, suspension and complex binding forms keep their original environment.
* Methods with multiple named reads of ordinary this can keep their receiver in one invocation register, using the existing fused register/property read. An immutable receiver slot can also supply the call's this through getter and argument evaluation. A mutable register is eligible only when the frame has no observable alias and every argument is a literal or a register read. A receiver that could be reassigned during argument evaluation is saved before the arguments. The call still performs normal property lookup, brand checks and dispatch.

* **Lifecycle checks.** Both compilers recognize a comparison of a named member’s `typeof` with the literal `"function"`. A cached absence requires an ordinary receiver with the matching shape, the watched first prototype and the unchanged chain epoch. All other cases read the actual property, including a getter or Proxy trap. Callable host objects keep their host-defined typeof behavior. The interpreter also compares the other literal typeof kinds directly. An unbound identifier and a lexical binding in its temporal dead zone keep their separate behaviors.

### Setup and completion

The separate `jsx_iterator_phases` probe calls the actual Browser runtime exports in a Wasm loop. Each number subtracts the matched loop or preceding prefix. The holder has five enumerable data properties and an ordinary Object.prototype. The allocation column is the cumulative change in allocated GC bytes per enumeration across a separate 32-call sample without an intervening collection. The probe iterates entirely in Wasm.

| Runtime operation | Instructions before | Instructions after | Bytes through phase, before → after |
| --- | ---: | ---: | ---: |
| Native prepare, shared names already warm | 567 | 82 | 0 → 0 |
| Tier 0 cursor setup | 216 | 152 | 144 → 40 |
| First key | 2,125 | 94 | 200 → 40 |
| Each of the next four keys | 426.25 | 94.25 | 200 → 40 |
| Final unsuccessful step | 10,132 | 113 | 696 → 40 |

The old cursor populated its shadow set before checking enumerability. At completion it walked the non-enumerable names of Object.prototype, inserted them into the set and checked each descriptor. The new cursor can finish once the unchanged parent passes the terminal-prototype proof. Native code already had an own-name snapshot. Its former preparation cost came from choosing the strategy separately and checking the prototype before looking up the snapshot. The per-key JavaScript totals below also include loop binding, assignment and bytecode dispatch.

| Build | Tier | Empty loop over control | Five-key total per key | Additional key | Keyed read over named | Keyed write over named | String coercion | Number coercion |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| start | 2 | 807 | 237.4 | 76.0 | 278.6 | 288.8 | 532 | 472 |
| start | inf | 11329 | 3777.0 | 1511.2 | 344.8 | 348.8 | 633 | 573 |
| final | 2 | 170 | 61.0 | 27.0 | 46.0 | 39.4 | 33 | 288 |
| final | inf | 1226 | 717.6 | 472.4 | 94.0 | 98.8 | 53 | 308 |

The standalone field probes use the same five iterations and source object on both sides. The named variant reads or writes the same slot each time. The computed variant visits five slots. String and number coercion each subtract a matching load of the same input field.

## Memory and lifetime

The default copying-heap cursor occupies 40 bytes. Previously its eagerly allocated seen-set record and its first 16 reference slots brought construction to 144 bytes. A general cursor still needs memory proportional to the distinct visited names, including non-enumerable shadows. The stable native path allocates zero on a warm enumeration. Its shared compact snapshot uses an array header and four bytes per reference, rounded up to the heap alignment, plus the name strings on first use.

The shape directory already limits retained snapshots to an initial budget of 8,192 names and array records. The last insertion can charge the extra array slot after using up the remaining name budget, giving an upper bound of 8,193 records and names in total. The per-realm shape-ID directory grows in powers of two from 64 and can reserve 65,536 four-byte references when an ID reaches 32,768. Its initial allocation is lazy. Complete shapes have at most 64 keys. A key hint adds zero bytes per string, object, site or transition. Cached absence reuses the existing 32-byte named-read site. The empty-parent proof adds two i32 globals to the Store and uses the existing identity and mutation epoch. It holds no reference to the parent or its realm.

Each distinct transition has the existing PropertyShape record (eight four-byte fields and an eight-byte filter, plus the collector header and alignment), plus a four-byte reference in a half-full open-addressed table. In the copying heap the record occupies 56 bytes and the table reserves roughly 8–16 bytes per installed transition as it doubles. A linear sequence can share its key vector. Divergent transitions or a full vector need another vector. Keys and optional attribute/slot indices are bounded by the 64-key shape limit. The Store admits at most 32,768 transitions and 262,144 backing words for keys and attributes. Adding these loops creates no separate site-to-transition table.

Across the prefixes in one child realm the first three-field copy added two shapes, the default added one and the element literal added six. The other layouts already existed after fixture setup. The Redux variant reused them. Every measured 8,192-iteration batch added zero shapes in both tiers. The interpreter reuses its invocation window for eligible leaf bindings. It needs one four-byte register cell per live binding and may reserve one more cell for the method receiver. Returning from the call releases those roots. Live element and props objects remain ordinary JavaScript allocations. The workload retains only its last 128 return values.

Set `FERROSCRIPT_JSX_ALLOCATIONS=1` on the same ignored test to run batches of 32 with the collector's physical object census. The measurement records Number and Scope objects, ordinary Objects and total allocated bytes. A collection inside the measured batch invalidates it and fails the test. Tagged immediate Numbers never appear in the physical Number count.


### Allocation census per iteration

Promoted

| Row | GC bytes before → after | Number boxes before → after | Scopes before → after | Objects before → after |
| --- | --- | --- | --- | --- |
| control | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 |
| factory-10 | 207.25 → 207.25 | 0 → 0 | 0 → 0 | 2 → 2 |
| redux-10 | 207.25 → 207.25 | 0 → 0 | 0 → 0 | 2 → 2 |
| update-5 | 88 → 88 | 0 → 0 | 1 → 1 | 0 → 0 |
| changed-5 | 88 → 88 | 0 → 0 | 1 → 1 | 0 → 0 |
| enum-five | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 |
| num-key | 38.5 → 38.5 | 0 → 0 | 0 → 0 | 0 → 0 |
| read-key | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 |
| write-key | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 |

Interpreter only

| Row | GC bytes before → after | Number boxes before → after | Scopes before → after | Objects before → after |
| --- | --- | --- | --- | --- |
| control | 2.5 → 0 | 0 → 0 | 0.03125 → 0 | 0 → 0 |
| factory-10 | 1273 → 342.5 | 0 → 0 | 1.03125 → 0 | 2 → 2 |
| redux-10 | 1273 → 342.5 | 0 → 0 | 1.03125 → 0 | 2 → 2 |
| update-5 | 266.5 → 56 | 0 → 0 | 1.03125 → 0 | 0 → 0 |
| changed-5 | 266.5 → 56 | 0 → 0 | 1.03125 → 0 | 0 → 0 |
| enum-five | 802.5 → 64 | 0 → 0 | 1.03125 → 0 | 0 → 0 |
| num-key | 89 → 62.5 | 0 → 0 | 0.03125 → 0 | 0 → 0 |
| read-key | 802.5 → 64 | 0 → 0 | 1.03125 → 0 | 0 → 0 |
| write-key | 802.5 → 144 | 0 → 0 | 1.03125 → 1 | 0 → 0 |


## Target comparison

The React factory uses **9,855 / 21,553** instructions over control. With the two public own checks removed on these inputs it uses **4,825 / 14,499**. There are eight calls across the four input names. To meet 6,000 / 20,000 while keeping the same remaining costs, the checks together can add at most 1,175 / 5,501 instructions. The separate own-property branch must be measured in combination to establish its actual cost.

The Redux factory uses **9,802 / 20,921** instructions over control. With the two public own checks removed on these inputs it uses **4,758 / 13,816**. There are eight calls across the four input names. To meet 6,000 / 20,000 while keeping the same remaining costs, the checks together can add at most 1,242 / 6,184 instructions. The separate own-property branch must be measured in combination to establish its actual cost.

The steady class update uses **1,563 / 4,720** above control, the update that changes props uses **2,841 / 7,688**. The interpreter pays for loading and initializing lexical bindings, named stores, predicate branches and the callback itself. The prefix table gives their individual costs.

Promoted enumeration costs 61 instructions per key including setup and completion. Adding a key to the empty loop costs 27. Reading an enumerated key costs 46 more than reading a named field, and writing one costs 39.4 more.

Interpreter-only enumeration costs 717.6 instructions per key including setup and completion. Adding a key to the empty loop costs 472.4. Reading an enumerated key costs 94 more than reading a named field, and writing one costs 98.8 more.

The remaining promoted read checks the actual JS string, its hint, the receiver layout and slot before it loads the value. Carrying the proven receiver layout and string from iteration into the read could remove a repeated guard when the compiler can rule out key reassignment and intervening shape changes. The five-key enumeration still pays a fixed setup and deletion check. Eliminating that check would need a side-effect-free loop body or a proof that a call or getter cannot delete a property. Tier zero also dispatches loop, register and property operations for each key.

The external Firefox controls imply about 964 / 973 instructions over control for its two factories and 198 for its class update. The sources and runtime here differ. This measurement identifies Ferroscript’s remaining costs in object construction, own queries, shared runtime property helpers and interpreter dispatch. It cannot attribute instructions inside Firefox.

## Application workloads

Each count is the median of three warm `perf stat -e instructions:u` fixed-iteration runs on CPU 12, after subtracting the same program with zero timed iterations. Native uses the eager compiler. Tier zero uses `run --tiered` with threshold `inf`. Every before/after digest matched. Unit sizes are the complete `compile --link runtime` Wasm files.

| Application | Native before | Native after | Change | Tier 0 before | Tier 0 after | Change | Unit Wasm bytes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| app-async | 8,504,051,175 | 8,504,363,219 | +0.004% | 15,608,418,048 | 15,644,269,208 | +0.230% | 122,628 → 122,678 |
| app-classes | 9,331,500,685 | 9,333,169,760 | +0.018% | 22,176,638,400 | 22,125,679,350 | -0.230% | 116,090 → 116,089 |
| app-eventloop | 4,820,713,924 | 4,810,677,218 | -0.208% | 14,251,915,149 | 14,189,003,873 | -0.441% | 85,545 → 85,633 |
| app-functional | 11,451,091,914 | 11,451,092,592 | +0.000% | 35,720,369,244 | 35,084,535,069 | -1.780% | 88,245 → 88,258 |
| app-generators | 45,217,613,273 | 45,218,226,316 | +0.001% | 49,632,519,015 | 49,610,835,226 | -0.044% | 144,739 → 144,762 |
| app-json | 16,973,097,389 | 16,497,050,864 | -2.805% | 28,058,140,521 | 22,863,598,835 | -18.513% | 63,977 → 63,552 |
| app-mapset | 7,934,550,277 | 7,753,548,093 | -2.281% | 21,284,823,980 | 19,530,589,953 | -8.242% | 80,593 → 80,236 |
| app-number | 11,482,068,636 | 11,483,110,290 | +0.009% | 35,342,919,241 | 35,342,964,414 | +0.000% | 64,188 → 64,277 |
| app-objects | 9,478,721,600 | 9,238,158,521 | -2.538% | 19,655,600,259 | 18,099,299,540 | -7.918% | 62,361 → 62,002 |
| app-proxy | 16,414,533,652 | 16,414,114,256 | -0.003% | 32,763,471,081 | 32,371,309,015 | -1.197% | 58,374 → 57,987 |
| app-templating | 7,893,209,262 | 7,893,545,923 | +0.004% | 15,630,124,926 | 15,433,387,143 | -1.259% | 80,556 → 80,644 |
| app-text | 7,430,019,864 | 7,430,043,528 | +0.000% | 14,432,841,616 | 14,396,794,766 | -0.250% | 72,623 → 72,714 |
| app-typedarray | 12,968,857,335 | 12,968,857,625 | +0.000% | 35,335,637,044 | 35,324,552,127 | -0.031% | 75,681 → 75,701 |
| app-vdom | 8,173,890,931 | 7,621,632,840 | -6.756% | 28,638,836,319 | 21,912,422,292 | -23.487% | 109,459 → 109,271 |
| zoo-richards | 7,267,262,977 | 7,267,261,659 | -0.000% | 23,065,707,063 | 22,735,425,242 | -1.432% | 91,061 → 91,151 |
| zoo-deltablue | 9,411,306,600 | 9,411,303,886 | -0.000% | 29,880,012,766 | 29,908,404,573 | +0.095% | 113,710 → 113,799 |

Native instructions changed by -0.926% in the geometric mean. The largest increase was +0.018%.

Interpreter-only instructions changed by -4.309% in the geometric mean. The largest increase was +0.230%.

Unit size changes ranged from -0.664% to +0.139%.

## Built-in sweep

The sweep subtracts its matched base and empty runs. These computed-access rows use strings from an array outside for-in; they exercise the general property path. Figures are retired instructions per operation, rounded to the nearest integer.

| Built-in row | Native before → after | Tier 0 before → after |
| --- | --- | --- |
| object.computed-read | 298 → 298 | 411 → 411 |
| object.computed-write | 384 → 384 | 473 → 471 |
| object.dictionary-50-read | 502 → 502 | 606 → 606 |
| object.entries | 1,570 → 1,567 | 1,949 → 1,950 |
| object.for-in-5 | 1,180 → 322 | 15,532 → 2,051 |
| object.for-in-inherited | 15,990 → 14,819 | 17,191 → 15,748 |
| object.getOwnPropertyNames | 864 → 861 | 1,242 → 1,243 |
| object.integer-keys-enumerate | 787 → 784 | 1,164 → 1,166 |
| object.keys | 804 → 801 | 1,182 → 1,183 |
| object.literal-computed-key | 817 → 817 | 1,042 → 1,041 |
| object.values | 957 → 957 | 1,335 → 1,339 |

The sweep’s five-key loop has its own callback and control. Its whole-operation cost fell from 1,180 to 322 native instructions and from 15,532 to 2,051 interpreted instructions. A computed read with a string obtained outside the enumeration stayed at 298 / 411.

## Correctness and landing checks

The Node-generated stdout tests `enumerated-prop-copy` and `empty-add-and-typeof` cover integer ordering, enumerable inheritance, deletes and additions, non-enumerable shadows, proxies and accessors, captured iteration bindings, reassigned keys, setter and extensibility checks, numeric and symbol coercions, the temporal dead zone and class hook mutation.


| Check | Result |
| --- | --- |
| JavaScript regressions | 1,836 passed |
| Library tests | 719 passed, 48 ignored |
| CLI tests | 29 passed |
| Encoded tier-zero corpus, threshold 2 | 1,836 cases passed, 132,906 interpreter entries, 9,882 compilations |
| Encoded tier-zero corpus, threshold inf | 1,836 cases passed, 26,825,537 interpreter entries, zero compilations |
| Agent worktree check | Passed |
| Vendor replay | Passed on Wasmtime’s pinned source and the jawsm changes against the integration commit |
| Zoo performance gate | Passed |

### Zoo gate

The reference binary is the supplied integration build at `007d62a1`. Scores and compile CPU times use seven runs per side. The gate also measures fixed-work instructions, Wasm bytes, faults and peak RSS. Each cell gives the percentage change from the reference.

String append scaled by 3.9851× for four times the input. All 54 comparisons passed.

| Program | compile_seconds | compile_instructions | wasm_bytes | compile_page_faults | compile_peak_rss_kib | instructions | score | run_peak_rss_kib |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| minimal | +2.85% | +0.20% | +0.22% | +0.11% | +0.50% | — | — | — |
| raytrace | -0.39% | +0.19% | +0.15% | +1.16% | +0.63% | -0.01% | +1.64% | +0.67% |
| richards | +0.64% | +0.20% | +0.15% | +0.33% | +2.11% | +0.00% | -1.29% | -0.25% |
| navier-stokes | +1.08% | +0.19% | +0.15% | -0.02% | +0.05% | +0.00% | +0.10% | -0.15% |
| deltablue | -0.67% | +0.18% | +0.15% | -0.59% | +0.30% | +0.00% | -0.60% | -0.16% |
| splay | -1.82% | +0.22% | +0.21% | +0.20% | +0.16% | +0.00% | +0.95% | +0.00% |
| crypto | +1.54% | +0.16% | +0.14% | -0.14% | -0.30% | -0.02% | +0.08% | -1.82% |
