# CPL3 ring: `/dev/offscript-ring`

`crates/unikernel-ring-kmod/` holds a Linux 7.3.8 kernel module.
`offscript_ring.ko` runs a unikernel tenant at CPL3, under its own CR3, on the
host CPU in host mode:

- Entry uses IRETQ.
- Hypercalls use SYSCALL.
- There is no VMRUN, so `in_guest_mode` stays 0.

It is a KPTI/Dune-style sandbox. Tenant memory uses ordinary 4-level hardware
page tables with 2 MiB leaves where THP backs them. The Rust `RingBackend` in
`crates/unikernel-vmm` (branch `t3/unikernel-cpl3-ring`) drives it through
the ABI in `include/offscript_ring.h`.

## ABI

The ABI is frozen at version 1. The UAPI header asserts every size and offset;
the module also checks them with `BUILD_BUG_ON`.

| Struct | Bytes |
| --- | ---: |
| `mem_slot` | 32 |
| `inval_range` | 16 |
| `regs` | 160 |
| `fault_frame` | 192 |
| `run` | 240 |

`OFFSCRIPT_RING_RUN` is `0xC0F0AF04`.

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

## Excursion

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
2. Swap PKRU and zero `U_CET`. On Intel only, also zero `SYSENTER_CS`, so that
   `sysenter` faults with #GP instead of entering Linux.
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

## Memory

Shadow tables are filled lazily on #PF. Leaves are pinned with
`pin_user_pages_fast(FOLL_LONGTERM)`. A writable translation is pinned with
`FOLL_WRITE` on first touch, whether read or write:

- CoW breaks once.
- From then on the VMM and the tenant share that private page.
- VMM writes are visible without INVAL.

Read-only translations are pinned without `FOLL_WRITE`. Linux unshares
MAP_PRIVATE pages (memfd page cache, the zero page) even for R/O long-term
pins, so those stay coherent too. MAP_SHARED page cache stays shared between
VMs. Only *remapping* slot memory needs `INVAL_RANGE`; that includes
`munmap`, `MAP_FIXED`, `MADV_DONTNEED` and `MADV_REMOVE`.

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
- **Counters.** `/sys/module/offscript_ring/parameters/{pinned_pages,
  table_pages,vms}` report the totals. Unload warns if any is nonzero.

Cost note: the tenant's pinned pages are unevictable, and a pinned page is not
shared with its MAP_PRIVATE source. KVM gets coherence *and* sharing from MMU
notifiers without pins. The next step for memory is
`mmu_interval_notifier`-based invalidation, which would drop the pins. That
needs an IPI kick of the running CPU, since the tenant TLB is flushed on every
entry.

## Testing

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
| `leaks` | Counters back to zero |

Results on 2026-12-16:

- Three consecutive KVM runs pass, as do TCG runs with and without
  `+pcid`.
- Each run passes every check, with clean unloads, leak counters at zero, and
  no warnings in the kernel log.
- Neither this host nor TCG exposes PCID, and the QEMU guest has no
  `user_shstk`. The PCID (`CR3_NOFLUSH`) and `U_CET` paths are therefore
  untested.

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

The ring has not yet been measured on bare metal.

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
  bare metal only after a full pass there.
