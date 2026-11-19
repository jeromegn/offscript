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

## Round five — constructing props and handling strings

The branch point for this comparison is `fed11b2d`. The fixture links an independently compiled script in a Browser child realm. Threshold 2 promotes the hot functions and `inf` leaves them interpreted. A ring of 128 results keeps returned objects and strings observable. Each operation has an 8,192-iteration instruction sample and a separate 32-iteration allocation census. The counters measure user-mode retired instructions. Subtracting adjacent prefixes includes changes to the compiler's choice of registers and instructions. Allocation columns give the whole operation including its driver. The matched control records how much of that comes from the driver.

### Why object construction costs what it does

A fresh ordinary object starts with the shared empty shape and value store. The first added property allocates four value slots. A checked add must prove the receiver is extensible, its shape describes the complete own map, and its parent has no property that would intercept the assignment. The existing transition then identifies a child shape for the exact canonical key with ordinary writable, configurable and enumerable attributes. An append stores the JS value, publishes the new shape and size, and advances the watcher epoch for a watched receiver. These are Wasm GC stores with the collector's normal barriers. A numeric property name also requires the indexed-prototype bookkeeping.

The new cache records a proven missing name on an ordinary terminal prototype. Its 64 direct-mapped entries each contain the canonical UTF-16 name offset, watched prototype identity and mutation epoch. It allocates 784 bytes in the copying heap on first use and holds no object or realm references. A collision, a new prototype link or a property change on a watched object takes the checked path. A chain with an accessor or a read-only inherited property uses ordinary assignment. The destination's recent shape transition proves an own miss for the same name. A negative read can use the existing shape filter and the terminal-prototype proof. Reading the default source and assigning it remain separate operations so a getter can change the destination before the assignment.

The following probe constructs a fresh object per iteration and calls the actual runtime operations from Wasm. The rows are cumulative. “Store” writes a value into preallocated storage, and “publish” also installs its shape and size. “Checked” calls the append helper directly. The optimized writer can check its recent transition inline. “Full” includes the public enumerated-name entry.

| Runtime operation | Instructions before → after | GC bytes before → after |
| --- | --- | --- |
| empty | 81 → 81 | 48 → 48 |
| presized | 161 → 161 | 80 → 80 |
| transition | 224 → 224 | 80 → 80 |
| store | 172 → 172 | 80 → 80 |
| publish | 178 → 178 | 80 → 80 |
| append-pre | 231 → 231 | 80 → 80 |
| append-grow | 239 → 239 | 80 → 80 |
| checked | 436 → 411 | 80 → 80 |
| full | 513 → 322 | 80 → 80 |
| full-pre | 505 → 342 | 80 → 80 |

At the branch point reserving four slots before the first add saved eight instructions on the full operation. If the object stayed empty it retained 32 extra bytes. We kept growth on first use. The live shape count for the full React prefix increased by six in its first batch and by zero in each measured batch. Redux reused those transitions. The completed props use all four slots and occupy 80 bytes, comprising a 48-byte Object and 32-byte value array. The element uses all six slots and occupies 88 bytes, including a 40-byte value array. A three-property literal reserves four slots, including four bytes of unused payload. Each applies before and after. Existing shared shape transitions keep their Store cap of 32,768. No per-allocation-site cache or per-transition field was added.

For simple synchronous native literals, value expressions leave their results on the Wasm operand stack in source order. Fields with inferred names and suspending functions retain temporary locals. Tier zero previously allocated the object and executed a named definition, with interpreter dispatch, for each field. It now evaluates three to six distinct ordinary named fields in source order, then constructs the values array and object together from the validated literal shape. Six register operands within an eight-register window fit in the spare bits of the layout immediate. The runtime reads them directly. The interpreter uses the same 31-byte object-building instruction as descriptor bags, with disjoint flags for the three forms. Mixed expressions retain their values in interpreter temporaries until construction. A thrown value expression aborts the construction. Spreads, duplicate names, accessors, methods, inferred function names and special prototype definitions keep the original path. Both tiers validate the relocated names against the complete shape. Literal allocation uses the current realm's Object prototype.

### Decimal keys and strings

Single ASCII digits already use the character pool. The first use of a decimal from 10 through 255 allocates one Store-wide directory and one 648-byte Latin-1 backing. Each admitted decimal has a disjoint two- or three-byte range, written on first use by division and remainder. A hit reuses the immutable wrapper and range. The last directory cell references the first materialized string so later inserts can find the backing. At saturation the copying heap uses 1,008 bytes for 247 references, 664 bytes for the backing and 7,872 bytes for 246 wrappers, totalling 9,544 bytes. A single populated two-digit entry costs 1,704 bytes. The first design used a backing array for each entry and reached 14,776 bytes at saturation. A realm creates no cache of its own. A Store that uses none of those numbers allocates zero GC bytes for it. The runtime has one nullable global for the directory. A forced collection in the regression retains the strings while collecting the realm that first used them. Negative values, fractions, exponents, NaN, infinities and negative zero retain the existing formatting semantics.

Empty-string addition still requests the default primitive hint for an object. The cache also serves ordinary string conversions and number methods after their normal call and conversion checks. For a one-unit Latin-1 literal adjacent to an integer from 0 to 999, the numeric concat helper writes the literal and the one to three digits straight into eight bytes of aligned backing. The result can pass its spare capacity to a short append. Either operand order works and the two-byte path still handles wider units. A single untagged template substitution with empty surrounding text requests the string hint directly. Numeric indices into ordinary objects can use a cached decimal primitive and its verified name and layout-slot hint. A miss still resolves the name. Arrays and typed arrays retain their numeric element paths. A cached decimal adds no field to a GC object. Its optional boxed-length field can carry a private name hint, which is checked against the actual shape before use.

A dynamic string stores its nonzero FNV hash on first use as a lookup key. Equality does not compute a hash. Different cached hashes prove inequality. Equal hashes still require a content check. Flat one-byte and two-byte strings use a backing-array and offset check followed by a unit comparison when needed. After verifying equality, non-owning flat strings of at least four units may share the smaller backing. Neither can subsequently append into its spare storage. This preserves each wrapper, its UTF-16 length and its private name hint. Tier zero compares strict literal operands and switch cases against their relocated UTF-16 bytes. The native frontend compares string literals directly in strict comparisons and switch cases. General strict inequality uses the same comparison import as equality and negates its Boolean. Sharing the import avoids crossing the linked unit’s 64-function padding boundary in the event-loop workload. Length mismatches and the same verified name offset return immediately. The static or dynamic fallback compares the actual text.

Small flat Latin-1 joins allocate final storage and copy both pieces. Short right suffixes may use the existing alignment padding as append capacity. An old view's length remains immutable when its successor becomes the owner. Large concatenations follow the existing append-or-rope policy. Operations requiring flat storage can replace a rope wrapper's backing once. Creating a fresh equal rope per evaluation pays that first flatten each time. Substring views can share backing subject to the existing retention limits. UTF-16 slices and indexed operations count code units, including unpaired surrogates.

The linked Browser measurements use the ignored library tests `jsx_loop_costs` and `jsx_operand_costs`, with `FERROSCRIPT_BRAND_RELEASE=1` and `FERROSCRIPT_TIER_THRESHOLD=2` or `inf`. Set `FERROSCRIPT_JSX_ALLOCATIONS=1` for the separate allocation census. The tests `jsx_build_phases` and `jsx_string_phases` call the runtime operations from a Wasm loop to separate allocation, copying, lookup and JavaScript callback costs. Each loop consumes the result. Shape counters are differences across successive batches of 8,192 evaluations.

| Loop above control | Promoted instructions | GC bytes | Interpreter instructions | GC bytes |
| --- | --- | --- | --- | --- |
| control | 345 → 345 | 0 → 0 | 1,526 → 1,519 | 0 → 0 |
| factory-10 | 9,855 → 8,760 | 207.25 → 168.75 | 21,813 → 19,161 | 342.5 → 304 |
| factory-no-own | 4,825 → 3,394 | 207.25 → 168.75 | 14,771 → 11,624 | 438.5 → 304 |
| redux-10 | 9,802 → 8,707 | 207.25 → 168.75 | 21,192 → 18,428 | 342.5 → 304 |
| redux-no-own | 4,758 → 3,332 | 207.25 → 168.75 | 14,091 → 10,983 | 438.5 → 304 |
| update-5 | 1,563 → 1,539 | 88 → 88 | 4,773 → 4,760 | 56 → 56 |
| changed-5 | 2,841 → 2,826 | 88 → 88 | 7,774 → 7,747 | 56 → 56 |

