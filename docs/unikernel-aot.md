# Bare-Metal Wasmtime + Native AoT Unikernel Plan

Architecture and phased implementation plan for compiling Offscript TypeScript
and JavaScript programs into native AoT WebAssembly GC (`.cwasm`) images booted
directly as Ring-0 unikernels inside lightweight hardware microVMs — with no
guest Linux kernel, initramfs, POSIX userland, or in-guest JIT compiler.

Related: [`docs/native-typescript.md`](native-typescript.md),
[`docs/security.md`](security.md), [`docs/benchmarks.md`](benchmarks.md).

---

## 1. Goals & Multi-Tenant Operating Envelope

The target deployment model is **one hardware-isolated microVM per tenant
program**, packed at **1,000–5,000+ active microVMs per host** with native
Cranelift machine-code throughput:

| Metric | Linux `compile --standalone` today | Linux microVM (Firecracker + Alpine/vmlinux) | **Offscript AoT Unikernel Target** |
| :--- | :--- | :--- | :--- |
| Isolation boundary | Host OS process | Hardware KVM / Hypervisor | **Hardware KVM / Hypervisor** |
| Guest OS kernel overhead | 0 (shares host kernel) | ~15–30 MiB RSS + 10–40 ms boot | **0 (Wasmtime *is* Ring 0)** |
| Cold boot to first JS line | 7.5 ms (cached) / 26 ms (`memfd`) | ~25–120 ms | **1.5–3.0 ms** (`< 0.5 ms` CoW snapshot) |
| Unique dirty RAM / instance (Native TS) | ~24 MiB | ~40+ MiB | **≤ 768 KiB** guest dirty pages |
| Unique dirty RAM / instance (ES2025+ HTTP) | ~25–30 MiB | ~45–60 MiB | **1.2–2.5 MiB** guest dirty pages |
| Code & runtime `.cwasm` sharing across $N$ VMs | Page-cache shared via `~/.cache` | Duplicated in guest RAM unless DAX | **1 host page-cache copy across all $N$ VMs** |
| Guest compiler attack surface | `enable_compiler(false)` in HTTP | Varies | **None (`cranelift` excluded from binary)** |

---

## 2. VMM Strategy: Start on `QEMU microvm`, Stay Portable via `PVH + VirtIO`

### Primary Bring-Up VMM: `QEMU -M microvm` (`-enable-kvm`)

We pick **`qemu-system-x86_64 -M microvm -enable-kvm`** as VMM #1 while
designing the hardware boundary so **Firecracker**, **Cloud Hypervisor**, and
**`libkrun`** require only tiny transport/boot adapters rather than kernel
rewrites:

1. **Same minimalist machine model as Firecracker:** QEMU's `microvm` machine
   type (`-M microvm,x-option-roms=off,pit=off,pic=off,rtc=off`) was modeled
   directly after Firecracker: PVH direct ELF boot, no BIOS/UEFI firmware delay,
   no PCI bus required, and `virtio-mmio` transports.
2. **Superior Ring-0 bring-up ergonomics & CI availability:** `qemu-system-x86_64`
   (10.2+) and `/dev/kvm` are already present on the development host, support
   `-gdb` + `-d int,cpu_reset` for debugging Ring-0 page-table/IDT trap faults,
   and fall back to TCG on unprivileged CI runners without `/dev/kvm`.

### Cross-VMM Hardware Abstraction Contract

