# Linking names after realm churn

A split runtime can publish a name after an object has already acquired a property with that spelling. Compiled code uses the permanent positive address of the name's UTF-16 text. A dictionary can already hold that spelling under a negative local key. The first successful lookup through the newly published address promotes the existing property in place. No embedder API or cache-key change is required.

Computed keys now draw on a Store-wide budget of 32,768 names and 524,288 UTF-16 units. Admission considers the receiving object's layout and the spelling. The measurements and current bounds are under [Spending the admission budget](#spending-the-admission-budget).

## The failure on e7cb8abd

The Wasm runtime admitted computed property names of 1–64 UTF-16 code units to the Store's canonical table until it reached 16,384 names or 262,144 units. A property map allocated its own interned string for ineligible names. A wrapper recorded the two 16-bit halves of each newly interned string's FNV-1a hash in an 8,192-byte Bloom filter. All realms shared both the budget and the filter.

The linker treated two set bits as evidence that at least one map might still hold another physical key. It could omit some value-only names from registration, but refused an ordinary key or binding name. Native compilation could therefore succeed and linking could still fail. The interpreted expression and deferred-body paths also checked the filter. Neither garbage collection nor ordinary script-unit retirement cleared the bits.

The embedding regression at commit `124c8677` runs the starting engine. Each Browser realm creates a dictionary with 512 distinct computed widget fields, using a reused position-independent script. Between documents it restores the parent, closes the host root scope and calls `release_unused_script_units`. At frame 40 the Store had 16,384 run-time names and 16,387 linked names in all. A retained dictionary had `projectionKey0` under a local key. No dictionary had been given `renderIteme6d5c492`. Both names were refused in classic script, module, eval and Function units. Each probe uses its text as a property key, a lexical binding and a string literal.

The first column of measurements below groups 100,000 disjoint generated identifiers into 1,000 sets of 100 and tests the actual filter bytes after each frame. A bare key that hits is sufficient to reject a unit. The separate `module_link_failures_by_frame` benchmark imports 100 modules per checkpoint through the embedding module loader. Each exported function reads 100 fresh named properties. That run also includes bookkeeping from the preceding imports.

| Completed frames | Sets rejected per 1,000 | Actual ES imports failed per 100 |
| ---: | ---: | ---: |
| 32 | 0 | 0 |
| 33 | 26 | 2 |
| 34 | 78 | 15 |
| 35 | 184 | 29 |
| 37 | 429 | 46 |
| 38 | 559 | 65 |
| 40 | 755 | 81 |

Frames 33, 34 and 38 were the first sampled checkpoints where at least 1%, 10% and 50% of actual imports failed, respectively. These are workload measurements. Changing the identifier lengths, repeated names or key count changes the result.

To reproduce the original eight errors, run `timeout 1200 scripts/agent-cargo.sh test --lib -- retired_frame_names_do_not_block_links --nocapture` at `124c8677`. That commit changes only the embedding test. The branch's ignored `module_link_failures_by_frame` test and its `churn_named_frames` helper also run against e7cb8abd. They print every checkpoint before asserting that all links succeeded.

## Lookup and ownership at 47918e79

1. The linker registers new compiled keys and bindings normally. Position-independent code aliases an existing canonical address when text matches. Scope lookup, global declaration and class emission retain their integer operands. A reclaimable eval data root may still keep an entirely value-only name set local to its data region.
2. A map with a negative key is already a dictionary. In split runtimes inserting a negative key marks its ordinary key-presence bits inconclusive. Compact shapes only hold positive keys. Existing site hints, descriptor slots and integer indexes still get the first chance to answer.
3. On an integer miss the dictionary checks for a linked address and live local strings. It obtains the UTF-16 length from the ordered canonical table. Interners with fewer than eight entries scan. Larger interners probe their existing text hash index. A length and exact UTF-16 comparison identifies the interner row. The owning dictionary looks up that row's physical key.
4. On a match the dictionary writes the canonical offset into the existing descriptor. Its value, flags, identity and position in the insertion-ordered entries array stay intact. The open-addressed integer index closes the old probe chain in one pass. It moves a bucket back only when its probe from home crosses the hole, then inserts the same descriptor slot at its new home. Compact, linear-scan and global maps have no such index. Promotion invalidates a current global's separate index. If a foreign global was promoted while its realm was suspended, its first stale index miss sees the canonical interner row, clears the saved index and scans the global entries. Normal global indexing resumes on the next access.
5. Site hints and the shared slot cache validate the physical key in the stored slot. No slot moves, and a successful positive-key probe can now fill those hints normally. A store of an already-keyed descriptor into another map copies its record. Cloned dictionaries also have separate descriptor records and separate interner arrays. Promotion replaces one immutable interner row in the owning array, preserving its string, hash and position. A computed read already in progress can still resolve the same spelling through that interner. Deletion removes the row, updates the moved row’s bucket and repairs the text index probe chain. Sparse indexes can be dropped and rebuilt on demand. A descriptor getter can link another unit during `Object.defineProperties`. For a snapshotted local key the staging pass rechecks the original spelling after each such callback.
6. All realms draw on one Store admission budget. A name outside the budget starts in its map. The new lookup works for both young and old Stores, including dictionaries that outlive the realm that created them. Retirement clears the string-lookup scratch root between turns. Ordinary collection reclaims unreachable maps, their strings and their indexes.

Linking never needs to search for maps, interrogate a probabilistic filter or reject a name due to another map's contents. The original one-pair hint saved the UTF-16 comparison for a single repeating name, but alternating two names overwrote it on every read. A fixed-size per-interner translation cache would retain that failure mode for larger working sets and would still require a second property probe on a hit. Promotion pays the exact lookup once per live property and uses the ordinary positive-key path thereafter.

## Admission and memory bounds at 47918e79

A young Browser Store can receive thousands of records with the same keys before linking a consumer. Admitting their field names once lets the records share compact shapes. The alternative that stopped admission on creating a second realm turned every such record into an independent dictionary. A hot dictionary read can be made cheap, but promotion cannot recover compact storage for all those records. The child-realm measurements below distinguish the two costs.

The Store admits up to 16,384 distinct computed names of 1–64 UTF-16 units and at most 262,144 units in total across all realms. These addresses remain valid until Store destruction. Their text occupies at most 512 KiB. Including the ordered table, hash index and geometric growth, the earlier arena estimate is about 2 MiB, plus up to 983,040 bytes of alignment for lazy-owned text, excluding page and tail effects. A materialized compiler view can also hold copies. Once admission stops, established spellings still share shapes. New computed spellings can require a separate dictionary and string interner for each live record. Eligible schemas also draw on the existing Store shape cache, bounded by 32,768 transitions, 64 keys per shape and 262,144 key/attribute words. Fresh *compiled* names can continue to grow the canonical table independently of computed-key churn.

There is no Store-lifetime name filter, per-realm cache or registry of maps. An Interner counts its live promoted rows in a four-byte field of its existing 48-byte GC struct. The one-pair implementation needed an additional 24-byte array on its first match. Promotion needs no such array. It replaces one 24-byte row, which the collector can release once any clones that shared the old row have also released it. Each live row has a string, one entry-array slot and possibly a text-index bucket. Deleting the corresponding property drops its row. Collecting the dictionary releases its retained capacity. The retired realm itself owns no separate name table.

An empty Browser instance on the measurement host used 21,008 live GC bytes and 720,896 bytes of linear memory on both main and final. Its instance allocation, including the Wasmtime VM context, decreased from 218,988 to 218,972 bytes. There is no per-realm addition. The shared native text section increased from 6,975,488 to 6,979,584 mapped bytes, one 4 KiB page per loaded runtime image. Excluding trailing page padding, code grew by 2,396 bytes. This fixed code cost is shared across Stores using the same native module.

Reclaiming admitted addresses would require tracking references from linear-memory name tables, live shapes and dictionaries, linked machine code, suspended/eval units and compiler snapshots. Escaped objects can cross realm boundaries. A full guest GC alone cannot trace the integer immediates in compiled code or snapshots held by the host. Reusing an offset while any such reference survives could make an old field read a distinct new property. A reclaiming policy would need a traceable indirection or coordinated liveness accounting, index maintenance and synchronization with snapshot linking. That is a change to the runtime and compiler representation beyond dictionary promotion. See [realm and unit retirement](realm-retention.md).

## Child Browser workloads at 47918e79

Each case starts a Browser Store, creates and enters a child realm through the embedding fixture, installs the page builtins, and links and executes each source part as a script unit in document order. The Zoo inputs use the repository's Octane adapter. The application cases include all 14 `app-*` manifests, the cost study's Acorn parse of jQuery, and the shared Handlebars fixture. The harness executes one real setup/run/check iteration or, for Handlebars, the original three render sweeps. The async driver drains the guest jobs. All page result digests matched main, including Handlebars' 7,564,000 checksum and Acorn's 32,677-node AST.

The two variants publish the real workload result in a record with two computed field names. The same literal-name checker links before that record exists (early) or after its producing unit has run (late). For most workloads this varies the consumer at the page boundary. Their internal kernels are the original source. Handlebars additionally creates its 300 input rows, with computed `id`, `title` and `completed` fields, in a separate data unit before linking the library or template fixture. The additional app-json-fetched case stages the exact UTF-8 response produced by the cost study's generator under Node 24.16.0. One unit parses the 950 records. The original app-json kernel links before or after that parse, and produces the same digest as the original benchmark. The synthetic cases below exercise the late names on every iteration of a hot loop.

Each cell gives **millions of retired user instructions / wall milliseconds**, medians of five fresh processes per variant on CPU 12 of a Ryzen 9 7950X. The main, pair and final binaries rotate in launch order. Full measures the final binary in a child created after 32 retired documents filled its table. A thread-local hardware counter and monotonic clock surround guest entry calls. The sums include setup, guest initialization, data creation, execution and validation, including reentrant compilation performed by that thread. They exclude fixture creation, host compilation/linking between entries and work on other threads. Timings use the ordinary runtime with counters compiled out. The wall times varied on the shared host. The instruction counts decouple the policy effect from scheduling. Main is `0c8afd0f`. Pair is the earlier implementation that disabled admission on creating a child. Final admits names in all realms and promotes local entries on demand.

