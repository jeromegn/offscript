# Linking names after realm churn

A split runtime can publish a name after an object has already acquired a property with that spelling. Compiled code uses the permanent positive address of the name's UTF-16 text. A dictionary can already hold that spelling under a negative local key. The first successful lookup through the newly published address promotes the existing property in place. No embedder API or cache-key change is required.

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

## Lookup and ownership

1. The linker registers new compiled keys and bindings normally. Position-independent code aliases an existing canonical address when text matches. Scope lookup, global declaration and class emission retain their integer operands. A reclaimable eval data root may still keep an entirely value-only name set local to its data region.
2. A map with a negative key is already a dictionary. In split runtimes inserting a negative key marks its ordinary key-presence bits inconclusive. Compact shapes only hold positive keys. Existing site hints, descriptor slots and integer indexes still get the first chance to answer.
3. On an integer miss the dictionary checks for a linked address and live local strings. It obtains the UTF-16 length from the ordered canonical table. Interners with fewer than eight entries scan. Larger interners probe their existing text hash index. A length and exact UTF-16 comparison identifies the interner row. The owning dictionary looks up that row's physical key.
4. On a match the dictionary writes the canonical offset into the existing descriptor. Its value, flags, identity and position in the insertion-ordered entries array stay intact. The open-addressed integer index closes the old probe chain in one pass. It moves a bucket back only when its probe from home crosses the hole, then inserts the same descriptor slot at its new home. Compact, linear-scan and global maps have no such index. Promotion invalidates a current global's separate index. If a foreign global was promoted while its realm was suspended, its first stale index miss sees the canonical interner row, clears the saved index and scans the global entries. Normal global indexing resumes on the next access.
5. Site hints and the shared slot cache validate the physical key in the stored slot. No slot moves, and a successful positive-key probe can now fill those hints normally. A store of an already-keyed descriptor into another map copies its record. Cloned dictionaries also have separate descriptor records and separate interner arrays. Promotion replaces one immutable interner row in the owning array, preserving its string, hash and position. A computed read already in progress can still resolve the same spelling through that interner. Deletion removes the row and clears its positional text index. A descriptor getter can link another unit during `Object.defineProperties`. For a snapshotted local key the staging pass rechecks the original spelling after each such callback.
6. All realms admit run-time spellings under the original Store budget. A name outside the budget starts in its map. The new lookup works for both young and old Stores, including dictionaries that outlive the realm that created them. Retirement clears the string-lookup scratch root between turns. Ordinary collection reclaims unreachable maps, their strings and their indexes.

Linking never needs to search for maps, interrogate a probabilistic filter or reject a name due to another map's contents. The original one-pair hint saved the UTF-16 comparison for a single repeating name, but alternating two names overwrote it on every read. A fixed-size per-interner translation cache would retain that failure mode for larger working sets and would still require a second property probe on a hit. Promotion pays the exact lookup once per live property and uses the ordinary positive-key path thereafter.

## Admission and memory bounds

A young Browser Store can receive thousands of records with the same keys before linking a consumer. Admitting their field names once lets the records share compact shapes. The alternative that stopped admission on creating a second realm turned every such record into an independent dictionary. A hot dictionary read can be made cheap, but promotion cannot recover compact storage for all those records. The child-realm measurements below distinguish the two costs.

The Store admits up to 16,384 distinct computed names of 1–64 UTF-16 units and at most 262,144 units in total across all realms. These addresses remain valid until Store destruction. Their text occupies at most 512 KiB. Including the ordered table, hash index and geometric growth, the earlier arena estimate is about 2 MiB, plus up to 983,040 bytes of alignment for lazy-owned text, excluding page and tail effects. A materialized compiler view can also hold copies. Once admission stops, established spellings still share shapes. New computed spellings can require a separate dictionary and string interner for each live record. Eligible schemas also draw on the existing Store shape cache, bounded by 32,768 transitions, 64 keys per shape and 262,144 key/attribute words. Fresh *compiled* names can continue to grow the canonical table independently of computed-key churn.

There is no Store-lifetime name filter, per-realm cache or registry of maps. An Interner counts its live promoted rows in a four-byte field of its existing 48-byte GC struct. The one-pair implementation needed an additional 24-byte array on its first match. Promotion needs no such array. It replaces one 24-byte row, which the collector can release once any clones that shared the old row have also released it. Each live row has a string, one entry-array slot and possibly a text-index bucket. Deleting the corresponding property drops its row. Collecting the dictionary releases its retained capacity. The retired realm itself owns no separate name table.

