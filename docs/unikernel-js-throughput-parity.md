# Unikernel JS throughput vs host `offscript run`

`JS_GRAPH_STRESS` (`crates/unikernel-vmm/tests/fixed_gc_heap.rs`) is an
allocation-heavy ES2025 script: an 8,192-node old-generation graph mutated
every round, binary-trees garbage, `copyWithin`/`splice`, `WeakMap` and
`FinalizationRegistry`. At `15456fc4b`, its in-script `elapsed_ms` was about
249 ms in the Ring-0 guest and 141–147 ms under host `offscript run`. That
measurement ran on a whole-program module with a 2 MiB initial GC heap, a
private lazily faulted 2 MiB Slot 3, and 2 MiB stage-1 pages
(`docs/unikernel-stage1-hugepages.md`).

Comparing the host configuration (`src/host.rs` `runtime_config` and
`configure_gc_heap`, `src/cli/mod.rs`) with the guest configuration
(`crates/unikernel/src/main.rs` `build_engine`, plus the three host-side
unikernel precompilers) showed four differences:

1. **GC heap policy.** Every host `Store` calls `configure_gc_heap`. That grows
   the heap to 3× the last live set (`set_gc_heap_growth_target(Some(33))`)
   instead of doubling it, and grows once the live set fills 40% of the heap
   (`set_gc_heap_target_utilization(40)`) instead of 50%. The guest `Store`
   kept Wasmtime's defaults.
2. **Inlining.** The host compiles with `compiler_inlining(Inlining::Yes)`. All
   four unikernel `Config`s left the default, `Inlining::No`.
3. **Initial GC heap.** `offscript run` starts at `CLI_INITIAL_HEAP` (16 MiB,
   with a 4 MiB nursery). The guest, `offscript serve` and the `L0` snapshot
   start at 2 MiB.
4. **Compilation mode.** `offscript run x.js` links a split `--link runtime`
   unit against the cached `runtime.cwasm`. The earlier guest measurement used
   a whole-program `offscript compile` module.

## What changed

- **Guest `Store` (`crates/unikernel/src/main.rs`).** `run_guest` calls
  `configure_gc_heap` (growth target 33%, target utilization 40%, the host's
  values) on its only `Store::new`. That one call covers both cold boot and
  `L0` boot. The policy is `Store` state, so the `L0` snapshot carries it to
  every `L0`/`L1`/`L2` restore without allocating anything.
  `FLAG_STOCK_GC_POLICY` (`ControlPage::flags` bit 8) keeps the stock policy,
  for A/B runs.
- **Inlining.** The guest `Engine` and all three host-side precompilers now set
  `compiler_inlining(Inlining::Yes)`:
  - `precompile_for_unikernel*` in `crates/unikernel-vmm/src/lib.rs`;
  - `precompile_for_unikernel` in `src/unikernel_vm.rs`;
  - `unikernel_precompile_engine` in `src/unikernel_dynamic.rs`.

  `Tunables::inlining` is part of the serialized compatibility check
  (`check_inlining`), so a module compiled with a different setting is refused
  at `Module::deserialize`. The dynamic `eval`/`Function` precompiler must
  therefore match too. On the guest the setting is only a tunable, since the
  guest has no compiler. `FLAG_NO_INLINING` (bit 7) boots the guest `Engine`
  with `Inlining::No`, and `precompile_for_unikernel_ab(.., inlining: false)`
  produces matching `.cwasm`s, for A/B runs on the same ELF.
- **Cache version.** `CACHE_FORMAT_VERSION` in `src/unikernel_vm.rs` went from
  3 to 4, so stale `~/.cache/offscript/unikernel` `L0` caches rebuild. A new
  guest ELF already changes `elf_sha256`, which also forces a rebuild.
- **Hugepage restores.** `WarmVm::restore_from_layers_with_hugepages`
  restores `L0` + unit with an explicit Slot 3 `HugepageMode`, so the ablation
  can measure `FullCompute2M` restores.
- **Initial heap unchanged.** The `L0` snapshot, `vm serve`, `density_bench`
  and one-shot `vm run` keep their initial GC heap sizes: 2 MiB, and 512 KiB
  for native TS. See "16 MiB initial heap" below.

## Ablation

