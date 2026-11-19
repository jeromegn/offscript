# Property access in the page interpreter

A literal property name reaches tier 0 as a canonical integer. The original Browser measurement compared two different callback entries as well as two different callback bodies. On main `2dcafdb7`, returning the argument cost 1,557 instructions per iteration. Returning a captured receiver cost 2,091. Reading its named property cost 2,176. The property accounts for **85** of the 619 extra instructions. On this branch the three rows cost **666, 662 and 695**. The matched property increment is **33**. No embedder change is required.

## Fixtures and attribution

The source for the quoted figures is `brand_call_costs` in `src/realms/name_workloads.rs` on `agent/brand-calls` (measured fixture from `bbf8f1bff`). Its loop is literally `for (let i=0;i<n;i++) sink=op(i)`. The IIFE captures `n`, `sink`, `op` and `sample`. The callbacks include `i=>i`, `i=>sample` and `i=>sample._handle`. The last property is defined with `Object.defineProperty`. I used the same callback list, setup and preparation in independently linked Browser scripts on both builds. The quoted branch also contains work on Symbol and collection operations. The appropriate baseline for those rows in this change is the main revision above.

All instruction figures count retired user-mode instructions on the calling thread. A native driver calls a warmed workload in a Browser child with the document import stubs and the page bridge. The outer call is inside the counter. Engine startup, linking, native compilation, realm creation, driver compilation and warm-up are outside. `inf` sets the threshold to `u32::MAX`. The interpreter-entry counter is sampled outside the timed region. The eager measurements use optimized native compilation of the same source. Timings use an ordinary process pinned to CPU 14 on the Ryzen 9 7950X. The instruction traces use a **separate** process.

For attribution a parent single-stepped its own probe from the seventh warm `Less` handler to the next occurrence, using the runtime perf map, the dispatch jump table and the cached Browser module's x86-64 disassembly. The handler accounts below include the dispatch to the next handler. Helper counts are exclusive. These are executed instructions, including stack and bounds checks. A collecting iteration can be more expensive than the particular traced iteration.

## The named read and its controls

The separate property fixture keeps `o`, the source value/index `j`, result `v`, bound and counter in the measured function. Its body is `for (var i=0;i<n;i++) { v=EXPR; }`. The local read uses `EXPR=o`. The local assignment uses `v=(v=j)`, to include consuming the assignment result. The addition control allocates a fresh empty object each iteration. The dictionary has 150 additional named properties, above the 64-key compact-shape limit. The prototype rows use `Object.create({m:id})` and one further `Object.create`. The dense row has a reference-backed dense array with a tagged integer index supplied as a parameter. The original callback suite also indexes an array of objects with the changing loop counter.

The table gives median instructions per iteration over three 8,192-iteration batches. Subtractions use the matching control in the same tier. The public callback uses the captured-receiver control. The other original callback rows use identity. The isolated reads and method call use the local read. Writes use the local assignment, and adds use the allocation control. Allocation and GC occasionally raise the cost of an individual add batch.

| Operation | Tier 0 before → after | Over control before → after | Native before → after | Native over control before → after |
|---|---:|---:|---:|---:|
| Original loop and identity callback | 1,557.4 → 666.3 | — | 246.2 → 246.2 | — |
| Callback returning captured receiver | 2,091.4 → 662.3 | 534.0 → -4.0 | 265.2 → 265.2 | 19.0 → 19.0 |
| Callback reading captured `sample._handle` | 2,176.4 → 695.3 | 85.0 → 33.0 | 330.2 → 330.2 | 65.0 → 65.0 |
| Callback reading captured Symbol key | 2,611.4 → 1,775.3 | 1,054.0 → 1,109.0 | 667.2 → 666.2 | 421.0 → 420.0 |
| Callback calling captured Map.get | 3,079.0 → 2,266.0 | 1,521.6 → 1,599.6 | 678.8 → 678.8 | 432.6 → 432.6 |
| Callback reading preallocated objects by iteration index | 2,302.4 → 1,399.3 | 745.0 → 733.0 | 373.2 → 373.2 | 127.0 → 127.0 |
| Local `cb(target)` identity loop | 932.6 → 636.6 | — | 146.2 → 146.2 | — |
| Local read | 296.3 → 230.3 | — | 30.2 → 30.2 | — |
| Compact own read | 387.3 → 281.3 | 91.0 → 51.0 | 88.2 → 88.2 | 58.0 → 58.0 |
| Dictionary own read | 393.3 → 327.3 | 97.0 → 97.0 | 94.2 → 94.2 | 64.0 → 64.0 |
| Inherited read, one link | 458.3 → 300.3 | 162.0 → 70.0 | 159.2 → 159.2 | 129.0 → 129.0 |
| Inherited read, two links | 473.3 → 319.3 | 177.0 → 89.0 | 174.2 → 174.2 | 144.0 → 144.0 |
| Absent name | 468.3 → 425.3 | 172.0 → 195.0 | 170.2 → 170.2 | 140.0 → 140.0 |
| Dense element, integer register | 489.3 → 285.3 | 193.0 → 55.0 | 134.2 → 134.2 | 104.0 → 104.0 |
| Local assignment and returned value | 326.3 → 259.3 | — | 30.2 → 30.2 | — |
| Replace own data property | 563.3 → 323.3 | 237.0 → 64.0 | 112.2 → 112.2 | 82.0 → 82.0 |
| Allocate empty object and store local | 515.3 → 444.3 | — | 106.2 → 106.2 | — |
| Allocate empty object and add property | 1,223.4 → 942.4 | 708.1 → 498.1 | 516.3 → 516.3 | 410.1 → 410.1 |
| Inherited `o.m(j)` including call | 790.3 → 636.3 | 494.0 → 406.0 | 234.2 → 234.2 | 204.0 → 204.0 |


