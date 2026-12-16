# Unikernel host 2 MiB hugepages (THP × stage-2 NPT/EPT)

The Ring-0 guest maps Slot 0 and Slot 3 with 2 MiB stage-1 PDEs, and since
`docs/unikernel-stage1-hugepages.md` it also demand-commits the Wasm GC heap and
linear memories with 2 MiB stage-1 PDEs wherever a VMA covers a whole 2 MiB
window. On a TLB miss, the second (stage-2) walk ends in a 2 MiB leaf only if
KVM's TDP MMU finds all of the following:

1. the host virtual range is PMD-mapped (anonymous THP, shmem THP, or huge zero page);
2. `userspace_addr ≡ guest_phys_addr (mod 2 MiB)`; every slot GPA is 2 MiB-aligned,
   so the host pointer must be 2 MiB-aligned;
3. the memslot has no `KVM_MEM_LOG_DIRTY_PAGES` (dirty logging forces 4 KiB leaves
   for the whole slot);
4. `kvm.nx_huge_pages` does not forbid executable huge pages.

`crates/unikernel-vmm/src/hugepages.rs` contains the policy, the 2 MiB-aligned
`mmap` helper, the `/proc/self/smaps` parser, and a `KVM_GET_STATS_FD` reader for
the kernel's own `pages_4k` / `pages_2m` / `pages_1g` stage-2 counters.

## Modes (`HugepageMode`)

| mode | Slot 0 (shared, read-only) | Slot 3 (per VM) | Slot 3 dirty log | per-VM cost |
|---|---|---|---|---|
| `SharedSlot0Only` (default) | 2 MiB THP, `MADV_COLLAPSE`d once per image | 4 KiB CoW `memfd` `MAP_PRIVATE` | on | 0 B |
| `FullCompute2M` (opt-in; `offscript vm run` one-shot default without `--vm-stats`) | 2 MiB THP | private 2 MiB THP: prefaulted for warm VMs, faulted lazily for one-shot VMs (`Slot3Backing::PRIVATE_2M_LAZY`) | off | warm: whole Slot 3 private; one-shot: touched 2 MiB regions |
| `Disabled` (A/B only) | 4 KiB (`MADV_NOHUGEPAGE`) | 4 KiB | on | 0 B |

The multi-tenant default deliberately leaves Slot 3 alone. The CoW mapping is one
plain `mmap` of the template `memfd`. A guest write there faults a 4 KiB anonymous
page, never a 2 MiB private copy, and dirty logging stays on so resets and delta
snapshots remain O(dirty). Because Slot 0 is shared by every VM, its 2 MiB backing
costs nothing per VM.

`FullCompute2M` is for dedicated single-tenant compute VMs. Because it has no dirty
log, `reset_to_template` copies the whole slot and delta snapshots are refused.
`reclaim_idle_cow` / `reset_and_reclaim_idle` demote the VM back to a dirty-logged
4 KiB CoW Slot 3.

APIs:
- `UnikernelImage::with_slot0_hugepage_mode` and `UnikernelImage::slot0_smaps`
- `RunRequest::{hugepage_mode, collect_stage2_stats}`
- `run_cwasm_once_with_slot3_backing`
- `WarmVm::{restore_pooled_with_hugepages, restore_pooled_with_slot3_backing, slot3_smaps, stage2_page_stats, hugepage_mode}`

## Verification

`tests::kvm_stage2_hugepages_slot0_and_cow_pss_invariant` (`--lib`) asserts:
- Slot 0 is 2 MiB-aligned, `hg`, and THP-backed;
- the KVM stage-2 leaf counts for each mode;
- dirty logging pins Slot 3 to 4 KiB leaves even when it is THP-backed;
- a CoW Slot 3 has `AnonHugePages = 0` and less than 1,200 KiB private after one JS
  request, tracking the 4 KiB dirty pages;
- `FullCompute2M` reset and demotion work.

Measured on this host (THP `[madvise]`, `defrag=madvise`, `kvm.nx_huge_pages=N`):

- Slot 0 (24 MiB with all capabilities): `AnonHugePages = 24576 KiB` (100%).
  The `Disabled` copy reports 0 KiB.
- Stage-2 leaves after one tiny boot+call (4k/2m): Disabled 232/0, SharedSlot0Only
  38/1, FullCompute2M 4/3, THP Slot 3 with dirty log on 38/1.
- CoW Slot 3 after one JS request: `Private_Dirty = 268 KiB`, `Anonymous = 264 KiB`
  (= 66 dirty pages × 4 KiB), `AnonHugePages = 0`.

## Benchmark: `tlb_hugepage_bench` (four-way ablation)

```bash
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 ./scripts/agent-cargo.sh run \
  --manifest-path crates/unikernel-vmm/Cargo.toml --bin tlb_hugepage_bench \
  -- [cold_vms=48] [rr_vms=64] [rr_rounds=12] [reps=3]
```

The bench has four arms. The `private-4k-nolog` arm separates page-size (TLB)
effects from the CoW and dirty-log write-protect faults:

- `disabled → shared-slot0`: Slot 0 page size
- `shared-slot0 → private-4k-nolog`: CoW + dirty-log removal at equal 4 KiB pages
- `private-4k-nolog → full-compute-2m`: Slot 3 2 MiB TLB effect, no dirty log on
  either side

Mean `KVM_RUN` speedups from one quiet run (load ≈ 1.3, one pinned core, 3 rotated
repetitions):

| scenario | Slot 0 2 MiB | CoW + dirty-log removal | Slot 3 2 MiB TLB | total |
|---|---|---|---|---|
| cold burst (144 fresh L0 VMs/arm, ES2025+ script) | ×1.158 | ×1.258 | ×1.197 | ×1.744 |
| round-robin across 64 live VMs (2,304 req/arm) | ×1.089 | ×1.432 | ×1.045 | ×1.631 |
| one-shot `run_cwasm_once` (72/arm) | ×1.226 | ×1.124 | ×1.193 | ×1.644 |

Absolute cold `KVM_RUN` means were 14.7 / 12.7 / 10.1 / 8.4 ms. Round-robin
throughput was 3,660 / 3,990 / 5,828 / 6,092 req/s.

Costs:
- `FullCompute2M` spawn p50 is 1.8 ms vs 0.44 ms for CoW, because it prefaults and
  zero-fills 24 MiB of THP.
- `private-4k-nolog` spawns take 6.3 ms (6,144 4 KiB faults).
- Both private arms hold the full 24 MiB Slot 3 as private RSS.

`density_bench 1000 10 4` A/B against the parent commit showed no regression:

| | idle PSS/VM | warm throughput | warm p50 |
|---|---|---|---|
| baseline | 8.4 KiB | 121k–145k req/s | 57 µs |
| this change | 8.3–8.5 KiB | 130k–146k req/s | 58–59 µs |

Post-request `Private_Dirty` was about 204 KiB/VM in both.
