# Global bindings in classic page scripts

On `6d1fe0b8` the independent Richards unit was 95,150 Wasm bytes. Round two took it to 112,012. The shared-slot implementation is **96,972 bytes**, 1.91% above main. Templating is **68,728 bytes**, 1.08% above main. Median full native compilation increased 4.21% and 2.50%, respectively, across 25 alternating pairs against main. Richards reached +6.10% in the separate three-way comparison and +4.70% on another core.

A native own-data read now costs **13 instructions over a local** and a register-RHS store **24**. Round two cost 10 and 36. The interpreted differences are **61 and 110**, previously 38 and 253. The shorter bytecode improves both complete interpreter iterations. On six alternating pairs the empty child-page loop fell from **12.09 to 10.38 ns**, 287 to 251 instructions.

## Independently linked scripts after the size reduction

The reference for this section is `6d1fe0b8`. The previous page-global implementation is `fd76e049`. The historical census and its measurements follow this section. The Browser tests here compile and link classic script units through the embedding API. The Zoo gate exercises the whole-program compiler.

### Binding slots

Each selected name has one nullable Wasm global in the unit. Its first successful fill creates a GC struct with a 32-bit epoch and a reference to the global object's actual data property. The generated reader takes the name operand and the current slot. It checks the epoch and loads the live value. On a miss a shared runtime import returns both the JavaScript value and the replacement slot on the Wasm stack. The site writes the slot back to its own global. Several names and sites share the same inlineable reader. A portable unit still supplies the canonical name assigned at link time.

An ordinary assignment keeps the environment obtained before evaluating its RHS. The runtime writer checks that environment, the epoch and the property's writable data flags. A plain register RHS permits a shorter sequence. The compiler recognizes the actual Wasm register move, checks that the saved environment has one use, and folds resolution and assignment. Inside a loop the hit performs the checked field store and its GC barrier inline. A miss resolves the name in the runtime. Calls, conversions, TDZ reads and computed expressions in the RHS keep their original order. Accessors, inherited properties, undeclared names and top-level lexicals retain ordinary lookup semantics.

Each selected name uses a 16-byte Wasmtime global definition, a 12-byte index/reset registration (plus shared vector capacity) and, after a positive fill, a 24-byte GC object on the default generational collector (12-byte header, two four-byte fields, eight-byte alignment). A rejected fill allocates no cell. Collection clears the unit global before tracing. The cell and any stale property it contains can then die. A live global property remains owned by the global object. A live decoded portable ownership record has another 12-byte tuple per slot, encoded as nine bytes in its serialized metadata. Sites share registrations and cells. The original tier-0 function header and site operand widths are unchanged. The interpreter stores its validated way in the existing cache word. It owns no reference to a property. No embedder API or installation policy change is required.

### Interpreter layout and stores

Round two added an interpreted global-read opcode, kept the dispatch locals `$index` and `$count` live in the added read handler, used dispatch locals for resolving and writing references, and fused a following register store in two extra handlers. The comparison with main shows a changed allocation of registers and stack slots across the dispatch function. The stack reservation fell from 1,168 to 656 bytes even though the empty loop's steady-state instruction count stayed at 287.

The current dispatcher has main's 1,168-byte reservation, 123,184 native bytes, entry address `0x94400`, and 12,594 static instructions referencing `%rsp`. Round two had 121,792 native bytes and 12,362 such instructions. Comparing disassemblies after normalizing code addresses leaves eight differing instructions out of 20,951. All eight use the same registers and opcode, with a field displacement of 0x118c in place of 0x1164. The count of static stack operands describes the whole function. It does not measure executed spills or establish a unique cause for the old timing difference.

The empty loop also contained a redundant bytecode load. For a binary operation with a register left operand and a side-effect-free right operand, the emitter loaded the left operand into the accumulator. The RHS immediately overwrote it and the operator read the original register. Removing that load takes the empty loop from 287 to 251 retired instructions per iteration. Frame bindings still perform their TDZ read. A guarded global write with a register RHS can now use the existing cached-write bytecode. A hit validates the way, canonical name, active epoch, writable data flags and accessor representation, then stores the reference with its GC barrier. An arbitrary RHS still saves the original reference.

The actual empty-loop trace contains six indirect dispatches and 44 instructions in the increment helper on both main and round two. Their respective dispatch paths touch 23 and 26 distinct 64-byte instruction lines. Main executes 73 stack-addressed memory instructions, including 26 MOV stores. Round two executes 71 and 20. In the current trace there are five dispatches and 207 dispatch instructions, down from 243. The increment helper still takes 44 instructions. The new path touches 23 instruction lines and executes 62 stack-addressed memory instructions, including 22 MOV stores. A prototype that fused a register store into the cached-read handler saved six instructions on a read but changed register allocation across the dispatcher and increased the empty-loop time. These counts are for one traced iteration on x86-64.

### Unit costs

Sizes and compile times for the original round-two artifacts are preserved alongside their original timings below. The main and current columns in this table are a fresh comparison. The full native compiler received the exact independently linked Wasm on CPU 14 with one compiler thread. The application rows use 25 alternating pairs, and the small units use seven. Native text includes alignment.

| Unit | Wasm bytes, main → current | Change | Native text bytes, main → current | Native CPU ms, main → current |
|---|---:|---:|---:|---:|
| Read probe | 6,656 → 6,982 | +4.90% | 12,288 → 12,288 | 8 → 8 |
| Write probe | 6,662 → 7,019 | +5.36% | 12,288 → 12,288 | 8 → 8 |
| Templating | 67,992 → 68,728 | +1.08% | 139,264 → 139,264 | 80 → 82 |
| Richards | 95,150 → 96,972 | +1.91% | 196,608 → 204,800 | 190 → 198 |

For Richards, round two emitted 98 per-name helpers containing 30,979 native bytes and 233,472 bytes of total native text. The current unit has 42 distinct slots and one 109-byte native reader (40 Wasm body bytes). Templating has ten slots and the same one reader. The isolated write unit has one slot and one 180-byte native fast-store body (63 Wasm bytes). The small units show the fixed cost of importing the record ABI. The shared Browser runtime changed from 2,126,256 to 2,128,011 Wasm bytes, 10,133,504 to 10,141,696 native text bytes and 14,830,896 to 14,846,288 serialized bytes.

### Access instructions in the embedding API

Each cell shows main → current retired user instructions per iteration, including the matched loop. The middle columns are the third call after synchronous promotion. The eager and interpreter columns use the median of three calls. On a plain object-backed read or register-RHS write both Browser realms give the same result.

| Body | First tier 0 | Child tier 0 | First promoted | Child promoted | First eager | Child eager |
|---|---:|---:|---:|---:|---:|---:|
| `x=v` | 332 → 296 | 332 → 296 | 30 → 30 | 30 → 30 | 30 → 30 | 30 → 30 |
| `x=ObjG` | 408 → 357 | 408 → 357 | 40 → 43 | 40 → 43 | 90 → 43 | 90 → 43 |
| `x=LexG` | 496 → 460 | 496 → 460 | 226 → 247 | 226 → 247 | 185 → 185 | 185 → 185 |
| `x=ConstG` | 496 → 460 | 496 → 460 | 226 → 247 | 226 → 247 | 185 → 185 | 185 → 185 |
| `x=Math` | 408 → 357 | 408 → 357 | 40 → 43 | 40 → 43 | 90 → 43 | 90 → 43 |
| `x=implicitG` | 408 → 357 | 408 → 357 | 40 → 43 | 40 → 43 | 90 → 43 | 90 → 43 |
| `x=FuncG` | 408 → 357 | 408 → 357 | 40 → 43 | 40 → 43 | 90 → 43 | 90 → 43 |
| `w=v` | 332 → 296 | 332 → 296 | 30 → 30 | 30 → 30 | 30 → 30 | 30 → 30 |
| `ObjG=v` | 653 → 406 | 653 → 406 | 242 → 54 | 242 → 54 | 242 → 54 | 242 → 54 |
| `LexG=v` | 689 → 599 | 689 → 599 | 278 → 413 | 278 → 413 | 278 → 278 | 278 → 278 |
| `implicitG=v` | 1692 → 406 | 1960 → 406 | 1337 → 54 | 1605 → 54 | 1337 → 54 | 1605 → 54 |
| `x=f(v)` | 678 → 642 | 683 → 647 | 146 → 146 | 146 → 146 | 146 → 146 | 146 → 146 |
| `x=FuncG(v)` | 754 → 703 | 759 → 708 | 154 → 159 | 154 → 159 | 143 → 96 | 143 → 96 |
| `x=LexFn(v)` | 842 → 806 | 847 → 811 | 341 → 364 | 341 → 364 | 298 → 298 | 298 → 298 |
| `x=implicitFn(v)` | 754 → 703 | 759 → 708 | 154 → 159 | 154 → 159 | 203 → 159 | 203 → 159 |
| `x=b(v)` | 809 → 773 | 809 → 773 | 207 → 207 | 207 → 207 | 207 → 207 | 207 → 207 |
| `x=Object(v)` | 885 → 834 | 885 → 834 | 215 → 220 | 215 → 220 | 264 → 220 | 264 → 220 |
| `x=typeof v` | 465 → 429 | 465 → 429 | 126 → 126 | 126 → 126 | 126 → 126 | 126 → 126 |
| `x=typeof ObjG` | 1105 → 1069 | 1105 → 1069 | 781 → 781 | 781 → 781 | 781 → 781 | 781 → 781 |
| `x=typeof LexG` | 718 → 682 | 718 → 682 | 394 → 394 | 394 → 394 | 394 → 394 | 394 → 394 |
| `x=typeof missingG` | 928 → 892 | 1083 → 1047 | 604 → 604 | 759 → 759 | 604 → 604 | 759 → 759 |
| `x=typeof Math` | 1105 → 1069 | 1105 → 1069 | 781 → 781 | 781 → 781 | 781 → 781 | 781 → 781 |

In the native child trace all 43 read and all 54 write instructions execute in the caller. On a read, three instructions load and null-check the slot, five load and compare the two epochs and branch, and two load the actual property and its current value. One jump, one slot writeback and one result store complete the 13 instructions above a local. The write's 24 include the live descriptor-mask check, field store, address calculation, card-table lookup and dirty-card byte store. The declared identity call takes 68 in the caller and 28 in the existing direct-target guard. Tier 0 spends 260 in the dispatcher, 53 in the cached-read handler and 44 in the increment on a read. A write takes 265, 97 and 44 respectively. The old separate 56-instruction reference resolution and 82-instruction generic cached writer are absent from that write. The identity case takes 576 in dispatch, 53 in the read handler, 35 in receiver handling and 44 in the increment. Keeping the shared interpreter handler out of dispatch costs 23 extra instructions on a read relative to round two's matched local. The native read gives back three instructions. A promoted site that discovers a lexical at runtime can repeatedly miss the positive-only slot. Its let read costs 247 and its write 413, versus 226 and 304 in round two. Eager code sees the declared lexical and keeps the ordinary 185/278 paths. The census recorded zero top-level lexical writes in steady state.

### Exceptional paths and mutable callees

The same comparison uses 10,000 iterations for these cases. The checked JS driver verifies the expected error count or returned value.