### React factory

| Added operation | Promoted instructions | Interpreter instructions |
| --- | --- | --- |
| Call and inputs | 146 → 146 | 2,219 → 2,215 |
| Allocate props | 74 → 74 | 174 → 174 |
| Key coercion and ref | 942 → 708 | 1,690 → 1,450 |
| Enumerate input | 282 → 282 | 1,956 → 1,951 |
| Input own check | 3,405 → 3,405 | 4,932 → 4,916 |
| Reserved own check | 2,026 → 2,026 | 3,379 → 3,371 |
| Read three values | 218 → 245 | 975 → 860 |
| Add three values | 1,116 → 598 | 1,685 → 1,068 |
| Enumerate defaults | 430 → 430 | 1,299 → 1,222 |
| Check, read and add default | 868 → 539 | 1,418 → 1,071 |
| Build returned element | 348 → 307 | 2,086 → 863 |

### Redux factory

| Added operation | Promoted instructions | Interpreter instructions |
| --- | --- | --- |
| Call and inputs | 146 → 146 | 2,223 → 2,219 |
| Allocate props | 74 → 74 | 174 → 174 |
| Key coercion and ref | 942 → 708 | 1,690 → 1,450 |
| Enumerate input | 282 → 282 | 1,567 → 1,567 |
| Input own check | 3,405 → 3,405 | 4,880 → 4,860 |
| Reserved own check | 2,026 → 2,026 | 3,327 → 3,315 |
| Read three values | 218 → 245 | 960 → 842 |
| Add three values | 1,116 → 598 | 1,646 → 942 |
| Enumerate defaults | 430 → 430 | 1,282 → 1,204 |
| Check, read and add default | 816 → 487 | 1,358 → 992 |
| Build returned element | 347 → 306 | 2,085 → 863 |

### Steady class update

| Added operation | Promoted instructions | Interpreter instructions |
| --- | --- | --- |
| Call and select inputs | 370 → 371 | 2,587 → 2,580 |
| Load four fields | 242 → 242 | 403 → 401 |
| Store previous props and state | 104 → 104 | 342 → 342 |
| Test lifecycle methods | 484 → 472 | 776 → 774 |
| Conditional callback | 196 → 183 | 313 → 312 |
| Update instance fields | 167 → 167 | 352 → 351 |

### Changing class update

| Added operation | Promoted instructions | Interpreter instructions |
| --- | --- | --- |
| Call and select inputs | 436 → 437 | 2,706 → 2,699 |
| Load four fields | 242 → 242 | 403 → 401 |
| Store previous props and state | 104 → 104 | 342 → 342 |
| Test lifecycle methods | 733 → 720 | 1,184 → 1,182 |
| Conditional callback | 1,141 → 1,117 | 2,787 → 2,772 |
| Update instance fields | 185 → 206 | 352 → 351 |

### Matched primitive operations

The matched control passes the same operands through the callback. The equality control consumes a boolean. The raw runtime probes below remove the JavaScript callback entirely. A primitive operation's interpreter total also reflects whether its callback can take the existing leaf shortcut. The call path and the two own-property predicates are independently owned.

| Expression | Work in the timed operation |
| --- | --- |
| `a === b`, string cases in `switch` | General equality classifies the values. Dynamic primitive identity, length, previously cached hashes, and backing with matching offset can settle the comparison. Otherwise it compares code units. A constant case already supplies its offset and length. |
| `a + b`, then a comparison or keyed read | Addition converts both operands in JS order. Short flat payloads copy into the result. A longer pair may produce a rope. A fresh rope used as a key goes through property-name resolution. Hashing caches a nonzero result in the dynamic wrapper. Repeated use of that same wrapper can reuse its flat payload and hash. |
| `s.length` | Reads the stored UTF-16 length. Immediate integers or a cached boxed length avoid a fresh Number. This operation needs neither flat text nor a hash. |
| `charCodeAt(i)`, `s[i]` | The numeric result loads an unsigned code unit. The keyed read must also return a one-unit JS string or undefined for a missing index. The existing character pool covers small units. Both respect the offset of a slice. |
| `indexOf` | After receiver, needle and position conversion, the search finds the first unit and verifies following units. Flat text can be scanned without computing a hash. A scan that needs a flat view can flatten the rope once. |
| `slice`, `substring` | Index conversion, endpoint normalization and substring construction precede the result. Empty or full ranges can reuse a primitive. For a subrange the runtime chooses a shared view or a copy according to the backing size. |
| `typeof a === "string"` | Tests the two primitive string representations. It can answer without looking at text, calling a conversion or allocating a type name. |
| Numeric conversion and object keys | Literal empty-string addition and a bare template substitution can go straight to conversion. The `String` call and the Number method must also perform their call and receiver checks. A numeric read of an ordinary object uses the spelling and verified slot hint if present. A missing name still takes normal property resolution. |

| Operation | Matched control | Promoted instructions | GC bytes | Interpreter instructions | GC bytes |
| --- | --- | --- | --- | --- | --- |
| same | bool-control | 102 → 82 | 0 → 0 | 203 → 179 | 33 → 33 |
| canonical | bool-control | 102 → 82 | 0 → 0 | 203 → 179 | 33 → 33 |
| canonical-other | bool-control | 155 → 188 | 0 → 0 | 256 → 285 | 33 → 33 |
| unequal | bool-control | 215 → 244 | 0 → 0 | 316 → 341 | 33 → 33 |
| equal-copy | bool-control | 219 → 174 | 0 → 0 | 320 → 271 | 33 → 33 |
| switch-string | switch-call | 345 → 226 | 0 → 0 | 1,282 → 1,088 | 105 → 57 |
| two-pieces | operand | 738 → 414 | 64 → 64 | 1,532 → 1,205 | 97 → 97 |
| two-literals | operand | 652 → 685 | 64 → 64 | 1,446 → 1,476 | 97 → 97 |
| rope | operand | 418 → 475 | 56 → 56 | 1,212 → 1,266 | 89 → 89 |
| rope-compare | bool-control | 3,207 → 3,302 | 184 → 184 | 3,418 → 3,509 | 217 → 217 |
| rope-index | number-control | 4,644 → 4,650 | 184 → 184 | 5,530 → 5,535 | 217 → 217 |
| reuse-rope | bool-control | 1,719 → 174 | 0 → 0 | 1,820 → 271 | 33 → 33 |
| length-read | number-control | 112 → 112 | 0 → 0 | 975 → 972 | 33 → 33 |
| char-code-at | index-base | 144 → 144 | 0 → 0 | 916 → 910 | 33 → 33 |
| char-at-index | index-base | 182 → 182 | 0 → 0 | 461 → 457 | 33 → 33 |
| index-of | number-control | 589 → 589 | 0 → 0 | 1,920 → 1,914 | 33 → 33 |
| slice-short | operand | 361 → 361 | 32 → 32 | 1,894 → 1,889 | 65 → 65 |
| substring-short | operand | 358 → 358 | 32 → 32 | 1,885 → 1,880 | 65 → 65 |
| type-string | bool-control | 118 → 64 | 0 → 0 | 201 → 145 | 33 → 33 |
| left-empty | operand | 310 → 64 | 56 → 0 | 1,076 → 827 | 89 → 33 |
| right-empty | operand | 310 → 64 | 56 → 0 | 1,076 → 827 | 89 → 33 |
| int-ctor | operand | 459 → 274 | 56.75 → 0.75 | 1,508 → 1,321 | 89 → 33 |
| int-method | operand | 689 → 541 | 56 → 0 | 1,672 → 1,519 | 89 → 33 |
| int-template | operand | 496 → 114 | 80 → 0 | 1,320 → 859 | 113 → 33 |
| int-key | operand | 1,232 → 408 | 56 → 0 | 1,965 → 1,141 | 89 → 33 |
| decimal-key | operand | 342 → 378 | 0 → 0 | 1,052 → 1,088 | 33 → 33 |