| Additional matched loops | Interpreter before → after | Native before → after |
|---|---:|---:|
| Call with receiver as argument, returning the argument | 932.6 → 636.6 | 146.2 → 146.2 |
| Same call returning `target.x` | 1,529.6 → 669.6 | 215.2 → 215.2 |
| Property increment within that callback | 597.0 → 33.0 | 69.0 → 69.0 |
| Dense element at the changing loop index, over reading the index locally | 193.0 → 55.0 | 40.0 → 40.0 |

<details>
<summary>Wall time on the same warmed batches, ns per iteration</summary>

| Operation | Interpreter before → after | Native before → after |
|---|---:|---:|
| Original loop and identity callback | 68.07 → 29.45 | 9.95 → 9.71 |
| Callback returning captured receiver | 99.40 → 29.55 | 11.63 → 11.27 |
| Callback reading captured `sample._handle` | 101.60 → 31.50 | 14.95 → 14.57 |
| Callback reading captured Symbol key | 122.06 → 83.22 | 31.30 → 30.24 |
| Callback calling captured Map.get | 149.77 → 109.00 | 35.06 → 34.79 |
| Callback reading preallocated objects by iteration index | 106.84 → 68.29 | 15.97 → 15.26 |
| Local `cb(target)` identity loop | 47.00 → 29.66 | 6.53 → 5.81 |
| Local read | 15.59 → 10.36 | 2.60 → 2.52 |
| Compact own read | 19.80 → 11.65 | 3.54 → 3.21 |
| Dictionary own read | 19.83 → 13.36 | 3.99 → 3.54 |
| Inherited read, one link | 20.81 → 12.39 | 5.83 → 5.67 |
| Inherited read, two links | 21.82 → 13.05 | 6.26 → 6.22 |
| Absent name | 21.78 → 17.28 | 6.79 → 7.22 |
| Dense element, integer register | 23.49 → 11.41 | 4.82 → 4.68 |
| Local assignment and returned value | 18.03 → 12.11 | 2.61 → 2.50 |
| Replace own data property | 26.40 → 14.57 | 5.05 → 4.36 |
| Allocate empty object and store local | 45.12 → 34.61 | 22.15 → 19.28 |
| Allocate empty object and add property | 81.98 → 64.10 | 50.89 → 47.37 |
| Inherited `o.m(j)` including call | 37.04 → 28.31 | 9.67 → 9.65 |

</details>

### Executed path on main

`Load` decodes a little-endian 16-bit register operand, adds the invocation window base and reads the GC register table. `Get` takes that value in the accumulator. Its next four bytes hold the linked name offset. The next 32 bytes are the site's own cache cell. The compiler's private placement resolves the spelling once against this Store's name data. The hot read neither constructs a String nor hashes its characters. The computed `GetKey` takes the key in the accumulator and decodes its receiver register. `PutNamed` decodes the name and a saved receiver register, and leaves the RHS in the accumulator. Thus a successful write can return the assignment result without rereading the property.

| Main, one traced iteration | Prepare receiver/key | Property or call handler | Following result store | Shared loop instructions | Total |
|---|---:|---:|---:|---:|---:|
| Local read | 45 (load and fused store) | 0 | 0 | 251 | 296 |
| Own compact read | 36 | 100 | fused | 251 | 387 |
| Own dictionary read | 36 | 106 | fused | 251 | 393 |
| One-link method read | 36 | 171 | fused | 251 | 458 |
| Two-link method read | 36 | 186 | fused | 251 | 473 |
| Absent | 36 | 181 | fused | 251 | 468 |
| Dense element | 81 | 157 | fused | 251 | 489 |
| Existing write | 81 | 201 | 30 | 251 | 563 |
| Add to fresh object | 300 (includes allocation, staging and RHS) | 642 | 30 | 251 | 1,223 |
| Whole method call | 45 receiver + 45 argument | 171 lookup + 248 call | 30 | 251 | 790 |

For the add, the preparation handlers are Object 93, Store 30, Load 36, Clear 30, Store 30, Load with fused Store 45, and Load 36, totaling 300. The allocation-only loop costs 515.

The ordinary 251-instruction loop portion is comparison 57, conditional jump 33, discarded increment 94, back-edge 31, and loading the next comparison operand 36. No property opcode increments heat or checks the JS call budget. The infinite-threshold back-edge tests its threshold and skips the heat update. Logical calls check the depth budget and entry heat in the Call handler. Native Wasm stack-limit checks in helper prologues are a separate cost.

