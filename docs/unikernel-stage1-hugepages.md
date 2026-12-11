# Unikernel 2 MiB stage-1 pages for the Wasm heap

The Ring-0 guest demand-commits the Wasmtime GC heap (`0x0100_0000_0000`) and
Wasm linear memories (the `0x0102_0000_0000..` arena) on a non-present `#PF`
(`crates/unikernel/src/vm_traps.rs`). Before this change, every such fault
mapped one 4 KiB stage-1 PTE. That held even when the host backed Slot 3 with
2 MiB THPs, and the combined GVA→HPA TLB entry is never larger than the smaller
of the two stages. `JS_GRAPH_STRESS` (`crates/unikernel-vmm/tests/fixed_gc_heap.rs`,
an 18.7 MiB object-graph and binary-trees GC stress) took 4,166 demand faults.

The guest now maps a fault with one 2 MiB stage-1 PDE (`PTE_PS`) when all of the
following hold:

1. `FLAG_DISABLE_STAGE1_2M` (`ControlPage::flags`, latched at boot and on `L0`
   wake) is clear;
2. the address is at or above the fixed GC heap base `0x0100_0000_0000`. The
   card table at `0x8000_0000` touches only a few 4 KiB pages, so it always
   stays 4 KiB;
3. one coalesced VMA (`VmaTable::lookup_span`) covers the whole 2 MiB window and
   is writable and not executable. This excludes a 512 KiB GC heap, small
   linear memories, partially covered head and tail windows, and code buffers;
4. the PDE is empty, so no 4 KiB page table exists for the window yet;
5. a 2 MiB-aligned Slot 3 frame is available and at least 2 MiB of Slot 3
   would remain. Otherwise the fault takes the 4 KiB path as before.

`SLOT3_GPA` is 2 MiB-aligned, and so is every host mapping of Slot 3, so a
2 MiB-aligned guest frame is also 2 MiB-aligned in host virtual memory. When the
host backs it with a THP and Slot 3 has no dirty log, KVM installs a 2 MiB
stage-2 leaf, and the window costs one TLB entry.

## Frame allocation (`crates/unikernel/src/main.rs`)

- `alloc_huge_frame_zeroed` advances `HEAP_NEXT` to the next 2 MiB boundary plus
  2 MiB. The skipped span below the boundary (at boot `0x4022_3000..0x4040_0000`,
  1.86 MiB) goes into a 4-entry gap pool in `.bss` (64 B). The span is neither
  leaked nor written.
- `alloc_pages_zeroed` (dlmalloc chunks, page tables, 4 KiB frames) takes from
  the gap pool, best fit, before bumping `HEAP_NEXT`. Small allocations pack into
  the host-zeroed gap, and 2 MiB frames stay contiguous. The pool uses a
  try-lock: a contended caller skips it and never spins.
- `vm_traps::FREE_2M_HEAD` is an intrusive stack of 2 MiB frames released as whole
  PDEs. A reused frame is zeroed with one 2 MiB `memset`. When Slot 3 has no
  fresh 4 KiB frames left, `alloc_frame_zeroed` breaks a recycled 2 MiB frame
  into 512 4 KiB frames.

## Page-table maintenance (`crates/unikernel/src/vm_traps.rs`)

- `update_present_ptes` (`wasmtime_mprotect`) updates a 2 MiB leaf in place when
  the range covers its window or when the flags already match. Otherwise it
  splits the leaf into a fresh 4 KiB page table with the same frames and flags,
  then updates the sub-range. A split that cannot get a page-table frame makes
  `wasmtime_mprotect` return -1.
