# Bare-Metal Wasmtime AoT + Custom `kvm-ioctls` MicroVM Plan

Architecture and phased implementation plan for executing Offscript TypeScript
and JavaScript programs as native AoT WebAssembly GC (`.cwasm`) Ring-0
unikernels inside a **purpose-built, zero-legacy `kvm-ioctls` microVM engine**
(`crates/unikernel-vmm` + `crates/unikernel`).

Because we control the deployment environment and host VMM, we **eliminate
QEMU, Firecracker, BIOS/PVH 32-bit boot, VirtIO, `vsock`, `eventfd`/`irqfd`,
virtual APIC emulation, and per-VM vCPU threads** completely.

Related: [`docs/native-typescript.md`](native-typescript.md),
[`docs/security.md`](security.md), [`docs/benchmarks.md`](benchmarks.md).

---

## 1. Target Operating Envelope (Thousands of MicroVMs per Host)

| Metric | Linux `compile --standalone` | Stock Firecracker + Linux Guest | **Offscript `kvm-ioctls` + AoT Unikernel** |
| :--- | :--- | :--- | :--- |
| Tenant isolation | Host OS process | Hardware KVM (`NPT`/`EPT`) | **Hardware KVM (`NPT`/`EPT`)** |
| Host VMM process RSS / VM | — | ~3–5 MiB + 1+ `pthread`s/VM | **~40–80 KiB** (`0` idle OS threads; multiplexed on $P$ core-pinned workers) |
| Boot to `main` (cold) | 7.5 ms (cached) | ~25–120 ms | **< 0.5 ms** (direct 64-bit `KVM_SET_SREGS`), **50–150 µs** from Post-`$init` CoW snapshot |
| Host↔Guest request RTT | In-process | ~15–25 µs (`virtio-vsock`) | **~350–650 ns** (1 `OUT dx, eax` exit via `kvm_run.io`, same CPU thread, 0 copies in) |
| Unique dirty RAM / VM (Native TS) | ~24 MiB | ~40+ MiB | **≤ 512 KiB** |
| Unique dirty RAM / VM (ES2025+ HTTP) | ~25–30 MiB | ~45–60 MiB | **0.8–1.8 MiB** (post-`$init` pages shared CoW across clones) |
| Code & JS runtime `.cwasm` sharing | Page-cache via `~/.cache` | Duplicated unless DAX | **1 physical 2 MiB-hugepage copy across all $N$ VMs (`KVM_MEM_READONLY`)** |
| In-guest compiler / Spectre tax | `cmov` Spectre guards on | `cmov` Spectre guards on | **No compiler in guest; Cranelift Spectre `cmov`s disabled (+5–15% throughput)** |

---

## 2. System Architecture: Co-Designed Host VMM & Ring-0 Unikernel

```mermaid
flowchart LR
    subgraph Host["Offscript Host Worker Pool (P threads pinned 1:1 to CPU cores / L3 CCDs)"]
        Loop["io_uring + KVM_RUN Multiplexer (0 OS threads for idle VMs)"]
        Snap["Post-$init Zygote Snapshot Cache (vCPU regs + ~1 MiB CoW dirty pages)"]
    end

    subgraph Slots["Guest Physical Memory Slots (KVM_SET_USER_MEMORY_REGION)"]
        S0["Slot 0 (RO, 2 MiB Hugepages): unikernel .text/.rodata + shared runtime.cwasm"]
        S1["Slot 1 (RO): per-tenant unit.cwasm (Module::deserialize_raw in-place)"]
        S2["Slot 2 (Guest RO / Host RW): pvclock + 256-bit PRNG seed + fs_http_in ingress"]
        S3["Slot 3 (Guest RW, CoW): stack, Store/VMContext, fs_http_out, Wasm linear & GC heaps"]
    end

    subgraph Guest["Guest Ring-0 Unikernel (64-bit Long Mode from Instruction #1)"]
        WT["#![no_std] Wasmtime 50 (runtime + gc + gc-copying, enable_compiler=false)"]
        Gate["Hypercall Gate: OUT dx, eax -> kvm_run.io (0 extra ioctls)"]
        IDT["Ring-0 IDT (#PF, #DE, #UD) -> wasmtime_trap_handler_t (0 VMEXIT on Wasm traps)"]
    end

    Loop -->|"ioctl(KVM_RUN)"| Guest
    Gate -->|"~400 ns synchronous exit"| Loop
    Snap -.->|"MAP_PRIVATE CoW + RDRAND reseed"| S3
    Guest --> Slots
```

### 2.1 Zero-Legacy Direct 64-Bit Boot (`crates/unikernel-vmm`)

Instead of simulating 16-bit real mode or 32-bit PVH bootloaders:
1. The host builds initial guest page tables (`PML4` → `PDPT` → **2 MiB `PDE`s**)
    directly in Slot 3 before first run.
2. `KVM_SET_SREGS` + `KVM_SET_REGS` + `KVM_SET_XCFRS`/`XSAVE` initializes the
   vCPU directly in **64-bit Long Mode** (`CR0.PE | CR0.PG | CR0.MP`,
   `CR4.PAE | CR4.OSFXSR | CR4.OSXMMEXCPT | CR4.OSXSAVE | CR4.FSGSBASE`,
   `EFER.LME | EFER.LMA | EFER.NXE`, `XCR0 = SSE | AVX [| AVX-512]`,
   `IA32_GS_BASE = per_vcpu_tls`, `RIP = _unikernel_start64`, `RSP = stack_top`).
3. Instruction #1 inside the guest executes 64-bit `#![no_std]` Rust with full
   hardware SIMD enabled.

### 2.2 Synchronous `OUT dx, eax` Hypercall Gate (Zero VirtIO, Zero `ioctl` Reg Reads)

- **Why `OUT dx, eax` (`KVM_EXIT_IO`) instead of `VirtIO` or `VMCALL`/`VMMCALL`:**
  1. `VMCALL` (Intel) vs. `VMMCALL` (AMD) is vendor-specific and requires an
     extra `ioctl(KVM_GET_REGS)` syscall on the host to read arguments.
  2. `OUT dx, eax` works identically on **AMD SVM and Intel VMX**, and KVM writes
     `dx` (16-bit hypercall opcode) and `eax` (32-bit length or descriptor slot)
     **directly into the `mmap`'d `kvm_run.io` page** before `ioctl(KVM_RUN)`
     returns — **0 extra `ioctl`s, 0 `eventfd`s, 0 thread switches, ~350–650 ns
     round-trip**.