- **Compact read, 100.** Ten instructions decode operands and set up the call. Inside `fs_read_named_property_at`, 10 establish the frame and check its stack limit, 20 test the receiver's tag/type, internal value and compact representation, eight compare the shape word, six load and bounds-check the recorded slot and fetch its live value, and six restore registers and return. Back in the handler, 29 preserve the accumulator, consume the next Store and advance the PC, and 11 dispatch. This read is a load from a traced GC array. It needs no write barrier or new box.
- **Dictionary read, 106.** The same ten instructions enter the helper, with the same 10-instruction prologue and 20-instruction receiver/representation test. Nineteen check the slot against map size, load its live dictionary entry, compare its key with the canonical name and exclude getter/setter flags. One loads the value and six return. The handler finishes with the same 40 instructions. The slot hint alone cannot establish that a mutable dictionary entry still denotes this property.
- **Inherited or missing name.** The first helper takes 50 instructions on each path. After its shape probe it checks the negative accessor marker and tail-calls `fs_read_other_shape_at`. For one link the second helper spends 13 on entry, 21 on map/hint and receiver-shape/mode checks, 22 on the actual parent's type, internal value and recorded holder shape, six loading the slot/value and nine returning (71). For two links its entry costs 13, receiver and mode selection 23, record address/site-tag/epoch 13, first-prototype identity/type 15, holder and live value loads 13 and return nine (86). For the miss it spends 13 on entry, 23 selecting the mode, ten ruling out a cached holder, nine validating the negative mode and epoch, 13 checking the watched first prototype, four finishing the identity comparison and producing undefined, and nine returning (81). The common caller accounts for another 50 including decode and the fused result store. Getters and proxies run through full lookup with the original receiver.
- **Dense integer element, 157.** The dispatch handler spends 60 outside `get_property_or_array_value`, including its receiver-table operand, result store and dispatch. The helper uses 15 for entry and spills, six for the key tag, 14 for receiver classification, 24 to decode the integer as a Number and check its range and integrality, 11 to select backing, convert and load, 19 for the empty/hole test and its inlined helper state, and eight to return (97). An empty slot can resolve through a prototype. The traced index hit returns the original JS value.
- **Replacing write, 201.** The handler spends 37 outside the helpers. The generic `set_property_value` takes 65 for its frame, target dispatch, nested call and return. Inside `fs_try_compact_assignment`, 17 set up its frame and operands, 28 check internal value, shape, payload and name, 22 obtain and validate the shared 512-entry direct-mapped name hint, nine check descriptor attributes, eight address and write the value, five mark the card, and ten finish and return (99). The shared-hint index uses the canonical offset and shifts/XOR, without reading the name's text. The store is a Wasm GC array write with the normal barrier. Strict-mode errors and setters belong to the fallback.
- **Adding write, 642.** The same dispatch portion costs 37. The outer setter takes 65 and its compact-assignment probe 95. The remaining exclusive costs are 68 for indexed-prototype invalidation checks, 162 to handle the own miss and inherited assignment rules, 36 in prototype access and 179 in the compact store. The latter finds or creates the transition, publishes the new shape/value backing when needed, updates size and stores the value. The separate Object handler includes 69 instructions in `create_object_literal`. These counts cover a warmed, non-collecting add.
- **Method call, 248 after lookup.** The receiver is saved before evaluating arguments. The 171-instruction inherited Get includes staging the resolved callee. The decoded scalar call checks function kind, realm, budget, lazy record, threshold, the identity body and register bounds. Fifty instructions in `fs_tier0_receiver` normalize the receiver. The other 198 are in the dispatch loop, including call-site bookkeeping, argument/result register access, entry count and dispatch. The identity result can already return from caller registers. Changing the method or using an accessor still observes callee lookup before argument evaluation.

`fs_string_code` returns one UTF-16 code unit. It reads a byte-backed or UTF-16-backed value at its view offset and can flatten a rope. String-key canonicalization and comparison (for example `fs_string_equals_memory`) and ordinary library string operations can reach it. The stepped named reads, their warmed misses, the numeric element, both writes, the method call and the identity control execute **zero instructions** in it. A whole-page profile with hot string code does not identify the cost of a literal-name hit.

In the final loop the common portion takes 186 instructions. The register-load, read and result store together take 95 for a compact own property, 141 for a dictionary, 114 or 133 for one or two prototype links, 239 for a missing name and 99 for a dense element. The matched local load and store take 44. The dictionary spends 56 in the shared reader. The missing read spends 50 there and 81 in the secondary helper. An existing write spends 35 loading the operand and 102 on the store and its result. Adding a property to a fresh object spends 507 in the store handler, including 87 in the shared setter, 125 in the miss and 149 in compact append.

On the final compact hit, the 95 executed instructions divide into 14 to decode and load the source register, 12 for receiver type dispatch, six for the internal-payload and non-null shape guards, 13 for the linked site and shape comparisons, seven to load and bounds-check the slot and fetch its value, four to stage that value, 28 to consume the following result store and advance the PC, and 11 for dispatch. No entry to Wasm from Rust, JavaScript call, scope allocation, name hashing or heat increment occurs in that sequence.

## Where the callback control spends its instructions

These are consecutive regions of the original loop, beginning at the comparison. Each column is an exact partition of one traced iteration.

| Work in `sink=op(i)` | Main | Changed |
|---|---:|---:|
| Less and conditional jump | 90 | 66 |
| Resolve and save the reference to captured `sink` before the RHS | 232 | 0 |
| Stage undefined receiver | 43 | 0 |
| Load and stage captured `op` | 101 | 78 |
| Load and stage lexical argument `i` | 103 | 59 |
| Call returning its argument, including its budget/heat tests | 229 | 199 |
| Write captured `sink` | 340 | 60 |
| Read, increment and write lexical `i`, then take the back-edge | 245 | 85 |
| Stage `i` and load captured `n` for the next comparison | 174 | 119 |
| **Total** | **1,557** | **666** |