`kvm_js_throughput_parity_ablation` (`fixed_gc_heap.rs`) runs every arm in
rotation and checks the output line on each run. Without `OFFSCRIPT_PARITY_ARMS`
it runs every arm; with it, only the listed arms. `OFFSCRIPT_PARITY_ROUNDS` sets
the number of rounds.

The configuration was the `test262` profile with `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`
on an AMD Ryzen 9 7950X running Linux 7.3 (load average about 1). Values are
medians of the in-script `elapsed_ms`.

"Slot 3 hwm" is the guest frame allocator's high-water mark: GC heap, malloc
and page tables. One-shot arms use `Slot3Backing::PRIVATE_2M_LAZY` (no dirty
log).

| Arm | Configuration | script ms | Δ vs previous | Slot 3 hwm |
|---|---|---:|---:|---:|
| 0 | baseline: whole module, `Inlining::No`, stock GC policy, 2 MiB | 253.6 | | 20,340 KiB |
| 1 | + GC policy 33%/40% | 272.5 | +7.4% | 16,060 KiB |
| 2 | + `Inlining::Yes` | 233.4 | −14.3% | 16,060 KiB |
| 1′ | arm 0 + `Inlining::Yes` only (stock GC policy) | 214.0 | −15.6% vs 0 | 20,340 KiB |
| 3 | + 16 MiB initial heap | 194.5 | −16.7% | 16,564 KiB |
| 3′ | arm 3 with stock GC policy | 194.5 | 0.0% vs 3 | 16,564 KiB |
| 4 | `L0` + split unit, 16 MiB, `FullCompute2M` | 221.8 | +14% vs 3 | 18,292 KiB |
| 4 | `L0` + split unit, 16 MiB, CoW `SharedSlot0Only` | 228.2 | | 18,292 KiB (14,276 KiB dirty) |
| 4 | `L0` + split unit, 2 MiB, `FullCompute2M` | 244.7 | | 17,384 KiB |
| 4 | `L0` + split unit, 2 MiB, CoW `SharedSlot0Only` (production `vm run x.js`) | 250.7 | | 17,384 KiB (15,512 KiB dirty) |
| ref | host `offscript run` (16 MiB default) | 141–145 | | |
| ref | host `offscript run --gc-heap-mib 2` | 156 | | |
| ref | host `offscript run graph.wasm` (whole module) | 136–143 | | |

Arms 0–3′ come from a focused 9-round run. Every arm's min–max range stayed
within 2% of its median except for a single outlier per arm. The `L0` and host
rows come from a full 7-round run in which arms 0–3 reproduced within ±5%.
Arm 0 on the new ELF (via `FLAG_NO_INLINING | FLAG_STOCK_GC_POLICY`) and on
the real `15456fc4b` ELF measured 248–251 ms in alternating runs, and the
earlier 249 ms reproduces.

Conclusions:

- **Inlining is the big lever: −14% to −16%.** Cranelift inlines the
  runtime's small property, scope and box helpers. Cost: `runtime.cwasm` grows
  from 11.55 MB to 16.42 MB (+42%), and its precompile time from 3.9 s to
  6.7 s (+72%, a one-time `vm prewarm` cost). Whole `graph.cwasm` grows from
  5.44 MB to 7.75 MB (1.9 s to 3.3 s). The split unit is 125,608 B.
  `runtime.cwasm` sits in the shared, read-only Slot 0 (one copy per host, 2 MiB
  THP), and `SLOT0_MAX_LEN` is 510 MiB. The `L0` snapshot is
  538,523 → 538,918 B zstd (+0.07%).
- **The GC policy is a space/time trade, not a speedup.** With a 2 MiB start,
  growing to 3× the live set (instead of doubling) cuts the Slot 3 peak by 21%
  (20.3 → 16.1 MiB) and costs 7–9% more time on this workload, because the
  heap grows in smaller steps and collects more often. With a 16 MiB start the
  heap never needs to grow far, and both policies give the same time and
  footprint. The host makes the same trade: `offscript run --gc-heap-mib 2`
  takes 156 ms against 141–145 ms at 16 MiB. The guest keeps the policy, for
  parity with every host `Store` and for density.
- **A 16 MiB initial heap is worth −17% on one-shot whole modules**, and −9%
  on `L0` + unit (244.7 → 221.8 ms). The `L0` snapshot is the same size at
  either heap size, because pages are committed lazily. The per-VM dirty
  footprint after this script is about the same (14.3 vs 15.5 MiB). It is not
  enabled by default: see below.
