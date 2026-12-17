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

The ABI is version 1. Ioctls `0x06`–`0x08` (slot templates and the dirty
log) were added later without a version bump: an older module answers them
with `ENOTTY`, and the VMM then takes the fallback described under Host. The
C header and the Rust mirror are byte-identical `#[repr(C)]` structures. The
header asserts every size and offset with `_Static_assert`, the module with
`BUILD_BUG_ON`, and the Rust side with `const` assertions:

| struct | size | fields (offset) |
| --- | --- | --- |
| `RingMemSlot` | 32 | slot 0, flags 4, guest_phys_addr 8, memory_size 16, userspace_addr 24 |
| `RingInvalRange` | 16 | guest_virt_addr 0, size 8 (`!0` = all) |
| `RingRegs` | 160 | rax..r15 0..120, rip 128, rflags 136, fs_base 144, gs_base 152 |
| `RingFaultFrame` | 192 | vector 0, error_code 8, cr2 16, reserved 24, regs 32 |
| `RingRun` | 240 | regs 0, immediate_exit 160, cpl3_fault_handler_rip 168, exit_reason 176, hypercall_port 180, hypercall_arg 184, exception_vector 188, exception_error_code 192, fault_addr 200, hw_pf_resolved 208, hw_pf_2m_installed 216, cpl3_faults_vectored 224, host_irqs_handled 232 |
| `RingSlotTemplate` | 24 | slot 0, flags 4 (`TEMPLATE_ENABLE`; 0 detaches), template_userspace_addr 8, template_size 16 |
| `RingResetDirty` | 16 | slot 0, flags 4 (`RESET_RECLAIM`), pages_reset 8 (out) |
| `RingDirtyLog` | 24 | slot 0, flags 4 (`DIRTY_CLEAR`), bitmap_userspace_addr 8, bitmap_size 16 |

The ioctls use magic `0xAF`:

| ioctl | number |
| --- | --- |
| `GET_API_VERSION` | `0xAF00` |
| `SET_MEM_SLOT` | `0x4020AF01` |
| `SET_GUEST_PML4` | `0x4008AF02` |
| `INVAL_RANGE` | `0x4010AF03` |
| `RUN` | `0xC0F0AF04` |
| `RUN_MMAP` | `0xAF05` (run on the `mmap`ed 4 KiB run page) |
| `SET_SLOT_TEMPLATE` | `0x4018AF06` |
| `RESET_DIRTY` | `0xC010AF07` |
| `GET_DIRTY_LOG` | `0xC018AF08` |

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
- **Dirty log.** Every writable slot keeps a bitmap, one bit per 4 KiB page.
  Without a template, a page is logged when the tenant maps it writable (its
  first read or write after a clear): a superset of the pages it writes.
  `GET_DIRTY_LOG` copies the bitmap out; with `DIRTY_CLEAR` it also clears it
  and write-protects the logged pages again. `INVAL_RANGE` keeps the bits;
  `SET_MEM_SLOT` starts over.
- **Slot templates.** `SET_SLOT_TEMPLATE` attaches a read-only template
  (`PROT_READ`, `MAP_SHARED`, such as the L1 snapshot memfd) to a writable
  slot backed by private memory (`MAP_PRIVATE` of the template file, or
  anonymous). The tenant then sees page `p` as:
  - the slot's own page, when the VMM already holds it as private anonymous
    memory at the tenant's first touch (after the attach, a reclaim or an
    `INVAL_RANGE`); the page is logged dirty;
  - otherwise the template page (zeros past `template_size`), mapped
    read-only and shared by every VM. The first write copies it into the
    slot's own page, which stays pinned, and logs `p`. Only tenant writes
    (and module writes such as fault frames) are logged, so the log is
    exact.

  A template slot maps 4 KiB leaves only and tracks up to 3 tenant VAs per
  page (mode B aliases; an older alias is unmapped). It may not overlap
  another slot's memory (`EEXIST`). `SET_MEM_SLOT` on the slot detaches the
  template.
- **Resets.** `RESET_DIRTY` with flags 0 copies the template (zeros past it)
  back over every dirty page in place, write-protects each one at every
  tenant VA and clears the log. The private pages stay pinned and mapped, so
  the next turn reads them without faults and its first write to each takes
  one write-protect fault. `RESET_RECLAIM` instead drops every cached page of
  the slot (pins and mappings) and clears the log; the VMM then discards the
  private pages (`MADV_DONTNEED`) so the slot reads as the template again. In
  mode B, a reset that changes a guest page-table page (one the tenant wrote)
  also drops every shadow leaf, as `INVAL_RANGE` would.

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
| `ibpb_on_exit` (0644) | Request the vmscape IBPB before each return to the VMM, as KVM does. Default `N` (see Excursion). |
| `pinned_pages`, `table_pages`, `vms` (0444) | Live totals across all VMs. Unload warns if any is nonzero. |
| `exits_fast`, `exits_slow` (0444) | Tenant exits handled with the tenant FPU state still loaded, and exits that had to save it first (a host event, or work that must sleep, such as pinning a page that is not resident). An exit that returns to the VMM counts as fast unless one of those happened. Cumulative since load. |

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

**`ibpb_on_exit`.** On a vmscape-affected host, Linux issues an IBPB before
returning to userspace after a KVM guest ran, so that branch predictions the
guest trained cannot steer the VMM. With `ibpb_on_exit=Y` the module sets
`x86_ibpb_exit_to_user` after each excursion the same way. The default is
`N`: ring tenants run verified, AOT-compiled Wasm, not arbitrary guest code,
and the barrier costs every return to the VMM. The IBPB on *entry*
(`X86_FEATURE_ENTRY_IBPB`, step 5 above) is unaffected. The parameter is
writable by root at run time; `ring_stress_test rtt` measures the round trip
both ways when it can write it.

**Fast path (hot FPU).** `ring_run()` does steps 1 and 3 (and the matching
`XSAVE` and `kernel_fpu_end()`) once per stretch of excursions, not once per
excursion: exits it handles in the kernel (in-kernel syscalls, faults on
pages it already holds, CPL3 fault delivery) run with IRQs off and the
tenant FPU state still loaded (`exits_fast`). Large tenant `INVLPG`s (more
than one 2 MiB table) take the slow way, to bound the IRQs-off time; deferred
unpins are batched (32 entries) and flushed when the section closes. It
closes the section for a host event, a pending signal or reschedule,
`immediate_exit`, and any exit whose handling must sleep (`exits_slow`).
Such a handler returns `RING_SLEEP`, or sets `vm->again`, before it changes
the registers or the run page; `ring_run()` then closes the section, flushes
the unpins it deferred, clears `again` and handles the same exit again from
the start. A slow pass that still asks to sleep kills the VM behind
`WARN_ON_ONCE`. Clearing `again` matters: left set, the slow pass of
`FAULT_RETURN` (or `INVLPG`) returned early and the tenant resumed after its
`syscall` (`ring_stress_test tfaultret`).