Main spends 66 instructions in `fs_resolve_binding` and 111 in its two map probes, before saving the reference. On assignment it spends 35 in `fs_tier0_put_reference`, 145 in `assign_variable`, 59 in a further map probe and 49 in `fs_scope_write`. The rest of those two regions is decode, register traffic and dispatch. Its two captured loads spend 94 instructions in `fs_tier0_read_slot` in total. The lexical counter incurs three 35-instruction `fs_lexical_read` calls and a 54-instruction frame-write helper. The identity call's 229 already includes the round-one argument-return shortcut. It has no new activation, JSArgs or scope allocation. It uses 31 instructions in receiver conversion.

Within the 229-instruction Call, the step ranges below start at its first machine instruction. The eleven instructions of terminal indirect dispatch belong to the last range.

| Instruction range | Count | Operation |
|---|---:|---|
| 1–20 | 20 | Enter the handler and publish the active call-site PC in the window's side table |
| 21–48 | 28 | Decode the callee register, bounds-check the register table and narrow to Function |
| 49–76 | 28 | Distinguish Wasm callable, check lazy trampoline, realm, call flags and depth budget |
| 77–106 | 30 | Resolve source identity through the tier-0 directory, inspect flags and infinite heat threshold |
| 107–133 | 27 | Verify the register-return bytecodes and available register-window capacity |
| 134–180 | 47 | Decode the receiver and call its conversion helper (31 in the helper) |
| 181–208 | 28 | Validate returned register against formal and supplied argument counts, load its live value |
| 209–229 | 21 | Increment logical entries, clear call-site state, place result in accumulator and dispatch |

Returning `sample` instead of `i` lost that shortcut. The additional 534 instructions comprise vector creation 66, window push 50, initialization 73, capture read 39, pop 22, and 284 more dispatch-loop instructions (including nested entry, save/restore and return). Adding `._handle` then adds 35 dispatch instructions and 50 in the named-read helper. Round one's 406 was **marginal** over a global store in another loop and revision. Charging all 1,557 to the callee would also charge it reference resolution, the write and the lexical loop machinery. In the independently measured literal `cb(target)` fixture with local parameters, the complete identity loop costs 933 → 637.

## Implementation and validity

- **Own reads.** The read opcode uses the existing positive shape-word and slot in its bytecode cell. The receiver must have the ordinary Object representation, no internal payload and the recorded compact shape. Shape IDs are immutable and the ID allocator is agent-wide. The load uses the receiver's **current** values array. A negative accessor marker, a dictionary, an exotic, a new layout or an unmatched site goes to the shared `fs_read_named_property_at`. Replacing the value alone needs no invalidation.
- **Inherited reads.** Both tiers use the rules in `src/lookups.rs` and the native holder-cache design on `agent/brand-calls`. The recorded receiver shape proves the name is absent from the receiver. For a direct data holder, re-read the actual first prototype and match its plain representation and recorded compact shape. For a deeper holder, validate the table's site tag, current watch epoch and the actual first prototype's identity, then read the current value from the GC-traced holder and slot. Both tiers generate that latter check with `compact_holder_load`. Deletion, descriptor changes, shadowing and prototype relinking follow the runtime's existing shape transitions and watched-map invalidation. A conflict in the bounded table takes normal lookup. The interpreter creates no independent edges to foreign holders.
- **Writes.** A store site remembers a slot. For an own hit, check current size, live key and an all-default attribute vector on a plain compact map, then use Wasm `array.set`. Other descriptors, adds, non-extensible targets and exotic receivers take `set_property_value_at`, including its native guarded add transition and full assignment fallback. The ordinary write barrier remains. A local receiver can supply the operand directly when the RHS is a literal or a non-captured register read. A general RHS still saves the base first.
- **Elements.** An immediate integer, Array receiver, unsigned in-bounds index and populated slot permit a direct read. Reference elements test the engine's empty marker, which differs from JavaScript undefined. Numeric backing tests the exact hole bits before boxing. Negative indices, holes, proxy receivers, typed arrays, strings, arguments objects and other keys take the original property protocol. A hole can invoke an inherited getter. A marked register load branches straight to the following named or element Get with the correct bytecode PC.
- **Calls and bindings.** First-call placement can prove that a saved assignment reference is a static, mutable outer slot. Only then does it skip the pre-RHS resolve and replace its matching store. Unknown, dynamic and constant bindings retain their original pre-RHS reference and error ordering. Shallow static slots and frame-local counter updates retain the TDZ marker check. Numeric increment and comparison use the immediate Number representation where available. Fused loops preserve the original back-edge heat update. A bare ordinary identifier call encodes an implicit undefined receiver. Method calls, spreads, direct eval and `with` keep their receiver protocols.
- **Leaf returns.** In addition to returning an argument, a scope-free callee can return an initialized shallow capture or read a warmed, proven own data property of that argument/capture. The check inspects actual bytecodes and the live shape word. A cold site, getters, proxies, TDZ, other bytecode, required activation, realm mismatch, exhausted budget or insufficient register capacity follow the normal entry. Heat is checked before the shortcut. Receiver normalization is preserved where required. The logical interpreter-entry counter still advances. All read values come from the current invocation, closure and Store. Re-entrancy can change a subsequent site's hit but cannot publish a stale caller value.

