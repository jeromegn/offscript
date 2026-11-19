# Browser host entry

A resolved Wasmtime `Func` still has a dynamically checked calling convention. At the merged baseline 3,059 of the 5,037 instructions for a warmed host callback were in type lookup and argument checks. The body of the independently linked script function executed 15. A foreign callback has an additional cost. It must make the target realm visible through the same mutable globals that already-linked units and host imports use.

## Measurements

The baseline includes the per-instance export-handle change at `c6a12eb3b5` and the page global changes on this branch. Build and run the probe on Linux with a user-mode instruction counter. Run each executable in its own cache directory when comparing revisions.

```sh
FERROSCRIPT_AGENT_BUILD_MEMORY_MAX=20G scripts/agent-cargo.sh build --example host_entry
RAYON_NUM_THREADS=1 HOST_EVENT_ARGS=1 HOST_TIME=1 FERROSCRIPT_CACHE_DIR="$PWD/target/entry-cache" \
  timeout 400 taskset -c 9 target/test262/examples/host_entry
```

The probe starts a Browser Store, enables dynamic linking, initializes the page and links a classic script declaring a listener returning 7 in each of two realms. CPU 9 on a Ryzen 9 7950X, default runtime GC and configuration, 20,000 callbacks per sample, three user-mode PMU samples. Listener setup, compilation, instantiation, root acquisition for the stored function, and queue population are outside the counters. The counter includes the Rust caller, protected entry, guest work and return. Separate root scopes delimit reference results. For the generic callback the argument array is preallocated and reused. The import measurement includes a Rust call to a Wasm forwarding shim that calls Rust through an ordinary import and reads the exported i64. A page using `page_jobs` can provide arbitrary JS checkpoint code. The probe supplies `function __ferroJobs(){__fsDrain()}`.

| User-mode instructions per operation | Before | Existing API, portable realm copies | Existing API, prepared instance | Prepared operation |
|---|---:|---:|---:|---:|
| Enter child realm and restore | 8,616 | 7,384 | 5,817 | **1,841** |
| Call script, current realm, return 7 | 5,036 | 4,372 | 4,344 | **489** (i32), 769 (reference) |
| Call script, child realm, return 7 | 7,474 | 6,829 | 5,236 | **1,376** (i32), 1,656 (reference) |
| Empty checkpoint | 3,156 | 2,020 | 2,020 | **191** |
| Host import reads runtime global, including round trip | 1,797 | 880 | 880 | **880**, same entry |

The earlier per-instance handle study reported 8,683 / 5,045 / 3,267 / 1,796 for the same four operations. This probe's baseline is within 0.8% on the switch, callback and import, and 3.4% on the checkpoint. The two existing-API columns use the original cached exports. The portable column clears the optional transfer slot at setup. The prepared operation resolves typed entries once. The original callback hands back a JS reference, while the i32 result has an explicit conversion contract. Discarding the result costs 477 instructions in the current realm and 1,364 in the child. Entering and restoring the already active realm cost 6,409 before, 5,169 through the existing API and 1,186 through the prepared entries. A pre-resolved typed call to the original JS checkpoint costs 1,127 instructions, down from 1,822. A standalone protected scalar round trip through `page_heap_stats` fell from 987 to 275.

| One dispatch, total instructions | Current ×1 | Current ×5 | Current ×100 | Child ×1 | Child ×5 | Child ×100 |
|---|---:|---:|---:|---:|---:|---:|
| Before, separate cached host calls | 5,036 | 24,600 | 489,247 | 7,474 | 36,790 | 733,046 |
| Before, one host entry into a Wasm loop | 1,775 | 2,279 | 14,250 | 4,257 | 14,689 | 262,450 |
| After, same Wasm loop | 532 | 1,036 | 13,007 | 1,418 | 5,466 | 101,607 |
| After, one entry into the prepared listener list | **676** | **1,108** | **11,369** | **1,562** | **5,538** | **99,969** |
| After, same list with a rooted receiver and one rooted argument | 793 | 1,217 | 11,288 | 1,679 | 5,647 | 99,888 |

The Wasm loop repeats one argument-supplied function in both versions. The list stores individual rooted identities, so it can also dispatch distinct listeners. Each foreign invocation switches to the child and back, including each of the 100 callbacks. Five wall-time samples with measurement counters disabled during timing gave medians of 27.29 ns for the prepared i32 call in the current realm, 165.39 ns in the child, 14.11 µs for 100 foreign list entries, and 11.67 ns for the idle checkpoint. With portable field copies in the same executable, the child call took 195.16 ns and 100 foreign listeners took 17.14 µs. The foreign/current instruction ratio understates the memory traffic on the foreign path.

## Where the instructions went

Dynamic x86-64 instruction counts for one warmed operation at `7a899c544`, using the two marker addresses printed by `HOST_TRACE=<row>`, single stepping the benchmark thread and resolving addresses against its ELF and Wasmtime perf map. Each retired instruction is assigned to its innermost available native symbol. Inlined work is charged to its enclosing symbol. The one-instruction difference from the PMU rows comes from loop/marker boundaries.