| String operation in a Wasm loop | Instructions before → after | GC bytes before → after |
| --- | --- | --- |
| keep | 5 → 5 | 0 → 0 |
| one-digit | 82 → 72 | 0 → 0 |
| two-digits | 183 → 54 | 56 → 0 |
| format-two | 183 → 175 | 56 → 56 |
| three-digits | 203 → 54 | 56 → 0 |
| format-three | 203 → 195 | 56 → 56 |
| same-bits | 5 → 5 | 0 → 0 |
| same-equal | 34 → 28 | 0 → 0 |
| same-strict | 97 → 77 | 0 → 0 |
| different | 147 → 174 | 0 → 0 |
| copy | 151 → 104 | 0 → 0 |
| concat | 675 → 351 | 64 → 64 |
| allocate-ten | 47 → 47 | 32 → 32 |
| two-bulk-copies | 104 → 104 | 32 → 32 |
| two-unit-copies | 211 → 211 | 32 → 32 |

### Operation budgets

| Operation | Requested instructions | Promoted before → after | Interpreter before → after |
| --- | --- | --- | --- |
| Three copied properties, per add | 120 | 372 → 199 | 562 → 356 |
| Default check, read and write | 300 | 868 → 539 | 1,418 → 1,071 |
| Six-field literal over identity callback | 150 / 450 | 258 → 217 | 2,072 → 912 |
| Six-field literal over empty object |  | 178 → 137 | 1,353 → 194 |
| Empty-string plus numeric field, same field load | 120 | 288 → 54 | 308 → 74 |
| Empty-string plus integer, cycling 0–99 | 120 | 300 → 66 | 953 → 716 |
| Factory with queries omitted | 3,000 / 9,000 | 4,825 → 3,394 | 14,771 → 11,624 |

A warm decimal hit eliminates allocation for the numeric key. Most remaining instructions in the factory's key-and-ref row read JS properties, check for undefined and select the inputs. The literal's field-only delta and its whole-operation delta use different controls. The latter includes the allocation, validation of six relocated keys and construction of both GC objects. A cached, linker-validated literal-layout identity could remove that key verification. Reusing a previous shape on an unguarded hash match could silently assign values to different names.

A keyed add still validates the source name, destination layout, prototype, recent transition, slot capacity and extensibility before performing GC writes. Reducing this to the target would require carrying the proven key and destination transition across the loop or compiling a guarded bulk copy. An absent-then-add checks the destination twice because reading the default can call a getter. Reusing the first check across that read requires proving it reads a data slot or revalidating after it returns.

A direct Wasm reference comparison and a full JavaScript strict comparison have different costs. An arbitrary JS operand can be a number, including NaN, a boxed object, a value from the host, or one of the string representations. Getting a same-reference hit below the requested budget in a JS callback needs caller-side type information. Fresh flat concatenation includes two allocations and two copies. The raw allocation and copy probes quantify what is left even after proving both operands are flat. Avoiding either allocation requires a short-string representation or proof that existing backing storage has exclusive append capacity.

The no-query factory includes the per-call input selection, multiple computed accesses, the enumeration and default loops, and an escaping pair of objects. Tier zero also pays for lexical reads, loop tests, register moves and dispatch. The full factory retains both original own-property checks. Firefox's roughly 1,000 instructions were measured on the embedder's fixture, including its loop. These figures use a linked Ferroscript reduction and subtract its own measured control.

The typed same-string comparison used 28 instructions including a five-instruction loop. The same operands through JS strict equality used 77 in the raw harness and 82 above the JS callback control. For distinct canonical keys the promoted callback increased from 155 to 188. Equal-length unequal text went from 215 to 244. Both go beyond the identity check into the representation and contents checks. A fresh long rope comparison also increased, from 3,207 to 3,302, while comparing an already reused rope decreased from 1,719 to 174. The general fallback still matters for applications that construct a new pair every time.

For the real factory, a keyed add averaged 199 promoted instructions and the full default fill used 539. The two escaping allocations and their contents occupy 168 bytes. The matched numeric field conversion met its instruction and allocation goals in both tiers. The six-field literal met the field-only budget over an empty object, while the complete operation cost 217 promoted and 912 interpreted. The remaining 394 promoted and 2,624 interpreted instructions above the query-free React budget are measured against the full callback control. Obtaining the typed string and object-construction costs at those sites requires carrying proofs across the adjacent operations.


### Application instructions and linked Wasm sizes

Instructions subtract a zero-iteration execution of the same input and use the median of three warm runs pinned to CPU 12. Every compared workload must produce the same digest.

The native geometric mean fell 0.560% and the interpreter geometric mean fell 1.239%. The largest increases were 0.274% and 0.110% respectively, both on app-async. Each linked Wasm unit got smaller, by 0.016% to 4.007%. Sharing the strict comparison import and retaining synchronous literal operands on the stack kept app-eventloop within its import bucket. A build before those changes measured +0.457% native on that application. On app-objects, writing a single literal and short decimal into the final backing changed +0.390% to −0.477% in the native A/B. All 32 application instruction comparisons stayed inside the 0.3% regression budget.

| Workload | Native instructions | Change | Interpreter instructions | Change | Linked unit bytes |
| --- | --- | --- | --- | --- | --- |
| app-async | 8,504,354,798 → 8,527,635,110 | +0.274% | 15,702,672,915 → 15,719,959,437 | +0.110% | 122,678 → 122,522 |
| app-classes | 9,333,184,056 → 9,187,023,066 | -1.566% | 22,296,868,138 → 22,141,136,834 | -0.698% | 116,089 → 116,071 |
| app-eventloop | 4,810,675,490 → 4,822,538,805 | +0.247% | 14,318,453,135 → 14,191,655,761 | -0.886% | 85,633 → 85,454 |
| app-functional | 11,451,064,818 → 11,295,950,715 | -1.355% | 35,289,331,558 → 34,791,933,759 | -1.409% | 88,258 → 88,161 |
| app-generators | 45,218,235,398 → 45,051,340,285 | -0.369% | 49,734,903,404 → 49,427,741,711 | -0.618% | 144,762 → 144,527 |
| app-json | 16,497,073,826 → 16,261,576,613 | -1.428% | 22,923,263,911 → 21,603,932,493 | -5.755% | 63,552 → 63,455 |
| app-mapset | 7,753,577,229 → 7,700,082,693 | -0.690% | 19,568,838,025 → 19,440,433,064 | -0.656% | 80,236 → 80,195 |
| app-number | 11,483,099,775 → 11,479,871,030 | -0.028% | 35,462,687,038 → 35,352,311,909 | -0.311% | 64,277 → 64,204 |
| app-objects | 9,238,148,763 → 9,194,113,537 | -0.477% | 18,172,806,648 → 17,746,635,349 | -2.345% | 62,002 → 61,720 |
| app-proxy | 16,414,127,976 → 16,247,293,355 | -1.016% | 32,483,227,234 → 32,273,154,990 | -0.647% | 57,987 → 57,842 |
| app-templating | 7,893,572,457 → 7,808,458,511 | -1.078% | 15,495,812,375 → 15,280,161,263 | -1.392% | 80,644 → 80,455 |
| app-text | 7,430,040,079 → 7,410,645,143 | -0.261% | 14,429,638,827 → 14,391,936,631 | -0.261% | 72,714 → 69,800 |
| app-typedarray | 12,968,859,439 → 12,968,886,103 | +0.000% | 35,421,040,046 → 35,317,548,814 | -0.292% | 75,701 → 75,551 |
| app-vdom | 7,621,641,084 → 7,533,324,194 | -1.159% | 22,061,054,824 → 21,322,937,020 | -3.346% | 109,271 → 108,303 |
| zoo-richards | 7,267,260,352 → 7,267,257,362 | -0.000% | 23,072,883,527 → 22,938,959,014 | -0.580% | 91,151 → 91,098 |
| zoo-deltablue | 9,411,320,874 → 9,408,881,648 | -0.026% | 30,507,796,014 → 30,332,679,414 | -0.574% | 113,799 → 113,741 |

inf geometric mean -1.239% range -5.755% to +0.110%

native geometric mean -0.560% range -1.566% to +0.274%

bytes geometric mean -0.447% range -4.007% to -0.016%