A placed capture read following an elided reference resolution enters the read directly. The two original bytecode PCs remain valid branch targets. Register-sourced named and element handlers address the original operands and cache from the prefix PC. The fused and accumulator entry points use the same generated lookup logic. The ordinary-object receiver of a proven leaf method already satisfies sloppy receiver conversion. Primitive receivers still go through the conversion helper when required.

### Recursive getters, setters and conversion callbacks

The default JavaScript nesting limit is 1,000 calls. Deep Proxy traps exposed a generated-code regression that the timing rows missed. In the optimized Script corpus configuration with Wasmtime inlining disabled, the original dispatch prologue reserved 672 bytes. The first property implementation reserved 1,136. The heavier call chain exhausted Wasmtime's 2 MiB stack before JavaScript could catch its RangeError. A native Wasm trap also bypassed the normal register-window cleanup.

The self-tail-call opcode now shares the ordinary Call handler for its non-self case. Both enter with the same bytecode operands and feedback and call-site tracking run once. The runtime also tail-forwards terminal calls through computed access, string-keyed property access, Proxy adapters and the ordinary call protocol. This runs after scalar call lowering and exceptional cleanup. A tail transfer removes the adapter's machine frame before the trap or accessor enters script. The trap body, invariant checks, depth budget and exception handlers still execute. The final Script dispatch frame in that corpus configuration is 640 bytes, down from 672 on main. The release Browser frame is 1,024 bytes. The original recursive getter, setter, conversion and Proxy cases also ran in a linked child with the production Wasmtime inlining configuration. Both scripts completed with their internal assertions enabled.

### Memory

The installed interpreter record remains **36 bytes per function**. A named read has its existing 32-byte scalar cell (37 bytes with opcode and name). A cached named write adds **32 bytes per site**, for 39 bytes including opcode, canonical name and receiver operand. The cell is inline in the Store's own linked bytecode. Its integer fields and the already bounded native holder cache contain all the lookup state. Element sites, fused register loads and leaf-return recognition add **zero cache bytes**. The two marked register-load opcodes are the same width as Load. Bare calls can use one fewer temp register and omit the undefined/store sequence.

A candidate unresolved captured assignment adds two operand bytes and two 12-byte relocation tuples to the unplaced body. Placement consumes those tuples. The deferred source-body cache accounts for the vector's capacity. No site allocates a GC object on a warm hit. Installed Browser runtime Wasm grows 2,143,673 → 2,145,061 bytes (+0.065%). The serialized runtime falls from 14,882,944 to 14,878,848 bytes, native text from 10,166,272 to 10,162,176 bytes, and `fs_tier0_loop` machine code from 123,184 to 120,896 bytes. The release Browser dispatch prologue reserves 1,024 bytes on the machine stack, down from 1,168. These figures measure code and layout sizes.

## Round-one controls

These are the actual empty-body and global `sink=trivial(i)` rows in `examples/page_tiers.rs`. Each pair is main → changed. Wall time is the minimum for the adaptive timed batches in that phase. Instructions are the median per iteration. The next phase uses three samples after installation. Manual background policies run the first turn in the interpreter and the next in installed native code. The synchronous and managed timed samples shown had already promoted during warm-up. Managed installations can arrive at different call boundaries.

| Policy / phase | Empty instructions | Call row instructions | Empty ns | Call row ns |
|---|---:|---:|---:|---:|
| inf, turn | 251.0 → 186.0 | 962.0 → 828.0 | 14.71 → 7.56 | 44.68 → 36.12 |
| bg10000, turn | 251.0 → 186.0 | 962.0 → 828.0 | 12.54 → 8.02 | 43.65 → 36.52 |
| bg10000, next | 28.0 → 28.0 | 207.0 → 207.0 | 2.38 → 2.37 | 7.88 → 7.86 |
| bg1000, turn | 251.0 → 186.0 | 962.0 → 828.0 | 12.76 → 8.18 | 44.36 → 35.82 |
| bg1000, next | 28.0 → 28.0 | 207.0 → 207.0 | 2.38 → 2.36 | 7.90 → 7.88 |
| sync, turn | 28.0 → 28.0 | 263.0 → 263.0 | 2.36 → 2.34 | 10.53 → 10.81 |
| native, turn | 28.0 → 28.0 | 205.0 → 205.0 | 2.34 → 2.35 | 8.32 → 8.26 |
| managed, turn | 28.0 → 28.0 | 263.0 → 263.0 | 2.35 → 2.37 | 10.43 → 10.56 |
| managed, next | 28.0 → 28.0 | 263.0 → 263.0 | 2.36 → 2.37 | 10.39 → 10.75 |

## Application workloads, interpreter only

The driver runs the full checked cost-study workloads (including Acorn and Richards) and one checked workload iteration for Handlebars, virtual DOM and classes. Each measurement starts in a fresh Store, installs the trusted-script bridge and excludes loading the application source. It includes work done synchronously by the driver, including first entry into deferred bodies and the fixture's result check. Each column is the median of three fresh invocations per build. The order alternated by round. Clock changes and other processes on the shared machine affect elapsed time more than instruction counts.