| Child workload | Main, early | Pair, early | Final, early | Full, early | Main, late | Pair, late | Final, late | Full, late |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| zoo-crypto | 946.7 / 45.49 | 946.7 / 84.23 | 946.7 / 88.81 | 944.2 / 88.80 | 946.7 / 85.72 | 946.7 / 88.71 | 946.7 / 49.50 | 944.2 / 87.81 |
| zoo-deltablue | 65.4 / 6.39 | 65.4 / 4.85 | 65.4 / 4.50 | 65.4 / 5.63 | 65.4 / 3.93 | 65.4 / 4.32 | 65.4 / 6.49 | 65.4 / 3.99 |
| zoo-navier-stokes | 704.3 / 33.86 | 704.3 / 61.69 | 704.3 / 36.46 | 701.1 / 33.15 | 704.3 / 33.38 | 704.3 / 52.32 | 704.3 / 37.62 | 701.0 / 58.38 |
| zoo-raytrace | 358.7 / 24.57 | 358.8 / 23.97 | 358.8 / 27.68 | 356.3 / 41.51 | 357.8 / 42.22 | 357.8 / 24.95 | 357.8 / 43.19 | 355.3 / 41.49 |
| zoo-richards | 34.4 / 1.94 | 34.4 / 3.37 | 34.5 / 2.02 | 34.4 / 2.99 | 34.4 / 1.87 | 34.4 / 3.50 | 34.4 / 1.93 | 34.4 / 2.94 |
| zoo-splay | 3,100.5 / 292.69 | 3,100.6 / 322.59 | 3,100.5 / 352.54 | 3,106.2 / 254.69 | 3,100.4 / 268.21 | 3,100.5 / 330.10 | 3,100.5 / 347.34 | 3,106.2 / 334.35 |
| app-async | 191.5 / 18.43 | 191.5 / 23.35 | 191.6 / 26.17 | 178.8 / 13.33 | 191.3 / 20.83 | 191.3 / 15.28 | 191.3 / 22.94 | 178.9 / 13.88 |
| app-classes | 317.9 / 36.23 | 318.1 / 28.35 | 317.9 / 34.55 | 316.2 / 35.91 | 317.7 / 23.19 | 317.9 / 21.12 | 317.7 / 27.76 | 316.4 / 20.61 |
| app-eventloop | 386.1 / 26.86 | 386.7 / 45.82 | 386.9 / 47.96 | 385.2 / 29.58 | 388.3 / 44.56 | 388.9 / 26.90 | 389.0 / 45.38 | 385.1 / 46.65 |
| app-functional | 478.1 / 46.94 | 579.9 / 52.51 | 523.6 / 277.04 | 590.5 / 38.69 | 478.0 / 52.49 | 579.7 / 38.96 | 478.1 / 54.16 | 590.1 / 63.02 |
| app-generators | 1,445.8 / 142.43 | 1,445.2 / 147.14 | 1,445.8 / 156.08 | 1,445.8 / 98.39 | 1,445.7 / 112.68 | 1,445.1 / 114.60 | 1,445.7 / 101.08 | 1,445.4 / 162.00 |
| app-json | 1,171.2 / 96.34 | 1,171.3 / 134.85 | 1,171.3 / 139.38 | 1,324.5 / 128.15 | 1,171.7 / 80.21 | 1,171.7 / 114.09 | 1,171.7 / 87.25 | 1,323.7 / 119.96 |
| app-json-fetched | 1,219.7 / 138.69 | 1,219.8 / 85.21 | 1,219.7 / 132.67 | 1,218.3 / 97.35 | 1,220.5 / 134.37 | 1,551.4 / 100.40 | 1,220.5 / 132.21 | 1,541.1 / 167.67 |
| app-mapset | 684.1 / 63.08 | 784.2 / 77.75 | 684.5 / 71.86 | 784.5 / 49.51 | 684.4 / 41.15 | 784.0 / 84.08 | 684.7 / 68.30 | 784.4 / 47.97 |
| app-number | 781.0 / 48.07 | 781.0 / 50.91 | 781.0 / 79.67 | 778.3 / 47.22 | 781.0 / 63.25 | 781.0 / 70.91 | 781.0 / 74.76 | 778.3 / 52.27 |
| app-objects | 415.0 / 43.50 | 766.2 / 75.82 | 416.5 / 31.47 | 765.3 / 77.04 | 415.2 / 41.99 | 765.2 / 49.56 | 416.7 / 27.43 | 765.1 / 78.57 |
| app-proxy | 716.5 / 63.34 | 714.0 / 50.09 | 717.1 / 51.26 | 712.2 / 74.96 | 726.4 / 48.31 | 713.8 / 55.83 | 727.0 / 51.93 | 712.0 / 48.68 |
| app-templating | 1,192.6 / 86.95 | 1,192.7 / 113.46 | 1,192.7 / 118.32 | 1,189.7 / 86.70 | 1,192.6 / 70.14 | 1,192.6 / 71.45 | 1,192.6 / 117.78 | 1,189.7 / 69.66 |
| app-text | 910.3 / 71.44 | 944.0 / 96.48 | 910.6 / 76.55 | 955.5 / 60.56 | 908.4 / 56.61 | 943.9 / 98.41 | 908.7 / 58.59 | 955.6 / 65.32 |
| app-typedarray | 1,904.0 / 121.30 | 1,904.0 / 96.17 | 1,904.0 / 149.16 | 1,901.3 / 172.52 | 1,903.9 / 102.33 | 1,903.9 / 102.76 | 1,903.9 / 155.48 | 1,901.3 / 140.56 |
| app-vdom | 720.2 / 45.38 | 720.4 / 68.26 | 720.3 / 55.27 | 719.2 / 81.05 | 720.3 / 64.45 | 720.5 / 54.70 | 720.4 / 77.09 | 717.4 / 52.92 |
| alt16 | 1,195.2 / 55.05 | 1,194.9 / 82.53 | 1,195.2 / 49.64 | 1,194.9 / 49.21 | 1,195.3 / 54.17 | 9,418.5 / 531.13 | 1,195.3 / 50.13 | 1,194.9 / 49.37 |
| alt2 | 316.0 / 20.52 | 315.6 / 18.30 | 316.0 / 13.30 | 315.6 / 24.42 | 316.0 / 13.44 | 1,224.0 / 89.13 | 316.0 / 13.12 | 315.6 / 14.68 |
| handlebars | 4,999.5 / 517.67 | 5,002.7 / 537.47 | 5,003.5 / 649.13 | 4,993.0 / 573.42 | 4,998.7 / 443.88 | 5,208.4 / 592.34 | 5,002.7 / 592.90 | 4,998.9 / 657.58 |
| records | 8,044.7 / 418.27 | 8,044.8 / 613.79 | 8,044.7 / 466.60 | 7,120.5 / 477.14 | 8,397.5 / 564.95 | 22,020.6 / 2,115.92 | 8,397.5 / 584.77 | 21,081.7 / 2,284.54 |
| tooling-acorn | 5,308.1 / 444.75 | 5,300.5 / 455.75 | 5,308.6 / 451.47 | 5,312.6 / 566.87 | 5,309.9 / 466.15 | 5,310.0 / 511.66 | 5,310.4 / 535.22 | 5,317.0 / 640.97 |

The ordinary Zoo loops had nearly identical retired instructions under all three young policies. In the data-first run disabling admission raised app-objects from 415.2 to 765.2 million instructions (+84%), app-functional from 478.0 to 579.7 million (+21%) and app-mapset from 684.4 to 784.0 million (+15%). Admitting computed names in child realms brought those three within 0.4% of main. Parsing the API response before linking app-json produced 13,333 local-key dictionary conversions with admission disabled and zero in a young final Store. It cost 1.551 billion instructions with admission disabled and 1.221 billion with admission. Handlebars with early input rows retired 5.208 billion instructions with the one-pair hint, 5.003 billion with admission and promotion, and 4.999 billion on main.


### Paired main and branch timings

A repeat on CPU 3 warmed a separate native cache for each executable and alternated their order across five measured processes per version. For every case, in both link orders, the workload digest matched the original. Each cell gives **billions of retired instructions / active guest-thread ms / elapsed ms**. The thread CPU clock excludes descheduling. Other threads, including parallel compiler work, are outside that clock. Group totals are sums of per-workload medians.

| Child workloads | Main, early | Final, early | Main, data first | Final, data first |
| --- | ---: | ---: | ---: | ---: |
| Zoo (6) | 5.210 / 351.4 / 356.8 | 5.210 / 349.4 / 354.7 | 5.209 / 399.7 / 407.1 | 5.209 / 353.2 / 359.3 |
| Applications incl. Acorn (15) | 16.623 / 1127.8 / 1165.0 | 16.627 / 1138.5 / 1182.0 | 16.635 / 1071.6 / 1087.5 | 16.639 / 1118.2 / 1137.7 |
| Handlebars | 5.000 / 393.3 / 434.1 | 5.003 / 378.9 / 419.9 | 4.999 / 352.0 / 383.3 | 5.003 / 394.2 / 424.2 |
| Fetched JSON | 1.220 / 81.5 / 82.8 | 1.220 / 85.5 / 86.9 | 1.220 / 80.7 / 82.1 | 1.221 / 83.3 / 84.7 |

The fifteen applications together used 0.02% more instructions in the data-first variant on the final engine. Their active time increased 4.3%. Handlebars used 0.08% more instructions and 12.0% more active time in that order. Both workloads had zero diagnostic translations in the young Store. For the six Zoo cases the aggregate data-first active time decreased 11.6%. The elapsed times on CPU 12 are reported above to show how much the host affects this comparison.

A focused repeat alternated twelve pairs on the same core for the larger time differences. The data-first Handlebars median was 339.0 → 340.7 ms of active CPU and 365.7 → 366.2 ms elapsed. Data-first Acorn was 348.9 → 350.5 ms active, and the original app-json was 78.2 → 78.0 ms active. Their instruction counts reproduced. The larger time differences in the five-process suite did not reproduce at that magnitude in the focused runs.

<details>
<summary>Paired instructions and timing for each child workload</summary>