All 137 built-in sweep rows produced their reference digests in both tiers. The three-field literal fell from 929 to 531 interpreter instructions. Literal string equality fell from 156 to 40 native and from 247 to 109 interpreted. Concatenation of two literals went from 732 to 765 native instructions and the accumulating-string row went from 1,490 to 1,582. The short-copy guard favors two flat heap strings. Inputs that go to the general append path pay for that guard. Splay also used 1.38% more instructions in the gate.

<details>
<summary>Built-in sweep for strings and objects</summary>

| Sweep operation | Native instructions | Interpreter instructions |
| --- | --- | --- |
| string.charAt/ascii | 142 → 142 | 864 → 860 |
| string.charCodeAt/ascii | 140 → 140 | 830 → 826 |
| string.codePointAt/ascii | 168 → 168 | 844 → 840 |
| string.at/ascii | 578 → 578 | 866 → 862 |
| string.index/ascii | 211 → 211 | 400 → 398 |
| string.indexOf/ascii | 1,202 → 1,202 | 1,821 → 1,819 |
| string.lastIndexOf/ascii | 840 → 840 | 1,173 → 1,171 |
| string.includes/ascii | 1,011 → 1,011 | 1,715 → 1,713 |
| string.slice/ascii | 538 → 538 | 1,310 → 1,306 |
| string.substring/ascii | 534 → 535 | 1,301 → 1,297 |
| string.substr/ascii | 1,075 → 1,074 | 1,408 → 1,404 |
| string.split-string/ascii | 5,295 → 5,295 | 5,632 → 5,630 |
| string.replace-string/ascii | 2,345 → 2,345 | 2,777 → 2,775 |
| string.replaceAll-string/ascii | 7,355 → 7,355 | 7,788 → 7,786 |
| string.toUpperCase/ascii | 2,785 → 2,785 | 2,963 → 2,961 |
| string.toLowerCase/ascii | 3,160 → 3,160 | 3,338 → 3,336 |
| string.iterate/ascii | 36,788 → 36,787 | 58,288 → 58,203 |
| string.length/ascii | 123 → 123 | 238 → 237 |
| string.concat-method/ascii | 2,465 → 2,424 | 2,811 → 2,767 |
| string.normalize-NFC/ascii | 994 → 994 | 1,170 → 1,169 |
| string.charAt/twobyte | 162 → 162 | 885 → 881 |
| string.charCodeAt/twobyte | 140 → 140 | 830 → 826 |
| string.codePointAt/twobyte | 168 → 168 | 844 → 840 |
| string.at/twobyte | 598 → 598 | 887 → 882 |
| string.index/twobyte | 231 → 232 | 420 → 419 |
| string.indexOf/twobyte | 894 → 894 | 1,513 → 1,511 |
| string.lastIndexOf/twobyte | 597 → 597 | 930 → 928 |
| string.includes/twobyte | 733 → 733 | 1,437 → 1,435 |
| string.slice/twobyte | 716 → 716 | 1,489 → 1,485 |
| string.substring/twobyte | 713 → 713 | 1,480 → 1,476 |
| string.substr/twobyte | 1,254 → 1,254 | 1,587 → 1,583 |
| string.split-string/twobyte | 4,617 → 4,617 | 4,954 → 4,952 |
| string.replace-string/twobyte | 2,461 → 2,460 | 2,895 → 2,894 |
| string.replaceAll-string/twobyte | 3,555 → 3,555 | 3,988 → 3,986 |
| string.toUpperCase/twobyte | 15,218 → 15,217 | 15,396 → 15,394 |
| string.toLowerCase/twobyte | 15,692 → 15,692 | 15,871 → 15,869 |
| string.iterate/twobyte | 29,410 → 29,412 | 45,971 → 45,907 |
| string.length/twobyte | 123 → 123 | 238 → 237 |
| string.concat-method/twobyte | 2,392 → 2,351 | 2,735 → 2,691 |
| string.normalize-NFC/twobyte | 7,882 → 7,882 | 8,058 → 8,057 |
| string.startsWith | 392 → 392 | 1,095 → 1,093 |
| string.endsWith | 397 → 397 | 1,095 → 1,093 |
| string.trim | 1,343 → 1,343 | 1,521 → 1,520 |
| string.trimStart | 1,107 → 1,107 | 1,285 → 1,283 |
| string.trimEnd | 1,118 → 1,118 | 1,296 → 1,294 |
| string.padStart | 1,025 → 1,057 | 1,477 → 1,505 |
| string.padEnd | 1,024 → 1,056 | 1,476 → 1,504 |
| string.repeat | 1,097 → 1,097 | 1,504 → 1,502 |
| string.localeCompare | 11,555 → 10,393 | 11,882 → 10,718 |
| string.fromCharCode | 366 → 366 | 883 → 880 |
| string.fromCharCode-3 | 920 → 920 | 1,418 → 1,416 |
| string.fromCodePoint | 826 → 825 | 1,169 → 1,166 |
| string.raw | 3,074 → 3,033 | 3,546 → 3,502 |
| string.template-2 | 1,388 → 1,347 | 2,481 → 2,556 |
| string.template-accumulate | 1,766 → 1,699 | 2,253 → 2,327 |
| string.plus-accumulate | 1,490 → 1,582 | 1,822 → 1,914 |
| string.concat-plus-2 | 732 → 765 | 742 → 774 |
| string.concat-plus-number | 624 → 640 | 712 → 728 |
| string.append-char-loop | 333 → 369 | 481 → 516 |
| string.compare-lt | 431 → 430 | 760 → 758 |
| string.equal-computed | 297 → 244 | 395 → 302 |
| string.equal-literals | 156 → 40 | 247 → 109 |
| string.long-indexOf/10k | 2,151 → 2,200 | 2,778 → 2,726 |
| string.long-slice/10k | 357 → 357 | 1,134 → 1,133 |
| string.long-split/1k | 96,989 → 96,932 | 97,604 → 97,603 |
| string.long-toUpperCase/1k | 32,352 → 32,355 | 32,539 → 32,537 |
| string.long-concat/1k | 1,384 → 1,421 | 1,394 → 1,434 |
| string.String-ctor-number | 567 → 526 | 882 → 840 |
| string.number-plus-empty | 429 → 329 | 429 → 329 |
| string.number-toString | 838 → 836 | 993 → 989 |
| string.number-toString-16 | 961 → 960 | 1,259 → 1,257 |
| string.number-toString-2 | 1,454 → 1,454 | 1,752 → 1,750 |
| string.float-toString | 2,256 → 2,253 | 2,519 → 2,515 |
| string.toFixed | 1,679 → 1,679 | 1,995 → 1,992 |
| string.toPrecision | 1,504 → 1,504 | 1,819 → 1,817 |
| string.toExponential | 1,523 → 1,523 | 1,839 → 1,836 |
| string.unary-plus | 456 → 457 | 479 → 480 |
| string.Number-ctor | 696 → 695 | 1,048 → 1,047 |
| string.parseInt | 810 → 810 | 1,162 → 1,161 |
| string.parseInt-radix16 | 661 → 662 | 1,075 → 1,074 |
| string.parseFloat | 1,053 → 1,053 | 1,405 → 1,404 |
| string.Number.parseFloat | 1,311 → 1,311 | 1,691 → 1,688 |
| string.encodeURIComponent | 2,672 → 2,671 | 2,954 → 2,953 |
| string.decodeURIComponent | 3,038 → 3,038 | 3,320 → 3,319 |
| string.escape-html-chain | 8,226 → 8,226 | 9,734 → 9,723 |
| object.keys | 801 → 806 | 1,182 → 1,184 |
| object.values | 957 → 957 | 1,338 → 1,335 |
| object.entries | 1,567 → 1,572 | 1,948 → 1,951 |
| object.fromEntries | 5,789 → 5,789 | 6,171 → 6,168 |
| object.assign | 2,280 → 2,280 | 2,804 → 2,800 |
| object.assign-2-sources | 3,264 → 3,244 | 3,996 → 3,990 |
| object.create-proto | 150 → 150 | 489 → 489 |
| object.create-null | 205 → 205 | 465 → 466 |
| object.create-descriptors | 1,367 → 1,321 | 2,651 → 2,648 |
| object.defineProperty-value | 1,826 → 1,792 | 2,787 → 2,387 |
| object.defineProperty-getter | 3,286 → 3,266 | 4,564 → 4,571 |
| object.defineProperties | 811 → 810 | 1,769 → 1,751 |
| object.getOwnPropertyNames | 861 → 866 | 1,242 → 1,244 |
| object.getOwnPropertyDescriptor | 1,720 → 1,720 | 2,198 → 2,195 |
| object.getOwnPropertyDescriptors | 8,702 → 8,702 | 9,084 → 9,081 |
| object.getOwnPropertySymbols | 657 → 657 | 1,038 → 1,035 |
| object.getPrototypeOf | 517 → 517 | 898 → 895 |
| object.setPrototypeOf | 1,375 → 1,355 | 2,045 → 2,041 |
| object.freeze | 1,312 → 1,287 | 2,437 → 2,433 |
| object.isFrozen | 527 → 527 | 908 → 905 |
| object.seal | 1,310 → 1,285 | 2,435 → 2,431 |
| object.isSealed | 525 → 525 | 906 → 903 |
| object.preventExtensions | 833 → 813 | 1,454 → 1,450 |
| object.hasOwn | 981 → 981 | 1,409 → 1,405 |
| object.hasOwnProperty | 405 → 435 | 714 → 736 |
| object.propertyIsEnumerable | 1,010 → 1,010 | 1,355 → 1,354 |
| object.is | 525 → 525 | 1,050 → 1,047 |
| object.literal-3 | 282 → 252 | 929 → 531 |
| object.literal-computed-key | 817 → 817 | 1,041 → 1,041 |
| object.literal-getter | 2,333 → 2,333 | 4,275 → 4,275 |
| object.getter-read | 513 → 513 | 1,170 → 1,169 |
| object.setter-write | 1,187 → 1,187 | 1,945 → 1,941 |
| object.spread | 837 → 837 | 1,009 → 1,008 |
| object.spread-plus | 995 → 995 | 1,212 → 1,210 |
| object.rest | 1,953 → 1,952 | 2,780 → 2,773 |
| object.destructure-3 | 383 → 383 | 843 → 831 |
| object.delete | 1,126 → 1,126 | 615 → 615 |
| object.in-literal-key | 266 → 297 | 428 → 454 |
| object.in-variable-key | 285 → 317 | 397 → 421 |
| object.for-in-5 | 322 → 322 | 2,062 → 2,056 |
| object.for-in-inherited | 14,819 → 14,752 | 15,760 → 15,681 |
| object.optional-chain-hit | 119 → 119 | 162 → 162 |
| object.optional-chain-miss | 35 → 35 | 91 → 92 |
| object.optional-call | 198 → 198 | 270 → 271 |
| object.computed-read | 298 → 328 | 412 → 427 |
| object.computed-write | 384 → 415 | 475 → 489 |
| object.integer-keys-enumerate | 784 → 788 | 1,165 → 1,167 |
| object.dictionary-50-read | 502 → 501 | 607 → 605 |
| object.toString | 1,339 → 1,339 | 1,788 → 1,782 |
| object.valueOf-coercion | 1,065 → 1,065 | 1,726 → 1,726 |
| object.toString-coercion | 1,591 → 1,587 | 2,228 → 2,224 |
| object.megamorphic-8 | 302 → 302 | 343 → 341 |

