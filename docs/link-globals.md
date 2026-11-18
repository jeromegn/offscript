# Link constants and global root scanning

## Baseline at 7b1fc4d7

The browser receipt shows 15,521 to 155,111 host globals from classic rounds 2 to 20. That is exactly 7,755 per round once native instances stabilize at four. The classic live heap stays between 0.69 and 0.72 MiB. Author WebAssembly is disabled in that receipt. The module run reaches 155,391 host globals at round 20 and also retains discarded module realms. Module retirement is outside this change.

The standalone probe uses one Browser Store with the generational collector. Each round creates and enters a realm, links three classic script units, checks their results, restores the parent, drains `page_jobs`, drops the realm's roots, and retires the units. The initial warm state has two native instances and zero host globals. All the new globals counted below are the immutable i32 imports declared by the units. No reference globals are created by these fixtures. The wide source adds 1,288 unique property checks per script to match the embedder's relocation count while keeping author objects dead at collection. The probe does not reproduce the browser's exact frame setup.

Run `scripts/agent-cargo.sh build --example link_globals_probe`, then run the resulting test-profile example with a private cache and a pinned core. Arguments are mode (`eager`, `interpreter`, `tier2`, `position` or `scalar`), rounds (320), width per unit (0) and a path to the receipt's `payload.js`. `scalar` uses no script fixture. The script mode shortens the receipt's object loop to 16 elements. Measurement uses Linux user-mode hardware instruction counts on the executing thread, nine explicit collections at each sampled round, and the median by metric. Compilation timings include wall time and report only instructions on the measured thread. RssAnon comes from procfs after retirement and collection. The main run was pinned to core 2. Nearby load averages were 11.88, 15.71 and 13.60.

| Mode | Host globals per round | Host globals at 320 | Native instances after retirement | Live GC bytes | GC instructions, rounds 1 → 320 | Median warm link instructions per round |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Independent eager | 24 | 7,680 | 2 | 379,856 | 5,238,068 → 5,590,244 | 291,868 |
| Independent interpreter | 6 | 1,920 | 2 | 379,856 | 5,237,630 → 5,325,674 | 163,223 |
| Independent threshold 2 | 6 | 1,920 | 2 | 379,856 | 5,237,696 → 5,325,733 | 184,662 |
| Positional eager | 0 | 0 | 2 | 379,856 | 5,236,961 → 5,236,961 | 5,211,469 (includes compile) |
| Independent eager, wide | 7,752 | 2,480,640 | 2 | 746,320 | 10,332,076 → 124,084,952 | 19,527,115 |

The wide run starts at 50,484 KiB RssAnon after round 1 and reaches 385,252 KiB after round 320. One explicit collection takes 0.454 ms at round 1 and 22.942 ms at round 320. The input fixture and generated units are reused. This is a fixed-live-heap measurement with repeated links, distinct from a whole-browser benchmark.

An independent test directly creates immutable i32 host globals in one Store with 377,240 fixed live GC bytes. The same collector takes 4,908,694 instructions and 0.204 ms with none, 5,265,427 and 0.223 ms with 7,755, 12,056,684 and 0.632 ms with 155,391, and 119,062,310 and 17.108 ms with 2,481,600. The slope is approximately 46 instructions for each scalar global on every GC.

Each `Global::new` adds a 96-byte allocation for `VMHostGlobalContext`, which includes a 16-byte global definition and its Wasm type and registered-type owner. The `TryPrimaryMap` holds one 8-byte `StoreBox` pointer in its dense backing vector. There is no hash index for host globals. The occupied payload and index for 155,391 globals cost 16,160,664 bytes (15.41 MiB), plus unused vector capacity and allocator overhead. Directly adding that many slots raised RssAnon from 6,276 to 24,484 KiB in the same process.

### Creation sites

| Path | Host globals created at baseline | Lifetime |
| --- | --- | --- |
| `link_independent_script` | One immutable i32 per relocation import. Data, source, code, key-table and table-base imports plus script record, threshold and lazy namespace as applicable. The probe has 2 per lazy script, 24 across three narrow native scripts, and 7,752 across three wide native scripts. | Store lifetime, even after instance retirement. |
| `link_script_unit_with_lazy` positional path | Zero for eager scripts with no relocation imports. Up to three for a record, threshold and lazy namespace. | Store lifetime. |
| `link_unit` for dynamic code and modules | Zero for the shared interpreter entry or a native unit without those imports. Up to three for a record, threshold and lazy namespace. | Store lifetime. |
| Author Wasm number scratch | One mutable f64 for a Store that requests the typed-number fast path. | Store lifetime. |
| Author Wasm `Global` construction, imported JS primitive, and string-constant builtin import | One per construction or converted import. Existing explicit Global imports reuse their handle. These paths charge the author's 10,000-global budget. | Store lifetime, including values created while preparing imports. |
| Author Wasm callback adapters | One immutable anyref per adapted import in `fast_import` and `scalar_import` bridge construction. The adapter reuses it across calls. | Store lifetime. |
| Shared memory | No production host-global allocation. Tests create host globals for their bindings. | Test Store lifetime. |
| Wasmtime | `GlobalType::default_value` delegates to `Global::new`, which allocates a context through `generate_global_export`. The optional linker helper for defaulting unknown imports uses this path, once per missing global. Guest-defined globals occupy their instance's VMContext. The other vendored runtime call sites construct handles for existing definitions. | Host handles remain valid for the Store lifetime. Guest-defined storage follows its instance. |

