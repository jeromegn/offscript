# CPL3 ring backend (`/dev/offscript-ring`)

The unikernel normally runs in Ring 0 of a KVM guest. Hosts without
hardware virtualization (cloud VMs without nested VMX/SVM) cannot use KVM.
For them, the `offscript_ring.ko` Linux module runs the **same ELF** at CPL3
on the host CPU in host mode, behind page tables the module owns:

- Entry uses IRETQ.
- Hypercalls use SYSCALL.
- There is no `VMRUN` or `VMLAUNCH`, so `in_guest_mode` stays 0.

It is a KPTI/Dune-style sandbox. Tenant memory uses ordinary 4-level hardware
page tables with 2 MiB leaves where THP backs them.

This document covers:

- the shared ABI (`crates/unikernel-ring-kmod/include/offscript_ring.h` and
  `crates/unikernel-abi/src/ring.rs`);
- the module (`crates/unikernel-ring-kmod/`, built for Linux 7.3.8);
- the guest's CPL3 paths (`crates/unikernel`);
- the host backend in `crates/unikernel-vmm`;
- verification, benchmarks and cost.

## ABI

The ABI is frozen at version 1. The C header and the Rust mirror are
byte-identical `#[repr(C)]` structures. The header asserts every size and
offset with `_Static_assert`, the module with `BUILD_BUG_ON`, and the Rust
side with `const` assertions:

| struct | size | fields (offset) |
| --- | --- | --- |
| `RingMemSlot` | 32 | slot 0, flags 4, guest_phys_addr 8, memory_size 16, userspace_addr 24 |
| `RingInvalRange` | 16 | guest_virt_addr 0, size 8 (`!0` = all) |
| `RingRegs` | 160 | rax..r15 0..120, rip 128, rflags 136, fs_base 144, gs_base 152 |
| `RingFaultFrame` | 192 | vector 0, error_code 8, cr2 16, reserved 24, regs 32 |
| `RingRun` | 240 | regs 0, immediate_exit 160, cpl3_fault_handler_rip 168, exit_reason 176, hypercall_port 180, hypercall_arg 184, exception_vector 188, exception_error_code 192, fault_addr 200, hw_pf_resolved 208, hw_pf_2m_installed 216, cpl3_faults_vectored 224, host_irqs_handled 232 |

The ioctls use magic `0xAF`:

| ioctl | number |
| --- | --- |
| `GET_API_VERSION` | `0xAF00` |
| `SET_MEM_SLOT` | `0x4020AF01` |
| `SET_GUEST_PML4` | `0x4008AF02` |
| `INVAL_RANGE` | `0x4010AF03` |
| `RUN` | `0xC0F0AF04` |
| `RUN_MMAP` | `0xAF05` (run on the `mmap`ed 4 KiB run page) |

In-guest `syscall` numbers take `eax` = nr, `rdi`/`rsi` = args, and
clobber `rcx`/`r11`:

| nr | name | effect |
| --- | --- | --- |
| 0 | `HYPERCALL` | Ends the run with `EXIT_HYPERCALL`. |
| 1 | `INVLPG` | Re-syncs a range. |
| 2 | `SET_FAULT_HANDLER` | Registers the CPL3 fault handler. |
| 3 | `FAULT_RETURN` | Restores the frame; `rsi` names a page to sync first. |

Semantics:

- **One VM per open fd.** The VM is bound to the opener's `mm`; any other
  process gets `-EPERM`. A per-VM mutex serializes ioctls.
- **Mapping the run struct.** `mmap(len 4096, offset 0)` maps the run struct,
  which `RUN_MMAP` uses with zero copies. `RUN(ptr)` copies it in and out.
- **Slots and modes.** `SET_MEM_SLOT` takes 8 slots with `READONLY` and
  `EXECUTABLE` flags. Mode A is `PML4_GPA == 0`: GVA equals GPA and the slot
  flags alone set permissions. Mode B, set with `SET_GUEST_PML4`, walks the
  guest's own 4-level table on each fault:
  - It honours P, RW, NX and PS (2 MiB and 1 GiB); US is ignored.
  - Permissions are clamped by the slot flags.
  - A table or leaf outside every slot fails closed.
- **Exits:**
  - `HYPERCALL` comes from `syscall` with `rax=0`, or from `out %eax,(%dx)`,
    which is emulated from the #GP.
  - `HLT` comes from `hlt`, or `cli; hlt`.
  - `FAULT` is an unresolvable #PF, reporting the GVA and error code.
  - `EXCEPTION` is any other vector.
  - `INTR` means either a pending signal (the ioctl fails with `EINTR`) or
    `immediate_exit` (the ioctl returns 0). The module never clears
    `immediate_exit`.
- **In-kernel tenant syscalls.** `INVLPG(gva, pages)` drops shadow leaves.
  `SET_FAULT_HANDLER(rip)` and `FAULT_RETURN(frame, sync_gva)` never leave the
  kernel.
- **Fault vectoring.** If a handler is set, #PF, #UD, #DE and #GP are vectored
  to CPL3:
  - The frame goes at `((rsp - 128) & ~15) - 192`.
  - `rdi` is set to `&frame`, `rsp` to `&frame - 8`, and DF and TF are cleared.
  - `FAULT_RETURN` restores all 16 GPRs plus RIP, RSP and RFLAGS from the
    frame. It first re-syncs `sync_gva`'s leaf.