</details>

### Verification

| Check | Result |
| --- | --- |
| JavaScript regressions, default and unoptimized | Passed — 1840 passed, 0 failed |
| Library | Passed — 724 passed, 0 failed, 51 ignored |
| CLI | Passed — 29 passed, 0 failed, 0 ignored |
| Encoded interpreter corpus, threshold 2 | Passed — tier0 corpus: threshold=2 cases=1840 interpreter_entries=132950 compilations=9898 failures=0 |
| Encoded interpreter corpus, threshold inf | Passed — tier0 corpus: threshold=4294967295 cases=1840 interpreter_entries=26825919 compilations=0 failures=0 |
| Agent worktree check | Passed |
| Vendor replay | Passed |
| Zoo performance gate | Passed |

The gate used the supplied `cand-fed11b2d-ferroscript` with seven score and seven compilation samples. Four times the string-append input took 3.9873× the work. 0 of 54 comparisons failed.

| Program | compile_seconds | compile_instructions | wasm_bytes | compile_page_faults | compile_peak_rss_kib | instructions | score | run_peak_rss_kib |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| minimal | -0.63% | -0.44% | -0.06% | +1.21% | +0.29% | — | — | — |
| raytrace | +0.93% | -0.38% | -0.05% | -0.26% | -0.44% | +0.01% | -0.72% | -2.26% |
| richards | +0.64% | -0.39% | -0.05% | -0.34% | +0.26% | -0.00% | +0.22% | +4.51% |
| navier-stokes | -1.64% | -0.39% | -0.05% | +0.70% | -0.02% | -0.00% | +2.18% | -0.17% |
| deltablue | -3.11% | -0.37% | -0.05% | -1.81% | -0.79% | -0.03% | +1.54% | -0.16% |
| splay | +0.34% | -0.39% | -0.07% | +0.01% | +0.10% | +1.38% | -1.45% | -0.16% |
| crypto | +1.49% | -0.32% | -0.05% | -0.21% | -0.16% | +0.02% | -0.22% | +0.49% |

## Append costs after integrating the own-property queries

The integration parent is `d7e54c62`. Its query sites validate an enumerated name’s original slot against the receiver’s live layout. The merge kept that guard and the compact object builder. The body of the shared addition entry at `6ace48ab` checked whether both strings were short, flat heap values before entering the established concatenation routine. Every nonmatching pair paid an extra dispatch and repeated some type or length tests. Removing that guard restored the direct entry, including the owner’s spare-capacity check. This change adds no site state, cache, allocation or root. A join of two separate flat heap strings again uses the ordinary copy routine.

An ablation in the merged tree measured the Zoo gate’s fixed Splay driver, subtracting its zero-iteration setup. With three warm samples on CPU 12 it used 666,424,549 instructions at `fed11b2d`, 675,636,992 at the previous object-build head, 665,314,420 at the integration parent and 658,077,096 after removing just the guard on the merged branch. With the final changes the same driver used 648,865,289 instructions, down 2.63% against fed11b2d and 2.47% against d7e54c62. The zero-work run includes the initial 8,000 nodes. Splay’s timed workload builds each leaf string by appending a numeric tag’s string and a literal suffix.

The remaining sweep differences had other causes. The earlier fast path for a one-unit Latin-1 literal adjacent to an integer handled up to three digits. Longer keys still paid its test before taking the full character-copy path. The builder now uses the established signed magnitude and digit count to write the literal and digits into the final backing once. It follows the existing spare-capacity rule in both operand orders. Padding with a single code unit now uses one decoded value for both output width and filling. A string iterator can also return the single unit it already inspected for surrogate pairing. A valid pair still goes through the two-unit slice, and a complete one-unit input can be returned directly.

Width classification reads full groups of four UTF-16 units and ends with a four-unit load ending exactly at the literal boundary. The last group may overlap the preceding one because width depends on the bitwise union of the units. With fewer than four units the original scalar loads handle even a literal at the end of a Wasm memory page. This removes the separate per-unit tail from the two-literal join.

Literal searches select the storage representation once for the still-unverified suffix. Two literal ranges compare UTF-16 in linear memory. A flat byte or wide array compares at the actual view offset, and a rope can use the original code-unit reader. Case mapping and indexed methods can bypass nullish coercion checks once the operand is known to be a primitive string.

At the existing append decision the concatenator now takes the left length from the representation it just selected. When an owner has room for a literal suffix of up to four Latin-1 units, it reads each unit once, validates width before the first store, then passes ownership to the new string. A retained reference to the left prefix continues to expose the same units. Case conversion of a static literal can map its newly allocated byte copy in place. Existing strings and views keep their immutable backing, and non-Latin-1 or length-changing mappings use the full converter. Trimming checks ordinary ASCII before the remaining whitespace ranges.

For split, a literal separator can skip object protocol dispatch, and pieces of an already flattened byte string go straight to substring extraction. The common string search predicates likewise recognize a primitive needle before testing the RegExp protocol. Safe nondecimal integers write digits to their final ASCII array. The multi-argument fromCharCode collects its output width during the required left-to-right argument conversions and skips a second scan. None of these paths adds a cache or keeps a realm or an input string alive.