| Child workloads | Main, early | Final, early | Main, data first | Final, data first |
| --- | ---: | ---: | ---: | ---: |
| zoo-crypto | 0.947 / 47.3 / 47.8 | 0.947 / 47.3 / 48.1 | 0.947 / 51.4 / 52.3 | 0.947 / 48.1 / 48.7 |
| zoo-deltablue | 0.065 / 4.4 / 4.4 | 0.065 / 3.8 / 3.8 | 0.065 / 5.2 / 5.3 | 0.065 / 3.9 / 3.9 |
| zoo-navier-stokes | 0.704 / 35.3 / 35.9 | 0.704 / 34.4 / 34.6 | 0.704 / 31.8 / 32.2 | 0.704 / 34.6 / 35.4 |
| zoo-raytrace | 0.359 / 24.9 / 25.3 | 0.359 / 23.3 / 23.8 | 0.358 / 31.4 / 32.5 | 0.358 / 23.9 / 24.3 |
| zoo-richards | 0.034 / 2.0 / 2.0 | 0.034 / 2.4 / 2.4 | 0.034 / 2.0 / 2.0 | 0.034 / 1.9 / 1.9 |
| zoo-splay | 3.100 / 237.5 / 241.4 | 3.101 / 238.2 / 242.0 | 3.100 / 278.0 / 282.8 | 3.100 / 240.9 / 245.0 |
| alt16 | 1.195 / 48.5 / 49.1 | 1.195 / 46.8 / 47.3 | 1.195 / 46.8 / 47.4 | 1.195 / 47.6 / 48.2 |
| alt2 | 0.316 / 12.7 / 12.9 | 0.316 / 12.9 / 13.1 | 0.316 / 12.9 / 13.1 | 0.316 / 12.8 / 12.9 |
| app-async | 0.192 / 13.9 / 19.8 | 0.192 / 18.0 / 22.2 | 0.191 / 16.1 / 16.4 | 0.191 / 13.9 / 14.1 |
| app-classes | 0.318 / 21.2 / 22.1 | 0.318 / 21.8 / 29.0 | 0.318 / 20.9 / 21.2 | 0.318 / 27.8 / 28.5 |
| app-eventloop | 0.386 / 27.6 / 28.0 | 0.387 / 33.8 / 34.4 | 0.388 / 28.2 / 28.6 | 0.389 / 30.7 / 31.3 |
| app-functional | 0.478 / 32.6 / 33.2 | 0.478 / 31.8 / 36.8 | 0.478 / 33.6 / 34.2 | 0.478 / 31.6 / 32.1 |
| app-generators | 1.446 / 100.7 / 105.9 | 1.446 / 99.5 / 101.2 | 1.446 / 98.3 / 99.8 | 1.446 / 99.6 / 101.5 |
| app-json | 1.171 / 81.8 / 83.0 | 1.171 / 87.9 / 89.6 | 1.172 / 82.5 / 83.9 | 1.172 / 89.4 / 90.9 |
| app-json-fetched | 1.220 / 81.5 / 82.8 | 1.220 / 85.5 / 86.9 | 1.220 / 80.7 / 82.1 | 1.221 / 83.3 / 84.7 |
| app-mapset | 0.684 / 43.6 / 44.3 | 0.685 / 41.8 / 42.4 | 0.684 / 41.1 / 41.5 | 0.685 / 41.5 / 42.2 |
| app-number | 0.781 / 47.2 / 54.0 | 0.781 / 48.6 / 56.2 | 0.781 / 45.5 / 46.2 | 0.781 / 44.9 / 45.5 |
| app-objects | 0.415 / 25.1 / 25.4 | 0.416 / 25.6 / 26.0 | 0.415 / 25.7 / 26.1 | 0.417 / 24.7 / 25.0 |
| app-proxy | 0.717 / 45.9 / 46.5 | 0.717 / 47.0 / 47.6 | 0.726 / 47.1 / 47.8 | 0.727 / 47.0 / 47.7 |
| app-templating | 1.193 / 69.5 / 70.5 | 1.193 / 69.2 / 70.3 | 1.193 / 67.9 / 68.9 | 1.193 / 69.6 / 70.8 |
| app-text | 0.910 / 54.4 / 55.3 | 0.911 / 54.7 / 55.5 | 0.908 / 54.6 / 55.3 | 0.909 / 57.5 / 58.6 |
| app-typedarray | 1.904 / 119.9 / 125.5 | 1.904 / 94.3 / 99.0 | 1.904 / 96.1 / 97.6 | 1.904 / 95.6 / 97.2 |
| app-vdom | 0.720 / 45.1 / 45.9 | 0.720 / 51.1 / 52.0 | 0.720 / 44.4 / 45.1 | 0.720 / 46.6 / 47.6 |
| handlebars | 5.000 / 393.3 / 434.1 | 5.003 / 378.9 / 419.9 | 4.999 / 352.0 / 383.3 | 5.003 / 394.2 / 424.2 |
| records | 8.045 / 400.6 / 411.9 | 8.045 / 388.6 / 400.2 | 8.397 / 467.9 / 487.4 | 8.397 / 398.0 / 404.2 |
| tooling-acorn | 5.308 / 399.2 / 405.6 | 5.309 / 413.4 / 419.7 | 5.310 / 369.6 / 374.9 | 5.310 / 397.7 / 404.7 |

</details>

### Alternating names and shared records

The two alternating loops pad one object with 80 unrelated fields so the early reader also accesses a dictionary. One loop reads two fields per pass, the other sixteen. Each runs 200,000 passes, twice. The record workload creates 100,000 objects, each with the same twenty computed field names. It scans all records twice. The entries below give the **second sweep in ns / retired instructions per field read**, including loop control and the checksum. “Full” first executes and retires 32 real documents with 512 unique computed fields each. The measured child therefore inherits the full name table, text hash index and arena addresses. “Early” links the reader before the producer and “late” links it afterwards.

| Fields and layout | Main, early | Main, late | Pair, early | Pair, late | Final young, early | Final young, late | Final full, early | Final full, late |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| alt2 | 28.69 / 394.0 | 16.58 / 394.0 | 23.92 / 394.0 | 92.03 / 1529.5 | 16.19 / 394.0 | 16.21 / 394.0 | 29.95 / 394.0 | 17.43 / 394.0 |
| alt16 | 8.64 / 186.6 | 8.39 / 186.6 | 10.24 / 186.6 | 76.12 / 1471.6 | 7.71 / 186.6 | 7.85 / 186.6 | 7.66 / 186.6 | 7.74 / 186.6 |
| records | 8.91 / 125.7 | 5.18 / 125.7 | 8.23 / 125.7 | 98.42 / 1309.9 | 5.49 / 125.7 | 10.12 / 125.7 | 5.15 / 125.7 | 37.88 / 172.7 |

The two- and sixteen-field dictionaries execute exactly the same steady-state instructions per read with either link order on the final engine. The previous one-pair hint missed on every alternating read. On the record workload the young Store used 16,996,656 live GC bytes after collection on both main and final. Pair used 333,792,840 bytes. A full final Store with previously unseen fields used 331,393,072 bytes, about 19.5 times the compact layout. It saves one 24-byte hint array on each of the 100,000 records. The existing dictionaries stay dictionaries. Scanning the promoted records costs 172.7 instructions per field against 125.7 for shared compact shapes. On CPU 12 that full-Store scan took 223.63 ns and 1,951 instructions per field on the first sweep, then 37.88 ns and 172.7 instructions per field on the second. Each of the two million first touches rekeys a separate entry. The one-pair policy took 131.44 ns / 1,312 instructions and then 98.42 ns / 1,310 instructions. A single read per field can favor leaving its entry alone. Repeated reads recover the promotion cost. In a young Store, keeping the compact records avoids this tradeoff.

### Diagnostic counters

A separate instrumented run counts successful translations (including old hint hits), hits on the old one-pair hint, exact UTF-16 comparisons and compact maps materialized on a local insertion, in that order. A 0 denotes four zero counts. Each cell gives early / late. Comparisons count candidate strings examined on a miss, including unequal strings. The map counter excludes maps already in dictionary form and conversions that could hit the width, descriptor or shape-table limits. The ordinary dictionary site-hint path is shared with all canonical reads and has no additional counter. Measurement globals exist only in instrumented library test runtimes. The diagnostic shape-conversion probe holds at most one candidate receiver until dictionary insertion. This distinguishes losing a compact map from adding another local name to an existing dictionary.

| Child workload | Main early / late | Pair early / late | Final early / late | Full early / late |
| --- | ---: | ---: | ---: | ---: |
| zoo-crypto | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| zoo-deltablue | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| zoo-navier-stokes | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| zoo-raytrace | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| zoo-richards | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| zoo-splay | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| app-async | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| app-classes | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| app-eventloop | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| app-functional | 0 / 0 | 0,0,0,802 / 2,0,3,803 | 0 / 0 | 0,0,0,802 / 2,0,3,803 |
| app-generators | 0 / 0 | 0,0,0,1 / 2,0,3,2 | 0 / 0 | 0,0,0,1 / 2,0,3,2 |
| app-json | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| app-json-fetched | 0 / 0 | 1,0,1,4 / 3,0,4,13333 | 0 / 0 | 1,0,1,4 / 3,0,4,13333 |
| app-mapset | 0 / 0 | 0,0,0,1 / 2,0,3,2 | 0 / 0 | 0,0,0,1 / 2,0,3,2 |
| app-number | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| app-objects | 0 / 0 | 0,0,4716,4015 / 2,0,4719,4016 | 0 / 0 | 0,0,4716,4015 / 2,0,4719,4016 |
| app-proxy | 0 / 0 | 0,0,20,4 / 2,0,23,5 | 0 / 0 | 0,0,20,4 / 2,0,23,5 |
| app-templating | 0,0,0,1 / 0,0,0,1 | 0,0,0,1 / 2,0,3,2 | 0,0,0,1 / 0,0,0,1 | 0,0,0,1 / 2,0,3,2 |
| app-text | 0 / 0 | 0,0,0,2 / 2,0,3,3 | 0 / 0 | 0,0,0,2 / 2,0,3,3 |
| app-typedarray | 0 / 0 | 0 / 2,0,3,1 | 0 / 0 | 0 / 2,0,3,1 |
| app-vdom | 0 / 0 | 0,0,0,1 / 2,0,3,2 | 0 / 0 | 0,0,0,1 / 2,0,3,2 |
| alt16 | 0 / 0 | 0,0,0,1 / 6400000,0,6400000,1 | 0 / 0 | 0,0,0,1 / 16,0,16,1 |
| alt2 | 0 / 0 | 0,0,0,1 / 800000,0,800000,1 | 0 / 0 | 0,0,0,1 / 2,0,2,1 |
| handlebars | 0 / 0 | 0,0,0,4 / 240602,120600,120003,305 | 0 / 0 | 0,0,0,4 / 602,0,603,305 |
| records | 0 / 0 | 0 / 4000000,0,4000000,100000 | 0 / 0 | 0 / 2000000,0,2000000,100000 |
| tooling-acorn | 0,0,0,1 / 0,0,0,1 | 0,0,0,176 / 2,0,3,177 | 0,0,0,1 / 0,0,0,1 | 0,0,0,176 / 2,0,3,177 |

### Reproduction

Run the ignored Linux library test `child_name_workloads --ignored --nocapture --test-threads=1` through `scripts/agent-cargo.sh test --lib --`. It needs user-mode perf instruction counting. Use `FS_NAME_COUNTERS=1` for the diagnostic pass, `FS_OLD_STORE=1` for a full admission budget, and `FS_NAME_CASE` for a comma-separated subset. The fetched-JSON variant uses the specified Node 24.16.0 executable to generate the wire bytes outside the measured Store. The shared inputs are `/data/ferro-agents/shared-bench/handlebars/all.js` and `/data/ferro-agents/shared-bench/wl/tooling-acorn-i1.n.js`. The harness reads them in place. To instrument main, apply the benchmark-only commits `5cf408df`, `d8e9b504`, `99968645`, `3e104414` and `f2ee4278`, then the materialization counter changes `50297e9b`, `d942a54a`, `510616d4` and `c68bddf5`. Include `67045460` and `a5014fdb` for the fetched input and first-sweep timing, and `08a632069` for the thread clock. For the old policy use `f2ee4278` with those materialization counter changes. Give diagnostic runs on those older builds a separate absolute `FERROSCRIPT_CACHE_DIR`.

## Retirement and linking at 47918e79

In 1,000 retired Browser documents, each inserting 512 fresh widget fields, the GC heap remained at **378,576 live bytes**. The Store held 513 admitted names and 516 total linked names after one frame, and 5,121 / 5,124 after ten. At every retirement from frame 32 through frame 1,000 it held 16,384 / 16,387. This bounded retained table is the cost of preserving the young Store's shape sharing. A dropped document releases its local maps and strings through ordinary GC. An escaped map retains its own live rows. The filter consumes zero bytes, makes zero writes and has no false positives. A separate module-link run on the fixed engine imported all 700 samples that previously began failing at frame 33.

The embedding regressions exercise classic and module linking, eval, Function, global and lexical bindings, class names, accessors, inherited receiver behavior, deletion, reinsertion and enumeration order. A getter links code during descriptor staging. A separate test promotes sixteen fields of a foreign global before restoring its saved global index. Another embeds 128 local keys, deletes a quarter of them before linking, then promotes and rereads every survivor in a permutation of insertion order.

The independent-link probe measures 101 fresh Browser Stores per process with a precompiled native script containing 100 new names. Median of three process medians on CPU 12 was 103.82 µs on main, 60.57 µs with the pair implementation and 64.38 µs on final. An equal-sized dictionary control uses the same native named-read loop on an 84-code-unit key, which always exceeds admission. Eleven batches of 100,000 reads per arm gave 7.02 ns/read canonical and **7.10 ns/read after promotion**. The pair implementation measured 7.01 and 53.80 ns/read in the same comparison. The earlier, separate host run reported 13.15 and 91.08 ns/read with the pair hint.