```mermaid
flowchart TD
    subgraph App["Offscript Guest (.cwasm AoT — Wasm GC + Native Machine Code)"]
        TS["Strict Native TS (0-GC hot paths / drivers)"]
        JS["ES2025+ JS & HTTP Handler (fs_http_in / fs_http_out)"]
    end

    subgraph Runtime["Unikernel Ring-0 Runtime (#![no_std] Rust)"]
        WT["wasmtime (runtime + gc + gc-copying, enable_compiler=false)"]
        HB["offscript-unikernel-host (libm/musl_math, WeakRef, pvclock, rdrand)"]
        VM["Ring-0 VM & Traps (4-level PTEs, W^X CustomCodeMemory, IDT #PF/#DE/#UD)"]
    end

    subgraph HAL["Portable Platform HAL (BootInfo + Clock + VirtioTransport)"]
        PVH["x86_64 PVH ELF Note (XEN_ELFNOTE_PHYS32_ENTRY) / ARM64 Image+FDT"]
        MMIO["VirtIO-MMIO (QEMU microvm, Firecracker, libkrun)"]
        PCI["VirtIO-PCI / PMEM (Cloud Hypervisor, QEMU q35 — Phase 5)"]
    end

    App --> WT
    App --> HB
    WT --> VM
    HB --> HAL
    VM --> HAL
```

- **One boot binary across x86_64 VMMs (`XEN_ELFNOTE_PHYS32_ENTRY`):**
  Embedding Xen PVH ELF note `18` (`XEN_ELFNOTE_PHYS32_ENTRY`) lets **QEMU
  `microvm`**, **Firecracker**, **Cloud Hypervisor**, and **`libkrun`** (`linux-loader`)
  jump straight into our uncompressed 64-bit ELF without BIOS, UEFI, GRUB, or
  real-mode trampolines. The VMM passes `hvm_start_info` in `%ebx` with the
  guest physical memory map (`memmap_paddr`), kernel command line
  (`cmdline_paddr`), and optional boot modules (`modlist_paddr`).
  *(On `aarch64`, the equivalent universal contract across all four VMMs is the
  64-byte ARM64 Linux `Image` header with the Flattened Device Tree pointer in `x0`.)*
- **Zero-`vmexit` time & randomness:**
  - `offscript:js::now` (`Date.now()`, `performance.now()`): read `RDTSC` scaled
    through KVM paravirtualized `kvm-clock` (`MSR_KVM_SYSTEM_TIME_NEW` /
    `MSR_KVM_WALL_CLOCK_NEW`) in guest memory — **0 `vmexit`s per clock read**.
  - Preemption & JS timers: Local APIC timer in `TSC-Deadline` mode
    (`MSR_IA32_TSC_DEADLINE`, 1 MSR write per deadline change).
  - `offscript:js::random` & Web Crypto: `RDRAND`/`RDSEED` seeding a per-vCPU
    ChaCha stream (**0 `vmexit`s**), with `virtio-rng` fallback.
- **Batched console & deterministic exit:**
  - Buffer `fd_write` lines into 16-byte `rep outsb` bursts (`0x3F8` 16550A FIFO
    or `0xE9` debugcon) or `virtio-console` DMA descriptors so logging never
    degrades into one `PIO` `vmexit` per byte.
  - Deterministic VM exit via `isa-debug-exit` (QEMU test harness), `i8042` /
    ACPI reset, or `hlt` + shutdown notification on Firecracker/Cloud Hypervisor.
