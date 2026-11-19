# Inherited method reads

A named read and a call through a name have two different costs. In
`const f = map.get`, the result of the read is the Function. In
`map.get(k)`, the engine also evaluates the arguments, verifies the actual
callee and receiver and executes the collection lookup. Replacing the
property must affect the next read. A getter must run once with the
original receiver, before argument evaluation.

## Integration with the interpreter property sites at eac98b41

The independently stageable collections and forwarding commit is `e46ca45986495626cc3d0d8fb9caadae94ca7d88` on `agent/brand-stage`. It includes the four staged changes through `eac98b41`. The measurements in this section use that stage as the application reference. The first combined build, `6344df48`, includes the original method-cache reader and the interpreter merge. The final runtime measurements use `ac1c6e68`. A forwarded call with materialized descriptors still reaches the actual Object builtin. Its ordinary entries use `fs_try_define_descriptor_cached` for a single descriptor and `fs_define_bulk_data` for a plain descriptor bag. The new regression covers captured create, defineProperty and defineProperties reached through apply, call and bound targets. The historical tables starting at “Measurement” use their original references.

The measured instruction median fell on all 16 fixed-work comparisons. The fourteen applications’ instruction geometric mean changed by -0.460%. The smallest measured reduction was 0.003% in app-json. Classes changed by -0.698%, Map/Set by -0.095%, Richards by -0.257% and DeltaBlue by -1.603%. The linked Browser’s one- and two-link read loops took 114 and 122 native instructions per iteration and 304 and 312 in the interpreter.

### One cell and one validation rule

Both tiers use the interpreter integration’s 32-byte named-property cell. A compact own data hit verifies the immutable receiver shape and reads the live slot. The packed inherited form uses the method branch’s proof. It checks the receiver layout, the actual first prototype’s identity and the mutation epoch. It follows the second link only when recorded and reads the current value at the recorded slot. A watched dictionary uses its own identity as anchor. The native reader, fused interpreter Get and interpreter’s caller-window leaf share the Wasm fragment implementing that proof. A null result in the speculative callback leaf resumes the normal call. The retry occurs before the first JavaScript effect. The staged lowering for register pairs, dense elements and existing own writes stays in place.

The shared named reader finishes dictionary and compact own hits on its original path. A failed own hint passes the decoded receiver and shape on to the prototype checks. A method read dispatches Functions, Arrays and primitive receivers directly to the existing specialized entry. Its compact receiver can try a packed slot without repeating the receiver dispatch when the shape or anchor differs. Independent native units emit one helper per kind of read used in the unit. A miss continues through the shared reader for that kind of lookup. The interpreter marshals literal apply arguments outside its recursive dispatch frame.

The primary holds one layout. The first compact own data layout can take precedence over a previously recorded inherited layout. Further layouts use a live slot hint or the existing secondary lookup, which has 4,096 direct-mapped chain entries and 1,024 holder entries shared by sites. A collision falls back to lookup. An inherited hit reads the current value, so replacing a data method takes effect immediately. A changed first link fails the identity check. Changing an intermediate link, deleting a property, changing a descriptor or adding a shadow on a watched dictionary invalidates the epoch. A stale packed entry clears the primary and the receiver-shape hint. A dictionary restarts lookup at the receiver so a new own descriptor is visible. A compact receiver retains its immutable shape, and any secondary path still has to validate its live holder or its own epoch and anchor. A Proxy receiver or a Proxy in the recorded path gets the general lookup. The scalar primary adds zero bytes per site and per prototype. The stage and both merged readers use the same site-cell stride.

An absent-property result can also serve several receiver layouts. The reader first checks for an own data hit. For a different compact layout, an unset bit in its immutable key filter proves the receiver lacks the name. The existing absence record must cover an entire prototype chain, and the actual first prototype and epoch must still match. A set filter bit is inconclusive and falls back. Both layouts use the same absence record. The regression exercises an own shadow, a different anchor, and a newly installed inherited getter at the same previously negative site.

### Where the first merge spent instructions

The census ran the actual fixed-work application units. An offline transform of the printed Wasm counted entries, branch outcomes, returns, tail calls and observed receiver shapes by site address. It used a separate bounded diagnostic memory. The counters exist only in that diagnostic Wasm. Each count subtracts the zero-iteration version of the same workload in a fresh Store. The site address and canonical name identify a record within its unit. Unit and runtime counters were collected separately. The first two count tables describe the first combined build.

On the first combined build, 13 of the 14 applications regressed and their geometric mean rose 0.911%. Across the sixteen workloads, 819 hot sites entered a shared reader. Of these, 485 had no packed hit across 36,259,801 reads and 128 saw at least two compact layouts. The unit-local readers already completed 145,559,810 own data reads. The runtime readers recorded 36,555,895 one-link hits, 5,639,007 two-link hits, 15,167,350 receiver-shape mismatches and 1,843,598 first-prototype mismatches. The exact branch counts below include both dispatch entries. A shape mismatch can also be the first use of an empty site.

| Workload | Named reads | Method reads | One-link hits | Two-link hits | Compact own hits | Shape mismatches | Anchor mismatches | Stale epochs | Dictionary receivers | Non-Object receivers | Proxy receivers |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 1,369,710 | 3,572,765 | 693,596 | 0 | 309,947 | 156,051 | 0 | 0 | 1,257,240 | 1,893,481 | 0 |
| app-classes | 759,464 | 4,108,463 | 824,130 | 507,239 | 37,595 | 1,551,962 | 1,682,999 | 0 | 0 | 263,902 | 0 |
| app-eventloop | 939,028 | 4,923,014 | 3,293,728 | 0 | 147,663 | 1,334,786 | 0 | 0 | 2 | 1,085,823 | 0 |
| app-functional | 201,097 | 1,941,171 | 540,394 | 0 | 468 | 182,244 | 0 | 0 | 0 | 1,419,082 | 0 |
| app-generators | 300,748 | 822,725 | 546 | 0 | 240,470 | 135 | 0 | 0 | 120,200 | 762,042 | 0 |
| app-json | 342,815 | 355,180 | 0 | 0 | 0 | 303,227 | 0 | 0 | 0 | 374,928 | 0 |
| app-mapset | 338,409 | 6,980,985 | 5,557,567 | 0 | 136,877 | 201,288 | 0 | 0 | 68,520 | 1,185,022 | 0 |
| app-number | 398,077 | 3,880,525 | 0 | 0 | 3,003,874 | 37 | 0 | 0 | 0 | 683,499 | 0 |
| app-objects | 4,497,868 | 2,684,405 | 179,993 | 59,998 | 290 | 4,347,710 | 0 | 0 | 32,070 | 2,562,152 | 0 |
| app-proxy | 1,421,410 | 3,227,021 | 1,226,828 | 0 | 1,092,856 | 75 | 0 | 11 | 608,460 | 1,052,191 | 560130 |
| app-templating | 420,719 | 2,568,218 | 0 | 0 | 0 | 339,722 | 0 | 0 | 0 | 2,527,655 | 0 |
| app-text | 124,617 | 726,578 | 0 | 0 | 110 | 34 | 0 | 0 | 664,308 | 186,719 | 0 |
| app-typedarray | 200 | 2,540,400 | 0 | 0 | 1,961,730 | 47 | 0 | 0 | 0 | 267 | 0 |
| app-vdom | 1,077,371 | 2,007,058 | 325,210 | 0 | 505,609 | 575,975 | 0 | 0 | 77 | 1,677,528 | 0 |
| zoo-richards | 685 | 12,140,404 | 10,865,965 | 0 | 598 | 1,133,226 | 140,400 | 0 | 0 | 300 | 0 |
| zoo-deltablue | 1,841,934 | 23,087,204 | 13,047,938 | 5,071,770 | 0 | 5,040,831 | 20,199 | 0 | 0 | 1,748,000 | 0 |

The next table separates unchanged unit-local completed reads from work in the shared readers. A hot site has at least 1,000 executions above setup. “No inherited hit” counts hot sites that never completed the packed object, Array or String slot path, including executions on those sites. The polymorphic count requires observation of two distinct compact shape IDs at the same hot site. The Function, Array and primitive String columns break down the non-Object column above. Other primitives also reach that route. A compact receiver that fails the ordinary-or-collection internal-value check contributes to the other boxed column.