On bare metal, 100,000 in-kernel `SET_FAULT_HANDLER` round trips took
100,001 fast exits and 88–89 slow ones (host interrupts). In `tfpu`, a turn
that writes 64 template pages takes 65 fast and 65 slow exits the first time
(each first write pins on the slow path); after a `RESET_DIRTY` the same
turn takes 129 fast and 0–1 slow (the pages only need write access again).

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
from the snapshot template) and its translations are writable. Without a
slot template, every Slot 3 page a VM touches, even only by reading, therefore
becomes a private copy for that VM. With the template attached (every warm
VM restored from a snapshot, see Host), a page that is only read maps the
template's shared page read-only, and only written pages become private, as
on KVM. `tmpl` checks it: two VMs that read 2,048 template pages each add
4 KiB of anonymous memory, not 16 MiB. KVM still differs in two ways: it
gets coherence from MMU notifiers without pins, and its write tracking is
done by hardware dirty bits. Replacing the pins with
`mmu_interval_notifier`-based invalidation would need an IPI kick of the
running CPU, since the tenant TLB is flushed on every entry.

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
- **Slot 3 template and dirty log** (`WarmVm`, `crates/unikernel-vmm/src/snapshot.rs`):
  - Warm-VM Slot 3 stays a CoW `memfd` mapping of its snapshot. A ring VM
    restored from exactly a `MaterializedSnapshot` attaches that snapshot's
    read-only `MAP_SHARED` view as the Slot 3 template
    (`SET_SLOT_TEMPLATE`; `RingTemplate::Armed`). Clean pages are then read
    from the shared view by every VM, and the module logs exactly the pages
    the guest writes.
  - `reset_to_template` onto the same template is one `RESET_DIRTY` plus
    the vCPU and `ControlPage` reset: only the dirty pages are copied back,
    in place, and every other page stays mapped. `ring_bench`'s
    `reset_to_template` + turn went from 231–411 µs to 41 µs p50 (KVM:
    70 µs; see Benchmarks).
  - Hot-swaps onto another tenant, and idle reclaims, unpin with
    `RESET_DIRTY(RESET_RECLAIM)`, discard the private pages
    (`MADV_DONTNEED`, or a `MAP_FIXED` remap onto the new template's memfd),
    then attach the new template. A layered hot-swap, which scatters pages
    the template does not hold, detaches first (`RingTemplate::Detached`)
    and the next full reset re-attaches.
  - Delta snapshots (L1/L2) and dirty drains read the module's log with
    `GET_DIRTY_LOG` into a buffer the VM keeps (no allocation per
    request).
  - A module without the template ioctls (`ENOTTY` or `EINVAL`) gets the
    old path (`RingTemplate::Unavailable`): a reset is `MADV_DONTNEED` (or a
    `MAP_FIXED` remap onto the template) followed by `INVAL_RANGE(all)`,
    every page is reported dirty, and delta snapshots take the pages that
    `/proc/self/pagemap` reports as private anonymous copies
    (`hugepages::private_cow_page_bitmap`). Every host-side replacement of
    slot memory (reclaim, hot-swap, Slot 1 remap) ends with the same
    invalidation.
  - KVM stage-2 stats are unavailable on the ring.
- **Snapshot capture and restore:** the module owns the tenant FPU state and
  exposes no ioctl for it. vCPU state therefore moves between backends only
  at a hypercall boundary (`rip` right after `out dx, eax` or `syscall`),
  where the SysV ABI leaves no XMM register live.
  - A ring capture records the Ring 0 boot segments, the reset FPU state
    and the current TSC, so that it can restore on KVM.
  - **Known gap:** an HTTP L1 taken on the ring (`offscript vm snapshot
    --http` with the ring selected) does not serve on KVM: the first
    request ends in `unexpected VcpuExit in serve_request: Shutdown` (a
    triple fault). The L0's origin does not matter; an L1 taken on KVM
    serves on both backends. The pre-template Lane C build (`d2d10de4d`)
    fails the same way, so this is older than slot templates. Until it is
    fixed, take portable snapshots with `OFFSCRIPT_UNIKERNEL_BACKEND=kvm`.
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
  - With a template attached, a page the guest has not written since the
    last reset reads from the template's shared view, so a host write to
    the VMM's private page behind it would be invisible. The host writes
    such pages only through `ring_host_wrote_slot3()` (the SPSC mailbox
    reset and the console-length clear), which drops the module's cached
    pages (`INVAL_RANGE`, keeping the dirty log). Both write only when the
    page differs from what they need, so a VM whose console and mailbox are
    already clean pays nothing.
  - Without a template, resets use `MADV_DONTNEED` or a `MAP_FIXED` remap,
    and both are followed by `INVAL_RANGE(all)` before the host writes
    anything for the next run.
  - Hot-swaps always remap Slot 3 (KVM copies the dirty pages in place).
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
| `tmpl` | Template reads map the shared template page (anonymous and template-file slot memory); the first write copies and logs it |
| `tdirty` | `GET_DIRTY_LOG`, with and without `DIRTY_CLEAR` and a template |
| `treset` | `RESET_DIRTY` restores in place and write-protects; timings of the reset, the next turn, and `RESET_RECLAIM` + `MADV_DONTNEED` instead |
| `treclaim` | `RESET_RECLAIM` drops every pin and mapping of the slot |
| `tinval` | `INVAL_RANGE` on a template slot keeps the dirty bits |
| `talias` | Mode B aliases of one template page stay coherent across writes and resets |
| `tfaultret` | A demand commit onto a pinned template page at a VA with no shadow tables resumes through `FAULT_RETURN` (the fast pass's `again` flag) |
| `tfpu` | Tenant YMM0-15 survive in-kernel exits on the hot-FPU fast path; fast/slow exit counts |
| `terrors` | Template attach errors (overlap, read-only slot, size, flags) |
| `shstk` | A VMM with a user shadow stack enabled (`ARCH_SHSTK_ENABLE`) runs a `call`/`ret`/`push;ret` tenant 20,000 times per run mode; SSP and `SH_STK_EN` are unchanged afterwards. Skips without `user_shstk` |
| `leaks` | Counters back to zero |

`kill` and `churn` also run template VMs, and `rtt` also measures
`ibpb_on_exit` and the fast/slow split.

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

On bare metal (2026-12-16, the host described under Benchmarks), the v1
module passed all 20 tests of its suite with 0 failed checks (`paging`: 32 ×
2 MiB leaves; `timer`: 1.3 M host IRQs replayed into 64 tenant threads on 32
CPUs).

The v2 module (`0d396368d`, 29 tests) on the same host, run before and
after the benchmarks:

- **All 29 pass with 0 failed checks** on the second run. On the first,
  `paging` failed only its 2 MiB-leaf count (6 leaves for a 64 MiB THP slot,
  at least 16 expected; every fault resolved): the host could not supply
  huge pages at that moment (`/proc/buddyinfo` showed 4 free order-9 blocks
  in `Normal`, and 88% of compaction attempts had failed since boot). The
  second run, with 7 free order-9 blocks, got 23 leaves. The module installs
  a 2 MiB leaf only when THP backs the window.
- **`shstk`:** 40,000 excursions with the VMM's shadow stack on (real
  `user_shstk`). The tenant is unaffected, and SSP and `SH_STK_EN` are
  restored.
- **`timer` / `perf`:** 1.9 M and 2.1 M host IRQs replayed into 64 tenant
  threads on 32 CPUs.
- **`tmpl`:** two VMs reading 2,048 template pages each add 4 KiB of
  anonymous memory and 3,073 pins (shared template pages, not copies).
- **`treset`** (two runs): `RESET_DIRTY` restores 20 dirty pages in
  2.69–2.74 µs (135–137 ns/page) and 1,000 in 147.8–155.3 µs (148–155
  ns/page). The next turn, writing the 20 pages again, takes 19.5 µs: 904 ns
  per write-protect fault over a 1,385–1,401 ns round trip.
  `RESET_RECLAIM` + `MADV_DONTNEED` instead takes 9.4–9.6 µs, and its next
  turn 49.1–50.4 µs (2,387–2,447 ns per first-write fault).
- **`rtt`:** SYSCALL hypercall 1,566 ns, OUT 1,674–1,677 ns, in-kernel
  syscall 827 ns (100,001 fast exits, 88–89 slow).
- **`tfpu`:** see Fast path above.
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
warnings in the kernel log. The first column is the module before slot
templates (`350b35465`), the second the module and VMM with templates armed
(`0d396368d`):

| Binary | Before templates | With templates |
| --- | --- | --- |
| `--lib`, `tests::kvm_` (with templates also `ring_backend::`) | 14/14 | 18/18 |
| `http_binary_streaming` | 4/4 | 4/4 |
| `wasi_and_apps` | 4/4 (1 ignored) | 4/4 (1 ignored) |
| `fixed_gc_heap` | 9/9 | 9/9 |
| `density_bench 100 4 4` | all phases, every tenant response checked | — |
| `ring_bench --backends ring` | JS GC stress, Wasm GC card stress, warm loop | — |

`wasi_and_apps` is the suite that caught the stale `again` flag fixed in
`df77ed06d` (`unhandled CPL3 ring exception vec=6` at the fault entry's
`ud2`, once templates were armed); `tfaultret` now pins it in the stress
suite.

Three tests assert KVM-only mechanics and take a ring branch:

- `kvm_stage2_hugepages_slot0_and_cow_pss_invariant` checks that Slot 0 is
  backed by 2 MiB shmem pages (`ShmemPmdMapped`), then stops: the ring has
  no stage-2 tables to inspect.
- `kvm_l1_layered_custom_app_delta_snapshot_and_multiturn_request_loop`
  holds an armed ring (template attached) to the KVM bar of 150 µs for the
  first request after a reset, checks the measured request's drain count,
  and checks that the reset leaves Slot 3 equal to the template. Before
  templates it allowed 450 µs, because the ring re-faulted every page the
  request touched (201 µs measured in QEMU).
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

All numbers in this section are from bare metal on 2026-12-16, in two
passes on the same host:

- **Host:** AMD Ryzen 9 7950X (Zen 4), microcode 0xa60120a, Linux 7.3.8,
  THP `madvise`, `perf_event_paranoid=1`.
- **v1:** binaries and module built from `350b35465`: no slot templates
  (resets refault every page), the FPU section opened and closed on every
  excursion, the vmscape IBPB on every return to the VMM, and the SPSC
  `vm serve`.
- **v2:** binaries and module built from `0d396368d`
  (`offscript_ring.ko` sha256 `cdc64929…440d`), loaded with
  `devmode=0666`; `ibpb_on_exit=N`, `thp=Y`. Slot 3 templates with the
  dirty log and in-place reset, the hot-FPU fast path, and the v2
  `vm serve` (per-worker `SO_REUSEPORT` threads, request micro-batching,
  native ES modules).
- **Mitigations:** the host kernel enables SRSO (Safe RET), TSA (`VERW`)
  and vmscape (IBPB before exit to userspace after a KVM guest). The module
  applies SRSO and TSA on every excursion, and the vmscape IBPB only with
  `ibpb_on_exit=Y` (see Excursion).

Unless a table says otherwise, "ring" means v2. `pinned_pages`,
`table_pages` and `vms` read 0 after every run below.
`crates/unikernel-ring-kmod/scripts/bare-metal-bench.sh` runs most of it
(the module stress suite, `ring_vs_kvm_bench`, `ring_bench`,
`http_binary_streaming`, the `examples/http/ssr.js` comparison and
`density_bench` at 100 and 300 VMs) once the module is loaded, then prints
the module counters to check before `rmmod`. The v2 logs are in
`target/ring-bare-metal/v2-20261216-223445/` of the measuring worktree (not
committed).

### v1 → v2 at a glance

| Metric | Host userspace | KVM | Ring v1 | Ring v2 |
| --- | ---: | ---: | ---: | ---: |
| Hypercall round trip to the VMM (median) | — | 3,632 ns (`KVM_EXIT_IO`) | 2,031–2,049 ns | 1,446 ns |
| In-kernel round trip (median) | — | 683 ns (CPUID) | 875–882 ns | 774 ns |
| JS GC stress, in-script time | 141–143 ms | 253 ms | 169 ms | 170–171 ms |
| Warm `WarmVm` turn, p50 | — | 9 µs | 8 µs | 3 µs |
| `reset_to_template` + turn, p50 | — | 70 µs | 231–411 µs | 41 µs |
| `density_bench` private dirty per VM after requests, 100 / 300 VMs | — | 191–193 / 189–191 KiB | 294 / 291 KiB | 207 / 147 KiB |
| Hono `GET /ssr`, 4 workers | 21,211 req/s | 13,212 req/s | 8,686 req/s | 18,538 req/s |
| Hono `GET /fixed`, 4 workers | 239,683 req/s | 129,291 req/s | 49,873 req/s | 158,132 req/s |
| Hono `GET /fixed`, 4 workers, `--stateless-reset` | — | 8,867 req/s | — | 3,840 req/s |
| `examples/http/ssr.js`, 4 workers | 17,519 req/s | 11,878 req/s | 8,556 req/s | 17,304 req/s |

The host and KVM columns are the v2 pass. KVM's `vm serve` rows gained from
the same `vm serve` changes as the ring (v1 KVM: 6,618, 41,514 and 6,416
req/s); its other rows match v1 within 1–2%.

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

`taskset -c 8`, 200,000 iterations, 3 runs per mix (v2; v1 matched within
1%):

| Mix | Mode | IPC | Op cache | ns/iteration |
| --- | --- | ---: | ---: | ---: |
| `ilp` | native | 5.44–5.45 | 92.3% | 72.2–76.6 |
| `ilp` | ring tenant (CPL3) | 5.43–5.45 | 92.3% | 72.3–76.5 |
| `ilp` | KVM guest (CPL0) | 3.20 | 0.0% | 122.5–124.0 |
| `default` | native | 3.07–3.41 | 92.7% | 111.8–123.9 |
| `default` | ring tenant (CPL3) | 3.41 | 92.7% | 111.5–112.6 |
| `default` | KVM guest (CPL0) | 2.89–3.38 | 0.0% | 113.5–132.2 |

The KVM guest gets no op-cache ops at all: 0 out of 4.2 × 10⁸ on every run.
`perf stat -e instructions:G,r1aa:G,r2aa:G,instructions:H,r1aa:H,r2aa:H`
over a whole `--only kvm` run agrees: 0 `r2aa:G`, while host mode on the
same thread delivers 1.9 × 10⁸ op-cache ops. The ring tenant keeps the op
cache and matches native in every column. The `default` mix is
dependency-bound, so there KVM loses 1–20% instead of 70%. (The slowest
native and ring values are each one run's first measurement, before the
core reached its top clock.)

Round trips (6 runs per module, `ring_vs_kvm_bench`; median in brackets),
in ns:

| Path | v1 | v2 |
| --- | ---: | ---: |
| Ring SYSCALL hypercall to the VMM and back | 2,031–2,049 | 1,443–1,560 (1,446) |
| Ring OUT (#GP) hypercall to the VMM and back | 2,199–2,214 | 1,545–1,670 (1,546) |
| Ring in-kernel syscall (`SET_FAULT_HANDLER`) | 875–882 | 772–835 (774) |
| KVM `KVM_EXIT_IO` | 3,625–3,653 | 3,628–3,763 (3,632) |
| KVM in-kernel CPUID exit | 681–683 | 683–684 |
| `getppid` | 234–235 | 234–253 |

- **To the VMM:** v2 saves about 590 ns per round trip, and a hypercall
  now costs 40% of a `KVM_EXIT_IO`. The FPU section was already once per
  `RUN` for these exits, so the saving is the vmscape IBPB that v1 requested
  on every return (`ibpb_on_exit=N` now). The QEMU test VM, whose guest
  kernel did not enable vmscape, measured 1,540 ns in v1. `ibpb_on_exit` is
  root-writable, and this unprivileged pass did not toggle it:
  `ring_stress_test rtt` printed `(could not set ibpb_on_exit)` and measured
  1,566 / 1,563 ns with the parameter at `N` both times.
- **In the kernel:** v2 saves about 100 ns per in-kernel round trip (no
  `XSAVE`/`XRSTOR` and FPU section per exit), which brings it within 90 ns of
  KVM's in-kernel CPUID exit.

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

The table combines three sources (v2; v1 values from the first pass, same
method):

- `ring_bench --rounds 5` on CPU 8, run twice (once with
  `--kvm-pmu guest`). Each round has 10,000 warm turns and 1,000 resets per
  backend.
- Two extra `--only warm` passes for the reset rows, one per backend
  (`--backends ring`, `--backends kvm`).
- Host userspace: `offscript run` of the same script compiled with
  `compile --wasm`, under `perf stat` (whole process, 6 runs).

| Workload | Host userspace | KVM | Ring v1 | Ring v2 |
| --- | ---: | ---: | ---: | ---: |
| JS GC stress, in-script time | 141–143 ms | 253 ms | 169 ms | 170–171 ms |
| JS GC stress, wall per one-shot VM | — | 274–279 ms | 177 ms | 179 ms |
| JS GC stress, guest call cycles | — | 1,140.5–1,140.6 M | 765–767 M | 771.1–771.6 M |
| JS GC stress, IPC / op cache, measured region | 4.73 / 97.9% (whole process) | 3.12 / 0.8% | 4.67–4.68 / 95.9–96.0% | 4.64 / 95.9–96.0% |
| JS GC stress, IPC / op cache, KVM guest alone | — | 3.31 / 0.0% | — | — |
| Wasm GC card stress, wall per one-shot VM | — | 22.0–25.0 ms | 5.4 ms | 5.47–5.49 ms |
| Wasm GC card stress, guest call cycles | — | 30.97–31.04 M | 22.8 M | 23.14–23.16 M |
| Wasm GC card stress, IPC / op cache, measured region | — | 2.63 / 5.3% | 3.78 / 95.8% | 3.73–3.74 / 95.7% |
| Wasm GC card stress, IPC / op cache, KVM guest alone | — | 3.31 / 0.0% | — | — |
| warm turn, p50 / p99 | — | 9 / 15–16 µs | 8 / 12–13 µs | 3 / 3–4 µs |
| warm turns, op cache (region; KVM guest alone) | — | 5.2–5.3%; 0.0% | 35.2–35.5% | 46.5–48.2% |
| `reset_to_template` + turn, p50 / p99, one backend in the process | — | 70 / 88 µs | 231–258 / 268–289 µs | 41 / 47 µs |
| `reset_to_template` + turn, p50 / p99, alternating with the other backend | — | 69–70 / 80–81 µs | 287–411 / 321–443 µs | 41–42 / 52–53 µs |

- **Compute** is unchanged from v1 (within 1–2%): the GC stresses never
  leave the guest, and the ring keeps its 1.48× (JS) and 1.34× (card)
  advantage in guest cycles over KVM from the op cache. Host userspace is
  still 17% faster than the ring on the JS stress: it executes 3.56 G
  instructions for the whole process, the guest 4.20–4.26 G for the script.
- **Warm turns** went from 8 to 3 µs p50 on the ring (KVM 9 µs), with
  the turns' op-cache share up from 35% to 47–48%. The 5 µs were not broken
  down: the cheaper return to the VMM explains about 0.6 µs per hypercall,
  and the rest comes from the v2 module and VMM changes together (hot FPU,
  template-mapped Slot 3, in-place dirty-log reads).
- **Resets:** with the Slot 3 template, `reset_to_template` + turn is one
  `RESET_DIRTY` (the pages the previous turn dirtied, copied back in place)
  plus a turn whose reads hit still-mapped pages and whose first write to
  each page takes one write-protect fault. It takes 41 µs p50 on the ring
  against 70 µs on KVM: 5.6–10× faster than v1, and 1.7× faster than KVM.
  The v1 spread between ring-only and alternating processes (231–258 against
  287–411 µs) is gone. This turn writes no guest page table; one that does
  pays a full refault (see Stateless per-request reset under Real
  application).
- **One-shot overhead:** on KVM, 14–19 ms of each one-shot JS wall time and
  15–17 ms of each card run fall outside `vm_setup_micros` and
  `kvm_run_micros` (VM creation and teardown). On the ring it is 0.2–2.4 ms.

`http_binary_streaming` (`WarmVm`, best of the test's iterations, CPUs 8–9;
4/4 pass on each backend):

| Turn | KVM | Ring v1 | Ring v2 |
| --- | ---: | ---: | ---: |
| binary echo 4 KiB | 55 µs | 48 µs | 19 µs |
| binary echo 128 KiB | 149 µs (839 MiB/s) | 112 µs (1,116 MiB/s) | 76 µs (1,645 MiB/s) |
| binary echo 1000 KiB | 454 µs (2,151 MiB/s) | 386 µs (2,530 MiB/s) | 283 µs (3,451 MiB/s) |
| SPSC `Response.json` burst p50 / p99 | 6.6 / 14.8 µs | 4.9 / 10.6 µs | 4.6 / 9.6 µs |
| async turn with 2 outbound fetches | 381 µs | 378 µs | 264 µs |

The 16 B echo and the classic `Response.json` turn are no longer printed by
the test. KVM matches v1 within 1–2 µs (v1: 55, 150, 452 µs; SPSC 7.1 /
13.3 µs; the async turn 303 µs then). The ring's echo turns cost 2–3
hypercalls each, so they gain from the cheaper round trip, and its async
fetch turn is now faster than KVM's instead of 25% slower.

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
| `offscript serve` | 4,539, 1.78 / 2.20 ms | 17,519, 2.01 / 2.49 ms | 92.9 MiB |
| `offscript vm serve`, KVM | 3,037, 2.60 / 3.59 ms | 11,878, 2.54 / 6.32 ms | 117.7 MiB |
| `offscript vm serve`, ring | 4,461, 1.94 / 2.67 ms | 17,304, 1.78 / 4.17 ms | 116.3 MiB |
| v1: `offscript serve` | 4,558, 1.91 / 2.20 ms | 17,569, 2.00 / 2.30 ms | 90.6 MiB |
| v1: `vm serve`, KVM | 2,925, 2.69 / 3.11 ms | 6,416, 4.39 / 13.55 ms | 117.4 MiB |
| v1: `vm serve`, ring | 4,210, 1.87 / 2.17 ms | 8,556, 3.35 / 9.83 ms | 116.0 MiB |

Against host userspace, the ring now serves 98% of the requests with 1
worker and 99% with 4 (v1: 92% and 49%); KVM serves 67% and 68% (v1: 64%
and 37%). The 4-worker gap of v1 came from `vm serve`'s SPSC dispatcher,
which spun producer threads on the other workers' cores; v2's `vm serve`
has none (next section).

### `vm serve` in v2

`offscript vm serve` (`src/unikernel_vm.rs`, `serve`) changed between the two
passes (`d2d10de4d`, `0d396368d`):

- **Per-worker pinned threads.** Each `vm-worker-N` thread is pinned to one
  CPU of the process's affinity mask, binds its own `SO_REUSEPORT` listener
  (worker 0 resolves the port) and runs a `current_thread` tokio runtime
  with a `LocalSet`. It owns its `WarmVm` and runs it inline in the hyper
  service future: a request never crosses a queue, channel or thread to
  reach its VM. A FIFO semaphore leases the VM; requests read their bodies
  before taking it. The SPSC dispatcher and its spinning producer threads
  are gone (`--spsc-spin-us` is accepted and ignored).
- **Fewer copies per turn.** Ingress is encoded into a reused scratch buffer
  (at most 64 KiB retained); a flat reply is decoded without a copy
  (`Bytes::slice`); a byte body that ends within its first step is sent
  whole, with `content-length`. The guest side builds the egress without
  `Headers.forEach` or promise turns (`__es.vm_egress`).
- **Request micro-batching.** A stateful HTTP worker (not
  `--stateless-reset`) runs every request that is ready when its VM becomes
  free in one VM turn, 1 to 32 of them, with no added delay: requests that
  arrive while a turn blocks the worker thread wait in their socket buffers
  and are all woken by the next I/O poll. A worker with one open connection
  skips the queue. See
  [`docs/vm-serve-request-batching.md`](vm-serve-request-batching.md) for the
  protocol, semantics and the batch-on/off A/B; in the Hono runs below one
  VM exit carries 27–30 requests under load.
- **Native ES modules.** `vm serve` and `vm snapshot` accept an entry with
  imports or exports (`app.mjs` plus `node_modules/`). The guest's dynamic
  backend links the module graph during `$init`, so the whole graph lands in
  the L1 template; no bundler is needed. The app's default export (a Hono
  app, or anything with `fetch`) is served.
- **Stateless mode.** `--stateless-reset` rewinds the VM to its template
  after each reply has gone out, one request per turn. On the ring with
  templates, that rewind is one `RESET_DIRTY`.

### Real application: Hono + Zod + Preact

The app is the `docs/benchmarks.md` storefront:

- Hono 4.13.24, Zod 3.25.76, Preact 10.29.8 and preact-render-to-string
  6.8.3, unmodified, from `node_modules/`;
- a logging middleware, `GET /fixed`, the 12-card
  `GET /ssr?category=compute`, and `POST /json`, which validates a 1 KB body
  with Zod `.parse()`.

It runs in six modes:

- **Host userspace**, `offscript compile --runtime http` (a standalone
  executable that does not hold the compiler), once from the unbundled
  `app.mjs` (as `docs/benchmarks.md` does) and once from an esbuild 0.27.2
  bundle (`--bundle --format=iife --platform=neutral
  --main-fields=module,main --conditions=import`, 220 KB, ending in
  `serve(function(req) { return globalThis.__honoApp.fetch(req); })`).
- **`vm serve` on the ring and on KVM**, each from a `.uksnap` of the same
  bundle (L1: 769 pages) and of the unbundled `app.mjs` with its
  `node_modules/` (L1: 3,308 pages), made with `offscript vm snapshot
  --http`. v1 could only serve the bundle. Both backends serve the **same
  snapshot files**, taken with `OFFSCRIPT_UNIKERNEL_BACKEND=kvm`: an HTTP L1
  taken on the ring does not serve on KVM (see Host, Snapshot capture and
  restore).

Every server start returned byte-identical bodies with the same
`content-type` and `x-app` headers: SSR 3,489 B (the `docs/benchmarks.md`
copy of the app measured 3,487 B; its exact source is not on this host),
JSON 88 B, `/fixed` 13 B.

Method, following `scripts/bench-http-node-compare.py`, for each server
start:

1. Start a fresh server for each mode, worker count, route and repetition.
   Modes are interleaved, in an order rotated per repetition.
2. Send one correctness request (status, body bytes, headers).
3. Read the idle RSS: VmRSS summed over the process tree.
4. Warm up for 2 s with the timed window's clients and connections (v1
   warmed up with 32 connections).