An empty Browser instance on the measurement host used 21,008 live GC bytes and 720,896 bytes of linear memory on both main and final. Its instance allocation, including the Wasmtime VM context, decreased from 218,988 to 218,972 bytes. There is no per-realm addition. The shared native text section increased from 6,975,488 to 6,979,584 mapped bytes, one 4 KiB page per loaded runtime image. Excluding trailing page padding, code grew by 2,396 bytes. This fixed code cost is shared across Stores using the same native module.

Reclaiming admitted addresses would require tracking references from linear-memory name tables, live shapes and dictionaries, linked machine code, suspended/eval units and compiler snapshots. Escaped objects can cross realm boundaries. A full guest GC alone cannot trace the integer immediates in compiled code or snapshots held by the host. Reusing an offset while any such reference survives could make an old field read a distinct new property. A reclaiming policy would need a traceable indirection or coordinated liveness accounting, index maintenance and synchronization with snapshot linking. That is a change to the runtime and compiler representation beyond dictionary promotion. See [realm and unit retirement](realm-retention.md).

## Child Browser workloads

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

## Retirement and linking

In 1,000 retired Browser documents, each inserting 512 fresh widget fields, the GC heap remained at **378,576 live bytes**. The Store held 513 admitted names and 516 total linked names after one frame, and 5,121 / 5,124 after ten. At every retirement from frame 32 through frame 1,000 it held 16,384 / 16,387. This bounded retained table is the cost of preserving the young Store's shape sharing. A dropped document releases its local maps and strings through ordinary GC. An escaped map retains its own live rows. The filter consumes zero bytes, makes zero writes and has no false positives. A separate module-link run on the fixed engine imported all 700 samples that previously began failing at frame 33.

The embedding regressions exercise classic and module linking, eval, Function, global and lexical bindings, class names, accessors, inherited receiver behavior, deletion, reinsertion and enumeration order. A getter links code during descriptor staging. A separate test promotes sixteen fields of a foreign global before restoring its saved global index. Another embeds 128 local keys, deletes a quarter of them before linking, then promotes and rereads every survivor in a permutation of insertion order.

The independent-link probe measures 101 fresh Browser Stores per process with a precompiled native script containing 100 new names. Median of three process medians on CPU 12 was 103.82 µs on main, 60.57 µs with the pair implementation and 64.38 µs on final. An equal-sized dictionary control uses the same native named-read loop on an 84-code-unit key, which always exceeds admission. Eleven batches of 100,000 reads per arm gave 7.02 ns/read canonical and **7.10 ns/read after promotion**. The pair implementation measured 7.01 and 53.80 ns/read in the same comparison. The earlier, separate host run reported 13.15 and 91.08 ns/read with the pair hint.

## Landing checks

The whole-program gate used the rebuilt CLI and the supplied `target/main-0c8afd0f-ferroscript` reference with five score runs, three compiles and the 5% score, 15% compile and 2% output budgets. All 54 metrics passed. Zoo scores ranged from −2.1% to +3.3%, with Splay at −0.4%. The largest instruction increase was Raytrace at 0.16%. Each of the seven Wasm outputs grew by 194 bytes. The largest elapsed compile increase was 0.7%.

The warm empty-script CLI test alternated 31 measured runs per version on one CPU. Median startup wall time was 5.814 ms on main and 5.820 ms on the branch. The interquartile ranges were 5.718–5.986 ms and 5.695–5.910 ms. Median CPU time was 5.665 and 5.622 ms.

The Rust library passed 696 active tests, the JavaScript suite passed 904 regressions and the CLI suite passed 29 tests. Both interpreter corpus runs passed all 1,808 cases with encoding checks enabled. Threshold 2 recorded 132,338 interpreter entries and 9,646 compilations. Threshold infinity recorded 26,807,511 entries and zero compilations.

A second empty-script series on CPU 3 recorded per-process peak RSS and faults using `wait4` across 31 measured runs per version. Main and final had median peak RSS of 25,884 and 35,456 KiB, 1,595 and 1,546 minor faults, and zero major faults. Wall medians were 8.50 and 8.21 ms. To locate the RSS difference, a sampling run read only its own child's `smaps` during startup. At the highest sampled RSS, resident cache-file pages on the original paths accounted for 4,504 and 11,268 KiB, executable-file pages for 15,700 and 17,044 KiB, and total anonymous memory for 4,518 and 4,452 KiB. A control copied both executables to the same directory and warmed their resulting cache entries. Their median peak RSS was then 35,642 and 34,700 KiB, with 4,456 and 4,408 KiB anonymous at the highest sample. These process peaks include file residency. The prepared Browser heap, linear memory and per-instance allocation measurements above isolate what an embedder retains per instance.