| Body | First tier 0 | Child tier 0 | First promoted | Child promoted | First eager | Child eager |
|---|---:|---:|---:|---:|---:|---:|
| `builtinWrite` | 653 → 406 | 653 → 406 | 239 → 56 | 239 → 56 | 239 → 56 | 239 → 56 |
| `builtinWriteLocal` | 332 → 296 | 332 → 296 | 25 → 25 | 25 → 25 | 25 → 25 | 25 → 25 |
| `callMiss` | 11139 → 11411 | 10773 → 11045 | 9902 → 9204 | 9536 → 8837 | 9209 → 9224 | 8872 → 8887 |
| `captureCall` | 734 → 698 | 739 → 703 | 150 → 150 | 150 → 150 | 88 → 88 | 88 → 88 |
| `constWrite` | 9735 → 9800 | 9795 → 9860 | 7580 → 8370 | 7662 → 8452 | 7611 → 7611 | 7669 → 7669 |
| `create` | 11019 → 11024 | 10466 → 10470 | 10651 → 10670 | 10098 → 10116 | 10533 → 10669 | 9981 → 10116 |
| `createProperty` | 10216 → 10257 | 9892 → 9933 | 9878 → 9856 | 9554 → 9531 | 9794 → 9888 | 9470 → 9563 |
| `deleteMissing` | 1547 → 1496 | 1386 → 1335 | 1092 → 1095 | 931 → 934 | 1143 → 1095 | 982 → 934 |
| `globalCall` | 754 → 703 | 759 → 708 | 154 → 159 | 154 → 159 | 143 → 96 | 143 → 96 |
| `nonCallable` | 8785 → 8770 | 8844 → 8829 | 6509 → 6514 | 6569 → 6573 | 6573 → 6532 | 6631 → 6591 |
| `readMiss` | 11080 → 11352 | 10714 → 10986 | 9880 → 9191 | 9514 → 8824 | 9203 → 9221 | 8866 → 8884 |
| `strictMiss` | 9218 → 9223 | 9019 → 9024 | 7120 → 7910 | 6921 → 7710 | 7160 → 7949 | 6990 → 7779 |

### Control turns

The six alternating child-realm pairs on CPU 9 used seven samples per process. The individual per-process minima for the empty loop, in ns, were 12.63 → 10.55, 12.86 → 10.64, 12.48 → 10.72, 12.29 → 10.38, 12.59 → 10.45 and 12.09 → 10.58. Median process minima for empty / identity / store were 12.53 / 44.72 / 27.24 on main and 10.56 / 39.70 / 16.85 on the candidate. The corresponding overall minima were 12.09 / 43.84 / 27.02 and 10.38 / 39.22 / 16.71.

The full policy table uses the original two opposite-order pairs on CPU 14, seven samples per process, with the managed worker on CPU 12. Entries show minimum ns and median user instructions per iteration. For manual background installation, both the loop and callee execute interpreted during the measured turn. The host drains and installs before entering the next turn. Eager runs are native throughout. Synchronous and managed runs can promote between calls. The numeric controls expose the cost of sharing the general writer. In the native child, round two needed 107 instructions for the numeric sink and 166 for the identity plus assignment. The current counts are 136 and 205. Main needed 273 and 385. The checked plain-object register store in the access table takes the narrower fused path.

| Realm | Policy | Phase | Empty ns / instructions | Identity ns / instructions | Store ns / instructions |
|---|---|---|---:|---:|---:|
| child | inf | turn | 12.52 / 287 → 10.68 / 251 | 44.52 / 1,054 → 40.29 / 962 | 26.83 / 648 → 17.00 / 401 |
| child | bg10000 | turn | 11.79 / 287 → 10.87 / 251 | 44.66 / 1,054 → 40.09 / 962 | 27.84 / 648 → 17.00 / 401 |
| child | bg1000 | turn | 12.52 / 287 → 10.34 / 251 | 45.01 / 1,054 → 40.88 / 962 | 27.37 / 648 → 17.19 / 401 |
| child | bg10000 | next | 2.39 / 28 → 2.39 / 28 | 13.15 / 339 → 7.82 / 207 | 10.35 / 273 → 5.04 / 136 |
| child | bg1000 | next | 2.40 / 28 → 2.39 / 28 | 13.18 / 339 → 7.92 / 207 | 10.43 / 273 → 5.04 / 136 |
| child | sync | turn | 2.38 / 28 → 2.39 / 28 | 16.00 / 400 → 10.58 / 263 | 10.44 / 273 → 5.08 / 136 |
| child | native | turn | 2.37 / 28 → 2.37 / 28 | 14.51 / 385 → 7.99 / 205 | 10.47 / 273 → 5.07 / 136 |
| child | managed | turn | 2.41 / 28 → 2.41 / 28 | 15.89 / 400 → 10.80 / 263 | 11.12 / 273 → 5.14 / 136 |
| child | managed | next | 2.41 / 28 → 2.41 / 28 | 15.82 / 400 → 10.64 / 263 | 11.09 / 273 → 5.15 / 136 |
| first | inf | turn | 12.56 / 287 → 10.77 / 251 | 45.63 / 1,049 → 40.06 / 957 | 27.63 / 648 → 16.02 / 401 |
| first | bg10000 | turn | 12.77 / 287 → 10.74 / 251 | 44.27 / 1,049 → 41.54 / 957 | 27.67 / 648 → 17.21 / 401 |
| first | bg1000 | turn | 12.81 / 287 → 10.63 / 251 | 45.00 / 1,049 → 40.45 / 957 | 27.79 / 648 → 16.96 / 401 |
| first | bg10000 | next | 2.41 / 28 → 2.39 / 28 | 13.50 / 339 → 7.93 / 207 | 10.42 / 273 → 5.05 / 136 |
| first | bg1000 | next | 2.43 / 28 → 2.41 / 28 | 13.34 / 339 → 8.04 / 207 | 10.56 / 273 → 5.10 / 136 |
| first | sync | turn | 2.39 / 28 → 2.39 / 28 | 15.88 / 400 → 10.75 / 263 | 10.74 / 273 → 5.12 / 136 |
| first | native | turn | 2.41 / 28 → 2.40 / 28 | 15.05 / 385 → 8.12 / 205 | 10.77 / 273 → 5.12 / 136 |
| first | managed | turn | 2.43 / 28 → 2.42 / 28 | 15.90 / 400 → 10.77 / 263 | 10.48 / 273 → 5.13 / 136 |
| first | managed | next | 2.42 / 28 → 2.41 / 28 | 15.88 / 400 → 10.79 / 263 | 10.47 / 273 → 5.14 / 136 |
| script | inf | turn | 13.73 / 287 → 11.88 / 251 | 46.50 / 1,049 → 40.90 / 957 | 27.95 / 648 → 17.19 / 401 |
| script | bg10000 | turn | 12.71 / 287 → 11.31 / 251 | 47.03 / 1,049 → 42.42 / 957 | 28.45 / 648 → 18.32 / 401 |
| script | bg1000 | turn | 13.55 / 287 → 11.69 / 251 | 46.14 / 1,049 → 42.68 / 957 | 30.81 / 648 → 17.72 / 401 |
| script | bg10000 | next | 2.40 / 28 → 2.41 / 28 | 13.30 / 339 → 8.00 / 207 | 10.41 / 273 → 5.24 / 136 |
| script | bg1000 | next | 2.38 / 28 → 2.40 / 28 | 13.40 / 339 → 7.97 / 207 | 10.36 / 273 → 5.25 / 136 |
| script | sync | turn | 2.38 / 28 → 2.38 / 28 | 15.74 / 400 → 10.59 / 263 | 10.42 / 273 → 5.28 / 136 |
| script | native | turn | 2.38 / 28 → 2.37 / 28 | 14.77 / 385 → 8.02 / 205 | 10.43 / 273 → 5.07 / 136 |
| script | managed | turn | 2.40 / 28 → 2.38 / 28 | 15.81 / 400 → 10.61 / 263 | 10.41 / 273 → 5.28 / 136 |
| script | managed | next | 2.40 / 28 → 2.37 / 28 | 15.83 / 400 → 10.67 / 263 | 10.41 / 273 → 5.28 / 136 |

### All 33 checked application and library fixtures

The figures are millions of retired user instructions and setup-subtracted guest milliseconds. Each driver ran in a child Browser realm with the page bridge installed. Matched one-work and zero-work runs used fresh Stores. Seven application and library fixtures use the median of three repetition-matched differences, and the remaining fixtures use one checked difference per configuration. Verification includes the async completion check for Prettier and app-async. The synchronous column includes promotion during an invocation. Small wall-time differences are sensitive to scheduling.