| Instruction group | Enter child and restore | Call in current realm | Empty page_jobs | Host import reads i64 |
|---|---:|---:|---:|---:|
| Probe, caller and external library text | 145 | 137 | 131 | 37 |
| Export resolution, including the cache hit | 640 | 324 | 253 | 309 |
| Type registry, runtime argument and concrete-type checks | 3,693 | 3,059 | 1,457 | 523 |
| Host rooting, no-GC scopes and collector barriers | 343 | 349 | 114 | 150 |
| Protected entry and exit | 400 | 200 | 192 | 316 |
| Value conversion and ABI call driver | 859 | 776 | 123 | 119 |
| Wasm ABI trampolines | 62 | 36 | 31 | 54 |
| Other guest instructions | 205 | 133 | 852 | 15 |
| Save realm globals | 1,130 | 0 | 0 | 0 |
| Load realm globals | 1,038 | 0 | 0 | 0 |
| Listener body | 0 | 15 | 0 | 0 |
| Read host global value | 0 | 0 | 0 | 184 |
| Remaining host instructions | 102 | 8 | 4 | 91 |
| **Total** | **8,617** | **5,037** | **3,157** | **1,798** |

**Function call.** The first script instruction was at offset 4,212 in the dynamic trace. After the 15-instruction body, 810 instructions remained. The array-to-Wasm trampoline took 36. Inside the guest, `call_function` took 81 instructions and the zero-argument adapter took 52. They checked the ordinary function and its realm/strictness, selected the receiver, and entered the scalar body. No receiver boxing, argument-array allocation, thrown-value conversion or checkpoint ran. An observing sloppy callee can box a primitive or substitute its own global object. Proxies, bound functions and non-plain targets retain their general call protocol. A throw returns a Wasmtime error with the guest exception in the Store. The message/value conversion a host elects to do after that error is outside these success rows.

**Realm entry.** The probe enters by function identity, retains the previous realm in a Rust root scope, then restores it through a second export. `fs_realm_enter_probe` executed 69 instructions, `fs_get_function_realm` 84 and `fs_realm_restore` 52. The save and load totals above cover both legs. The same-realm guest test compares record identity and skips all field copies. A host that performs both crossings still pays to identify the realm, marshal the token and return it.

**Job drain.** The guest part included 145 instructions in `page_jobs`, 52 in the entry adapter, 51 in the JS hook, 110 in a binding miss, 96 in the global read, 63 and 134 in the scalar call frontends, 13 in the Promise built-in, 163 in `fs_promise_drain` and 25 in the abort poll. An empty queue checks legacy thenables, Promise jobs, finalization, rejected promises, Web tasks, abort/fetch and atomic waiters. A checkpoint may reset a consumed queue head, release an oversized ring, or release weakly kept values. These cases take the full drain.

**Host import.** The Wasm entry trampoline took 31 instructions, the forwarding shim 15 and the Wasm-to-host array trampoline 23. Rust resolved the existing export, constructed its public global type and read the i64. Relative to the scalar round-trip control, the incremental import-plus-read cost fell from 810 instructions to 605. This row exercises both directions of the boundary. The registered typed scalar import in the typed-bindings study measures just the opposite direction and has a different ABI.

**Ownership.** Wasmtime 50 supplies the checked `Func::call` argument/result vectors, lowered `ValRaw` slots, typed calling convention, LIFO roots, Store checks, stack-chain link, stack limit, trap TLS and unwinder, hooks and trampolines. In the 200-instruction protected part of the generic call, 90 instructions ran in trap capture, 32 in entry-context restoration, 38 in TLS get/set and 9 in stack-information setup. The compiler inlines some protected-entry code into the ABI driver. No per-callback epoch/fuel deadline was set. The host sets the Store deadline outside the interval. Enabled guest interruption checks remain in compiled code. The existing vendored compiler omits the epoch prologue only for functions proven bounded and non-collecting. The measured build has no active hook, injected interrupt, trap or pending exception.

Ferroscript's earlier Wasmtime patches supply the per-instance export-handle cache, tagged/GC reference support, tracing collectors and the optional typed-import ABI. This change reuses the dynamic call's validated signature, validates typed signatures at handle construction, avoids concrete subtype reconstruction for abstract parameters, skips no-GC scopes for strictly numeric lanes and uses the tracing collectors' root transfer semantics. DRC retains its barriers. Store ownership, root generations and concrete heap types are still checked. Scalar global reads dispatch on the module's storage type. The ordinary protected trampoline still establishes and restores the entry stack and can propagate hooks, traps, JS exceptions and nested entries. The Browser runtime supplies the guest call protocol, realm state, job queues and weak checkpoints. The Rust embedding API chooses the prepared entry and controls the job boundary.

In the generic callback trace, lowering the four `Val` arguments used 144 instructions in `Val::to_raw` and 88 in its lower-level implementation. The result used 55 in `Val::from_raw` and 56 in its lower-level implementation. The tracing heap's no-GC enter and leave methods took 30 each. Creating the LIFO index took 23 and the slow root-scope exit took 74. These are subsets of the table. The raw argument vector comes from reusable Store storage. At outermost entry the generic call traced 12 instructions from loading the Store through selecting, computing and publishing the stack limit (`call_impl_do_call` offsets 0x1e4 through 0x229). They read the stack pointer and subtract the configured allowance with saturation. The next 22 instructions linked the initial stack information and saved the old context, followed by five to pass arguments and call the trap catcher. Those 39 are inlined in the ABI driver row. A synchronous nested entry can reuse the established limit while linking its own stack state. The entry guard restores the previous FP, SP, PC, handler and stack chain even on a Wasmtime error. A guest JS exception goes through the guest's realm-restoring handlers. An uncatchable Wasmtime trap is reported as a host execution failure, under the same contract as the existing entry.

This build uses Cargo's repository `test262` *profile* (optimized host with debug assertions). The removed per-invocation debug signature checks contributed to the typed baseline in this build. A production Rust profile that already compiles them out starts from a different baseline. The per-instance cache, dynamic `Func` argument protocol, abstract/concrete reference distinction, realm transfer and checkpoint costs also matter with debug assertions disabled.