5. Run the timed window for 5 s.
6. Read the peak RSS: VmHWM summed over the process tree.

Two layouts:

- **1 worker:** the server on CPU 12, one `http-bench` on CPUs 6–7, 32
  connections.
- **4 workers:** the server on CPUs 12–15, three `http-bench` processes on
  CPUs 6–7, 8–9 and 10–11 (43 + 43 + 42 connections); req/s is their sum,
  p50 and p99 the highest of the three.

Values are medians of 3. Within each configuration req/s varied by at most
2.1% (108 server starts, no errors).

1 worker:

| Route | Server | req/s | p50 / p99 (ms) | Idle → peak RSS (MiB) | VM µs / request |
| --- | --- | ---: | ---: | ---: | ---: |
| `GET /ssr` | host, unbundled `app.mjs` | 5,303 | 6.38 / 8.03 | 41.9 → 43.3 | |
| | host, bundle | 5,344 | 6.32 / 7.79 | 40.3 → 41.5 | |
| | `vm serve`, ring, bundle | 4,653 (87%) | 7.45 / 10.59 | 105.4 → 110.3 | 203 |
| | `vm serve`, ring, `app.mjs` | 4,582 (86%) | 7.78 / 10.50 | 114.3 → 118.8 | 206 |
| | `vm serve`, KVM, bundle | 3,331 (62%) | 10.61 / 14.49 | 104.3 → 106.9 | 289 |
| | `vm serve`, KVM, `app.mjs` | 3,305 (62%) | 10.69 / 14.85 | 112.2 → 114.4 | 291 |
| `POST /json` | host, unbundled `app.mjs` | 33,430 | 0.79 / 1.71 | 41.6 → 43.1 | |
| | host, bundle | 33,810 | 0.79 / 1.62 | 38.6 → 41.2 | |
| | `vm serve`, ring, bundle | 23,316 (69%) | 1.33 / 2.46 | 105.0 → 109.3 | 33 |
| | `vm serve`, ring, `app.mjs` | 22,182 (66%) | 1.41 / 2.58 | 113.9 → 118.3 | 35 |
| | `vm serve`, KVM, bundle | 19,135 (57%) | 1.59 / 3.12 | 104.1 → 106.5 | 42 |
| | `vm serve`, KVM, `app.mjs` | 18,056 (53%) | 1.66 / 3.25 | 112.2 → 114.2 | 45 |
| `GET /fixed` | host, unbundled `app.mjs` | 57,227 | 0.49 / 0.93 | 41.7 → 43.0 | |
| | host, bundle | 56,903 | 0.50 / 0.85 | 39.0 → 41.4 | |
| | `vm serve`, ring, bundle | 38,324 (67%) | 0.81 / 1.38 | 104.8 → 108.9 | 16 |
| | `vm serve`, ring, `app.mjs` | 37,566 (66%) | 0.82 / 1.42 | 110.9 → 116.4 | 17 |
| | `vm serve`, KVM, bundle | 31,697 (56%) | 0.98 / 1.72 | 104.1 → 106.3 | 22 |
| | `vm serve`, KVM, `app.mjs` | 30,671 (54%) | 1.01 / 1.81 | 109.8 → 113.0 | 23 |