- **Tiered Multi-Tenant Host↔Guest I/O (One Guest ABI, Zero-Copy Fast Path):**
  - Inside Wasm, compiled HTTP/RPC guests always read `fs_http_in` and write
    `fs_http_out` in linear memory (`src/http/guest.rs`). A thin Ring-0
    `GuestIoChannel` trait backs that boundary with three tiers:
    1. **Portable baseline — `virtio-vsock` (`VirtioMmio` / `VirtioPci`):**
       Zero guest TCP/IP stack and zero host TAP/NAT per VM; works out-of-the-box
       on stock QEMU `microvm` (`vhost-vsock-device`), Firecracker, Cloud
       Hypervisor, and `libkrun` (~10–25 µs RTT, 2 copies).
    2. **Zero-QEMU-hop — `vhost-user` / `ivshmem-doorbell` (`memory-backend-memfd,share=on`):**
       QEMU passes the guest physical RAM `memfd` + KVM `ioeventfd`/`irqfd`
       directly over `SCM_RIGHTS` to our own Rust host router (`vhost-user-vsock-device`
       on `virtio-bus` or `ivshmem-doorbell` with `pcie=on`). QEMU leaves the
       data path completely; the host router reads/writes lock-free SPSC rings in
       shared guest memory directly (~0.3–2 µs RTT, adaptive polling before
       `hlt`/`irqfd`, 0 intermediate socket buffers).
    3. **Max-density endgame — Synchronous `VMEXIT` Call Gate (Embedded `kvm-ioctls` / `libkrun`):**
       For 2,000–5,000+ VMs/host without QEMU's ~15 MiB userspace process
       overhead, a host worker thread writes directly into host-mapped
       `fs_http_in` (mapped Read-Only in guest EPT to prevent double-fetch
       TOCTOU), runs `ioctl(KVM_RUN)`, and catches a single `PIO`/`vmcall`
       yield when `fs_http_out` is ready (~0.4–0.7 µs RTT, 0 thread switches,
       `< 300 KiB` host VMM overhead per VM).
  - Abstracting VirtIO queues over `VirtioTransport` (`MmioTransport` +
    `PciTransport`) also keeps `virtio-net`, `virtio-blk`, and `virtio-pmem`
    pluggable when full standalone devices are needed.

---

## 3. Cost & Memory Model: Packing Thousands per Host

To pack thousands of VMs on one host, **every 4 KiB page dirtied inside the
guest multiplies by $N$ tenants**, whereas **unmodified read-only pages backed
by host files share a single physical page in the Linux host page cache**.

### Critical Rule: Never Decompress `.cwasm` Inside Guest RAM in Fleet Mode

On Linux (`src/standalone.rs`), a standalone executable zstd-decompresses its
`.cwasm` once into `~/.cache/offscript` (or a `memfd`) and `mmap`s it. Inside an
ephemeral microVM with no persistent disk cache, decompressing zstd inside the
guest would allocate and dirty megabytes of private guest physical pages in
*every* VM, defeating cross-VM page sharing.

Instead, `.cwasm` payloads are **uncompressed, 4 KiB-page-aligned**, and executed
**in-place** via `unsafe { Module::deserialize_raw(&engine, ptr) }` across two
packaging modes that share the exact same in-guest loader:

1. **Developer / Single-File Mode (`offscript compile --unikernel app.js -o app.elf`):**
   - PVH ELF loaders (`linux-loader`, QEMU `load_elf`) only map `PT_LOAD`
     segments into guest RAM and ignore bytes appended past the end of the ELF.
   - The packager writes a 4 KiB-aligned `PT_LOAD` segment carrying the
     uncompressed `.cwasm` (and optional custom sections) directly into
     `app.elf` and patches a small descriptor symbol so `app.elf` boots anywhere
     with `-kernel app.elf` and zero runtime copies.
2. **Multi-Tenant Fleet Mode (`offscript compile --unikernel-split`):**
   - Uses Offscript's unit separation (`--link runtime`, `src/units.rs`):
     1. **`offscript-unikernel.elf`** (~1.5–2.5 MiB stripped `#![no_std]` kernel + Wasmtime runtime) — identical for all VMs.
     2. **`runtime.cwasm`** (+ optional lazy `regex.cwasm`, `temporal.cwasm`, `intl.cwasm`) — identical for all VMs on an Offscript build.
     3. **`tenant.cwasm`** — small per-tenant program unit.
   - Mapped into guest physical address space as read-only host-file-backed
     memory (`virtio-pmem` / NVDIMM DAX in QEMU & Cloud Hypervisor, or
     `MAP_PRIVATE` file-backed guest memory / CoW VM snapshot in Firecracker &
     `libkrun`), located via `offscript.cwasm=<len>@<phys>` on the kernel
     command line or PVH `hvm_modlist_entry`.
   - **Result:** 2,000 VMs share **one physical host copy** of the kernel and
     shared JS runtime `.cwasm`.

### Per-VM Private Dirty Memory Budget (Steady State)