| Workload | Unit-local own hits | Hot sites | No inherited hit | Executions at those sites | Polymorphic sites | Shape misses there | Shape misses at no-hit sites | Dictionary own hits | Functions | Arrays | Strings | Other boxed |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 1,747,355 | 86 | 78 | 3,982,440 | 0 | 0 | 156,012 | 1,257,208 | 1,020,480 | 865,561 | 0 | 632,160 |
| app-classes | 14,520,454 | 65 | 33 | 1,109,705 | 20 | 1,163,316 | 854,208 | 0 | 164,750 | 39,001 | 45,001 | 100 |
| app-eventloop | 8,758,636 | 84 | 30 | 2,070,934 | 27 | 1,323,107 | 851,397 | 0 | 339,140 | 746,681 | 1 | 40 |
| app-functional | 9,795,068 | 39 | 31 | 1,409,288 | 8 | 82,088 | 182,088 | 0 | 129,680 | 1,100,481 | 188,881 | 80 |
| app-generators | 2,641,661 | 12 | 10 | 1,001,080 | 0 | 0 | 2 | 120,198 | 63,440 | 283,161 | 80,001 | 80 |
| app-json | 54,324 | 17 | 17 | 696,491 | 11 | 303,071 | 303,071 | 0 | 323,780 | 11,541 | 6 | 19,840 |
| app-mapset | 2,562,176 | 81 | 23 | 1,760,740 | 0 | 0 | 200,862 | 68,518 | 20 | 1,184,941 | 1 | 170,120 |
| app-number | 3,450,591 | 45 | 41 | 4,262,184 | 0 | 0 | 2 | 0 | 81,108 | 15,049 | 20 | 591,192 |
| app-objects | 825,798 | 49 | 38 | 6,220,185 | 19 | 3,939,679 | 4,137,675 | 0 | 1,937,010 | 565,111 | 60,001 | 32,130 |
| app-proxy | 1,083,801 | 58 | 48 | 3,326,730 | 0 | 0 | 7 | 428,458 | 489,570 | 331,831 | 1,800 | 848,010 |
| app-templating | 846,363 | 43 | 23 | 1,728,841 | 1 | 339,631 | 339,631 | 0 | 90,030 | 983,849 | 1,259,675 | 121,560 |
| app-text | 1,157,801 | 26 | 14 | 741,180 | 0 | 0 | 0 | 0 | 48 | 94,825 | 91,798 | 664,332 |
| app-typedarray | 1,568,428 | 23 | 23 | 2,537,664 | 0 | 0 | 11 | 0 | 108 | 157 | 2 | 578,556 |
| app-vdom | 14,814,751 | 42 | 26 | 2,707,324 | 4 | 573,919 | 573,922 | 0 | 999,195 | 636,894 | 41,438 | 107 |
| zoo-richards | 45,754,723 | 21 | 0 | 0 | 1 | 1,133,101 | 0 | 0 | 0 | 300 | 0 | 600 |
| zoo-deltablue | 35,977,880 | 128 | 50 | 2,705,015 | 37 | 5,017,634 | 1,675,615 | 0 | 1,034,200 | 713,800 | 0 | 400 |

The four controlled substitutions below reused the compiled application units. Each substitution copied the original general reader body over the new named entry, method entry or both. The fourth also suppressed primary fills. Each entry was timed with the thread’s user-mode PMU around execution, with setup subtracted. A positive number is extra work from that reader on this workload. Recording costs are measured with both original readers in place. Each substitution can change later feedback, so the effects in the columns overlap.

| Workload | Named reader M instructions | Method reader M instructions | Primary recording M instructions | Recorder entries | Records installed |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-async | +43.68 | +189.33 | +0.01 | 40 | 11 |
| app-classes | +38.75 | +29.82 | +43.58 | 628,853 | 36 |
| app-eventloop | +21.51 | +50.22 | +1.95 | 204 | 78 |
| app-functional | +23.38 | +138.38 | +0.01 | 80 | 10 |
| app-generators | +4.17 | +77.59 | -0.00 | 41 | 20 |
| app-json | +15.28 | -2.45 | +0.08 | 19 | 8 |
| app-mapset | +18.82 | +38.84 | +0.03 | 127 | 78 |
| app-number | +36.30 | +11.15 | +0.81 | 74 | 42 |
| app-objects | +126.45 | +57.59 | +12.93 | 46 | 14 |
| app-proxy | +28.88 | +29.97 | +0.46 | 37 | 28 |
| app-templating | +27.29 | +118.72 | +0.19 | 55 | 31 |
| app-text | -1.01 | +34.81 | +0.02 | 92 | 49 |
| app-typedarray | -162.06 | +4.22 | -0.00 | 29 | 15 |
| app-vdom | +22.94 | +77.52 | +1.55 | 78 | 37 |
| zoo-richards | +0.01 | -36.11 | +5.16 | 39 | 36 |
| zoo-deltablue | +64.30 | -65.19 | +5.33 | 46,914 | 96 |

In app-classes, 628,853 calls to the recorder installed 36 primary records. The emitted return branches showed 286,435 returns at an occupied record and 310,762 at an unsupported depth in the full run including setup. The final writer skips an occupied record at the call site and filters the secondary chain’s depth before attempting to pack it. In app-objects, 3,939,679 of 4,347,710 shape mismatches occurred at its 19 hot sites that saw several compact layouts. Across the general miss there were 3,344,865 searches of a compact receiver’s slots, and 1,597,458 subsequent secondary-chain lookups returned a result. The negative-chain check above lets a different shape with a conclusive absence filter reuse the prototype proof. Across all sixteen inputs the original primary saw only eleven stale-epoch exits, all in app-proxy.

An intermediate candidate passed the Zoo gate but exceeded the application budget on Map/Set and Richards. A controlled change to the two cold epoch exits in its runtime Wasm replaced their tail calls with inline hint clearing and a branch to the full miss, holding all other code and all application units fixed. This saved 16.66 million instructions in app-async, 27.43 million in app-mapset, 63.25 million in Richards and 115.15 million in DeltaBlue. The census recorded zero executions of either exit in all four workloads. The extra direct call site changed the machine code executed on the ordinary path. The selected compact implementation clears the hints inline and continues through the independently guarded secondary paths. In the intermediate build, two general-miss call sites were also responsible for 312,332 attempts to pack a primary in app-classes, including 280,356 rejected on depth across the recorder. The final call sites use the mode already returned by the chain lookup to request packing only for a one- or two-link holder.

Final recording calls fell from 676,728 to 33,034. App-classes accounted for 32,080. Of these, 26,953 returned at the check of the live key and descriptor flags, 5,050 found a different receiver shape, and only 24 returned at the depth check. The different-layout absence path returned 1,636,323 times, including 1,387,499 in app-objects and 221,324 in app-vdom.

An additional census of the final runtime counted the actual successful returns after checking a different layout’s key filter. It also counted every primary recording call after the writer changes.

| Workload | Cross-layout absence hits in final | First-merge recording calls | Final recording calls |
| --- | ---: | ---: | ---: |
| app-async | 0 | 40 | 40 |
| app-classes | 15,000 | 628,853 | 32,080 |
| app-eventloop | 12,500 | 204 | 97 |
| app-functional | 0 | 80 | 80 |
| app-generators | 0 | 41 | 41 |
| app-json | 0 | 19 | 21 |
| app-mapset | 0 | 127 | 127 |
| app-number | 0 | 74 | 74 |
| app-objects | 1,387,499 | 46 | 40 |
| app-proxy | 0 | 37 | 38 |
| app-templating | 0 | 55 | 55 |
| app-text | 0 | 92 | 92 |
| app-typedarray | 0 | 29 | 29 |
| app-vdom | 221,324 | 78 | 78 |
| zoo-richards | 0 | 39 | 36 |
| zoo-deltablue | 0 | 46,914 | 106 |

### Instructions at sampled reads in the applications

A second offline run timed the original packed reader and its corresponding general reader at the same sites. An independent PMU read bracketed a one-in-128 sample, grouped by state at entry. Both alternatives used the same Wasm binary, indirect call and timing wrapper. Unsampled reads used the original reader. The table shows the difference in mean instructions per completed sampled read after subtracting setup counts and sums. Negative values are savings on the packed reader. A site usually completed by the packed reader can have cold general-reader feedback. The controlled substitutions above measure the sustained cost after that feedback warms. The general alternative can update secondary feedback, so the two samples need not have identical membership. A dash means fewer than 128 net observations in either run. The last column overlaps the others and uses the hot sites with no packed hit from the exact census.