After preparation, the PMU recorded 489 instructions for the i32 call. The corresponding 492-step marker trace reached the first script instruction at step 330, executed 15 in the callee, and returned in 147 more. It included 229 in the inlined Rust caller and typed-entry machinery, 104 in the guest export including its inlined scalar frontend, 33 in the array trampoline, 32 restoring the entry context, and 18 validating the function root. The child trace reached the body at 855, ran 15, and returned in 509 steps, counting each string-copy instruction once. On x86 a debugger steps through repeated iterations of `rep movsb`; collapsing those repeated PCs gives 1,379 steps versus the PMU's 1,376 instructions. This same adjustment gives 1,842 versus 1,841 for the explicit switch. The idle trace was 192 steps, including 133 in `drain_jobs` with its inlined predicate and 20 reading the heap slice. It took no Wasm trampoline. The import trace was 882 steps, including 173 in the typed outer call, 119 in Wasmtime's host unwind machinery, 72 in the export map search and 60 in `Caller::get_cached_export`.

## Realm state

`src/realms.rs::classify` classifies the generated module. In the measured Browser runtime, 231 reference globals and five scalars belong to a realm. The scalars are `fs_global_slot_count`, `fs_global_property_hints`, `fs_typedarray_length_index`, `bp_eval_allowed` (i32) and `fs_global_lexical_filter` (i64). The running record and tag identify the realm. The global read-cache epoch changes whenever a target record is loaded. Configurations that mirror the active realm ID for typed host bindings update that mirror too.

Creation initializes the complete record. Subsequent exits save 111 fields that can be reassigned after initialization, including all five scalars. Entry loads all 236. The portable code generator emits individual typed field reads/writes, including required non-null checks and collector write barriers. There is no guest iterator over a Rust hash table. The identity, slot and linkage of each exported mutable global matter. An independently linked script or re-entrant host import can read one without passing through the realm switcher. A lazy per-field representation would have to change those consumers together, or prove what the entire dynamic callback including its host calls can observe. A prototype that special-cased 41 optional Web fields added 616 instructions per foreign callback.

**Contiguous transfer.** The linked Browser runtime groups the defined VM globals in the same order as its bank fields, with the saved subset first. Their public names and exported cell identities stay stable. Each Wasmtime global occupies 16 initialized bytes. The GC record now uses the same stride, with numeric padding and the original typed reference fields. A real switch copies 1,776 bytes out and 3,776 bytes in. On this x86-64 host, two `rep movsb` operations per leg beat individual guest barriered stores. A compact-layout prototype using AVX-512 gather/scatter reached 1,520 instructions but took 477 ns per child call. The final copy has no AVX-512 dependency.

Preparation validates the exact final GC type, mutability, nullable and non-nullable fields, padding, reference heap types, contiguous VM offsets and saved prefix. The Store-bound leaf checks the calling instance/module, live heap bounds and non-null target slots. It marks the outgoing reference range for the generational collector, borrows the current moving heap base for this transfer and returns before any re-entry or collection. Source and target must differ. The guest retains its epoch invalidation, running record, current tag and host mirror updates. The portable fallback handles an absent slot, incompatible layout, non-x86-64 engine, unsupported collector, fuel, a due epoch deadline, guest debugging or hooks. The original implementation also selected the portable path for every epoch-enabled Store. Target realm resolution, nested entry and normal JS exception restoration still follow the guest call protocol.

**Space.** On the default collector the bank grows from 968 to 3,792 bytes per materialized realm, an additional 2,824 bytes including alignment. It holds the same 231 references. The separately linked Browser runtime image grew from 2,128,011 to 2,141,216 Wasm bytes (+0.62%), the serialized native artifact from 14,846,288 to 14,880,344 bytes (+0.23%), and the manifest from 1,184,863 to 1,207,133 bytes. The prepared instance retains one transfer function and its validated layout. The plan occupies 56 bytes plus 96 bytes for 12 non-null field offsets on x86-64, excluding the host function/trampoline and module reference. No per-call snapshot is allocated. The Rust `PageEntry` occupies 768 bytes, including nine typed export handles and the optional idle predicate. The Rust `ListenerList` occupies 96 bytes with one owned root. Its guest array holds one four-byte reference per listener plus the array header. In the final probe, resolving the page entry and installing the bank once took 1,596,640 instructions (466 µs). Reusing it for roughly 352 current-realm i32 callbacks recovers that setup instruction cost relative to the original cached calls. Reference-returning calls add roots to the caller's scope. Integer and discarded results need no result root.

<details>
<summary>Generated field inventory for the measured Browser runtime</summary>

**Saved on exit and loaded on entry**