| Subsystem | Virtual Reservation | Committed Physical Pages (Native TS) | Committed Physical Pages (JS / HTTP) | Mechanism |
| :--- | ---: | ---: | ---: | :--- |
| Boot structs, GDT/IDT, 4-level PTEs, per-CPU TLS | 64 KiB | **48 KiB** | **64 KiB** | Static BSS + small page-table pool |
| Kernel + Wasm call stack (with guard page) | 2–4 MiB | **32–64 KiB** | **64–128 KiB** | Demand-faulted on `#PF`, unmapped guard page |
| Kernel heap (`Engine`, `Store`, `VMContext`, VirtIO rings) | Dynamic | **192 KiB** | **320–512 KiB** | `#![no_std]` allocator (`talc`/`dlmalloc`), lazy `NativeServices` |
| Wasm linear memory (+ 4 GiB virtual guard) | 4 GiB + guard | **64 KiB** (1 page) | **128–256 KiB** | Demand-faulted 4 KiB frames (`custom-virtual-memory`) |
| Wasm GC heap (`Generational` / `MarkCompact`) | 512 KiB – 2 MiB initial | **0–64 KiB** | **256 KiB – 1 MiB** | Demand-faulted pages; `gc_heap_initial_size` tuned for microVM |
| **Total guest unique dirty RAM** | — | **~400–600 KiB** | **~0.9–2.0 MiB** | Reclaimed between requests via free-page reporting |

- **Returning freed guest pages to the host:** Wire Offscript's existing
  `embedding::trim_memory`, `reclaim_gc_heap_pages`, and `discard_linear_range`
  (`src/embedding.rs`) to **VirtIO-balloon free-page reporting** (or KVM page
  discard hypercalls) so post-GC / post-request unused 4 KiB frames trigger
  `MADV_DONTNEED` in the host VMM immediately.

---

## 4. Wasmtime `#![no_std]` + AoT Technical Design

### 4.1 Audit of the Pinned Wasmtime 50 Fork (`jeromegn/wasmtime`)

`crates/wasmtime` (`#![no_std]` at `crates/wasmtime/src/lib.rs:390`) already
supports bare-metal AoT execution with:

```toml
wasmtime = {
    default-features = false,
    features = [
        "runtime",
        "gc",
        "gc-copying",
        "custom-virtual-memory",
        "custom-native-signals",
    ]
}
```

Auditing the fork (`rev = e9253ca`) reveals **only 6 `std::` sites** outside
`#[cfg(feature = "std")]` when `compile` and `component-model` are disabled:

1. `crates/environ/src/lib.rs:135`: `offscript_small_integers()` uses
   `std::sync::OnceLock` + `std::env::var("OFFSCRIPT_SMALL_INTEGERS")` → return
   `true` under `#[cfg(not(feature = "std"))]`.
2. `crates/wasmtime/src/runtime/vm/gc/enabled/mark_compact.rs:116`:
   `survival_limit_override()` (`OnceLock` + `std::env::var`) → return `None`
   under `#[cfg(not(feature = "std"))]`.
3. `mark_compact.rs:224–262`: `SweepPolicy` environment overrides → return
   `SweepPolicy::default()` under `#[cfg(not(feature = "std"))]`.
4. `mark_compact.rs:847–860, 1027, 4097`: `OFFSCRIPT_GC_PAUSE` / `std::eprintln!`
   diagnostics (`Clock` at line 831 already gates `std::time::Instant` on
   `#[cfg(feature = "std")]`) → gate remaining print/time blocks on `std`.
5. `mark_compact.rs:2608, 3992`: `std::is_x86_feature_detected!("popcnt")` →
   use `cfg!(target_feature = "popcnt")` under `no_std` (unikernel targets
   `x86-64-v2`+, which mandates `popcnt`).
6. `mark_compact.rs:4427` (`OFFSCRIPT_GC_HUGEPAGES`) &
   `free_list.rs:787` (`std::cmp::min` → `core::cmp::min`).

### 4.2 Ring-0 Implementation of `wasmtime-platform` (`capi.rs`)

