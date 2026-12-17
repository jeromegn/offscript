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
  one write-protect fault. In mode B (v3), each `struct ring_pstate` records
  guest page-table walk sites in its 7-byte tail padding (`pt_level`,
  `pt_multi`, `pt_base_2m`, keeping `sizeof(struct ring_pstate) == 48` with
  XArray mark `RING_XA_MARK_PT`): `RESET_DIRTY` (flags 0) diffs each dirty
  walked guest table page against the template (`ring_ps_zap_table()`) and
  zaps only the shadow ranges whose guest PTEs changed, falling back to
  `ring_zap_all()` only when a table page was walked at multiple `(level,
  window)` sites (`pt_multi`) or an empty PML4 is restored. `RESET_RECLAIM`
  instead drops every cached page of the slot (pins and mappings) and clears
  the log (zapping all shadow leaves if any walked guest table page changed);
  the VMM then discards the private pages (`MADV_DONTNEED`) so the slot reads
  as the template again.
- **Mode-B `INVAL_RANGE` (v3).** `ring_inval()` keeps unrelated shadow tables
  and template `pstate`s warm on sub-range invalidations:
  - `[0, RING_USER_TOP)` (`size == ~0ULL`) drops every shadow leaf and clears
    all template `pstate` caches.
  - Any overlap with a non-template used slot (which has no reverse map for
    high-GVA aliases) falls back to a full clear.
  - High mode-B GVAs (above all registered slot GPAs, e.g. lazy VMAs
    `>= RING_LAZY_VMA_MIN`) zap only `[start, end)`, keeping `PML4[0]` (Slot 0
    2 MiB leaves, Slots 1–3) and cached template `pstate`s warm.
  - Sub-ranges inside a template slot zap `[start, end)`, diff any clean
    walked guest table pages via `ring_ps_inval_table()`, and evict only the
    overlapping `pstate`s (unmapping every alias through `ring_ps_leaves()`).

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
  On KVM it still issues `invlpg` per leaf, as before. In v3, when
  `serve_request_loop` observes a new `resume_generation` on the ring and
  `ControlPage::ring_inval_pages` is nonzero, the guest issues one
  `RING_SYSCALL_INVLPG(ring_inval_gva, ring_inval_pages)` before running the
  request so cross-tenant Slot 1 `PTE_NX` narrowing (`0 -> 1`) stays inside
  the fast path without a host-side Mode-B `INVAL_RANGE` on non-template
  Slot 1.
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
  - The Slot 1 hot-swap window (`MaterializedSlot1`) initially maps the
    tenant's memfd `MAP_SHARED` and read-only so every idle VM of that tenant
    pins the same shared page-cache pages without private copies. On a
    shell's first cross-tenant hot-swap (v3), the window transitions once to
    writable `MAP_SHARED | MAP_ANONYMOUS` (`remap_shared_anon_fixed`); every
    subsequent cross-tenant hot-swap then copies `unit.cwasm` (~32–48 KiB) in
    place via `memcpy` while the module's read-only `FOLL_LONGTERM` pins stay
    coherent with host writes (0 `mmap`, 0 `INVAL_RANGE`), with pure Slot 1
    `PTE_NX` narrowing (`0 -> 1`) flushed on resume via the guest's
    `RING_SYSCALL_INVLPG`.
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
- **Slot 3 template, `clean_view`, `ArmedDelta`, and dirty log** (`WarmVm`, `crates/unikernel-vmm/src/snapshot.rs`):
  - `MaterializedSnapshot` maps `clean_view` R/W `MAP_SHARED` up front, copies
    the `L0` base and `L1` deltas directly into it (eliminating ~788 `pwrite`
    syscalls and keeping populated pages mapped in the parent at
    `mapcount >= 1` so Linux `smaps` never misattributes shared read-only
    template pages as `Private_Dirty`), and then locks it down with
    `mprotect(PROT_READ)`.
  - Warm-VM Slot 3 stays a CoW `memfd` mapping of its snapshot. A ring VM
    restored from exactly a `MaterializedSnapshot` attaches `clean_view` as
    the Slot 3 template (`SET_SLOT_TEMPLATE`; `RingTemplate::Armed`). Clean
    pages are then read from the shared view by every VM, and the module logs
    exactly the pages the guest writes.
  - `reset_to_template` onto the same template is one `RESET_DIRTY` plus
    the vCPU and `ControlPage` reset: only the dirty pages are copied back,
    in place, and every other page stays mapped. In v3, surgical per-PTE
    invalidation (`ring_ps_zap_table()`) keeps unrelated shadow leaves warm
    even when a request dirties guest page-table pages (fixing stateless
    serving; see Benchmarks).
  - Cross-tenant zero-`mmap` hot-swaps onto another template sharing the same
    `L0` (both `L0+L1` templates and `Layered on shared L0`, v3) stay in
    place without remapping Slot 3 or detaching the template: the VM moves to
    `RingTemplate::ArmedDelta(view)` (keeping untouched `L0` pages reading
    from the shared template), tracks host-private Slot 3 pages in
    `ring_private_pages`, collects changed guest page-table windows in
    `PtInvalTracker` (from `ring_guest_pt_pages`), and issues surgical Mode-B
    `INVAL_RANGE` calls on high-GVA ranges (`>= RING_LAZY_VMA_MIN`) and newly
    private Slot 3 pages. A deterministic one-shot v2/v3 capability probe
    (`RING_KMOD_SURGICAL_INVAL`, reading `(hw_pf_resolved,
    hw_pf_2m_installed)`) confirms surgical Mode-B support on the live module
    (`surgical=Some(true)`, 0 Slot 0 2 MiB refaults) and falls back to
    `SET_GUEST_PML4` on v2 modules.
  - Idle reclaims (`reset_and_reclaim_idle`) unpin with
    `RESET_DIRTY(RESET_RECLAIM)`, discard the private pages
    (`MADV_DONTNEED`), and check the `OutputPage` SPSC mailbox against
    `template.clean_slice()` before writing so clean idle VMs do not re-dirty
    Slot 3.
  - Delta snapshots (L1/L2) and dirty drains read the module's log with
    `GET_DIRTY_LOG` into a reusable buffer (`ring_dirty_scratch`, lazily
    allocated so idle VMs that never hot-swap pay 0 bytes).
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
  - Cross-backend `.uksnap` separation is intentional: each backend captures
    and serves its own cache and snapshots (`--cache-dir` per backend). An
    HTTP L1 captured on KVM also serves on the ring (`offscript_ring_fault_entry`
    is pre-seeded from the ELF), whereas an HTTP L1 captured on the ring does
    not serve on KVM (the first request ends in `Shutdown`, because KVM's
    Ring 0 boot/IDT/segment restore path expects a KVM-captured L1).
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
  `SET_GUEST_PML4` also drop every mirrored page (while keeping template
  `pstate` pins intact on `SET_GUEST_PML4`).

The rule for the host: after it writes a page that the guest may have read
but not written, or any page of a `READONLY` slot whose backing changed, it
must invalidate that range before the next `RUN`. The backend meets the rule
as follows:

- **Slot 2** (`ControlPage`, ingress, host-call responses) is rewritten by
  the host between runs. On the ring it is a shared anonymous mapping
  (`GuestVm::slot2_mapping`), so a page the guest reads first is a real
  shmem page, not the zero page. Host writes then land on the pinned page.
  Ingress reclaim uses `MADV_REMOVE` followed by `INVAL_RANGE(all)`
  (`GuestVm::discard_slot2`).