### Why same-reference equality cost 82 instructions

The measured callback accepts two arbitrary JS values. On the dynamic string path, `strict_equal` first tests the left operand for an immediate small integer, an Object and a boxed Number. None matches. It then checks and narrows the left and right operands to the GC String type. Only then does `ref.eq` decide equality and the function returns an i31 Boolean. A boxed Number needs numeric comparison even when its references match, since NaN compares unequal to itself. Differently represented strings and equal BigInts also have value semantics. In the prior raw Wasm probes, the direct reference operation took five instructions including the loop, the typed string equality entry took 28 and generic strict equality took 77. The promoted JS callback measured 82 above its matched control. Hashing, reading code units and flattening are all bypassed on this identity hit.

### Linked Browser workloads

User-mode instructions per iteration above each build’s own control. Threshold 2 promotes the callback. Threshold inf leaves it interpreted. The integration-parent column comes from its published run in docs/own-property-queries.md. Both class fixtures run independently of the own-query setting.

| Loop | Previous / integration / merged promoted | Previous / integration / merged interpreter |
| --- | --- | --- |
| factory-10 | 8,760 / 7,298 / 5,910 | 19,161 / 19,609 / 16,809 |
| factory-no-own | 3,394 / 5,119 / 3,394 | 11,624 / 15,169 / 11,674 |
| redux-10 | 8,707 / 7,250 / 5,857 | 18,428 / 18,765 / 15,852 |
| redux-no-own | 3,332 / 5,056 / 3,332 | 10,983 / 14,497 / 11,037 |
| update-5 | 1,539 / 1,666 / 1,539 | 4,760 / 4,767 / 4,776 |
| changed-5 | 2,826 / 2,944 / 2,826 | 7,747 / 7,865 / 7,779 |

<details>
<summary>Factory operations on the merged head</summary>

| Operation | factory promoted / interpreted | redux promoted / interpreted |
| --- | --- | --- |
| Call and inputs | 146 / 2,226 | 146 / 2,230 |
| Allocate props | 74 / 174 | 74 / 174 |
| Coerce key and read ref | 708 / 1,452 | 708 / 1,452 |
| Enumerate input | 282 / 1,961 | 282 / 1,572 |
| Test own input | 1,282 / 3,356 | 1,282 / 3,188 |
| Test reserved name | 1,382 / 2,533 | 1,382 / 2,365 |
| Read values | 239 / 870 | 239 / 855 |
| Add values | 600 / 1,071 | 600 / 945 |
| Enumerate defaults | 352 / 1,226 | 405 / 1,207 |
| Check, read and add default | 543 / 1,076 | 432 / 1,000 |
| Build element | 302 / 864 | 307 / 864 |

</details>

<details>
<summary>Class-update operations on the merged head</summary>

| Operation | update promoted / interpreted | changed promoted / interpreted |
| --- | --- | --- |
| Call and select inputs | 371 / 2,594 | 437 / 2,712 |
| Load fields | 242 / 399 | 242 / 399 |
| Store previous props and state | 104 / 342 | 104 / 342 |
| Test lifecycle methods | 472 / 776 | 720 / 1,185 |
| Conditional callback | 183 / 313 | 1,117 / 2,789 |
| Update instance fields | 167 / 352 | 206 / 352 |

</details>

The separate linked Browser probe joins two flat heap strings. Dropping its dedicated entry guard changed the cost from 414 / 1,205 to 719 / 1,517 promoted / interpreted instructions over its operand control. The earlier fed11b2d run measured 738 / 1,532. This probe and the sweep’s two-literal join use different operand representations.

### String sweep

Each column gives instructions per operation at fed11b2d, at the previous object-build head and at the merged head. The repository sweep runs the operation and a matched control at the full iteration count and at zero, warms each native cache and subtracts the control. CPU 12 was pinned throughout. All output digests matched.

<details>
<summary>All 85 string rows</summary>