| Workload | N | Tier 0 M instructions | Synchronous M | Eager M | Guest ms, tier 0 / synchronous / eager |
|---|---:|---:|---:|---:|---:|
| app-async | 1 | 286.40 → 285.45 (-0.3%) | 292.60 → 291.64 (-0.3%) | 159.95 → 159.30 (-0.4%) | 24.55 → 26.01 / 39.03 → 41.07 / 10.39 → 10.41 |
| app-classes | 1 | 502.68 → 500.68 (-0.4%) | 458.47 → 456.69 (-0.4%) | 223.02 → 221.03 (-0.9%) | 33.45 → 38.78 / 96.38 → 96.40 / 11.15 → 11.37 |
| app-eventloop | 1 | 899.53 → 889.80 (-1.1%) | 668.92 → 664.54 (-0.7%) | 327.18 → 324.77 (-0.7%) | 60.90 → 74.46 / 134.23 → 144.37 / 22.12 → 22.00 |
| app-functional | 1 | 1,039.53 → 1,038.65 (-0.1%) | 598.57 → 598.05 (-0.1%) | 314.19 → 312.08 (-0.7%) | 57.43 → 67.75 / 114.66 → 115.15 / 17.75 → 17.95 |
| app-generators | 1 | 1,299.33 → 1,295.85 (-0.3%) | 1,248.96 → 1,246.26 (-0.2%) | 1,173.49 → 1,172.75 (-0.1%) | 84.42 → 87.73 / 208.60 → 210.06 / 67.34 → 67.93 |
| app-json | 1 | 1,580.69 → 1,570.86 (-0.6%) | 1,162.27 → 1,160.48 (-0.2%) | 1,057.29 → 1,049.54 (-0.7%) | 99.73 → 112.55 / 108.87 → 103.04 / 64.02 → 63.06 |
| app-mapset | 1 | 1,288.59 → 1,284.37 (-0.3%) | 1,220.20 → 1,216.11 (-0.3%) | 418.48 → 418.48 (-0.0%) | 74.84 → 88.59 / 99.76 → 107.80 / 23.62 → 23.23 |
| app-number | 1 | 2,177.67 → 2,065.69 (-5.1%) | 2,073.65 → 1,967.46 (-5.1%) | 674.41 → 660.52 (-2.1%) | 130.05 → 176.48 / 169.87 → 233.86 / 58.85 → 39.32 |
| app-objects | 1 | 721.00 → 717.67 (-0.5%) | 397.62 → 397.39 (-0.1%) | 352.72 → 351.36 (-0.4%) | 40.61 → 49.61 / 92.83 → 81.88 / 18.79 → 18.73 |
| app-proxy | 1 | 1,204.35 → 1,185.55 (-1.6%) | 916.69 → 909.65 (-0.8%) | 609.40 → 606.19 (-0.5%) | 79.73 → 85.74 / 123.63 → 123.84 / 38.40 → 38.24 |
| app-templating | 1 | 3,419.85 → 3,375.11 (-1.3%) | 932.07 → 934.96 (+0.3%) | 860.16 → 819.35 (-4.7%) | 189.06 → 221.20 / 60.28 → 98.93 / 49.65 → 44.64 |
| app-text | 1 | 1,282.71 → 1,274.73 (-0.6%) | 683.51 → 683.57 (+0.0%) | 646.36 → 643.07 (-0.5%) | 75.27 → 69.91 / 90.99 → 110.81 / 36.55 → 33.12 |
| app-typedarray | 1 | 3,454.39 → 3,361.13 (-2.7%) | 2,780.01 → 2,709.32 (-2.5%) | 1,209.67 → 1,188.60 (-1.7%) | 176.69 → 309.23 / 202.79 → 305.88 / 53.95 → 53.18 |
| app-vdom | 1 | 2,257.34 → 2,237.19 (-0.9%) | 1,250.75 → 1,246.39 (-0.3%) | 632.06 → 626.77 (-0.8%) | 124.73 → 150.34 / 230.35 → 222.63 / 35.21 → 46.77 |
| handlebars | 1 | 2,599.92 → 2,597.88 (-0.1%) | 1,432.88 → 1,432.66 (-0.0%) | 1,443.65 → 1,444.20 (+0.0%) | 197.14 → 203.02 / 92.49 → 172.83 / 185.92 → 128.95 |
| jquery | 1 | 17.06 → 17.06 (-0.0%) | 17.06 → 17.06 (-0.0%) | 16.88 → 16.89 (+0.0%) | 7.68 → 3.40 / 2.72 → 2.03 / 2.00 → 3.23 |
| tooling-acorn | 1 | 11,255.54 → 11,153.41 (-0.9%) | 4,081.07 → 4,085.05 (+0.1%) | 4,002.00 → 3,953.03 (-1.2%) | 980.66 → 1,026.21 / 698.41 → 685.84 / 337.94 → 340.93 |
| tooling-babel-parser | 1 | 15,728.28 → 15,636.83 (-0.6%) | 8,532.39 → 8,492.76 (-0.5%) | 5,821.87 → 5,762.46 (-1.0%) | 1,473.50 → 1,505.37 / 1,667.72 → 1,621.02 / 570.22 → 681.46 |
| tooling-csso | 1 | 16,658.98 → 16,593.87 (-0.4%) | 9,153.19 → 9,142.45 (-0.1%) | 4,982.96 → 4,974.22 (-0.2%) | 1,801.65 → 1,621.51 / 1,722.49 → 1,530.29 / 564.55 → 416.12 |
| tooling-esprima | 1 | 15,290.14 → 15,055.15 (-1.5%) | 7,805.58 → 7,776.48 (-0.4%) | 5,823.43 → 5,742.02 (-1.4%) | 1,156.86 → 1,323.70 / 1,443.53 → 1,364.46 / 382.83 → 520.31 |
| tooling-marked | 1 | 1,207.87 → 1,206.08 (-0.1%) | 1,212.39 → 1,210.55 (-0.2%) | 718.14 → 712.51 (-0.8%) | 74.41 → 137.94 / 91.14 → 117.49 / 64.64 → 42.90 |
| tooling-postcss | 1 | 4,949.18 → 4,949.43 (+0.0%) | 4,319.73 → 4,316.20 (-0.1%) | 1,605.03 → 1,591.63 (-0.8%) | 336.27 → 536.35 / 553.71 → 591.14 / 236.57 → 109.56 |
| tooling-prettier | 1 | 13,996.88 → 13,962.71 (-0.2%) | 10,308.35 → 10,291.45 (-0.2%) | 5,186.73 → 5,150.99 (-0.7%) | 1,416.34 → 1,468.92 / 2,051.19 → 2,100.90 / 633.97 → 330.90 |
| tooling-source-map | 1 | 10,751.12 → 10,551.23 (-1.9%) | 5,362.51 → 5,336.48 (-0.5%) | 3,817.76 → 3,795.22 (-0.6%) | 848.37 → 1,020.68 / 1,008.35 → 862.72 / 342.36 → 267.85 |
| tooling-terser | 1 | 9,117.30 → 9,100.00 (-0.2%) | 7,134.64 → 7,128.49 (-0.1%) | 3,976.97 → 3,974.86 (-0.1%) | 855.60 → 838.67 / 1,633.63 → 1,622.53 / 439.19 → 511.02 |
| tooling-typescript-transpile | 1 | 5,239.83 → 5,229.12 (-0.2%) | 4,949.56 → 4,943.18 (-0.1%) | 1,096.40 → 1,094.04 (-0.2%) | 837.09 → 742.60 / 1,217.77 → 1,202.67 / 150.15 → 76.65 |
| tooling-uglify | 1 | 15,434.49 → 15,397.25 (-0.2%) | 11,663.89 → 11,643.12 (-0.2%) | 7,084.11 → 7,082.12 (-0.0%) | 1,362.56 → 1,235.17 / 2,380.01 → 2,283.39 / 527.77 → 532.20 |
| zoo-crypto | 1 | 3,884.62 → 3,661.63 (-5.7%) | 945.53 → 940.73 (-0.5%) | 774.43 → 771.03 (-0.4%) | 312.44 → 319.92 / 109.99 → 112.68 / 35.55 → 37.24 |
| zoo-deltablue | 1 | 176.61 → 175.92 (-0.4%) | 171.98 → 171.16 (-0.5%) | 53.29 → 51.56 (-3.2%) | 10.65 → 10.93 / 70.98 → 63.83 / 2.76 → 2.70 |
| zoo-navier-stokes | 1 | 2,829.65 → 2,807.95 (-0.8%) | 1,637.49 → 1,630.09 (-0.5%) | 530.07 → 529.95 (-0.0%) | 132.01 → 169.97 / 148.73 → 258.40 / 23.05 → 23.07 |
| zoo-raytrace | 1 | 957.03 → 954.36 (-0.3%) | 607.30 → 604.67 (-0.4%) | 317.17 → 312.44 (-1.5%) | 64.88 → 118.45 / 105.82 → 107.65 / 19.55 → 35.05 |
| zoo-richards | 1 | 93.37 → 92.30 (-1.1%) | 97.22 → 95.93 (-1.3%) | 29.48 → 28.24 (-4.2%) | 5.27 → 6.00 / 16.71 → 15.49 / 1.40 → 1.30 |
| zoo-splay | 1 | 69.51 → 68.45 (-1.5%) | 52.37 → 51.74 (-1.2%) | 20.96 → 24.80 (+18.3%) | −12.73 → −2.33 / 12.72 → 12.81 / 68.41 → −1.56 |

The eager Splay estimate subtracts two fresh-Store measurements. The original main and current one-work runs took 2,141.04M and 2,112.97M instructions. Their zero-work runs took 2,120.08M and 2,088.17M. Both complete runs improved, with the larger reduction in the zero-work run. The negative millisecond entry is a subtraction residual. Six more pairs reproduced the instruction residual, 20.95M → 24.80M (+18.37%). Moving the same setup into a warm-up turn before timing the checked work gave 20.962M → 20.650M (−1.49%) and median differences of 3.06 → 2.20 ms. The experiment isolates the work after setup but does not identify which setup activity accounts for the difference.

jQuery and Handlebars each changed by less than 0.1% in instructions in every tier. In the single-work drivers, interpreted Crypto used 5.7% fewer instructions, interpreted app-number used 5.1% fewer, and eager templating used 4.7% fewer.

### Published application iteration counts

These six fixtures also ran at their published iteration counts with their original digest checks. Each row subtracts the corresponding zero-work driver. Synchronous measurements include any promotions during that measured invocation.

| Workload | N | Tier 0 M instructions | Synchronous M | Eager M | Eager ms |
|---|---:|---:|---:|---:|---:|
| app-functional | 40 | 39,511.85 → 39,476.84 (-0.1%) | 16,090.42 → 16,094.51 (+0.0%) | 12,736.00 → 12,649.84 (-0.7%) | 729.51 → 707.04 |
| app-objects | 30 | 21,668.00 → 21,569.15 (-0.5%) | 11,176.58 → 11,178.03 (+0.0%) | 10,748.09 → 10,707.52 (-0.4%) | 587.99 → 551.22 |
| app-templating | 30 | 17,184.40 → 17,067.00 (-0.7%) | 9,572.65 → 9,576.36 (+0.0%) | 8,805.53 → 8,733.46 (-0.8%) | 760.53 → 529.65 |
| app-text | 12 | 15,408.76 → 15,311.31 (-0.6%) | 8,174.17 → 8,166.73 (-0.1%) | 7,735.82 → 7,696.29 (-0.5%) | 454.48 → 485.24 |
| tooling-acorn | 4 | 31,632.20 → 31,327.63 (-1.0%) | 14,810.52 → 14,781.94 (-0.2%) | 10,547.03 → 10,493.16 (-0.5%) | 778.44 → 731.95 |
| zoo-richards | 300 | 27,055.71 → 26,733.42 (-1.2%) | 8,015.38 → 8,075.25 (+0.7%) | 8,816.95 → 8,442.60 (-4.2%) | 404.58 → 468.77 |

At published iteration counts, eager Richards used 4.25% fewer instructions and templating used 0.82% fewer. On Richards, tier 0 used 1.19% fewer and synchronous promotion used 0.75% more.

### Correctness and whole-program gate

The JS regressions passed (908), the library tests passed (707, 36 ignored) and all 29 CLI tests passed. Both interpreter corpus runs enabled encoding verification.

| Threshold | Cases | Interpreter entries | Compilations | Failures |
|---|---:|---:|---:|---:|
| 2 | 1,816 | 132,396 | 9,672 | 0 |
| inf | 1,816 | 26,807,829 | 0 | 0 |

The gate used the supplied `main-6d1fe0b8-ferroscript` binary. Changes below are relative to that reference.

| Zoo | Run instructions | Score | Compile CPU time | Wasm size | Byte-identical Wasm |
|---|---:|---:|---:|---:|---|
| richards | +0.00% | -2.36% | -0.36% | +0.05% | no |
| deltablue | -0.00% | -1.67% | -0.75% | +0.05% | no |
| crypto | -0.01% | -2.52% | +0.72% | -0.01% | no |
| navier-stokes | -0.00% | +0.94% | -0.20% | +0.05% | no |
| raytrace | -0.00% | -0.11% | -0.62% | +0.05% | no |
| splay | -0.00% | -2.07% | +3.97% | +0.06% | no |

All gate limits passed.

### Direct comparison with the round-two artifacts

A separate run compiled the retained round-two Wasm under the same conditions as main and the current unit. Each fixture used all six orders of the three binaries, repeated three times. Times are median full native compilation CPU ms. The serialized image includes the aligned text and metadata.

| Unit | CPU ms, main / round two / current | Serialized bytes, main / round two / current |
|---|---:|---:|
| app-templating-1 | 83 / 89.5 / 85.5 | 219,568 / 231,088 / 220,000 |
| zoo-richards-1 | 123 / 148 / 130.5 | 306,416 / 363,840 / 315,424 |

On CPU 14, the ratio of the three-way median times puts Richards 6.10% above main and templating 3.01% above main. The primary 25-pair ratios were +4.21% and +2.50%. Across all 43 CPU-14 comparisons, the median of paired percentage changes was +4.21% and +2.50%. In a further ten alternating pairs on CPU 9, native compilation took 117 → 122.5 ms for Richards (+4.70%) and 78 → 81 ms for templating (+3.85%). Retired instructions for the entire compiler probe, including startup and serialization outside the compile timer, increased 5.20% and 2.37%, respectively. Richards met the 5% time target in two of the three comparisons.

