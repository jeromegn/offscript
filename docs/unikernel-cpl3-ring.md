# CPL3 ring backend (`/dev/offscript-ring`)

The unikernel normally runs in Ring 0 of a KVM guest. Hosts without
hardware virtualization (cloud VMs without nested VMX/SVM) cannot use KVM.
For them, the `offscript_ring.ko` Linux module runs the **same ELF** at CPL3
on the host CPU, behind page tables the module owns. There is no `VMRUN` or
`VMLAUNCH`. This document covers the shared ABI, the guest's CPL3 paths and
the host backend in `crates/unikernel-vmm`.

## ABI (`crates/unikernel-abi/src/ring.rs`)

`#[repr(C)]` structures byte-identical to `offscript_ring.h`, with
compile-time size and offset assertions on both sides:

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

## Verification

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

The real module has not run these suites yet. That needs a host, or a QEMU
guest, with `offscript_ring.ko` loaded.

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
    the dirty pages back.
  - Delta capture reads `/proc/self/pagemap` (8 B per Slot 3 page).
  - A module-side dirty log (shadow D bits) would restore the KVM reset
    path. It is the obvious ABI follow-up.