| Workload | Samples, packed / general | Inherited slot hit | Own hit | Shape mismatch | Anchor mismatch | Special receiver or fallback | Hot site with no inherited hit |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 38,619 / 38,619 | -6.0 | +21.7 | +17.0 | — | +73.0 | +43.9 |
| app-classes | 38,083 / 38,083 | -246.0 | -12.0 | +37.2 | +62.3 | +35.3 | +27.9 |
| app-eventloop | 45,877 / 45,877 | -25.3 | -11.9 | +29.2 | — | +105.2 | +61.0 |
| app-functional | 16,699 / 16,699 | -35.8 | — | +18.0 | — | +130.4 | +115.9 |
| app-generators | 8,830 / 8,830 | -38.6 | +13.5 | — | — | +115.9 | +76.2 |
| app-json | 5,434 / 5,434 | — | — | +18.0 | — | -0.4 | +7.1 |
| app-mapset | 57,251 / 57,251 | -27.6 | +13.7 | +25.1 | — | +140.6 | +112.5 |
| app-number | 33,460 / 33,460 | — | -12.0 | — | — | +51.2 | +6.4 |
| app-objects | 56,163 / 56,163 | -93.3 | — | +19.0 | — | +29.7 | +11.8 |
| app-proxy | 36,173 / 36,173 | -39.2 | +5.6 | — | — | +42.0 | +21.8 |
| app-templating | 23,272 / 23,272 | -39.0 | — | +18.0 | — | +123.9 | +102.9 |
| app-text | 6,693 / 6,693 | -39.0 | — | — | — | +53.7 | +53.1 |
| app-typedarray | 19,805 / 19,805 | — | -12.0 | — | — | +48.0 | +1.6 |
| app-vdom | 24,037 / 24,037 | -12.3 | +7.8 | +18.0 | — | +51.0 | +35.8 |
| zoo-richards | 94,540 / 94,540 | -15.8 | — | +50.0 | +67.2 | — | — |
| zoo-deltablue | 194,273 / 194,273 | -18.2 | — | +40.6 | +64.0 | -3.1 | +11.8 |

<details>
<summary>Sampled change by receiver and inherited depth, instructions per completed read</summary>

| Workload | Compact own | Dictionary own | One link, compact | Two links, compact | Function receiver | Proxy receiver | Other boxed | Special fallback |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | +8.0 | +25.0 | -6.0 | — | +17.7 | — | +44.6 | +158.9 |
| app-classes | -12.0 | — | -137.4 | -443.3 | +4.3 | — | — | +127.6 |
| app-eventloop | -11.9 | — | -25.3 | — | -5.6 | — | — | +154.2 |
| app-functional | — | — | -34.7 | — | -15.9 | — | — | +149.1 |
| app-generators | +8.0 | +25.0 | — | — | +23.3 | — | — | +125.5 |
| app-json | — | — | — | — | -16.0 | — | +48.0 | +73.0 |
| app-mapset | +8.0 | +25.0 | -27.6 | — | — | — | +48.0 | +154.0 |
| app-number | -12.0 | — | — | — | -16.0 | — | +48.0 | +64.2 |
| app-objects | — | — | -140.0 | -26.0 | -10.4 | — | +48.0 | +169.7 |
| app-proxy | -2.2 | +25.0 | -39.3 | — | -16.0 | +23.1 | +36.2 | +112.3 |
| app-templating | — | — | — | — | -16.0 | — | +48.0 | +142.2 |
| app-text | — | — | — | — | — | — | +42.8 | +146.5 |
| app-typedarray | -12.0 | — | — | — | — | — | +48.0 | — |
| app-vdom | +7.8 | — | -9.0 | — | -16.0 | — | — | +154.1 |
| zoo-richards | — | — | -15.8 | — | — | — | — | — |
| zoo-deltablue | — | — | -6.4 | -49.2 | -3.1 | — | — | — |

</details>

### Cost per receiver and failure mode

The following intervals use 65,536 repetitions after a 256-iteration warmup. The compiled JS loop in each fixture calls the selected shared lookup with the original receiver, name and site address. The control runs the identical setup and warmup with zero loop iterations. Values are user instructions per evaluation, including the same workload-specific loop and receiver selection. The alternating-layout row changes an own key while keeping one prototype. The alternating-holder row keeps the receiver layout and alternates first prototypes. The epoch row adds and deletes a property on the watched prototype every iteration. The mono rows use one stable compact layout, with the property on the receiver, its prototype or the next prototype. The boxed String and primitive String have separate rows. The proxy has an ordinary JavaScript get trap.

| Receiver at site | Named stage | Named first merge | Named final | Method stage | Method first merge | Method final |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| mono-own | 94.0 | 102.0 | 94.0 | 112.0 | 100.0 | 109.0 |
| mono-one | 165.0 | 124.0 | 172.0 | 128.0 | 122.0 | 127.0 |
| mono-two | 180.0 | 132.0 | 180.0 | 156.0 | 130.0 | 135.0 |
| own-inherited | 180.5 | 193.5 | 183.5 | 171.0 | 190.0 | 169.5 |
| poly-layout | 499.0 | 208.0 | 525.0 | 332.0 | 201.0 | 178.5 |
| poly-holder | 216.0 | 211.5 | 231.5 | 179.0 | 208.0 | 186.5 |
| dictionary-own | 101.0 | 142.0 | 101.0 | 115.0 | 140.0 | 112.0 |
| dictionary | 503.0 | 121.0 | 180.0 | 519.0 | 119.0 | 518.0 |
| absent | 176.0 | 194.0 | 180.0 | 312.0 | 362.0 | 317.0 |
| epoch | 1183.5 | 1962.5 | 1605.5 | 1147.5 | 1960.5 | 2107.5 |
| function | 185.0 | 210.0 | 185.0 | 224.0 | 208.0 | 221.0 |
| array | 295.0 | 159.0 | 209.0 | 170.0 | 157.0 | 167.0 |
| map | 267.0 | 131.0 | 171.0 | 160.0 | 129.0 | 159.0 |
| primitive | 323.0 | 170.0 | 220.0 | 207.0 | 168.0 | 204.0 |
| boxed-string | 754.0 | 770.0 | 760.0 | 793.0 | 841.0 | 791.0 |
| proxy | 1401.0 | 1417.0 | 1407.0 | 1436.0 | 1484.0 | 1434.0 |

The isolated shared named reader shows the cost of the ordering choice. Its one-link interval is 172 instructions against 165 at the stage and 124 at the first merge. Alternating compact layouts through that entry takes 525 against 499 and 208. The actual linked Browser fixture handles its warmed slots in the unit. Alternating layouts there fell from 543 to 271 instructions. Alternating first prototypes rose from 260 to 284. Mutating a watched prototype every iteration raised the native linked read from 1,191 to 1,988 including the mutation. Such a site repeatedly invalidates its own record. Stable dictionary-own reads through the shared named entry returned from 142 at the first merge to their stage cost of 101.

### Fixed-work applications and unit sizes

Median of three alternating warmed full-minus-zero `perf stat -e instructions:u` pairs on CPU 12, with a separate cache for each executable. Result digests matched for each pair. Unit Wasm is the linked unit used by that workload. Native body bytes sum Wasmtime’s individual defined-function lengths. Mapped text is the page-rounded executable section, including alignment and trampolines.

| Workload | Stage instructions | First merge vs stage | Final instructions | Final vs stage | Stage unit Wasm B | Δ Wasm B | Stage native body B | Δ native body B | Δ mapped text B |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-async | 8,509,920,021 | +2.738% | 8,504,059,851 | -0.069% | 122,735 | -107 | 366,634 | -404 | +0 |
| app-classes | 9,397,112,377 | +1.208% | 9,331,498,511 | -0.698% | 116,215 | -125 | 335,203 | -373 | +0 |
| app-eventloop | 5,741,467,339 | +1.267% | 5,681,221,833 | -1.049% | 85,651 | -106 | 264,172 | -578 | +0 |
| app-functional | 11,424,859,559 | +1.416% | 11,418,867,719 | -0.052% | 88,352 | -107 | 220,768 | -124 | +0 |
| app-generators | 45,217,842,156 | +0.181% | 45,215,733,802 | -0.005% | 144,846 | -107 | 470,903 | -310 | +0 |
| app-json | 16,973,588,905 | +0.076% | 16,973,104,386 | -0.003% | 64,083 | -106 | 129,516 | -92 | +0 |
| app-mapset | 7,942,149,928 | +0.735% | 7,934,602,208 | -0.095% | 80,698 | -105 | 195,708 | +54 | +0 |
| app-number | 11,504,598,622 | +0.412% | 11,495,395,593 | -0.080% | 64,295 | -107 | 156,122 | -140 | +0 |
| app-objects | 9,812,684,086 | +2.099% | 9,478,709,566 | -3.403% | 62,467 | -106 | 147,719 | -92 | +0 |
| app-proxy | 16,790,514,612 | +0.351% | 16,782,149,542 | -0.050% | 58,424 | -106 | 134,027 | -213 | +0 |
| app-templating | 7,899,790,745 | +1.849% | 7,893,230,456 | -0.083% | 80,662 | -106 | 155,013 | -124 | +0 |
| app-text | 7,436,144,462 | +0.455% | 7,430,022,000 | -0.082% | 72,729 | -106 | 155,976 | -92 | +0 |
| app-typedarray | 12,975,328,942 | -1.216% | 12,968,857,419 | -0.050% | 75,787 | -106 | 175,613 | -92 | +0 |
| app-vdom | 8,229,026,419 | +1.249% | 8,173,871,268 | -0.670% | 109,535 | -76 | 301,120 | -179 | +0 |
| zoo-richards | 7,286,014,960 | -0.212% | 7,267,263,176 | -0.257% | 91,167 | -106 | 273,043 | -329 | +0 |
| zoo-deltablue | 9,564,621,287 | -0.268% | 9,411,320,241 | -1.603% | 113,816 | -106 | 354,159 | -928 | +0 |