Raw inputs, paired output and hardware traces for this revision are under `target/global-bindings/r3`. The source fixtures are shared with the original census.

---

## Round-two study and historical measurements

In the round-two build a warm native page-global read cost 10 instructions above a matched local loop, a write 36. Previously they cost 60 and 212. In tier 0 those costs fell from 76 to 38 and from 321 to 253. A native call to a top-level identity uses the same 28-instruction target guard as a mutable captured function. No embedder API change is required.

On a Browser child page the interpreted identity control fell from 44.97 to 39.80 ns in six paired runs. The interpreted empty loop rose from 12.26 to 13.76 ns with unchanged instruction count. After a between-turn install the identity control fell from 13.62 to 6.08 ns. The largest full-size eager application benefit was Richards at 6.4% fewer instructions, at the cost of 16,862 extra bytes in its independently linked script unit.

Richards is the clearest application case. One checked run reads a property-backed global binding 41,287 times, mostly task-state flags. A full Handlebars TodoMVC pass renders 20,000 rows, checksums to 7,564,000 and adds just 299 global identifier reads, all of `Object`. One Octane jQuery 1.7.2 load and grep adds 80 operations across its driver, evaluated source and mock document. In the application and tooling suites the dominant global identifiers are built-ins, particularly `Math`, `Object` and `Array`. Most library-private functions are captures of an IIFE.

## Baseline execution counts and cost estimates

The baseline is `f9b90700`. Each row subtracts an otherwise identical zero-iteration launch from one checked workload iteration. Handlebars runs all 300 renders in that iteration. Acorn parses the full jQuery input. The separate jQuery row executes the library. The digest is computed once and is included. The treatment matters for app-templating, where the digest itself reads `Math` 828,306 times.

The census parsed each classic script with Acorn, resolved identifier references with eslint-scope, instrumented the expression at each global reference and executed the transformed source in Ferroscript. It retained the callee reference, made ASI boundaries explicit and counted missing-name `typeof` at the unary expression. It also instrumented the actual salt-zero indirectly evaluated jQuery source and the template bodies generated through `Function` in Handlebars. Per-name counters and output digests agreed between interpreter-only and eager execution in all 33 workloads. Uninstrumented source supplied the PMU counts. Member calls such as `Math.imul(x,y)` count as one read of the global binding. Bare calls and constructors are grouped in the calls columns. Compound assignment counts a read and a write. Constants here are reads of `undefined`, `Infinity` and `NaN`, which may fold to literals. Declaration initializers are counted separately from subsequent writes.

The percentage columns **estimate marginal global-binding instructions** in a warm-cache CLI run. For each workload and tier, multiply each kind's count by a matched global-minus-local instruction cost, then divide by the measured user instructions for that workload minus its control. A call contributes only the lookup, since the cost of entering and executing the function also exists with a local callee. Constants contribute zero. The CLI already used native per-name records on this revision. The measured CLI plain read costs are 77 in tier 0 and 10 in eager or warm promoted code. Plain writes are 318, 49 and 212 respectively. The promoted interval shows the result of pricing all operations at the warmed native rate and at the interpreter rate with the actual mixed-run denominator. It describes sensitivity to when installation happened. These are workload estimates, since a source reference may fold, get hoisted or miss a cache. A separate direct Browser profile below measures the linked-script path, which was substantially more expensive.

| Workload | Object R | W | Calls + new | Built-in R | Calls + new | Constants | Tier 0 % | Promoted %* | Eager % |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| app-async | 2 | 0 | 2 | 12,282 | 1,097 | 1 | 0.376 | 0.05–0.38 | 0.092 |
| app-classes | 2 | 0 | 2 | 43,316 | 630 | 302 | 0.694 | 0.10–0.78 | 0.215 |
| app-eventloop | 2 | 0 | 2 | 45,925 | 8,079 | 20 | 0.481 | 0.09–0.66 | 0.179 |
| app-functional | 2 | 0 | 2 | 43,959 | 2,683 | 0 | 0.378 | 0.06–0.45 | 0.157 |
| app-generators | 2 | 0 | 2 | 21,644 | 302 | 0 | 0.132 | 0.02–0.14 | 0.019 |
| app-json | 2 | 0 | 2 | 21,860 | 18,134 | 5,045 | 0.195 | 0.04–0.34 | 0.040 |
| app-mapset | 2 | 0 | 2 | 1,401 | 25 | 32,727 | 0.010 | 0.00–0.01 | 0.003 |
| app-number | 2 | 0 | 2 | 363,089 | 23,340 | 1 | 1.398 | 0.19–1.45 | 0.604 |
| app-objects | 2 | 0 | 2 | 31,403 | 1,222 | 16,250 | 0.380 | 0.06–0.44 | 0.099 |
| app-proxy | 2 | 0 | 2 | 61,631 | 13,671 | 0 | 0.489 | 0.08–0.65 | 0.128 |
| app-templating | 2 | 0 | 2 | 831,307 | 21,804 | 3,000 | 1.975 | 0.61–4.73 | 1.103 |
| app-text | 2 | 0 | 2 | 87,789 | 2,100 | 0 | 0.560 | 0.09–0.66 | 0.147 |
| app-typedarray | 2 | 0 | 2 | 474,145 | 37 | 0 | 1.076 | 0.17–1.32 | 0.409 |
| app-vdom | 2 | 0 | 2 | 101,036 | 10,625 | 2,684 | 0.405 | 0.10–0.78 | 0.198 |
| handlebars | 0 | 0 | 0 | 299 | 0 | 0 | 0.001 | 0.00–0.00 | 0.000 |
| jquery | 8 | 1 | 34 | 14 | 20 | 0 | 0.006 | 0.00–0.01 | 0.000 |
| tooling-acorn | 5 | 0 | 2 | 1,428,726 | 66,076 | 3,210 | 0.948 | 0.22–1.72 | 0.339 |
| tooling-babel-parser | 5 | 0 | 2 | 1,543,505 | 73,415 | 44,192 | 0.822 | 0.19–1.43 | 0.305 |
| tooling-csso | 5 | 0 | 2 | 240,258 | 11,031 | 0 | 0.124 | 0.03–0.23 | 0.058 |
| tooling-esprima | 7 | 0 | 2 | 1,708,755 | 70,410 | 0 | 0.930 | 0.22–1.68 | 0.331 |
| tooling-marked | 5 | 0 | 2 | 127,040 | 257 | 0 | 0.825 | 0.11–0.82 | 0.183 |
| tooling-postcss | 4 | 0 | 3 | 310,181 | 1 | 97 | 0.510 | 0.08–0.58 | 0.222 |
| tooling-prettier | 7 | 0 | 2 | 793,218 | 4,437 | 0 | 0.465 | 0.08–0.65 | 0.177 |
| tooling-source-map | 5 | 0 | 2 | 458,380 | 61,181 | 0 | 0.391 | 0.10–0.78 | 0.148 |
| tooling-terser | 5 | 0 | 2 | 53,445 | 27,636 | 165,915 | 0.082 | 0.01–0.11 | 0.030 |
| tooling-typescript-transpile | 9 | 0 | 2 | 51,499 | 659 | 0 | 0.087 | 0.01–0.09 | 0.055 |
| tooling-uglify | 5 | 0 | 2 | 69,677 | 486 | 9,707 | 0.043 | 0.01–0.06 | 0.016 |
| zoo-crypto | 80,578 | 264 | 3,531 | 1,502 | 91 | 0 | 0.176 | 0.10–0.73 | 0.112 |
| zoo-deltablue | 34,937 | 2 | 1,458 | 0 | 834 | 0 | 1.751 | 0.24–1.83 | 0.763 |
| zoo-navier-stokes | 8 | 4 | 3 | 2 | 0 | 0 | 0.000 | 0.00–0.00 | 0.000 |
| zoo-raytrace | 98,363 | 21 | 2 | 10,632 | 2 | 0 | 0.968 | 0.21–1.59 | 0.464 |
| zoo-richards | 41,287 | 0 | 23 | 0 | 9 | 0 | 3.498 | 0.44–3.39 | 1.675 |
| zoo-splay | 969 | 6 | 5,203 | 80 | 80 | 0 | 0.721 | 0.13–0.98 | 0.305 |

There are zero top-level lexical reads, writes or calls, and zero assignments creating an undeclared name in this work-minus-setup table. Zoo Crypto additionally reads implicit names 20 times. jQuery additionally evaluates `typeof define` once and initializes two top-level variables. Its 34 object-backed calls comprise five bare calls and 29 constructors. Zoo Splay moves most of its work into setup. The following table gives the zero-iteration counts independently so a load-only application or library remains visible.

| Workload | Object R / W / calls / initializers | Built-in R / calls | typeof | Other |
|---|---:|---:|---:|---|
| app-async | 8 / 0 / 3 / 6 | 5 / 2 | 3 | — |
| app-classes | 8 / 0 / 3 / 6 | 15,008 / 3 | 3 | — |
| app-eventloop | 8 / 0 / 3 / 6 | 5 / 2 | 3 | — |
| app-functional | 8 / 0 / 3 / 6 | 69,271 / 2 | 3 | constant read 478 |
| app-generators | 8 / 0 / 3 / 6 | 3,009 / 4 | 3 | — |
| app-json | 8 / 0 / 3 / 6 | 86,426 / 952 | 3 | — |
| app-mapset | 8 / 0 / 3 / 6 | 222,347 / 4 | 3 | — |
| app-number | 8 / 0 / 3 / 6 | 5 / 2 | 3 | — |
| app-objects | 8 / 0 / 3 / 6 | 5,372 / 2 | 3 | — |
| app-proxy | 8 / 0 / 3 / 6 | 6 / 4 | 3 | — |
| app-templating | 8 / 0 / 3 / 6 | 57,027 / 2 | 3 | — |
| app-text | 8 / 0 / 3 / 6 | 132,158 / 2,561 | 3 | — |
| app-typedarray | 8 / 0 / 3 / 6 | 327,685 / 9 | 3 | — |
| app-vdom | 11 / 0 / 3 / 7 | 5 / 2 | 3 | — |
| handlebars | 0 / 0 / 1 / 0 | 246 / 1 | 3 | implicit read 1 |
| jquery | 30 / 2 / 4 / 6 | 1 / 1 | 1 | constant read 4, implicit write 1 |
| tooling-acorn | 8 / 0 / 3 / 8 | 11 / 17 | 4 | — |
| tooling-babel-parser | 8 / 0 / 3 / 8 | 341 / 16 | 3 | — |
| tooling-csso | 8 / 0 / 3 / 8 | 5,685 / 39 | 4 | — |
| tooling-esprima | 8 / 0 / 3 / 8 | 22 / 2 | 3 | — |
| tooling-marked | 8 / 0 / 3 / 8 | 10 / 49 | 4 | — |
| tooling-postcss | 109 / 0 / 92 / 36 | 8 / 9 | 3 | — |
| tooling-prettier | 8 / 0 / 3 / 10 | 100 / 118 | 3 | — |
| tooling-source-map | 8 / 0 / 3 / 8 | 13 / 2 | 4 | — |
| tooling-terser | 8 / 0 / 3 / 8 | 597 / 52 | 6 | constant read 1 |
| tooling-typescript-transpile | 8 / 0 / 3 / 8 | 43 / 1,682 | 7 | — |
| tooling-uglify | 8 / 0 / 3 / 8 | 762 / 197 | 6 | — |
| zoo-crypto | 1,600 / 529 / 14 / 18 | 261 / 6 | 4 | constant read 4, implicit call 1, implicit write 10 |
| zoo-deltablue | 116 / 0 / 12 / 12 | 6 / 3 | 4 | constant read 4, implicit write 1 |
| zoo-navier-stokes | 46 / 1 / 6 / 14 | 4 / 20 | 4 | constant read 4, implicit write 1 |
| zoo-raytrace | 102 / 0 / 5 / 12 | 7 / 2 | 18 | constant read 4, implicit write 1 |
| zoo-richards | 71 / 0 / 5 / 29 | 4 / 2 | 4 | constant read 4, implicit write 1 |
| zoo-splay | 57,655 / 1,202 / 520,406 / 17 | 8,004 / 8,002 | 4 | constant read 4, implicit write 1 |