`bp_eval_allowed`, `bp_tt_dynamic_function`, `bp_tt_eval`, `bp_tt_function`, `fs_array_iteration_pins`, `fs_array_return_checked`, `fs_array_species_pins`, `fs_async_disposable_stack_constructor`, `fs_async_from_sync_prototype`, `fs_codec_result_shape`, `fs_codec_utf16_name`, `fs_codec_utf8_name`, `fs_console_counts`, `fs_console_times`, `fs_finalization_poll`, `fs_flatten_nodes`, `fs_flatten_offsets`, `fs_global_lexical_filter`, `fs_global_property_hints`, `fs_global_property_map`, `fs_global_property_table`, `fs_global_slot_count`, `fs_global_slot_table`, `fs_iterator_result_shape`, `fs_js_intrinsics`, `fs_literal_keys`, `fs_literal_shapes`, `fs_literal_strings`, `fs_map_size_getter`, `fs_match_array_shape`, `fs_module_pending_key`, `fs_name_lookup_offsets`, `fs_name_lookup_strings`, `fs_promise_constructor_cell`, `fs_promise_shim_constructor`, `fs_promise_species_accessor`, `fs_promise_species_cell`, `fs_promise_species_entry`, `fs_promise_species_getter`, `fs_promise_then_cell`, `fs_promise_then_function`, `fs_promise_then_slow`, `fs_set_has_function`, `fs_set_prototype`, `fs_set_size_getter`, `fs_set_values_function`, `fs_shape_names`, `fs_templates`, `fs_temporal_prototypes`, `fs_tier0_completion`, `fs_tier0_eval_new_target`, `fs_tier0_eval_scope`, `fs_tier0_eval_this`, `fs_tier0_eval_var_scope`, `fs_tier0_tail_args`, `fs_tier0_tail_this`, `fs_typedarray_length_accessor`, `fs_typedarray_length_cell`, `fs_typedarray_length_index`, `fs_typedarray_length_map`, `fs_typedarray_length_pinned_getter`, `fs_typedarray_length_shape`, `fs_typedarray_species_pins`, `fs_typeof_names`, `fs_web_abort_controller_ctor`, `fs_web_abort_controller_proto`, `fs_web_abort_event_type`, `fs_web_abort_signal_ctor`, `fs_web_abort_signal_proto`, `fs_web_asm_realm_state`, `fs_web_crypto_brand`, `fs_web_crypto_classes`, `fs_web_crypto_dispatch`, `fs_web_crypto_initializer`, `fs_web_crypto_subtle`, `fs_web_crypto_value`, `fs_web_evt_custom_ctor`, `fs_web_evt_custom_proto`, `fs_web_evt_event_ctor`, `fs_web_evt_event_proto`, `fs_web_evt_scope0`, `fs_web_evt_scope1`, `fs_web_evt_scope2`, `fs_web_evt_target_ctor`, `fs_web_evt_target_proto`, `fs_web_evt_trusted_property`, `fs_web_exc_constructor_value`, `fs_web_exc_prototype`, `fs_web_pat_ctor`, `fs_web_pat_ident_continue`, `fs_web_pat_ident_start`, `fs_web_pat_proto`, `fs_web_streams_body`, `fs_web_streams_codec_options`, `fs_web_streams_constructors`, `fs_web_streams_dispatch`, `fs_web_streams_fetch_body`, `fs_web_streams_fetch_cancel`, `fs_web_streams_fetch_read`, `fs_web_streams_fetch_tee`, `fs_web_streams_initializer`, `fs_web_streams_prototypes`, `fs_web_url_ctor`, `fs_web_url_iterator_proto`, `fs_web_url_params_ctor`, `fs_web_url_params_proto`, `fs_web_url_proto`, `global_async_disposable_stack_prototype`, `global_scope`, `global_this`, `promise_prototype`.

**Initialized at creation and loaded on entry**

`async_function_prototype`, `async_generator_function_prototype`, `async_generator_prototype`, `async_iterator_prototype`, `fs_aggregate_error_constructor`, `fs_aggregate_error_prototype`, `fs_array_constructor`, `fs_array_species_getter`, `fs_arraybuffer_constructor`, `fs_bigint64array_constructor`, `fs_biguint64array_constructor`, `fs_boolean_constructor`, `fs_builtin_apply`, `fs_codec_decoder_intrinsic`, `fs_codec_decoder_prototype`, `fs_codec_encoder_intrinsic`, `fs_codec_encoder_prototype`, `fs_console_log`, `fs_console_object`, `fs_dataview_constructor`, `fs_disposable_stack_constructor`, `fs_error_cause_key`, `fs_error_constructor`, `fs_error_prototype`, `fs_eval_error_constructor`, `fs_eval_error_prototype`, `fs_float16array_constructor`, `fs_float32array_constructor`, `fs_float64array_constructor`, `fs_function_constructor`, `fs_function_has_instance`, `fs_int16array_constructor`, `fs_int32array_constructor`, `fs_int8array_constructor`, `fs_intrinsic_eval`, `fs_number_constructor`, `fs_object_constructor`, `fs_promise_constructor`, `fs_proxy_constructor`, `fs_range_error_constructor`, `fs_range_error_prototype`, `fs_reference_error_constructor`, `fs_reference_error_prototype`, `fs_regexp_constructor`, `fs_regexp_constructor_cell`, `fs_regexp_exec`, `fs_regexp_pinned_cells`, `fs_regexp_pinned_getters`, `fs_regexp_pinned_indices`, `fs_regexp_pinned_values`, `fs_regexp_prototype`, `fs_regexp_string_iterator_prototype`, `fs_regexp_symbol_cells`, `fs_regexp_symbol_entries`, `fs_regexp_symbol_getters`, `fs_regexp_symbol_indices`, `fs_regexp_symbol_maps`, `fs_regexp_symbol_values`, `fs_shared_detached`, `fs_shared_detached_growable`, `fs_sharedarraybuffer_constructor`, `fs_string_constructor`, `fs_suppressed_error_constructor`, `fs_suppressed_error_prototype`, `fs_symbol_description_getter`, `fs_syntax_error_constructor`, `fs_syntax_error_prototype`, `fs_throw_type_error_accessor`, `fs_throw_type_error_function`, `fs_type_error_constructor`, `fs_type_error_prototype`, `fs_typedarray_constructor`, `fs_typedarray_length_getter`, `fs_typedarray_species_getter`, `fs_uint16array_constructor`, `fs_uint32array_constructor`, `fs_uint8array_constructor`, `fs_uint8clampedarray_constructor`, `fs_uri_error_constructor`, `fs_uri_error_prototype`, `fs_view_getters`, `fs_view_pins`, `generator_function_prototype`, `generator_prototype`, `global_array_iterator_next`, `global_array_iterator_prototype`, `global_array_prototype`, `global_array_values`, `global_arraybuffer_prototype`, `global_async_function_constructor`, `global_async_generator_constructor`, `global_bigint64array_prototype`, `global_bigint_prototype`, `global_biguint64array_prototype`, `global_boolean_prototype`, `global_dataview_prototype`, `global_disposable_stack_prototype`, `global_float16array_prototype`, `global_float32array_prototype`, `global_float64array_prototype`, `global_function_prototype`, `global_generator_constructor`, `global_int16array_prototype`, `global_int32array_prototype`, `global_int8array_prototype`, `global_iterator_constructor`, `global_iterator_constructor_key`, `global_iterator_helper_prototype`, `global_iterator_prototype`, `global_map_iterator_next`, `global_map_iterator_prototype`, `global_number_prototype`, `global_object_prototype`, `global_set_iterator_next`, `global_set_iterator_prototype`, `global_sharedarraybuffer_prototype`, `global_string_iterator_prototype`, `global_string_prototype`, `global_symbol_prototype`, `global_typedarray_prototype`, `global_uint16array_prototype`, `global_uint32array_prototype`, `global_uint8array_prototype`, `global_uint8clampedarray_prototype`, `global_wrap_for_valid_iterator_prototype`.

