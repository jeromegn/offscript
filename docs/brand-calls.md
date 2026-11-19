# Collection calls and receiver brands

Binding a collection method now records its intrinsic and arity once.
In a linked Browser realm, a captured `Reflect.apply` adds 29 native
instructions to a WeakMap overwrite and a no-prefix bound setter adds
51. The overwrite itself takes 317 over the loop control. Reading
`map.get` as a standalone expression costs 253 native instructions over
control. The entire integer lookup costs 394 on a hit.

The Browser measurement uses an ordinary wrapper with five own data
properties, objects with an element-specific prototype, a captured WeakMap
method installed as an own property, and a separate class with a private
field. Each loop calls a JS callback and keeps its result. No DOM or host
binding runs in the measured interval. The engine-only fixture runs eager
native code and interpreter-only code in the same kind of linked child
realm. The embedder's default tier can promote during the loop and its
page driver differs, so compare the changes within each fixture.

Set `FERROSCRIPT_BRAND_RELEASE=1` and run
`scripts/agent-cargo.sh test --lib -- brand_call_costs --ignored --nocapture`
in separate processes with an unset tier threshold and with
`FERROSCRIPT_TIER_THRESHOLD=inf`. The reported runs were pinned to CPU 12 with `FERROSCRIPT_AGENT_CPUS=12`.
All three use the release engine's inlining configuration. The native loop and callbacks use full Cranelift compilation.
Setting the tier threshold to `2` instead enables a background compiler
and waits for pending installations between batches. That mode used two
warm-up batches and installed 41 promotions on each build. Omitting the release setting selects the development
fixture's quick compiler. The fixture reports the median of three
8,192-call measurements. Eager and interpreter-only runs use one warm-up. Preparation allocates the new
keys and collections outside the counter. Fresh insertion includes the
first key table, its backing and its publication to the collector. An
overwrite uses a previously inserted key. Numeric misses read from an
equally populated map of negative keys. The additional static public-field
reader measures the second JS call in the embedder's private-field rows.

## Where the instructions go

* The call obtains the method before evaluating arguments. A named read uses
  the site's scalar slot hint. The runtime checks the receiver shape and the recorded holder,
  or takes the ordinary lookup. It reads the current data property.
  On a linked call to `fn.call` or `fn.apply`, the runtime can use the slot
  hint on the running realm's Function prototype. It checks that the
  receiver has no shadowing property, reads its actual prototype, validates
  the hinted key, and requires a data descriptor. A getter or a different
  realm's prototype takes ordinary lookup. All hints are integers.
* The native name-based helpers check the function's code index and the
  receiver's internal slot. A captured method has no reliable source name.
  The small-call dispatcher checks the actual function's immutable code
  index and argument count. The selected method checks Map versus Set and
  WeakMap versus WeakSet before touching the table. Invalid receivers and
  invalid weak keys go through the original callable, which owns its errors.
* Map's entries are insertion-ordered pairs. A tiny map can return its first
  identical key directly. Indexed maps have a bucket head and a chain of
  entry indices. Collisions require additional reads. A numeric integral
  key takes a short hash path. An ordinary object reuses the low 29 bits of
  its existing property map's identity word, preserving all flags. Other
  key kinds follow the existing SameValueZero rules. An overwrite needs no
  canonical key for iteration. Insertions canonicalize negative zero.
  Hashing an ordinary object for the first time assigns the next agent-local
  identity and writes it into the object's own property-map header. A warm
  key needs that word and the integer mixer. Rehashing a large collection
  reads those same identities. An indexed hit reads the bucket head in the
  index array and the adjacent key/value pair in the entries array, plus
  the key payload when equality requires it. A collision reads another
  chain index. The instruction measurements below include those loads.
* A WeakMap starts with a collection record. Its first insertion acquires
  a scalar slot and sentinel. A previously used object key leads to its
  WeakTable through its cold-state field. The probe hashes the collection
  slot and compares the stored owner by reference. Reads of absent keys
  allocate nothing. An overwrite writes the value into the same GC array.
  The owner/value bucket occupies eight contiguous bytes. Looking up a
  collection by slot does not assign its key a Map identity hash. Resize
  and first publication keep using the ephemeron collector.