1. **Hardware Float ABI & CPU Feature Verification:**
   Compile the unikernel with hardware SSE/AVX enabled (custom target spec or
   `-C target-feature=+sse2,+sse3,+ssse3,+sse4.1,+sse4.2,+popcnt,+cmpxchg16b`
   with soft-float disabled, or `Config::x86_float_abi_ok(true)` + `raw-cpuid`
   in `Config::detect_host_feature`). Enable `CR0.MP`, `CR4.OSFXSR`,
   `CR4.OSXMMEXCPT`, and `CR4.OSXSAVE` (`XCR0` for AVX when advertised by CPUID)
   in the 64-bit boot stub before calling Rust `kmain`.
2. **Single-Instruction Per-vCPU TLS (`wasmtime_tls_get` / `wasmtime_tls_set`):**
   Store a per-CPU struct at `IA32_GS_BASE` (`x86_64`) / `TPIDR_EL1` (`aarch64`)
   holding Wasmtime's 2 TLS pointer slots (`slot 0` and `slot 1`) so TLS reads
   and writes are a single `mov rax, gs:[slot*8]`.
3. **`W^X` Zero-Copy Code Publishing (`CustomCodeMemory`):**
   Implement `wasmtime::CustomCodeMemory` (`required_alignment = 4096`):
   `publish_executable(ptr, len)` walks the Ring-0 page table for `[ptr, ptr+len)`,
   splits any 2 MiB hugepage into 4 KiB PTEs, sets `Present` and clears `RW` +
   `NX` (`RX` only), and executes `invlpg` (or `ic ivau` + `dsb ish` + `isb` on
   AArch64).
4. **Virtual Memory & Demand Paging (`wasmtime_mmap_*`, `wasmtime_mprotect`):**
   Manage a dedicated high-half virtual address arena (e.g. `0xffff_a000_0000_0000..`,
   capable of ribuan 4 GiB Wasm guard reservations). `wasmtime_mmap_new`
   allocates virtual address space without allocating physical frames; when
   `prot_flags` permits read/write, physical 4 KiB frames are allocated and
   zeroed lazily on `#PF` (or unmapped on `wasmtime_munmap` / `PROT_NONE` guard
   regions).
5. **Ring-0 Hardware Trap Handling (`wasmtime_init_traps`):**
   - If `#PF` hits a lazy-committed RW virtual page, allocate a zeroed 4 KiB
     physical frame, map the PTE, and `iretq` straight back to Wasm.
   - If `#PF` hits an unmapped/guard page (Wasm out-of-bounds memory access or
     stack-overflow guard page), or if `#DE` (integer divide by zero) or `#UD`
     (Cranelift `ud2` `unreachable` / Wasm trap) fires, pass
     `(frame.rip, frame.rbp, has_fault_addr, cr2)` to Wasmtime's registered
     `wasmtime_trap_handler_t`. Because both kernel and Wasm run in Ring 0,
     `iretq` / unwinder resumption happens without privilege-ring switching.

### 4.3 `#![no_std]` Offscript Runtime Host Crate (`crates/unikernel-host`)

To keep normal `offscript` CLI builds untouched and keep the unikernel free of
`std`/`tokio`/`hyper`/`oxc`/`tsrs`:

- Factor the pure runtime host imports out of `src/javascript.rs` and
  `src/embedding.rs` into a small `#![no_std]` + `alloc` crate
  (`crates/unikernel-host`):
  - `offscript:js` math (`libm` + `src/musl_math.rs`, both already pure math),
  - `offscript:js` `now` and `random` via a `PlatformClockRng` trait,
  - `offscript:weak` (`WeakRef` / `FinalizationRegistry` sentinel queue over
    `wasmtime::offscript::*`),
  - `offscript:engines` `load`: instantiates precompiled `regex.cwasm`,
    `temporal.cwasm`, and `intl.cwasm` slices from memory on first use,
  - `offscript:compression` (optional pure-Rust `flate2`/`miniz_oxide` under `alloc`).