The geometric mean changed by -0.460% across the fourteen applications and by -0.519% with Richards and DeltaBlue included.

In all 16 linked application units, the local named and method readers each compiled to 337 native bytes on both builds. Their Wasm body lengths also matched. The largest increase in total native function-body bytes was +54 B in app-mapset. Two Map/Set caller bodies grew by 192 and 32 native bytes while retaining their Wasm body lengths. A third shrank by 14 native bytes, and omitting its 156-byte local method-target helper gave the 54-byte net increase. The size table includes the actual caller code after native compilation.

The shared Script runtime itself changed from 2,294,009 to 2,296,793 Wasm bytes and from 9,638,439 to 9,691,087 native function-body bytes. Its mapped executable section changed from 10,956,800 to 11,010,048 bytes. These fixed costs occur once per shared runtime.

Cold native compilation used 32 adjacent stage/final pairs on CPU 3 with one Rayon worker, alternating order. Each run removed its independently linked unit’s native cache file, kept the runtime warm, and checked the digest against an immediate warm execution. The zero-iteration units contain the same application functions and minimize driver work outside the compiler’s timing interval.

| Independent unit | Stage wall ms | Final wall ms | Paired wall | Stage CPU ms | Final CPU ms | Paired CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 185.1 | 183.8 | -0.71% | 183.8 | 182.7 | -0.68% |
| app-templating | 120.2 | 121.8 | +0.39% | 119.5 | 121.0 | +0.48% |

### Linked child-realm properties

The published columns come from the interpreter integration in `docs/interp-props.md`. Stage and final use the same Browser child runtime fixture, with native compilation or an infinite tier threshold. Each value is the median of three warm 8,192-operation batches in user-mode instructions per iteration.

| Operation | Native published | Native stage | Native final | Interpreter published | Interpreter stage | Interpreter final |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| brand-control | 246.2 | 246.2 | 246.2 | 667.3 | 673.4 | 662.4 |
| cb-target | 146.2 | 146.2 | 146.2 | 637.6 | 643.6 | 631.6 |
| op-own | 88.2 | 88.2 | 91.2 | 282.3 | 288.3 | 282.3 |
| op-write | 112.2 | 112.2 | 112.2 | 325.3 | 332.3 | 327.3 |
| op-dense | 118.2 | 118.2 | 118.2 | 288.3 | 295.3 | 287.3 |
| op-one | 159.2 | 159.2 | 114.2 | 301.3 | 307.3 | 304.3 |
| op-two | 174.2 | 174.2 | 122.2 | 320.3 | 326.3 | 312.3 |
| op-method | 234.2 | 234.2 | 229.2 | 640.3 | 649.3 | 642.3 |
| op-dict | 94.2 | 94.2 | 99.2 | 327.3 | 334.3 | 334.3 |
| op-absent | 170.2 | 170.2 | 225.2 | 425.3 | 432.3 | 421.3 |

On the seven requested operation rows the largest increase over the interpreter branch’s published count is three instructions. The separately reported dictionary own lookup has a larger difference. It uses 99 native and 334 interpreted instructions against the published 94 and 327. Against its paired stage it costs five more native instructions and the same number in the interpreter. The site still checks the live dictionary key and descriptor.

The callback fixture below is the one from the original method-cache report. It includes the loop and callback. The interpreter can now finish a plain inherited data read in the caller’s register window. An invalidation, accessor or null result can still enter the full function. The regressions compare observable getter calls, receiver identity, shadowing and argument order.

| Operation | Native stage | Native first merge | Native final | Interpreter stage | Interpreter first merge | Interpreter final |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| control | 244.2 | 244.2 | 244.2 | 683.4 | 682.4 | 672.4 |
| plain-call | 317.2 | 317.2 | 317.2 | 2035.3 | 2024.3 | 2016.3 |
| map-own | 587.2 | 321.2 | 319.2 | 1645.3 | 1382.3 | 1649.3 |
| map-read | 485.2 | 342.2 | 341.2 | 1545.3 | 1404.3 | 1400.3 |
| map-call | 502.2 | 467.2 | 466.2 | 2032.3 | 1889.3 | 1885.3 |
| array-own | 859.2 | 357.2 | 355.2 | 1911.3 | 1412.3 | 1407.3 |
| array-read | 513.2 | 370.2 | 368.2 | 1567.3 | 1426.3 | 1421.3 |
| array-call | 1119.2 | 1102.2 | 1100.2 | 2671.3 | 2528.3 | 2523.3 |
| string-length | 379.2 | 388.2 | 379.2 | 1514.3 | 1472.3 | 1508.3 |
| string-read | 541.2 | 381.2 | 379.2 | 1595.3 | 1437.3 | 1432.3 |
| string-call | 455.2 | 455.2 | 455.2 | 2281.3 | 2121.3 | 2116.3 |
| class-own | 315.2 | 315.2 | 313.2 | 716.4 | 715.4 | 709.4 |
| class-read | 393.2 | 337.2 | 336.2 | 1364.3 | 1364.3 | 765.4 |
| class-call | 395.2 | 396.2 | 395.2 | 2130.3 | 2126.3 | 2114.3 |
| subclass-own | 315.2 | 315.2 | 313.2 | 716.4 | 715.4 | 709.4 |
| subclass-read | 408.2 | 345.2 | 344.2 | 1383.3 | 1372.3 | 773.4 |
| subclass-call | 423.2 | 404.2 | 403.2 | 2148.3 | 2134.3 | 2122.3 |
| assigned-own | 315.2 | 315.2 | 313.2 | 716.4 | 715.4 | 709.4 |
| assigned-read | 393.2 | 337.2 | 336.2 | 1364.3 | 1364.3 | 765.4 |
| assigned-call | 395.2 | 387.2 | 386.2 | 2148.3 | 2144.3 | 2132.3 |
| dict-own | 321.2 | 355.2 | 321.2 | 1385.3 | 1421.3 | 1376.3 |
| dict-read | 735.2 | 334.2 | 333.2 | 1799.3 | 1401.3 | 1397.3 |
| dict-call | 797.2 | 384.2 | 383.2 | 2589.3 | 2186.3 | 2183.3 |

Against the original method-cache branch’s published native table, Map stayed at 341 instructions. Array and primitive String each fell by one. Class, subclass, assigned and dictionary method reads each rose by one. All seven interpreted reads retired fewer instructions than on that branch.

The round-one fixture reads `map.get` on a captured Map. Both builds used the same set of callbacks, including the identity control, and the same warm driver.

| Captured map.get | Stage total | Stage control | Stage over control | Final total | Final control | Final over control |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| native | 501.2 | 246.2 | 255.0 | 361.2 | 246.2 | 115.0 |
| inf | 1578.3 | 673.4 | 905.0 | 1429.3 | 662.4 | 767.0 |

### Verification

Both landing gates used the supplied `cand-eac98b41-ferroscript` binary. Each gate ran seven interleaved score and compile repetitions with the 5% score, 15% compile-time and 2% Wasm-size limits. The following checks ran separately in the memory-limited scope.

| Check | Collections and forwarding stage | Final runtime |
| --- | ---: | ---: |
| Library | 718 passed, 44 ignored | 719 passed, 46 ignored |
| JavaScript regressions | 1828 passed | 1830 passed |
| CLI | 29 passed, 0 ignored | 29 passed, 0 ignored |
| Encoded interpreter corpus, threshold 2 | 1828 passed, 9,792 compilations | 1830 passed, 9,828 compilations |
| Encoded interpreter corpus, threshold ∞ | 1828 passed, 0 compilations | 1830 passed, 0 compilations |
| Agent worktree check | Passed | Passed |
| Vendored Wasmtime replay and JAWSM delta | Passed | Passed |
| Zoo gate | 54/54 metrics passed | 54/54 metrics passed |

The final Browser foreign-prototype regression also passed at thresholds 2 and ∞. The full library run covered the eager form. The new regressions check forwarding to captured Object operations and a previously negative read site that later observes an own shadow, another prototype or an inherited getter.

The gate uses whole-program Zoo modules. The fixed-work application table above measures independently linked units. Relative changes below use the staged integration executable as the gate reference for both columns.

| Gate workload | Stage instructions | Final instructions | Stage score | Final score | Stage compile time | Final compile time | Stage Wasm | Final Wasm |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| raytrace | -0.57% | +0.27% | +0.00% | -3.30% | +2.21% | +1.84% | +0.23% | +0.37% |
| richards | -0.00% | -0.08% | -0.30% | -3.15% | +2.81% | +3.96% | +0.24% | +0.38% |
| navier-stokes | -0.00% | -0.00% | +0.74% | -0.44% | +2.93% | +0.38% | +0.24% | +0.39% |
| deltablue | -0.00% | -0.15% | -0.51% | +0.78% | -0.04% | +0.41% | +0.24% | +0.37% |
| splay | -0.00% | +0.25% | -0.58% | +1.45% | -0.69% | +0.90% | +0.33% | +0.53% |
| crypto | +0.00% | +0.94% | -1.75% | +3.83% | +3.02% | +0.27% | +0.22% | +0.36% |