* Both emitters recognize a static `.apply` or an identifier named `apply`
  whose last argument is a dense one- or two-element array. The genuine
  adapter is tested by identity after lookup. A differently named alias
  keeps the general call. Native tail and suspending sites also keep
  their existing lowering. Element expressions execute once, left to right. A recognized collection method uses its guarded entry. With a
  source-defined target and a same-realm adapter, the explicit-this call
  frontend receives the element values directly. It keeps one call-depth
  level for the adapter and enters the target's realm as usual. On a miss
  the evaluated values form an ordinary Array in the caller's realm. The
  original call handles replaced methods and observable array-like
  conversion. Holes and spreads keep the general path. Function.prototype.call
  can use the same explicit-this forwarding for one or two arguments.
  Binding a collection method with no prefix selects a dedicated scalar
  entry once. The bound function carries the selector and arity in its
  existing native dispatch word. A matching call loads the saved target
  and receiver and forwards the scalar operands. The ordinary bound entry
  continues to handle user-defined functions. Other arities, bound
  prefixes and construction use the existing forwarding protocol.
* Private names already resolve to descriptor slots at class definition.
  Class evaluation creates a distinct lexical environment, even for the same
  class expression evaluated twice. A private read locates that environment,
  matches a brand record on the receiver, and reads the descriptor's storage
  slot and initialization state. The common instance-field path checks
  the first brand. For classes with only instance private elements, class
  evaluation assigns descriptor and instance slots in the same order.
  A field read checks its initialized state. A brand test checks whether
  the element has been installed, including methods and accessors. Mixed
  static/instance layouts and additional brands retain the general path.
* A literal string key can use its compact shape slot. A Symbol is identified
  by reference and can share a description with many others. Ordinary objects
  already store symbol descriptors in their cold state. The computed read
  scans the occupied slots and returns a matching data value directly.
  A getter or proxy trap on the chain observes the original receiver.

The ignored `brand_call_components` test imports the runtime's own Wasm
functions into a counted Wasm loop in the first Browser realm.
The component figures include loop and cross-instance call overhead. Some components call others, so they cannot
be added to reconstruct a JS loop total.

## Linked Browser results

User-mode retired instructions per operation, including loop and callback.
The reference is `95b48a8d`. Each pair uses identical fixture code, including
the control, receiver setup and miss keys. The absolute values in the
embedder's `b86a1003` report include its page driver. These runs isolate
the same operations inside Ferroscript.