A clean Browser child and the baseline CLI both confirmed that `alert` and `setupEngine` were initially absent and that `atob` and `btoa` were functions. The jQuery and Zoo harnesses each create `alert` during setup. Crypto also creates `setupEngine` and eight RSA parameter globals.

Across setup runs, the most frequent `typeof` operands were `print` (38), `globalThis` (32) and `performance` (32). Environment-detection probes included `Buffer` (3), `exports` (2), `process` (2) and `define` (1). Uglify also probed `atob` and `btoa` once each. Their presence depends on the host.

At the published cost-study repetition counts, app-objects executes 1,466,370 operations over 30 iterations, app-templating 1,662,576 over 30, app-functional 1,865,840 over 40, app-text 1,078,716 over 12, Acorn 1,512,050 over four and Richards 12,395,700 over 300. These totals include constant reads and the final digest. Multiplying the one-iteration row by N would overcount the digest.

### Direct linked-page profiles

A separate Browser child-realm run sampled retired user instructions every 750,013 instructions with frame-pointer call chains after compilation, linking and initialization. Sampling continues through process exit, so the small runs also include teardown in the denominator. The separate workload PMU measurements bracket the guest entry itself. Fractions below are observed samples in identified global binding helpers or in the global arm of the tier-0 cached-read handler (offsets 0x188–0x284 on the baseline host). Classification stops at the innermost JS or dispatch frame. Inlined native work, shared scope paths and the parts of dispatch that stage a read or write can escape attribution. A zero numerator means the classifier observed no such sample. It sets no upper bound on the cost of the global binding.

| Workload | Tier 0 % | Synchronous % | Eager % |
|---|---:|---:|---:|
| app-async | 0.00 (0/78) | 0.00 (0/168) | 0.00 (0/39) |
| app-classes | 0.89 (2/225) | 0.22 (1/451) | 0.00 (0/86) |
| app-eventloop | 0.00 (0/219) | 0.00 (0/515) | 0.00 (0/126) |
| app-functional | 0.00 (0/2,150) | 0.00 (0/2,049) | 1.29 (6/465) |
| app-generators | 0.00 (0/312) | 0.00 (0/1,111) | 0.00 (0/239) |
| app-json | 0.00 (0/463) | 0.00 (0/595) | 0.00 (0/341) |
| app-mapset | 0.00 (0/387) | 0.00 (0/523) | 4.48 (6/134) |
| app-number | 0.64 (3/466) | 0.44 (3/685) | 0.54 (1/185) |
| app-objects | 0.09 (1/1,077) | 0.00 (0/1,244) | 0.24 (4/1,680) |
| app-proxy | 0.38 (1/260) | 0.21 (1/484) | 0.00 (0/145) |
| app-templating | 0.16 (2/1,224) | 0.07 (1/1,367) | 2.16 (13/601) |
| app-text | 0.05 (1/1,819) | 0.06 (1/1,595) | 0.58 (5/862) |
| app-typedarray | 0.67 (9/1,335) | 0.14 (2/1,471) | 2.90 (9/310) |
| app-vdom | 0.22 (1/459) | 0.00 (0/894) | 0.00 (0/211) |
| handlebars | 0.00 (0/689) | 0.00 (0/1,101) | 0.00 (0/463) |
| jquery | 2.08 (1/48) | 0.00 (0/48) | 0.00 (0/48) |
| tooling-acorn | 0.26 (9/3,494) | 0.00 (0/4,989) | 1.67 (20/1,197) |
| tooling-babel-parser | 0.20 (7/3,457) | 0.15 (8/5,293) | 1.57 (31/1,974) |
| tooling-csso | 0.03 (1/3,907) | 0.00 (0/5,362) | 0.18 (3/1,700) |
| tooling-esprima | 0.12 (4/3,250) | 0.05 (2/4,180) | 1.51 (19/1,261) |
| tooling-marked | 0.42 (1/238) | 0.31 (1/326) | 1.35 (2/148) |
| tooling-postcss | 0.10 (1/1,035) | 0.18 (3/1,686) | 1.75 (6/343) |
| tooling-prettier | 0.30 (11/3,701) | 0.00 (0/6,075) | 0.84 (17/2,012) |
| tooling-source-map | 0.05 (1/2,182) | 0.00 (0/2,874) | 0.39 (4/1,026) |
| tooling-terser | 0.13 (3/2,310) | 0.09 (4/4,555) | 0.39 (3/763) |
| tooling-typescript-transpile | 0.00 (0/1,278) | 0.04 (1/2,826) | 0.74 (2/270) |
| tooling-uglify | 0.00 (0/3,841) | 0.01 (1/7,666) | 0.05 (1/1,895) |
| zoo-crypto | 0.12 (1/863) | 0.22 (1/459) | 0.65 (1/153) |
| zoo-deltablue | 0.00 (0/43) | 0.00 (0/298) | 0.00 (0/15) |
| zoo-navier-stokes | 0.00 (0/612) | 0.00 (0/701) | 0.00 (0/84) |
| zoo-raytrace | 0.98 (2/205) | 0.00 (0/432) | 0.00 (0/60) |
| zoo-richards | 0.58 (12/2,070) | 0.00 (0/1,509) | 4.64 (28/603) |
| zoo-splay | 0.45 (5/1,122) | 0.09 (1/1,126) | 0.80 (4/503) |

The four cost-study applications use eight workload repetitions, Acorn two and Richards 150. Both library fixtures and the other 25 programs use one checked iteration. These samples include the workload's digest and any synchronous promotion during the measured invocation. For asynchronous applications the probe runs the job checkpoint and verifies the digest completed. The Browser harness installs the trusted-script conversion bridge when running library workloads with dynamic code. The measured workload deltas later in this report provide an independent check of the effect on total instructions.

## What executes on an access

A Browser runtime started through the embedding API ran the same object-valued row in the first realm and in child realm 7. The loop takes an already allocated reference as its argument. Warm-up runs 128 iterations. Three 100,000-iteration batches per cell count only the guest's calling thread around the driver entry. The access table uses median instructions per complete iteration for interpreter-only and eager execution, including the matched local loop. For synchronous promotion it uses the final batch, after installation. For attribution a parent single-stepped a warmed baseline iteration and mapped every executed PC to the Wasmtime perf map and the cached native image. Timing and whole-workload counters ran outside the tracer.

| Baseline path | Retired instructions in one child iteration |
|---|---|
| Eager local read or write | 30 including loop control |
| Eager own-data read (var, function, cached implicit or built-in) | 36 caller + 54 global get. Of the 54, 7 set up the helper, 18 select and validate a way and name, 5 check the epoch, 12 load the property and value, 9 rule out an accessor and 3 return. |
| Eager initialized top-level let/const read | 36 caller + 53 global get + 96 lexical lookup. The runtime decodes the cached declarative slot, checks its bounds, key and uninitialized marker, then returns the current value. |
| Eager var write | 42 caller + 33 global resolution before the RHS + 28 saved-reference handling + 57 general assignment + 82 cached write = 242. The last helper checks the record, accessor flags and writability, stores the reference and runs the Wasmtime GC card barrier (four instructions on this path). |
| Eager let write | The same first 160 instructions, then 118 for the lexical cache path = 278. It checks the slot, key, binding flags, writability and TDZ, then writes the scope entry with the GC barrier. |
| Eager existing implicit global, written without a preceding read | 1,601 in the child, 1,335 in the first realm. In the child, 410 went to scope hash searches, 246 to the global own-property index, 162 to the setter dispatcher and 153 to own-descriptor lookup. Repeated writes used to leave the positive cache empty. |
| Eager named function call | 61 caller + 54 lookup + 28 direct-target guard = 143. The successful native guard inlines the identity. Calling the same function through a local parameter takes 146 with the indirect protocol. |
| Eager lexical / implicit / built-in callee | Lexical identity takes 41 caller + 53 global get + 96 lexical read + 90 scalar dispatcher + 18 body = 298. Implicit identity takes 41 + 54 + 90 + 18 = 203. Calling the built-in `Object(v)` takes 41 + 54 + 90 + 79 = 264. |
| Interpreter own-data / lexical read | 296 caller/dispatch + 44 local increment + 68 cached name read = 408. A lexical read takes 296 + 44 + 60 cached handler + 96 lexical lookup = 496. A local read takes 332. |
| Interpreter var / let write | 386 dispatch and staging + 44 increment + 56 resolution + 28 saved reference + 57 assign + 82 object write = 653. A lexical write substitutes 118 for the final 82 and takes 689. The existing implicit write takes 1,956 (1,690 in the first realm). |
| Interpreter named / lexical / implicit call | Named and cached implicit identity take 612 dispatch/call + 68 cached lookup + 44 increment + 35 receiver = 759. The lexical callee adds 88. Calling `Object(v)` takes 885 including 93 in the scalar dispatcher and 79 in the constructor. |
| Missing-name `typeof` | 716 eager or 1,040 interpreted in the child. The eager trace includes 246 in scope lookup, 135 in the own-property index, 101 in typeof binding resolution, 69 in property-map probing and 58 in property lookup. The first realm takes 561 or 885. Missing-name resolution walks through the global object's prototype and returns undefined. |

The input is already a JS reference, so none of these access counts includes creating a numeric box. In the original native numeric identity control, materializing the numeric value cost 31 instructions. Successful writable data stores take the same path in strict and sloppy code. Strictness is relevant when resolution saved a missing reference or the descriptor rejects the write. Top-level lexical reads also need the TDZ check under `typeof`. A call inside one realm does not switch realms. The interpreter identity takes five more instructions once a second realm exists. For warm own-data reads and writes the two realm traces have the same counts. For a missing `typeof`, all 155 additional child instructions come from 134 in `variablemap_get` and 21 in `get_variable_for_typeof`. The prototype portion of these two traces costs the same.

The two earlier compiler fixes in `docs/variable-slots.md` hoist literal var initializers and account for scope snapshots and class creations. The interpreter now has register locals, static frame/scope slots, captured-parent layouts and validated hop/slot caches. Unproven captures in a dynamic enclosing scope still use name resolution. A statically cacheable read that reaches the global environment used to remember only that fact and hash the name again on every read. Linked native classic scripts also still called the runtime even though the eager CLI and full promoted readers already had per-name records.

## Implementation