Per-site branch counts, raw sampled instructions, per-function native lengths and separate receipt logs for the two commits are in this worktree’s `target/method-integration/`. The linked fixtures use `interp_props child native DIR` and `interp_props child inf DIR` with matching sources and call drivers. The per-site instrumentation was applied to Wasm after compilation and is absent from both measured production binaries.

## Measurement

The linked Browser fixture runs in a child realm and passes the receiver
to a callback in an 8,192-iteration loop. Own and inherited slots contain
the same Function. The Array and Map own controls have an additional own
property. Their inherited counterparts are ordinary unmodified instances.
The primitive string's own control is its `length`. Classes and shared
prototype objects have the same receiver for their own and inherited
controls. Setup and collection occur outside the PMU interval. Values are
retired user instructions per iteration, median of three warm intervals on
CPU 12 on an AMD Ryzen 9 7950X. The native and interpreter-only loops use
identical JavaScript.

The ignored library tests are `method_read_costs`, `method_read_components`
and `brand_call_costs`. Set `FERROSCRIPT_BRAND_RELEASE=1` and
`FERROSCRIPT_AGENT_CPUS=12` for each run. Leave the tier threshold unset for
eager native code and set `FERROSCRIPT_TIER_THRESHOLD=inf` for interpreter
dispatch. The brand fixture also supports threshold 2 with a host checkpoint
between batches. The component fixture calls the shared runtime's live
exports from a counted Wasm loop. Its intervals include operand loads, call,
return and the loop backedge. Cold lookup helpers, whole reads and callee
guards have overlapping intervals.

For example, this runs the linked native read and call pairs.

```sh
systemd-run --user --scope -q -p MemoryMax=24G -p MemorySwapMax=0 -- timeout 1200 \
  env FERROSCRIPT_BRAND_RELEASE=1 FERROSCRIPT_AGENT_CPUS=12 \
  scripts/agent-cargo.sh test --lib -- method_read_costs --ignored --nocapture
```

The parked `agent/claude-method-direct` experiment measured a prototype call
at 320 versus 282 instructions, with improvements of 3.8% on Richards and
4.3% on DeltaBlue. Emitting both arms of the direct call at every eligible
site grew the units by 3.6% and 4.6%. The current compiler already recognizes
assigned and literal methods in `direct_method_targets`. The original
experiment and its size measurements are in
[assigned-method-direct-calls.md](assigned-method-direct-calls.md).
The collection, forwarding and private-field fixtures are described in
[brand-calls.md](brand-calls.md).

## What the lookup does

The cold path checks the receiver's own properties. A compact object gets
its keys, attributes and slot order from its immutable PropertyShape. Its
values live in a separate array. A dictionary can reject an absent key with
its key filter and can use its index to find a Property record. Looking up
a prototype repeats the process until the first descriptor is found.
A data slot already contains the JavaScript value as a Wasm GC reference,
so returning a Function needs no wrapper or type conversion. An accessor
uses the ordinary getter call with the original receiver.

The staging x86-64 code for a dictionary holder checks the element bounds,
loads the Property reference, rejects a null entry and compares the stored
key to the requested name. The data-versus-accessor check itself is a flags
load, `test $0x18` and a conditional branch. One load then returns the value.
A validated compact data layout needs no flag load on the hit. In the
direct-call guard the machine code separately checks the Function type,
compares its code index, then compares the stored realm and protocol bits
to the current runtime. The measured guard interval includes its return.

These Browser prototypes were all compact. Map.prototype had 13 keys and
24 backing slots, Array.prototype 40 and 48, and String.prototype 51 and 64.
The class prototype had two keys and the assigned-method prototype had one.
The subclass traversed its own prototype and then its parent's. The
dictionary receiver in the fixture had 91 own keys and a compact prototype.
On an unrecorded compact lookup, `fs_compact_slot` checks the shared
512-slot hint and the shape's key filter. A possible match searches linearly
through at most four keys. Larger layouts use the shape's lazily built
open-addressed index. A positive site hit skips these searches for both
the receiver and holder.

* An ordinary Map has an internal CollectionTable and an empty compact
  property layout. The old named-read entry routed this internal-value
  receiver through the general lookup. Its method-call entry already had
  a direct-holder check. Both entries now accept the collection after
  testing its internal type.
* An Array with no named properties has a null property map. For a recorded
  non-index name, this single field proves the own miss. The reader checks
  the actual Array prototype and its compact shape before using the slot.
* A primitive string has own indexed characters and length. For another
  recorded name the reader loads String.prototype in the current realm and
  checks the holder layout. The initial fill classifies the key. The warm
  read allocates no boxed String.
* The class and assigned-method receivers have compact own layouts. An
  unchanged first-prototype identity and epoch remove the descriptor search.
  The subclass hit still reads a second prototype reference. The dictionary
  case uses a complete indexed own miss when it records the site. A warm hit
  on that same watched receiver can skip the index.

The interpreter's named Get reads the canonical name at bytecode offset 1
and passes the inline cell at offset 5 to the same Wasm read entry. Its
accumulator holds the returned reference. Interpreter method calls include
operand and call dispatch. The component measurements below apply to the
Wasm part of both execution modes. The JavaScript tables include the
different dispatch costs. The direct-target component tests the Function,
expected code index and protocol flags against the running realm and
strictness. The strict class fixture fails the particular plain guard in
that component test. The compiled call can select the appropriate guard
from the function's creation metadata.

## Cache ownership and invalidation

The runtime fills the record in `fs_record_read_layout`. The compiler's
`method_sites::entry` emits the shared reader and the eager unit reader.
`call_protocol::direct_calls` handles the subsequent callee guard.
[Runtime fill](../vendor/jawsm/src/wasm.rs) ·
[Read entry](../src/lookups/method_sites.rs) ·
[Call guards](../src/call_protocol.rs)

Each static named read keeps one primary layout in its existing 32-byte
cell. The last two words either hold an own shape and slot, as before, or
an inherited lookup. For a compact Object the inherited record stores the
receiver shape, the identity of its first prototype, the shared watch epoch,
a second-link bit and a six-bit data slot. For a dictionary the anchor is
the receiver itself. The proof covers one dictionary receiver and a direct
holder. A hit follows the live links and reads the value currently occupying
the slot. The site holds scalar integers and creates no GC root.

| Change | What the next read checks |
| --- | --- |
| Add or delete an own property on a compact receiver | The new receiver shape must match. Returning to an earlier immutable shape restores its original key and descriptor layout. |
| Shadow a name on a dictionary | The identity and epoch of the watched dictionary must match. A fresh own lookup precedes any inherited refill. |
| Replace the method with another data value | Read the live slot. A replacement Function, a noncallable value and a different closure of the same code are all observable. |
| Add or delete a name on an intermediate prototype, remove the holder slot, change its descriptor, or materialize its compact map | Structural changes to watched objects advance the existing watch epoch. A getter runs with the original receiver. |
| Make either prototype nonextensible | Extensibility changes a flag outside the identity bits. An existing data property still supplies its live value. A later deletion invalidates the record. |
| Change the receiver's prototype | Check the identity of the actual first prototype. |
| Change an intermediate prototype link | Its structural mutation advances the epoch. Walk the new chain. |
| Encounter a Proxy | A proxy receiver and an intervening proxy cannot supply a positive data-slot proof. The full lookup handles the trap, exceptions and revocation. |
| Switch realms | The shape and identity spaces and watch epoch are shared by the runtime. The guard uses the actual receiver and its actual first prototype. Primitive strings use the executing realm's String.prototype. The call retains its realm guard. |
| Change Array named properties | An inherited hit requires an Array without an own property map and checks its live prototype's shape. A compact own hit checks its own map's shape. A dictionary hit validates the live key and data flags. Numeric index names and length use their array semantics. |

A different layout or first prototype uses the existing lookup. Its
secondary chain cache has 4,096 direct-mapped six-word entries, and the
pre-existing holder cache has at most 1,024 scalar records and 1,024
references per runtime. Collisions use the ordinary lookup or replace a
secondary record. Recording a short chain reuses the watch bit and identity
in the existing PropertyMap header. Added storage is **zero bytes per site
and per prototype**. A watched record with a slot above 63, an anchor ID outside
1–32,767, an epoch outside 1–33,554,431 or a longer chain retains the
existing general lookup. Epochs and IDs are checked before packing.

The regression in `tests/js/prototype-read-guards.js` compares against
Node's output. It exercises shadowing, deletion, replacement, an accessor
that changes its own descriptor and re-enters the site, receiver and
intermediate relinking, proxies, dictionary shapes, several layouts at a
single site, lexical receivers and argument evaluation order. The linked
Browser test `inherited_method_site_follows_foreign_prototypes` mutates the prototype
link of a foreign receiver in the embedding API's two-realm fixture.