- **`L0` + split unit is 14% slower than the whole module in the guest**, but
  only 3% slower on the host (145 vs 140 ms). Calls from the unit into the
  runtime cannot be inlined. They cost more in the guest because guest code
  is decoder-bound (next section). CoW Slot 3 with a dirty log adds 3% over
  `FullCompute2M`.
- **`wasmtime` at `opt-level = 3`** (`[profile.test262.package.wasmtime]`)
  changed nothing measurable. In alternating o2/o3/o2/o3 runs of arms 2, 3
  and `L0`, every difference was within ±2% and the sign flipped between
  rounds. It grew RX `PT_LOAD` by 23 KiB (0x1e108f → 0x1e6b3f), so it was not
  kept.

## The remaining gap: no Op Cache in guest mode

After arms 1–3 the guest is still about 35% slower: 194.5 ms against 141–145 ms.
Host `perf stat` counters, guest-only (`:G`) against host userspace (`:u`),
both running the same whole-program module with a 16 MiB heap, per run:

| Counter | guest | host |
|---|---:|---:|
| cycles | 1,080 M | 750 M |
| retired ops (`ex_ret_ops`) | 3,263 M | 3,228 M |
| branches / mispredicts | 637 M / 0.21 M | 645 M / 0.20 M |
| L1D misses / dTLB misses / iTLB misses | 10.4 M / 46 K / 2.7 K | 10.4 M / 41 K / 4.1 K |
| ops from Op Cache (`de_src_op_disp.op_cache`) | **0** | 3,095 M |
| ops from decoders (`de_src_op_disp.decoder`) | 3,289 M | 117 M |
| Op Cache hits / accesses | **0 / 511 M** | 476 M / 496 M |
| dispatch slots lost to the front end | 2,943 M | 145 M |
| dispatch slots lost to the back end | 229 M | 958 M |