4 workers:

| Route | Server | req/s | p50 / p99 (ms) | Idle → peak RSS (MiB) | VM µs / request |
| --- | --- | ---: | ---: | ---: | ---: |
| `GET /ssr` | host, unbundled `app.mjs` | 20,881 | 5.44 / 11.02 | 50.6 → 55.6 | |
| | host, bundle | 21,211 | 5.38 / 10.87 | 48.1 → 54.0 | |
| | `vm serve`, ring, bundle | 18,538 (87%) | 6.57 / 13.89 | 106.3 → 125.0 | 205 |
| | `vm serve`, ring, `app.mjs` | 17,825 (84%) | 6.77 / 14.35 | 115.1 → 133.1 | 214 |
| | `vm serve`, KVM, bundle | 13,212 (62%) | 9.22 / 19.20 | 105.3 → 127.7 | 292 |
| | `vm serve`, KVM, `app.mjs` | 13,053 (62%) | 9.25 / 19.58 | 113.3 → 148.2 | 296 |
| `POST /json` | host, unbundled `app.mjs` | 137,198 | 0.83 / 1.79 | 51.3 → 56.0 | |
| | host, bundle | 137,946 | 0.83 / 1.61 | 46.9 → 53.4 | |
| | `vm serve`, ring, bundle | 93,747 (68%) | 1.28 / 2.91 | 106.0 → 121.2 | 34 |
| | `vm serve`, ring, `app.mjs` | 88,894 (64%) | 1.37 / 3.08 | 115.1 → 131.8 | 36 |
| | `vm serve`, KVM, bundle | 76,743 (56%) | 1.58 / 3.54 | 105.2 → 124.7 | 43 |
| | `vm serve`, KVM, `app.mjs` | 72,261 (52%) | 1.68 / 3.90 | 113.2 → 147.2 | 46 |
| `GET /fixed` | host, unbundled `app.mjs` | 241,642 | 0.52 / 0.99 | 50.8 → 55.5 | |
| | host, bundle | 239,683 | 0.51 / 0.90 | 46.7 → 53.7 | |
| | `vm serve`, ring, bundle | 158,132 (66%) | 0.76 / 1.47 | 106.0 → 120.0 | 17 |
| | `vm serve`, ring, `app.mjs` | 152,821 (64%) | 0.81 / 1.53 | 111.8 → 129.2 | 18 |
| | `vm serve`, KVM, bundle | 129,291 (54%) | 0.94 / 1.80 | 105.3 → 123.3 | 22 |
| | `vm serve`, KVM, `app.mjs` | 123,942 (52%) | 0.97 / 1.95 | 111.0 → 142.5 | 24 |