A routine data overwrite of the method has no epoch cost. JavaScript arguments
can therefore replace a method after its Function has been read and before
the call. The caller keeps the evaluated Function and its original receiver.
A shape miss or an anchor mismatch goes to the legacy polymorphic lookup. If
the anchor matches but the epoch is stale, the reader clears the primary
record and the old receiver-shape hint, then runs the ordinary miss from
the receiver before following a link or calling a getter. This also handles
a dictionary that acquired its own property.

The native reader loads the receiver and anchor as two 16-bit fields.
Comparing the identity difference under the identity-bit mask avoids two
repeated shifts in the generated x86 code. The flag bits of a prototype
can change independently of its identity. Own accessor records still go
through the descriptor lookup. Their slot word has epoch zero, which a
live prototype record can never have.

The linked Browser and its interpreter use the same scalar site record.
An eager script unit can emit one reader for named properties and one for
method calls. Promoted units retain their small local readers, which forward
misses to the runtime. The proof covers all names using the same two helpers.

Whole-program native code keeps its inlinable own-property entry, its typed
continuation for other shapes, and its direct and polymorphic prototype
checks for method calls. Its untyped named-read miss tests for a recorded
prototype slot before entering the new reader. These choices affect the
order of checks. Each path reads the actual slot or uses ordinary lookup.

The gate's fixed drivers isolated the cost of replacing the whole-program
entry. Changing that entry alone brought Richards from 847.5 million back
to 675.5 million instructions and DeltaBlue from 998.7 million back to
858.6 million. Routing every shape miss through the new reader also cost
Splay 731.3 million instructions, against 664.7 million at staging.
Keeping its typed continuation reduced that to 678.8 million. Linked
Browser microbenchmarks alone did not predict this difference.

## Runtime component intervals

| Receiver | Own probe, stage | Prototype dispatcher, stage | Holder slot and descriptor, stage | Named read, stage → final | Method read, stage → final |
| --- | ---: | ---: | ---: | ---: | ---: |
| Map.get | 55 | 49 | 66 | 231 → 95 | 124 → 93 |
| Array.at | — | 97 | 66 | 259 → 123 | 134 → 121 |
| String.charAt | — | 127 | 72 | 287 → 134 | 171 → 132 |
| Class own | 54 | — | — | 59 → 67 | 77 → 65 |
| Class method | 55 | 43 | 66 | 137 → 89 | 93 → 87 |
| Subclass method | 55 | 43 | 66 | 152 → 97 | 121 → 95 |
| Assigned method | 60 | 43 | 62 | 137 → 89 | 93 → 87 |
| Dictionary method | 42 | 43 | 62 | 479 → 86 | 495 → 84 |

The Map own miss here is on an empty compact layout. A warm hit no longer
searches its prototype's 13 keys. The class case has one own property, and
the subclass has one additional prototype link. The holder-only interval
starts with an actual holder and slot hint. It includes reading or checking
the descriptor. The independent direct-callee guard interval was 37 instructions
on the stage build. There is no JavaScript conversion between a returned
reference and the next call's callee operand.

## Linked JavaScript reads and calls

| Operation | native stage | native final | interpreter stage | interpreter final |
| --- | ---: | ---: | ---: | ---: |
| control | 244 | 244 | 1535 | 1535 |
| plain-call | 316 | 316 | 2867 | 2867 |
| map-own | 584 | 319 | 2400 | 2142 |
| map-read | 484 | 341 | 2300 | 2164 |
| map-call | 499 | 465 | 2756 | 2620 |
| array-own | 856 | 355 | 2672 | 2178 |
| array-read | 512 | 369 | 2328 | 2192 |
| array-call | 1116 | 1100 | 3398 | 3262 |
| string-length | 378 | 387 | 2275 | 2238 |
| string-read | 540 | 380 | 2356 | 2203 |
| string-call | 452 | 452 | 3008 | 2855 |
| class-own | 312 | 313 | 2128 | 2136 |
| class-read | 390 | 335 | 2206 | 2158 |
| class-call | 390 | 395 | 2958 | 2910 |
| subclass-own | 312 | 313 | 2128 | 2136 |
| subclass-read | 405 | 343 | 2221 | 2166 |
| subclass-call | 418 | 403 | 2973 | 2918 |
| assigned-own | 312 | 313 | 2128 | 2136 |
| assigned-read | 390 | 335 | 2206 | 2158 |
| assigned-call | 390 | 383 | 2976 | 2928 |
| dict-own | 318 | 353 | 2134 | 2175 |
| dict-read | 732 | 332 | 2548 | 2155 |
| dict-call | 792 | 380 | 3318 | 2925 |
| class-call-own | 441 | 426 | 2880 | 2888 |
| subclass-call-own | 441 | 426 | 2880 | 2888 |
| assigned-call-own | 441 | 426 | 2898 | 2906 |
| dict-call-own | 443 | 466 | 2904 | 2945 |

The native class read costs 22 instructions over its own-property control
through one link and 30 through two. The corresponding interpreter differences
are 22 and 30. The native dictionary read fell from 732 to 332, and the Array
named own read from 856 to 355. Native calls of the class method take 395 and 403
instructions, compared with 335 and 343 for just obtaining the method. A direct
call in this fixture adds 72 over its control. For statically recognized
ordinary or class method bodies the call now uses the same code-index, realm
and protocol guard as a known function. A name alone retains the lexical-this
test. Unrecognized functions, callable proxies and cross-realm calls retain
ordinary dispatch. The native String.charAt call uses its existing dedicated string lowering. Its standalone property read uses the named reader.

The second link adds a checked prototype load. Caching the holder itself would require a lifetime rule for cross-realm objects and retired units.

The linked native class own read moved from 312 to 313, and its method call from 390 to 395. The old method entry already specialized direct prototype calls. Its standalone read benefits more from this change. An own dictionary data hit also goes through the shared helper.

## Round-one operations remeasured

The round-one callback reads a captured Map. Its native control was 246 instructions, and reading `map.get` alone went from 499 to 360 instructions. That changes its cost above control from 253 to 114. The dedicated receiver-argument fixture above has its own control.

| Operation | native stage | native final | interpreter stage | interpreter final | promoted stage | promoted final |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| control | 246 | 246 | 1554 | 1554 | 246 | 246 |
| public | 327 | 332 | 2168 | 2176 | 304 | 304 |
| symbol | 413 | 413 | 2350 | 2350 | 413 | 413 |
| object-index | 373 | 373 | 2296 | 2296 | 373 | 373 |
| map-method | 499 | 360 | 2340 | 2204 | 515 | 379 |
| map-hit | 640 | 609 | 2904 | 2768 | 655 | 624 |
| map-miss | 648 | 617 | 2905 | 2769 | 663 | 632 |
| map-has-miss | 681 | 666 | 2941 | 2805 | 670 | 639 |
| map-has | 666 | 651 | 2926 | 2790 | 655 | 624 |
| map-object | 534 | 503 | 2834 | 2698 | 550 | 519 |
| map-insert | 1230 | 1199 | 3685 | 3549 | 1243 | 1212 |
| map-update | 695 | 664 | 3053 | 2917 | 708 | 677 |
| weak-insert | 1393 | 1366 | 3884 | 3754 | 1406 | 1379 |
| weak-update | 563 | 536 | 2959 | 2829 | 576 | 549 |
| weak-get-miss | 473 | 440 | 2875 | 2628 | 489 | 456 |
| weak-has-miss | 503 | 486 | 2911 | 2664 | 496 | 463 |
| weak-own-get | 520 | 487 | 2929 | 2682 | 536 | 503 |
| weak-own-has | 545 | 528 | 2953 | 2706 | 538 | 505 |
| apply-get | 556 | 556 | 2866 | 2866 | 556 | 556 |
| apply-has | 581 | 581 | 2890 | 2890 | 581 | 581 |
| bound-insert | 1444 | 1444 | 3827 | 3827 | 1444 | 1444 |
| apply-insert | 1424 | 1424 | 3915 | 3915 | 1424 | 1424 |
| bound-update | 614 | 614 | 2902 | 2902 | 614 | 614 |
| apply-update | 592 | 592 | 2990 | 2990 | 592 | 592 |
| private-in | 784 | 782 | 3473 | 3498 | 823 | 807 |
| private-get | 950 | 934 | 3495 | 3520 | 977 | 961 |
| public-static | 781 | 766 | 3327 | 3360 | 774 | 758 |
| symbol-string-control | 327 | 332 | 2168 | 2176 | 304 | 304 |
| key-only | 265 | 265 | 2083 | 2083 | 265 | 265 |
| symbol-only | 265 | 265 | 2083 | 2083 | 265 | 265 |
| array-two | 363 | 363 | 2609 | 2609 | 363 | 363 |
| call-update | 842 | 826 | 3420 | 3445 | 852 | 836 |
| function-apply | 873 | 857 | 3146 | 3171 | 879 | 863 |
| reflect-named | 676 | 664 | 3069 | 3077 | 632 | 632 |
| js-direct | 404 | 404 | 2598 | 2598 | 404 | 404 |
| js-bound | 592 | 592 | 3664 | 3664 | 915 | 915 |
| js-call | 783 | 767 | 3897 | 3922 | 793 | 777 |
| js-reflect | 636 | 624 | 3812 | 3820 | 592 | 592 |
| js-apply | 833 | 817 | 3889 | 3914 | 839 | 823 |
| symbol-later | 511 | 511 | 2448 | 2448 | 511 | 511 |