## Landing checks for 47918e79

The whole-program gate used the rebuilt CLI and the supplied `target/main-0c8afd0f-ferroscript` reference with five score runs, three compiles and the 5% score, 15% compile and 2% output budgets. All 54 metrics passed. Zoo scores ranged from −2.1% to +3.3%, with Splay at −0.4%. The largest instruction increase was Raytrace at 0.16%. Each of the seven Wasm outputs grew by 194 bytes. The largest elapsed compile increase was 0.7%.

The warm empty-script CLI test alternated 31 measured runs per version on one CPU. Median startup wall time was 5.814 ms on main and 5.820 ms on the branch. The interquartile ranges were 5.718–5.986 ms and 5.695–5.910 ms. Median CPU time was 5.665 and 5.622 ms.

The Rust library passed 696 active tests, the JavaScript suite passed 904 regressions and the CLI suite passed 29 tests. Both interpreter corpus runs passed all 1,808 cases with encoding checks enabled. Threshold 2 recorded 132,338 interpreter entries and 9,646 compilations. Threshold infinity recorded 26,807,511 entries and zero compilations.

A second empty-script series on CPU 3 recorded per-process peak RSS and faults using `wait4` across 31 measured runs per version. Main and final had median peak RSS of 25,884 and 35,456 KiB, 1,595 and 1,546 minor faults, and zero major faults. Wall medians were 8.50 and 8.21 ms. To locate the RSS difference, a sampling run read only its own child's `smaps` during startup. At the highest sampled RSS, resident cache-file pages on the original paths accounted for 4,504 and 11,268 KiB, executable-file pages for 15,700 and 17,044 KiB, and total anonymous memory for 4,518 and 4,452 KiB. A control copied both executables to the same directory and warmed their resulting cache entries. Their median peak RSS was then 35,642 and 34,700 KiB, with 4,456 and 4,408 KiB anonymous at the highest sample. These process peaks include file residency. The prepared Browser heap, linear memory and per-instance allocation measurements above isolate what an embedder retains per instance.

## Spending the admission budget

At `47918e79`, the fourteen data-first application workloads admitted 3,407 names across fourteen fresh Browser Stores. Only 58 names appeared in a layout used by two distinct objects. Of the 3,349 names that never bought sharing (98.3%), many were keys of a counting dictionary. App-mapset alone admitted 1,450 names. Conversely, all twenty fields of the 100,000-record data set bought sharing, as did all 29 names first admitted by the fetched-JSON parser.

The opt-in library-test instrumentation captures the guest call stack at successful registration. Both probes count live own string and symbol properties. Deleted dictionary entries contribute zero. On main the JSON scanner registered a member before its object existed, so the observation records the pending member's zero-based ordinal. For sharing, the instrumented runtime records a numeric owner identity when it installs a shape. A second distinct owner of the same shape credits every admitted field in its key prefix once. Repeated writes on the same object earn no credit. The probe observes object and map allocation with an existing shape, subsequent shape writes, and class constructors that install a cached field layout inside a later script unit. A control created the same class once and twice. Only the two-instance case received sharing credit. The instrumentation holds at most one integer per possible shape ID. The host keeps only admitted offsets, copied text and diagnostic metadata until the case ends. Timing runs use the ordinary runtime.

Each row below is one data-first run, except for the last two fixtures, which cover two retired frames. Receiver counts are compact / dictionary / pending JSON. Width counts are 0 / 1–7 / 8–19 / 20–63 / 64 or more. The text categories are disjoint. Index is an exact decimal array index through 4294967294. Other all-digit strings form their own category. The diagnostic calls a spelling longer than 32 units long, and uses three trailing digits or a hex-heavy hyphenated spelling as a generated-name proxy. Short identifiers include ordinary alphabetic words used as dictionary keys. No operation or text category omitted from a row contributed an admission.

| Data-first workload | Admitted | Shared | Never shared | By operation | Text | Receiver | Own properties at admission |
| --- | ---: | ---: | ---: | --- | --- | --- | --- |
| alt16 | 95 | 0 | 100.0% | store 95 | identifier 95 | 0/95/0 | 1/6/12/44/32 |
| alt2 | 81 | 0 | 100.0% | store 81 | identifier 81 | 0/81/0 | 1/6/12/44/18 |
| app-async | 2 | 0 | 100.0% | store 2 | identifier 2 | 0/2/0 | 1/1/0/0/0 |
| app-classes | 2 | 0 | 100.0% | store 2 | identifier 2 | 0/2/0 | 1/1/0/0/0 |
| app-eventloop | 2 | 0 | 100.0% | store 2 | identifier 2 | 0/2/0 | 1/1/0/0/0 |
| app-functional | 418 | 48 | 88.5% | store 370, class/literal 48 | index 368, identifier 50 | 48/370/0 | 3/18/25/61/311 |
| app-generators | 52 | 0 | 100.0% | fromEntries 50, store 2 | identifier 52 | 50/2/0 | 2/8/12/30/0 |
| app-json | 2 | 0 | 100.0% | store 2 | identifier 2 | 0/2/0 | 1/1/0/0/0 |
| app-json-fetched | 32 | 29 | 9.4% | JSON 29, store 3 | identifier 32 | 0/3/29 | 6/18/7/0/1 |
| app-mapset | 1450 | 0 | 100.0% | store 1450 | identifier 1450 | 0/1450/0 | 2/8/12/44/1384 |
| app-number | 2 | 0 | 100.0% | store 2 | identifier 2 | 0/2/0 | 1/1/0/0/0 |
| app-objects | 1248 | 10 | 99.2% | store 1248 | generated 897, index 239, identifier 112 | 0/1248/0 | 8/12/12/44/1172 |
| app-proxy | 148 | 0 | 100.0% | defineProperty 118, store 30 | index 108, identifier 40 | 43/105/0 | 5/19/13/35/76 |
| app-templating | 2 | 0 | 100.0% | store 2 | identifier 2 | 0/2/0 | 1/1/0/0/0 |
| app-text | 63 | 0 | 100.0% | store 63 | identifier 48, index 15 | 0/63/0 | 2/11/17/24/9 |
| app-typedarray | 2 | 0 | 100.0% | store 2 | identifier 2 | 0/2/0 | 1/1/0/0/0 |
| app-vdom | 14 | 0 | 100.0% | store 14 | other 12, identifier 2 | 0/14/0 | 2/8/4/0/0 |
| handlebars | 44 | 3 | 93.2% | store 44 | identifier 43, other 1 | 0/44/0 | 3/7/3/31/0 |
| records | 20 | 20 | 0.0% | store 20 | identifier 20 | 0/20/0 | 1/7/12/0/0 |
| tooling-acorn | 130 | 15 | 88.5% | store 130 | identifier 130 | 0/130/0 | 49/81/0/0/0 |
| Each of six Zoo cases | 2 | 0 | 100.0% | store 2 | identifier 2 | 0/2/0 | 1/1/0/0/0 |
| Widget churn | 1025 | 0 | 100.0% | store 1025 | generated 924, identifier 101 | 0/1025/0 | 2/14/24/88/897 |
| Record-heavy churn | 257 | 256 | 0.4% | store 257 | generated 156, identifier 101 | 0/257/0 | 32/224/0/0/1 |

Across these fourteen applications the operations at admission were 3,191 computed stores, 118 descriptor definitions (including Proxy `[[DefineOwnProperty]]` from `Reflect.set`), 50 to `fromEntries`, and 48 computed keys in class or literal evaluation. Assign, spread and other operations admitted zero new spellings. Of the 3,407 names, 3,266 arrived in a dictionary. The other 141 arrived on a compact object, including one already 64 keys wide. There were 1,768 short identifiers, 897 generated names, 730 array indices and twelve other strings. A later record can reuse a spelling first seen in a dictionary. App-objects did that with ten names. In contrast, the numbered-field record fixture shared 256 names in two frames, including 156 with a three-digit suffix.

The inert classic-page inputs also ran in a child Browser realm, with one native script unit per script in page order. These are network-library and player startup runs. All three produced the same capability digest on both engines. On the starting engine the network page admitted only the two result fields. The 2.6 MB player admitted 106 names and the full watch page 114. No admitted name in any of those runs appeared in a shared layout.

| Starting engine, data first | By operation | Text | Compact / dictionary / explicit publication | Receiver width 0–7 / 8–19 / 20–63 / 64+ |
| --- | --- | --- | ---: | ---: |
| Network | store 2 | identifier 2 | 0 / 2 / 0 | 2 / 0 / 0 / 0 |
| Player | store 101, class/literal 2, JSPI 3 | index 67, identifier 33, long 3, generated 2, other 1 | 2 / 101 / 3 | 39 / 7 / 23 / 34 |
| Full watch page | store 109, class/literal 2, JSPI 3 | index 67, identifier 41, long 3, generated 2, other 1 | 2 / 109 / 3 | 45 / 9 / 23 / 34 |

| Current engine, data first | Admitted / shared | By operation | Text | Compact / sampled dictionary / explicit publication | Receiver width 0–7 / 8–19 / 20–63 / 64+ |
| --- | ---: | --- | --- | ---: | ---: |
| Network | 2 / 0 | store 2 | identifier 2 | 1 / 1 / 0 | 2 / 0 / 0 / 0 |
| Player | 29 / 0 | store 26, JSPI 3 | identifier 25, long 3, other 1 | 17 / 9 / 3 | 26 / 0 / 0 / 0 |
| Full watch page | 37 / 0 | store 34, JSPI 3 | identifier 33, long 3, other 1 | 19 / 15 / 3 | 32 / 2 / 0 / 0 |

The three JSPI names in the player and watch pages are a separate operation. Lazy installation explicitly publishes the fixed WebAssembly namespace spellings before constructing its properties. They spend the quota, have no receiving object at publication, and are excluded from receiver widths. Compiling code that contains these spellings can also publish them independently.

### Receiver-aware admission

An existing canonical address always wins. New fields need available name and text quota, an enabled compact-layout implementation, fewer than 64 occupied descriptor positions and remaining transition and word budgets. An ordinary computed assignment that introduces a record field starts on a compact receiver. The first such object takes the same canonical-key dictionary representation as on the starting engine. Subsequent objects know the field offset from their first store and can share its layout. This avoids creating permanent shapes for one-off records. Building shapes immediately on the first object retained an extra 37,256 GC bytes in Handlebars, 15,088 in app-mapset and 10,224 in Acorn. Deferring that first layout removed those increases while preserving the 20 shared fields of the 100,000 records.

One private 64-bit Store token lets that first object finish publishing its small schema after materialization. It packs its existing object identity and the admission count at which its remaining record width is spent. Another qualifying receiver replaces it. The token holds no object reference. A dictionary qualifies only when its identity matches, its cold state is empty, the identity space is still unique, and both its physical width and its token allowance have room. A local key, symbol storage or weak-table attachment ends its eligibility. Deleting entries cannot replenish the allowance. At identity exhaustion the ordinary local path works. The token occupies one VM global until Store destruction. A retired receiver costs no retained GC bytes through this token.