- **Slot 3:**
  - With a template attached (`Armed` or `ArmedDelta`), a page the guest has
    not written since the last reset (and that is not in `ring_private_pages`)
    reads from the template's shared view, so a host write to the VMM's
    private page behind it would be invisible. The host writes such pages
    through `ring_host_wrote_slot3_page()` (the SPSC mailbox reset,
    console-length clear, and newly-private delta pages on an `ArmedDelta`
    hot-swap), which surgically invalidates only that Slot 3 page (on v3,
    via `INVAL_RANGE`, keeping Slot 0 and other `pstate`s warm and keeping
    the dirty log). Console and mailbox resets write only when Slot 3 differs
    from what they need, so clean VMs pay nothing.
  - Without a template, resets use `MADV_DONTNEED` or a `MAP_FIXED` remap,
    and both are followed by `INVAL_RANGE(all)` before the host writes
    anything for the next run.
  - Cross-tenant hot-swaps sharing `L0` copy only the changed delta pages in
    place under `ArmedDelta` + surgical Mode-B `INVAL_RANGE` (remapping Slot 3
    only when switching across incompatible `L0` bases or on v1 modules).
  - Mid-run host writes go to the `OutputPage` console, which the guest
    wrote just before the exit, so it is already pinned writable.
- **Slot 1:** on the fast cross-tenant swap path, Slot 1 transitions once to
  writable `MAP_SHARED | MAP_ANONYMOUS` (`INVAL_RANGE(all)` once), after
  which in-place `memcpy` updates stay coherent with the module's read-only
  pins with zero invalidations; any pure `PTE_NX` narrowing (`0 -> 1`) is
  flushed via guest `RING_SYSCALL_INVLPG`. Fallback Slot 1 remaps end with
  `INVAL_RANGE(all)`.

## Emulator (`ring-emu`, `crates/unikernel-vmm/src/ring_emu.rs`)

`ring-emu` exercises the guest's CPL3 paths without the module. The guest
runs at CPL3 in a KVM vCPU:

- Its `CR3` is a shadow page table built from the guest's tables, like the
  module's. A leaf is installed lazily on a `#PF` the guest PTE allows,
  with the slot's `READONLY`/`EXECUTABLE` limits applied.
- `INVLPG`, the `FAULT_RETURN` sync page and `INVAL_RANGE` (including v3
  Mode-B sub-range invalidation parity) drop leaves.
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
| `tptsurgical` | Mode B `RESET_DIRTY` diffs dirty walked guest page tables against the template and zaps only changed PTE ranges, keeping unrelated shadow leaves warm; falls back to full zap on multi-site (`pt_multi`) tables |
| `tinvalmodeb` | Mode B sub-range `INVAL_RANGE` on high GVAs and template Slot 3 sub-ranges preserves unrelated 2 MiB Slot 0 leaves and cached `pstate`s, diffs clean walked guest PTs (`ring_ps_inval_table()`), unmaps every rmap alias, and falls back to full clear on non-template slot overlaps |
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

The v3 module (`3a1d8e969`, `offscript_ring.ko` sha256 `659ffd3e…bc12`, 31
tests including `tptsurgical` and `tinvalmodeb`) on bare metal (2026-12-17,
same Ryzen 9 7950X host):

- **All 31/31 pass with 0 failed checks** (post-benchmark run with 20 free
  order-9 blocks in `Normal`: `paging` installed 21 × 2 MiB leaves; two
  earlier runs when `Normal` had 6 free order-9 blocks installed 6 × 2 MiB
  leaves and resolved all 13,319 faults, with the remaining 30/30 tests
  passing).
- **`tptsurgical` & `tinvalmodeb`:** pass cleanly on bare metal.
- **`shstk`:** 40,000 excursions with the VMM's shadow stack enabled; tenant
  unaffected, SSP and `SH_STK_EN` restored.
- **`timer` / `perf`:** 0.97–1.22 M and 1.08–1.29 M host IRQs replayed across
  64 tenant threads on 32 CPUs.
- **`treset`:** `RESET_DIRTY` restores 20 dirty pages in 2.66–2.69 µs
  (133–134 ns/page) and 1,000 in 143.1–162.9 µs (143–163 ns/page); the next
  turn writing the 20 pages takes 19.6–19.7 µs (909–916 ns per write-protect
  fault).
- **Leak counters:** `pinned_pages`, `table_pages` and `vms` all read `0`
  after every run (cumulative `exits_fast=299,375,534`, `exits_slow=9,618,413`
  across the entire verification and benchmark pass).

`CR3_NOFLUSH` is still untested, since the host has no PCID.

### VMM on the module (QEMU and bare metal)

`unikernel-vmm` test binaries run with `OFFSCRIPT_UNIKERNEL_BACKEND=ring`
against the real module inside the same harness (`-m 12G -smp 8`; `EXTRA_FILES`
stages the test binary, the guest ELF, `target/test262/offscript`,
`examples/loop.ts`, `src/regex_engine.wasm` and `src/unikernel_vm.rs`). The
VM's init brings up `lo` for the loopback fetch tests. The QEMU guest has no
`/dev/kvm`, so the tests open KVM through `ring_backend::open_kvm()` and
`ring_backend::supported_cpuid()`. `http_binary_streaming` takes a prebuilt
split-unit compiler from `OFFSCRIPT_DW2_COMPILER`, since the VM has no `rustc`.

QEMU results (2026-12-16) and bare-metal v3 results (`3a1d8e969`,
`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`, 2026-12-17), each with leak counters at
zero afterwards:

| Suite / binary | QEMU v1 (pre-tmpl) | QEMU v2 (templates) | Bare metal v3 (`ring`) | Bare metal v3 (`ring-emu`) | Bare metal v3 (`kvm`) |
| --- | --- | --- | --- | --- | --- |
| `--lib` (full crate) | 14/14 (`tests::kvm_`) | 18/18 (`tests::kvm_` + `ring_backend::`) | **63/63** | **63/63** | 62/63* |
| `fixed_gc_heap` | 9/9 | 9/9 | **9/9** | — | — |
| `http_binary_streaming` | 4/4 | 4/4 | **4/4** | — | **4/4** |
| `wasi_and_apps` | 4/4 (1 ignored) | 4/4 (1 ignored) | **4/4 (1 ignored)** | — | — |
| `density_bench 100 4 4` | all phases | all phases | all phases | — | all phases |
| `ring_bench` | JS/card/warm | JS/card/warm | JS/card/warm | — | JS/card/warm |

- On live v3 `/dev/offscript-ring`,
  `tests::kvm_hot_swap_layered_on_l0_isolation_and_zero_slot0_refaults`
  confirms the one-shot Mode-B probe locks in `surgical=Some(true)` on step 1
  and records **`d_2m=0`** (zero Slot 0 2 MiB leaf refaults) on every
  subsequent cross-tenant layered swap (`steps 1..6`, `swap_us=48–136 µs`).
- `*` On bare-metal `kvm`, 62/63 pass; the single failure is the pre-existing
  `kvm_stage2_hugepages_slot0_and_cow_pss_invariant` 4 KiB CoW heuristic
  (after 1 JS request, the guest dirties 311 × 4 KiB pages = `1,244 KiB` vs
  its `< 1,200 KiB` threshold, while `AnonHugePages=0 KiB`,
  `Private_Dirty == Anonymous == 1,244 KiB`, and stage-2 2 MiB leaves pass at
  `26/2` for `SharedSlot0Only` and `4/4` for `FullCompute2M`).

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

On `ring-emu` (v3, with Mode-B sub-range invalidation parity in
`crates/unikernel-vmm/src/ring_emu.rs`), `--lib` passes **63/63** with the
same ELF and tests as KVM:

- **`--lib` ring tests:**
  - JS-free WAT with hypercalls, host calls and float math gives one
    `HC_DONE` exit, the same as KVM.
  - The lazy-memory self-test (`CALL_VM_SELFTEST`: 2 MiB PDE splits, unmap,
    remap, frame recycling) passes with stage-1 2 MiB pages on and off, with
    the same demand-commit counts as KVM.
  - `unreachable`, `i32.div_s` by zero and an out-of-bounds load give
    byte-identical trap output and the same trap counts as KVM.
  - `kvm_hot_swap_layered_on_l0_isolation_and_zero_slot0_refaults` and
    `kvm_vm_shell_pool_parallel_spawn_and_sub50us_tenant_hotswap` pass all
    correctness and isolation checks (`ring-emu` skips only the `< 50 µs`
    latency bar since every fault exits to the emulator).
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

## Benchmarks

All numbers in this section are from bare metal on 2026-12-16 (v1, v2) and
2026-12-17 (v3), on the same host:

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
- **v3:** binaries and module built from `3a1d8e969`
  (`offscript_ring.ko` sha256 `659ffd3e…bc12`), loaded with
  `devmode=0666`; `ibpb_on_exit=N`, `thp=Y`. Unifies three targeted fixes on
  top of v2:
  - **Fix 1 (surgical guest PT invalidation on `RESET_DIRTY`):** 7-byte tail
    site tracking in `struct ring_pstate` (`sizeof == 48`) and per-PTE diff
    zapping (`ring_ps_zap_table()`), eliminating the full shadow-table flush
    on `--stateless-reset`.
  - **Fix 2 (surgical Mode-B `INVAL_RANGE` + zero-remap hot-swap):** Mode-B
    sub-range `ring_inval()` keeping Slot 0 2 MiB leaves and cached `pstate`s
    warm, `RingTemplate::ArmedDelta` + `PtInvalTracker` + one-shot v2/v3
    probe, `MAP_SHARED | MAP_ANONYMOUS` in-place Slot 1 hot-swap window, and
    guest-side `RING_SYSCALL_INVLPG` for Slot 1 pure-NX narrowing.
  - **Fix 3 (`clean_view` direct `MAP_SHARED` population + reclaim hygiene):**
    mapping `clean_view` RW+`MAP_SHARED` up front and locking down with
    `mprotect(PROT_READ)` (keeping `mapcount >= 1` in the parent), checking
    the `OutputPage` SPSC mailbox against `clean_slice()` during idle
    reclaim, and fixing worker-tenant sharding in `density_bench`.
- **Mitigations:** the host kernel enables SRSO (Safe RET), TSA (`VERW`)
  and vmscape (IBPB before exit to userspace after a KVM guest). The module
  applies SRSO and TSA on every excursion, and the vmscape IBPB only with
  `ibpb_on_exit=Y` (see Excursion).

Unless a table says otherwise, "ring" means the version noted in its section
header (v3 where re-measured). `pinned_pages`, `table_pages` and `vms` read 0
after every run below.
`crates/unikernel-ring-kmod/scripts/bare-metal-bench.sh` runs most of it
(the module stress suite, `ring_vs_kvm_bench`, `ring_bench`,
`http_binary_streaming`, the `examples/http/ssr.js` comparison and
`density_bench` at 100 and 300 VMs) once the module is loaded, then prints
the module counters to check before `rmmod`. The v2 logs are in
`target/ring-bare-metal/v2-20261216-223445/` of the measuring worktree (not
committed).

### v1 → v2 → v3 at a glance

| Metric | Host userspace | KVM | Ring v1 | Ring v2 | Ring v3 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Hypercall round trip to the VMM (median) | — | 3,646 ns (`KVM_EXIT_IO`) | 2,031–2,049 ns | 1,446 ns | **1,449 ns** |
| In-kernel round trip (median) | — | 686 ns (CPUID) | 875–882 ns | 774 ns | **765 ns** |
| JS GC stress, in-script time | 141–143 ms | 253 ms | 169 ms | 170–171 ms | **170–171 ms** |
| Warm `WarmVm` turn, p50 | — | 9 µs | 8 µs | 3 µs | **3 µs** |
| `reset_to_template` + turn, p50 | — | 70 µs | 231–411 µs | 41 µs | **40–41 µs** |
| `density_bench` private dirty / VM after requests, 100 / 300 VMs | — | 192 / 190–191 KiB | 294 / 291 KiB | 207 / 147 KiB | **149–150 / 147 KiB** |
| `density_bench` private dirty / VM after reclaim, 100 / 300 VMs | — | 14 / 12–14 KiB | 21 / 18 KiB | 76–77 / 19 KiB | **21–22 / 19 KiB** |
| `density_bench` zero-mmap `L0+L1` swap / swap+req p50 | — | 23 / 81 µs | 43 / 234–241 µs | 37–38 / 263–267 µs | **13 / 55 µs** |
| `density_bench` layered `L0` swap / swap+req p50 | — | 24 / 82 µs | 342–347 / 472–477 µs | 205–212 / 349–360 µs | **13 / 52–55 µs** |
| Hono `GET /ssr`, 4 workers (bundle) | 21,211 req/s | 13,212 req/s | 8,686 req/s | 18,538 req/s | **18,673 req/s** |
| Hono `POST /json`, 4 workers (bundle) | 137,946 req/s | 76,743 req/s | 31,056 req/s | 93,747 req/s | **92,924 req/s** |
| Hono `GET /fixed`, 4 workers (bundle) | 239,683 req/s | 129,291 req/s | 49,873 req/s | 158,132 req/s | **156,270 req/s** |
| Hono `GET /fixed`, 4 workers, `--stateless-reset` (bundle) | — | 8,866 req/s | — | 3,840 req/s | **10,230 req/s** |
| Hono `GET /ssr`, 4 workers, `--stateless-reset` (bundle) | — | 4,973 req/s | — | 2,736 req/s | **5,757 req/s** |
| `examples/http/ssr.js`, 4 workers | 17,519 req/s | 11,878 req/s | 8,556 req/s | 17,304 req/s | — |

The host column is from the v2 pass; KVM rows measured in v3 (`ring_vs_kvm_bench`,
`ring_bench`, `density_bench`, `--stateless-reset`) match v2 within 0.1–1.5%.
Ring v3 beats KVM on every single benchmarked row — compute, warm turns,
`reset_to_template`, stateful HTTP, stateless HTTP (`1.12–1.18×`), per-VM
active memory (`22–23%` less private dirty), idle reclaim speed (`1.5×`), and
cross-tenant zero-mmap hot-swap latency (`1.5–1.8×`).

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

Round trips (`ring_vs_kvm_bench`, CPU 8; v1/v2 6 runs each, v3 3 runs on
`ilp`; median in brackets), in ns:

| Path | v1 | v2 | v3 |
| --- | ---: | ---: | ---: |
| Ring SYSCALL hypercall to the VMM and back | 2,031–2,049 | 1,443–1,560 (1,446) | 1,448–1,466 (1,449) |
| Ring OUT (#GP) hypercall to the VMM and back | 2,199–2,214 | 1,545–1,670 (1,546) | 1,549–1,553 (1,552) |
| Ring in-kernel syscall (`SET_FAULT_HANDLER`) | 875–882 | 772–835 (774) | 764–767 (765) |
| KVM `KVM_EXIT_IO` | 3,625–3,653 | 3,628–3,763 (3,632) | 3,641–3,661 (3,646) |
| KVM in-kernel CPUID exit | 681–683 | 683–684 | 685–690 (686) |
| `getppid` | 234–235 | 234–253 | 235–236 (235) |

The v3 `ilp` op-cache runs matched v2 identically: native `5.45` IPC /
`92.3%` op cache / `72.6–72.7 ns`, ring `5.44–5.45` IPC / `92.3%` /
`72.4–72.5 ns`, KVM `3.20` IPC / `0.0%` / `123.0–124.5 ns`.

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

| Workload | Host userspace | KVM (v3) | Ring v1 | Ring v2 | Ring v3 |
| --- | ---: | ---: | ---: | ---: | ---: |
| JS GC stress, in-script time | 141–143 ms | 253 ms | 169 ms | 170–171 ms | **170–171 ms** |
| JS GC stress, wall per one-shot VM | — | 274–282 ms | 177 ms | 179 ms | **178.4–178.8 ms** |
| JS GC stress, guest call cycles | — | 1,140.0–1,140.1 M | 765–767 M | 771.1–771.6 M | **769.7–771.1 M** |
| JS GC stress, IPC / op cache, measured region | 4.73 / 97.9% (whole process) | 3.13 / 0.8% | 4.67–4.68 / 95.9–96.0% | 4.64 / 95.9–96.0% | **4.65–4.66 / 95.9%** |
| JS GC stress, IPC / op cache, KVM guest alone | — | 3.31 / 0.0% | — | — | — |
| Wasm GC card stress, wall per one-shot VM | — | 26.0–27.0 ms | 5.4 ms | 5.47–5.49 ms | **5.46–5.47 ms** |
| Wasm GC card stress, guest call cycles | — | 31.18–31.20 M | 22.8 M | 23.14–23.16 M | **23.11–23.15 M** |
| Wasm GC card stress, IPC / op cache, measured region | — | 2.61 / 5.3% | 3.78 / 95.8% | 3.73–3.74 / 95.7% | **3.75 / 95.6%** |
| Wasm GC card stress, IPC / op cache, KVM guest alone | — | 3.31 / 0.0% | — | — | — |
| warm turn, p50 / p99 | — | 9 / 15–16 µs | 8 / 12–13 µs | 3 / 3–4 µs | **3 / 3–5 µs** |
| warm turns, op cache (region; KVM guest alone) | — | 5.3%; 0.0% | 35.2–35.5% | 46.5–48.2% | **46.0–46.6%** |
| `reset_to_template` + turn, p50 / p99, one backend in the process | — | 70 / 79 µs | 231–258 / 268–289 µs | 41 / 47 µs | **41 / 49 µs** |
| `reset_to_template` + turn, p50 / p99, alternating with the other backend | — | 70 / 84–93 µs | 287–411 / 321–443 µs | 41–42 / 52–53 µs | **40–41 / 48–50 µs** |

- **Compute** is unchanged from v1/v2 (within 1–2%): the GC stresses never
  leave the guest, and the ring keeps its 1.48× (JS) and 1.35× (card)
  advantage in guest cycles over KVM from the op cache. Host userspace is
  still 17% faster than the ring on the JS stress: it executes 3.56 G
  instructions for the whole process, the guest 4.20–4.26 G for the script.
- **Warm turns** stay at 3 µs p50 on the ring (KVM 9 µs), with
  the turns' op-cache share at 46–47% (up from 35% in v1).
- **Resets:** with the Slot 3 template, `reset_to_template` + turn is one
  `RESET_DIRTY` (the pages the previous turn dirtied, copied back in place)
  plus a turn whose reads hit still-mapped pages and whose first write to
  each page takes one write-protect fault. It takes 40–41 µs p50 on the ring
  against 70 µs on KVM: 5.6–10× faster than v1, and 1.7× faster than KVM.
  The v1 spread between ring-only and alternating processes (231–258 against
  287–411 µs) is gone. In v3, even turns that write guest page-table pages
  keep this fast path via surgical per-PTE invalidation (see Stateless
  per-request reset under Real application).
- **One-shot overhead:** on KVM, 14–19 ms of each one-shot JS wall time and
  15–19 ms of each card run fall outside `vm_setup_micros` and
  `kvm_run_micros` (VM creation and teardown). On the ring it is 0.2–2.4 ms.

`http_binary_streaming` (`WarmVm`, best of the test's iterations;
4/4 pass on each backend):

| Turn | KVM (v3) | Ring v1 | Ring v2 | Ring v3 |
| --- | ---: | ---: | ---: | ---: |
| binary echo 16 B | 52 µs | — | — | **16 µs** |
| binary echo 4 KiB | 53 µs | 48 µs | 19 µs | **19 µs** |
| binary echo 128 KiB | 139 µs (899 MiB/s) | 112 µs (1,116 MiB/s) | 76 µs (1,645 MiB/s) | **71 µs (1,761 MiB/s)** |
| binary echo 1000 KiB | 442 µs (2,209 MiB/s) | 386 µs (2,530 MiB/s) | 283 µs (3,451 MiB/s) | **272 µs (3,590 MiB/s)** |
| classic `Response.json` turn | 20 µs | — | — | **6 µs** |
| SPSC `Response.json` burst p50 / p99 | 6.6 / 13.7 µs | 4.9 / 10.6 µs | 4.6 / 9.6 µs | **4.7 / 10.1 µs** |
| async turn with 2 outbound fetches | 359 µs | 378 µs | 264 µs | 585 µs (unpinned) |

KVM matches v1/v2 within noise (v1: 55, 150, 452 µs; SPSC 7.1 / 13.3 µs).
The ring's echo turns cost 2–3 hypercalls each, gaining from the cheaper
round trip (`71 µs` / `1,761 MiB/s` at 128 KiB and `272 µs` / `3,590 MiB/s`
at 1,000 KiB in v3). The v3 `http_binary_streaming` pass ran under
`agent-cargo.sh` without core pinning (`264 µs` pinned in v2 vs `585 µs`
unpinned for the 2-fetch loopback turn).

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
  bundle (KVM L1: 769 pages; Ring v3 L1: 757 pages) and of the unbundled
  `app.mjs` with its `node_modules/` (KVM L1: 3,308 pages; Ring v3 L1: 3,297
  pages), made with `offscript vm snapshot --http`. v1 could only serve the
  bundle. In v2 both backends served KVM-captured snapshots; in v3 each
  backend uses its own fresh `--cache-dir` and `.uksnap` snapshots (matching
  intentional cross-backend `.uksnap` separation; see Host, Snapshot capture
  and restore).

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

4 workers (v2 full matrix, plus v3 warm regression check on the ring using
fresh per-backend `--cache-dir` snapshots):

| Route | Server | req/s | p50 / p99 (ms) | Idle → peak RSS (MiB) | VM µs / request |
| --- | --- | ---: | ---: | ---: | ---: |
| `GET /ssr` | host, unbundled `app.mjs` | 20,881 | 5.44 / 11.02 | 50.6 → 55.6 | |
| | host, bundle | 21,211 | 5.38 / 10.87 | 48.1 → 54.0 | |
| | `vm serve`, ring v3, bundle | **18,673 (88%)** | 6.55 / 13.46 | 106.5 → 123.9 | 204 |
| | `vm serve`, ring v3, `app.mjs` | **17,871 (84%)** | 6.75 / 14.36 | 120.6 → 138.9 | 213 |
| | `vm serve`, ring v2, bundle | 18,538 (87%) | 6.57 / 13.89 | 106.3 → 125.0 | 205 |
| | `vm serve`, ring v2, `app.mjs` | 17,825 (84%) | 6.77 / 14.35 | 115.1 → 133.1 | 214 |
| | `vm serve`, KVM, bundle | 13,212 (62%) | 9.22 / 19.20 | 105.3 → 127.7 | 292 |
| | `vm serve`, KVM, `app.mjs` | 13,053 (62%) | 9.25 / 19.58 | 113.3 → 148.2 | 296 |
| `POST /json` | host, unbundled `app.mjs` | 137,198 | 0.83 / 1.79 | 51.3 → 56.0 | |
| | host, bundle | 137,946 | 0.83 / 1.61 | 46.9 → 53.4 | |
| | `vm serve`, ring v3, bundle | **92,924 (67%)** | 1.31 / 2.88 | 106.6 → 121.8 | 34 |
| | `vm serve`, ring v3, `app.mjs` | **87,916 (64%)** | 1.38 / 3.13 | 120.5 → 136.8 | 36 |
| | `vm serve`, ring v2, bundle | 93,747 (68%) | 1.28 / 2.91 | 106.0 → 121.2 | 34 |
| | `vm serve`, ring v2, `app.mjs` | 88,894 (64%) | 1.37 / 3.08 | 115.1 → 131.8 | 36 |
| | `vm serve`, KVM, bundle | 76,743 (56%) | 1.58 / 3.54 | 105.2 → 124.7 | 43 |
| | `vm serve`, KVM, `app.mjs` | 72,261 (52%) | 1.68 / 3.90 | 113.2 → 147.2 | 46 |
| `GET /fixed` | host, unbundled `app.mjs` | 241,642 | 0.52 / 0.99 | 50.8 → 55.5 | |
| | host, bundle | 239,683 | 0.51 / 0.90 | 46.7 → 53.7 | |
| | `vm serve`, ring v3, bundle | **156,270 (65%)** | 0.81 / 1.49 | 106.3 → 119.9 | 17 |
| | `vm serve`, ring v3, `app.mjs` | **152,725 (64%)** | 0.81 / 1.53 | 119.4 → 134.8 | 18 |
| | `vm serve`, ring v2, bundle | 158,132 (66%) | 0.76 / 1.47 | 106.0 → 120.0 | 17 |
| | `vm serve`, ring v2, `app.mjs` | 152,821 (64%) | 0.81 / 1.53 | 111.8 → 129.2 | 18 |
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
layout and method with fresh per-backend `--cache-dir` snapshots, interleaved
Ring v3 vs KVM, medians of 3; 36 server starts, no errors, req/s spread at
most 1.5%; v2 Ring column shown for comparison):