- **Core hypercall opcodes (`dx`):**
  - `HC_READY_FOR_REQUEST (0x100)`: Signals end of `$install_globals` + `$init`
    (the exact Zygote snapshot capture point) and blocks for the next request.
  - `HC_HTTP_RESPONSE (0x101)`: `eax = byte_len` in `fs_http_out`; host copies
    and validates packet headers once into host-private memory (preventing
    double-fetch TOCTOU) and streams response bytes out.
  - `HC_YIELD_ASYNC (0x102)`: Guest awaits outbound `fetch`, TCP I/O, or a timer
    deadline (`sleep_until_tsc` written to Slot 3 control struct); host worker
    parks this `vcpu_fd` in `io_uring` (`0` host threads blocked) and immediately
    runs another tenant's `vcpu_fd`.
  - `HC_CONSOLE_WRITE (0x103)`: Batched `(offset, len)` bulk console/log flush
    (1 exit per line/buffer, never 1 exit per byte).
  - `HC_PANIC / HC_TRAP_FATAL (0x1FF)`: Structured panic/trap report to host.

---

## 3. Solving the Six Hidden MicroVM Performance & Density Killers

### 3.1 Killing 2D Page-Walk Amplification & EPT/NPT Fault Storms (`2 MiB` Hugepages)
- **Problem:** 4-level guest PTEs × 4-level host NPT/EPT turns every TLB miss on
  pointer-heavy Wasm GC heaps into up to **24 memory reads** (10–25% CPU loss),
  and 4 KiB first-touches trigger hundreds of host `tdp_page_fault` `VMEXIT`s.
- **Design:**
  - Pack `offscript-unikernel` and shared `runtime.cwasm` (`--link runtime`,
    `src/units.rs`) into **2 MiB-aligned** sections in **Slot 0**, backed on the
    host by 2 MiB THP / `MAP_HUGETLB` `memfd` mappings and pre-populated with
    Linux 6.10+ `KVM_PRE_FAULT_MEMORY`.
  - Map Slots 0, 1, 2, and the active direct-map of Slot 3 with **2 MiB guest
    `PDE`s (`PS = 1`)**, splitting to 4 KiB PTEs *only* at fine-grained `W^X`
    boundaries in small `unit.cwasm` artifacts and guard pages.
  - Result: **0 NPT code faults**, 2 MiB STLB reach per entry, and 2D page walks
    cut roughly in half.

### 3.2 Eliminating Redundant Cranelift Spectre `cmov` Chains (+5–15% Raw Speed)
- **Problem:** Wasmtime defaults to `enable_heap_access_spectre_mitigation = true`
  and `enable_table_access_spectre_mitigation = true`, inserting `cmp` +
  serializing `cmov` dependency chains on every linear-memory load/store and
  `call_indirect` for single-process multi-tenancy.
- **Design:** Because each tenant runs inside its own hardware NPT/EPT address
  space with zero cross-tenant secrets mapped into GPA, `.cwasm` compilation for
  the unikernel target sets:
  - `cranelift_flag_set("enable_heap_access_spectre_mitigation", "false")`
  - `cranelift_flag_set("enable_table_access_spectre_mitigation", "false")`
  - `signals_based_traps(true)` with 4 GiB virtual guard arenas (guest `#PF`,
    `#DE`, and `#UD` stay cleared in KVM's exception intercept bitmap so **Wasm
    traps dispatch directly via the Ring-0 IDT with 0 `VMEXIT`s**).
  - Target ISA tuned to the host fleet (`x86-64-v3` or `native` with
    AVX2/BMI2/FMA/LZCNT; AVX-512 optional).

### 3.3 Post-`$init` Zygote CoW Snapshots (`50–150 µs` Instantiation)
- **Problem:** Deserializing `.cwasm` metadata, instantiating `Linker`/`Store`,
  running `$install_globals` (JS intrinsics/prototypes), and executing top-level
  module `$init` takes ~2–5 ms and dirties ~0.6–1.5 MiB of identical GC pages on
  every cold start.
- **Design:**
  1. On deploy (or first cold invocation), boot the tenant VM with
     `KVM_MEM_LOG_DIRTY_PAGES` enabled on Slot 3 until it hits
     `HC_READY_FOR_REQUEST (0x100)`.
  2. Capture vCPU state (`KVM_GET_REGS`, `SREGS`, `XSAVE`, `MSRS` — ~8 KiB) +
     compact dirty Slot 3 frames into an immutable template `memfd`/file.
  3. Every new instance or horizontal scale-out clone maps Slot 3 `MAP_PRIVATE`
     (Copy-on-Write) over that template, writes a fresh 256-bit OS-RNG (`getrandom`)
     seed + request payload into Slot 2, loads vCPU state, and enters `KVM_RUN`
     **directly inside `fetch(req)` in ~50–150 µs**.
  4. Stateless/ephemeral mode can reset a dirty VM back to its clean template by
     re-applying only the pages dirtied during that single request
     (`KVM_GET_DIRTY_LOG` delta reset in `< 20 µs`!).

### 3.4 $M$-to-$P$ Core-Pinned Worker Multiplexing (Zero Idle vCPU Threads, L3-Aware)
- **Problem:** Spawning 1 OS `pthread` per VM at 3,000+ VMs burns tens of MiB in
  kernel stacks, thrashes Linux CFS, crosses Zen 4 / Xeon L3 CCDs, and triggers
  `IBPB` branch-predictor flushes on cross-tenant thread switches.
- **Design:**
  - Spawn **$P$ pinned host worker threads** (1 per hardware CPU, partitioned by
    L3 cache / CCD topology via `sched_setaffinity`).
  - An idle VM consumes **0 OS threads** — it is an owned `VmInstance` struct
    holding `(vm_fd, vcpu_fd, slot_mappings)`.
  - Consistent-hash each tenant to a primary L3 CCD so warm instances keep hot
    L2/L3 cache lines and ASIDs, stealing across CCDs only under queue overflow.

### 3.5 Single-Pass Page Zeroing (High-Watermark Pre-Mapping, No Double Zeroing)
- **Problem:** Demand-faulting 4 KiB pages via guest `#PF` + `memset(0)` inside
  the guest immediately triggers a host NPT fault where Linux *also* zeroes the
  backing page (guest `#PF` + 2× zeroing + host `VMEXIT`).