- **RFLAGS.** The tenant's RFLAGS is masked to
  CF/PF/AF/ZF/SF/DF/OF/AC/VIF/VIP/ID, with IF forced on. IOPL, NT, TF, RF and
  VM never reach CPL3.

## Module (`crates/unikernel-ring-kmod/`)

`make` builds `build/offscript_ring.ko`, `build/ring_stress_test`,
`build/ring_vs_kvm_bench` and `build/qemu_init` against the 7.3.8 headers.
The module is linked with `ld.bfd` (`KMOD_LD`), because `ld` may resolve to a
linker that rejects `-r`.

Module parameters:

| parameter | meaning |
| --- | --- |
| `devmode` (0444) | Mode of `/dev/offscript-ring`, default `0600`. `devmode=0666` lets unprivileged VMMs open it. |
| `thp` (0644) | Install 2 MiB leaves for THP-backed 2 MiB windows. |
| `pinned_pages`, `table_pages`, `vms` (0444) | Live totals across all VMs. Unload warns if any is nonzero. |

### Excursion

The module allocates a 64 KiB `ring_cpu_ctx` per possible CPU. Each one is
naturally aligned in the direct map and holds:

- the header (host state and tenant GPRs);
- a GDT at 0x800, a TSS at 0x900 and an IDT at 0x1000;
- IST stacks: #DF, NMI, #DB and #MC, 8 KiB each, at Linux's IST indices;
- an RSP0 stack.

Every VM's PML4 shares one kernel-half template. That template maps only these
contexts (RW, NX, supervisor) and the two-page trampoline (RX, supervisor).
Nothing else of the kernel is mapped. Tenant leaves are never `_PAGE_GLOBAL`,
and no upper-half entry has `_PAGE_USER`.

`ring_enter_once()` runs with IRQs off from start to finish:

1. Enter the FPU section. `kernel_fpu_begin_mask(0)` saves the VMM's user FPU
   state.
2. Swap PKRU and zero `U_CET` (see below). On Intel only, also zero
   `SYSENTER_CS`, so that `sysenter` faults with #GP instead of entering
   Linux.
3. `XRSTOR` the VM's private FP/SSE/AVX/AVX-512 state.
4. Switch descriptor tables: GDT, then TR (clear the busy bit, `ltr`), then
   IDT. The tenant GDT is Linux's minus 32-bit code, LDT and TLS; CPUNODE is
   kept for paranoid entry. The TSS has no I/O bitmap, so all port I/O #GPs.
   Every IDT gate is a DPL0 interrupt gate.
5. Set `LSTAR` to the trampoline and load the tenant FS/GS bases (the kernel
   GS base becomes the context).
6. Load the tenant CR3 (PCID 0, flushing).
7. `VERW` (`X86_FEATURE_CLEAR_CPU_BUF`), then `IRETQ` to CPL3.

Exit happens through SYSCALL or any IDT vector taken from CPL3:

1. `swapgs` and save the GPRs into the context.
2. Restore the host CR3 (`NOFLUSH` when PCIDE is on).
3. Restore the descriptor tables:
   - load the host IDT;
   - `lgdt` the writable host `gdt_page`, clear the host TSS busy bit and
     `ltr`;
   - `lgdt` the read-only fixmap GDT. `ltr` writes the busy bit, so it cannot
     run on the read-only GDT.
4. Restore selectors, then the FS/GS bases, then `LSTAR`.
5. `UNTRAIN_RET`, plus IBPB when `X86_FEATURE_ENTRY_IBPB`.

After the excursion, `x86_ibpb_exit_to_user` is set (vmscape), as KVM does.