| Operation | Native before | Native after | Interpreter before | Interpreter after | Promoted before | Promoted after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Loop and callback | 246 | 246 | 1,535 | 1,535 | 246 | 246 |
| Own string data property | 327 | 327 | 2,152 | 2,150 | 304 | 304 |
| Own Symbol data property | 667 | 413 | 2,588 | 2,331 | 667 | 413 |
| Preallocated object by index | 373 | 373 | 2,277 | 2,276 | 373 | 373 |
| Captured object only | 265 | 265 | 2,068 | 2,066 | 265 | 265 |
| Captured Symbol only | 265 | 265 | 2,068 | 2,066 | 265 | 265 |
| Read map.get without calling | 499 | 499 | 2,324 | 2,322 | 515 | 515 |
| Map.get, integer hit | 677 | 640 | 3,049 | 2,884 | 692 | 655 |
| Map.get, integer miss | 753 | 648 | 3,116 | 2,885 | 768 | 663 |
| Map.has, hit | 714 | 666 | 3,051 | 2,906 | 703 | 655 |
| Map.has, miss | 797 | 681 | 3,133 | 2,921 | 786 | 670 |
| Map.get, object hit (one key) | 795 | 534 | 3,204 | 2,814 | 811 | 550 |
| Map.set, fresh index and indexed object | 1,309 | 1,230 | 3,861 | 3,661 | 1,322 | 1,243 |
| Map.set, overwrite | 765 | 695 | 3,225 | 3,032 | 778 | 708 |
| WeakMap.set, fresh object | 1,577 | 1,396 | 3,980 | 3,863 | 1,590 | 1,409 |
| WeakMap.set, overwrite | 864 | 563 | 3,176 | 2,938 | 877 | 576 |
| Captured own WeakMap.get, hit | 772 | 520 | 3,121 | 2,909 | 788 | 536 |
| Captured own WeakMap.has, hit | 803 | 545 | 3,117 | 2,933 | 796 | 538 |
| Captured own WeakMap.get, miss | 722 | 473 | 3,064 | 2,855 | 738 | 489 |
| Captured own WeakMap.has, miss | 758 | 503 | 3,072 | 2,891 | 751 | 496 |
| Reflect.apply, get hit | 1,256 | 556 | 3,839 | 2,843 | 1,256 | 556 |
| Reflect.apply, has hit | 1,255 | 581 | 3,835 | 2,867 | 1,255 | 581 |
| Reflect.apply, fresh set | 2,144 | 1,427 | 4,992 | 3,891 | 2,144 | 1,427 |
| Reflect.apply, overwrite | 1,431 | 592 | 4,175 | 2,966 | 1,431 | 592 |
| Bound set, fresh object | 1,609 | 1,447 | 3,940 | 3,806 | 1,609 | 1,447 |
| Bound set, overwrite | 896 | 614 | 3,136 | 2,881 | 896 | 614 |
| Static method, private brand test | 885 | 755 | 3,541 | 3,420 | 910 | 794 |
| Static method, private field read | 1,046 | 921 | 3,558 | 3,442 | 1,059 | 948 |
| Static method, public field read | 752 | 752 | 3,279 | 3,274 | 745 | 745 |
| String property on symbol receiver | 327 | 327 | 2,152 | 2,150 | 304 | 304 |
| Two-element literal only | 363 | 363 | 2,588 | 2,588 | 363 | 363 |
| set.call(map, key, value) | 1,650 | 843 | 3,925 | 3,399 | 1,660 | 853 |
| set.apply(map, [key, value]) | 2,070 | 874 | 4,700 | 3,124 | 2,080 | 880 |
| Uncaptured Reflect.apply overwrite | 1,512 | 676 | 4,245 | 3,037 | 1,474 | 632 |
| Ordinary JS target, direct | 404 | 404 | 2,581 | 2,577 | 404 | 404 |
| Ordinary JS target, bound | 592 | 592 | 3,613 | 3,642 | 915 | 915 |
| Ordinary JS target, call | 1,344 | 784 | 4,400 | 3,875 | 1,354 | 794 |
| Ordinary JS target, Reflect.apply | 1,251 | 636 | 4,444 | 3,779 | 1,213 | 592 |
| Ordinary JS target, Function.prototype.apply | 1,766 | 834 | 5,051 | 3,866 | 1,776 | 840 |
| Own Symbol in slot eight | 765 | 511 | 2,686 | 2,429 | 765 | 511 |

### Budgets

| Comparison | Native added instructions | Interpreter added instructions | Promoted added instructions | Native budget |
| --- | ---: | ---: | ---: | ---: |
| Map.get hit | 394 | 1,349 | 409 | 250 |
| Map.get miss | 402 | 1,350 | 417 | 250 |
| Map.has hit | 420 | 1,371 | 409 | 250 |
| Map.has miss | 435 | 1,386 | 424 | 250 |
| Map.set existing | 449 | 1,497 | 462 | 300 |
| WeakMap.get hit | 274 | 1,374 | 290 | 250 |
| WeakMap.get miss | 227 | 1,320 | 243 | 250 |
| WeakMap.has hit | 299 | 1,398 | 292 | 250 |
| WeakMap.has miss | 257 | 1,356 | 250 | 250 |
| WeakMap.set existing | 317 | 1,403 | 330 | 350 |
| Reflect.apply get vs own get | 36 | -66 | 20 | 60 |
| Reflect.apply has vs own has | 36 | -66 | 43 | 60 |
| Reflect.apply set vs direct fresh set | 31 | 28 | 18 | 60 |
| Reflect.apply set vs direct overwrite | 29 | 28 | 16 | 60 |
| Bound fresh set vs direct | 51 | -57 | 38 | 60 |
| Bound overwrite vs direct | 51 | -57 | 38 | 60 |
| Private test vs direct public read | 428 | 1,270 | 490 | 60 |
| Private read vs direct public read | 594 | 1,292 | 644 | 60 |
| Symbol vs matched string read | 86 | 181 | 109 | 30 |
| Named Reflect.apply set vs direct overwrite | 113 | 99 | 56 | 60 |
| Ordinary JS call vs direct | 380 | 1,298 | 390 | 60 |
| Ordinary JS bound vs direct | 188 | 1,065 | 511 | 60 |
| Ordinary JS Reflect.apply vs direct | 232 | 1,202 | 188 | 60 |
| Ordinary JS apply vs direct | 430 | 1,289 | 436 | 60 |

