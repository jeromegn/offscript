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

With the `ibpb_on_exit` module parameter (default off: tenants run verified,
AOT-compiled Wasm), `x86_ibpb_exit_to_user` is set after the excursion
(vmscape), as KVM does.

**Fast path.** `ring_run()` does steps 1 and 3 (and the matching `XSAVE` and
`kernel_fpu_end()`) once per stretch of excursions, not once per excursion:
exits it handles in the kernel run with IRQs off and the tenant FPU state
still loaded (`exits_fast`). It closes the section for a host event, a
pending signal or reschedule, `immediate_exit`, and any exit whose handling
must sleep (`exits_slow`). Such a handler returns `RING_SLEEP`, or sets
`vm->again`, before it changes the registers or the run page; `ring_run()`
then closes the section, flushes the unpins it deferred, clears `again` and
handles the same exit again from the start. A slow pass that still asks to
sleep kills the VM behind `WARN_ON_ONCE`. Clearing `again` matters: left set,
the slow pass of `FAULT_RETURN` (or `INVLPG`) returned early and the tenant
resumed after its `syscall` (`ring_stress_test tfaultret`).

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

On bare metal (2026-12-16, the host described under Benchmarks),
`ring_stress_test` passes all 20 tests with 0 failed checks:

- **`shstk`:** 40,000 excursions with the VMM's shadow stack on (real
  `user_shstk`). The tenant is unaffected, and SSP and `SH_STK_EN` are
  restored.
- **`paging`:** 32 × 2 MiB leaves.
- **`timer`:** 1.3 M host IRQs replayed into 64 tenant threads on 32 CPUs.
- **Leak counters:** `pinned_pages`, `table_pages` and `vms` read 0
  afterwards.

`CR3_NOFLUSH` is still untested, since the host has no PCID.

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

All numbers in this section are from bare metal on 2026-12-16:

- **Host:** AMD Ryzen 9 7950X (Zen 4), microcode 0xa60120a, Linux 7.3.8,
  THP `madvise`, `perf_event_paranoid=1`.
- **Binaries:** built from `350b35465`.
- **Module:** `offscript_ring.ko` loaded with `devmode=0666`.
- **Mitigations:** the host kernel enables SRSO (Safe RET), TSA (`VERW`)
  and vmscape (IBPB before exit to userspace). The module applies the same
  ones on every excursion (see Excursion).

`pinned_pages`, `table_pages` and `vms` read 0 after every run below.
`crates/unikernel-ring-kmod/scripts/bare-metal-bench.sh` runs all of it
(the module stress suite, `ring_vs_kvm_bench`, `ring_bench`,
`http_binary_streaming`, the `examples/http/ssr.js` comparison and
`density_bench` at 100 and 300 VMs) once the module is loaded, then prints
the module counters to check before `rmmod`.

### Op cache and round trips

`ring_vs_kvm_bench` takes
`[--only native|ring|kvm] [--pmu] [--mix default|ilp] [--kvm-cpl3]`. It runs
one generated op-cache workload in three modes:

- natively;
- as a ring tenant;
- as a KVM guest (identity-mapped long mode, CPL0 by default).

The workload is a chain of 32 functions, about 2,000 instructions and about
9–10 KiB. All three modes must compute the same result.

`--pmu` reads `cycles`, `instructions` and the raw `de_src_op_disp` umasks
(`0x1aa` decoder, `0x2aa` op cache, `0x4aa` loop buffer) in-process. The KVM
counters are opened with `exclude_host` (the SVM Guest-Only bit), so they
count the guest alone, not KVM_RUN's entry, exit and host interrupts. With
`perf_event_paranoid >= 2` only user mode can be counted; `--kvm-cpl3` then
runs the KVM guest at CPL3. The other way to count is
`perf stat -e cycles,instructions,de_src_op_disp.op_cache,de_src_op_disp.loop_buffer,de_src_op_disp.decoder`
on one mode at a time.

`taskset -c 8`, 200,000 iterations, 3 runs per mix:

| Mix | Mode | IPC | Op cache | ns/iteration |
| --- | --- | ---: | ---: | ---: |
| `ilp` | native | 5.45 | 92.3–92.4% | 72.2–73.2 |
| `ilp` | ring tenant (CPL3) | 5.41–5.44 | 92.3% | 72.4–73.7 |
| `ilp` | KVM guest (CPL0) | 3.20 | 0.0% | 122.9–123.1 |
| `default` | native | 3.41–3.42 | 92.7% | 111.6–111.9 |
| `default` | ring tenant (CPL3) | 3.40–3.41 | 92.7% | 111.4–113.1 |
| `default` | KVM guest (CPL0) | 2.86–3.39 | 0.0% | 113.1–133.5 |

The KVM guest gets no op-cache ops at all: 0 out of 4.2 × 10⁸ on every run.
`perf stat -e instructions:G,r1aa:G,r2aa:G,instructions:H,r1aa:H,r2aa:H`
over a whole `--only kvm` run agrees: 0 `r2aa:G`, while host mode on the
same thread delivers 1.9 × 10⁸ op-cache ops. The ring tenant keeps the op
cache and matches native in every column. The `default` mix is
dependency-bound, so there KVM loses 1–20% instead of 70%.

Round trips (6 runs), in ns:

| Path | ns |
| --- | ---: |
| Ring SYSCALL hypercall to the VMM and back | 2,031–2,049 |
| Ring OUT (#GP) hypercall to the VMM and back | 2,199–2,214 |
| Ring in-kernel syscall (`SET_FAULT_HANDLER`) | 875–882 |
| KVM `KVM_EXIT_IO` | 3,625–3,653 |
| KVM in-kernel CPUID exit | 681–683 |
| `getppid` | 234–235 |

The QEMU test VM measured 1,540 ns for the ring's VMM round trip and 900 ns
for its in-kernel round trip. The in-kernel path costs the same on bare
metal. The paths that return to the VMM cost about 500 ns more, which fits
the IBPB that vmscape adds before each exit to userspace. This host enables
it; the QEMU guest's setting was not checked.

The real unikernel on KVM gets no op cache either (next section), so the
ring's op-cache advantage is real on this host. Still open: the QEMU test
VM's own guest-mode code got 92% from its virtual PMU. These made no
difference to the bench's KVM guest:

- CR4 PGE/OSXSAVE/SMEP/SMAP/FSGSBASE/PKE;
- EFER NXE/AutoIBRS;
- THP backing;
- an in-kernel irqchip (AVIC).

The bench keeps its `KVM_CR4_OR`, `KVM_EFER_OR` and `KVM_IRQCHIP` knobs for
this investigation.

### Unikernel workloads

`crates/unikernel-vmm/src/bin/ring_bench.rs` runs the same images on both
backends, alternating them each round, and reads the perf counters around
each measured region:

- `js`: the ES2025 object-graph GC stress from `tests/fixed_gc_heap.rs`, one
  `run_cwasm_once` with 64 MiB Slot 3;
- `card`: the Wasm GC card-marking stress from the same file;
- `warm`: a request-loop VM (L0 + L1, `module_host` map lookup) serving
  stateful turns, then `reset_to_template` + one turn.

By default the counters cover the whole measured region (user + kernel +
guest), which includes the VMM. `--kvm-pmu guest` opens the KVM column's
counters with `exclude_host` instead, so they count the guest alone.

The table combines three sources:

- `ring_bench --rounds 5` on CPU 8, run twice (once with
  `--kvm-pmu guest`). Each round has 10,000 warm turns and 1,000 resets per
  backend.
- Two extra `--only warm` passes for the reset rows.
- Host userspace: `offscript run` of the same script compiled with
  `compile --wasm`, under `perf stat` (whole process, 6 runs).

| Workload | Host userspace | KVM | Ring |
| --- | ---: | ---: | ---: |
| JS GC stress, in-script time | 141–142 ms | 252 ms | 169 ms |
| JS GC stress, wall per one-shot VM | — | 274 ms | 177 ms |
| JS GC stress, guest call cycles | — | 1,138–1,140 M | 765–767 M |
| JS GC stress, IPC / op cache, measured region | 4.75 / 98.0% (whole process) | 3.13 / 0.8% | 4.67–4.68 / 95.9–96.0% |
| JS GC stress, IPC / op cache, KVM guest alone | — | 3.31 / 0.0% | — |
| Wasm GC card stress, wall per one-shot VM | — | 18–21 ms | 5.4 ms |
| Wasm GC card stress, guest call cycles | — | 31.0–31.1 M | 22.8 M |
| Wasm GC card stress, IPC / op cache, measured region | — | 2.62 / 5.3% | 3.78 / 95.8% |
| Wasm GC card stress, IPC / op cache, KVM guest alone | — | 3.31 / 0.0% | — |
| warm turn, p50 / p99 | — | 9 / 15–16 µs | 8 / 12–13 µs |
| warm turns, op cache (region; KVM guest alone) | — | 5.7%; 0.0% | 35.2–35.5% |
| `reset_to_template` + turn, p50 / p99, ring VMs only in the process | — | — | 231–258 / 268–289 µs |
| `reset_to_template` + turn, p50 / p99, alternating with KVM VMs | — | 71 / 80–83 µs | 287–411 / 321–443 µs |

- **One-shot overhead:** on KVM, 10–15 ms of each one-shot wall time falls
  outside `vm_setup_micros` and `kvm_run_micros` (VM creation and teardown).
  On the ring it is 0.2–2.1 ms.
- **Instruction counts:** the guest executes 4.20–4.25 G instructions for the
  script, against 3.56 G for the whole host-userspace process.
- **Reset spread:**
  - With only ring VMs in the process, ring resets measure 231–258 µs p50.
  - With KVM VMs alternating in the same process (`ring_bench`'s default),
    they measure 409–411 µs, and one earlier pass gave 287 µs.
  - KVM measures 71 µs either way.
  - The prebuilt `ring_bench` and the one rebuilt with `--kvm-pmu` give
    the same numbers, so the spread is not a build difference. Its cause is
    not established.
- **Why ring resets are slower:** each request after a reset re-faults every
  page it touches through the module (see Cost).

`http_binary_streaming` (`WarmVm`, best of the test's iterations, CPUs 8–9;
4/4 pass on each backend):

| Turn | KVM | Ring |
| --- | ---: | ---: |
| binary echo 16 B | 53 µs | 44 µs |
| binary echo 4 KiB | 55 µs | 48 µs |
| binary echo 128 KiB | 150 µs (833 MiB/s) | 112 µs (1,116 MiB/s) |
| binary echo 1000 KiB | 452 µs (2,161 MiB/s) | 386 µs (2,530 MiB/s) |
| classic `Response.json` | 21 µs | 19 µs |
| SPSC `Response.json` burst p50 / p99 | 7.1 / 13.3 µs | 4.9 / 10.6 µs |
| async turn with 2 outbound fetches | 303 µs | 378 µs |

In the QEMU test VM the ring measured less on the same turns (16 B echo
18 µs, `Response.json` 7 µs). The cause of the difference is not
established.

### HTTP end to end

`crates/unikernel-ring-kmod/scripts/http-backend-bench.sh` serves one app
three ways, driven by `http-bench` (3 runs, 5 s, 8 clients per worker):

- host userspace `offscript serve`;
- `offscript vm serve` on KVM;
- `offscript vm serve` on the ring.

By default the server runs on CPUs 12–15 and `http-bench` on CPUs 6–11, the
other CCD, on cores the server's threads don't share as SMT siblings. The
default app is `examples/http/ssr.js`: a dependency-free SSR page in the
shape of a Hono + Preact app (router, `h()` vnodes, `renderToString` with
escaping). Its `/ssr?category=compute` page renders 20 rows and hashes each
item. `vm serve` gets a freshly prewarmed `--cache-dir`: a `~/.cache` engine
built by an older tree fails at the first lazy engine call (the RegExp
engine refuses a module compiled without intra-module inlining).

`examples/http/ssr.js` `/ssr?category=compute`, medians of 3 runs (RSS after
the run; `offscript serve` holds the compiler):

| Server | 1 worker: req/s, p50 / p99 | 4 workers: req/s, p50 / p99 | RSS, 4 workers |
| --- | ---: | ---: | ---: |
| `offscript serve` | 4,558, 1.91 / 2.20 ms | 17,569, 2.00 / 2.30 ms | 90.6 MiB |
| `offscript vm serve`, KVM | 2,925, 2.69 / 3.11 ms | 6,416, 4.39 / 13.55 ms | 117.4 MiB |
| `offscript vm serve`, ring | 4,210, 1.87 / 2.17 ms | 8,556, 3.35 / 9.83 ms | 116.0 MiB |

Against host userspace, the ring serves 92% of the requests with 1 worker
and 49% with 4; KVM serves 64% and 37%. The 4-worker loss comes from
`vm serve` itself (see the next section).

### Real application: Hono + Zod + Preact

The app is the `docs/benchmarks.md` storefront:

- Hono 4.13.24, Zod 3.25.76, Preact 10.29.8 and preact-render-to-string
  6.8.3, unmodified, from `node_modules/`;
- a logging middleware, `GET /fixed`, the 12-card
  `GET /ssr?category=compute`, and `POST /json`, which validates a 1 KB body
  with Zod `.parse()`.

`vm serve` compiles its input as one classic script, not an ES module graph.
So `app.mjs` is bundled with esbuild 0.27.2
(`--bundle --format=iife --platform=neutral --main-fields=module,main --conditions=import`)
into a 220 KB script. The script ends with
`serve(function(req) { return globalThis.__honoApp.fetch(req); })`. The same
script runs in all three modes:

- **Host userspace:** `offscript compile --runtime http` (a standalone
  executable that does not hold the compiler).
- **`vm serve` on KVM and on the ring:** a `.uksnap` from
  `offscript vm snapshot --http`.

A fourth row runs the unbundled `app.mjs` through `compile --runtime http`,
as `docs/benchmarks.md` does. All four return byte-identical bodies and the
same `content-type` and `x-app` headers:

- SSR: 3,489 B (the `docs/benchmarks.md` copy of the app measured 3,487 B;
  its exact source is not on this host);
- JSON: 88 B;
- `/fixed`: 13 B.

Method, following `scripts/bench-http-node-compare.py`, for each server
start:

1. Start a fresh server for each mode, worker count, route and repetition.
   Modes are interleaved, in an order rotated per repetition.
2. Send one correctness request.
3. Read the idle RSS: VmRSS summed over the process tree.
4. Warm up for 2 s at 32 connections.
5. Run the timed window for 5 s.
6. Read the peak RSS: VmHWM summed over the process tree.

Two layouts:

- **1 worker:** the server on CPU 12, one `http-bench` on CPUs 6–7, 32
  connections.
- **4 workers:** the server on CPUs 12–15, three `http-bench` processes on
  CPUs 6–7, 8–9 and 10–11, 128 connections.

Values are medians of 3. Within each configuration, req/s varied by at most
2.0% (1.2% outside the unbundled host rows).

1 worker:

| Route | Server | req/s | p50 / p99 (ms) | Idle → peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: |
| `GET /ssr` | host, unbundled `app.mjs` | 5,325 | 6.34 / 8.24 | 42.6 → 43.4 |
| | host, bundle | 5,426 | 6.33 / 8.11 | 41.3 → 42.0 |
| | `vm serve`, ring | 3,294 (61%) | 9.73 / 12.24 | 106.4 → 106.8 |
| | `vm serve`, KVM | 2,566 (47%) | 12.35 / 14.77 | 105.3 → 105.9 |
| `POST /json` | host, unbundled `app.mjs` | 33,729 | 0.78 / 1.68 | 43.4 → 44.0 |
| | host, bundle | 34,042 | 0.78 / 1.61 | 40.9 → 41.5 |
| | `vm serve`, ring | 7,823 (23%) | 4.09 / 7.12 | 106.0 → 106.6 |
| | `vm serve`, KVM | 7,287 (21%) | 4.38 / 7.27 | 105.1 → 106.0 |
| `GET /fixed` | host, unbundled `app.mjs` | 57,182 | 0.49 / 0.92 | 42.6 → 43.2 |
| | host, bundle | 56,603 | 0.50 / 0.85 | 40.9 → 41.7 |
| | `vm serve`, ring | 10,280 (18%) | 3.21 / 5.44 | 105.7 → 106.1 |
| | `vm serve`, KVM | 9,656 (17%) | 3.44 / 5.91 | 104.8 → 105.5 |

4 workers:

| Route | Server | req/s | p50 / p99 (ms) | Idle → peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: |
| `GET /ssr` | host, unbundled `app.mjs` | 20,974 | 5.39 / 11.19 | 51.3 → 56.6 |
| | host, bundle | 21,277 | 5.33 / 10.95 | 48.5 → 54.2 |
| | `vm serve`, ring | 8,686 (41%) | 11.93 / 45.33 | 114.6 → 131.8 |
| | `vm serve`, KVM | 6,618 (31%) | 17.15 / 59.39 | 116.5 → 134.8 |
| `POST /json` | host, unbundled `app.mjs` | 137,391 | 0.82 / 1.76 | 51.4 → 55.9 |
| | host, bundle | 139,143 | 0.82 / 1.61 | 48.5 → 53.7 |
| | `vm serve`, ring | 31,056 (22%) | 3.72 / 12.76 | 110.3 → 127.4 |
| | `vm serve`, KVM | 24,060 (17%) | 4.41 / 18.56 | 112.2 → 129.7 |
| `GET /fixed` | host, unbundled `app.mjs` | 240,720 | 0.52 / 1.01 | 50.6 → 55.3 |
| | host, bundle | 241,450 | 0.49 / 0.88 | 48.4 → 53.3 |
| | `vm serve`, ring | 49,873 (21%) | 2.19 / 8.21 | 109.0 → 126.2 |
| | `vm serve`, KVM | 41,514 (17%) | 2.71 / 9.81 | 112.1 → 130.1 |

Percentages are relative to the host bundle. The unbundled host row
reproduces `docs/benchmarks.md` (20,937 / 137,655 / 240,155 req/s at
4 workers). The ring beats KVM on every route: by 6–28% at 1 worker and by
20–31% at 4. Both VM modes stay well behind host userspace. Idle, the
`vm serve` processes take 105–106 MiB with 1 worker and 109–117 MiB with 4,
against 41–51 MiB for host userspace. Under load at 4 workers they grow by
17–18 MiB.

A second pass (1 repetition) sampled each server thread's CPU time over the
5 s window. It also tried two variants: polling off (`--spsc-spin-us 0`) on
the same CPUs, and twice the cores.

| Configuration | SSR ring | SSR KVM | JSON ring | JSON KVM | Host userspace SSR / JSON |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 worker, CPU 12 (one CPU: `vm serve` turns the SPSC ring off) | 3,286 | 2,568 | 7,839 | 7,267 | 5,438 / 34,063 |
| 1 worker, CPUs 12–13 (SPSC ring on) | 4,306 | 3,123 | 17,479 | 15,446 | 5,447 / 34,148 |
| 4 workers, CPUs 12–15 | 8,699 | 6,636 | 30,946 | 24,297 | 21,310 / 138,851 |
| 4 workers, CPUs 12–15, `--spsc-spin-us 0` | 13,970 | 10,744 | 38,146 | 35,036 | — |
| 4 workers, CPUs 8–15 | 15,544 | 11,382 | 52,053 | 45,635 | 21,284 / 139,163 |

- **Spinning producers on the workers' cores.** `vm serve` pins one vCPU
  thread per worker. With the SPSC ring on, each worker also gets a
  `vm-spsc-producer` thread that spin-polls for up to 100 µs on the
  *other* allowed CPUs. With 4 workers on 4 CPUs, those CPUs are the other
  workers' vCPU cores. In the SSR window the producers used 7.1 (ring) and
  7.4 (KVM) of the 20 CPU-seconds, and each vCPU thread got 2.9. Turning
  the polling off gives the ring +61% on SSR and +23% on JSON, and KVM +62%
  and +44%.
- **Recommendation:** `vm serve` should not spin producers on cores where
  other workers' vCPUs are pinned.
- **Per-request cost.** SSR with 1 worker on CPUs 12–13 costs 231 µs of
  vCPU-thread time per request on the ring and 320 µs on KVM. Host
  userspace spends 179 µs for the whole request. The guest's share follows
  the op-cache result above.
- **Fixed per-request overhead.** For the cheap routes `vm serve` adds about
  25 µs of vCPU-thread time per request (`/json`: 51 µs against 26 µs), plus
  the front end's tokio threads.

### Density

`density_bench VMs workers turns` reports deltas of the forked worker
processes, per VM:

| Per VM | KVM, 100 VMs / 4 workers | Ring, 100 / 4 | KVM, 300 / 8 | Ring, 300 / 8 |
| --- | ---: | ---: | ---: | ---: |
| idle: PSS / private dirty | 12.9 / 13.1 KiB | 36.9 / 21.1 KiB | 12.6 / 12.5 KiB | 23.5 / 17.8 KiB |
| after requests: PSS / private dirty | 246.0 / 192.3 KiB | 401.6 / 294.1 KiB | 215.0 / 191.6 KiB | 330.3 / 290.9 KiB |
| after reclaim: PSS / private dirty | 28.6 / 13.3 KiB | 126.4 / 21.3 KiB | 23.3 / 12.7 KiB | 56.6 / 17.9 KiB |
| all turns, including turn-1 CoW faults | 28,794 req/s | 55,022 req/s | 52,977 req/s | 99,627 req/s |
| warm turns | 264,550 req/s | 344,828 req/s | 492,611 req/s | 616,016 req/s |
| warm `KVM_RUN` p50 / p99 | 11 / 28 µs | 8 / 17 µs | 11 / 26 µs | 8 / 21 µs |
| zero-mmap hot-swap: swap / swap + request p50 | 23 / 81 µs | 43 / 241 µs | 23 / 81 µs | 43 / 234 µs |
| layered hot-swap: swap / swap + request p50 | 23 / 82 µs | 342 / 472 µs | 23 / 81 µs | 347 / 477 µs |

Every run ends with all tenants serving clean turn-1 requests after
reclaim.

- **Throughput:** the ring serves the first turns, which take the CoW
  faults, 1.9× as fast as KVM, and warm turns 1.25–1.3× as fast.
- **Memory:** the ring keeps more memory per VM.
  - Its PSS also includes the Slot 0 shmem pages that each worker faults in
    lazily: `fork()` does not copy a shared mapping's page tables.
  - Private dirty is therefore the per-VM comparison.
  - The remaining ring excess is Slot 3, where every page a request touches
    becomes a private copy (see Memory).
- **Hot-swaps:** they cost the ring 3× (zero-mmap) to 6× (layered) as much
  as KVM, because they remap Slot 1 and Slot 3 and then refault.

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
    the dirty pages back: `reset_to_template` + turn takes 231–411 µs p50
    on the ring against 71 µs on KVM (bare metal).
  - Every Slot 3 page a VM touches is pinned writable and so becomes a
    private copy, even when only read: 291–294 KiB private dirty per VM
    after requests in `density_bench`, against 192 KiB on KVM.
  - Hot-swaps remap Slot 1 and Slot 3 and then refault (234–241 µs swap +
    request p50, 81 µs on KVM).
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