**User shadow stacks.** On a CPU with `user_shstk` (this host's Zen 4 has
it; QEMU's default `-cpu host` does not pass it through), the VMM thread may
run with `U_CET.SH_STK_EN` set. The tenant must not inherit it: its
`call`/`ret` would check the VMM's shadow stack. The excursion therefore
writes `U_CET = 0` when it is nonzero and writes the saved value back right
after the exit, before `kernel_fpu_end()`. The restore does not rely on the
FPU core: Linux also reloads `U_CET` and `PL3_SSP` (XSAVES `CET_USER`) on the
way back to userspace, because `kernel_fpu_begin_mask` sets
`TIF_NEED_FPU_LOAD`, but nothing between the exit and that return should see
a cleared MSR. `PL3_SSP` needs no save: with `U_CET.SH_STK_EN = 0`, SYSCALL,
interrupts and exceptions taken from CPL3 do not store SSP into `PL3_SSP`,
IRETQ to CPL3 does not load it, and `INCSSP`, `RSTORSSP`, `SAVEPREVSSP` and
`WRUSS` raise #UD at CPL3. The tenant cannot change it.

### Host events

Events that arrive at CPL3 go through the tenant IDT and are replayed into
Linux's IDT with a synthetic same-privilege frame. External interrupts are
replayed **with IF=1 in that frame, last**. As a result, their irqentry exit
does the work it does for preemptible kernel code: the deferred hrtimer rearm
and IRQ preemption.

The IF=1 replay is required on 7.3:

- `CONFIG_HRTIMER_REARM_DEFERRED=y` skips the rearm on IF=0 frames.
- With KVM/VMX-style IF=0 replays, the tick stopped under a busy tenant: 3
  timer interrupts in 1.6 s instead of 1,600.
- Lazy preemption then never fired, so the timer stress test starved the
  machine.

NMI and #MC are replayed with IF=0. If one hits the ring-0 window of the
trampoline, it is latched (`pending_nmi`/`pending_mc`), an IRETQ follows, and
it is replayed after the exit; the entry path aborts when an event is pending.
#DB in ring 0 resumes with RF set. Any other ring-0 fault (a module bug) kills
the VM with `-EIO`, behind `WARN_ONCE`.

### Memory

Shadow tables are filled lazily on #PF. Leaves are pinned with
`pin_user_pages_fast(FOLL_LONGTERM)`. A writable translation is pinned with
`FOLL_WRITE` on first touch, whether read or write:

- CoW breaks once.
- From then on the VMM and the tenant share that private page.
- VMM writes are visible without INVAL.

Read-only translations are pinned without `FOLL_WRITE`. Linux unshares
MAP_PRIVATE pages (memfd page cache, the zero page) even for R/O long-term
pins (`FAULT_FLAG_UNSHARE`, the CVE-2022-2590 fix), so those stay coherent
too, at the price of one private copy per VM. MAP_SHARED page cache stays
shared between VMs, which is why the VMM maps Slot 0 and the Slot 1
hot-swap window shared on the ring (see Host). Only *remapping* slot memory needs `INVAL_RANGE`; that
includes `munmap`, `MAP_FIXED`, `MADV_DONTNEED` and `MADV_REMOVE`.

Until then, the tenant keeps the old pinned page: stale, but never freed.
`INVAL_RANGE{0, ~0}`, `SET_MEM_SLOT` and `SET_GUEST_PML4` drop every leaf and
every table below the PML4. The `cow` and `unmap` tests pin these rules down.

- **2 MiB leaves.** A 2 MiB leaf is installed when all of the following hold:
  - the translation covers 2 MiB (mode A, or a guest PS leaf);
  - the slot window is 2 MiB-aligned in both GPA and HVA;
  - the folio spans the whole aligned window;
  - the 512 pins are physically contiguous.
- **Budgets.** Mode B can alias and scatter mappings. Each VM therefore keeps
  at most `4 × slot_pages + 4096` pins and `slot_pages / 128 + 64` tables;
  past that it flushes everything and refaults. A folio whose refcount is
  above `INT_MAX / 2` is never pinned, so aliasing cannot overflow
  refcounts.

Cost note: the tenant's pinned pages are unevictable, and a pinned page is not
shared with its MAP_PRIVATE source. Slot 3 is MAP_PRIVATE by design (CoW
from the snapshot template) and its translations are writable, so every
Slot 3 page a VM touches, even only by reading, becomes a private copy for
that VM. On KVM, pages that are only read stay shared with the template. KVM gets coherence *and* sharing from MMU
notifiers without pins. The next step for memory is
`mmu_interval_notifier`-based invalidation, which would drop the pins. That
needs an IPI kick of the running CPU, since the tenant TLB is flushed on every
entry.

## Guest (`crates/unikernel/src/ring.rs`)

`FLAG_CPL3_RING` (bit 12 of `ControlPage::flags`) is read on every use and
never latched. A snapshot taken on one backend therefore resumes on the
other. While the flag is set:

- **Hypercalls:** `hypercall()` uses `syscall` instead of `out dx, eax`.
- **TLB flushes:** `invlpg` becomes `RING_SYSCALL_INVLPG`. `TlbBatch` merges
  the leaves of one page-table update (PDE splits, `set_slot1_executable`,
  unmaps) into ranges, so one update is one syscall instead of one per page.
  On KVM it still issues `invlpg` per leaf, as before.
- **Faults:** `idt::init` skips `lgdt`/`ltr`/`lidt` and registers
  `offscript_ring_fault_entry`. That entry saves XMM0-15 and handles the
  fault:
  - a demand commit (`vm_traps::try_demand_commit`) resumes through one
    `FAULT_RETURN` that also syncs the new leaf;
  - any other fault resumes in `offscript_ring_trap_trampoline`, which hands
    it to Wasmtime's trap path (`#UD`, `#DE`, guard-page `#PF`).
- **Wake from L0:** `rearm_after_wake` re-registers the entry, or reloads
  the IDT when a ring-taken snapshot wakes on KVM.

## Host (`crates/unikernel-vmm/src/ring_backend.rs`)

`OFFSCRIPT_UNIKERNEL_BACKEND` selects the backend for every one-shot run and
every `WarmVm`:

- `auto` (default): the module when `/dev/offscript-ring` opens with ABI 1,
  otherwise KVM;
- `kvm` or `ring`: force one;
- `ring-emu`: the emulator below.

`ring_backend::with_backend` overrides the choice per thread.

`GuestVm` and `GuestVcpu` wrap either a KVM `VmFd`/`VcpuFd` or a ring
context. They report ring exits as KVM `VcpuExit`s:

| ring exit | reported as |
| --- | --- |
| `EXIT_HYPERCALL` | `IoOut(port, arg)` |
| `EXIT_HLT` | `Hlt` |
| `EXIT_INTR` | `EINTR` |
| unhandled fault | `Shutdown`, logged |

The one-shot loop, warm-VM serving, SPSC, async storage and L0 capture
therefore share one exit loop. On KVM the extra cost is one `match` per
exit.

On the ring:

- **Memory slots:**
  - Slots 0 and 1 are `READONLY | EXECUTABLE`.
  - Slot 0 lives in a `MAP_SHARED` memfd (`offscript-slot0`, collapsed to
    2 MiB shmem pages) instead of private anonymous memory. A private page
    stops being exclusive after `fork()`, and a read-only long-term pin then
    unshares it, so every forked worker (`density_bench`, `VmShellPool`
    processes) would get its own copy of each Slot 0 page its tenants read.
    The shared mapping is pinned in place by every process and every VM.
  - The Slot 1 hot-swap window (`MaterializedSlot1`) is mapped `MAP_SHARED`
    and read-only for the same reason: a `MAP_PRIVATE` window gave every VM a
    copy of each `.cwasm` page it executed. A ring hot-swap always remaps the
    window; the in-place `memcpy` path is KVM-only.
  - Slot 2 is `READONLY`, and on the ring its host mapping is shared (see
    below).
  - Slot 3 is `EXECUTABLE`, because JIT code lives there behind the guest's
    W^X PTEs.
  - Registering Slot 3 also sends `SET_GUEST_PML4(PML4_GPA)` and
    `INVAL_RANGE(all)`.
- **vCPU:** boots at the ELF entry with `rsp = STACK_TOP_GPA`,
  `rflags = 0x202` and `gs_base = TLS_GPA`. `cpl3_fault_handler_rip` is
  pre-seeded from the ELF symbol `offscript_ring_fault_entry`
  (`UnikernelImage::ring_fault_entry`), so an L1 snapshot taken on KVM can
  fault on the ring before the guest re-registers. An ELF without the symbol
  is refused.
- **Flags and clock:** `FLAG_CPL3_RING` is OR-ed into every
  `ControlPage::flags` write. `tsc_khz` is the host TSC rate, calibrated
  once against `CLOCK_MONOTONIC`.
- **Port I/O:** virtio-net and NVMe use port I/O and are refused.
- **No dirty log:**
  - Warm-VM Slot 3 stays a CoW `memfd` mapping.
  - A reset is `MADV_DONTNEED` (or a `MAP_FIXED` remap onto the template)
    followed by `INVAL_RANGE(all)`. Every host-side replacement of slot
    memory (reclaim, hot-swap, Slot 1 remap) ends with the same
    invalidation.
  - Delta snapshots (L1/L2) take the pages that `/proc/self/pagemap` reports
    as private anonymous copies (`hugepages::private_cow_page_bitmap`).
  - `RunReport::dirty_slot3_pages` is 0 and KVM stage-2 stats are
    unavailable.
- **Snapshot capture and restore:** the module owns the tenant FPU state and
  exposes no ioctl for it. vCPU state therefore moves between backends only
  at a hypercall boundary (`rip` right after `out dx, eax` or `syscall`),
  where the SysV ABI leaves no XMM register live.
  - A ring capture records the Ring 0 boot segments, the reset FPU state
    and the current TSC, so it restores on KVM unchanged.
  - Mid-execution (preemptive L2) states cannot be restored on the ring
    and are refused.
- **Hosts without KVM:** `ring_backend::open_kvm()` returns a placeholder
  `Kvm` handle when the module is selected and `/dev/kvm` is missing. The CLI
  and `VmShellPool` use it, so a ring-only host runs `offscript vm`.

### Coherence with host writes

The module has no MMU notifier. It long-term pins each page the guest
touches:

- A write fault, or a read of a page that is already private anonymous
  memory, pins the page writable, so later host writes stay visible.
- A read of a shared page (page cache, the zero page) pins it read-only.
  A later tenant write re-pins it writable.
- `READONLY` slots are always pinned read-only.
- `INVAL_RANGE(all)` unpins every mirrored page. `SET_MEM_SLOT` and
  `SET_GUEST_PML4` also drop every mirrored page.

The rule for the host: after it writes a page that the guest may have read
but not written, or any page of a `READONLY` slot, it must invalidate that
range before the next `RUN`. The backend meets the rule as follows:

- **Slot 2** (`ControlPage`, ingress, host-call responses) is rewritten by
  the host between runs. On the ring it is a shared anonymous mapping
  (`GuestVm::slot2_mapping`), so a page the guest reads first is a real
  shmem page, not the zero page. Host writes then land on the pinned page.
  Ingress reclaim uses `MADV_REMOVE` followed by `INVAL_RANGE(all)`
  (`GuestVm::discard_slot2`).
- **Slot 3:**
  - Resets use `MADV_DONTNEED` or a `MAP_FIXED` remap, and both are
    followed by `INVAL_RANGE(all)` before the host writes anything for the
    next run.
  - Hot-swaps always remap Slot 3. KVM's in-place copy would need the dirty
    log, and without it would copy every page.
  - Mid-run host writes go to the `OutputPage` console, which the guest
    wrote just before the exit, so it is already pinned writable.
- **Slot 1:** a hot-swap `memcpy` or remap ends with `INVAL_RANGE(all)`.

## Emulator (`ring-emu`, `crates/unikernel-vmm/src/ring_emu.rs`)

`ring-emu` exercises the guest's CPL3 paths without the module. The guest
runs at CPL3 in a KVM vCPU:

- Its `CR3` is a shadow page table built from the guest's tables, like the
  module's. A leaf is installed lazily on a `#PF` the guest PTE allows,
  with the slot's `READONLY`/`EXECUTABLE` limits applied.
- `INVLPG`, the `FAULT_RETURN` sync page and `INVAL_RANGE` drop leaves.
- A supervisor-only stub at `0xffff_ff80_0000_0000` turns every `syscall`
  and CPL3 exception into a port-I/O exit to the host. It resumes the tenant
  with `IRETQ` after a `CR3` reload.
- It follows the module's ABI for:
  - fault vectoring (`RingFaultFrame` at `((rsp - 128) & ~15) - 192`,
    `rdi = &frame`, `rsp = &frame - 8`);
  - `out dx, eax` as `EXIT_HYPERCALL` and `hlt` as `EXIT_HLT`;
  - RFLAGS sanitizing (`& 0x3c0cd5 | 0x202`);
  - `EXIT_FAULT` for a fault inside the handler.

Every syscall and fault exits to the host, so the emulator checks behavior,
not speed.

## Testing

### Module stress suite (QEMU)

Run `crates/unikernel-ring-kmod/scripts/test-in-qemu.sh`. It builds everything
(about 2 s), then boots the 7.3.8 `bzImage` under
`qemu-system-x86_64 -enable-kvm -cpu host -smp 4 -m 2G` with an initramfs. In
the VM it:

1. loads the module;
2. runs `ring_stress_test`;
3. unloads the module;
4. fails on any nonzero leak counter or any oops, warning, lockup, RCU stall
   or bad-page message in the kernel log.

Options:

- `KVM_OFF=1` runs under TCG.
- `OFFSCRIPT_RING_CPU` overrides `-cpu`.
- `RINGTEST`/`RINGBENCH` pick the programs.
- `GUEST_ENV` passes environment variables to the programs.
- `EXTRA_FILES` stages other binaries, such as VMM test binaries, together
  with their shared libraries.

`ring_stress_test` contains these tests:

| Test | What it checks |
| --- | --- |
| `api` | API version and ABI constants |
| `regs`, `regs_copy` | 16 GPRs, RFLAGS, FS/GS (`gs:0`, `gs:8`), YMM0-15 across VMM AVX use, OUT/HLT/`cli;hlt`, tenant `wrfsbase`, #UD |
| `rtt` | Round-trip latencies |
| `paging` | 64 MiB THP slot gives 32 × 2 MiB leaves; 4K slot; no refaults |
| `wx` | RO/NX/out-of-slot/kernel-half faults |
| `inval` | Partial and full CoW reset |
| `modeb` | Guest 2M and 4K leaves, forged leaf and table GPAs, RO, not-present, tenant INVLPG |
| `faults` | Demand commit, #UD and #DE skip with GPRs preserved, guard trap, VMM-preset handler |
| `spin1`, `timer` | 1 kHz tick reaches a busy tenant; SIGALRM / `immediate_exit` / SIGINT; 8 tenants on 4 CPUs with migration and TLB-shootdown storms |
| `perf` | Cycle-overflow NMIs while tenants run |
| `cow` | memfd and zero-page coherence |
| `alias` | 64K-way 4K and 64-way 2M aliasing within budget |
| `unmap` | VMM unmaps live slot memory |
| `kill` | SIGKILL with 6 running tenants unpins everything |
| `churn` | Many VMs opened and closed |
| `errors` | ABI validation, `-EPERM` after fork |
| `shstk` | A VMM with a user shadow stack enabled (`ARCH_SHSTK_ENABLE`) runs a `call`/`ret`/`push;ret` tenant 20,000 times per run mode; SSP and `SH_STK_EN` are unchanged afterwards. Skips without `user_shstk` |
| `leaks` | Counters back to zero |

Results on 2026-12-16:

- Three consecutive KVM runs pass, as do TCG runs with and without
  `+pcid`.
- Each run passes every check, with clean unloads, leak counters at zero, and
  no warnings in the kernel log.
- Neither this host nor TCG exposes PCID, and the QEMU guest has no
  `user_shstk` (QEMU 10.2.4 has no CPUID flag for it, so
  `OFFSCRIPT_RING_CPU=host,+shstk` cannot add it). The PCID (`CR3_NOFLUSH`)
  and `U_CET` paths are therefore untested in QEMU; `shstk` runs on bare
  metal.

### VMM on the module (QEMU)

`unikernel-vmm` test binaries run with `OFFSCRIPT_UNIKERNEL_BACKEND=ring`
against the real module inside the same harness (`-m 12G -smp 8`; `EXTRA_FILES`
stages the test binary, the guest ELF, `target/test262/offscript`,
`examples/loop.ts`, `src/regex_engine.wasm` and `src/unikernel_vm.rs`). The
VM's init brings up `lo` for the loopback fetch tests. The QEMU guest has no
`/dev/kvm`, so the tests open KVM through `ring_backend::open_kvm()` and
`ring_backend::supported_cpuid()`. `http_binary_streaming` takes a prebuilt
split-unit compiler from `OFFSCRIPT_DW2_COMPILER`, since the VM has no `rustc`.

Results on 2026-12-16, each with leak counters at zero after unload and no
warnings in the kernel log:

| Binary | Result |
| --- | --- |
| `--lib`, `tests::kvm_` | 14/14 |
| `http_binary_streaming` | 4/4 |
| `wasi_and_apps` | 4/4 (1 ignored) |
| `fixed_gc_heap` | 9/9 |
| `density_bench 100 4 4` | all phases, every tenant response checked |
| `ring_bench --backends ring` | JS GC stress, Wasm GC card stress, warm loop |

Three tests assert KVM-only mechanics and take a ring branch:

- `kvm_stage2_hugepages_slot0_and_cow_pss_invariant` checks that Slot 0 is
  backed by 2 MiB shmem pages (`ShmemPmdMapped`), then stops: the ring has
  no stage-2 tables to inspect.
- `kvm_l1_layered_custom_app_delta_snapshot_and_multiturn_request_loop` allows 450 µs instead of 150 µs for the first request
  after a reset, because the ring re-faults every page the request touches
  (201 µs measured in QEMU).
- `kvm_l2_cooperative_and_preemptive_mid_loop_suspend_resume_and_fork_entropy`
  is skipped: it issues raw KVM
  ioctls.

`fixed_gc_heap`'s stage-1 × stage-2 ablation runs only the default stage-2
arm on the ring and skips its dirty-log assertion.

### VMM on `ring-emu`

On `ring-emu`, with the same ELF and tests as KVM:

- **`--lib` ring tests:**
  - JS-free WAT with hypercalls, host calls and float math gives one
    `HC_DONE` exit, the same as KVM.
  - The lazy-memory self-test (`CALL_VM_SELFTEST`: 2 MiB PDE splits, unmap,
    remap, frame recycling) passes with stage-1 2 MiB pages on and off, with
    the same demand-commit counts as KVM.
  - `unreachable`, `i32.div_s` by zero and an out-of-bounds load give
    byte-identical trap output and the same trap counts as KVM.
- **`http_binary_streaming`, 4/4:**
  - L0 capture on the ring, restore, `$init`, and the L1 delta from pagemap;
  - 128 KiB binary round trip;
  - async outbound fetch;
  - SSE streaming;
  - the SPSC zero-exit fast path.
- **`wasi_and_apps`, 4/4 (1 ignored):** includes the cross-tenant VFS
  isolation across reset and hot-swap test.
- **`fixed_gc_heap`, 8/9:** the JS object-graph GC stress, Wasm GC card
  stress and native TypeScript arms give the same results as KVM. The
  failing test reads KVM stage-2 page stats, which the ring does not have.
- **SPSC hygiene test:**
  `kvm_spsc_ring_zero_vmexit_burst_fault_recovery_and_cross_tenant_hygiene`
  covers both hot-swap paths and its clean-state asserts pass.
- **Pool hot-swap test:**
  `kvm_vm_shell_pool_parallel_spawn_and_sub50us_tenant_hotswap` passes its
  correctness checks. It then misses its KVM latency bar (86 µs against
  < 50 µs), because a ring hot-swap remaps Slot 3 and every guest access
  then exits to the emulator.

## Benchmarks

`ring_vs_kvm_bench` takes
`[--only native|ring|kvm] [--pmu] [--mix default|ilp] [--kvm-cpl3]`. It runs
one generated op-cache workload natively, as a ring tenant, and as a KVM guest
(identity-mapped long mode, CPL0 by default). The workload is a chain of 32
functions, about 2,000 instructions and about 9–10 KiB. All three modes must
compute the same result. Run one mode at a time under
`perf stat -e cycles,instructions,de_src_op_disp.op_cache,de_src_op_disp.loop_buffer,de_src_op_disp.decoder`.
Alternatively, `--pmu` reads raw `0xaa` umasks 1, 2 and 4 in-process.

Ryzen 9 7950X, microcode 0xa60120a, 1M iterations:

| Configuration | IPC | Op cache | ns/iteration |
| --- | ---: | ---: | ---: |
| `ilp`, native (host) | 5.4 | 92% | 77 |
| `ilp`, KVM guest (host, `--kvm-cpl3`) | 3.2 | 0.0% | 119–131 |
| `ilp`, native inside the QEMU/KVM test VM | 5.41 | 92% | 71.6 |
| `ilp`, ring tenant inside the QEMU/KVM test VM | 5.46 | 92% | 71.0 |
| `default`, native (host) | 3.4 | 92% | — |
| `default`, KVM guest (host) | 3.4 | 0% | — |

The `default` mix is dependency-bound, so KVM's lost op cache doesn't show in
its timing. Round trips, in ns:

| Path | Where | ns |
| --- | --- | ---: |
| Ring SYSCALL hypercall to userspace | QEMU test VM | 1,540 |
| Ring OUT (#GP) hypercall to userspace | QEMU test VM | 1,670 |
| Ring in-kernel syscall | QEMU test VM | 900 |
| KVM `KVM_EXIT_IO` | host | 3,300–3,900 |
| KVM in-kernel CPUID exit | host | 670–750 |
| `getppid` | host | 240–270 |

Open question: the bench's KVM guest gets no op-cache ops, yet the QEMU test
VM's own guest-mode code gets 92%. So the loss is not inherent to guest mode.
The following made no difference:

- CR4 PGE/OSXSAVE/SMEP/SMAP/FSGSBASE/PKE;
- EFER NXE/AutoIBRS;
- THP backing;
- an in-kernel irqchip (AVIC).

The bench keeps `KVM_CR4_OR`, `KVM_EFER_OR` and `KVM_IRQCHIP` knobs for this
investigation. Measure the real unikernel KVM backend's
`de_src_op_disp.op_cache` before crediting the ring with an op-cache win.

Bare-metal reruns on 2026-12-16 (`taskset -c 8`, 3 runs each,
`perf_event_paranoid=2`, so the KVM guest runs at CPL3 with `--kvm-cpl3`)
match: `ilp` native IPC 5.47, op cache 92.4%, 72–78 ns/iteration; KVM guest
IPC 3.20, op cache 0.0% (373–484 op-cache ops out of 4.2 × 10⁸),
123–130 ns/iteration. `getppid` 232–252 ns, `KVM_EXIT_IO` 3,630–3,919 ns,
CPUID exit 680–736 ns.

### Unikernel workloads

`crates/unikernel-vmm/src/bin/ring_bench.rs` runs the same images on both
backends, alternating them each round, and reads the perf counters around
each measured region:

- `js`: the ES2025 object-graph GC stress from `tests/fixed_gc_heap.rs`, one
  `run_cwasm_once` with 64 MiB Slot 3;
- `card`: the Wasm GC card-marking stress from the same file;
- `warm`: a request-loop VM (L0 + L1, `module_host` map lookup) serving
  stateful turns, then `reset_to_template` + one turn.

With `perf_event_paranoid >= 2` the counters are user-mode only. They then
cover a ring tenant (CPL3) but not the CPL0 KVM guest, so the real
unikernel's KVM op-cache share still needs a privileged run.

`crates/unikernel-ring-kmod/scripts/http-backend-bench.sh` serves one app with
host userspace `offscript serve`, `offscript vm serve` on KVM and
`offscript vm serve` on the ring, and drives it with `http-bench`
(3 runs, 5 s, 8 clients per worker, server on CPUs 8–15). The default app is
`examples/http/ssr.js`: a dependency-free SSR page in the shape of a
Hono + Preact app (router, `h()` vnodes, `renderToString` with escaping),
whose `/ssr?category=compute` page renders 20 rows and hashes each item.
`vm serve` gets a freshly prewarmed `--cache-dir`: a `~/.cache` engine built by
an older tree fails at the first lazy engine call (the RegExp engine refuses a
module compiled without intra-module inlining).

`crates/unikernel-ring-kmod/scripts/bare-metal-bench.sh` runs all of it
(module stress suite, `ring_vs_kvm_bench`, `ring_bench`,
`http_binary_streaming` timings, the HTTP comparison and `density_bench` at
100 and 300 VMs) once the module is loaded with `devmode=0666`, and prints
the module counters to check before `rmmod`.

Results on 2026-12-16. The ring column is the real module inside the QEMU
test VM: its tenant runs at CPL3 in a KVM guest with nested paging, so
compute is close to bare metal while faults, IRQs and module entry pay for
the extra layer. Bare-metal ring numbers are still to be taken (loading the
module needs root).

| Workload | Host userspace | KVM (bare metal) | Ring (QEMU test VM) |
| --- | ---: | ---: | ---: |
| JS GC stress, in-script time | 140 ms | 252 ms | 165 ms |
| JS GC stress, wall per one-shot VM | — | 272–278 ms | 174 ms |
| JS GC stress, guest call cycles | — | 1,134 M | 749 M |
| JS GC stress, IPC / op cache | 5.01 / 98.4% | not countable unprivileged | 4.63 / 95.9% |
| Wasm GC card stress, wall per one-shot VM | — | 24–26 ms | 5.7 ms |
| Wasm GC card stress, guest call cycles | — | 30.5 M | 22.7 M |
| Wasm GC card stress, IPC / op cache | — | not countable unprivileged | 3.71 / 95.9% |
| warm turn, p50 / p99 | — | 9 / 15 µs | 3 / 6 µs |
| `reset_to_template` + turn, p50 / p99 | — | 71 / 81 µs | 215 / 242 µs |

`ring_bench --rounds 5` (10,000 warm turns, 1,000 resets per backend); host
userspace is `offscript run` of the same script under `perf stat`. On KVM,
14–17 ms of each one-shot wall time falls outside `vm_setup_micros` and
`kvm_run_micros` (VM creation and teardown); on the ring it is 0.3–1.8 ms.
The ring's reset is slower because each request after a reset re-faults
every page it touches through the module (see Cost).

`http_binary_streaming` (`WarmVm`, best of the test's iterations):

| Turn | KVM (bare metal) | Ring (QEMU test VM) |
| --- | ---: | ---: |
| binary echo 16 B | 53 µs | 18 µs |
| binary echo 4 KiB | 55 µs | 21 µs |
| binary echo 128 KiB | 149 µs (839 MiB/s) | 79 µs (1,582 MiB/s) |
| binary echo 1000 KiB | 454 µs (2,151 MiB/s) | 322 µs (3,033 MiB/s) |
| classic `Response.json` | 22 µs | 7 µs |
| SPSC `Response.json` burst p50 / p99 | 7.0 / 14.0 µs | 4.9 / 16.0 µs |
| async turn with 2 outbound fetches | 303 µs | 514 µs |

HTTP end to end, `examples/http/ssr.js` `/ssr?category=compute`, medians of
3 runs, 8 keep-alive clients per worker. On bare metal the server runs on
CPUs 8–15 and `http-bench` on 24–27; in the QEMU test VM (8 vCPUs) both
share the VM's CPUs, unpinned.

| Server | Where | 1 worker: req/s, p50 / p99 | 4 workers: req/s, p50 / p99 | RSS, 4 workers |
| --- | --- | ---: | ---: | ---: |
| `offscript serve` | bare metal | 4,578, 1.90 / 2.18 ms | 17,677, 1.97 / 2.44 ms | 101 MiB |
| `offscript vm serve`, KVM | bare metal | 2,857, 2.80 / 3.24 ms | 10,295, 2.01 / 10.59 ms | 123 MiB |
| `offscript serve` | QEMU test VM | 4,532, 1.71 / 2.01 ms | 17,135, 1.78 / 3.03 ms | 103 MiB |
| `offscript vm serve`, ring | QEMU test VM | 4,715, 1.64 / 2.15 ms | 17,150, 1.39 / 6.12 ms | 122 MiB |

Against host userspace on the same machine, KVM serves 62% (1 worker) and
58% (4 workers) of the requests; the ring serves 104% and 100%.

`density_bench 100 4 4` (100 live VMs, 4 forked workers, 4 turns each):

| Per VM | KVM (bare metal) | Ring (QEMU test VM) |
| --- | ---: | ---: |
| idle: PSS / private dirty | 14.8 / 12.5 KiB | 38.3–38.9 / 21.9–22.1 KiB |
| after requests: PSS / private dirty | 248 / 192 KiB | 403–408 / 295–297 KiB |
| after reclaim: PSS / private dirty | 29.8 / 12.7 KiB | 128 / 22–24 KiB |
| warm turns, req/s | 285,171 | 255,537–415,512 |
| zero-mmap hot-swap, swap / swap + request p50 | 23 / 81 µs | 34–35 / 248–251 µs |
| layered hot-swap, swap / swap + request p50 | 23 / 82 µs | 389–432 / 528–577 µs |

`density_bench` reports deltas of the worker processes. On the ring they
also include the Slot 0 shmem pages each worker faults in lazily (a shared
mapping's page tables are not copied by `fork()`), which is most of the RSS
difference; private dirty is the per-VM comparison. The remaining ring
excess is Slot 3: every page a request touches becomes a private copy (see
Memory). At 300 VMs and 8 workers KVM keeps 12.5 KiB idle and 215 KiB PSS
after requests per VM, with 498,615 warm req/s.

Shared Slot 0 on the ring, A/B in the QEMU test VM (`density_bench 100 4 4`,
one run each, system-wide `AnonPages + Shmem` from setup to the end of the
request phase): a private Slot 0 grew by 12.5 MiB, the `MAP_SHARED` memfd by
3.6 MiB. The 8.9 MiB difference is the read-only pins unsharing the Slot 0
pages the tenants read, in each forked worker. The kernel's per-CPU counter
drift is a few MiB, so treat this as an estimate.

## Cost

- **Guest size:**
  - `.text` grows by 2.0 KiB and `.rodata` by 128 B. Slot 0 grows by one
    page (4224 B) because `.rodata` starts on the next page.
  - `.data` and `.bss` are unchanged.
- **Guest layout:**
  - Kernel-crate text comes before the Wasmtime text, so any growth there
    moves every later function and changes its 64-byte alignment. That alone
    gives about ±2% on the GC micro-benchmarks.
  - The fault entry, trap trampoline, fault handlers and the ring halves of
    `hypercall`, `flush_one` and `TlbBatch` are cold, out of line, and placed
    in `.ring_text` after all other text. They take 1.1 KiB there.
  - Each inlined `hypercall()` keeps its old shape: one flags test, then a
    call to `hypercall_without_kvm`. Later text moves 880 B in total (3216 B
    before this outlining).
- **KVM hot path:**
  - `hypercall` reads `ControlPage::flags` once per call, as it already did
    for `FLAG_BARE_METAL`.
  - Each `TlbBatch` reads it once.
  - The rest is a branch per leaf flush.
- **Ring vs KVM:**
  - Resets re-fault the pages a request touches, instead of copying only
    the dirty pages back: `reset_to_template` + turn took 215 µs p50 in
    the QEMU test VM against 71 µs on bare-metal KVM.
  - Every Slot 3 page a VM touches is pinned writable and so becomes a
    private copy, even when only read: 295 KiB private dirty per VM after
    requests in `density_bench`, against 192 KiB on KVM.
  - Hot-swaps remap Slot 1 and Slot 3 and then refault (248 µs swap +
    request p50 in QEMU, 81 µs on KVM).
  - Delta capture reads `/proc/self/pagemap` (8 B per Slot 3 page).
  - A module-side dirty log (shadow D bits) would restore the KVM reset
    path. It is the obvious ABI follow-up.

## Safety notes

- The tenant sees only its slots and the trampoline and context pages. Those
  pages are supervisor-only, but on Meltdown-affected CPUs they would leak
  host pointers stored in the context. Without UMIP, `sgdt`/`sidt` reveal
  the context address; the load message prints `umip=`.
- A tenant has no designed path to a kernel WARN. The two that exist flag
  module bugs, and each kills the VM:
  - `X86_PF_RSVD`, which means a shadow-table bug;
  - a ring-0 trampoline fault.
  Neither happens in the tests.
- Develop and stress the module only inside the QEMU harness. Load it on
  bare metal only after a full pass there, including the `unikernel-vmm`
  suites on `OFFSCRIPT_UNIKERNEL_BACKEND=ring`.