* Linked classic scripts reuse the global object's actual `Property` record for a proven name. The successful reader compares the record's hit epoch to the active runtime epoch and loads the live value. Direct calls then use the existing target guard. A placed script supplies a literal canonical name address. A position-independent script can also supply an immutable i32 import. The compiler groups sites by the name's compile-time identity and emits the original linked address form on a miss. A shared file can therefore use a different canonical address at each link. Eager shared classic scripts leave top-level lexicals in their declarative scope, including initialized consts. Assignments resolve before evaluating the RHS and test that saved reference before updating a writable data property.
* Promoted full batches create a writer when a global reference is resolved inside a structured loop. A write-only name gets only its resolver and writer. Classic scripts and promoted batches with the runtime lookup cache disabled skip these records. Deferred quick batches keep the generic writer. A store that creates a previously missing property leaves its first positive record fill to a subsequent resolved access. The runtime can fill its normal cache while resolving an existing implicit own data property, without reading an accessor.
* On a cacheable interpreter site, first resolution still walks any enclosing scopes. An own-data hit rewrites the site's read opcode and reuses its existing four-byte operand for the way in the two-way runtime cache. Every use checks the canonical name and active epoch before loading the record. It rejects accessors and empty records and refills after eviction. Resolving and then storing a reference can share a dispatch. Writing through an actual global reference tries the existing object-or-lexical write cache before the general assignment wrappers.

The fast paths neither copy the value into a detached binding cell nor change the global object's descriptor or enumeration order. Deletion, descriptor replacement, later lexical declarations and realm transitions invalidate the epoch. Live descriptor flags still govern writability. Inherited descriptors, setters, TDZ, const, strict errors and dynamic scope take the corresponding runtime path. GC clears disposable per-name record roots and their epochs through existing unit ownership metadata. The optimization uses the existing Store and installation contract. Embedders receive it on upgrade.

## Measured cost after the change

The warm native read takes **10 instructions above a local**, down from 60 in a placed eager page script. A plain write takes **36 above a local**, down from 212. The corresponding interpreter deltas are **38** (formerly 76) and **253** (formerly 321). The matched local move can compile away, so these differences and the complete loop totals below are more informative than dividing by the cost of an isolated local move.

| Object-valued loop body | First tier 0 | Child tier 0 | First eager | Child eager | Child promoted |
|---|---:|---:|---:|---:|---:|
| `x=v` | 332 → 332 | 332 → 332 | 30 → 30 | 30 → 30 | 30 → 30 |
| `x=ObjG` | 408 → 370 | 408 → 370 | 90 → 40 | 90 → 40 | 40 → 40 |
| `x=LexG` | 496 → 495 | 496 → 495 | 185 → 185 | 185 → 185 | 226 → 226 |
| `x=ConstG` | 496 → 495 | 496 → 495 | 185 → 185 | 185 → 185 | 226 → 226 |
| `x=Math` | 408 → 370 | 408 → 370 | 90 → 40 | 90 → 40 | 40 → 40 |
| `x=implicitG` | 408 → 370 | 408 → 370 | 90 → 40 | 90 → 40 | 40 → 40 |
| `x=FuncG` | 408 → 370 | 408 → 370 | 90 → 40 | 90 → 40 | 40 → 40 |
| `w=v` | 332 → 332 | 332 → 332 | 30 → 30 | 30 → 30 | 30 → 30 |
| `ObjG=v` | 653 → 585 | 653 → 585 | 242 → 66 | 242 → 66 | 242 → 66 |
| `LexG=v` | 689 → 621 | 689 → 621 | 278 → 278 | 278 → 278 | 278 → 304 |
| `implicitG=v` | 1690 → 585 | 1956 → 585 | 1335 → 66 | 1601 → 66 | 1601 → 66 |
| `x=f(v)` | 678 → 675 | 683 → 680 | 146 → 146 | 146 → 146 | 146 → 146 |
| `x=FuncG(v)` | 754 → 713 | 759 → 718 | 143 → 96 | 143 → 96 | 154 → 154 |
| `x=LexFn(v)` | 842 → 838 | 847 → 843 | 298 → 298 | 298 → 298 | 341 → 341 |
| `x=implicitFn(v)` | 754 → 713 | 759 → 718 | 203 → 154 | 203 → 154 | 154 → 154 |
| `x=b(v)` | 809 → 804 | 809 → 804 | 207 → 207 | 207 → 207 | 207 → 207 |
| `x=Object(v)` | 885 → 842 | 885 → 842 | 264 → 215 | 264 → 215 | 215 → 215 |
| `x=typeof v` | 465 → 464 | 465 → 464 | 126 → 126 | 126 → 126 | 126 → 126 |
| `x=typeof ObjG` | 1103 → 1102 | 1103 → 1102 | 779 → 779 | 779 → 779 | 779 → 779 |
| `x=typeof LexG` | 718 → 717 | 718 → 717 | 394 → 394 | 394 → 394 | 394 → 394 |
| `x=typeof missingG` | 885 → 884 | 1040 → 1039 | 561 → 561 | 716 → 716 | 716 → 716 |
| `x=typeof Math` | 1103 → 1102 | 1103 → 1102 | 779 → 779 | 779 → 779 | 779 → 779 |

`ObjG` and `FuncG` are a classic-script var and function, `LexG` and `ConstG` are top-level let and const, `implicitG` is created by sloppy assignment. The uninitialized lexical and strict-write paths stay checked. A promoted writer for a name learned outside its compilation batch can encounter a lexical and take a negative record hit. That warmed let store costs **304** instead of 278 instructions. The eager compiler knows the declaration and emits the ordinary 278-instruction path. No steady-state workload in the census wrote a top-level lexical.

In the child eager read trace, five machine instructions load and compare the two epochs and branch, four load the record, null-check it and fetch its live value, and one stores the result. The whole 40-instruction iteration stays in the caller. The 66-instruction eager writer likewise stays in the caller. It checks the epoch both when resolving before the RHS and when committing (five instructions each), compares the saved scope with the current one, checks the record and writable data flags, stores the reference and marks its GC card. In the interpreter trace the warm read spends 326 instructions in dispatch plus 44 in the loop increment. The write spends 403 in dispatch and staging, 56 resolving the reference, 82 in the cache write and 44 in the increment. A warmed top-level let write substitutes 118 for the 82.

The position-independent probe isolated a separate compiler issue. Before preserving linker-supplied name operands, the new reader already worked for `Math`, a runtime name. A page-defined name still cost 90 instructions to read, 241 to write and 143 for the identity call. With relocation preserved, the same portable unit costs **40, 66 and 96**, respectively. The regression links one compiled module in both realms, verifies that it contains both name readers, warms them, crosses realms and links a later script whose lexical shadows each property through TDZ and initialization.

### Exceptional access and mutable callees

These paired 10,000-iteration probes check their result. A throwing row catches each exception and verifies the catch count. The costs include throwing, construction of the JS error and unwinding to the handler. `create` performs a sloppy assignment to a fresh name and deletes the property on every iteration. `createProperty` creates by dot assignment on the same global object and performs the same delete. `builtinWrite` overwrites the writable `Math` property with the supplied object.

| Operation | First tier 0 | Child tier 0 | First eager | Child eager |
|---|---:|---:|---:|---:|
| builtinWriteLocal | 332 → 332 | 332 → 332 | 25 → 25 | 25 → 25 |
| builtinWrite | 653 → 585 | 653 → 585 | 239 → 66 | 239 → 66 |
| createProperty | 10,167 → 10,228 | 9,857 → 9,917 | 9,746 → 9,865 | 9,436 → 9,554 |
| create | 10,922 → 11,004 | 10,390 → 10,472 | 10,436 → 10,574 | 9,904 → 10,042 |
| deleteMissing | 1,494 → 1,458 | 1,340 → 1,304 | 1,090 → 1,039 | 936 → 885 |
| strictMiss | 9,171 → 9,190 | 8,979 → 8,998 | 7,113 → 7,141 | 6,950 → 6,978 |
| readMiss | 10,985 → 10,981 | 10,633 → 10,629 | 9,108 → 9,856 | 8,785 → 9,532 |
| callMiss | 11,044 → 11,038 | 10,692 → 10,686 | 9,114 → 9,858 | 8,791 → 9,534 |
| constWrite | 9,736 → 9,829 | 9,796 → 9,889 | 7,612 → 7,613 | 7,670 → 7,671 |
| nonCallable | 8,786 → 8,740 | 8,845 → 8,799 | 6,574 → 6,529 | 6,632 → 6,588 |
| captureCall | 734 → 730 | 739 → 735 | 88 → 88 | 88 → 88 |
| globalCall | 754 → 713 | 759 → 718 | 143 → 96 | 143 → 96 |

A call to a captured identity that an escaping setter can replace costs 88 eager instructions. A top-level identity with the same mutability takes 96. The latter previously took 143. In tier 0 the child costs are 735 for the capture and 718 for the global. Single-stepping the two eager calls found exactly 28 instructions in the same direct-target guard, with 60 in the captured caller and 68 in the global caller. In the interpreted child, the global path executes 639 instructions in dispatch, 44 in the loop increment and 35 in receiver conversion. The captured path executes 609, 44 and 35, plus 47 in the captured-slot reader. The two native cold paths that repeatedly read or call an unresolvable name cost about 750 extra instructions per caught error. The successful-data reader enters a miss function before the underlying lookup throws, so exceptional control flow includes an extra activation. Creating and deleting a new global by identifier costs 138 extra eager instructions. Workloads with churn or repeated reference errors should use the exceptional rows to estimate cost. The census saw no fresh undeclared assignment after setup.

Single-stepping one child iteration shows why repeating errors and deletions costs so much. Traces start after warm-up. They measure one specific iteration, whereas the PMU table averages 10,000 and includes occasional collection and index rebuilding.

| Operation | Eager child | Interpreted child |
|---|---|---|
| Create and delete a fresh implicit global | 9,137 → 9,271. The post-change iteration spends 4,497 in the global own-property index and 1,576 deleting from the property map. | 9,613 → 9,693, with those same 4,497 and 1,576. Dispatch increases from 467 to 507. |
| Reject strict assignment to a missing name | 6,846 → 6,873. Both have 4,120 instructions outside mapped Wasm and 187 in `create_error`. | 8,925 → 8,944. Both have 5,009 outside mapped Wasm and 352 in scope hash lookup. Dispatch increases from 1,076 to 1,095. |
| Throw on reading a missing name | 8,681 → 9,427. Instructions outside mapped Wasm rise from 5,639 to 6,344 with the extra native miss frame. Scope lookup and the global property index remain at 276 and 182. | 10,579 → 10,575. Both have 6,588 outside mapped Wasm and the same 276 and 182 in lookup. |
| Reject assignment to const | 7,567 → 7,567. Both spend 4,837 outside mapped Wasm and 344 in general assignment. | 9,690 → 9,782. The outside-Wasm count is 5,775, general assignment 344 and scope lookup 330. Dispatch grows from 1,087 to 1,136. |

The equivalent traces in the first realm spend 5,412 instructions in the own-property index and 1,688 in property-map deletion on create/delete. Reading a missing name there costs 490 in the global index and 306 in scope hash lookup. These depend on the contents and size of the global scope and property tables. The instructions outside mapped Wasm for each error agree with the corresponding child trace.

## Storage and invalidation

A tier-0 function still has a 36-byte header. A cacheable read is nine bytecode bytes before and after (opcode, name, four-byte cache operand). On a plain global it reuses that last word as the way index. A write site adds zero bytes. Neither site owns a GC root. The existing agent-wide two-way table reserves 8,192 linear-memory bytes for 256 sets and up to 512 compressed property references (2,048 payload bytes plus array header). The first cacheable global can already materialize this array in the reference engine. A realm switch advances the epoch for this shared table.