| Route | Input | Ring v2 req/s | Ring v3 req/s | KVM req/s | Ring v3 / KVM | p50 / p99 (ms), ring v3; KVM | VM µs / req, ring v3; KVM | Peak RSS (MiB), ring v3; KVM | Ring exits / req (v2 → v3) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `GET /fixed` | bundle | 3,840 | **10,230** (`2.66×`) | 8,866 | **1.15×** | 13.22 / 14.61; 15.76 / 18.11 | 341; 397 | 111.0; 118.6 | 516+127 → **152.0+0.3** |
| | `app.mjs` | 3,682 | **9,982** (`2.71×`) | 8,603 | **1.16×** | 13.96 / 16.89; 15.71 / 16.71 | 349; 409 | 123.8; 142.2 | 658+49 → **155.0+0.4** |
| `POST /json` | bundle | — | **8,541** | 7,619 | **1.12×** | 15.00 / 18.43; 18.83 / 19.54 | 412; 468 | 109.8; 121.4 | **184.0+0.4** |
| | `app.mjs` | — | **4,414** | 3,840 | **1.15×** | 30.57 / 34.64; 33.38 / 37.91 | 814; 962 | 126.6; 152.8 | **402.1+0.9** |
| `GET /ssr` | bundle | 2,736 | **5,757** (`2.10×`) | 4,973 | **1.16×** | 23.49 / 25.66; 27.22 / 32.25 | 631; 743 | 110.7; 120.7 | 609+181 → **224.1+0.7** |
| | `app.mjs` | 1,793 | **3,581** (`2.00×`) | 3,036 | **1.18×** | 37.90 / 40.47; 44.54 / 49.08 | 1,023; 1,231 | 127.0; 153.2 | 1,254+59 → **414.1+1.1** |

At concurrency 64 (`app.mjs`, 1 `http-bench` on CPUs 6–9, medians of 3),
throughput and ratios match identically while queueing latency halves:
`/fixed` **9,977** vs 8,626 (`1.16×`, p50/p99 `6.67 / 7.70 ms`), `/json`
**4,424** vs 3,847 (`1.15×`, `13.83 / 19.09 ms`), `/ssr` **3,581** vs 3,037
(`1.18×`, `18.02 / 24.55 ms`).

In v2, stateless serving inverted the ring's lead (`0.43–0.59×` KVM,
643–1,313 exits/request) because each request dirtied guest page-table pages
in Slot 3 and `ring_reset_dirty()` responded with `ring_zap(vm, 0,
RING_USER_TOP)`, forcing every request to refault its entire working set.
In v3 (Fix 1), `struct ring_pstate`'s 7-byte tail site tracking (`pt_level`,
`pt_multi`, `pt_base_2m`, `sizeof == 48`) and per-PTE diff zapping
(`ring_ps_zap_table()`) drop only the changed guest PTE windows while keeping
the rest of the shadow tables pinned and warm:

- Slow exits per request collapse from **49–181** in v2 to **0.3–1.1** in v3
  (just the 1 kHz host timer tick).
- Fast exits drop by **3×** (to the write-protect faults on pages the request
  actually writes), bringing VM time per request down by `2.0–2.9×`
  (`976 → 341 µs` on `/fixed` bundle, vs KVM `397 µs`).
- Ring v3 now leads KVM on every stateless route and input (**1.12–1.18×
  KVM**) with **8–26 MiB lower peak RSS** than KVM across the board.

#### Unified guest & ABI optimizations (surpassing host userspace)

In v3 above, pure Wasm/JS execution on `/dev/offscript-ring` already matched
host userspace (`14.49` vs `14.53 ms`), while `vm serve` trailed host
`offscript compile --standalone --runtime http` (`84–88%` on `/ssr`, `64–68%`
on `/json` and `/fixed`). Profiling `vm-worker-0` under 32-request
`SO_REUSEPORT` micro-batching showed `< 0.5%` of worker CPU in host userspace
(`Hyper` + `Tokio` + `unikernel_vm.rs`) and `> 95%` inside guest Wasm/JS and
the guest↔slot HTTP bridge. Combining four orthogonal guest and ABI changes
(`offscript_ring.ko` unchanged, zero reload needed) eliminates that gap on SSR
and pushes `vm serve` **past** native Linux host userspace:

1. **GC heap sizing, turn-boundary minor GC, old-space IC retention &
   `--epoch-reset` (`ControlPage::{gc_heap_target_bytes, gc_nursery_bytes,
   gc_opt_flags}`):**
   - Wasmtime's `offscript_clear_cache_array` previously cleared all property
     inline caches on every minor GC even though old-space targets
     (`< young_start`) neither move nor die; retaining old-space ICs and
     narrowing nursery card clearing to `[young_start, young_end)` keeps warm
     property caches alive across every minor collection (also benefiting host
     userspace, which is rebuilt from the same Wasmtime commit below).
   - Stateful `vm serve` now defaults to a **24 MiB lazy GC heap** (inside a
     64 MiB lazy Slot 3), pre-compacts `$init` garbage before `L1` capture
     (`GC_OPT_COMPACT_BEFORE_L1`), and runs turn-boundary minor GCs when the
     Wasm stack is empty and nursery usage exceeds 50%
     (`GC_OPT_TURN_BOUNDARY_MINOR`), eliminating steady-state full
     mark-compact GCs (`gc_fulls = 0` on `--whole-program`; 1 initial resize
     collection per worker when growing a compact `.uksnap`).
   - `--epoch-reset [auto|K]` disables tracing GC across bounded `K`-request
     (or adaptive watermark) epochs, bump-allocating through the full free
     span and snapping Slot 3 back to `L1` via surgical
     `OFFSCRIPT_RING_RESET_DIRTY`.