A captured object alone costs 531
interpreter instructions over the loop control. Reading `map.get` without
calling it costs 253 native and
787 interpreter instructions over the
control. These costs include binding resolution. Reaching the interpreter
budgets would require fewer register dispatches and cheaper captured
binding loads as well as the guarded operation itself.

Indexed Map reads still execute a live property lookup, box the numeric
key where required, validate the method and collection, and follow the
index to the stored key and value. The bucket head and entry live in
separate arrays. Chained buckets may require additional cache lines. A
method call site that validates both the property and the probe would
avoid some shared-runtime transfers. In a quick-compiler experiment,
a unit-local first-bucket probe reduced integer hits from 777 to 700 total
instructions but raised misses from 786 to 969 and insertions from
1,433 to 1,624 by repeating the lookup on fallback. A separate unit-local
method reader also raised costs on several common calls. Neither trial is
in the branch.

On a plain weak key the fast path checks the owner in the addressed
bucket before returning or updating the value. Absent cold state proves
a miss. An Interner containing symbol or private metadata leads to the
same backing and receives the same first-bucket check. A collision uses
the general probe. The native get and has hits exceed the 250-instruction
budget by 24 and 49. A has miss exceeds it by seven. Combining the
method identity and collection-kind checks with the existing call-site
property guard would remove a dispatch before the bucket load.
Even after selecting a collection entry at bind time
the wrapper still loads its bound record, checks the incoming arity and
passes through a counted entry. An ordinary JS bound target still goes
through two function frontends. Its eager native total stayed at 592.
In the interpreter it rose by 29 instructions, including the short-call
method classification. Reaching the same budget there would
require a call site that forwards through the bound record while preserving
both call-depth levels, the bound receiver and cross-realm execution.
Literal apply reads and guards its adapter before
forwarding. Reaching the direct-call budget on sites that read the
adapter through a live property would also require a cheaper property
guard.

The static public reader costs 425
more native instructions than the direct public read. The private field
read costs 169 over that
matched static reader. Direct access to the lexical class environment
and a guarded inline of the static reader would address different parts
of this gap. A computed Symbol read fetches the Symbol binding and checks
the actual key. Meeting the string budget across different slot positions
would need a validated computed-key slot or shared-layout transitions
that support Symbol identity.

### Inclusive helper measurements

| Shared-runtime function | Before | After |
| --- | ---: | ---: |
| `fs_read_method_at` | 124 | 124 |
| `first_argument_or_null/identity-control` | 13 | 13 |
| `first_argument_or_null` | 21 | 21 |
| `fs_collection_hash/number` | 55 | 54 |
| `fs_collection_find/number-hit` | 123 | 109 |
| `fs_collection_find/number-miss` | 174 | 124 |
| `fs_intrinsic_get_1/number` | 256 | 250 |
| `fs_weak_table_of/plain` | 82 | 50 |
| `fs_intrinsic_get_1/plain` | 387 | 135 |
| `fs_weak_holdable` | 34 | 34 |
| `fs_weak_bind` | 34 | 34 |
| `fs_weak_table_for` | 49 | 49 |
| `call_function/bound-no-prefix` | 633 | 605 |
| `call_function/bound-prefix` | 742 | 714 |
| `fs_collection_receiver` | 55 | 55 |
| `fs_collection_hash` | 154 | 47 |
| `fs_collection_find` | 162 | 162 |
| `fs_weak_receiver` | 54 | 54 |
| `fs_weak_table_of` | 90 | 58 |
| `fs_weak_find` | 56 | 56 |
| `fs_weak_lookup` | 158 | 130 |
| `fs_weak_put` | 92 | 92 |
| `create_arguments_1` | 58 | 58 |
| `create_arguments_2` | 57 | 57 |
| `call_function` | 419 | 391 |
| `fs_intrinsic_get_1` | 395 | 141 |
| `fs_apply_get_index` | 80 | 80 |
| `fs_create_list_from_array_like` | 333 | 333 |
| `fs_private_environment_at` | 148 | 91 |
| `fs_private_brand` | 59 | 59 |
| `fs_private_field_in` | 176 | 103 |
| `fs_get_private_field` | 174 | 104 |
| `propertymap_get_sym` | 56 | 56 |
| `get_property_or_array_value` | 387 | 133 |