A native unit shares one record per distinct selected name, across all its sites. The record is a reference to the existing property. Its two i32 epochs and the reference occupy three 16-byte Wasmtime global definitions, **48 bytes per write-only name**. A reader adds an immutable callable miss reference, giving **64 bytes per read name**. Each case also registers three disposable cache entries, 36 bytes of element payload in the host vector on this build. A decoded portable link record that retains the ownership list can also hold those three indices and reset values. Allocator rounding, vector capacity, per-instance bookkeeping and generated machine code are additional. The emitter creates helpers only for operations selected for that name. A native site contributes zero persistent data bytes per occurrence. The encoded call or inline guard uses code space. Large callers can also share one temporary value local. Completed instances release these records with their existing cache registration.

Across the complete eager script units (including setup and driver declarations), the read and write probes grew from 6,656 to 8,229 and from 6,662 to 8,472 Wasm bytes. Each now has four selected names. The templating script grew from 67,992 to 73,732 bytes for 13 names (+8.4%). Richards grew from 95,150 to 112,012 for 47 names (+17.7%). These are substantial costs for individually linked units. A size-sensitive embedder can continue to use lazy compilation. The shared Browser runtime grew from 2,125,440 to 2,125,958 Wasm bytes, while native text fell from 10,129,408 to 10,125,312 and the serialized native image from 14,827,064 to 14,823,192. The native tier-0 dispatch frame reservation fell from 1,168 to 656 bytes. These are artifact and frame sizes. RSS also depends on how many runtime and script instances are resident.

The following measurements compile the exact emitted unit with the full compiler on CPU 14. CPU times are medians of three alternating process pairs. Native text includes alignment. Serialized image size also includes metadata. These figures exclude frontend compilation and the shared runtime.

| Unit | Native text bytes | Serialized bytes | Native compilation CPU ms |
|---|---:|---:|---:|
| Read probe, including setup | 12,288 → 16,384 | 28,456 → 37,904 | 12 → 15 |
| Write probe, including setup | 12,288 → 16,384 | 28,456 → 38,128 | 13 → 18 |
| Templating | 139,264 → 147,456 | 219,568 → 231,088 | 104 → 117 |
| Richards | 196,608 → 233,472 | 306,416 → 363,840 | 146 → 232 |

Of Richards' additional native function bytes, 30,979 are the 98 per-name helpers and 4,003 are in other functions, primarily the callers. A short-lived eager page can pay more for compilation than it saves in execution. The manual background embedding policy pays for promoted code after the interpreted turn.

## Round-one controls

The three rows use the original numeric values and code shapes. Each cell gives the before and after minimum ns per iteration and median retired user instructions per iteration. Measurements used two reverse-ordered processes per build, seven samples per process, core 14 for the caller and core 12 for the managed worker. The `bg` thresholds are 10,000 and 1,000. The host holds all seven samples in one turn, then drains and installs. The `next` rows enter installed code on the following turn. In the `turn` rows, manual-background and interpreter-only runs execute both loop and identity in tier 0. Eager runs use compiled code throughout. Synchronous and worker-managed results reflect the installed code reached during adaptive warm-up or later calls. The exact transition and entry accounting is in [the original control study](page-tiers.md).

| Realm | Policy and phase | Empty ns / instructions | Identity ns / instructions | Store ns / instructions |
|---|---|---:|---:|---:|
| child | inf turn | 12.58 / 287 → 14.38 / 287 | 46.04 / 1,054 → 41.42 / 945 | 28.16 / 648 → 24.28 / 580 |
| child | bg10000 turn | 13.07 / 287 → 13.14 / 287 | 45.59 / 1,054 → 40.10 / 945 | 28.40 / 648 → 25.62 / 580 |
| child | bg1000 turn | 12.70 / 287 → 20.93 / 287 | 46.37 / 1,054 → 41.16 / 945 | 28.44 / 648 → 25.47 / 580 |
| child | bg10000 next | 2.46 / 28 → 2.44 / 28 | 13.62 / 339 → 6.08 / 166 | 10.66 / 273 → 3.95 / 107 |
| child | bg1000 next | 2.44 / 28 → 2.66 / 28 | 13.62 / 339 → 6.14 / 166 | 10.76 / 273 → 3.97 / 107 |
| child | sync turn | 2.47 / 28 → 2.42 / 28 | 16.36 / 400 → 9.74 / 231 | 10.76 / 273 → 4.09 / 107 |
| child | native turn | 2.43 / 28 → 2.45 / 28 | 15.23 / 385 → 7.09 / 166 | 10.94 / 273 → 4.04 / 107 |
| child | managed turn | 2.45 / 28 → 2.45 / 28 | 16.31 / 400 → 9.74 / 231 | 10.80 / 273 → 3.98 / 107 |
| child | managed next | 2.43 / 28 → 2.44 / 28 | 16.20 / 400 → 10.15 / 231 | 10.77 / 273 → 4.00 / 107 |
| first | inf turn | 12.78 / 287 → 13.58 / 287 | 46.89 / 1,049 → 41.11 / 940 | 27.91 / 648 → 25.00 / 580 |
| first | bg10000 turn | 13.00 / 287 → 13.46 / 287 | 46.61 / 1,049 → 40.42 / 940 | 28.29 / 648 → 24.98 / 580 |
| first | bg1000 turn | 13.21 / 287 → 13.21 / 287 | 47.53 / 1,049 → 42.06 / 940 | 27.78 / 648 → 24.97 / 580 |
| first | bg10000 next | 2.43 / 28 → 2.45 / 28 | 13.57 / 339 → 6.13 / 166 | 10.65 / 273 → 3.94 / 107 |
| first | bg1000 next | 2.45 / 28 → 2.45 / 28 | 13.68 / 339 → 6.23 / 166 | 10.64 / 273 → 4.00 / 107 |
| first | sync turn | 2.43 / 28 → 2.43 / 28 | 17.54 / 400 → 9.56 / 231 | 16.71 / 273 → 3.99 / 107 |
| first | native turn | 2.42 / 28 → 2.44 / 28 | 15.06 / 385 → 7.00 / 166 | 10.65 / 273 → 3.96 / 107 |
| first | managed turn | 2.45 / 28 → 2.49 / 28 | 17.10 / 400 → 9.60 / 231 | 10.90 / 273 → 3.99 / 107 |
| first | managed next | 2.44 / 28 → 2.49 / 28 | 16.96 / 400 → 9.79 / 231 | 11.05 / 273 → 4.01 / 107 |
| script | inf turn | 14.22 / 287 → 14.42 / 287 | 48.27 / 1,049 → 41.51 / 940 | 29.73 / 648 → 26.10 / 580 |
| script | bg10000 turn | 14.11 / 287 → 14.68 / 287 | 48.32 / 1,049 → 40.86 / 940 | 29.76 / 648 → 25.43 / 580 |
| script | bg1000 turn | 13.84 / 287 → 14.67 / 287 | 48.33 / 1,049 → 41.33 / 940 | 28.28 / 648 → 25.92 / 580 |
| script | bg10000 next | 2.48 / 28 → 2.46 / 28 | 13.95 / 339 → 6.30 / 166 | 10.67 / 273 → 3.93 / 107 |
| script | bg1000 next | 2.43 / 28 → 2.46 / 28 | 13.66 / 339 → 6.11 / 166 | 10.78 / 273 → 3.99 / 107 |
| script | sync turn | 2.42 / 28 → 2.42 / 28 | 16.35 / 400 → 9.74 / 231 | 10.66 / 273 → 4.06 / 107 |
| script | native turn | 2.40 / 28 → 2.41 / 28 | 15.08 / 385 → 7.35 / 166 | 10.69 / 273 → 3.97 / 107 |
| script | managed turn | 2.43 / 28 → 2.43 / 28 | 16.12 / 400 → 9.47 / 231 | 10.72 / 273 → 4.00 / 107 |
| script | managed next | 2.42 / 28 → 2.42 / 28 | 16.05 / 400 → 9.49 / 231 | 10.75 / 273 → 4.00 / 107 |

Six more alternating pairs of child interpreter runs on CPU 9 gave minimum empty / identity / store times of **12.26 / 44.97 / 27.35 ns before** and **13.76 / 39.80 / 23.15 ns after**. The medians of the six per-process minima were 12.67 / 45.43 / 27.70 and 14.32 / 40.63 / 24.93. The empty row consistently got slower even with the same 287 instructions. It executes neither global read nor write. The dispatch function's generated code and frame changed, but the timings alone do not identify a specific microarchitectural cause.

A discarded prototype reused the ordinary numeric increment/decrement fast handler for the register-local loop index. It reduced the empty / call / store instruction counts by only 1 / 3 / 2. In a separate six-pair experiment the prototype's minima were 13.44 / 40.74 / 24.82 ns against 12.25 / 45.24 / 27.42 on the original baseline. Its median per-process minimum for the empty row was 14.61 ns. It did not recover the empty-loop loss and it made both global controls slower than the retained change's six-pair run.

## Checked Browser workloads

These before/after measurements use identical, uninstrumented classic-script fixtures in a Browser child realm. Each result subtracts a run with zero workload iterations, including its setup and digest. The one-iteration table alternates process order in two passes on CPU 14 and takes matched medians. Guest times vary appreciably on this shared host. Retired user instructions are the more repeatable measure. Interpreter-only and eager compilation occur outside the counter interval. Synchronous runs include any promotion in the measured invocation.

| Workload | Tier 0 M instructions | Promoting M | Eager M | Median guest time before → after, ms (tier 0 / promoting / eager) |
|---|---:|---:|---:|---|
| app-objects | 718.21 → 715.79 (-0.3%) | 394.88 → 394.61 (-0.1%) | 350.23 → 348.73 (-0.4%) | 59.09 → 41.34 / 89.83 → 90.76 / 32.12 → 24.96 |
| app-templating | 3,419.73 → 3,374.76 (-1.3%) | 931.86 → 931.18 (-0.1%) | 860.03 → 818.33 (-4.8%) | 195.06 → 193.25 / 90.39 → 71.16 / 72.61 → 71.51 |
| app-functional | 1,039.14 → 1,035.26 (-0.4%) | 598.21 → 597.61 (-0.1%) | 313.90 → 311.66 (-0.7%) | 80.30 → 55.18 / 112.00 → 109.04 / 26.75 → 23.38 |
| app-text | 1,282.50 → 1,276.28 (-0.5%) | 683.27 → 683.22 (-0.0%) | 646.13 → 642.59 (-0.5%) | 84.90 → 83.48 / 114.10 → 92.94 / 51.61 → 36.41 |
| tooling-acorn | 11,255.60 → 11,175.82 (-0.7%) | 4,081.37 → 4,080.07 (-0.0%) | 4,002.08 → 3,931.63 (-1.8%) | 924.45 → 811.23 / 467.33 → 501.88 / 407.01 → 439.54 |
| jquery | 17.02 → 17.02 (-0.0%) | 17.02 → 17.02 (-0.0%) | 16.83 → 16.85 (+0.1%) | 2.09 → 2.11 / 2.29 → 2.18 / 2.75 → 2.12 |
| handlebars | 2,599.02 → 2,596.18 (-0.1%) | 1,432.16 → 1,432.18 (+0.0%) | 1,442.93 → 1,443.27 (+0.0%) | 228.95 → 182.77 / 105.67 → 135.11 / 114.66 → 123.22 |
| zoo-richards | 93.43 → 92.33 (-1.2%) | 97.13 → 96.05 (-1.1%) | 29.48 → 27.60 (-6.4%) | 5.55 → 5.19 / 21.43 → 16.37 / 2.01 → 1.96 |