Percentages are relative to the host bundle. "VM µs / request" is
`vm serve`'s `avg_kvm_run`: time inside the VM (turns and exits) per
request.

- **Ring vs KVM:** the ring serves 1.37–1.40× KVM on SSR and 1.21–1.23× on
  `/json` and `/fixed`, at both worker counts and for both inputs. SSR is
  guest compute (205–214 µs of VM time per request against 289–296 µs on
  KVM; the op-cache result above); the cheap routes are dominated by the
  per-turn cost, which batching spreads over 27–30 requests per exit
  (19–20 for SSR at 1 worker; `vm serve`'s `requests` / `exits`).
- **Against host userspace:** the ring now serves 84–87% of SSR and 64–69%
  of the cheap routes; KVM 62% and 52–57%. p99 is 1.3–1.8× host userspace
  on the ring and 1.8–2.2× on KVM.
- **Unbundled `app.mjs`:** 2–5% below the bundle on the ring and 1–6% on
  KVM, with an L1 4.3× as large: 6–9 MiB more idle RSS. Under load at 4
  workers, the KVM `app.mjs` server grows by 31–35 MiB, the ring one by
  17–18 MiB (bundle: 18–22 and 14–19 MiB).
- **Memory:** idle, `vm serve` takes 104–115 MiB with either backend,
  against 39–51 MiB for host userspace (which does not map a VM image).
- **Module exits:** over each stateful run (`exits_fast`/`exits_slow`
  deltas), the ring took 0.06–0.11 module exits per request on the cheap
  routes, about half of them the hypercall that ends a batch turn, and
  0.36–0.39 on SSR, most of them slow exits, consistent with the 1 kHz host
  tick landing in its ~6 ms batch turns. A warm stateful tenant hardly
  leaves the guest except for that hypercall.

v1 → v2, `vm serve` from the bundle (req/s; v1 is the first bare-metal pass,
`350b35465`, with the same method):

| Workers, route | Host bundle v1 → v2 | KVM v1 → v2 | Ring v1 → v2 | Ring % of host, v1 → v2 |
| --- | ---: | ---: | ---: | ---: |
| 1, `GET /ssr` | 5,426 → 5,344 | 2,566 → 3,331 (1.30×) | 3,294 → 4,653 (1.41×) | 61% → 87% |
| 1, `POST /json` | 34,042 → 33,810 | 7,287 → 19,135 (2.63×) | 7,823 → 23,316 (2.98×) | 23% → 69% |
| 1, `GET /fixed` | 56,603 → 56,903 | 9,656 → 31,697 (3.28×) | 10,280 → 38,324 (3.73×) | 18% → 67% |
| 4, `GET /ssr` | 21,277 → 21,211 | 6,618 → 13,212 (2.00×) | 8,686 → 18,538 (2.13×) | 41% → 87% |
| 4, `POST /json` | 139,143 → 137,946 | 24,060 → 76,743 (3.19×) | 31,056 → 93,747 (3.02×) | 22% → 68% |
| 4, `GET /fixed` | 241,450 → 239,683 | 41,514 → 129,291 (3.11×) | 49,873 → 158,132 (3.17×) | 21% → 66% |

The host rows moved by at most 1.5%, so the two passes are comparable. Most
of the `vm serve` gain is shared by both backends: the in-thread
`SO_REUSEPORT` workers (no SPSC producers spinning on the other workers'
cores, which cost v1 up to 61% on 4 workers) and request micro-batching
(one exit per 27–30 requests under load). The ring's lead over KVM grew from
6–28% (1 worker) and 20–31% (4 workers) to 21–40%.

**Stateless per-request reset** (`--stateless-reset`, 4 workers, same
layout and method, both snapshots):

| Route | Input | Ring req/s | KVM req/s | Ring / KVM | p50 / p99 (ms), ring; KVM | VM µs / request, ring; KVM | Peak RSS (MiB), ring; KVM | Ring module exits / request (fast + slow) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `GET /fixed` | bundle | 3,840 | 8,867 | 0.43 | 34.0 / 38.9; 14.8 / 17.7 | 976; 397 | 109.0; 118.1 | 516 + 127 |
| | `app.mjs` | 3,682 | 8,613 | 0.43 | 35.6 / 40.9; 15.7 / 18.6 | 1,020; 408 | 114.9; 133.3 | 658 + 49 |
| `GET /ssr` | bundle | 2,736 | 4,959 | 0.55 | 47.0 / 50.2; 26.5 / 32.4 | 1,385; 744 | 110.1; 119.2 | 609 + 181 |
| | `app.mjs` | 1,793 | 3,020 | 0.59 | 75.2 / 80.4; 43.4 / 51.4 | 2,113; 1,236 | 120.9; 144.1 | 1,254 + 59 |

(Medians of 3; 24 server starts, no errors, req/s spread at most 0.9%.)

Stateless serving inverts the ring's lead: it serves 0.43–0.59× KVM, and
both backends fall far below stateful serving (`/fixed`: 2.4% of the
ring's stateful rate, 6.9% of KVM's). Per request, the ring runs 1.0–2.1 ms
in the VM and takes 643–1,313 module exits; KVM runs 0.4–1.2 ms.

The cause, established with `strace` and the module counters (1 worker,
`/fixed`, bundle):

- Each rewind is the in-place path: one `RUN_MMAP` and one `RESET_DIRTY`
  ioctl per request, with no `INVAL_RANGE` and no `madvise`.
- But the turn writes guest page-table pages in Slot 3, and `RESET_DIRTY`
  drops every shadow leaf and table when it restores a changed guest table
  page (`ring_zap(vm, 0, RING_USER_TOP)` in `ring_reset_dirty()`; the mode B
  rule under ABI). After a rewind, the worker's VM holds 530 pins and 1
  shadow table, against 5,986 pins and 19 tables between stateful turns.
- The next request therefore refaults its whole working set through the
  module: 516 fast and 126 slow exits per `/fixed` request in this run,
  against about one of each for a stateful turn.

`ring_bench`'s `reset_to_template` + turn (41 µs, faster than KVM) writes
no guest page table and never takes the zap. Two ways to give stateless
serving the same path: have `RESET_DIRTY` invalidate only the shadow
entries below the guest tables that changed (the module already knows
which template pages are tables), or keep request turns from writing guest
page tables (for example by committing, before the L1 capture, the memory a
request's allocations use).

### Density

`density_bench VMs workers turns` reports deltas of the forked worker
processes, per VM. v2 values are two runs (`bare-metal-bench.sh`, then a
repeat), shown as a range where they differ; KVM is the same both times
within the noise and shows the v2 pass.

100 VMs, 4 workers:

| Per VM | KVM | Ring v1 | Ring v2 |
| --- | ---: | ---: | ---: |
| idle: PSS / private dirty | 13.8–15.7 / 13.1–14.1 KiB | 36.9 / 21.1 KiB | 37.9–38.9 / 20.7–21.3 KiB |
| after requests: PSS / private dirty | 248.8–250.6 / 191.4–192.6 KiB | 401.6 / 294.1 KiB | 310.4–310.9 / 206.7–207.4 KiB |
| after reclaim: PSS / private dirty | 31.7–34.5 / 13.5–14.6 KiB | 126.4 / 21.3 KiB | 183.9–184.2 / 76.2–76.8 KiB |
| all turns, including turn-1 faults | 28,778–29,437 req/s | 55,022 req/s | 49,016–49,375 req/s |
| warm turns | 217,234–239,425 req/s | 344,828 req/s | 669,643–696,056 req/s |
| warm `KVM_RUN` p50 / p99 | 11 / 24 µs | 8 / 17 µs | 3 / 9 µs |
| zero-mmap hot-swap: swap / swap + request p50 | 23 / 81 µs | 43 / 241 µs | 37–38 / 263–267 µs |
| layered hot-swap: swap / swap + request p50 | 23–24 / 79–82 µs | 342 / 472 µs | 208–211 / 349–360 µs |

300 VMs, 8 workers:

| Per VM | KVM | Ring v1 | Ring v2 |
| --- | ---: | ---: | ---: |
| idle: PSS / private dirty | 11.7–12.8 / 10.9–12.4 KiB | 23.5 / 17.8 KiB | 24.2–24.7 / 17.9–18.6 KiB |
| after requests: PSS / private dirty | 213.3–214.9 / 188.9–190.5 KiB | 330.3 / 290.9 KiB | 203.5–204.0 / 146.5–147.2 KiB |
| after reclaim: PSS / private dirty | 22.6–24.0 / 10.9–12.5 KiB | 56.6 / 17.9 KiB | 76.0–76.3 / 18.6–19.2 KiB |
| all turns, including turn-1 faults | 52,148–53,699 req/s | 99,627 req/s | 92,531–94,377 req/s |
| warm turns | 412,844–488,334 req/s | 616,016 req/s | 1,003,344–1,167,315 req/s |
| warm `KVM_RUN` p50 / p99 | 12 / 27 µs | 8 / 21 µs | 3 / 11 µs |
| zero-mmap hot-swap: swap / swap + request p50 | 23–26 / 81–89 µs | 43 / 234 µs | 37 / 263–265 µs |
| layered hot-swap: swap / swap + request p50 | 24 / 82–83 µs | 347 / 477 µs | 205–212 / 352–360 µs |

Every run ends with all tenants serving clean turn-1 requests after
reclaim, and the module counters read 0 afterwards.

- **Memory after requests:** with the Slot 3 template, a page a request
  only reads stays the shared template page. Private dirty per VM falls
  from 291–294 KiB to 147–207 KiB: below KVM's 189–193 KiB at 300 VMs, and
  7% above it at 100 VMs. PSS falls by 23–38%. The ring's PSS still includes
  the Slot 0 shmem pages each worker faults in lazily (`fork()` does not
  copy a shared mapping's page tables), so private dirty is the per-VM
  comparison.
- **Throughput:** warm turns are 2.1–3.1× KVM (1.6–2.0× v1), at 3 µs p50
  per turn. The first turns, which take the faults of a fresh VM, are
  1.7–1.8× KVM but 6–11% below v1. That cost was not broken down; a page that
  is read and then written now takes two module faults (the shared template
  mapping, then the copy, which pins on the slow path; see `tfpu`) where v1
  took one.
- **Hot-swaps:** a layered swap is 39% cheaper than v1 (swap + request
  24%) and a zero-mmap swap 14% cheaper, but zero-mmap swap + request costs
  9–13% more. Both still remap Slot 3 (now with a template reclaim and
  attach), and the first request after the swap refaults. KVM is still about
  3× faster on swap + request.
- **Open:** after reclaim, the 100-VM ring run keeps 76 KiB private dirty
  per VM (21 KiB in v1), reproducibly, while the 300-VM run returns to its
  idle level (19 KiB). Its cause is not established.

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
- **Ring vs KVM** (bare metal, v2):
  - Resets with a Slot 3 template copy only the dirty pages back, in
    place: `reset_to_template` + turn takes 41 µs p50 on the ring against
    70 µs on KVM (v1: 231–411 µs, refaulting every page). A module without
    the template ioctls keeps the v1 path.
  - A reset that restores a guest page-table page the turn changed drops
    every shadow leaf, and the next turn refaults its whole working set.
    Stateless serving of the Hono app hits this on every request: 0.43–0.59×
    KVM, 643–1,313 module exits per request (see Real application). This is
    the largest remaining ring-specific cost.
  - Slot 3 pages a VM only reads stay shared with the template; written
    pages are private copies, pinned: 147–207 KiB private dirty per VM after
    requests in `density_bench`, against 189–193 KiB on KVM (v1: 291–294 KiB).
    Pinned pages are unevictable.
  - Hot-swaps remap Slot 3, reclaim the old template's pins and attach the
    new template, then refault: 263–267 µs swap + request p50 (zero-mmap)
    and 349–360 µs (layered), against 79–89 µs on KVM.
  - Fresh VMs' first turns are 6–11% slower than v1 (still 1.7–1.8× KVM).
  - Delta capture and dirty drains read the module's log (`GET_DIRTY_LOG`,
    one bit per Slot 3 page); `/proc/self/pagemap` only without templates.
  - An HTTP L1 captured on the ring does not yet serve on KVM (see Host).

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