| Sweep row | Native before → previous → merged | Interpreter before → previous → merged |
| --- | --- | --- |
| string.charAt/ascii | 142.1 → 141.8 → 142.0 | 864.0 → 859.9 → 857.1 |
| string.charCodeAt/ascii | 139.9 → 139.9 → 139.9 | 830.1 → 826.0 → 823.2 |
| string.codePointAt/ascii | 168.0 → 168.1 → 168.1 | 844.1 → 839.9 → 837.1 |
| string.at/ascii | 577.9 → 578.2 → 571.1 | 866.2 → 862.1 → 859.1 |
| string.index/ascii | 210.9 → 210.8 → 211.3 | 400.0 → 398.1 → 399.0 |
| string.indexOf/ascii | 1,202.3 → 1,202.1 → 1,080.0 | 1,821.3 → 1,819.3 → 1,693.2 |
| string.lastIndexOf/ascii | 839.9 → 840.0 → 818.2 | 1,173.3 → 1,171.1 → 1,152.2 |
| string.includes/ascii | 1,010.9 → 1,011.0 → 901.0 | 1,715.3 → 1,713.2 → 1,552.1 |
| string.slice/ascii | 537.6 → 537.5 → 537.6 | 1,309.7 → 1,305.8 → 1,302.8 |
| string.substring/ascii | 534.4 → 534.6 → 534.6 | 1,300.9 → 1,297.0 → 1,293.9 |
| string.substr/ascii | 1,074.8 → 1,074.5 → 1,067.7 | 1,407.7 → 1,404.0 → 1,401.0 |
| string.split-string/ascii | 5,295.0 → 5,295.2 → 4,882.1 | 5,632.4 → 5,630.3 → 5,220.3 |
| string.replace-string/ascii | 2,344.8 → 2,344.6 → 2,329.7 | 2,777.3 → 2,775.3 → 2,763.3 |
| string.replaceAll-string/ascii | 7,355.0 → 7,355.1 → 7,235.3 | 7,787.7 → 7,785.7 → 7,668.6 |
| string.toUpperCase/ascii | 2,785.0 → 2,785.1 → 2,433.6 | 2,963.5 → 2,961.3 → 2,614.8 |
| string.toLowerCase/ascii | 3,159.9 → 3,159.8 → 2,882.7 | 3,338.3 → 3,336.2 → 3,063.8 |
| string.iterate/ascii | 36,788.0 → 36,787.0 → 35,154.4 | 58,288.0 → 58,203.2 → 56,786.0 |
| string.length/ascii | 122.9 → 123.1 → 123.0 | 238.0 → 237.0 → 237.0 |
| string.concat-method/ascii | 2,465.3 → 2,424.1 → 2,372.4 | 2,811.4 → 2,766.9 → 2,719.1 |
| string.normalize-NFC/ascii | 994.0 → 993.7 → 986.2 | 1,170.3 → 1,168.9 → 1,166.3 |
| string.charAt/twobyte | 162.4 → 162.5 → 162.4 | 884.8 → 880.6 → 877.4 |
| string.charCodeAt/twobyte | 140.1 → 139.9 → 140.2 | 830.1 → 825.9 → 822.9 |
| string.codePointAt/twobyte | 167.9 → 168.1 → 168.0 | 844.0 → 839.9 → 837.2 |
| string.at/twobyte | 598.4 → 598.5 → 591.5 | 886.6 → 882.5 → 879.6 |
| string.index/twobyte | 231.5 → 231.5 → 231.6 | 420.5 → 418.6 → 419.5 |
| string.indexOf/twobyte | 893.9 → 893.9 → 888.0 | 1,513.2 → 1,511.2 → 1,501.1 |
| string.lastIndexOf/twobyte | 597.0 → 597.1 → 575.0 | 930.3 → 927.9 → 909.3 |
| string.includes/twobyte | 732.9 → 733.1 → 733.2 | 1,437.1 → 1,435.3 → 1,384.2 |
| string.slice/twobyte | 716.4 → 716.4 → 716.6 | 1,488.7 → 1,484.9 → 1,481.6 |
| string.substring/twobyte | 713.4 → 713.3 → 713.4 | 1,479.8 → 1,475.8 → 1,472.6 |
| string.substr/twobyte | 1,253.7 → 1,253.6 → 1,246.4 | 1,586.7 → 1,582.7 → 1,579.7 |
| string.split-string/twobyte | 4,617.0 → 4,617.0 → 4,521.0 | 4,953.6 → 4,951.6 → 4,858.4 |
| string.replace-string/twobyte | 2,460.6 → 2,460.3 → 2,445.5 | 2,895.4 → 2,893.7 → 2,881.7 |
| string.replaceAll-string/twobyte | 3,555.0 → 3,554.9 → 3,525.0 | 3,987.7 → 3,985.7 → 3,958.7 |
| string.toUpperCase/twobyte | 15,217.6 → 15,217.5 → 15,107.8 | 15,395.8 → 15,393.6 → 15,288.8 |
| string.toLowerCase/twobyte | 15,692.5 → 15,692.4 → 15,582.6 | 15,870.8 → 15,868.8 → 15,763.8 |
| string.iterate/twobyte | 29,410.5 → 29,411.8 → 28,157.1 | 45,971.2 → 45,907.3 → 44,818.8 |
| string.length/twobyte | 122.9 → 123.1 → 122.9 | 238.1 → 237.0 → 236.8 |
| string.concat-method/twobyte | 2,391.9 → 2,350.8 → 2,338.5 | 2,735.2 → 2,691.0 → 2,683.1 |
| string.normalize-NFC/twobyte | 7,882.5 → 7,881.9 → 7,875.0 | 8,058.5 → 8,056.8 → 8,054.9 |
| string.startsWith | 392.0 → 392.0 → 282.1 | 1,095.3 → 1,093.3 → 932.2 |
| string.endsWith | 397.0 → 397.1 → 287.0 | 1,095.2 → 1,093.1 → 932.0 |
| string.trim | 1,343.1 → 1,343.1 → 1,168.4 | 1,521.4 → 1,519.5 → 1,349.4 |
| string.trimStart | 1,107.2 → 1,107.3 → 1,029.2 | 1,285.3 → 1,283.4 → 1,210.4 |
| string.trimEnd | 1,118.4 → 1,118.4 → 1,043.1 | 1,296.3 → 1,294.4 → 1,224.3 |
| string.padStart | 1,025.1 → 1,056.7 → 1,000.9 | 1,476.6 → 1,505.2 → 1,452.1 |
| string.padEnd | 1,023.8 → 1,055.5 → 999.6 | 1,475.6 → 1,504.0 → 1,451.2 |
| string.repeat | 1,097.2 → 1,096.9 → 1,094.8 | 1,503.8 → 1,501.6 → 1,501.8 |
| string.localeCompare | 11,554.6 → 10,393.3 → 10,399.4 | 11,882.5 → 10,717.8 → 10,726.5 |
| string.fromCharCode | 365.9 → 366.0 → 365.9 | 883.2 → 880.0 → 882.9 |
| string.fromCharCode-3 | 919.5 → 919.7 → 903.5 | 1,417.8 → 1,415.8 → 1,403.7 |
| string.fromCodePoint | 825.5 → 825.4 → 824.6 | 1,168.8 → 1,165.9 → 1,167.7 |
| string.raw | 3,073.9 → 3,032.5 → 3,014.6 | 3,546.5 → 3,502.0 → 3,487.1 |
| string.template-2 | 1,388.3 → 1,347.2 → 1,332.2 | 2,481.1 → 2,556.3 → 2,416.2 |
| string.template-accumulate | 1,765.7 → 1,699.4 → 1,612.0 | 2,253.1 → 2,327.1 → 2,120.1 |
| string.plus-accumulate | 1,489.7 → 1,581.9 → 1,391.0 | 1,822.2 → 1,914.4 → 1,726.8 |
| string.concat-plus-2 | 732.1 → 765.0 → 713.2 | 741.5 → 774.2 → 723.1 |
| string.concat-plus-number | 623.5 → 639.8 → 543.0 | 712.3 → 728.5 → 632.4 |
| string.append-char-loop | 333.1 → 369.3 → 325.0 | 481.4 → 516.5 → 473.9 |
| string.compare-lt | 430.5 → 430.5 → 430.5 | 759.7 → 758.4 → 759.4 |
| string.equal-computed | 297.1 → 243.7 → 244.0 | 395.0 → 301.9 → 303.0 |
| string.equal-literals | 156.0 → 40.1 → 39.9 | 246.6 → 108.5 → 109.6 |
| string.long-indexOf/10k | 2,151.4 → 2,200.5 → 2,041.8 | 2,778.3 → 2,726.1 → 2,561.7 |
| string.long-slice/10k | 357.4 → 356.9 → 357.6 | 1,134.1 → 1,132.7 → 1,127.7 |
| string.long-split/1k | 96,988.7 → 96,931.6 → 88,882.4 | 97,603.6 → 97,603.2 → 89,544.3 |
| string.long-toUpperCase/1k | 32,352.2 → 32,355.2 → 25,388.6 | 32,538.9 → 32,537.0 → 25,576.6 |
| string.long-concat/1k | 1,383.7 → 1,420.9 → 1,363.7 | 1,394.0 → 1,433.6 → 1,377.2 |
| string.String-ctor-number | 566.8 → 525.8 → 525.8 | 881.9 → 839.9 → 741.8 |
| string.number-plus-empty | 428.9 → 328.6 → 328.7 | 429.1 → 328.6 → 328.7 |
| string.number-toString | 837.8 → 835.6 → 831.6 | 993.3 → 988.9 → 990.0 |
| string.number-toString-16 | 960.7 → 960.4 → 914.7 | 1,258.9 → 1,256.6 → 1,213.8 |
| string.number-toString-2 | 1,454.3 → 1,454.5 → 1,306.0 | 1,752.4 → 1,750.4 → 1,605.2 |
| string.float-toString | 2,256.2 → 2,252.7 → 2,252.8 | 2,519.4 → 2,515.2 → 2,416.9 |
| string.toFixed | 1,679.5 → 1,679.3 → 1,668.3 | 1,995.4 → 1,992.4 → 1,984.3 |
| string.toPrecision | 1,503.5 → 1,503.6 → 1,492.8 | 1,819.4 → 1,816.6 → 1,808.6 |
| string.toExponential | 1,523.2 → 1,523.1 → 1,512.2 | 1,838.9 → 1,835.9 → 1,828.1 |
| string.unary-plus | 456.4 → 456.6 → 456.4 | 479.3 → 479.6 → 479.6 |
| string.Number-ctor | 695.5 → 695.5 → 695.5 | 1,047.6 → 1,046.6 → 948.5 |
| string.parseInt | 809.7 → 809.6 → 783.8 | 1,162.0 → 1,160.7 → 1,036.6 |
| string.parseInt-radix16 | 661.5 → 661.5 → 635.5 | 1,075.1 → 1,074.1 → 950.4 |
| string.parseFloat | 1,052.9 → 1,052.7 → 1,028.9 | 1,405.0 → 1,404.0 → 1,281.8 |
| string.Number.parseFloat | 1,310.9 → 1,310.7 → 1,286.8 | 1,691.0 → 1,688.0 → 1,666.7 |
| string.encodeURIComponent | 2,671.6 → 2,671.3 → 2,671.5 | 2,953.5 → 2,952.7 → 2,900.3 |
| string.decodeURIComponent | 3,037.5 → 3,037.6 → 3,037.6 | 3,319.6 → 3,318.6 → 3,266.4 |
| string.escape-html-chain | 8,226.1 → 8,226.3 → 7,872.3 | 9,734.5 → 9,723.5 → 9,381.6 |

</details>

Against fed11b2d the largest positive differences in the full sweep were 0.37 instruction per operation (native) and 0.23 instruction per operation (interpreted). The displayed tenths come from four process counters per measurement. Small positive differences are included in the table.

Initial increases of at least 0.2 instructions were measured again in five alternating pairs. The table gives the two medians, their difference and the range of paired differences. All counters are user instructions per operation.

| Row | Tier | fed11b2d median | Merged median | Difference | Paired range |
| --- | --- | --- | --- | --- | --- |
| string.index/ascii | ferro | 210.99 | 210.95 | -0.03 | -0.21 to +0.29 |
| string.includes/twobyte | ferro | 733.05 | 732.91 | -0.13 | -0.42 to +0.11 |
| string.long-slice/10k | ferro | 356.91 | 356.90 | -0.01 | -0.78 to +1.01 |
| string.unary-plus | interp | 479.52 | 479.57 | +0.05 | -0.08 to +0.26 |