- **Design:**
  - Track a monotonic physical high-watermark `hwm_gpa` in Slot 3. Fresh pages
    allocated above `hwm_gpa` come from a fresh anonymous `MAP_PRIVATE` host
    mapping and are **already guaranteed zeroed by Linux** — the guest maps PTEs
    eagerly on linear-memory / GC-heap growth without guest `#PF`s or a second
    `memset(0)`.
  - Pages recycled by the guest free-list below `hwm_gpa` already have warm host
    NPT entries and are zeroed once inside the guest with **0 `VMEXIT`s**.

### 3.6 Warm Working-Set Floor & Zero-Crossing In-Guest `now` / `random` / `Math`
- **Avoiding `MADV_DONTNEED` thrashing:** Never zap NPT mappings of the active
  GC nursery between back-to-back requests. Maintain a configurable warm floor
  (e.g., `512 KiB–1 MiB` in Slot 3) and call `madvise(MADV_DONTNEED)` on the
  host `Slot 3` slice only for **spike allocations above the floor** or when an
  instance goes **idle past cooldown** (mirroring `serve --gc-idle-ms`).
- **Eliminating Wasm→host crossings on hot JS primitives:**
  - **Clock (`Date.now()`, `performance.now()`):** Map Slot 2 Page 0 into a tiny
    read-only Wasm memory (or Cranelift intrinsic) reading `RDTSC` scaled by the
    host's `pvclock` multiplier/offset — **0 `VMEXIT`s and 0 Wasm→host calls**.
  - **PRNG (`Math.random()`):** Step an in-guest `xoshiro256**` seeded from the
    guest CSPRNG, itself reseeded from Slot 2's per-clone 256-bit seed on
    every snapshot resume ([unikernel-guest-csprng.md](unikernel-guest-csprng.md)) —
    **0 `VMEXIT`s and 0 Wasm→host calls**.
  - **Preemption / Timeouts:** A host timer writes an epoch bump (or sets
    `kvm_run.immediate_exit = 1` + signal kick as hard backstop) so runaway
    loops abort cleanly at Cranelift epoch safepoints or reset via CoW delta.

---

## 4. Memory Layout & Per-VM Footprint Budget

### Guest Physical Address (`GPA`) Map

| Slot | GPA Range | Host Mapping | Guest Permissions | Contents |
| :---: | :--- | :--- | :---: | :--- |
| **0** | `0x0000_0000 .. 0x1fff_ffff` | Shared 2 MiB THP `memfd` (`KVM_MEM_READONLY` + `KVM_PRE_FAULT_MEMORY`) | `RX` / `RO` (2 MiB PDEs) | Unikernel `.text`/`.rodata` + shared `runtime.cwasm` & lazy engine `.cwasm`s |
| **1** | `0x2000_0000 .. 0x2fff_ffff` | Per-tenant cached file (`KVM_MEM_READONLY`) | `RX` / `RO` (`W^X` PTEs) | Precompiled tenant `unit.cwasm` (`Module::deserialize_raw` in-place) |
| **2** | `0x3000_0000 .. 0x3fff_ffff` | Per-VM Host-RW / Guest-RO (`KVM_MEM_READONLY`) | `RO` | Page 0: `pvclock`, 256-bit RNG seed, req header; Pages 1+: `fs_http_in` zero-copy ingress |
| **3** | `0x4000_0000 .. 0x4000_0000 + cap` | Per-VM `MAP_PRIVATE` over Zygote snapshot (or fresh anon) | `RW` (no-exec `NX=1`) | GDT/IDT/PTEs, `GSBASE` TLS, stack, `Store`/`VMContext`, `fs_http_out`, linear + GC heaps |

### Steady-State Private Dirty Memory per Active MicroVM (Post-Snapshot Clone)

| Component in Slot 3 | Native TypeScript | ES2025+ HTTP Handler (Post-`$init` CoW Clone) |
| :--- | ---: | ---: |
| Page tables, GDT/IDT, TLS, active stack | 64 KiB | 96 KiB |
| Request-dirtied `Store` / `VMContext` / `fs_http_out` pages | 64 KiB | 128–256 KiB |
| Request-dirtied Wasm linear memory pages | 64 KiB | 64–128 KiB |
| Request-dirtied Wasm Generational GC nursery / heap pages | **0–64 KiB** | **256 KiB – 1.0 MiB** |
| Host VMM `VmInstance` + KVM kernel structs (`vm_fd` + `vcpu_fd`) | ~64 KiB | ~64 KiB |
| **Unique physical RAM per warm VM** | **~256–320 KiB** | **~0.6–1.6 MiB** |

At **~1.0–1.5 MiB** unique physical RAM per warm JS microVM (and **< 350 KiB**
for Native TypeScript), a single **64 GiB** host comfortably packs **30,000+
warm idle/bursting tenant VMs** or **4,000+ heavily-allocating VMs** within a
6 GiB slice.

---

## 5. Wasmtime `#![no_std]` Fork Audit (Local Path Override)

We clone `jeromegn/wasmtime` (`e9253ca`, cached locally in
`~/.cargo/git/db/wasmtime-8d90a74e15ae73e6`) to a sibling path and point
`[patch.crates-io]` at it. Building `wasmtime` for `x86_64-unknown-none` with:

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

requires guarding **only 6 `std::` sites** in our fork:
1. `crates/environ/src/lib.rs:135`: `offscript_small_integers()` → `true` when `not(feature = "std")`.
2. `crates/wasmtime/src/runtime/vm/gc/enabled/mark_compact.rs:116`: `survival_limit_override()` → `None` when `not(feature = "std")`.
3. `mark_compact.rs:224–262`: `SweepPolicy` env overrides → `SweepPolicy::default()` when `not(feature = "std")`.
4. `mark_compact.rs:847–860, 1027, 4097`: `OFFSCRIPT_GC_PAUSE` / `std::eprintln!` diagnostics → gate on `#[cfg(feature = "std")]`.
5. `mark_compact.rs:2608, 3992`: `std::is_x86_feature_detected!("popcnt")` → `cfg!(target_feature = "popcnt")` under `no_std`.
6. `mark_compact.rs:4427` (`OFFSCRIPT_GC_HUGEPAGES`) & `free_list.rs:787` (`std::cmp::min` → `core::cmp::min`).