The one-iteration templating result includes a digest with many `Math` references. Handlebars performs almost all lookups inside generated templates or through object properties. The 299 global reads are too few to materially affect its full render pass. jQuery's driver spends time parsing and evaluating the library. Its eager instruction count rises 0.1%.

At the published cost-study repetition counts the driver checks each fixture's expected digest after the final iteration. The following counts subtract the corresponding zero-work invocation once. At full N, the eager templating reduction is 0.9% compared with 4.8% at N=1, since the digest runs once per check. Richards saves 564 million eager instructions over 300 iterations.

| Published workload | N | Tier 0 M instructions before → after | Synchronous M | Eager M |
|---|---:|---:|---:|---:|
| app-objects | 30 | 21,584.3 → 21,511.8 (-0.3%) | 11,093.9 → 11,092.2 (-0.0%) | 10,666.0 → 10,620.5 (-0.4%) |
| app-templating | 30 | 17,180.7 → 17,092.2 (-0.5%) | 9,568.9 → 9,562.0 (-0.1%) | 8,801.8 → 8,724.2 (-0.9%) |
| app-functional | 40 | 39,496.7 → 39,341.2 (-0.4%) | 16,075.7 → 16,070.5 (-0.0%) | 12,720.8 → 12,630.5 (-0.7%) |
| app-text | 12 | 15,405.4 → 15,330.7 (-0.5%) | 8,170.5 → 8,168.2 (-0.0%) | 7,732.2 → 7,689.8 (-0.5%) |
| tooling-acorn | 4 | 31,634.9 → 31,514.8 (-0.4%) | 14,813.1 → 14,793.8 (-0.1%) | 10,549.7 → 10,477.5 (-0.7%) |
| zoo-richards | 300 | 27,055.6 → 26,719.6 (-1.2%) | 8,015.3 → 8,011.3 (-0.0%) | 8,816.9 → 8,252.5 (-6.4%) |

The other 25 fixtures complete the 33-workload Browser comparison. Each pair is one checked iteration minus the matching zero-iteration invocation in a fresh child realm. The driver explicitly drains promises for app-async and Prettier and verifies completion. The table gives retired user instructions in millions. Small percentage differences at this sample count have limited precision.

| Additional fixture | Tier 0 M instructions before → after | Synchronous M | Eager M |
|---|---:|---:|---:|
| app-async | 286.3 → 285.7 (-0.2%) | 292.5 → 291.9 (-0.2%) | 159.9 → 159.2 (-0.4%) |
| app-classes | 502.6 → 500.8 (-0.4%) | 458.3 → 456.8 (-0.3%) | 223.0 → 220.9 (-0.9%) |
| app-eventloop | 898.1 → 895.7 (-0.3%) | 667.5 → 665.1 (-0.4%) | 325.8 → 323.1 (-0.8%) |
| app-generators | 1,299.3 → 1,296.3 (-0.2%) | 1,248.8 → 1,246.9 (-0.2%) | 1,173.3 → 1,172.8 (-0.0%) |
| app-json | 1,580.0 → 1,577.1 (-0.2%) | 1,161.7 → 1,161.1 (-0.1%) | 1,056.6 → 1,054.7 (-0.2%) |
| app-mapset | 1,283.1 → 1,281.0 (-0.2%) | 1,214.7 → 1,212.7 (-0.2%) | 415.9 → 415.9 (+0.0%) |
| app-number | 2,177.6 → 2,162.2 (-0.7%) | 2,073.6 → 2,059.0 (-0.7%) | 674.4 → 656.1 (-2.7%) |
| app-proxy | 1,202.9 → 1,199.8 (-0.3%) | 915.2 → 912.7 (-0.3%) | 607.9 → 604.4 (-0.6%) |
| app-typedarray | 3,454.4 → 3,439.9 (-0.4%) | 2,780.1 → 2,774.7 (-0.2%) | 1,209.7 → 1,184.9 (-2.1%) |
| app-vdom | 2,256.9 → 2,248.7 (-0.4%) | 1,250.3 → 1,248.0 (-0.2%) | 631.6 → 626.0 (-0.9%) |
| tooling-babel-parser | 15,726.3 → 15,634.7 (-0.6%) | 8,531.4 → 8,512.5 (-0.2%) | 5,821.0 → 5,749.2 (-1.2%) |
| tooling-csso | 16,636.9 → 16,597.0 (-0.2%) | 9,134.8 → 9,114.8 (-0.2%) | 4,964.8 → 4,953.1 (-0.2%) |
| tooling-esprima | 15,289.5 → 15,188.1 (-0.7%) | 7,805.2 → 7,794.1 (-0.1%) | 5,822.8 → 5,745.1 (-1.3%) |
| tooling-marked | 1,209.2 → 1,202.5 (-0.6%) | 1,213.7 → 1,207.2 (-0.5%) | 719.4 → 713.3 (-0.8%) |
| tooling-postcss | 4,949.5 → 4,940.7 (-0.2%) | 4,320.1 → 4,306.7 (-0.3%) | 1,605.4 → 1,591.1 (-0.9%) |
| tooling-prettier | 13,981.8 → 13,916.1 (-0.5%) | 10,292.2 → 10,264.6 (-0.3%) | 5,171.8 → 5,134.0 (-0.7%) |
| tooling-source-map | 10,750.0 → 10,713.6 (-0.3%) | 5,361.5 → 5,355.2 (-0.1%) | 3,816.6 → 3,791.6 (-0.7%) |
| tooling-terser | 9,117.3 → 9,091.8 (-0.3%) | 7,134.8 → 7,122.4 (-0.2%) | 3,976.7 → 3,974.2 (-0.1%) |
| tooling-typescript-transpile | 5,240.4 → 5,226.9 (-0.3%) | 4,950.1 → 4,937.8 (-0.2%) | 1,096.0 → 1,093.5 (-0.2%) |
| tooling-uglify | 15,418.2 → 15,393.2 (-0.2%) | 11,647.7 → 11,635.8 (-0.1%) | 7,068.3 → 7,066.4 (-0.0%) |
| zoo-crypto | 3,884.6 → 3,886.1 (+0.0%) | 945.5 → 944.5 (-0.1%) | 774.4 → 770.6 (-0.5%) |
| zoo-deltablue | 176.6 → 175.3 (-0.7%) | 171.9 → 170.8 (-0.7%) | 53.3 → 51.4 (-3.5%) |
| zoo-navier-stokes | 2,829.7 → 2,828.9 (-0.0%) | 1,637.5 → 1,637.1 (-0.0%) | 530.1 → 530.1 (+0.0%) |
| zoo-raytrace | 935.5 → 931.9 (-0.4%) | 603.8 → 601.0 (-0.5%) | 316.9 → 311.3 (-1.8%) |
| zoo-splay | 69.5 → 69.1 (-0.6%) | 52.3 → 52.2 (-0.3%) | 21.0 → 20.6 (-1.7%) |

For one checked iteration, the unweighted geometric-mean eager instruction reduction was 1.09% across the 14 applications, 0.73% across the 11 tooling workloads and 2.37% across the six linked Zoo workloads. The corresponding interpreter reductions were 0.41%, 0.40% and 0.48%.

## Whole-program Zoo gate and correctness

The gate compares with the requested `main-500fd353-ferroscript`. It uses separately compiled whole programs. The page measurements above exercise the independently linked script path used by an embedder. All six Zoo workloads passed all limits.

| Zoo | Run instructions | Score | Compile time | Wasm bytes | Byte-identical to main |
|---|---:|---:|---:|---:|---|
| richards | -0.00% | +5.31% | -0.25% | +0.00% | no |
| deltablue | -0.00% | -3.05% | +0.83% | -0.00% | no |
| crypto | +0.00% | +15.66% | +1.32% | -0.05% | no |
| navier-stokes | -0.00% | -3.63% | -1.12% | -0.00% | no |
| raytrace | -0.00% | +3.46% | +1.17% | +0.00% | no |
| splay | +0.00% | -4.92% | +1.54% | -0.01% | no |

The JS regressions passed (906), the library tests passed (702, 33 ignored), and the CLI tests passed (29). The two ignored interpreter corpus checks each ran 1,812 cases with bytecode encoding verification. The threshold-2 check recorded 132,374 interpreter entries and 9,664 installations. The infinite-threshold check recorded 26,807,723 entries and zero installations. Both reported zero failures. The final worktree passed `python3 scripts/agents.py check --path .`.

The full checks and gate ran with the placed-script implementation. After extending it to linker-supplied name operands, the independent-unit tests (15), global-record tests (7), and the shared portable two-realm test passed. Recompiling all six Zoo programs and the minimal gate fixture at that revision produced byte-for-byte identical binaries to the gated candidate and used fewer compile instructions in each case.

## Remaining costs

For a tier-0 plain write the 56 instructions in reference resolution and 82 in the shared cache writer account for 138 of the remaining 253 above the matched local. Some of that work is essential, including checking the saved reference after an arbitrary RHS and the GC barrier. Even removing all 138 at the 297 property-backed writes across the six one-iteration Zoo fixtures would save only about 41,000 instructions. Hot numeric page sinks are a different workload. Lexical and missing-name specialization would principally affect setup and microbenchmarks in this corpus. For native pages with many cold names, selecting fewer record helpers could reduce the code footprint. The eager Richards unit quantifies the tradeoff for 47 names.

## Reproduction material

The checked-in Browser driver in `examples/page_tiers.rs` runs the original empty, store and identity controls. Build it with `scripts/agent-cargo.sh build --example page_tiers`. For example, `FERROSCRIPT_TIER_CPUS=12 timeout 240 taskset -c 14 target/test262/examples/page_tiers child all` runs each promotion policy. The isolated access probes used its runtime initialization, including `page_init`, real realm entry and the normal script compilation and linking entry points. The following object-valued body measures a plain global read.

```js
var ObjG = {mark: 3};
let LexG = ObjG;
const ConstG = ObjG;
implicitG = ObjG;
function FuncG(a) { return a; }
let LexFn = FuncG;
implicitFn = FuncG;
var holder = [function (n, v, f, b) {
    var x, w;
    for (var i = 0; i < n; i++) {
        x = ObjG;
    }
    return x;
}];
```

Each access replaces the single statement in the loop. A separately linked driver calls `holder[0](100000, ObjG, FuncG, Object)`. Compiling and linking occur outside the PMU interval. The interpreter mode sets `LazyOptions.tier_threshold` to `u32::MAX` and synchronous promotion uses 10,000. The eager driver uses `compile_script_unit` and `link_script_unit`. Eager scripts may still call dynamically compiled interpreted code, particularly in the library fixtures.

The worktree retains the complete measurement inputs and raw outputs under `target/global-bindings/`. The census scripts are `prepare.py`, `extras.py`, `tooling.py`, `instrument.cjs` and `census.py`. The per-name results are in `counts.json` and `full-count.json`. `bench.py` and `calibrate.py` generated the CLI hardware receipts. `page-work.py` builds the Browser inputs, `profile-probe.rs` drives them and `trace.py` generated the baseline per-instruction traces. Original workload sources come from `bench/workloads`, the shared cost-study fixtures, the supplied Handlebars `all.js` and Octane's `code-load.js`. CPU and wall results refer to this Ryzen 9 7950X host.