All four paired difference ranges include zero. The largest positive repeat median was 0.05 instruction for interpreted unary plus. The 85-row sweep found no measurable regression in either tier.

### Applications against d7e54c62

The paired workload sources and digests matched in all 32 comparisons. The figures subtract the zero-work execution and use the median of three warm samples per workload. The geometric means changed by -0.681% (native), -1.009% (interpreter).

| Workload | Native instructions | Interpreter instructions | Linked Wasm bytes |
| --- | --- | --- | --- |
| app-async | 8,503,931,344 → 8,525,267,069 (+0.251%) | 15,692,939,945 → 15,735,855,817 (+0.273%) | 122,678 → 122,522 |
| app-classes | 9,318,429,113 → 9,262,308,416 (-0.602%) | 22,250,844,466 → 22,207,943,062 (-0.193%) | 116,610 → 116,592 |
| app-eventloop | 4,804,976,418 → 4,817,232,188 (+0.255%) | 14,325,564,795 → 14,275,249,433 (-0.351%) | 92,437 → 92,248 |
| app-functional | 11,453,010,329 → 11,273,942,919 (-1.563%) | 35,277,609,695 → 34,822,666,073 (-1.290%) | 88,258 → 88,161 |
| app-generators | 45,256,441,847 → 44,991,498,757 (-0.585%) | 49,710,317,704 → 49,424,456,946 (-0.575%) | 144,762 → 144,527 |
| app-json | 16,515,039,012 → 16,279,249,920 (-1.428%) | 22,888,713,106 → 21,597,018,091 (-5.643%) | 63,552 → 63,455 |
| app-mapset | 7,753,726,567 → 7,707,088,680 (-0.601%) | 19,570,588,840 → 19,488,037,637 (-0.422%) | 80,236 → 80,195 |
| app-number | 11,483,144,118 → 11,462,740,610 (-0.178%) | 35,409,533,320 → 35,394,897,885 (-0.041%) | 64,277 → 64,204 |
| app-objects | 8,912,569,254 → 8,866,943,027 (-0.512%) | 17,964,766,888 → 17,579,244,445 (-2.146%) | 64,337 → 64,053 |
| app-proxy | 15,671,972,611 → 15,494,571,867 (-1.132%) | 31,743,060,841 → 31,575,006,456 (-0.529%) | 60,353 → 60,209 |
| app-templating | 7,908,488,459 → 7,745,199,389 (-2.065%) | 15,449,187,111 → 15,174,796,634 (-1.776%) | 81,354 → 81,167 |
| app-text | 7,429,572,829 → 7,382,044,522 (-0.640%) | 14,428,987,932 → 14,367,108,486 (-0.429%) | 72,714 → 69,800 |
| app-typedarray | 12,968,895,292 → 12,968,905,024 (+0.000%) | 35,420,107,665 → 35,427,571,158 (+0.021%) | 75,701 → 75,551 |
| app-vdom | 7,664,639,312 → 7,508,456,483 (-2.038%) | 22,041,156,280 → 21,354,028,102 (-3.117%) | 110,951 → 109,976 |
| zoo-richards | 7,267,250,700 → 7,267,243,007 (-0.000%) | 22,996,298,214 → 23,020,851,328 (+0.107%) | 91,151 → 91,098 |
| zoo-deltablue | 9,424,511,129 → 9,422,855,067 (-0.018%) | 30,457,031,355 → 30,503,452,121 (+0.152%) | 116,108 → 116,050 |

The largest increases were 0.255% on native app-eventloop and 0.273% on interpreter app-async. All 32 measurements met the 0.3% limit and all 16 linked units shrank.

### Verification

| Check | Result |
| --- | --- |
| JavaScript regression suite | Passed — 1846 passed, 0 failed |
| Library | Passed — 724 passed, 0 failed, 52 ignored |
| CLI | Passed — 29 passed, 0 failed, 0 ignored |
| Encoded corpus at threshold 2 | Passed — threshold=2 cases=1846 interpreter_entries=133048 compilations=9932 failures=0 |
| Encoded interpreter-only corpus | Passed — threshold=4294967295 cases=1846 interpreter_entries=26827491 compilations=0 failures=0 |
| Agent worktree check | Passed |
| Vendor replay | Passed |
| Zoo gate | Passed |

The gate reference was `cand-d7e54c62-ferroscript`. 0 of 54 comparisons failed. Four times the append input used 3.9850 times the instructions.

| Workload | instructions | score | compile_seconds | compile_instructions | wasm_bytes | compile_page_faults | compile_peak_rss_kib | run_peak_rss_kib |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| minimal | — | — | -2.69% | -0.41% | -0.03% | -0.01% | +0.33% | — |
| raytrace | -0.00% | -1.69% | -2.18% | -0.33% | -0.03% | +0.02% | -0.22% | +1.31% |
| richards | -0.00% | -2.44% | -1.61% | -0.37% | -0.03% | +0.26% | -0.21% | +0.03% |
| navier-stokes | +0.00% | +0.84% | -3.11% | -0.34% | -0.03% | +0.29% | -0.00% | -0.09% |
| deltablue | -0.02% | +0.12% | -4.87% | -0.35% | -0.03% | -0.07% | -0.17% | +0.68% |
| splay | -2.47% | -1.28% | -1.18% | -0.37% | -0.04% | -0.06% | -0.49% | +0.04% |
| crypto | -0.01% | +0.31% | -1.99% | -0.32% | -0.03% | -0.13% | -0.28% | -3.06% |

## Class update retest with matched heaps

The promoted class prefix cost 242 instructions on both `fed11b2d` and `d7e54c62`. The earlier integration comparison mixed the release benchmark (`FERROSCRIPT_BRAND_RELEASE=1`, 8 MiB initial GC heap) and the retirement probe (`FERROSCRIPT_RETIRE_PROBE_FULL_ENGINE=1`, 1 MiB). Replaying the **same query test binary** under those settings gave 1,563 and 1,666 instructions above control for the steady update, and 2,841 and 2,944 for changed props. Both settings enable the same compiler inlining.

The four additional declarations allocate an eight-element entries array and a Scope in promoted code. Each initializer uses the named read site's existing `fs_unit_read_at` and writes the result to the entries array. All 15 promoted update bodies across the two historical revisions matched after normalizing unit addresses and binding IDs. In the retirement configuration the heap had grown to 2 MiB by the time the class rows ran. The zero-, one- and two-field reductions had zero collections in all three timed batches. Three and four fields each had one collection per 8,192 iterations, as did both complete class updates. The release heap stayed at 8 MiB with zero collections in those batches. This accounts for the apparent change without altering a property guard.

Set `FERROSCRIPT_JSX_PREFIXES=1` on the ignored `jsx_loop_costs` test for successive one-, two- and three-field bodies. Subtract adjacent rows, starting with `update-0` and ending at `update-1` (four fields). These differences include initializing each binding. The first one includes creating the lexical environment. `FERROSCRIPT_JSX_COLLECTIONS=1` records GC count and heap capacity around each timed entry. The whole-loop figures subtract the same run's driver.

The integrated column includes the call and object-construction changes in `40042430`. The four promoted field costs are identical on all three builds.

| Matched 8 MiB heap, instructions per iteration | `fed11b2d` promoted / tier 0 | `d7e54c62` promoted / tier 0 | Integrated two-table dispatch promoted / tier 0 |
|---|---:|---:|---:|
| Read node.instance | 89 / 91 | 89 / 90 | 89 / 91 |
| Read node.previous | 51 / 104 | 51 / 103 | 51 / 104 |
| Read node.state | 50 / 104 | 50 / 103 | 50 / 104 |
| Read type.contextType | 52 / 104 | 52 / 103 | 52 / 104 |
| All four reads | 242 / 403 | 242 / 399 | 242 / 403 |
| Steady class update | 1,563 / 4,773 | 1,563 / 4,767 | 1,539 / 4,636 |
| Changed-props class update | 2,841 / 7,774 | 2,841 / 7,764 | 2,826 / 7,492 |
| React factory | 9,855 / 21,613 | 7,005 / 19,214 | 5,910 / 16,746 |
| Redux factory | 9,802 / 20,992 | 6,952 / 18,367 | 5,857 / 15,773 |