| Workload | Instructions, M before → after | Change | Time, ms before → after | Change |
|---|---:|---:|---:|---:|
| app-classes | 589.11 → 546.30 | -7.27% | 38.52 → 34.16 | -11.3% |
| app-functional | 39,736.63 → 36,656.55 | -7.75% | 2,453.61 → 2,118.27 | -13.7% |
| app-objects | 21,630.68 → 21,141.85 | -2.26% | 1,304.28 → 1,185.94 | -9.1% |
| app-templating | 17,182.40 → 16,530.71 | -3.79% | 1,113.06 → 1,005.70 | -9.6% |
| app-text | 15,799.50 → 15,391.82 | -2.58% | 975.57 → 833.45 | -14.6% |
| app-vdom | 2,238.27 → 2,109.92 | -5.73% | 134.75 → 119.75 | -11.1% |
| handlebars | 2,660.45 → 2,645.41 | -0.57% | 211.72 → 199.33 | -5.8% |
| tooling-acorn | 31,361.42 → 29,699.09 | -5.30% | 2,182.74 → 1,961.33 | -10.1% |
| zoo-richards | 26,734.74 → 23,056.98 | -13.76% | 1,435.99 → 1,299.89 | -9.5% |

The sum of the nine medians falls 6.43% in instructions and 11.09% in elapsed time. All nine use fewer instructions. Handlebars has the smallest instruction change (−0.57%) and Richards the largest (−13.76%).

## Interpreting the remaining costs

The interpreter meets all five instruction targets. Over their matched local controls, a compact own read costs 51 instructions, an existing write 64, a dense element 55, and an inherited read 70 or 89. The local callback control takes 636.6 instructions. The original captured control takes 666.3. Testing the recorded prototype-receiver shape first saved five instructions on inherited hits and cost five on the compact own read. The holder path still checks the site tag, epoch and first-prototype identity before loading the traced holder.

The matched dictionary cost stays at 97 instructions. An absent read costs 195 over a local, up from 172. Its absolute cost falls from 468 to 425, but a failed positive probe still reaches two shared helpers. The complete method row falls from 790 to 636. Its inherited lookup falls from 171 to 103, and its Call handler from 248 to 230. The Symbol and Map rows improve through the shared caller. Their lookups retain the general runtime. The single-stepped identity and leaf method iterations execute no instructions in `fs_call_scalar`.

## Native Zoo gate

The six scores passed against the supplied `main-2dcafdb7-ferroscript` binary. The gate ran before the final interpreter frame changes. The six standalone programs use the eager compiler. Each gated Wasm file was byte-identical to main. After the final changes the rebuilt CLI reproduced the gated SHA-256 for each of the six programs.

| Zoo | Score, main → changed | Instructions, M | Compile, ms | Wasm bytes |
|---|---:|---:|---:|---:|
| richards | 3311 → 3304 | 677.180 → 677.153 | 364.4 → 370.8 | 1,559,574 → 1,559,574 |
| deltablue | 3379 → 3355 | 859.839 → 859.833 | 373.7 → 371.7 | 1,582,083 → 1,582,083 |
| crypto | 3633 → 3551 | 848.575 → 848.623 | 452.7 → 462.8 | 1,692,757 → 1,692,757 |
| raytrace | 6438 → 6425 | 888.144 → 888.152 | 383.7 → 396.1 | 1,595,770 → 1,595,770 |
| navier-stokes | 7339 → 7332 | 1,640.720 → 1,640.693 | 373.3 → 373.3 | 1,560,113 → 1,560,113 |
| splay | 5998 → 6106 | 664.734 → 664.742 | 385.7 → 386.8 | 1,121,288 → 1,121,288 |

## Verification

The JS regression run passed 909 cases. The ordinary Rust library suite passed 714 tests with 39 ignored, and all 29 CLI tests passed. Those full suites ran before the final dispatch refinements. The new foreign-receiver regression also passed separately on the final code.

Both full interpreter corpus runs on the final code used `FERROSCRIPT_CHECK_ENCODE=1` and passed all 1,818 cases. At threshold 2 the corpus made 132,444 interpreter entries and compiled 9,696 functions. At infinity it made 26,808,597 entries and compiled none. The earlier infinity run exposed the recursion issue described above. The final run checked both optimized and unoptimized scripts, including their register-window cleanup. The repository agents check passed.

## Reproduction

Build the `interp_props` and `page_tiers` examples with `scripts/agent-cargo.sh build --example interp_props --example page_tiers`. Run `target/test262/examples/interp_props child inf DIR` and repeat with `native`. A row consists of `NAME.src` (setup plus measured functions) and `NAME.driver` (the native call). Optional `.warm` runs before counting and `.check` runs afterwards. The last command-line argument selects one row. `FERROSCRIPT_PROP_SAMPLES` defaults to three. The CSV columns are realm, tier, row, sample, instructions, elapsed ns and interpreted entries. For example, these three files measure the compact own read.

```js
// own.src
var obj = {x:42};
function row(n,o,j) { var v; for(var i=0;i<n;i++) v=o.x; return v; }
// own.warm
row(300,obj,0);
// own.driver
row(8192,obj,0); void 0;
```

The worktree-local `target/interp-props/` contains the complete generated fixtures in `micro/`, the original run scripts, per-instruction JSON traces, disassembly and raw time/PMU receipts. The workload inputs come from the checked drivers described in [the global-binding study](global-bindings.md). Run `target/test262/examples/page_tiers child` for the adaptive policies. That example uses the original public entry points, heat thresholds and between-turn install sequence.