</details>

## Embedder API

`PageEntry` and `ListenerList` are exported from `ferroscript::embedding`. In the signatures below, `S` denotes `impl wasmtime::AsContextMut`, `F` denotes `Rooted<AnyRef>`, `V` denotes `Option<F>`, and `Result` is Wasmtime's result.

```text
PageEntry::new(store: S, runtime: Instance) -> Result<PageEntry>
PageEntry::enter_realm(&self, store: S, probe: F) -> Result<V>
PageEntry::restore_realm(&self, store: S, previous: V) -> Result<()>
PageEntry::call(&self, store: S, function: F, receiver: V, arg: Option<V>) -> Result<V>
PageEntry::call_i32(&self, store: S, function: F) -> Result<i32>
PageEntry::notify(&self, store: S, function: F) -> Result<()>
PageEntry::listeners(&self, store: S, functions: &[F]) -> Result<ListenerList>
ListenerList::dispatch(&self, store: S, receiver: V, arg: Option<V>) -> Result<()>
PageEntry::drain_jobs(&self, store: S) -> Result<()>
```

Construct one `PageEntry` per Browser runtime instance. Hold listener identities in host roots. Use `notify` for a zero-argument callback whose result is discarded, `call_i32` for a zero-argument callback whose result should undergo ECMAScript ToInt32, and `call` to pass a receiver/argument or retain the reference result. `None` is zero arguments and `Some(None)` passes one undefined argument. The unoptimized Browser runtime uses its existing zero- or one-element JSArgs convention for the same API. Hosts passing more arguments can call the existing JSArgs entry. End the caller's root scope when the returned references are no longer needed. Manual entry returns a rooted token that must remain live until restoration. The callback operations enter and restore the callee's realm themselves.

Prepare a list at registration or when a listener snapshot changes. Each dispatch runs its members in order inside one host entry and restores the caller's realm after each member. A thrown JS exception stops delivery and is available through `Store::take_pending_exception`. An embedder requiring per-listener removal checks, immediate-propagation flags or report-and-continue behavior should perform those checks between individual calls or in its own guest dispatcher. The list API runs a fixed ordered slice. Preparation allocates one guest reference array, uses one owned host root for the snapshot and fills it at setup, using one allocation entry and one setter entry per listener. Dropping the list releases the root. Dispatch doesn't build the list again.

Use `drain_jobs` at an engine microtask/WeakRef checkpoint. Hosts with application logic in `__ferroJobs` continue to call `page_jobs`, which runs that hook and preserves its status/exception-reporting contract. The direct API propagates a JS exception. It can omit Wasm entry only at an outer boundary in a supported tracing Store with the expected queue layout and no observable work, due epoch deadline, fuel metering, guest debugger or call hooks. The predicate reads the live producer globals, the thenables length and slots, and the collector's weak checkpoint state. It retains indices for that instance and no moving heap pointer. An unknown layout, non-empty queue, nested call, pending weak checkpoint fuel metering or an expired epoch deadline enters Wasm. For example, the Web fetch watch serial is monotonic. After a fetch installs a watch, the engine polls its producer even when the Promise queue itself has emptied. The 191-instruction figure applies to a fully idle set of producers.

## Zoo gate and checks

The gate used the requested `main-b86a1003-ferroscript` reference, five score samples and two user-mode instruction samples on its reserved CPUs. All 54 checks passed.

| Zoo workload | Score before → after | Score change | Runtime instruction change | Wasm byte change | Compile time change |
|---|---:|---:|---:|---:|---:|
| RayTrace | 6,332 → 6,307 | -0.39% | +0.006% | +806 | +1.79% |
| Richards | 3,389 → 3,297 | -2.71% | -0.003% | +813 | +2.13% |
| NavierStokes | 7,235 → 7,275 | +0.55% | +0.002% | +704 | +1.27% |
| DeltaBlue | 3,349 → 3,346 | -0.09% | -0.005% | +737 | +2.24% |
| Splay | 6,016 → 5,927 | -1.48% | +0.001% | +641 | -2.08% |
| Crypto | 3,747 → 3,597 | -4.00% | -0.008% | -133 | +4.51% |

The JavaScript regressions passed 908/908 and the CLI tests passed 29/29. The full library run passed 710 tests and found one failure in the unoptimized Browser runtime, which has no scalar-call helper. The fix selects the existing JSArgs entry when generating that runtime. The previously failing linked-name test, the new unoptimized callback regression, the epoch/fuel checkpoint test and the collecting, re-entrant callback test then passed together. The latter also checks JS exception identity, restoration of the previous realm, stop-on-throw ordering, explicit undefined, call depth and the microtask budget.