2. **Per-VM constant primary linear memory (`0x0200_0000_0000`) &
   `--whole-program` (`docs/unikernel-fixed-linear-memory.md`):**
   - Exploiting each VM's dedicated `CR3`, `Config::unikernel_fixed_linear_memory`
     places primary 32-bit `memory 0` at constant `0x0200_0000_0000` + 4 GiB
     guard (`movabs` constant base, zero `vmctx` loads; `-5.4%` faster than
     host `offscript run` on `JS_GRAPH_STRESS`), while auxiliary lazy engines
     and `compiler.cwasm` remain `vmctx`-addressed.
   - `offscript vm serve --whole-program` compiles single-tenant apps (single
     files or ES module graphs + `node_modules/`) and the Offscript runtime
     into one whole-program `.cwasm` in Slot 1 (backed by 2 MiB THP and 2 MiB
     `PTE_PS` RX PDEs for interior `.text` windows), enabling cross-boundary
     Cranelift inlining, cutting `app.mjs` `L1` snapshots from `3,298` to
     `1,113` pages (`-66%`), and dropping 4-worker warm startup to `71 ms`.
3. **Lazy `Slot 4` shared binary egress slab & single-call `OP_FAST_BATCH`:**
   - Maps `Slot 4` (`0x3020_0000`, 2 MiB `MAP_SHARED | MAP_ANONYMOUS`, Guest-RW
     / Host-RW, 4 KiB demand-paged so idle VMs pay `0 KiB/VM` until emitting a
     response) and dispatches `1..=32` requests in one `OP_FAST_BATCH` Wasm
     call (`BulkStrings`), encoding UTF-8 response frames directly into Slot 4.
     This removes JS string-rope batch concatenation and eliminates the
     `3,840 B` `OutputPage::console` overflow (`HC_HTTP_STREAM_CHUNK` extra
     exit) on `3.5 KB` `/ssr` batches (`0.033–0.035` fast exits/request).
4. **Zero-closure async dispatch & lazy `VmRequest.text()`/`.json()` in
   `VM_HTTP_EPILOGUE`:**
   - Native `Promise` handlers (`res instanceof Promise && res.then ===
     PromiseThen`) drain microtasks with pre-allocated `noop` (`0` closures,
     `0` tracker objects) when settling synchronously within the turn, falling
     back to `{ val, err, settled, failed }` only when still pending on an
     outbound `fetch()` or timer.
   - `VmRequest.prototype.text()` and `.json()` slice `#raw` directly without
     materializing a full WHATWG `Request` / `Headers` / `ReadableStream` when
     `#real` has not been requested, preserving `bodyUsed`, `clone()`, and
     double-read `TypeError` rejection.

Head-to-head bare-metal rematch on the same host and CPU layout (host
standalone executables **also rebuilt against unified Wasmtime `348ab15e43`**
so host userspace gets the minor-GC old-space IC retention improvement too;
3 interleaved repetitions in rotated order per suite, 153 server starts, `0`
errors, `pinned_pages=0, table_pages=0, vms=0` after completion):

4 workers (`taskset -c 12-15`, 3 `http-bench` clients on CPUs `6–11`, 128
connections, 2 s warmup + 5 s timed, medians of 3; spread `0.24–3.20%`):

| Route | Input | Host standalone req/s | Ring v3 (prev) req/s | **Unified Ring split req/s** | **Unified Ring `--whole-program` req/s** | p50 / p99 (ms): host; split; whole | Idle → peak RSS (load PSS, MiB): host; split; whole | VM µs / req: v3 → split → whole |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `GET /ssr` | `app.mjs` | 20,711 | 17,871 (84%) | **20,643 (99.7%)** | **21,906 (105.8%)** | 5.46 / 11.21; 5.75 / 12.17; **5.55 / 11.41** | 50.5 → 55.5 (51.6); 121.2 → 244.3 (197.5); **109.2 → 155.7 (119.0)** | 213 → 183.5 → **171.4** |
| | bundle | 20,703 | 18,673 (88%) | **21,195 (102.4%)** | **21,555 (104.1%)** | 5.41 / 11.20; 5.53 / 11.80; **5.66 / 11.48** | 48.1 → 54.2 (50.4); 106.5 → 229.2 (190.9); **107.0 → 151.0 (121.4)** | 204 → 179.2 → **174.0** |
| `POST /json` | `app.mjs` | 135,671 | 87,916 (64%) | **96,063 (70.8%)** | **99,268 (73.2%)** | 0.84 / 1.90; 1.31 / 2.64; **1.25 / 2.54** | 50.7 → 55.4 (51.4); 121.0 → 243.3 (196.3); **109.1 → 135.7 (96.7)** | 36 → 33.0 → **31.2** |
| | bundle | 137,220 | 92,924 (67%) | **98,771 (72.0%)** | **97,855 (71.3%)** | 0.83 / 1.73; 1.24 / 2.53; 1.25 / 2.61 | 46.8 → 53.5 (49.7); 106.8 → 228.2 (190.4); **106.4 → 133.0 (94.8)** | 34 → 31.5 → 31.7 |
| `GET /fixed` | `app.mjs` | 236,414 | 152,725 (64%) | **161,776 (68.4%)** | **158,136 (66.9%)** | 0.54 / 1.05; 0.76 / 1.39; 0.79 / 1.46 | 50.6 → 55.4 (51.4); 120.8 → 242.4 (195.5); **109.0 → 134.1 (94.8)** | 18 → 16.3 → 16.9 |
| | bundle | 235,888 | 156,270 (65%) | **161,434 (68.4%)** | **157,082 (66.6%)** | 0.51 / 0.99; 0.77 / 1.44; 0.79 / 1.42 | 46.6 → 53.4 (49.5); 106.2 → 227.5 (189.2); **106.1 → 131.5 (92.8)** | 17 → 16.4 → 16.9 |

1 worker (`taskset -c 12`, 1 `http-bench` on CPUs `6–7`, medians of 3 at
`c = 32` and unbatched single-request `c = 1`):

| Layout | Route | Input | Host standalone | **Unified Ring split** | **Unified Ring `--whole-program`** |
| --- | --- | --- | ---: | ---: | ---: |
| `1W, c = 32` | `GET /ssr` | `app.mjs` | 5,260 req/s (`6.61 / 9.20 ms`) | **5,304 req/s (`100.8%`, `5.47 / 10.48 ms`)** | **5,654 req/s (`107.5%`, `5.18 / 9.89 ms`)** |
| | | bundle | 5,316 req/s (`6.58 / 9.14 ms`) | **5,490 req/s (`103.3%`, `5.27 / 10.27 ms`)** | **5,606 req/s (`105.5%`, `5.20 / 10.05 ms`)** |
| | `POST /json` | `app.mjs` | 32,697 req/s (`0.82 / 1.73 ms`) | **24,087 req/s (`73.7%`, `1.32 / 2.38 ms`)** | **24,975 req/s (`76.4%`, `1.27 / 2.29 ms`)** |
| | | bundle | 33,869 req/s (`0.79 / 1.63 ms`) | **24,718 req/s (`73.0%`, `1.29 / 2.32 ms`)** | **24,669 req/s (`72.8%`, `1.29 / 2.33 ms`)** |
| | `GET /fixed` | `app.mjs` | 56,534 req/s (`0.50 / 0.94 ms`) | **39,517 req/s (`69.9%`, `0.78 / 1.33 ms`)** | **38,814 req/s (`68.7%`, `0.79 / 1.36 ms`)** |
| | | bundle | 56,299 req/s (`0.50 / 0.89 ms`) | **39,015 req/s (`69.3%`, `0.79 / 1.34 ms`)** | **38,449 req/s (`68.3%`, `0.80 / 1.36 ms`)** |
| `1W, c = 1` (latency) | `GET /ssr` | `app.mjs` | 4,173 req/s (`217 / 682 µs` p50/p99) | **3,901 req/s (`252 / 294 µs`, `207.4 µs` VM)** | **4,068 req/s (`97.5%`, `242 / 289 µs`, `194.3 µs` VM)** |
| | `POST /json` | `app.mjs` | 13,031 req/s (`73 / 110 µs` p50/p99) | **8,978 req/s (`108 / 140 µs`, `63.9 µs` VM)** | **9,249 req/s (`71.0%`, `105 / 134 µs`, `59.7 µs` VM)** |
| | `GET /fixed` | `app.mjs` | 21,518 req/s (`44 / 72 µs` p50/p99) | **12,357 req/s (`78 / 106 µs`, `38.4 µs` VM)** | **12,611 req/s (`58.6%`, `77 / 102 µs`, `36.8 µs` VM)** |