- `unmap_range` (`wasmtime_munmap`, `wasmtime_mmap_remap`, `mprotect(0)`) clears
  a fully covered 2 MiB leaf and pushes its frame onto `FREE_2M_HEAD`. A
  partially covered leaf is split, and the first 4 KiB frame being unmapped
  becomes the page table, so unmapping never allocates and cannot fail. A 4 KiB
  page table whose whole window is unmapped is now freed too, so the window can
  take a 2 MiB leaf again (for example a recreated `Store`'s GC heap). The
  page-table frame is returned to the 4 KiB pool.
- `unmap_range` no longer touches addresses below `LAZY_VMA_MIN`, so the boot
  identity map cannot be unmapped through it.
- The high-bit mask for a 2 MiB leaf is `HUGE_ADDR_MASK = 0x000f_ffff_ffe0_0000`
  (bits 51:21). It clears `PTE_PS`, the large-page PAT bit, and bits 20:13.

In normal operation Wasmtime never partially `mprotect`s or unmaps a window that
a VMA fully covers. Growth extends the VMA, and teardown unmaps whole
reservations, so splits are rare. `CALL_VM_SELFTEST` therefore exercises them
directly through the same C ABI. It skips Wasm and runs `vm_traps::self_test`,
which checks:

- 1 fault per covered window (1,536 with the flag set), a 4 KiB head window, and
  a small allocation served from the gap below the first 2 MiB frame;
- a partial read-only `mprotect` splitting a leaf in place: same frames,
  per-page flags, data intact;
- a same-flags partial `mprotect` keeping the leaf, and a whole-window
  `mprotect` rewriting it in place;
- a partial `mmap_remap` splitting via the hole frame: the range reads zero,
  the rest stays intact, and re-faults work;
- `munmap` recycling the whole leaf and reclaiming the split windows' page
  tables;
- a recreated mapping reusing the recycled frame, zeroed, with no Slot 3
  growth.

`kvm_stage1_2m_lazy_memory_selftest_split_unmap_remap_recycle` runs it with
promotion on and off, on both host Slot 3 backings.

## Host Slot 3 backing

`Slot3Backing::PRIVATE_2M_LAZY` is `PRIVATE_2M` without `MADV_POPULATE_WRITE`.
The host allocates a THP only when the guest first touches a 2 MiB region.
`HugepageMode::FullCompute2M` one-shot VMs now use it. Warm VMs reuse Slot 3,
so they keep `PRIVATE_2M`. `offscript vm run` one-shot microVMs (`.wasm`,
`.cwasm`, native TS, ES module apps) use `FullCompute2M` unless `--vm-stats`
asks for the dirty-logged footprint. `.js` runs restore the `L0` snapshot, and
that path is unchanged: CoW 4 KiB with dirty logging.

## Measurements

The host was otherwise quiet (load average ≈ 1, 32 CPUs, THP `madvise`, defrag
`madvise`). Runs used the `test262`-profile guest ELF and alternated arms each
round. Each figure is the median over 9 rounds, from two invocations of
`kvm_stage1_x_stage2_hugepage_ablation_js_graph_stress` with
`OFFSCRIPT_PAGING_ROUNDS=9`. The two invocations agreed within 1.5 ms per arm.

| `JS_GRAPH_STRESS` arm | script ms | setup ms | `kvm_run` ms | call cycles | `#PF`s | stage-2 4K / 2M leaves | dirty KiB | Slot 3 HWM KiB |
|---|---|---|---|---|---|---|---|---|
| stage-1 4K × stage-2 4K + dirty log (old default) | 260.9 | 2.6 | 265.3 | 1,177 M | 4,166 | 5,177 / 1 | 18,676 | 18,768 |
| stage-1 2M × stage-2 4K + dirty log (new default) | 259.3–260.1 | 2.5 | 263.3–264.2 | 1,169–1,173 M | 78 | 5,153 / 1 | 18,580 | 20,340 |
| stage-1 4K × stage-2 2M lazy | 249.7–249.9 | 2.7 | 252.6–252.7 | 1,125 M | 4,166 | 506 / 12 | – | 18,768 |
| stage-1 2M × stage-2 2M lazy | 249.1 | 2.7 | 251.9–252.0 | 1,122 M | 78 | 506 / 12 | – | 20,340 |
| stage-1 2M × stage-2 2M prefaulted (`PRIVATE_2M`) | 247.8–248.2 | 50.4–62.7 | 250.6–251.6 | 1,116–1,118 M | 78 | 506 / 12 | – | 20,340 |
| host userspace `offscript run` | 147–148 | | | | | | | |

- 2 MiB stage-1 alone saves 0.3–0.6% (about 1–1.6 ms). 4,166 Ring-0 demand
  faults cost about that much, and with 4 KiB stage-2 leaves the TLB reach does
  not change.
- 2 MiB stage-2 without the dirty log saves 4.2%. Dirty logging write-protects
  every page and takes a KVM write fault on its first write.
- Both together save 4.5% (260.9 → 249.1 ms). The 1.7× gap to host userspace
  remains. Paging is not its main cause.
- A third invocation (5 rounds, final ELF) reproduced every arm within 1.5 ms.
  There, stage-1 4K × stage-2 2M (248.8 ms) came out 1 ms faster than stage-1
  2M × stage-2 2M (249.8 ms): under 2 MiB stage-2 leaves, the stage-1 page size
  is within noise for this workload.
- `offscript vm run graph.wasm` (one sample each): 251.8 ms with the new
  one-shot default, 271.1 ms with `--vm-stats` (4 KiB + dirty log).
- Prefaulting a 64 MiB Slot 3 costs 50–63 ms of setup for under 1 ms of run
  time, so one-shot `FullCompute2M` VMs now fault THPs lazily.
- A one-off experiment compiled the guest with `compiler_inlining(Inlining::Yes)`,
  which the host `runtime_config` uses and the unikernel precompile does not.
  The guest `Engine` must match. It measured 223.6 ms (4K + dirty log) and
  214.0–215.8 ms (2M lazy), 3 rounds each. That is −14%, the largest lead
  found for the remaining gap. `Inlining::Yes` and the host's GC heap policy
  are now the guest default; `docs/unikernel-js-throughput-parity.md` has the
  full ablation, including the initial heap, and traces the rest of the gap to
  the Op Cache, which guest-mode code never hits on this host.

### Memory

- Slot 3 high-watermark: +1.5 MiB (18,768 → 20,340 KiB) on `JS_GRAPH_STRESS`,
  because the heap's committed windows round up to 2 MiB. The extra pages
  are never written. They cost no host RSS under a 4 KiB host backing, and
  under a 2 MiB one they cost at most the part of each touched THP not yet
  used.
- Dirty Slot 3 shrinks by 96 KiB (18,676 → 18,580 KiB), because 2 MiB leaves
  need no 4 KiB page tables.
- `examples/loop.ts` (512 KiB GC heap, 4 MiB Slot 3): identical with promotion
  on and off (11 `#PF`s, 520 KiB high-watermark;
  `kvm_stage1_2m_small_vm_footprint_unchanged`). Dirty Slot 3 went from 596 KiB
  (baseline ELF) to 592 KiB. See the `.data` note below.
- `L0` base snapshot (`offscript vm prewarm`, same host binary, baseline vs new
  guest ELF): `es2025-base.snap` 539,917 → 538,523 B.
- Warm `L0` path (`offscript vm run --vm-stats`): a 100-iteration script goes from
  408 to 404 KiB dirty, with `#PF`s falling 259 → 135. `JS_GRAPH_STRESS` goes from
  17,932 to 17,824 KiB dirty, with 4,242 → 154 `#PF`s and unchanged time
  (~290 ms, 4 KiB + dirty-log stage-2).
- `SharedSlot0Only` CoW `WarmVm` invariants (`AnonHugePages == 0`,
  `Private_Dirty` bound after one request) are checked by
  `kvm_stage2_hugepages_slot0_and_cow_pss_invariant`.
- Fixed costs: 64 B of `.bss` for the gap pool, plus 16 B of statics. Guest RX
  `PT_LOAD` grows 0x1df00f → 0x1e108f (+8.1 KiB). The out-of-line self-test is
  5.6 KiB of that. 0 relocations.
- `.data` and the dirty count. With dirty logging, KVM's TDP MMU maps a page
  the host already wrote writable even on a guest *read* fault, and logs it as
  dirty. Every read-only `.data` page the guest touches (the host copies the
  whole `.data` image in) therefore counts as dirty, so the count shifts with
  `.data` layout. A temporary write-trap build confirmed this: the guest wrote
  only one `.data` page (`memchr`'s function-pointer cache), yet about 25
  were logged. The first version of this change grew `.data` by 0x290 B. That
  pushed read-hot constants onto one more page: loop.ts read 600 KiB, failing
  `kvm_executes_real_offscript_native_typescript`'s `< 600 KiB`. The VMA table
  (1,568 B) was in `.data` only because `Vec::new()` holds a non-null dangling
  pointer. Its overflow is now `Option<Box<Vec<Vma>>>`, so the table is all
  zeros and lives in `.bss`. Also, `FLAG_DISABLE_STAGE1_2M` latches into a
  zero-initialized `.bss` flag, stored only on change. `.data` is now 0x3e0 B
  smaller than the baseline. These counts move with unrelated layout changes,
  so treat a one-page difference as noise rather than as RSS (the pages were
  already resident from the host copy).

## Limitations

- A window keeps 4 KiB pages if anything faulted it as 4 KiB first, for
  example while the GC heap was smaller than the window. It returns to 2 MiB
  only after the whole window is unmapped.
- A 2 MiB frame is committed on the first touch of its window, so a sparsely
  used large linear memory commits Slot 3 (not host RSS under 4 KiB backing)
  in 2 MiB units. The 2 MiB headroom rule makes small Slot 3s fall back to
  4 KiB.
- Reusing a recycled 2 MiB frame zeroes all 2 MiB in the guest. Under a CoW
  4 KiB backing, that dirties the whole frame.