The guest runs the same work: equal retired ops, branches, cache and TLB
misses. But it never hits the Op Cache. Every op comes from the legacy x86
decoders, and IPC stays at about 3 (the decoders' limit) against 4.3–4.8 on
the host. Per-function sampling (`perf kvm --guest record`, guest RIPs
symbolized against the `.cwasm` and the ELF) shows the same profile as the
host: the scope lookups (`variablemap_get`, `fs_scope_read`,
`get_variable_slow`), `check`, `fs_new_literal` and `makeTree`, plus Ring-0
`collect_minor`/mark-compact at 18% of guest cycles (15% on the host). Every
function is uniformly slower, and decoder bandwidth accounts for the whole
remaining gap.

This is not specific to the unikernel. A 30-line raw-ioctl KVM guest
(64-bit, identity-mapped, one ALU loop of 10⁹ iterations, at CPL0 or CPL3)
also gets **0 Op Cache hits** in guest mode, while the same loop natively hits
100%. These did not change it:

- setting the guest `IA32_PAT` to all-WB;
- setting guest `MTRRdefType` to WB;
- CR0, CR4 and EFER, which are the usual long-mode values;
- debug registers and LBRs, which are not in use.

Follow-up root experiments on this host (Ryzen 9 7950X, Family 25 Model 97
Stepping 2, microcode `0xa60120a`, Linux 7.3.0) pinpointed the exact hardware
mechanism:

- Reloading `kvm_amd` with `gmet=0` (`kvm_amd.gmet = N`) had zero effect (`0`
  `de_src_op_disp.op_cache:G` hits).
- Sweeping every writable set bit across `MSR_ZEN4_BP_CFG` (`0xc001102e`),
  `MSR_AMD64_IC_CFG` (`0xc0011021`), `MSR_AMD64_DE_CFG` (`0xc0011029`, where
  bit 15 is sticky-locked by microcode), `IA32_SPEC_CTRL` (`0x48`), and
  `IA32_EFER.AIBRSE` (`0xc0000080`) confirmed that Zen 4's microcode
  unconditionally disables the 6.75K-uop Op Cache while `VMRUN` guest mode is
  active.
- Clearing `MSR_ZEN4_BP_CFG` bit 6 (`0x40`, AGESA's Loop-Buffer disable bit)
  woke Zen 4's architectural Loop Buffer inside `VMRUN`
  (`de_src_op_disp.loop_buffer:G = 8,999,264,974` of `9,000,394,815` ops on the
  mini guest), dropping KVM guest cycles from `3,003,109,784` to
  **`2,755,246,725` — within `0.0035%` of native host userspace
  (`2,755,149,187` cycles)**! Multi-function JS (`JS_GRAPH_STRESS`) exceeds the
  ~64-uop Loop Buffer (`172.8 M / 16.3 B = 1.05%` Loop-Buffer hits), so on Zen 4
  microcode `0xa60120a` it remains bounded by the 3-IPC legacy decoders, while
  CPUs that keep their decoded uop cache active in guest mode execute at 1:1
  native front-end width.

## Interactions with the fixed GC heap and stage-1 pages

- **Code size of the fixed layout.** Without inlining, the fixed GC heap
  layout is about size-neutral against the legacy layout (+0.14% on the JS
  app). With `Inlining::Yes` it is +2.22% (5,104,932 vs 4,994,218 B; 12,560
  `movabs` base materializations). Each inlined copy of a runtime helper
  materializes the base with its own 10-byte `movabs`, where the legacy layout
  loads it from `vmctx`. The codegen test now bounds the inlined case at 3%
  and keeps the 1% bound for `Inlining::No`. The fixed layout is still
  slightly faster: −0.97% `call_cycles` in the A/B run.
- **Fewer 2 MiB stage-1 promotions.** Under Wasmtime's stock policy, the GC
  heap doubles from 2 MiB, so every size is a 2 MiB multiple and stage-1
  promotion cut the faults from 4,166 to 78. Under Offscript's policy, each
  growth targets 3× the live set, and the last window of each step is only
  partly covered when it first faults. That window stays at 4 KiB, giving
  3,509 → 1,976 faults (confirmed by rerunning with `FLAG_STOCK_GC_POLICY`:
  78). Stage-1 page size was already within noise for this workload, at
  ≤0.6%. Rounding the growth target up to 2 MiB in the Wasmtime fork's
  `grow_gc_heap` would restore the 78 faults. That repository is shared with
  the host runtime, so the change is left as a follow-up.

## Validation

Every suite ran with `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1` after both changes:

- **Guest ELF** (built from `crates/unikernel`): 0 relocations. RX `PT_LOAD`
  is 0x1e108f (1.88 MiB), the same as at `15456fc4b`.
- **`--test fixed_gc_heap`: 9 passed.** This includes the new ablation, the
  codegen and stage-1 assertions described above, and the
  `kvm_stage1_2m_small_vm_footprint_unchanged` check.
- **`--lib` (unikernel-vmm): 16 passed.** Highlights:
  - `kvm_executes_real_offscript_native_typescript` (`examples/loop.ts`):
    dirty Slot 3 596 KiB, unchanged and under the 600 KiB limit.
  - `L0`: 681 pages, 526 KiB zstd.
  - `kvm_stage2_hugepages_slot0_and_cow_pss_invariant`: CoW Slot 3 after one
    JS request has `Private_Dirty` 256 KiB and `AnonHugePages` 0 KiB.
  - 300-VM CoW pool: idle PSS 76.8 KiB/VM, post-request PSS 277.7 KiB/VM.
- **`--test host_capabilities`: 5 passed.**
- **`--test wasi_and_apps`: 3 passed.**
- **`unikernel_vm::tests`: 8 passed.**
- **`unikernel_dynamic`: 5 passed.**

Neither change commits memory at idle. The GC policy only changes when the heap
grows. Inlining changes only code, which lives in the shared Slot 0 and in
Slot 1.

## 16 MiB initial heap

`offscript run` uses 16 MiB because CLI runs are single-tenant. Each `vm serve`
session and each density-pool VM keeps 2 MiB, as host `serve` does. Enabling
16 MiB for one-shot `vm run` would need either:

- a second `L0` cache for `.js` inputs, because the heap size is a checked
  `Tunable` and is fixed when the `L0` `Store` is created; or
- different sizes for `x.js` and its compiled `x.wasm`.

Prebuilt `.cwasm` inputs would also stop loading, because they are compiled
for a 2 MiB heap. The ablation above records the gain for whoever makes that
call.