Both host and instance-defined globals currently go through `StoreOpaque::for_each_global`. `Global::trace_root` checks the Wasm type before inspecting a value, but runs for every definition. Retirement has a second all-globals walk to find function references. Scalar and reference globals must keep their ordinary Wasmtime public semantics, including when re-exported. The engine's own private relocation inputs can have a shorter lifetime because a linked unit never exports them.

## Reference-only root scan

Host `Global::new` records a four-byte index for each reference-typed global. The collector and retirement use those indices, and continue to read each current value at scan time. Module-defined globals use a shared index built on first root or retirement walk, four bytes per reference definition. Imported globals are visited through their defining owner. If index allocation fails, the module can still enumerate its static types. Core dumps keep their all-globals enumeration. The private relocation imports described below have no public Global handle, so their indices are marked unavailable in a dump.

With only the reference-scan change, the fixed-heap scalar test takes exactly 4,887,509 instructions at each of 0, 7,755, 155,391 and 2,481,600 scalar globals. The four median elapsed times are 0.225, 0.195, 0.216 and 0.214 ms. Those tests still allocate and retain public numeric globals. This isolates the scan cost from relocation storage.

## Instance-owned relocation imports

Each of the three script linker paths resolves an immutable i32 relocation to a value and an import position. Wasmtime validates the position, import type and absence of a re-export, then builds the definitions in one stable allocation. The existing VMContext imports point to those definitions. There is no host-global entry, type registration or hash record for a relocation. Each cache hit creates new bindings for the destination Store from its own link state. The linker preserves the generated code, cache format, cache keys and address-canonicalization rules.

Many relocations are fresh memory offsets or function table slots on every link. Sharing values through a Store cache would need eviction and a lifetime rule for the definitions already imported by live code. The instance allocation follows that lifetime directly and preserves position-independent native code.

The definition array uses 16 bytes per binding plus one 16-byte owner slot per instance on x86-64. Instances with no relocations have an empty owner slot and no allocation. The live bound for a Store is 16 bytes times the sum of its live instances' private imports plus owner slots. Wasm validation caps globals at 1,000,000 per unit and the existing Wasmtime instance limit defaults to 10,000. The engine continues to apply existing source and embedding resource limits. Retiring an instance frees its exact array after deallocating its VMContext. The only retained relocation-related capacity from an extinct instance is the reusable instance slot itself. Public host globals remain Store-owned. They can be re-exported or imported by another instance, so their lifetime is independent of any unit.

On x86-64 the new temporary relocation vector uses 16 bytes per reserved position/value pair. It is dropped when linking returns. The VMContext import descriptors still use the existing 24 bytes each. The new root indices use four bytes per reference definition, with the host index vector owned by the Store and the guest index shared for the lifetime of its compiled Module.

The hidden Wasmtime entry point is `Instance::ferroscript_new_with_i32_imports(store, module, externs, constants)`, where `constants` is a slice of increasing `(usize, i32)` import positions and values. The retention census adds `host_reference_globals`, `reference_global_scan_candidates` and `private_i32_imports`. The existing Browser embedding calls for linking and retirement retain their signatures.

## Final measurements against d6b40792

After merging JSPI from main, both probe binaries were rebuilt. The final wide benchmark restores the three native modules and their link metadata from serialized artifacts in each binary's private cache. One Browser Store links the same three units per round with independent address bindings. The runtime cache is already warm. Measurements use CPU 2, one Cranelift worker and the same generational collector configuration.

| Wide eager round | i32 host globals, before → after | Host ref globals, both | Native instances, both | GC instructions, before → after | GC ms, before → after | RssAnon KiB, before → after |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 7,752 → 0 | 0 | 2 | 10,332,124 → 9,964,377 | 0.486 → 0.428 | 23,060 → 23,064 |
| 20 | 155,040 → 0 | 0 | 2 | 17,107,383 → 9,964,387 | 0.884 → 0.428 | 44,096 → 27,568 |
| 80 | 620,160 → 0 | 0 | 2 | 38,502,906 → 9,964,386 | 3.241 → 0.438 | 110,888 → 39,820 |
| 160 | 1,240,320 → 0 | 0 | 2 | 67,030,268 → 9,964,386 | 5.592 → 0.432 | 199,544 → 56,140 |
| 320 | 2,480,640 → 0 | 0 | 2 | 124,084,998 → 9,964,386 | 10.292 → 0.432 | 377,620 → 88,780 |