The interpreter corpus passed 1,816/1,816 cases with each threshold and encode checking enabled. Threshold 2 saw 132,396 interpreter entries and 9,672 compilations. The infinite threshold saw 26,807,829 entries and zero compilations.

The Wasmtime 50.0.0 archive and patch hashes matched. Reapplying the recorded patch with zero fuzz verified all 254 pristine hashes and 76 patched hashes. All 268 resulting files matched the vendored tree. The agents path check passed. After the unoptimized-runtime fix the default Browser Wasm was byte-identical to the profiled image, and the final measurement reproduced all 35 instruction rows to the nearest instruction.

## PageEntry with an epoch deadline

A live epoch deadline now allows the same two bounded operations as an unbudgeted Store. An expired deadline selects the original Wasm path. The embedder keeps its existing `Config::epoch_interruption(true)`, Store callback and turn deadline. It prepares one `PageEntry` per Browser instance and can use it in every realm that instance owns.

| Condition | Realm-bank transfer | Idle-job decision | Observable contract |
|---|---|---|---|
| Epoch interruption | Compare the engine clock with this Store's deadline before touching either bank. Return zero from the private transfer hook when due. | Check the deadline after the last producer/weak-state check, immediately before returning “idle”. A due deadline selects `page_drain_jobs`. | Compiled Wasm checks at interruptible function entries and loop headers. Skipping a due checkpoint could lose an extension, trap or configured yield. The stock slow path runs the callback with the active Store and guest stack. |
| Fuel | Portable field operations. | Wasm drain, including when idle. | Wasmtime charges executed blocks and handles exhaustion at its checkpoints. A skipped debit would leave extra fuel; charging the total up front could move a trap or yield across guest state changes. |
| Guest debugging | Portable field operations. | Wasm drain. | The debugger can observe guest frames, instruction locations and breakpoints in the original code. A native copy or a successful host-side idle decision has no such frame. |
| Active call hooks or protection-key transitions | Installation declines. If hooks are attached later, the installed scalar trampoline runs the protected hook protocol, declines the copy and lets Wasm transfer the fields. | Checked at use. Run the real host-to-Wasm entry and return. | Hook order, hook errors and memory protection at crossings are observable. The bulk leaf cannot hold unrooted moving references across a hook. Hooks attached after installation can also see that private host call. |

A bank hit saves the mutable prefix and loads the incoming bank under an exclusive Store borrow. There is no allocation, guest call or unbounded loop between the deadline check and the end of the copy. The idle predicate reads the already-bound VMContext offsets and the five legacy thenables, and checks the collector. A tick racing the final decision is delivered at the next applicable guest checkpoint. A nonempty primary queue goes directly to the Wasm drain. Unsupported collectors/layouts retain the portable paths; the bank also requires x86-64. Idle checks still decline at nested or unsuitable synchronous entries.

The leaves never implement `UpdateDeadline` themselves. A due bank returns to the exact guest save/load sequence. In a small transfer test, a compiler-proven bounded, non-collecting Wasm copy could finish without invoking the deadline callback. With a real loop checkpoint in the copy the same tick reached the callback before the first write. Calling the callback directly from Rust would change the first case. The real drain has interruptible guest code even with an empty queue. A callback that returns `Continue(delta)` updates the deadline and allows work to continue. A Wasmtime interrupt aborts its activation. Guest JS exception handlers and host re-entry keep their existing behavior. A host recovering a realm after an uncatchable trap can rearm and restore its saved realm token.

### Paired instruction measurements

Same harness on `9be0ce70` and the changed library, independently linked Browser runtime, mark-compact collector, CPU 9. Set `HOST_EPOCH=1` to enable interruption, set a deadline one tick ahead and register a callback returning `Continue(1)`. The engine clock stays live and below the deadline for these measurements. Use distinct runtime caches for the two configurations. `HOST_JOB_ROW=1 HOST_SETUP=1` adds the one-job and setup rows. Steady-state entries use three user-mode PMU samples. The one-job row is the median of 1,000 individually counted drains after enqueueing one zero-argument listener, with counter-read overhead subtracted. Each child listener switches there and back.

| User instructions | Before, no budget | After, no budget | Before, epoch | After, epoch |
|---|---:|---:|---:|---:|
| Prepared i32, active realm | 489 | 489 | 531 | 531 |
| Prepared i32, child and back | 1,376 | 1,388 | 3,135 | 1,529 |
| List of 100, active realm | 11,369 | 11,369 | 15,181 | 15,181 |
| List of 100, child and back per listener | 99,969 | 101,169 | 275,481 | 114,881 |
| Empty job checkpoint | 191 | 208 | 554 | 227 |
| Drain one queued listener | 885 | 871 | 975 | 1,008 |
| Separate enter/restore, child | 1,890 | 1,902 | 3,654 | 2,038 |
| First PageEntry, first Store of Module | 1,631,540 | 914,993 | 38,803 | 915,507 |
| First PageEntry, another Store of same Module | 1,627,948 | 54,159 | 29,961 | 48,396 |
| Additional PageEntry preparation per child realm | 0 | 0 | 0 | 0 |
| Create the child JS realm itself, before PageEntry | 3,638,140 | 3,639,245 | 4,213,114 | 4,212,324 |

The extra 33 instructions on a budgeted **nonempty** drain buy an opportunity to skip the boundary when empty. Before this change the budgeted Store entered Wasm unconditionally. The after/before differences at idle and on a foreign call include the native deadline check, including its disabled-config branch in the unbudgeted executable. The separate enter/restore probe holds a scoped host root across two entries; `call_i32` uses one entry.