- Compilation on the build host uses `src/target.rs`
  (`Translation::install_host_boundary`) or `src/http/guest.rs` so WASI imports
  are stripped at compile time down to `fd_write` / `fs_http_in` / `fs_http_out`.

---

## 5. Direct Hardware & CPU Access from Wasm / Native TypeScript

Because Wasm executes in Ring 0 in the same address space as devices, drivers or
low-level workloads written in **strict native TypeScript** (or linked Wasm
modules) can opt into capability-gated hardware primitives:

1. **Zero-Crossing MMIO (`memory $mmio`) & DMA (`memory $dma`):**
   - Map device BAR physical pages with `PAT` Uncacheable (`PCD | PWT`) flags
     into a secondary Wasm linear memory. Using Wasm atomic loads/stores
     (`i32.atomic.load` / `i32.atomic.store`) prevents Cranelift from
     coalescing or dead-store-eliminating register accesses — **0 host/Wasm
     crossings per MMIO operation**.
   - Back `$dma` with pinned physical pages and expose
     `hw:dma/phys_addr(offset: i32) -> i64` for programming VirtIO / NVMe rings.
2. **CPU Intrinsics:**
   - Control-plane host imports (`hw:cpu/cpuid`, `hw:cpu/rdmsr`, `hw:cpu/wrmsr`)
     cost ~5–10 ns in Ring 0 (ordinary function call, no `syscall`).
   - Hot-path intrinsics (`hw:intrinsic/rdtsc`, `port_in*`, `port_out*`,
     `pause`, `mfence`) can lower inline in Cranelift to 1–2 native instructions.
3. **GC-Safe Interrupt Dispatch (Top-Half ISR + Wasmtime Epoch Safepoints):**
   - Hardware ISRs never jump directly into Wasm mid-allocation.
   - A ~20-instruction naked Rust ISR masks/EOIs the APIC, pushes an IRQ mask to
     a lock-free shared word, and calls `Engine::increment_epoch()`. Wasm wakes
     immediately from `hlt` (if idle) or yields cleanly at the next Cranelift
     epoch/GC safepoint to run the bottom-half handler.

---

## 6. Phased Implementation Roadmap & Validation Gates

All host-side builds and checks run through `scripts/agent-cargo.sh` and
`scripts/agents.py check --path .` so shared host build limits, Test262, and
`scripts/perf-gate.py` remain unaffected.

### Phase 0 — Wasmtime Fork `#![no_std]` Gate (Local Path Override)
- **Work:** Clone `jeromegn/wasmtime` (`e9253ca`) locally, override the
  `wasmtime`/`cranelift*` `[patch.crates-io]` entries via local `path = "..."`,
  and add `#[cfg(feature = "std")]` guards around the 6 `std::` sites
  (`crates/environ/src/lib.rs`, `mark_compact.rs`, `free_list.rs`).
- **Validation:** `cargo check --target x86_64-unknown-none --no-default-features --features runtime,gc,gc-copying,custom-virtual-memory,custom-native-signals`
  passes cleanly with zero warnings.

### Phase 1 — Minimal PVH Unikernel Boot + AoT Smoke (`signals_based_traps=false`)
- **Work:** Create isolated `crates/unikernel` (`#![no_std]` binary crate, not
  pulled into normal `offscript` CLI builds):
  - PVH ELF note (`XEN_ELFNOTE_PHYS32_ENTRY`), 32→64-bit transition, SSE/AVX
    enablement, GDT, `GSBASE` TLS, physical memory map parser (`hvm_start_info`),
    `talc`/`dlmalloc` global allocator, batched `0x3F8`/`0xE9` console, and
    `isa-debug-exit`.
  - Boot with `signals_based_traps(false)` + `CustomCodeMemory` loading an
    embedded AoT Native TypeScript `.cwasm` (`Module::deserialize_raw`) and
    verifying console output.