JSON takes the dictionary builder immediately for wide objects. Narrow objects decide at member insertion once nested parsing has produced the actual receiver. The short-key cache picks one of 128 buckets from the first, middle and last UTF-16 units and the length. These four inputs are available after validating the member. It keeps a permanent offset and an immediate length after publication. A subsequent hit compares the source directly with the canonical UTF-16 spelling. Only unresolved buckets retain strings, at most 128 per Store, each at most 32 units long. The next spelling in a bucket displaces its previous occupant. Materialization rechecks an unresolved entry, so the parser no longer needs a registration epoch array. A standalone whole-program module continues to use its ordinary map-local path.

All-ASCII-digit names stay local, including decimal indices and noncanonical forms such as `"01"`. For a name ending in at least three ASCII digits, a small receiver records a 32-bit text hash in one of 256 slots. A repeated hash can admit the spelling on an eligible receiver. A small dictionary can supply the first observation, so subsequent records with the same numbered field can share. A map already 64 slots wide cannot supply evidence. This admits repeated record fields while dropping most one-off IDs in the frame workload. The fixed slots are a heuristic for how to spend the budget. An eviction can defer a useful admission and a collision can admit an unhelpful spelling. String equality, property identity and linking still use exact comparisons. A hash-only rule for every identifier would miss ordinary record fields on the first object. Declining every numbered field would lose the measured sharing in the record-heavy fixture.

A denied spelling is interned by its owning dictionary. A later script can publish the spelling and promote the descriptor in place on first matching lookup. A plain computed access to a live local row first validates its candidate descriptor slot and uses the integer index if it moved. Deletion moves the last interner row into the vacated row and repairs both hash buckets. Enumeration follows the original descriptor order. Large local dictionaries resolve the local names in one pass, reusing the requested output array when all own slots qualify. Otherwise the temporary reference array has at most one slot per descriptor position and dies at the end of enumeration. Escaped maps still own their live local rows. Neither realm retirement nor GC reclaims a published address.

### What admission now buys

The fourteen applications admitted **281 names**, 91.8% fewer than their starting 3,407. A second object used a resulting layout for 58 admissions on both engines. Unshared admissions fell from 3,349 to 223 (79.4% of the smaller set). Of the 281 admissions, 173 came from computed stores, ten from property definitions, 50 from `fromEntries` and 48 from computed literal fields. The remaining 223 unshared names include a single 50-key `fromEntries` result and the first 64 fields of a counting dictionary. Their first few insertions look like a record at the time of the write. The 100,000-record control retained all 20 shared spellings, and the fetched JSON retained all 29. Acorn retained its 15 shared admissions.

The data-first page driver itself writes two computed fields, `pageValue` and `pageCount`, into one result record. They account for the two unshared admissions common to many rows. Compiled literal keys registered when linking a unit are outside the run-time budget. This also explains the separately assembled classic-script control. Concatenating each application's script sources produced the same operation, text, receiver-width and sharing counts as separate links, except for fetched JSON. When its entire consumer was already linked at parse time, the starting engine admitted four names (one shared) and the current engine three (one shared). No default runtime build contains the diagnostics.

<details>
<summary>Current admissions by operation, text, owner and width</summary>

| Current data-first workload | Admitted | Shared | Never shared | By operation | Text | Receiver | Own keys at admission |
| --- | ---: | ---: | ---: | --- | --- | --- | --- |
| alt16 | 63 | 0 | 100.0% | store 63 | identifier 63 | 1/62/0 | 1/6/12/44/0 |
| alt2 | 63 | 0 | 100.0% | store 63 | identifier 63 | 1/62/0 | 1/6/12/44/0 |
| app-async | 2 | 0 | 100.0% | store 2 | identifier 2 | 1/1/0 | 1/1/0/0/0 |
| app-classes | 2 | 0 | 100.0% | store 2 | identifier 2 | 1/1/0 | 1/1/0/0/0 |
| app-eventloop | 2 | 0 | 100.0% | store 2 | identifier 2 | 1/1/0 | 1/1/0/0/0 |
| app-functional | 50 | 48 | 4.0% | class/literal 48, store 2 | identifier 50 | 49/1/0 | 2/12/15/21/0 |
| app-generators | 52 | 0 | 100.0% | fromEntries 50, store 2 | identifier 52 | 51/1/0 | 2/8/12/30/0 |
| app-json | 2 | 0 | 100.0% | store 2 | identifier 2 | 1/1/0 | 1/1/0/0/0 |
| app-json-fetched | 31 | 29 | 6.5% | JSON 29, store 2 | identifier 31 | 30/1/0 | 7/17/7/0/0 |
| app-mapset | 66 | 0 | 100.0% | store 66 | identifier 66 | 2/64/0 | 2/8/12/44/0 |
| app-number | 2 | 0 | 100.0% | store 2 | identifier 2 | 1/1/0 | 1/1/0/0/0 |
| app-objects | 27 | 10 | 63.0% | store 27 | identifier 27 | 11/16/0 | 10/10/7/0/0 |
| app-proxy | 19 | 0 | 100.0% | defineProperty 10, store 9 | identifier 19 | 13/6/0 | 5/13/1/0/0 |
| app-templating | 2 | 0 | 100.0% | store 2 | identifier 2 | 1/1/0 | 1/1/0/0/0 |
| app-text | 39 | 0 | 100.0% | store 39 | identifier 39 | 2/37/0 | 1/4/10/24/0 |
| app-typedarray | 2 | 0 | 100.0% | store 2 | identifier 2 | 1/1/0 | 1/1/0/0/0 |
| app-vdom | 14 | 0 | 100.0% | store 14 | other 12, identifier 2 | 2/12/0 | 2/8/4/0/0 |
| handlebars | 44 | 3 | 93.2% | store 44 | identifier 43, other 1 | 4/40/0 | 3/7/3/31/0 |
| records | 20 | 20 | 0.0% | store 20 | identifier 20 | 1/19/0 | 1/7/12/0/0 |
| tooling-acorn | 130 | 15 | 88.5% | store 130 | identifier 130 | 102/28/0 | 49/81/0/0/0 |
| Each of six Zoo cases | 2 | 0 | 100.0% | store 2 | identifier 2 | 1/1/0 | 1/1/0/0/0 |
| Widget churn | 64 | 0 | 100.0% | store 64 | identifier 64 | 1/63/0 | 1/7/12/44/0 |
| Record-heavy churn | 256 | 256 | 0.0% | store 256 | generated 156, identifier 100 | 33/223/0 | 32/224/0/0/0 |

</details>

### Space paid as names arrive

Admission stops at **32,768 names or 524,288 UTF-16 units**. Both are twice the starting limits. The higher count lets the eight-field records use the remaining shape capacity. A four- or eightfold count increase would buy them no additional layouts. The spelling and table allocations remain incremental. The optional numbered-name history extends a live realm's existing 1,024-entry offset cache by 256 four-byte words, **1,024 additional bytes**. It retains no strings or maps. If this observation is the first lookup to need the ordinary cache, the usual 1,024 string references and offset prefix are allocated then as well. The old array can be collected after growth. Dropping the realm releases the history with its lookup caches.

| Computed-name storage | Current block at the count limit | Cumulative arena allocation, including superseded blocks |
| --- | ---: | ---: |
| UTF-16 text | Up to 1,048,576 B | 1,048,576 B |
| Ordered offset/length table | 33,790 slots, 270,324 B | 540,024 B |
| Open-addressed text index | 131,068 buckets, 1,048,544 B | 2,096,608 B |
| Text alignment, eager / lazy-owned | Up to 2 / 62 B per name | 65,536 / 2,031,616 B |

The cumulative upper bounds are **3,750,744 B eager and 5,716,824 B lazy-owned** (3.58 and 5.45 MiB). Text and padding maxima are summed conservatively. Text is two bytes per UTF-16 unit, rounded to four bytes in the eager arena or a 64-byte allocation quantum in lazy-owned memory. The ordered table uses a four-byte count followed by eight bytes per slot. The hash index uses eight bytes per bucket. The table doubles with headroom and the index rebuilds at four times the triggering entry count. The cumulative columns charge the abandoned arena blocks. These bounds isolate admission starting with empty unit-name metadata. Linked-unit names use the same table and can grow it independently. With interleaved linking the capacities depend on the combined count. Arena page rounding, tail fragmentation and separately materialized compiler snapshots are outside these numbers.

For the same isolated arena, a conservative bound including 64 KiB page rounding and unused tails is 83 pages eager or 113 lazy-owned (5.19 or 7.06 MiB). There are ten table and fifteen index allocations. A growth for any of those allocations, and the final span, each leave less than one page of slack. A growth for a text allocation leaves less than 128 bytes of slack in the previous span. Thus for P allocated pages, P × (65,536 − 128) ≤ allocated bytes above + 26 × 65,535. If a large linked unit has already published L names, even a single run-time registration can trigger a shared-table rebuild proportional to L. There is no unconditional 5.45 MiB bound on the Store's combined linked-and-run-time name metadata.

An empty Browser runtime occupied **20,992 live GC bytes**, down from 21,008. Linear memory remained 720,896 bytes. The Wasmtime per-instance allocation declined from 218,956 to 217,948 bytes. Internal direct-call property and parser helpers require no per-instance function references. Both engines mapped 6,975,488 bytes of shared native runtime text. The two quotas reserve zero storage at startup. The direct-call exclusions are one static slice referenced by the compiler’s module and its portable view. No embedder setting or API change is required.

In the independent 100-name link probe, the starting and current medians were 61.35 and 63.33 µs. The equal-sized dictionary loop took 6.99 and 7.02 ns per canonical read. A previously local name cost 6.98 and 6.82 ns per read following promotion. Each read timing includes the loop. With Wasmtime inlining enabled, both mapped 10,129,408 bytes of native text. The empty heap, linear memory and instance sizes matched their respective non-inlined measurements. The inlined 100-name link took 55.67 and 54.13 µs, the canonical read 5.33 and 5.29 ns, and the promoted read 5.47 and 5.36 ns. These are single-process medians.

### Document lifetime and the layout ceiling

Each frame runs the same independent script in a fresh Browser realm, restores the parent, closes the child rooting scope and retires unused units. The widget script inserts 512 consecutive fresh `widgetFieldN` keys on one object. The record script writes 16 new eight-field schemas per frame, with four distinct objects per schema. Each Store starts with its normal built-in shapes.

| Fixture and Store age | Starting names / UTF-16 units | Current names / UTF-16 units | Starting transitions / key words | Current transitions / key words |
| --- | ---: | ---: | ---: | ---: |
| Widgets, frame 1 | 513 / 7,071 | 64 / 822 | 911 / 17,324 | 911 / 17,324 |
| Widgets, frame 32 | 16,384 / 251,031 | 64 / 822 | 911 / 17,324 | 911 / 17,324 |
| Widgets, frame 1,024 | 16,384 / 251,031 | 64 / 822 | 911 / 17,324 | 911 / 17,324 |
| Records, frame 1 | 129 / 927 | 128 / 914 | 1,039 / 17,756 | 1,039 / 17,756 |
| Records, frame 128 | 16,384 / 152,733 | 16,224 / 151,234 | 17,294 / 63,244 | 17,135 / 62,852 |
| Records, frame 251 | 16,384 / 152,733 | 31,816 / 307,154 | 17,294 / 63,244 | 32,727 / 105,762 |
| Records, frames 252–1,024 | 16,384 / 152,733 | 31,864 / 307,634 | 17,294 / 63,244 | 32,768 / 105,874 |