### Dynamic breakdown

These counts come from single-stepping one warmed operation bracketed by `HOST_TRACE=<row>`, matching native addresses against the ELF symbols and Wasmtime perf map. Each column accounts for every executed instruction between the markers. A repeated string copy counts as one architectural instruction; the round-seven byte counts below give its memory work. Markers and loop boundaries differ from the PMU by one to three instructions. Values are **budgeted before → budgeted after**. “Rust entry” includes inlined typed lowering, protected entry and the idle predicate in the enclosing PageEntry/list method. “Other host” includes separately compiled deadline accesses, measurement markers and remaining Rust helpers.

| Instruction owner | i32 current | i32 child | 100 current | 100 child | Empty | One job |
|---|---:|---:|---:|---:|---:|---:|
| Rust entry method | 229 → 229 | 229 → 229 | 286 → 286 | 286 → 286 | 180 → 134 | 180 → 207 |
| Separate protected-entry and GC/root functions | 86 → 86 | 86 → 86 | 167 → 167 | 167 → 167 | 51 → 28 | 51 → 53 |
| Guest ABI trampolines | 33 → 33 | 33 → 87 | 33 → 33 | 33 → 5,433 | 26 → 0 | 26 → 26 |
| Guest caller, dispatch and argument adapters | 127 → 127 | 266 → 266 | 11,274 → 11,274 | 25,074 → 25,074 | 0 → 0 | 59 → 59 |
| Guest realm selection and call protocol | 0 → 0 | 213 → 265 | 0 → 0 | 21,300 → 26,500 | 0 → 0 | 0 → 0 |
| Guest save/load fields | 0 → 0 | 2,252 → 0 | 0 → 0 | 225,200 → 0 | 0 → 0 | 0 → 0 |
| Native bank adapter, validation, barrier and copy | 0 → 0 | 0 → 484 | 0 → 0 | 0 → 48,400 | 0 → 0 | 0 → 0 |
| Guest job queues and producer polls | 0 → 0 | 0 → 0 | 0 → 0 | 0 → 0 | 283 → 0 | 613 → 613 |
| Linked listener body | 34 → 34 | 34 → 34 | 3,400 → 3,400 | 3,400 → 3,400 | 0 → 0 | 34 → 34 |
| Other host | 25 → 25 | 25 → 81 | 23 → 23 | 23 → 5,623 | 15 → 66 | 15 → 19 |
| **Total** | **534 → 534** | **3,138 → 1,532** | **15,183 → 15,183** | **275,483 → 114,883** | **555 → 228** | **978 → 1,011** |

**Cost of keeping the deadline.** The next table compares the changed binary with interruption off and on. Dynamic guest polls count executed unsigned clock/deadline comparisons and their conditional branches, following the cold edge through either a deadline reload or a call to `wasmtime_builtin_new_epoch`. The load column counts their local input loads from VMContext, clock or Store context. Cached loop deadlines can be register-resident or spilled. “Guest delta” includes the entire measured change to generated code, including additional stack frames, moves and register spills. The explicit polls and loads are subsets. “Host delta” is the separately measured increase outside guest code and trampolines when the native deadline test is active.

| Changed binary | Guest polls | Compare + branch instructions | Input loads | Guest delta | Host delta | Total budget cost |
|---|---:|---:|---:|---:|---:|---:|
| i32 current | 4 | 8 | 14 | 42 | 0 | 42 |
| i32 child | 12 | 24 | 34 | 115 | 26 | 141 |
| 100 current | 401 | 802 | 1,104 | 3,812 | 0 | 3,812 |
| 100 child | 1,201 | 2,402 | 3,104 | 11,112 | 2,600 | 13,712 |
| Empty | 0 | 0 | 0 | 0 | 19 | 19 |
| One job | 25 | 50 | 54 | 137 | 0 | 137 |

For one local call the linked listener goes from 15 to 34 guest instructions and its caller from 104 to 127. The Rust entry, GC work and ABI trampoline are identical. In the 100-local dispatch, 3,812 additional instructions execute entirely in those two guest functions (1,900 in listeners, 1,912 in dispatch). Charging only the comparisons, branches and input loads would leave **1,906** extra instructions, 16.8% of the no-budget dispatch. With the full measured cost of generating interruptible code included, the host-entry rows all land within 10% of their original unbudgeted figures plus budget overhead. The tighter target that counts only explicit polls is still missed for the large local list. For the child call, 13 instructions per bank crossing are the enabled native epoch test. For the idle case, the extra 19 comprise three instructions in `Engine::current_epoch`, two in `get_epoch_deadline` and fourteen in the enclosing deadline helper. No callback or fuel refill runs on any of these success paths.

### Preparation, memory and fuel

The round-seven Browser artifact exports **242 lanes, 117 writable on exit**. A real switch copies 1,872 bytes out and 3,872 bytes in. The earlier 236-lane inventory describes the host-entry round's runtime image. This change adds no guest fields, producer globals or per-realm allocation. The source/destination heap base is reacquired on each transfer. Collector barriers precede mutation. No raw heap address survives a call, tick, collection or Store boundary.

The first use validates the final concrete bank type, the two operands, global/field type and nullability, padding, source prefix and contiguity of all defined-global offsets. It compares the engine's canonical type descriptors and reuses the name buffer. The compiled `Module` now owns the immutable result in a once-initialized cell, including an unsupported-layout result. On x86-64 the cell is a pointer-sized optional Arc plus initialization state/alignment. A successful proof retains one shared plan (56 bytes plus a machine word per checked non-null lane), its registered signature and Arc header. A Store still checks the mutable hook slot and binds its own host function to its own instance. Module sharing reuses offsets; it never shares a Store, root, global handle or heap pointer. Dropping the Module and its last user releases the shared data. The public PageEntry and ListenerList are still 768 and 96 bytes here.