---

## 6. Phased Execution Roadmap & Validation Gates

All host builds and checks run through `scripts/agent-cargo.sh` and
`scripts/agents.py check --path .` so shared host build limits, Test262, and
`scripts/perf-gate.py` stay 100% green.

### Phase 0 — Local Wasmtime `#![no_std]` Gate
- **Work:** Clone `jeromegn/wasmtime` locally, apply the `[patch.crates-io]`
  path override, and guard the 6 `std::` sites above.
- **Gate:** `cargo check --target x86_64-unknown-none --no-default-features --features runtime,gc,gc-copying,custom-virtual-memory,custom-native-signals`
  succeeds with zero errors.

### Phase 1 — Minimal `crates/unikernel-vmm` (`kvm-ioctls`) + `crates/unikernel` 64-Bit Boot & AoT Smoke
- **Work:**
  - Build `crates/unikernel-vmm` (`kvm-ioctls`, direct 64-bit `KVM_SET_SREGS`
    entry, 4-slot GPA setup, synchronous `OUT dx, eax` hypercall loop reading
    `kvm_run.io`).
  - Build `crates/unikernel` (`#![no_std]` `x86_64-unknown-none` ELF: `GSBASE`
    TLS, high-watermark physical allocator, `CustomCodeMemory`, batched
    `HC_CONSOLE_WRITE`).
  - Precompile a strict Native TypeScript module to `.cwasm` (Spectre `cmov`s
    disabled), map into Slot 1, execute via `Module::deserialize_raw`, and return
    result over `OUT dx, eax`.
- **Gate:** Cold VM creation + 64-bit boot + Native TS `.cwasm` execution +
  teardown completes in **< 1 ms**, with `< 512 KiB` dirty Slot 3 RAM.

### Phase 2 — Ring-0 2 MiB/4 KiB Page Tables, 4 GiB Virtual Guards & 0-`VMEXIT` IDT Traps
- **Work:**
  - Implement `wasmtime_mmap_*` / `wasmtime_mprotect` over the `0xffff_a000_...`
    virtual guard arena (2 MiB PDEs where possible, 4 KiB `W^X` & guard splits,
    single-zeroing high-watermark frame commit).
  - Wire Ring-0 IDT `#PF`, `#DE`, and `#UD` directly to `wasmtime_init_traps`
    (verifying KVM exception bitmap leaves them non-intercepted so traps take
    **0 `VMEXIT`s**).
- **Gate:** Out-of-bounds memory traps, divide-by-zero, `unreachable`, stack
  overflow recovery, and multi-cycle `Generational` + `MarkCompact` GC stress
  tests all pass inside KVM.

### Phase 3 — `#![no_std]` Offscript JS Runtime (`crates/unikernel-host`) & Zero-Crossing Primitives
- **Work:**
  - Extract `#![no_std]` `crates/unikernel-host` (`offscript:weak`, lazy `.cwasm`
    engine loader from Slot 0 for `RegExp`/`Temporal`/`Intl`, `libm`/`musl_math`).
  - Wire Slot 2 `pvclock` (`RDTSC` `Date.now()` / `performance.now()`) and
    per-clone 256-bit seeded `xoshiro256**` (`Math.random()`).
  - Support `--link runtime` split `.cwasm` loading (shared Slot 0
    `runtime.cwasm` + tenant Slot 1 `unit.cwasm` with 2 MiB hugepage backing +
    `KVM_PRE_FAULT_MEMORY`).
- **Gate:** ES2025+ scripts, `Promise` microtasks, `RegExp`, `WeakRef`, and JS
  Zoo benchmarks run inside the microVM **matching or beating Linux `offscript`
  throughput** (thanks to disabled Cranelift Spectre `cmov`s + 2 MiB PDEs).

### Phase 4 — Zero-Copy `fs_http_in` / `fs_http_out` Serving, Zygote CoW Snapshots & Worker Pool
- **Work:**
  - Connect Offscript's HTTP packet guest (`src/http/guest.rs` `fs_http_in` in
    read-only Slot 2, `fs_http_out` in Slot 3) to `HC_READY_FOR_REQUEST` /
    `HC_HTTP_RESPONSE` / `HC_YIELD_ASYNC`.
  - Implement Post-`$init` Zygote snapshot capture (`KVM_GET_DIRTY_LOG` + vCPU
    regs) and `MAP_PRIVATE` CoW clone instantiation (+ fast delta reset & warm
    nursery floor / idle `MADV_DONTNEED` reclaim).
  - Build the $P$-thread core-pinned / CCD-aware `io_uring` + `KVM_RUN` host
    multiplexer (`offscript serve-vm` / `http-vm-bench`).
- **Gate:** Measure **< 150 µs** CoW clone cold-start, **< 1 µs** host↔guest
  hypercall overhead, timeout preemption, and scale benchmark across **1,000–5,000
  concurrent tenant microVMs** on this 32-thread host (`PSS`/VM, p50/p99 latency,
  aggregate req/s).

---

## 7. 3-Layer Shippable CoW Snapshots (`L0 → L1 → L2`) & Measured Results

Implemented in `crates/unikernel-vmm/src/snapshot.rs`, `crates/unikernel`, and
`crates/unikernel-host`. Every snapshot layer is a self-contained, SHA-256
verified, zstd-compressible binary (`OFFSSNP1`) carrying lossless x86-64 KVM
vCPU state (`REGS`, `SREGS` incl. GDT/IDT/TSS, `XSAVE`, `XCRS`, `MSRS` incl.
`MSR_GS_BASE` & `MSR_IA32_TSC`, `MP_STATE`, `VCPU_EVENTS`) and sparse 4 KiB
Slot 3 pages:

```mermaid
flowchart LR
    L0["L0 Generic ES2025+ Base (508 KiB zstd)\nSlot 0 runtime.cwasm + fs_runtime_start\nNo Slot 1 tenant yet -> memfd MAP_PRIVATE CoW"]
    L1["L1 Custom-App Post-$init Delta (246 KiB zstd)\nSparse Slot 3 pages dirtied since L0\nKeyed by slot0_sha256 + slot1_sha256 + parent_sha256"]
    L2["L2 Cooperative / Preemptive Suspend Delta (120 KiB zstd)\nCaptured at HC_YIELD_ASYNC or mid-loop via\nkvm_run.immediate_exit=1 + SIGUSR1"]
    Fork["Forked Clones (Fresh VmFd/VcpuFd)\nBumped ControlPage.resume_generation +\nfresh rng_seed -> distinct Math.random()"]

    L0 -->|"Any new ES2025+ unit.cwasm\n(0 per-app snapshot build)"| L1
    L1 -->|"Mid-computation suspend"| L2
    L2 -->|"Deserialize & fork"| Fork
```