The private field read costs 168 native instructions over the matching static public field reader. The first Symbol read costs 81 over the string control. A compact string layout or prototype epoch cannot establish a private environment's identity or a Symbol key's identity. Private reads still validate the lexical environment and initialized brand slot. A Symbol-index hint would need a computed-key site and a comparison against the live Symbol record. These rows measure the effect of the named-read work on their surrounding code. The first Symbol read itself remained at 413 native instructions. A private fast path would also need to shorten lexical environment resolution before the brand check.

## Application and Zoo instruction counts

Full-run minus zero-iteration user instructions, measured on CPU 12. Each
binary used a warm, separate compiler cache. The table uses three alternating
repetitions after one warm-up and checks the output digest across binaries.
Main is the supplied `2dcafdb7` binary. The checked staging merge
`bbf8f1bff` includes the first collection round and the queued
Object.defineProperty/Object.create work.

| Workload | Main | Stage | Final | vs stage | vs main |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-classes | 9,589,812,952 | 9,495,502,741 | 9,609,140,947 | +1.20% | +0.20% |
| app-objects | 9,841,946,728 | 9,883,235,996 | 10,088,820,584 | +2.08% | +2.51% |
| app-functional | 11,590,880,820 | 11,595,186,872 | 11,756,976,773 | +1.40% | +1.43% |
| app-eventloop | 6,041,746,251 | 6,010,671,050 | 6,077,003,975 | +1.10% | +0.58% |
| app-mapset | 8,164,217,334 | 7,992,637,690 | 8,050,997,954 | +0.73% | -1.39% |
| app-templating | 7,944,551,960 | 7,949,801,113 | 8,095,876,405 | +1.84% | +1.90% |
| app-vdom | 8,296,700,861 | 8,338,339,794 | 8,441,110,836 | +1.23% | +1.74% |
| zoo-richards | 7,350,613,331 | 7,350,616,579 | 7,332,848,631 | -0.24% | -0.24% |
| zoo-deltablue | 9,774,549,079 | 9,769,805,343 | 9,744,194,240 | -0.26% | -0.31% |
| app-async | 8,563,264,577 | 8,563,662,012 | 8,793,836,030 | +2.69% | +2.69% |
| app-generators | 45,382,449,102 | 45,401,738,766 | 45,483,493,024 | +0.18% | +0.22% |
| app-json | 16,964,883,901 | 17,000,279,556 | 17,013,127,111 | +0.08% | +0.28% |
| app-number | 11,470,353,075 | 11,470,288,782 | 11,517,759,788 | +0.41% | +0.41% |
| app-proxy | 17,036,793,234 | 16,789,786,809 | 16,848,682,178 | +0.35% | -1.10% |
| app-text | 7,445,422,189 | 7,454,055,719 | 7,487,887,313 | +0.45% | +0.57% |
| app-typedarray | 12,952,109,072 | 12,952,041,991 | 12,794,207,675 | -1.22% | -1.22% |

Across the 14 cost-study applications the geometric mean instruction change against main was +0.62%. 11 used more instructions. The Rust component loop, linked JavaScript driver and whole-program Zoo gate exercise different callers and lookup paths.

## Cold unit compilation

The table gives the unit Wasm size from `compile --link runtime` and the
Wasmtime native compile time in milliseconds for a warm runtime and a cold
native unit. Times are medians with the range
of nine runs. The native file keyed by the actual SHA-256 of the unit Wasm
was removed before each run.

| Unit | Main bytes | Stage bytes | Final bytes | Size vs main | Main ms | Stage ms | Final ms | Time vs main | Main CPU ms | Final CPU ms | CPU time vs main |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 90,680 | 90,680 | 90,574 | -0.12% | 259.6 (186.2–337) | 233.7 (192.4–296.4) | 249.3 (188.9–301.6) | -3.97% | 258.2 (185.1–298.8) | 247.8 (187.9–292.8) | -4.03% |
| app-templating | 80,183 | 80,183 | 80,077 | -0.13% | 128 (121–202.8) | 125.7 (117.8–195.6) | 189 (120.5–197) | +47.66% | 127.3 (120.3–194.9) | 187.9 (119.7–195.7) | +47.60% |

## Paired cold native compilation

The first nine samples on CPU 12 put the templating medians in opposite
timing bands, 128.0 ms on main and 189.0 ms on the final build (+47.7%).
Both binaries also produced samples near 120 ms and near 195 ms. The two
units were measured again on CPU 3, which the agent wrapper leaves available
for the gate. Thirty-two adjacent reference/candidate pairs alternated order
after one warm-up. Rayon used one worker. Each cold run removed only the
native cache file for that unit. An immediate warm run reused the file and
had to produce the same digest.

Time columns measure the CLI's `Wasmtime compile` phase directly. Absolute
columns give the median for each binary. The paired change is the median
of the 32 candidate/reference ratios. The instruction estimate subtracts
the warm process count from the cold process count, including serialization
and the difference between compilation and loading the cached module.

| Unit | Main wall ms | Final wall ms | Paired wall | Main CPU ms | Final CPU ms | Paired CPU | Main additional instructions | Final additional instructions | Paired instructions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-richards | 201.0 | 195.4 | -1.71% | 199.8 | 194.2 | -1.10% | 2,127,339,134 | 2,122,113,056 | -0.24% |
| app-templating | 124.9 | 127.3 | +0.23% | 124.1 | 126.4 | +0.53% | 1,423,718,786 | 1,422,947,013 | -0.05% |

Both units met the 15% native compilation budget in the paired run. The
initial 47.7% templating increase did not repeat. Its paired wall time rose
0.23% and its additional compiler instructions fell 0.05%.

## Collection sweep

The built-in sweep uses the matched loop control for each operation and warms both binaries on CPUs 12–15. All 52 result digests matched the stage. Values are instructions per operation.

| Operation | Native stage | Native final | Interpreter stage | Interpreter final |
| --- | ---: | ---: | ---: | ---: |
| map.clear | 1107 | 1045 | 2001 | 1729 |
| map.delete-set | 1595 | 1533 | 2660 | 2388 |
| map.for-of-8 | 4530 | 4530 | 8889 | 8889 |
| map.forEach-8 | 3794 | 3763 | 8757 | 8621 |
| map.get-number | 429 | 398 | 933 | 797 |
| map.get-object | 460 | 429 | 871 | 735 |
| map.get-string | 693 | 663 | 1105 | 968 |
| map.groupBy | 25392 | 25528 | 30673 | 30850 |
| map.has | 423 | 392 | 952 | 816 |
| map.keys-spread-8 | 2809 | 2778 | 3327 | 3191 |
| map.new-empty | 978 | 978 | 1678 | 1678 |
| map.new-from-pairs-4 | 6119 | 5983 | 6918 | 6782 |
| map.set-number | 513 | 482 | 1010 | 874 |
| map.size | 270 | 296 | 293 | 319 |
| set.add | 463 | 432 | 969 | 833 |
| set.difference | 3510 | 3479 | 3926 | 3790 |
| set.for-of-8 | 3646 | 3646 | 8000 | 8000 |
| set.has-string | 690 | 660 | 1127 | 991 |
| set.intersection | 3240 | 3209 | 3655 | 3519 |
| set.new-from-array8 | 5677 | 5541 | 6474 | 6338 |
| set.spread-8 | 2377 | 2377 | 2550 | 2550 |
| set.union | 3377 | 3346 | 3793 | 3656 |
| weakmap.has | 261 | 234 | 695 | 565 |
| weakmap.set-get | 670 | 616 | 1758 | 1499 |
| weakref.new-deref | 4608 | 4655 | 5546 | 5562 |
| weakset.add-has | 613 | 559 | 1738 | 1478 |

## Landing checks

The stage gate passed 54 of 54 metrics against the supplied `6eb14d47` binary. The string-append instruction scaling ratio was 3.986 against 4.000.