- **Validation:** Boots and exits cleanly under
  `qemu-system-x86_64 -M microvm -enable-kvm -nographic -kernel ...` in **< 5 ms**
  wall time.

### Phase 2 — Ring-0 Page Tables, Demand Paging & IDT Native Traps
- **Work:**
  - Implement 4-level Ring-0 page-table manager (`wasmtime_mmap_*`,
    `wasmtime_mprotect`) with virtual address reservation, `W^X` PTE splits in
    `CustomCodeMemory`, and lazy 4 KiB physical frame commit on `#PF`.
  - Wire IDT `#PF`, `#DE`, and `#UD` handlers to `wasmtime_init_traps` and switch
    AoT compilation to `signals_based_traps(true)` (restoring zero-branch 4 GiB
    bounds checks and stack guard pages).
- **Validation:** Dedicated trap test suite in QEMU `microvm` covering:
  out-of-bounds linear memory traps, integer divide-by-zero traps, `unreachable`,
  deep recursion `RangeError` / stack-guard recovery, and multi-cycle
  `Generational` + `MarkCompact` GC stress runs.

### Phase 3 — `#![no_std]` Offscript JS Runtime Bridge & `compile --unikernel`
- **Work:**
  - Extract `crates/unikernel-host` (`offscript:js`, `offscript:weak`, `pvclock`
    `now`, `rdrand` `random`, lazy `.cwasm` engine loader).
  - Add `--target unikernel-x86_64` (`x86_64-unknown-none`) packaging to
    `offscript compile` that emits a self-contained PVH `.elf` with a
    4 KiB-aligned `PT_LOAD` `.cwasm` segment (plus `--unikernel-split` for
    shared runtime/unit artifacts).
- **Validation:** Full ES2025+ scripts, `Promise`/microtask drain, `RegExp`,
  `WeakRef`/`FinalizationRegistry`, and selected JS Zoo benchmarks execute in
  `qemu -M microvm -enable-kvm` within **±3% of native Linux `offscript`** CPU
  time at **< 2 MiB** committed guest physical pages.

### Phase 4 — `GuestIoChannel` (Shared-Memory Ring / `vhost-user` + `virtio-vsock`) + APIC Timers + Page Reclaim
- **Work:**
  - Define `GuestIoChannel` driving `fs_http_in` / `fs_http_out`
    (`src/http/guest.rs`), with both:
    - **Portable `virtio-vsock`** (`VirtioMmio`) for stock Firecracker / Cloud
      Hypervisor / QEMU `microvm`, and
    - **Zero-copy shared-memory SPSC ring** (`memory-backend-memfd,share=on` +
      `vhost-user` / `ivshmem-doorbell` on QEMU, or synchronous `PIO`/`vmcall`
      on an embedded `kvm-ioctls` / `libkrun` runner).
  - Wire Local APIC `TSC-Deadline` interrupts to JS `setTimeout` and Wasmtime
    `increment_epoch()` request timeouts (`--timeout-ms`).
  - Add `virtio-balloon` free-page reporting to `embedding::trim_memory`.
- **Validation:** End-to-end `serve(req => new Response(...))` unikernel
  throughput and sub-2 µs round-trip latency on the shared-memory channel,
  timeout preemption test, and post-GC host RSS drop verification.

### Phase 5 — Multi-VMM Portability & 1,000-VM Density Harness
- **Work:**
  - Verify identical PVH ELF boot + `virtio-vsock` across **Firecracker**,
    **Cloud Hypervisor** (adding `VirtioPci` + `virtio-pmem` DAX), and
    **`libkrun`**, plus `aarch64-unknown-none` (`Image` + FDT).
  - Build `bench/unikernel-density.py` launching 500–2,000 concurrent microVMs
    sharing one `offscript-unikernel.elf` + `runtime.cwasm` via host file-backed
    mappings / CoW snapshots.
- **Validation:** Measure total host physical memory (`PSS` vs `RSS`), cold boot
  p50/p99, snapshot-restore latency, and aggregate req/s across 1,000 live
  tenant microVMs.