- **Idempotent `fs_runtime_start` (`src/units.rs`):** Guarded with
  `global.get $fs_intrinsic_registry_ready; if return end` so `--link runtime`
  tenant units waking from `L0` skip `$install_globals` and runtime prelude
  initialization in 1 instruction.
- **Zero-`VMEXIT` Fork Entropy (`ControlPage::resume_generation`):** On every
  snapshot restore or fork, the host writes fresh `rng_seed` + `wall_clock_ns`
  and bumps `resume_generation` in Slot 2; `UnikernelHostState::next_random_f64`
  and `now_ms`/`now_ns` lazily detect the generation change via 1 volatile read
  and reseed the guest CSPRNG (and `Math.random`'s `xoshiro256**` from it).
- **1-`VMEXIT` Multi-Turn Request Loop (`FLAG_REQUEST_LOOP`):** After `L1`
  checkpoint (`HC_READY_FOR_REQUEST`), each request reads zero-copy ingress
  bytes from `SLOT2_INGRESS_GPA`, invokes `offscript.http.dispatch` or
  `JsRequestBridge` (`__es.module_host`) inside a bounded `RootScope`, writes
  response bytes to `OutputPage`, and yields via `HC_HTTP_RESPONSE` (**1 exit
  per request**).

### Measured KVM Results (`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`, Linux `/dev/kvm`)

| Workload / Gate | Latency | Memory / Snapshot Footprint | Exits / Notes |
| :--- | ---: | ---: | :--- |
| Native Wasm GC 20-VM burst (shared 2 MiB Slot 0) | **261 µs** `KVM_RUN` p50 (1,014 µs total) | **160 KiB** dirty Slot 3 (40 pg) | 1 exit/VM |
| Ring-0 IDT hardware traps (`#PF` OOB, `#DE` div0/ovf, `#UD` unreachable/stack) | 1,920 µs | 5 HW traps caught & recovered | **1 exit total (0 trap `VMEXIT`s)** |
| Real Offscript Native TS (`examples/loop.ts` → `loop: 100`) | 1,160 µs (`call`: 345k cyc) | **588 KiB** dirty Slot 3 (147 pg) | 1 exit, 11 demand `#PF`s |
| Real Offscript ES2025+ JS whole-module (cold, no snapshot) | 4,100 µs | 2,088 KiB dirty Slot 3 (522 pg) | 1 exit, 219 demand `#PF`s |
| Split `--link runtime` cold (shared 14 MiB Slot 0 + 27 KiB unit) | 4,419–4,928 µs | 2,752–2,972 KiB dirty Slot 3 | 1 exit; lazy `RegExp` skips 61 pg when unused |
| **`L0` Generic ES2025+ Base Snapshot** (booting 2 distinct tenant apps) | **1,724–2,051 µs** `KVM_RUN` | `L0`: **508 KiB zstd** (674 pg); tenant dirty: **608–788 KiB** (**3.8–4.5× reduction**) | 1 exit, 0 per-app snapshot build |
| **`L1` Layered Custom-App Delta (`L0 + L1`, 500-entry `Map` `$init`)** | **46–52 µs** post-reset req p50; **11 µs** delta reset (36 pg) | `L1` delta: **246 KiB zstd** (370 pg); req2: **120 KiB** dirty | **1 exit/request** (`HC_HTTP_RESPONSE`) |
| **`L2` Preemptive Mid-Loop Suspend (`SIGUSR1` + `immediate_exit`) + Fork** | Exact checksum across 2 fresh-`VmFd` forks | `L2` delta: **120 KiB zstd** (210 pg) | Distinct `Math.random()` via `resume_generation` |
| **High-Density CoW Pool (300 live warm VMs on 4 pinned workers)** | **53 µs** p50 / 1,450 µs p99; **10,238 req/s** | **48.0 KiB PSS/VM** idle CoW; **222.0 KiB PSS/VM** post-4-req | **0 OS threads** for idle VMs |

---

## 8. `VmShellPool`, Sub-25 µs Tenant Hot-Swap & 5,000-Live-VM Density Results

Implemented in `crates/unikernel-vmm/src/pool.rs`, `crates/unikernel-vmm/src/snapshot.rs`, and `crates/unikernel-vmm/src/bin/density_bench.rs`.

### 8.1 Eliminating Per-VM Creation Overhead (`~6.1 ms/VM → 129.9 µs/VM`)

Profiling Phase 4's `6.1 ms/VM` spawn time exposed three avoidable per-VM costs:

1. **Per-VM Slot 0 SHA-256 (`~5.5 ms/VM`):** `WarmVm::restore_from_layers` previously re-hashed the entire 14 MiB Slot 0 image on every VM spawn. `UnikernelImage::slot0_sha256` is now computed once at ELF load time, immediately cutting single-threaded spawn time from `~6,100 µs/VM` to `388 µs/VM` (`15.7×` faster).
2. **Cached `KVM_GET_SUPPORTED_CPUID` (`SharedKvmContext`):** `kvm.get_supported_cpuid(KVM_MAX_CPUID_ENTRIES)` is queried once per host/worker context and passed into `VcpuSnapshot::restore_into_with_cpuid`.
3. **Shared `memfd` Slot 1 (`MaterializedSlot1`) & Single-`mmap` Slot 2:** Each `TenantApp` materializes its `unit.cwasm` once into a sparse 2 MiB `memfd` (`SLOT1_HOTSWAP_WINDOW`, zero per-VM copies/allocations), and `HostMapping::anonymous` skips over-allocate+`munmap` trimming when 2 MiB hugepage alignment is not requested.

Spawning 128 VMs across 8 pinned threads via `VmShellPool::spawn_parallel` takes **`16.63 ms` (`129.9 µs/VM` amortized)**.

### 8.2 Zero-`mmap` Cross-Tenant Hot-Swap (`285 µs → 20 µs`, `swap+req: 1,153 µs → 84 µs`)

Repurposing a live `WarmVm` shell from Tenant A's `L1` to Tenant B's `L1` (`0` `KVM_CREATE_VM`, `0` `KVM_CREATE_VCPU`) progressed through three measured designs:

| Hot-Swap Mechanism (`Tenant A → Tenant B`) | Swap p50 / p99 | `Swap + JS Req` p50 | Why |
| :--- | ---: | ---: | :--- |
| Slot 1 `KVM_SET_USER_MEMORY_REGION` delete+add + Slot 3 `MAP_FIXED` | 285 µs / 491 µs | 1,153 µs | 2× `synchronize_srcu_expedited` + `kvm_mmu_zap_all_fast` flushes all 14 MiB Slot 0 + Slot 3 NPT entries |
| Fixed 2 MiB Slot 1 `MAP_FIXED` + Slot 3 `MAP_FIXED` | 119 µs / 141 µs | 966 µs | Eliminates SRCU & Slot 0 flush, but `MAP_FIXED` takes `mm->mmap_lock` and zaps ~674 `L0` NPT entries |
| **Zero-`mmap` Delta Hot-Swap (`hot_swap_fixed` / `hot_swap_layered_on_l0`)** | **19–20 µs / 21–30 µs** | **84–90 µs** | Overwrites only Slot 1 `unit.cwasm` (~43 KiB; guest still `KVM_MEM_READONLY`) + Slot 3 union `(old L1 \| guest dirty \| new L1)` 4 KiB pages + `apply_to_existing`; zeros stale Slot 1 tail & Slot 2 ingress; keeps all Slot 0 + ~530 shared `L0` NPT entries 100% hot! |

Cross-tenant isolation is exact: every page ever diverged from `L0` by Tenant A is either overwritten by Tenant B's `L1` or restored to clean `L0`; stale Slot 1 tail bytes and Slot 2 ingress bytes are zeroed; all x86-64 GPRs, `sregs`, `XSAVE`, `MSRs`, and `VCPU_EVENTS` are overwritten; and `ControlPage.resume_generation` + fresh `rng_seed` ensure distinct `Math.random()` streams across swaps.

### 8.3 5,000-Simultaneously-Live-VM Benchmark & Linux `mmu_notifier` Scaling

Running `density_bench` with **5,000 simultaneously open, live ES2025+ JS KVM microVMs** (`+10,000` open KVM FDs, `0` idle OS threads/VM) across 4 distinct tenant `L1` apps sharing 1 `Slot 0` (`14 MiB` RO) and 1 `L0` (`508 KiB` zstd) exposed a classic Linux KVM kernel bottleneck when all 5,000 `VmFd`s share a single process `mm_struct`:

- Every `KVM_CREATE_VM` appends an `mmu_notifier` to `current->mm->mmu_notifier_subscriptions`. With 5,000 `VmFd`s in one `mm_struct`, every CoW fault (`do_wp_page`), `madvise`, and `munmap` walks all 5,000 notifiers (`O(N²)` teardown = `100.0 s`, Turn-1 CoW `p99 = 73.6 ms`, `516 req/s`).
- **Sharding across 20 per-core pinned OS worker processes (`~250` VMs/process)** forked after single-threaded `Slot 0` + `L0`/`L1` `memfd` setup preserves **100% physical CoW page sharing** across all 5,000 VMs (via inherited `memfd`s and CoW-shared `Slot 0`) while eliminating `mm->mmap_lock` and `mmu_notifier` contention completely:

| Metric (5,000 Simultaneously Live ES2025+ KVM MicroVMs, 4 Tenant Apps, 20,000 Live JS Requests) | Single Process (1 `mm`, 12 threads) | Sharded Multi-Process (20 pinned procs × 250 VMs/proc) | Improvement |
| :--- | ---: | ---: | ---: |
| **Parallel 5,000-VM Spawn + `L0 + L1` Restore** | 13,659.44 ms (2,731.9 µs/VM) | **1,014.18 ms (202.8 µs/VM amortized)** | **13.5× faster** |
| **Open KVM FDs / Idle Threads per VM** | +10,000 FDs / **0 threads** | +10,000 FDs / **0 threads** | 0 idle threads |
| **Idle 5,000-VM Userspace `smaps_rollup` Delta** | 26.4 MiB PSS (`5.4 KiB/VM`) | **30.5 MiB PSS (`6.2 KiB/VM`, `PrivDirty = 6.4 KiB/VM`)** | 5,000 VMs in ~30 MiB userspace PSS\* |
| **All-Turns Throughput (20,000 reqs incl. Turn-1 CoW)** | 516 req/s (`p99 = 73,621 µs`) | **43,038 req/s** (`p50 = 76 µs`, `p99 = 1,640 µs`, `p99.9 = 1,851 µs`) | **83.4× req/s**, **44.9× lower p99** |
| **Warm Steady-State Throughput (15,000 reqs, Turns 2–4)** | — | **225,744 req/s** (`p50 = 73 µs`, `p95 = 84 µs`, `p99 = 89 µs`, **`p99.9 = 98 µs`**, `max = 144 µs`) | **>225k req/s, sub-100 µs p99.9** |
| **Post-20,000-Req Userspace `smaps_rollup` Delta** | 881.9 MiB PSS (`180.6 KiB/VM`) | **887.6 MiB PSS (`181.8 KiB/VM`)** vs 7,356.4 MiB RSS | **8.3× physical CoW dedup** |
| **Idle CoW Reclaim (`reset_and_reclaim_idle` × 5,000)** | 2,053.68 ms (410.7 µs/VM) | **87.00 ms (17.4 µs/VM amortized)** | **23.6× faster** |
| **Post-Reclaim Userspace `smaps_rollup` Delta** | 65.8 MiB PSS (`13.5 KiB/VM`) | **70.5 MiB PSS (`14.4 KiB/VM`, `PrivDirty = 6.4 KiB/VM`)** | **92.1% PSS reclaimed** (`PrivDirty` → idle) |
| **Cross-Tenant Hot-Swap (200 swaps on live shell)** | `p50 = 21 µs`, `p99 = 26 µs` | **`p50 = 20 µs`, `p99 = 30 µs`** (`swap+req p50 = 84 µs`, `p99 = 113 µs`) | **Sub-25 µs swap** |
| **Layered Hot-Swap (1 shared `L0` `memfd` + 146-pg `L1`)** | `p50 = 22 µs`, `p99 = 31 µs` | **`p50 = 19 µs`, `p99 = 27 µs`** (`swap+req p50 = 84 µs`, `p99 = 91 µs`) | **Sub-20 µs layered swap** |
| **Clean Parallel Teardown (5,000 live VMs)** | 100,001.13 ms | **12,296.50 ms** | **8.1× faster** |

\*Note on full-host memory accounting (`AGENTS.md`): `/proc/<pid>/smaps_rollup` measures userspace mappings (`~6.2 KiB/VM` idle = 4 KiB Slot 2 `ControlPage` + host `WarmVm` allocations + shared `memfd` proportional share). Linux kernel KVM slab/page-table metadata (`kvm`, `kvm_vcpu`, `kvm_run` mmap, and NPT root tables) adds roughly `~40–60 KiB/VM` in kernel slab (`SUnreclaim`), for a total host footprint of **`~50–65 KiB/VM` idle (~250–325 MiB total including kernel slab for 5,000 live hardware-isolated microVMs)**.

Reproduce with:
```bash
OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 OFFSCRIPT_AGENT_BUILD_MEMORY_MAX=8G \
  OFFSCRIPT_AGENT_TEST_MEMORY_MAX=16G \
  ./scripts/agent-cargo.sh run --manifest-path crates/unikernel-vmm/Cargo.toml \
  --bin density_bench -- 5000 20 4
```

---

## 9. Full Ring-0 Host Capabilities & Scale-to-Zero `L2` Async `fetch()` Hibernation

Implemented in `crates/unikernel-abi`, `crates/unikernel-host/{math,math_tables,tz,intl,crypto_compression,fetch}.rs`, `crates/unikernel/src/main.rs`, and `crates/unikernel-vmm/src/host_capabilities.rs`.

### 9.1 1-Hugepage Guest ELF Invariant Preserved (`1.61 MiB < 2.0 MiB`)
- **Ring-0 `offscript-unikernel` ELF (`readelf -lW`):** RX `PT_LOAD` = **`1,690,868 B` (`1.61 MiB`, 396 KiB headroom below 2.0 MiB hugepage)**, `ET_EXEC` with **0 relocations**; RW `PT_LOAD` = `136 KiB` (`.data` `110 KiB`).
- **Shared Read-Only Slot 0 (`24 MiB` total, `0` per-VM dirty bytes):** Packs `offscript-unikernel` (`1.61 MiB`), `runtime.cwasm` (`11,364 KiB`), all 4 lazy engine `.cwasm`s (`regex` `602 KiB`, `normalizer` `171 KiB`, `temporal` `811 KiB`, `intl` `1,680 KiB`), `FSI1` ICU4X `intl-data.bin` (`6,198 KiB` zero-copy `&'static` slice from `offscript-intl-host`), and `FSTZ1` indexed IANA `TZif` pack (~65 curated zones, `90 KiB`).

### 9.2 Zero-`VMEXIT` Guest Capabilities vs Bounded Stateless `HC_HOST_CALL` (`0x0106`)
- **Bit-exact `musl_math` (`0 VMEXIT`s):** Full `#![no_std]` port of `src/musl_math.rs` (`exp`, `log`, `log2`, `cbrt`, `sinh`, `cosh`, `asinh`, `acosh`, `hypot`, ECMAScript `atan2`/`pow`) matching host `offscript` bit-for-bit.
- **Zero-copy Slot 0 `Intl` (`FSI1`) & IANA `TZif` (`FSTZ1`):** Exact `(marker, id)` ICU4X payload reads copy directly from Slot 0 into `intl.cwasm` linear memory with zero guest heap allocation; RFC 8536 TZif v2/v3 + POSIX TZ rules evaluate bundled zones (`Temporal` + `Date` local-time queries) at **0 `VMEXIT`s**, falling back seamlessly via `HC_HOST_CALL` to host `offscript_intl_host` (locale canonicalization / fallback chains) and `jiff` (unbundled rare IANA zones).
- **Web Crypto & Web Compression (0 B guest crypto/compression bloat, `L2`-safe):** Implements `crypto.getRandomValues`, `crypto.randomUUID`, `crypto.subtle` (`SHA-1/256/384/512`, HMAC, AES-GCM/CBC/CTR/KW, HKDF, PBKDF2) and `CompressionStream` / `DecompressionStream` (`gzip`, `deflate`, `deflate-raw`, `brotli`, bounded to `MAX_COMPRESS_CONTEXTS = 256`/VM). Symmetric `CryptoKey` material lives inside guest Slot 3 `ExternRef`s with stateless host RPCs (transient host copies zeroized on drop; `SLOT2_HOST_RESP_GPA` + compression state scrubbed on `reset_to_template` and cross-tenant hot-swaps), so keys survive `L2` hibernation across VM destruction and restoration.
- **Async Outbound `fetch()` & Scale-to-Zero `L2` Hibernation (`HC_YIELD_ASYNC`):** `pump_pending_fetches` serializes outbound `fetch()` descriptors to Slot 3 and yields via `HC_YIELD_ASYNC`. The host VMM can extract the `OutboundFetchRequest` directly from the `L2` snapshot (`272 KiB` zstd), **destroy the `WarmVm` completely (`0` RAM while awaiting upstream HTTP I/O)**, restore a fresh `VmFd`/`VcpuFd` from `[L0, L2]` when the upstream response arrives, stage `AsyncFetchRespHeader` + body into `SLOT2_HOST_RESP_GPA`, and resume (`offscript.fetch.deliver` + microtask drain).

| Capability Gate (`crates/unikernel-vmm/tests/host_capabilities.rs`) | Measured Latency | Dirty Slot 3 / Snapshot | Exits / Host Calls |
| :--- | ---: | ---: | ---: |
| `kvm_musl_math_bit_exact_parity` | 2,006 µs | 616 KiB | `exits=1`, `host_calls=0` |
| `kvm_slot0_intl_and_iana_tzif_temporal_and_date` (bundled TZif + `Temporal` + `Date` + `Normalizer`) | 2,750 µs | 836 KiB | **`exits=1`, `host_calls=0`** |
| `kvm_slot0_intl_and_iana_tzif_temporal_and_date` (full `Intl.*` + rare zone `Pacific/Kiritimati`) | 7,132 µs | 1,892 KiB | `37` `HC_HOST_CALL`s (locale canonicalize/fallback + `jiff`) |
| `kvm_web_crypto_and_web_compression_full_roundtrip` (`SHA-256/512`, HMAC, AES-GCM, `gzip`/`deflate`/`brotli`) | 5,366 µs | 1,964 KiB | `39` `HC_HOST_CALL`s |
| `kvm_scale_to_zero_durable_fetch_l2_hibernation_and_resume` (2-hop `await fetch()` with full VM destroy/restore + `Intl` + `Temporal` + pre-hibernation `CryptoKey` + `gzip`) | Hop 1: 4,223 µs; fresh-`VmFd` `[L0, L2]` restore: **1,192 µs**; final resume: **408 µs** | Hop 1 `L2`: **272 KiB zstd** (406 pg); Hop 2 `L2`: 319 pg | **0 B RAM held while awaiting network I/O** |

---

## 10. Top-Level `offscript vm` CLI & Live HTTP/1.1 MicroVM Daemon

Implemented in `src/unikernel_vm.rs` and `src/cli/mod.rs` behind the opt-in Linux `x86_64` Cargo feature `unikernel-vm` (**0.0%** compile-time or binary-size impact on default `offscript` builds).

```bash
# Build opt-in KVM microVM CLI + HTTP daemon
./scripts/agent-cargo.sh build --features unikernel-vm,http --bin offscript

# 1. Prewarm Slot 0 (runtime + regex/normalizer/temporal/intl + FSI1/FSTZ1) & L0 snapshot
offscript vm prewarm

# 2. Run Native TypeScript, ES2025+ JS/TS on cached L0 CoW, or a prebuilt .uksnap
offscript vm run examples/loop.ts --native --vm-stats
offscript vm run app.js --vm-stats

# 3. Build a shippable SHA-256-verified .uksnap (unit.cwasm + zstd L1 post-$init delta)
offscript vm snapshot server.js -o server.uksnap

# 4. Serve live HTTP/1.1 keep-alive traffic on core-pinned KVM microVM workers (1 VMEXIT/req)
offscript vm serve server.uksnap --listen 127.0.0.1:8080 --workers 4 --stateless-reset
```

- **Supported HTTP entrypoints:** Standard `serve(req => new Response(...))`, WinterCG / Workers `export default { fetch(req) }` (including `.ts --mode js`), and ultra-low-latency raw `__es.module_host` handlers.

---

## 11. Dynamic `eval`/Tier-Up JIT, Full WASI/`--node-compat` & First-Principles Optimizations

Unified on `unikernel/wasmtime-aot` with Ring-0 `offscript-unikernel` RX `PT_LOAD` at **`1.88 MiB` (`1,973,495 B < 2.00 MiB`, 0 relocations)**:

1. **Dynamic Code Compilation & Tier-0 → Native Cranelift JIT (`crates/unikernel-host/src/dynamic.rs`, `src/unikernel_dynamic.rs`):**
   - `new Function` (sync/async/generator), indirect + lexical-closure direct `eval()`, multi-file `.mjs` + `await import()` + JSON import attributes, `--lazy`, and `--tiered` (`tier_threshold = 2` hot loop promotes Tier-0 bytecode to `W^X` `RX` Cranelift `.cwasm` in `PML4[1..256]` mid-execution in **`3 VMEXIT`s total** across 10,000 calls).
2. **Full WASI Preview 1/0.2, Sandboxed VFS, `--node-compat` & Direct `.wasm` (`crates/unikernel-host/src/{wasi,offscript_shims}.rs`, `crates/unikernel-vmm/src/wasi_host.rs`):**
   - Zero-`VMEXIT` `clock_time_get`/`random_get`/`/tmp` tmpfs + clean `proc_exit(code)`, confined `--dir` host preopens (`O_NOFOLLOW` + `ENOTCAPABLE` escape rejection), `offscript:node` (`Buffer`, `process`, 0-`VMEXIT` `hrtime`, `node:fs`, `node:crypto`, `node:zlib`), single-vCPU `SharedArrayBuffer` + `Atomics` (`0 VMEXIT`s), and direct `offscript vm run <app.wasm|app.cwasm>`.
3. **Opt #1 — Lazy Zero-Copy HTTP Bridge + Adaptive `0-VMEXIT` Shared-Memory SPSC Ring (`docs/unikernel-http-bridge.md`):**
   - Cuts in-VM `serve(req => Response.json(...))` latency **`81 µs → 8 µs`** (`--stateless-reset`: **`695 µs → 92 µs`**) and raw handler **`37 µs → 2 µs`**; achieves **`115,898–133,180 req/s` (`Response.json`)** and **`93,106–155,489 req/s` (raw)** over real loopback HTTP/1.1 (`hyper`, 2 workers) at **`0.0000 VMEXIT`s/request during bursts**.
4. **Opt #2 — Ring-0 Silicon Crypto (`AES-NI`/`PCLMULQDQ`/`SHA-NI`/`RDRAND`), Ring-0 Deflate/Gzip & `0-VMEXIT` Slot 0 `Intl` (`crates/unikernel-crypto`, `docs/unikernel-ring0-crypto-intl.md`):**
   - Eliminates `15,830 → 0` `host_calls` on Web Crypto + Gzip (`randomUUID` `5.35 µs → 0.50 µs`, `64 KiB` CSPRNG `4.2 GiB/s`, `SHA-256` 64 B `7.8 µs → 1.5 µs`, `AES-GCM` 1 KiB `13.0 µs → 3.4 µs`) and drops `Intl` multi-formatter `host_calls` from `37 → 0` (excluding rare unbundled time zones).
5. **Opt #5 — Host 2 MiB Hugepages (`Slot 0` THP × Stage-2 NPT) & 4-Way TLB Ablation (`crates/unikernel-vmm/src/hugepages.rs`, `docs/unikernel-hugepages.md`):**
   - Backs `100%` (`24,576 / 24,576 KiB`) of shared `Slot 0` with 2 MiB `AnonHugePages` (`1.09×–1.23×` `KVM_RUN` speedup at `0 B` per-VM cost, preserving 4 KiB CoW granularity on multi-tenant pools), and up to **`1.63×–1.74×` faster `KVM_RUN`** in `FullCompute2M` mode.