| Single-stepped Store preparation, epoch enabled | Before, shared Module | After, shared Module | After, first proof |
|---|---:|---:|---:|
| Export resolution, including packed name pool | 8,550 | 26,992 | 604,360 |
| Concrete signatures and type registry | 10,983 | 12,536 | 14,439 |
| Bank validation/adapter functions | 0 | 13 | 75,645 |
| GC/root functions | 848 | 860 | 860 |
| PageEntry constructor | 373 | 373 | 373 |
| Remaining Rust, allocation, library text and markers | 9,833 | 15,116 | 211,214 |
| **Total** | **30,587** | **55,890** | **906,891** |

Store setup **exceeds 10,000**. Even the previous nine typed exports alone required repeated name resolution and signature checks. Now the Store also resolves the job producers and the thenables layout and installs a Store-bound transfer function. These eliminate repeated work on every child entry and empty checkpoint. First-proof lookup includes 300,614 instructions in packed-string access and 205,835 in name search alone. In separate PMU brackets on another budgeted Store with the same compiled Module, bank installation took 4,500 instructions and the remaining PageEntry resolution took 44,862 (including checking the already-installed slot). Setup counts vary more than steady-state counts with the Store, name table and allocator state. The first-Store PMU bracket also includes a compatibility probe for the public listener export. Relative to the previous budgeted API, the extra shared-Module setup pays back after about **12 child calls** or **57 empty drains**. A host recompiling the whole Browser Module for every Store pays the first proof each time. Sharing the compiled Module matters. Further setup reductions would require reusing verified export indices, producer offsets and typed signature metadata across instances while continuing to construct Store-owned handles.

Fuel remains on Wasm. With `HOST_FUEL=1`, subtracting `Store::get_fuel` around the individual portable operations gave 114/24 fuel for current-realm enter/restore and 1,231/1,141 for child enter/restore; empty drain cost 150 and one queued listener cost 490. These are fuel units for this particular generated module and path. For a fixed module a true-idle result can be recognized, but the charge still depends on the emitted checkpoint and its metering blocks. Bank shapes and generated paths vary with the runtime. Exhaustion can trap or yield before later writes. Exact support would require a validated, compiler-derived charge and a preflight that selects Wasm whenever any intervening depletion checkpoint could fire, including async refills. The clock guard reads a deadline; it never consumes fuel on behalf of the guest.

### Deadline and collector checks

Two tests in the existing realms module exercise copying, mark-compact and generational collection. The Browser test runs a local i32 listener, a foreign listener, 100 foreign listeners, an idle drain and a pending microtask against a forced portable transfer/drain. It expires deadlines before entry, inside real script using a host import, and immediately after return. The idle predicate has no guest midpoint; an external ticker races bounded decisions and the first crossing starting after expiry must trap. Store preparation also races a tick and leaves delivery to the next actual crossing. Both callback extension and `Trap::Interrupt` are checked, including the active realm after unwind. At each boundary the test compares every exported bank value on fast and portable switches, by value or rooted object identity, with a moving collection between legs. A separate small module ticks after caller entry and immediately before the private transfer hook, verifies the portable path on expiry, and takes the native path again after rearming. These tests reuse the same compiled Module in independent Stores. No embedder API or serialized guest-module change is required. An independently vendored Wasmtime needs the updated cumulative patch and its new provenance entry.

### Round-seven landing checks

The JavaScript suite passed all 911 regressions, the library passed 717 tests (42 ignored) and the CLI passed all 29. Each encode-checked interpreter corpus run passed 1,822 cases. Threshold 2 counted 132,540 interpreter entries and 9,748 compilations. The infinite threshold counted 26,809,759 entries and zero compilations. The agents path check passed. Vendor replay checked the archive and patch hashes, verified 254 pristine and 76 patched hashes, and matched all 268 resulting files to the tree.

The single Zoo gate against `cand-9be0ce70-ferroscript` passed 51 of 54 checks. Three wall-clock scores failed the 5% threshold. All six Wasm hashes matched; all six fixed-work instruction changes were below 0.01% in magnitude. The gate uses the best of five score samples.

| Workload | Gate best, reference → candidate | Score change | Fixed-work instructions | Compile time |
|---|---:|---:|---:|---:|
| RayTrace | 3,887 → 4,189 | +7.77% | -0.0025% | +3.72% |
| Richards | 2,053 → 2,566 | +24.99% | +0.0026% | -0.63% |
| NavierStokes | 4,720 → 3,809 | -19.30% | -0.0030% | +1.71% |
| DeltaBlue | 2,127 → 2,015 | -5.27% | -0.0044% | +2.72% |
| Splay | 3,473 → 3,152 | -9.24% | +0.0030% | -0.51% |
| Crypto | 1,927 → 2,312 | +19.98% | +0.0090% | -4.33% |

A targeted replay used the same three scored Wasm files, one process at a time on CPU 9, distinct warmed caches and six alternating-order pairs. Median reference → candidate scores were 6,612 → 6,641.5 for NavierStokes (+0.45%), 3,074.5 → 3,070 for DeltaBlue (−0.15%), and 5,309 → 5,331 for Splay (+0.41%). The independently produced serialized native images also matched byte-for-byte for each of the three. These standalone programs never construct a Browser PageEntry. The paired results support host timing variation as the explanation. The official gate result remains three misses.