The wide live heap is 746,320 bytes throughout. RssAnon grows by 354,560 KiB before and by 65,716 KiB after. The branch uses 282.1 MiB less anonymous memory at round 320. The measurement also includes the Store’s linear-memory placement and shared runtime data. Module-realm retirement can save additional memory independently.

Set `FERROSCRIPT_LINK_PROBE_CACHE` to a private directory to measure an artifact restore. The first run compiles and writes the three module and link records. The second reads those records and disables recompilation for those sources. Cold medians below are five runs with fresh artifact directories and a warm Browser runtime. The first link includes resolving runtime import handles for the previously unseen units. The warm link is the median across the 320-round cache-hit run. Link instructions cover the Store thread only. Preparation counts cover the probe thread as it requests cold compilation or restores cached artifacts. Cache writes occur outside the measured preparation and link intervals.

| Path, instructions per three units | 24 relocations, before → after | 7,752 relocations, before → after |
| --- | ---: | ---: |
| Cache hit, restore and first link | 1,179,408 → 1,178,693 | 28,307,928 → 23,544,074 |
| Cache hit, warm link alone | 290,359 → 288,385 | 19,525,982 → 14,890,048 |
| Cold compile and first link | 5,798,112 → 5,794,288 | 183,323,193 → 178,597,925 |
| Cold run, first link alone | 577,420 → 576,812 | 20,586,798 → 15,839,665 |

Cold preparation medians were 5,219,568 → 5,219,129 instructions for the narrow units and 162,736,395 → 162,756,296 for the wide units. Warm restore counts from the cache-hit runs were 599,014 → 599,845 and 7,704,246 → 7,704,761 instructions respectively. The workload-linking changes are in `src/dynamic.rs`. Realm and module retirement registration is outside this change.

In five alternating 320-round repeats, the six-relocation interpreter-only units went from 161,975 to 159,927 median link instructions per round (median paired change −0.30%). Threshold 2 went from 177,869 to 177,356 (−0.27%). Both end at zero host globals on the branch, versus 1,920 on main. The zero-relocation positional compile-and-link control moved by +0.021% across five pairs (range −0.011% to +0.269%). The standalone scalar-only test at final main went from 4,908,753 collection instructions with no host globals to 119,062,367 with 2,481,600. The branch used 4,896,409 instructions at both counts and at the two intermediate samples.

The release CLIs ran 51 alternating pairs per workload on CPU 3 after two warm-up runs per binary and workload. The paired 95% intervals were −0.848% to −0.833% for empty and −0.059% to −0.054% for page. The tiered runs used the default threshold. The load averages at the start and end of the measurement sequence were 6.16/9.10/9.88 and 4.56/7.96/9.42.

| Presence workload | Median main instructions | Median branch instructions | Paired change |
| --- | ---: | ---: | ---: |
| Empty script | 21,165,571 | 20,987,616 | −0.838% |
| Warm page | 120,579,124 | 120,511,034 | −0.057% |

## Regression coverage

The regression in `units::tests::relocation_globals_retire_with_classic_script_units` executes 240 rounds each in native, interpreter-only and threshold-2 modes. It asserts a flat count of instances, relocation and host globals, global scan candidates and live bytes. The structural counts avoid wall-clock assumptions in the regression. The separate instruction probe verifies the cost slope. Threshold 2 also asserts that installed native tier-up code retires. The focused test took 19.95 seconds including Browser runtime startup. The cross-Store fixture loads a serialized native unit at different addresses and retains a JS closure while its same-realm neighbor retires. Two lower-level tests verify that private relocation imports reject re-exports and non-i32 types, and that both host and instance-owned reference globals survive GC.

## Checks

| Check | Result |
| --- | --- |
| `scripts/agent-cargo.sh test --test js_regressions` | 901 passed |
| `scripts/agent-cargo.sh test --lib` | 678 passed, 32 ignored |
| `scripts/agent-cargo.sh test --test cli` | 28 passed |
| Interpreter corpus at threshold 2, with encode checks | 1,802 cases passed; 9,616 tier-up compiles |
| Interpreter corpus at threshold infinity, with encode checks | 1,802 cases passed; zero tier-up compiles |
| `python3 scripts/agents.py check --path .` | Passed |
| Vendor replay from the pinned Wasmtime crate archive | 265 files verified, including 70 overlay files |
| `scripts/agent-cargo.sh check --lib --features wasmtime/coredump` | Passed |
| Release performance gate against d6b40792 | All 54 comparisons passed with the 5% score, 15% compile and 2% output-size budgets |

The gate's largest Zoo instruction increase was 0.012% on raytrace. Its largest score drop was 3.68% on splay. Wasm output sizes matched in all seven comparisons.