## Integration with the page descriptor paths

The merge takes the property-access branch at `c9763e7a` and the two descriptor commits through `8f65b1d7`. Seven textual conflicts affected the bytecode emitter and the Wasm interpreter builder.

- **Dense elements.** For two ordinary registers the emitter writes `LoadForGetKey(key); GetKey(receiver)`. The prefix shares the checked GetKey body and covers both dense reference and numeric backing. The integration branch's `GetRegisterPair` did the same operand evaluation through a general helper, so it was removed. `GetRegisterKey(index)` still consumes a previously evaluated receiver in the accumulator, including an optional receiver after its nullish check. The marked `LeafElement` case can read a top-level array with an argument from the *caller's* window, before a callee frame exists. Both mechanisms keep the ordinary lookup on holes or guard misses. In the shared runtime entry, the small-integer array guard now lives under numeric-key dispatch. A Symbol reaches the original general lookup without crossing a second adapter.
- **Calls.** Both emitters now use one argument/receiver layout. Simple bare calls use the implicit-receiver sentinel. Member calls carry the actual receiver. The descriptor intrinsics use the live Object method, evaluated before the arguments. The scalar fallback reads the same layout out of line. A single direct-call entry checks realm, budget, heat and available window. The descriptor, binding, indexed-argument and create leaves join the same success accounting as the parameter, shallow-capture and own-data returns. A failing speculative read can still enter the original callee.
- **Dispatch and encoding.** The integration opcodes precede the property branch's suffix. The suffix ends at opcode 233. The two-register dense prefix has a three-byte register operand instruction followed by a three-byte GetKey. GetRegisterKey alone has three bytes. Leaf markers reuse the exact operands and dispatch lengths of Load or ReadCached. Both full and deferred placement call the same marker after fixups. The handler builder checks the start of the suffix, the final opcode and the parallel length table. Conditional jumps can still land on the ordinary consumer of a prefix.
- **Global assignments.** Single-stepping the initial merge found 864 instructions in the interpreted round-one call, up from 828. The lexical-only writer followed a failed property probe with the older cache writer. The wrapper itself grew from 44 to 74 instructions, the inner writer still took 77, the read helper grew by nine and dispatch fell by three. The merged writer accepts either an epoch-checked writable data property or an initialized mutable lexical slot in the resolved global scope. The native record has an epoch, a typed nullable property and an integer lexical slot. This removes the nominal Property cast from ordinary reads and writes while retaining the lexical metadata and TDZ checks. The slot uses four formerly unused padding bytes on the default generational collector (12-byte header, eight-byte alignment, 24-byte allocation before and after). Each materialized record still traces one reference. The interpreter keeps its 36-byte record and the round-five site sizes. The release Browser dispatch reserves 1,024 native stack bytes on both the property parent and the merge.

### Property rows on the merged build

User-mode instructions per iteration in the linked child Browser realm, median of three 8,192-iteration batches on CPU 14. The final two columns subtract the same controls as the original table.

| Operation | Tier 0 | Native | Tier 0 over control | Native over control |
|---|---:|---:|---:|---:|
| Original identity callback | 667.3 | 246.2 | — | — |
| Callback returning captured receiver | 662.3 | 265.2 | -5.0 | 19.0 |
| Captured public own property | 695.3 | 330.2 | 33.0 | 65.0 |
| Captured Symbol key | 1,775.3 | 666.2 | 1,108.0 | 420.0 |
| Captured Map.get hit | 2,229.0 | 678.8 | 1,561.6 | 432.6 |
| Captured array by iteration index | 1,396.3 | 357.2 | 729.0 | 111.0 |
| Local cb(target) control | 637.6 | 146.2 | — | — |
| Local read | 232.3 | 30.2 | — | — |
| Compact own read | 282.3 | 88.2 | 50.0 | 58.0 |
| Local assignment | 261.3 | 30.2 | — | — |
| Existing own write | 325.3 | 112.2 | 64.0 | 82.0 |
| Dense element | 288.3 | 118.2 | 56.0 | 88.0 |
| Inherited read, one link | 301.3 | 159.2 | 69.0 | 129.0 |
| Inherited read, two links | 320.3 | 174.2 | 88.0 | 144.0 |
| Dictionary own read | 327.3 | 94.2 | 95.0 | 64.0 |
| Absent name | 425.3 | 170.2 | 193.0 | 140.0 |
| Allocate empty object | 447.3 | 106.2 | — | — |
| Allocate and add property | 945.4 | 516.3 | 498.1 | 410.1 |
| Inherited o.m(j) including call | 640.3 | 234.2 | 408.0 | 204.0 |

The largest increase among these interpreter totals was four instructions in the complete method call. Compared with round five, the native dense element saved 16 instructions and the interpreted Map callback saved 37. In the first merge the Symbol callback grew by 29 instructions in both tiers. The interpreter trace attributed all 29 to the split computed-read entry (44 in the former adapter versus 28 plus 45). Both tiers are back at their round-five Symbol counts.

### Round-one controls on the merged build

The adaptive child-realm driver runs the original empty body and global `sink=trivial(i)`. Counts are medians per iteration. Times are the minimum ns per iteration in the same phase.