The Store owns up to 32,768 layout transitions and 262,144 key or attribute words. Existing transitions remain reusable after either limit. A new branch requiring unavailable metadata falls back to a per-object dictionary. Retiring all objects of a layout leaves its transition in the table. Widget inserts consumed no additional transitions or key words on either engine. The eight-field records used about 127 new transitions and 352 words per frame while space lasted. At frame 252 they filled the transition table with 904 name slots left and 156,270 key words unused. More name budget alone cannot extend this fixture. For the widget sequence, the first key in each subsequent frame goes local and its receiver becomes a dictionary. No further run-time names were admitted in 1,024 frames. In the independent retirement/GC regression the live heap was **378,560 bytes** and the name table held **68 entries** (64 admitted) at every checkpoint from frame 1 through 1,000. The starting engine used 378,576 live bytes once warm.

A second record run padded each of the same 128 new fields per frame to exactly 32 UTF-16 units. The starting engine could admit no further such field at frame **64** (8,192 names, 262,125 units, 9,102 transitions and 39,852 words). The new engine filled its text quota at frame **130** (16,384 names, 524,288 units, 17,295 transitions and 62,396 words). Both stayed flat through frame 200. Thus the narrow-field fixture measures exhaustion of useful layout capacity and the wide-field fixture independently measures exhaustion of name-text capacity.

To repeat the study, use `FS_ADMISSION_STUDY=1 scripts/agent-cargo.sh test --lib -- child_name_workloads --ignored --nocapture --test-threads=1`. Its output includes per-operation admitted/shared counts, text and receiver-width histograms, and the attributing frames. Set `FS_CLASSIC_SOURCE=1` to assemble each workload as one script. Select the inert pages with `FS_NAME_CASE=page-network,page-youtube-base,page-youtube-all`. Use `FS_STUDY_FRAMES=1024` with the ignored `admission_frame_study` test for both retirement fixtures, and `FS_RECORD_WIDE=1` for the 32-unit schema. For ordinary performance runs leave the study disabled. `FS_PAGE_HEAP=1` collects the live heap after each case. The initial reference instrument is at `79a366c1` on this branch. The fixture additions from `21f63d28` also run against that instrument. The final reference audit at `63f48533` includes the constructor control, symbol counts, classic pages and wide-record fixtures on the unchanged starting engine. The expanded owner check returned the same admission and sharing counts in both loading orders and in the classic pages.


### Paired child-realm checks on the admission change

Each timing is the median of five fresh processes per version and load order on CPU 3, after one warm-up, with the native caches private to the two executables. Starting is `47918e79` with the library-test harness. Current is the selected policy, with all diagnostic hooks disabled. Cells give millions of retired user instructions / guest-thread CPU milliseconds / elapsed milliseconds. The timing boundary is the guest entry call, including guest-initiated compilation on that thread. Host compilation between source units is outside it. The results and checksums matched in all 52 cases. The elapsed time includes descheduling on this shared host.

<details>
<summary>Instructions, CPU and elapsed time in both load orders</summary>

| Child workload | Starting early | Current early | Starting data first | Current data first |
| --- | ---: | ---: | ---: | ---: |
| alt16 | 1195.2 / 47.9 / 55.7 | 1195.1 / 51.6 / 52.0 | 1195.3 / 46.5 / 46.7 | 1195.1 / 49.3 / 49.5 |
| alt2 | 316.0 / 12.5 / 12.6 | 315.8 / 13.1 / 13.2 | 316.0 / 13.0 / 13.0 | 315.8 / 12.6 / 12.7 |
| app-async | 191.8 / 13.7 / 14.1 | 191.6 / 14.1 / 14.3 | 191.5 / 13.9 / 14.0 | 191.4 / 13.9 / 14.0 |
| app-classes | 318.2 / 21.4 / 21.5 | 318.0 / 21.8 / 21.9 | 318.0 / 22.9 / 23.0 | 317.8 / 21.1 / 21.2 |
| app-eventloop | 387.0 / 28.2 / 30.1 | 386.7 / 28.3 / 29.7 | 389.2 / 26.4 / 26.5 | 388.9 / 32.1 / 32.3 |
| app-functional | 478.8 / 31.6 / 31.8 | 476.7 / 33.8 / 34.0 | 478.7 / 31.2 / 31.4 | 476.4 / 35.1 / 35.4 |
| app-generators | 1446.1 / 98.5 / 99.2 | 1446.0 / 99.4 / 100.4 | 1446.0 / 98.1 / 98.7 | 1446.0 / 97.4 / 98.0 |
| app-json | 1171.6 / 82.0 / 91.4 | 1163.0 / 86.5 / 87.1 | 1172.0 / 80.3 / 80.8 | 1163.5 / 83.2 / 83.8 |
| app-json-fetched | 1220.0 / 83.9 / 84.5 | 1055.1 / 76.3 / 77.0 | 1220.8 / 82.8 / 83.4 | 1057.6 / 77.0 / 77.7 |
| app-mapset | 690.3 / 42.7 / 43.0 | 682.5 / 46.7 / 52.5 | 690.5 / 41.9 / 42.1 | 682.4 / 44.9 / 45.2 |
| app-number | 781.1 / 46.1 / 49.1 | 781.1 / 48.0 / 48.4 | 781.1 / 45.2 / 45.4 | 781.1 / 47.7 / 48.0 |
| app-objects | 416.8 / 25.8 / 25.9 | 414.2 / 26.9 / 27.1 | 417.0 / 25.6 / 25.8 | 414.2 / 26.9 / 27.1 |
| app-proxy | 716.5 / 46.9 / 47.2 | 691.1 / 48.4 / 48.7 | 726.4 / 48.8 / 49.1 | 692.1 / 49.6 / 49.9 |
| app-templating | 1193.0 / 68.6 / 69.0 | 1191.0 / 72.6 / 73.1 | 1192.9 / 68.3 / 68.8 | 1190.9 / 69.4 / 69.9 |
| app-text | 911.1 / 54.1 / 55.1 | 911.9 / 55.4 / 55.8 | 909.2 / 54.3 / 54.6 | 910.4 / 56.1 / 56.5 |
| app-typedarray | 1904.0 / 95.2 / 100.4 | 1904.0 / 98.5 / 99.1 | 1904.0 / 93.3 / 93.8 | 1904.0 / 114.0 / 114.9 |
| app-vdom | 721.2 / 44.3 / 44.5 | 720.1 / 52.8 / 53.3 | 721.3 / 45.1 / 45.4 | 720.1 / 47.5 / 47.8 |
| handlebars | 5004.6 / 364.5 / 392.3 | 4913.1 / 369.8 / 409.3 | 5003.8 / 358.9 / 385.4 | 4912.5 / 379.3 / 408.4 |
| records | 8045.6 / 378.9 / 380.5 | 7969.6 / 403.1 / 410.5 | 8398.4 / 402.3 / 411.2 | 8324.8 / 431.4 / 433.9 |
| tooling-acorn | 5309.1 / 369.6 / 371.4 | 5307.8 / 390.5 / 392.9 | 5310.9 / 367.2 / 369.2 | 5293.4 / 394.7 / 397.3 |
| zoo-crypto | 946.8 / 42.5 / 42.6 | 946.9 / 49.4 / 49.7 | 946.8 / 42.9 / 43.1 | 946.9 / 48.7 / 49.0 |
| zoo-deltablue | 65.4 / 3.8 / 3.8 | 65.4 / 3.9 / 3.9 | 65.4 / 3.8 / 3.8 | 65.4 / 3.9 / 3.9 |
| zoo-navier-stokes | 704.4 / 32.2 / 32.3 | 704.4 / 33.6 / 33.7 | 704.3 / 31.9 / 32.1 | 704.4 / 33.3 / 33.5 |
| zoo-raytrace | 358.8 / 23.1 / 23.2 | 358.8 / 24.0 / 24.2 | 357.8 / 22.5 / 22.6 | 357.8 / 24.6 / 24.8 |
| zoo-richards | 34.5 / 1.9 / 1.8 | 34.5 / 1.9 / 1.8 | 34.4 / 2.0 / 2.0 | 34.4 / 2.0 / 1.9 |
| zoo-splay | 3101.1 / 233.2 / 234.4 | 3101.1 / 231.8 / 233.1 | 3101.0 / 225.2 / 226.2 | 3096.9 / 233.9 / 235.3 |

</details>

The fourteen data-first applications together retired 11,337.8M instructions on the starting engine and 11,279.1M with receiver-aware admission (−0.52%). The largest increase in an application was app-text at 0.14%. The fetched page completed the same 950-record transformation in 1,057.6M instructions and 77.7 ms, down from 1,220.8M and 83.4 ms. A cache indexed only by the first two member-name units increased instructions for ordinary app-json by 13%. The selected cache samples the validated span and reduces that workload from 1,172.0M to 1,163.5M instructions.

For 100,000 records with twenty fields each, the starting and current first consumer scans retired 251.414M instructions and the warm scans retired 251.403M (9.78 and 10.27 ms warm). Young data-first heaps were 16,996,656 and 16,996,640 bytes. Filling the current Store’s text quota before creating the records still forced individual dictionaries. That run held 332,171,352 live GC bytes including the warmed Store. Its first scan retired 3,660.115M instructions in 262.86 ms and its second 345.404M in 49.24 ms. Admission extends the time before this cost occurs. It cannot recover layouts after real exhaustion.

The following separate run collects the Store after the data-first workload, while the child page and its results are still live. Linear bytes are committed 64 KiB pages. GC bytes count live objects. The fixed runtime image and per-instance allocation are accounted for above.

<details>
<summary>Retained data-first child heaps and linear memory</summary>

| Data-first workload | Starting live GC bytes | Current live GC bytes | Starting linear bytes | Current linear bytes |
| --- | ---: | ---: | ---: | ---: |
| alt16 | 592,144 | 595,472 | 1,376,256 | 1,376,256 |
| alt2 | 591,808 | 593,904 | 1,376,256 | 1,376,256 |
| app-async | 599,272 | 599,256 | 1,572,864 | 1,572,864 |
| app-classes | 1,744,648 | 1,744,632 | 1,572,864 | 1,572,864 |
| app-eventloop | 617,824 | 617,808 | 1,572,864 | 1,572,864 |
| app-functional | 3,179,320 | 3,150,712 | 1,572,864 | 1,572,864 |
| app-generators | 1,272,808 | 1,272,792 | 1,572,864 | 1,572,864 |
| app-json | 4,826,400 | 4,824,008 | 1,572,864 | 1,572,864 |
| app-json-fetched | 5,802,064 | 5,801,440 | 2,555,904 | 2,555,904 |
| app-mapset | 2,514,360 | 2,513,848 | 1,769,472 | 1,572,864 |
| app-number | 598,888 | 598,872 | 1,572,864 | 1,572,864 |
| app-objects | 737,816 | 709,152 | 1,638,400 | 1,572,864 |
| app-proxy | 660,608 | 636,224 | 1,572,864 | 1,572,864 |
| app-templating | 2,360,392 | 2,360,376 | 1,572,864 | 1,572,864 |
| app-text | 926,912 | 924,992 | 1,572,864 | 1,572,864 |
| app-typedarray | 851,008 | 850,992 | 3,932,160 | 3,932,160 |
| app-vdom | 664,184 | 664,168 | 1,638,400 | 1,638,400 |
| handlebars | 903,104 | 902,576 | 2,949,120 | 2,949,120 |
| records | 16,996,656 | 16,996,640 | 1,376,256 | 1,376,256 |
| tooling-acorn | 28,067,056 | 28,067,040 | 2,424,832 | 2,424,832 |
| zoo-crypto | 665,784 | 665,768 | 1,703,936 | 1,703,936 |
| zoo-deltablue | 628,176 | 628,160 | 1,638,400 | 1,638,400 |
| zoo-navier-stokes | 601,944 | 601,928 | 1,638,400 | 1,638,400 |
| zoo-raytrace | 644,592 | 644,576 | 1,638,400 | 1,638,400 |
| zoo-richards | 608,256 | 608,240 | 1,638,400 | 1,638,400 |
| zoo-splay | 603,848 | 603,832 | 1,638,400 | 1,638,400 |