4-worker hardware-reset modes on unbundled `app.mjs` (medians of 3; spread
`0.38–1.06%`, `gc_minors = 0, gc_fulls = 0` across every run):

| Route | KVM `--stateless-reset` | Ring v3 (prev) `--stateless-reset` | **Unified Ring `--stateless-reset`** | **Unified Ring `--epoch-reset auto` (0 GCs)** |
| --- | ---: | ---: | ---: | ---: |
| `GET /ssr` | 3,036 req/s | 3,581 req/s | **5,688 req/s (`1.59×` v3, `1.87×` KVM, `635 µs` VM)** | **14,130 req/s (`3.95×` v3 stateless, `1.08×` stateful KVM, `255 µs` VM)** |
| `POST /json` | 3,840 req/s | 4,414 req/s | **7,822 req/s (`1.77×` v3, `2.04×` KVM, `450 µs` VM)** | **68,287 req/s (`15.5×` v3 stateless, `46.2 µs` VM)** |
| `GET /fixed` | 8,603 req/s | 9,982 req/s | **9,753 req/s (`1.13×` KVM, `358 µs` VM)** | **116,841 req/s (`11.7×` v3 stateless, `23.8 µs` VM)** |

Key takeaways from the unified stack:

- **Surpassing native Linux userspace on SSR:** on real Hono + Preact SSR,
  `vm serve --whole-program` reaches **21,906 req/s (`+5.8%` over host
  standalone)** on unbundled `app.mjs` and **21,555 req/s (`+4.1%`)** on the
  bundle at 4 workers — and **5,654 req/s (`+7.5%`, `21.6%` lower p50)** at 1
  worker (`1.68×` KVM). Even default shared-`L0` split mode reaches **102.4%**
  of host on the bundle (**21,195 req/s**) and **99.7%** on `app.mjs`
  (**20,643 req/s**), with `0.033–0.035` fast module exits per request. At
  `c = 1`, `--whole-program` serves within `2.5%` of host (`4,068` vs `4,173
  req/s`) with **2.36× tighter p99 latency** (`289` vs `682 µs`) thanks to
  zero full GCs and empty-stack turn-boundary minor collections.
- **Memory & density preserved:** `--whole-program` keeps `gc_fulls = 0` and
  holds 4-worker load PSS to **92.8–121.4 MiB** (vs `189.2–197.5 MiB` when 4
  workers each expand a compact `.uksnap` to 24 MiB in private Slot 3 CoW
  pages). Because `Slot 4` is demand-paged and `.uksnap` snapshots stay compact
  until warm serving requests heap growth, `density_bench 100 4 4` retains
  **19.7 KiB/VM** idle `PrivDirty`, **143.8 KiB/VM** post-requests, **19.9
  KiB/VM** post-reclaim (`14.5 µs/VM`), **13 / 54 µs** zero-mmap hot-swap p50,
  and **763k req/s** warm turns.
- **Zero-GC hardware epoch reset:** pre-compacting `L1` lifts strict
  per-request `--stateless-reset` by **59–77%** on `/ssr` and `/json` (`0`
  mid-request GCs), while `--epoch-reset auto` serves **14.1k `/ssr`**,
  **68.3k `/json`**, and **116.8k `/fixed` req/s** with **zero tracing GCs**
  and periodic hardware `RESET_DIRTY` state wipes (exceeding even stateful
  KVM on `/ssr`).

### Density

`density_bench VMs workers turns` reports deltas of the forked worker
processes, per VM. v2 and v3 values are each two bare-metal runs (shown as a
range where they differ); the KVM column shows the v3 pass (matching v2
within noise).

100 VMs, 4 workers:

| Per VM | KVM (v3) | Ring v1 | Ring v2 | Ring v3 |
| --- | ---: | ---: | ---: | ---: |
| Phase A spawn time | 121.7–130.3 µs | — | — | **11.0–14.6 µs** |
| idle: PSS / private dirty | 13.8–13.9 / 13.4–13.9 KiB | 36.9 / 21.1 KiB | 37.9–38.9 / 20.7–21.3 KiB | **36.5–39.2 / 19.7–21.6 KiB** |
| after requests: PSS / private dirty | 245.4–246.0 / 191.8–192.4 KiB | 401.6 / 294.1 KiB | 310.4–310.9 / 206.7–207.4 KiB | **296.9–298.8 / 148.6–149.9 KiB** |
| Phase C `reset_and_reclaim_idle` time | 22.9–23.8 µs | — | — | **14.3–17.0 µs** |
| after reclaim: PSS / private dirty | 29.1–29.5 / 13.8–14.4 KiB | 126.4 / 21.3 KiB | 183.9–184.2 / 76.2–76.8 KiB | **170.8–171.4 / 20.7–22.0 KiB** |
| all turns, including turn-1 faults | 30,679–30,922 req/s | 55,022 req/s | 49,016–49,375 req/s | **53,147–53,313 req/s** |
| warm turns | 283,554–287,632 req/s | 344,828 req/s | 669,643–696,056 req/s | **710,900–731,707 req/s** |
| warm `KVM_RUN` p50 / p99 | 10 / 21–23 µs | 8 / 17 µs | 3 / 9 µs | **3 / 10–13 µs** |
| Phase D zero-mmap `L0+L1`: swap p50 (p99) / swap+req p50 (p99) | 23 (30–40) / 81 (93–113) µs | 43 / 241 µs | 37–38 / 263–267 µs | **13 (16–18) / 55 (63–66) µs** |
| Phase D layered `L0`: swap p50 (p99) / swap+req p50 (p99) | 24 (31) / 82 (89–102) µs | 342 / 472 µs | 208–211 / 349–360 µs | **13 (15–16) / 55 (57–60) µs** |

300 VMs, 8 workers:

| Per VM | KVM (v3) | Ring v1 | Ring v2 | Ring v3 |
| --- | ---: | ---: | ---: | ---: |
| Phase A spawn time | 66.5–71.3 µs | — | — | **5.0–10.9 µs** |
| idle: PSS / private dirty | 11.9–12.9 / 11.8–13.1 KiB | 23.5 / 17.8 KiB | 24.2–24.7 / 17.9–18.6 KiB | **24.4–25.3 / 18.5–18.8 KiB** |
| after requests: PSS / private dirty | 213.6–214.8 / 189.9–191.4 KiB | 330.3 / 290.9 KiB | 203.5–204.0 / 146.5–147.2 KiB | **201.4–202.1 / 146.8–147.0 KiB** |
| Phase C `reset_and_reclaim_idle` time | 15.6–16.4 µs | — | — | **10.2–11.5 µs** |
| after reclaim: PSS / private dirty | 23.0–23.9 / 12.1–13.5 KiB | 56.6 / 17.9 KiB | 76.0–76.3 / 18.6–19.2 KiB | **74.1–74.4 / 18.8–19.0 KiB** |
| all turns, including turn-1 faults | 53,971–54,996 req/s | 99,627 req/s | 92,531–94,377 req/s | **94,133–95,038 req/s** |
| warm turns | 411,335–429,594 req/s | 616,016 req/s | 1,003,344–1,167,315 req/s | **1,014,656–1,216,216 req/s** |
| warm `KVM_RUN` p50 / p99 | 14 / 26–27 µs | 8 / 21 µs | 3 / 11 µs | **4 / 12–13 µs** |
| Phase D zero-mmap `L0+L1`: swap p50 (p99) / swap+req p50 (p99) | 23 (31–32) / 81 (93–101) µs | 43 / 234 µs | 37 / 263–265 µs | **13 (15–18) / 55 (63–66) µs** |
| Phase D layered `L0`: swap p50 (p99) / swap+req p50 (p99) | 24 (30) / 82 (92–95) µs | 347 / 477 µs | 205–212 / 352–360 µs | **13 (15–17) / 52–54 (57–60) µs** |

Every run ends with all tenants serving clean turn-1 requests after
reclaim, and the module counters read 0 afterwards.

- **Memory after requests & reclaim (Fix 3 resolved):** in v2, the 100-VM
  run kept `76.2–76.8 KiB/VM` private dirty after reclaim (and `207 KiB/VM`
  after requests) because `MaterializedSnapshot` populated `clean_view`'s
  memfd via `pwrite` without mapping pages in the parent (`mapcount == 1` in
  a sole worker made Linux `smaps` classify shared read-only shmem pages as
  `Private_Dirty`), combined with 4-worker/4-tenant modulo sharding in
  `density_bench`. Mapping `clean_view` RW+`MAP_SHARED` up front and locking
  it down with `mprotect(PROT_READ)` (plus checking the `OutputPage` SPSC
  mailbox against `clean_slice()` on idle reclaim) resolves both:
  - Post-requests private dirty is now **`148.6–149.9 KiB/VM`** (100 VMs) and
    **`146.8–147.0 KiB/VM`** (300 VMs) — **22–23% below KVM's `190–192 KiB/VM`**
    at both densities (and lower total PSS than KVM at 300 VMs: `201–202` vs
    `214–215 KiB/VM`).
  - Post-reclaim private dirty returns cleanly to the idle baseline at both
    densities (**`20.7–22.0 KiB/VM`** at 100 VMs, **`18.8–19.0 KiB/VM`** at
    300 VMs), with `reset_and_reclaim_idle` running **1.5× faster than KVM**
    (`14.3–17.0` vs `22.9–23.8 µs/VM` at 100 VMs; `10.2–11.5` vs `15.6–16.4
    µs/VM` at 300 VMs).
  - The ring's PSS still includes the Slot 0 shmem pages each worker faults
    in lazily (`fork()` does not copy a shared mapping's page tables), so
    private dirty is the per-VM comparison.
- **Throughput & spawn:** Phase A spawn is **7–10× faster than KVM**
  (`11.0–14.6` vs `121.7–130.3 µs/VM` at 100 VMs; `5.0–10.9` vs
  `66.5–71.3 µs/VM` at 300 VMs), and clean parallel teardown of 300 VMs takes
  `9.4–11.9 ms` vs `> 600 ms` on KVM. Warm turns run **2.5–2.9× KVM**
  (`711–732k` and `1.01–1.22M req/s` at `3–4 µs` p50), and all-turns
  (including Turn-1 faults) run **1.73–1.74× KVM** (`53.1–53.3k` and
  `94.1–95.0k req/s`).
- **Hot-swaps (Fix 2 resolved):** with surgical Mode-B `INVAL_RANGE`,
  `ArmedDelta`, in-place `MAP_SHARED | MAP_ANONYMOUS` Slot 1 copies, and
  guest `RING_SYSCALL_INVLPG` for Slot 1 NX narrowing, cross-tenant swaps no
  longer remap Slot 3 or refault Slot 0:
  - Zero-mmap `L0+L1` drops from v2 `37–38 / 263–267 µs` to **`13 / 55 µs`**
    (`p99 15–18 / 63–66 µs`) — **4.8× faster swap+req than v2 and 1.47–1.77×
    faster than KVM** (`23 / 81 µs`, `p99 30–40 / 93–113 µs`).
  - Layered `L0` drops from v2 `205–212 / 349–360 µs` to **`13 / 52–55 µs`**
    (`p99 15–17 / 57–60 µs`) — **16× faster swap and 6.4× faster swap+req
    than v2, and 1.49–1.85× faster than KVM** (`24 / 82 µs`, `p99 30–31 /
    89–102 µs`).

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
- **Ring vs KVM** (bare metal, v3):
  - Resets with a Slot 3 template copy only the dirty pages back, in place,
    and surgical per-PTE invalidation (`ring_ps_zap_table()`, `struct
    ring_pstate` `sizeof == 48`) keeps unrelated shadow leaves warm even when
    a turn modifies guest page tables: `reset_to_template` + turn takes
    40–41 µs p50 on the ring against 70 µs on KVM, and stateless 4-worker
    Hono (`--stateless-reset`) runs **1.12–1.18× KVM** across `/fixed`,
    `/json`, and `/ssr` (up from 0.43–0.59× in v2), with `0.3–1.1` slow exits
    per request and 8–26 MiB lower peak RSS. A module without the template
    ioctls keeps the v1 path.
  - Cross-tenant hot-swaps sharing `L0` run zero-`mmap` under
    `RingTemplate::ArmedDelta`, surgical Mode-B `INVAL_RANGE`, in-place
    `MAP_SHARED | MAP_ANONYMOUS` Slot 1 updates, and guest
    `RING_SYSCALL_INVLPG` for Slot 1 NX narrowing, keeping Slot 0 2 MiB
    leaves completely warm (`0` refaults): **13 µs swap / 52–55 µs swap +
    request p50** (both `L0+L1` and `Layered on shared L0`) against `23–24 /
    81–82 µs` on KVM (v2: `37–38 / 263–267 µs` and `205–212 / 349–360 µs`).
  - Slot 3 pages a VM only reads stay shared with `clean_view` (mapped
    RW+`MAP_SHARED` up front, then `mprotect(PROT_READ)` so `mapcount >= 1`
    in the parent); written pages are private copies, pinned: **147–150 KiB
    private dirty per VM** after requests in `density_bench` against
    `190–192 KiB` on KVM (v1: `291–294 KiB`), reclaiming cleanly back to the
    idle baseline (**19–22 KiB/VM**) in `10–17 µs/VM` (`1.5×` faster than
    KVM). Pinned pages are unevictable.
  - Fresh VMs' first turns (read then write taking two module faults) are
    still `3–6%` below v1 on `density_bench` all-turns, while remaining
    **1.73–1.74× KVM**; warm turns run **2.5–2.9× KVM** (`3–4 µs` p50).
  - Delta capture and dirty drains read the module's log (`GET_DIRTY_LOG`,
    one bit per Slot 3 page); `/proc/self/pagemap` only without templates.
  - Cross-backend `.uksnap` separation is intentional: each backend uses its
    own `--cache-dir` and snapshots (a KVM-captured HTTP L1 also serves on
    the ring; a ring-captured HTTP L1 does not serve on KVM; see Host).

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