The identity control takes 13 instructions for a cross-instance identity
call, operand load and counted loop. Returning the first element from a
one-element JSArgs takes 21 on the same scaffold. The remaining rows use
the actual helper signatures and operands. The component object key has both a symbol descriptor and a weak entry.
Its WeakTable lives in the cold Interner. The tiny strong-map probe has
one object entry. Each row includes operand loads, a counted loop, call
and return. In the JS fixture, evaluating the two captured operands and
creating their array alone costs 117 native instructions over control.
With that array already built, the general apply helper reads `length`
and copies its two indexed elements into JSArgs in a separate 333-instruction
interval. The ordinary call with an already supplied one-element JSArgs
costs 391 including the WeakMap method body. Literal forwarding skips
both intermediate argument containers. First insertion may enter the host to publish the ephemeron backing.
The steady-state get and overwrite rows do not cross into Rust.

## Storage and collection

The entry representations and barriers are identical in both builds.
A Map has two 4-byte GC references per capacity slot, an i32 collision
link and one bucket head per two capacity slots once indexed. At 100,000
live preexisting object keys, spare capacity brings this to 18.4 bytes
per entry. The ordinary object key gains zero bytes for its identity
hash. Functions can still materialize their property metadata on first
hash. A WeakMap bucket holds two 4-byte references. A first entry on an
ordinary live key uses a 24-byte WeakTable and a 32-byte backing with two
buckets, totaling 56 additional GC bytes per key. The existing collector
registry uses eight host bytes per backing before spare capacity.
Neither operation introduces an additional root, name table or code cache.

The same live-layout runs measured a first weak entry at 104 bytes on an
Array, 224 on a Function, and 56 on a Symbol, before and after. The
additional bytes on arrays and functions include lazily materialized
property metadata. The separate one-map-per-key fixture measured 170.8
GC bytes per populated WeakMap, including its collection record, sentinel
and the key's backing, on both builds. The ordinary key object by itself is 48 bytes. At
100,000 preexisting keys the total Map overhead per function key was
186.4 bytes, or 98.4 per arrow-function key, in both builds.

The supplied CLI was 133,404,552 bytes and the candidate was 133,528,040 bytes on disk. The Zoo table gives the corresponding generated Wasm sizes.

The dedicated `sentinel_collection_cost` run timed 50 full collections
after a warm-up with 100,000 live ordinary keys. Empty WeakSets took
11.38 → 8.89 ms per collection. One live pair per key took
24.90 → 15.71 ms, or 135 → 68 ns
per entry above the empty control. In the layout suite the same timed test
measured 19.36 → 20.16 ms with live entries and 9.92 → 10.21 ms empty
(94 → 99 ns per entry). The occupied-heap wall-time delta changed sign
on the shared host. The backing type, collector registration and reference-write barrier
are unchanged. The ephemeron chain and dead-owner tests passed under
copying, mark-compact, generational and incremental generational
collection. The allocation-pressure tests also exercised an overwrite
from an old key table to a young value.

## Built-in sweep

Retired instructions per operation after subtracting the sweep's matched control.