</details>


Every ordinary data-first case retained the same or fewer GC and linear bytes. App-mapset saved three linear pages, app-objects one page and 28,664 live GC bytes. The synthetic one-object alternating reads intentionally create an 80-key dictionary before adding the late fields. Those maps retained an additional 2,096 bytes with two late fields and 3,328 bytes with sixteen because their denied spellings belong to the map.

### Checking the timing spread

The five-process table on CPU 3 showed higher median wall times for several workloads despite similar or lower instruction counts. A second series ran the versions closer together on CPU 2. It divided the 26 workloads into four groups, rotated which group ran first, alternated the order of the two executables, and discarded the first pair per group. The table reports nine measured pairs per group for data-first execution. For a suite, each observation sums its workload CPU times in one process. The last column takes the median of the changes within pairs. Taking the ratio of the two separate medians gives a slightly different number.

| Data-first workload | Starting guest CPU, ms | Current guest CPU, ms | Median paired change |
| --- | ---: | ---: | ---: |
| Fourteen applications | 685.9 | 651.8 | −1.1% |
| All six Zoo cases | 306.7 | 319.0 | +3.0% |
| 100,000 records | 372.8 | 364.7 | −2.5% |
| Fetched JSON | 76.7 | 68.6 | −12.4% |
| Handlebars | 339.1 | 327.0 | −3.0% |
| Acorn | 350.3 | 347.9 | −0.3% |
| Zoo Crypto | 42.3 | 45.1 | +7.2% |

The young records' warm read pass took 9.60 and 9.74 ms elapsed. The 7.2% Crypto difference reproduced with just 0.01% additional retired instructions and two new names in the result record. The default Rust library-test engine disables Wasmtime module-wide inlining and starts with an 8 MiB GC heap. Both tables above use that engine on both sides.

Seven more pairs enabled Wasmtime module-wide inlining with the repository’s 1 MiB initial-heap probe on CPU 2. The public Browser profile selects its own engine configuration. The starting and current data-first CPU medians were 353.0 and 345.3 ms for the records, 75.6 and 71.8 ms for fetched JSON, and 420.0 and 415.4 ms for Handlebars. For the fourteen applications they were 712.1 and 696.9 ms, and for the six Zoo cases 338.4 and 335.9 ms. Those suite medians were sensitive to scheduling. The median *within-pair* ratios were +2.8% for applications and +1.6% for Zoo. Median sibling-core utilization during a pair of application groups was 36%.

**Crypto remains a timing exception.** With inlining its data-first CPU median rose from 42.7 to 47.4 ms (median paired change +10.5%). Its two admissions happen after the benchmark completes, when the driver constructs the result record. Comparing data-first against code-first within each process, then comparing those ratios across versions, gave a median 0.37% additional change with inlining and 0.83% without. Most of the measured slowdown was present in both loading orders. Cycle samples landed in the JavaScript `am3` multiprecision multiplication loop and its array-element and numeric helpers. In the two runtime native images, the six sampled helpers had the same instruction sequences after resolving relative branch targets. Two helpers loaded the same VM-context field from a displacement 16 bytes lower, and the helpers’ code addresses moved. This identifies where Crypto spends its time. It does not establish which layout change caused the timing difference. The separate whole-program Crypto gate passed on both runs.

### Public Browser engine profile

A separate executable linked the library as an embedder, selected `engine_profile(Profile::Browser)` and used the inert page imports from `examples/link_globals_probe.rs`. That preset enables epoch checks, disables Wasmtime module-wide inlining, selects the quick compiler and starts the GC heap at 1 MiB. Each Store entered a child realm before running the same sources, including the records and fetched data built before linking their consumers. The executable used the public compile and link functions. The runtime and its script units had no library-test instrumentation.

The two executables ran in alternating order on CPU 2 with one warm-up and seven measured pairs per group. All 364 comparisons matched across both load orders, including the checks inside the two alternating-read cases and the records fixture. The table gives starting / current medians for data-first execution. CPU change is the median within pairs. Elapsed time includes descheduling on the shared host.

| Child workload | Million instructions | Guest CPU, ms | Paired CPU change | Elapsed, ms |
| --- | ---: | ---: | ---: | ---: |
| Fourteen applications | 14,576.3 / 14,501.6 | 802.4 / 799.7 | −0.3% | 883.8 / 916.8 |
| Six Zoo cases | 6,484.2 / 6,484.2 | 373.1 / 375.1 | −0.1% | 381.6 / 380.0 |
| 100,000 records | 11,073.5 / 10,971.7 | 470.3 / 457.3 | −2.7% | 495.6 / 464.4 |
| Fetched JSON | 1,449.0 / 1,450.9 | 80.0 / 81.9 | +1.0% | 84.4 / 82.8 |
| Handlebars | 6,589.6 / 6,499.1 | 391.2 / 395.3 | +0.2% | 446.3 / 428.0 |
| Acorn | 5,729.3 / 5,729.8 | 370.5 / 368.4 | −1.8% | 381.3 / 371.6 |
| Zoo Crypto | 1,143.2 / 1,143.2 | 52.7 / 53.0 | −0.2% | 54.2 / 54.1 |

<details>
<summary>Individual applications, Zoo and alternating reads under the Browser preset</summary>

| Child workload | Million instructions | Guest CPU, ms | Paired CPU change | Elapsed, ms |
| --- | ---: | ---: | ---: | ---: |
| app-async | 247.9 / 247.8 | 15.4 / 15.7 | +1.2% | 15.5 / 15.8 |
| app-classes | 461.9 / 461.8 | 26.3 / 26.1 | −0.8% | 26.4 / 26.2 |
| app-eventloop | 514.3 / 514.3 | 30.0 / 30.9 | +2.8% | 30.1 / 31.1 |
| app-functional | 750.0 / 744.3 | 45.0 / 45.4 | −0.7% | 45.9 / 46.0 |
| app-generators | 1,768.6 / 1,768.7 | 103.9 / 103.7 | −0.3% | 105.6 / 105.9 |
| app-json | 1,692.1 / 1,679.6 | 98.3 / 96.6 | +0.6% | 100.6 / 97.3 |
| app-mapset | 937.0 / 926.4 | 50.1 / 50.8 | +0.9% | 50.4 / 51.1 |
| app-number | 963.5 / 963.5 | 52.2 / 51.6 | −0.9% | 53.6 / 52.4 |
| app-objects | 525.6 / 524.9 | 28.5 / 28.4 | −0.0% | 29.5 / 28.5 |
| app-proxy | 929.9 / 886.5 | 53.0 / 51.3 | −3.0% | 63.5 / 51.6 |
| app-templating | 1,476.0 / 1,473.8 | 81.4 / 80.7 | −2.7% | 107.3 / 82.4 |
| app-text | 1,128.5 / 1,129.5 | 60.4 / 60.6 | +1.3% | 60.7 / 61.4 |
| app-typedarray | 2,228.0 / 2,227.5 | 106.0 / 106.3 | +1.3% | 107.2 / 109.5 |
| app-vdom | 952.9 / 953.1 | 49.5 / 51.3 | +5.2% | 49.7 / 53.1 |
| alt16 | 1,484.3 / 1,484.1 | 55.7 / 55.6 | +0.3% | 56.2 / 59.3 |
| alt2 | 397.8 / 397.6 | 14.8 / 15.1 | +2.2% | 14.8 / 15.2 |
| zoo-crypto | 1,143.2 / 1,143.2 | 52.7 / 53.0 | −0.2% | 54.2 / 54.1 |
| zoo-deltablue | 88.4 / 88.4 | 4.6 / 4.7 | +2.1% | 4.7 / 4.8 |
| zoo-navier-stokes | 848.2 / 848.2 | 38.3 / 38.8 | +0.4% | 38.7 / 39.1 |
| zoo-raytrace | 441.3 / 441.3 | 24.2 / 25.0 | +3.8% | 24.3 / 25.7 |
| zoo-richards | 40.4 / 40.4 | 2.0 / 2.0 | +1.8% | 2.0 / 2.0 |
| zoo-splay | 3,922.8 / 3,922.8 | 251.2 / 249.1 | −0.7% | 253.4 / 254.1 |

</details>

The separate collected-heap run under this preset confirmed the young data-first records used 16,996,656 and 16,996,640 live bytes, fetched JSON 5,802,064 and 5,801,440, and Crypto 665,784 and 665,768. Each retained the same number of linear pages on the two engines.

The public Browser profile gave a median paired CPU change of −0.3% across the fourteen applications, −0.1% across Zoo, and −2.7% for the records. Crypto was −0.2% under this preset. The largest increase among individual applications in the seven-pair series was virtual DOM at +5.2%. A focused series on CPU 3 discarded one warm-up and took fifteen more pairs. The data-first virtual DOM medians were 49.13 and 49.15 ms (paired +0.6%), and fetched JSON was 80.09 and 79.83 ms (−0.3%). RayTrace retained a smaller timing difference at 23.81 and 24.47 ms (+2.7%), with the same retired instruction count to four significant figures. Its code-first paired change was +2.6%. The profile and the load order both matter when interpreting individual timing differences.

### Acceptance checks for receiver-aware admission

All 706 active Rust library tests, 906 JavaScript regressions and 29 CLI tests passed. The first library run exposed three native-placement fixtures that depended on one-off numeric IDs or on publishing from a dictionary with 128 entries. The updated fixtures force the same alignment changes, index growth, cache hits and dependency misses with newly admitted record fields. In the configuration with shared layouts disabled, they exercise the explicit run-time publisher. The nine native-cache tests also passed as a focused group.

The interpreter passed all 1,812 cases in each mode with encoder checks enabled. At threshold 2 it recorded 132,360 interpreter entries and 9,654 compilations. At infinity it recorded 26,807,617 entries and zero compilations.

The gate compared the rebuilt CLI to the supplied `target/main-47918e79-ferroscript`. The initial five-score run passed 53 of 54 metrics. Splay’s best score fell from 5,772 to 5,346 (−7.4%), while its median rose from 4,481 to 5,158. Each emitted Wasm file grew by 1,732 bytes, so the byte-identical exception did not apply. A full confirmation using eleven scores per workload passed **all 54 metrics** at the same thresholds. Splay scored 5,892 and 5,867 (−0.4%), and its fixed-iteration counts were 664,628,669 and 664,629,160. The largest instruction increase across the six workloads was 0.019%.

## Dictionary misses on maps with local keys