| Policy and phase | Empty instructions | Call instructions | Empty ns | Call ns |
|---|---:|---:|---:|---:|
| inf, turn | 187.0 | 784.0 | 7.51 | 33.31 |
| bg10000, turn | 187.0 | 784.0 | 7.65 | 32.77 |
| bg10000, next | 28.0 | 210.0 | 2.39 | 8.18 |
| bg1000, turn | 187.0 | 784.0 | 7.99 | 35.32 |
| bg1000, next | 28.0 | 210.0 | 2.45 | 8.42 |
| sync, turn | 28.0 | 264.0 | 2.38 | 10.89 |
| native, turn | 28.0 | 209.0 | 2.35 | 8.01 |
| managed, turn | 28.0 | 264.0 | 2.37 | 10.80 |
| managed, next | 28.0 | 264.0 | 2.36 | 10.78 |

Against the property parent the interpreted empty loop changed by +1 instruction, the interpreted call by −44, the eager native call by +4 and the between-turn installed call by +3. A positive linked record still distinguishes a global property from a lexical slot. The native empty loop stayed at 28 in every promoted configuration.

### Descriptor page comparison

I ran the integration branch’s `wrapper_define_cost` harness on its saved test executable (`8f65b1d7`) and the merged executable, using the same reconstructed page setup in both. Each sample runs the actual checked-in `runBatch(row)` in a linked child realm on CPU 14. The table gives median user-mode instructions per operation for five warmed 8,192-operation batches. “Published” is the original page receipt on the integration branch, “parent” is my measurement on that branch, and “merge” is my measurement on the candidate. The native column uses promotion at threshold two.

| Operation | Tier 0 published | Tier 0 parent → merge | Promoted published | Promoted parent → merge |
|---|---:|---:|---:|---:|
| Loop control | 1,456.4 | 1,456.4 → 1,163.4 | 654.2 | 654.2 → 645.2 |
| Indexed receiver | 1,553.6 | 1,553.6 → 1,294.6 | 758.4 | 758.4 → 742.4 |
| Object.create(proto) | 1,668.5 | 1,668.5 → 1,409.5 | 879.3 | 879.3 → 853.3 |
| One inline define | 2,718.7 | 3,383.3 → 3,142.3 | 1,002.5 | 1,002.5 → 974.5 |
| Create plus five defines | 6,698.1 | 6,761.8 → 6,502.8 | 2,413.3 | 2,479.2 → 2,371.3 |
| Create plus defineProperties | 6,201.6 | 6,394.5 → 6,146.4 | 2,489.9 | 2,617.4 → 2,554.4 |
| Object.create(proto, descriptors) | 5,824.9 | 6,016.5 → 5,764.4 | 2,403.8 | 2,530.4 → 2,477.4 |

All measured merges improved on their paired parent. The original HTML was outside the previous read allowlist. The reconstruction uses the documented five own descriptors, a top-level lexical prototype and metadata, a mutable top-level array and sink, and the original wrapper function directly as the five-define callback. The native `original` and `descriptors` functions on the parent have the same machine instruction mnemonic sequences and sizes as the archived parent functions (960 instructions and 4,178 bytes, and 318 instructions and 1,302 bytes). Both binaries retained 88 bytes per wrapper with one shared shape across 10,000 objects.

The first three parent rows reproduce the published counts in both tiers. The checked-in inline-define callback also matches in promoted code. The complete page context matters for the remaining absolute comparisons. For example, the unmerged runtime already spent 664.6 more instructions on the reconstructed interpreted inline define than on the original. The measured merge saved 241.0 on identical inputs. The promoted bulk gap was already 127.5 on the parent and the merge saved 63.0. The paired results establish the direction on these inputs. The exact totals for the external fixture remain unverified.

The local inputs and receipts are in `target/merge-props/`. Run `wrapper.sh LABEL TEST_BINARY reconstructed.html` with the absolute HTML path. The mode-specific logs include the entry counts, heap measurements and shared-shape assertions.

### Merged checks and Zoo gate

The JavaScript regressions passed 911 cases, the library suite passed 715 tests (42 ignored), and the CLI passed 29. Both encoding-checked interpreter runs passed all 1,822 cases. Threshold two had 132,540 interpreter entries and 9,748 compilations. Infinite threshold had 26,809,759 entries and no compilations. The worktree agents check passed.

The gate passed every budget against the supplied `cand-8f65b1d7-ferroscript` (SHA-256 `cd9e21215b170c6da99995634229872745fc0dfa77c87ea5b0856b593e6e9d08`). Each of the six emitted modules was 58 bytes smaller. Splay scored 4.88% lower, within the 5% budget.

| Zoo | Score, reference → merge | Fixed-run instructions, M | Compile CPU, ms | Merged Wasm bytes |
|---|---:|---:|---:|---:|
| Richards | 3,188 → 3,223 | 679.52 → 681.45 | 368 → 365 | 1,565,443 |
| DeltaBlue | 3,233 → 3,286 | 869.19 → 869.35 | 372 → 374 | 1,587,950 |
| Crypto | 3,170 → 3,641 | 851.23 → 850.05 | 417 → 426 | 1,698,634 |
| RayTrace | 6,454 → 6,527 | 888.79 → 888.82 | 375 → 380 | 1,601,639 |
| NavierStokes | 6,984 → 6,961 | 1,646.66 → 1,643.23 | 363 → 368 | 1,565,982 |
| Splay | 5,509 → 5,240 | 664.74 → 664.74 | 345 → 349 | 1,127,157 |