| Workload | Score | Run instructions | Compile time | Compile instructions | Wasm size | Compile faults | Compile peak RSS | Run peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| minimal | — | — | +3.83% | +0.36% | +0.36% | +0.34% | -0.06% | — |
| raytrace | +1.78% | -0.57% | +2.61% | +0.30% | +0.23% | +2.32% | +0.74% | +0.60% |
| richards | -3.37% | +0.00% | -1.54% | +0.32% | +0.24% | +0.55% | +0.04% | +0.14% |
| navier-stokes | +0.77% | +0.00% | +3.50% | +0.29% | +0.24% | +0.64% | -0.58% | -0.27% |
| deltablue | +0.21% | -0.00% | +4.16% | +0.31% | +0.24% | +0.36% | +0.80% | -0.32% |
| splay | +8.83% | -0.00% | -6.26% | +0.69% | +0.33% | +1.67% | +1.19% | -0.02% |
| crypto | +2.69% | -0.00% | +0.97% | +0.28% | +0.22% | +0.16% | -0.02% | -2.21% |

The final gate passed 54 of 54 metrics against the supplied `2dcafdb7` binary. The string-append instruction scaling ratio was 3.986 against 4.000.

| Workload | Score | Run instructions | Compile time | Compile instructions | Wasm size | Compile faults | Compile peak RSS | Run peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| minimal | — | — | +5.23% | +0.68% | +0.86% | +1.03% | +0.97% | — |
| raytrace | +6.60% | -0.29% | +3.59% | +0.47% | +0.56% | +0.65% | +0.82% | -1.22% |
| richards | -0.58% | -0.14% | -4.08% | +0.84% | +0.57% | +3.14% | +2.31% | +0.54% |
| navier-stokes | +0.19% | -0.00% | -0.17% | +0.51% | +0.58% | +0.79% | +1.13% | +0.16% |
| deltablue | +0.63% | -0.20% | -1.59% | +0.49% | +0.57% | +1.64% | +1.73% | -0.20% |
| splay | +3.17% | +2.12% | +1.14% | +0.87% | +0.80% | +2.51% | +2.19% | +0.22% |
| crypto | +2.60% | +0.96% | +4.46% | +0.41% | +0.54% | +0.28% | +0.60% | -0.22% |


On the small whole-program-entry revision (`210511f85`), one three-compile gate measured minimal-program compile time at +26.4% with +0.7% compile instructions. Seven interleaved compiles of the same two executables measured −0.6% in that row, and all 54 metrics passed. The final comparison above also uses seven compiles, with a 5% score budget, a 15% compile budget and a 2% size budget.

The staging commit is `bbf8f1bff0f765646625a49af4be0b1de4bf5804`.
Object creation and descriptor operations occupy tier-zero opcodes 207–213,
and literal apply forwarding uses opcode 214. Both native lowering families retain
their intrinsic-identity checks. The committed JAWSM changes replayed with
zero fuzz against `6eb14d47`, then matched the working vendor tree byte-for-byte.

| Check | Stage | Final |
| --- | ---: | ---: |
| Library | 715 passed, 44 ignored | 716 passed, 46 ignored |
| JS default and unoptimized | 1820 passed, 0 failed | 1822 passed, 0 failed |
| CLI | 29 passed, 0 ignored | 29 passed, 0 ignored |
| Interpreter corpus at 2, encoded | 1820 cases, 9720 compilations, 0 failures | 1822 cases, 9750 compilations, 0 failures |
| Interpreter corpus at infinity, encoded | 1820 cases, 0 compilations, 0 failures | 1822 cases, 0 compilations, 0 failures |
| Agent worktree check | Passed | Passed |

The focused Browser cross-realm test passed in eager native, threshold-2
and interpreter-only modes. The Node-derived mutation test passed in both
JS configurations and in the encoded interpreter corpus at both thresholds.

## Standalone custom targets

A custom target can finish a bare translation with lookup optimization enabled.
The whole-program reader always emitted a tail call from `fs_whole_read_miss`
to `fs_read_prototype_site` for a packed inherited slot. Previously only
the earlier JavaScript runtime installation defined that entry and its
`fs_other_read_site` and `fs_read_stale_site` continuations. The whole reader
now installs all three missing definitions in the same pass as its call sites.
It preserves existing definitions and their positions. There is no new guest
instruction, site cell or runtime check in previously complete modules.

On d7e54c62 the public API sweep reproduced the missing name with
`optimize_lookups = true` and no `install_runtime()`. Both `translate` of
checked TypeScript emitted as JavaScript and `translate_without_scripts`
failed, with either `finish` or `finish_with_text`. All twelve other
combinations of these four switches passed. In a separate run, the public
eight-script sequence with the four preludes, hints at index six, embedder
timers, runtime installation, custom WAT exports and embedded sources **passed
before the fix** with default Cargo features disabled. The embedder reported
the same unresolved call after its own installation step. Its bindings are
outside this reproduction. A test also removes just the prototype entry
between installation and whole finalization, as a check that a surviving
sibling cannot mask a missing definition.

| Producer or consumer | When the dependency exists |
| --- | --- |
| Whole-program reader | `backend::finish_partition` installs the whole reader for `Whole && optimize_lookups`. Its packed-slot miss names the prototype entry even when the application never takes the branch. Text parsing and binary encoding both require the name to resolve. |
| JavaScript runtime installer | `javascript::install` installs the shared readers unconditionally. Custom `Translation::install_runtime`, whole JS, checked JS with hints and the optional HTTP guest compiler use it. Host boundary installation, source embedding and typed exports do not themselves supply lookup helpers. |
| Interpreter | Shared Script, Browser and Test262 runtimes install the JS runtime before the tier-zero handlers. Named Get can dispatch to the prototype entry. Its leaf shortcut uses `fs_tier0_peek_inherited`, installed with that shortcut. A standalone custom target does not need either interpreter entry. Turning off function tables changes dispatch and scalar forwarding. |
| Linked native and lazy units | A unit with a local named/method entry can call the runtime's stale, other-receiver and general readers. Unit imports resolve against the matching runtime manifest. Tier-up uses that same runtime. Precompiled distribution keys include the engine build, variant, options and runtime ID. A unit and runtime from different revisions do not constitute a supported pair. |
| Native TypeScript | The strict whole native path uses unoptimized options and reachability pruning. The comparison and stateful builders also turn off lookup optimization. Native reachability follows AST and textual `call`, `return_call` and `ref.func`. The name-section pass runs after resolution. |
| Optional helpers | The own-query entries have baseline JAWSM definitions, including the generic scalar fallback. Enumeration and keyed writes have baseline definitions for the translator to name. Argument access and small-integer string conversion also have portable bodies. Shared runtime policy, web selection and host Cargo features change individual services. None guards the property-site dependency. Epoch/deadline checkpoint selection is host-side and does not introduce a custom-target Wasm call. The later object-building decimal cache first appears after this branch point. |

`custom_target_site_helpers_run` links the target with its own console, runs an
inherited method, enumerates, checks own properties, reads and adds keyed
values, uses `arguments.length`, builds a string and drains a promise job.
`custom_target_site_helpers_resolve` compiles the complete module through
both finishers. Name resolution covers references in raw WAT as well as Rust
instruction trees, including helpers outside the property-reader family.
`library_site_helpers_resolve` exercises the JS and strict TypeScript APIs,
typed/scalar, whole and linked native outputs, and the HTTP compiler in HTTP
builds. The existing runtime baseline test compares the full and filtered
helper sets for Script, Browser and Test262; it does not run the Test262 suite.
Use `scripts/agent-cargo.sh test --no-default-features --lib -- site_helpers`
to check the minimal host build. The wrapper additionally enables Wasmtime's
incremental compilation cache.

The engine's global object is a separate `GlobalThis` struct. It fails the
ordinary `Object` guard. An own-slot hit on an ordinary object reads the
actual receiver's values at a slot established by
an immutable Store-wide shape. A dictionary checks the live key and flags.
A cached absence also checks the actual first prototype's watched identity
and the Store-wide mutation epoch. Shapes, watched identities and the epoch
are allocated across realm switches. These guards do not identify two globals
merely because both occupy the current-global binding in different realms.
A caller reusing a cell for a different property name, or bypassing those
guards for a virtual global property, would need its own proof. The compile
failure does not establish that either occurs.

A separate dependent binary selected `ferroscript = { default-features = false, … }`.
Cargo resolved zero Ferroscript features. At d7e54c62 it ran the eight-source
installed target and parsed its returned WAT. Its bare optimized target failed
at the reported `return_call`. At b7a360654 both targets compiled and their
WAT parsed, and the installed script produced the expected output. The exact
embedder binding installer was unavailable for this comparison.

All 1,844 JS regressions, 725 library tests and 29 CLI tests passed. The
library run included private precompile and cache round trips for both engine
profiles. Each encoded interpreter corpus passed 1,844 cases, with 9,916
compilations at threshold 2 and zero with promotion disabled. The worktree
check and the gate against d7e54c62 passed. The minimal program and all six
Zoo programs had byte-identical Wasm. Zoo run instructions varied by at most
0.005% between binaries.