At 47918e79 the first negative physical key set all 32 presence bits. A later read that missed the integer dictionary had to search the sorted canonical table for the name's length. Small interners then scanned their rows. Larger ones hashed the canonical text and probed their existing index. A successful match promoted the descriptor, but every miss repeated the work.

A split runtime now keeps two exact **own** misses per dictionary that has had a local key. Its existing 32-bit presence word holds ordinary physical-key bits until the first local insertion. In that state it uses 31 buckets. The first local insertion folds those bits into 16 physical-key buckets in the cold interner. It sets the map word to −1. A complete own miss can then put the complement of a positive canonical offset in that word and keep the preceding offset in the interner. Two slots cover a call such as `d.hasOwnProperty('absentField')` where method lookup and field lookup can alternate on the same receiver. Unrelated receivers and prototype lookups keep their own results.

Appending a string-keyed descriptor or promoting one invalidates both exact answers. A new positive physical key also sets its bucket. Bulk insertion into literals and JSON objects follows the same rule. Deletion preserves a proof of absence. A cloned dictionary owns a copy of the interner and starts with the same keys. The cache accepts only positive offsets at or below the last published name. Until the table has its first entry, it records no exact misses. The table grows in increasing offset order, so a future publication cannot invalidate an accepted offset. An own miss still lets the caller walk the current prototype chain, invoke an inherited accessor or take an exotic object's general lookup path. A positive match still requires the exact text and promotes the existing descriptor in place.

The other half of the interner word holds eight prefix buckets and eight length buckets. Each new local spelling sets one bit for the first two UTF-16 units and one for length modulo eight. A spelling shorter than two units sets every prefix bit. On a first miss, a clear physical and prefix bucket proves absence directly. Even after a physical bucket collision an impossible prefix skips the sorted name table. A possible prefix needs the registered length, and an impossible length skips the interner scan or hash. Indexed probes also compare the stored hash before comparing UTF-16. Stale bits from deletion or promotion can only send a miss through the exact path. When the final row is removed, the prefix and length bits clear. A sufficiently varied set of names can fill all these buckets. A cold lookup then pays the exact search, and cycling through more than two absent names can evict the exact answers.

In the one-slot prototype, an interpreted missing-field read cost 1,911 instructions with one local key, but a direct `hasOwnProperty` miss cost 3,663. Keeping the two own misses brought the latter below its pre-47918e79 cost in the final measurement.

The summary and second offset add **8 bytes per allocated Interner**, from 48 to 56 bytes in the GC layout. Ordinary objects retain their 48-byte layout. There is no allocation on a miss and no new per-name, per-realm or per-Store table. Both words die with the interner. The global's positive index is also reused when the active map and the indexed size still match.

### Page-thread instruction measurements

The ignored Rust test `realms::tests::name_workloads::dictionary_miss_instructions` creates a Browser Store through the embedding API. One script sets up the receiver and long computed keys. A later script defines the reader. Each timed call checks its sum across 16,384 iterations. The table reports the median of three warmed calls, rounded to retired user instructions per iteration on CPU 2. The native run compiles the reader eagerly. The interpreter run sets `FERROSCRIPT_TIER_THRESHOLD=inf`. The test checks the guest interpreter-entry counter in both modes. Absolute counts include the JavaScript loop and differ from the embedder's harness.

Each cell gives **pre-47918e79 / accepted admission / current**. The first two engines are `500fd3531` and `b5615bbf` with the same measurement harness. Zero local keys is the control. The other receivers have one, eight or 100 distinct keys beginning with 65 copies of `x`. The inherited column calls an Object.prototype method. The own-test column calls the receiver's inherited `hasOwnProperty` directly. The hit column reads the existing `present` field.

| Tier | Receiver | Local keys | Missing field | Inherited method | `in` miss | Own test | Own hit |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Interpreter | Object | 0 | 1,600 / 1,600 / 1,600 | 1,807 / 1,807 / 1,807 | 2,283 / 2,283 / 2,268 | 2,672 / 2,672 / 2,672 | 921 / 921 / 921 |
| Interpreter | Object | 1 | 1,889 / 2,211 / 1,851 | 2,215 / 2,537 / 2,185 | 2,283 / 2,707 / 2,269 | 3,094 / 3,600 / 3,026 | 927 / 927 / 927 |
| Interpreter | Object | 8 | 2,088 / 2,420 / 1,851 | 2,215 / 2,790 / 2,185 | 2,582 / 2,916 / 2,269 | 3,300 / 3,908 / 3,026 | 927 / 927 / 927 |
| Interpreter | Object | 100 | 2,095 / 2,429 / 1,851 | 2,359 / 2,737 / 2,185 | 2,589 / 2,925 / 2,269 | 3,408 / 3,821 / 3,026 | 927 / 927 / 927 |
| Interpreter | Global | 0 | 2,749 / 2,790 / 2,755 | 2,992 / 3,034 / 2,997 | 3,507 / 3,548 / 3,513 | 4,415 / 4,498 / 4,426 | 1,716 / 1,716 / 1,715 |
| Interpreter | Global | 1 | 2,749 / 2,963 / 2,618 | 2,992 / 3,207 / 2,885 | 3,507 / 3,721 / 3,380 | 4,415 / 4,707 / 4,181 | 1,716 / 1,716 / 1,715 |
| Interpreter | Global | 8 | 2,749 / 3,081 / 2,618 | 2,992 / 3,369 / 2,885 | 3,507 / 3,839 / 3,380 | 4,415 / 4,825 / 4,181 | 1,716 / 1,716 / 1,715 |
| Interpreter | Global | 100 | 2,845 / 3,173 / 2,618 | 2,992 / 3,369 / 2,885 | 3,603 / 3,931 / 3,380 | 4,511 / 4,917 / 4,181 | 1,716 / 1,716 / 1,715 |
| Native | Object | 0 | 791 / 791 / 791 | 465 / 465 / 465 | 1,403 / 1,403 / 1,388 | 1,550 / 1,550 / 1,550 | 219 / 219 / 219 |
| Native | Object | 1 | 1,080 / 1,402 / 1,042 | 935 / 1,269 / 905 | 1,403 / 1,827 / 1,389 | 2,034 / 2,552 / 1,966 | 266 / 266 / 266 |
| Native | Object | 8 | 1,080 / 1,611 / 1,042 | 1,134 / 1,522 / 905 | 1,403 / 2,036 / 1,389 | 2,042 / 2,860 / 1,966 | 266 / 266 / 266 |
| Native | Object | 100 | 1,216 / 1,550 / 1,042 | 1,044 / 1,434 / 905 | 1,639 / 1,975 / 1,389 | 2,278 / 2,703 / 1,966 | 266 / 266 / 266 |
| Native | Global | 0 | 1,916 / 1,958 / 1,921 | 1,604 / 1,646 / 1,609 | 2,743 / 2,785 / 2,748 | 3,403 / 3,487 / 3,413 | 1,049 / 1,049 / 1,048 |
| Native | Global | 1 | 1,916 / 2,131 / 1,809 | 1,604 / 1,831 / 1,497 | 2,743 / 2,958 / 2,640 | 3,403 / 3,708 / 3,193 | 1,049 / 1,049 / 1,048 |
| Native | Global | 8 | 1,916 / 2,249 / 1,809 | 1,604 / 1,993 / 1,497 | 2,743 / 3,076 / 2,640 | 3,403 / 3,826 / 3,193 | 1,049 / 1,049 / 1,048 |
| Native | Global | 100 | 1,916 / 2,249 / 1,809 | 1,604 / 1,993 / 1,497 | 2,743 / 3,076 / 2,640 | 3,403 / 3,826 / 3,193 | 1,049 / 1,049 / 1,048 |

Every warmed miss on a receiver with local keys came in below its pre-47918e79 instruction count. The own-hit controls changed by at most one instruction.

### First read on a fresh receiver

One call reads 512 distinct prebuilt dictionaries, once each. A separate batch warms the call site. The second pass revisits the same 512 dictionaries. Counts include the array traversal. Each cell lists one / eight / 100 local keys, in that order. The added `xxsentField` case has exactly the same first two code units as every local spelling. It exercises a prefix collision.

| Tier | Absent name | Pre-47918e79 first pass | Admission first pass | Current first pass | Current second pass |
| --- | --- | ---: | ---: | ---: | ---: |
| Interpreter | absentField | 2,228 / 2,427 / 2,434 | 2,550 / 3,236 / 2,768 | 2,369 / 2,369 / 2,369 | 2,190 / 2,190 / 2,190 |
| Interpreter | xbsentField | 2,228 / 2,427 / 2,329 | 2,562 / 3,279 / 2,675 | 2,369 / 2,369 / 2,369 | 2,190 / 2,190 / 2,190 |
| Interpreter | xxsentField | — | — | 2,696 / 2,787 / 2,850 | 2,190 / 2,190 / 2,190 |
| Native | absentField | 1,141 / 1,141 / 1,277 | 1,463 / 2,149 / 1,611 | 1,282 / 1,282 / 1,282 | 1,103 / 1,103 / 1,103 |
| Native | xbsentField | 1,141 / 1,141 / 1,242 | 1,475 / 2,192 / 1,588 | 1,282 / 1,282 / 1,282 | 1,103 / 1,103 / 1,103 |
| Native | xxsentField | — | — | 1,609 / 1,700 / 1,763 | 1,103 / 1,103 / 1,103 |

For a single key, the first native `absentField` read still cost 141 instructions more than on the engine predating late-name lookup. It saved 181 against the accepted admission branch. That first read checks the summary and records the proof. The repeated read was cheaper than either baseline. When both prefix units match, the first read can still need the sorted length table and an integer-key probe. The second pass cost the same for all three spellings.

To repeat the instruction study, run `scripts/agent-cargo.sh test --lib -- dictionary_miss_instructions --ignored --nocapture` once with the tier threshold unset and once with `FERROSCRIPT_TIER_THRESHOLD=inf`.

The active embedding regression `cached_dictionary_misses_survive_new_keys_and_prototype_changes` covers repeated absence, later own definitions, inherited values and shadowing, deletion, a late exact match, global properties, an unpaired surrogate and a typed-array length override. The repository measures hardware instructions in ignored tests because execution profiles and host CPUs affect absolute counts.

The empty Browser instance used 20,992 live GC bytes and 720,896 linear-memory bytes on both the accepted admission binary and the updated binary. Both reported 217,948 bytes for the instance allocation and 6,975,488 mapped bytes of shared native text. The same probe timed 101 independent 100-name links per process. Across five alternating pairs the process medians ranged from 62.0 to 87.6 μs before and 62.9 to 90.4 μs after, with a median paired change of +3.3%.

### Acceptance checks for dictionary misses

The JavaScript regressions passed all 906 cases, the library passed all 707 active tests, and the CLI passed all 29. Both interpreter corpus runs passed all 1,812 cases with encoder checks enabled. Threshold 2 recorded 132,360 interpreter entries and 9,654 compilations. The interpreter-only run recorded 26,807,617 entries and zero compilations.

The gate passed all 54 metrics against the supplied `main-47918e79-ferroscript`, with eleven scores per workload, a 5% score budget and a 15% compile budget. RayTrace had the largest fixed-iteration instruction increase, 0.058%. Scores ranged from −1.2% on DeltaBlue to +1.8% on Richards. Each emitted Wasm file grew by 2,077 bytes against that reference, which also predates the accepted admission change.