| Operation | Native before | Native after | Interpreter before | Interpreter after |
| --- | ---: | ---: | ---: | ---: |
| `map.clear` | 1,105 | 1,108 | 2,104 | 1,996 |
| `map.delete-set` | 1,800 | 1,595 | 3,066 | 2,650 |
| `map.for-of-8` | 4,531 | 4,531 | 8,782 | 8,778 |
| `map.forEach-8` | 3,795 | 3,795 | 8,719 | 8,734 |
| `map.get-number` | 464 | 429 | 1,088 | 928 |
| `map.get-object` | 556 | 460 | 1,088 | 868 |
| `map.get-string` | 673 | 693 | 1,205 | 1,102 |
| `map.groupBy` | 25,336 | 25,372 | 30,598 | 30,619 |
| `map.has` | 469 | 423 | 1,087 | 947 |
| `map.keys-spread-8` | 2,809 | 2,809 | 3,313 | 3,321 |
| `map.new-empty` | 978 | 978 | 1,667 | 1,665 |
| `map.new-from-pairs-4` | 6,339 | 6,119 | 7,124 | 6,904 |
| `map.set-number` | 581 | 512 | 1,191 | 1,004 |
| `map.size` | 270 | 270 | 293 | 292 |
| `set.add` | 529 | 463 | 1,137 | 965 |
| `set.difference` | 3,503 | 3,511 | 3,890 | 3,923 |
| `set.for-of-8` | 3,647 | 3,647 | 7,893 | 7,888 |
| `set.has-string` | 678 | 690 | 1,204 | 1,123 |
| `set.intersection` | 3,169 | 3,240 | 3,556 | 3,653 |
| `set.new-from-array8` | 6,384 | 5,677 | 7,167 | 6,459 |
| `set.spread-8` | 2,377 | 2,377 | 2,543 | 2,544 |
| `set.union` | 3,304 | 3,378 | 3,691 | 3,790 |
| `weakmap.has` | 519 | 261 | 871 | 692 |
| `weakmap.set-get` | 1,223 | 670 | 2,184 | 1,747 |
| `weakref.new-deref` | 4,859 | 4,859 | 5,776 | 5,782 |
| `weakset.add-has` | 1,184 | 613 | 2,137 | 1,728 |

All 52 results matched the reference digest. The sweep uses two independent
instances of the CLI, one per tier, with warmed caches and CPUs 12–15.
Native string Map reads rose from 673 to 693 instructions, and string Set
membership rose from 678 to 690. Native Set intersection and union rose
2.2%. These cases still pass through the key and method classification
before their general string or set-operation code. The sweep does not
isolate the individual contributions to those increases.

## Zoo and validation

All 54 gate metrics passed against the supplied `95b48a8d` binary. The
string-append instruction scaling ratio was 3.99 against the gate's 4.00
reference. The table gives relative changes in the other metrics, in the
gate's order.

| Workload | Score | Run instructions | Compile time | Compile instructions | Wasm bytes | Compile faults | Compile peak RSS | Run peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| minimal | — | — | -0.8% | +0.4% | +0.4% | +0.4% | +0.9% | — |
| raytrace | -0.8% | -0.7% | +4.2% | +0.5% | +0.2% | +1.2% | +1.2% | -8.9% |
| richards | -0.3% | +0.0% | +2.1% | +0.9% | +0.2% | +4.1% | +2.2% | -2.9% |
| navier-stokes | +0.3% | -0.0% | -0.9% | +0.5% | +0.2% | -0.2% | +0.7% | -7.9% |
| deltablue | -0.1% | -0.0% | -1.1% | +0.5% | +0.2% | +1.3% | +0.8% | -2.9% |
| splay | +2.1% | -0.0% | -0.5% | +0.5% | +0.3% | +0.1% | +0.3% | -0.5% |
| crypto | -1.1% | -0.0% | +2.1% | +0.5% | +0.2% | -0.0% | -0.5% | -4.0% |

The Node 24.16.0 output in `tests/js/brand-call-guards.stdout` covers
lookup before argument evaluation, replaced and borrowed methods, prefix
and arity changes at a bound call, array holes and spreads, explicit
receivers, equivalent numeric keys, private methods and accessors, and a
Symbol read through a prototype Proxy. The default and unoptimized
Ferroscript configurations both produced that output.

The Browser test `borrowed_collection_methods_keep_their_error_realm`
passed in eager and interpreter-only modes. It warms a shared call site
with functions from both realms, changes the local Function prototype
to an accessor, and checks the foreign method, getter receiver, returned
Array prototype and realm of errors.

| Check | Result |
| --- | --- |
| JS regressions, default and unoptimized | 1,818 passed |
| Library | 711 passed, 40 ignored |
| CLI | 29 passed |
| Interpreter corpus, threshold 2 with encoder cross-check | 1,818 passed, 9,698 compilations |
| Interpreter corpus, threshold infinity with encoder cross-check | 1,818 passed, zero compilations |
| Four ephemeron tests per collector | 16 passed |
| Old-to-young reference under allocation pressure | Passed under generational and incremental generational collection |
| JAWSM vendor replay | All 31 files matched after applying the branch diff to the base tree with zero fuzz |
| Collection sweep | All 52 result digests matched |
| Agent path check | Passed |
| Zoo gate | All 54 metrics passed |
