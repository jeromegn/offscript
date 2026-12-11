# Unikernel bare-metal boot: PVH / Multiboot2 ELF, UEFI `BOOTX64.EFI`, 16550 console

`offscript-unikernel` (`crates/unikernel`) normally runs under `unikernel-vmm`.
The VMM maps four KVM memory slots, fills the `ControlPage`, builds the page
tables and enters `_unikernel_start64` in 64-bit mode. Each `out` hypercall then
exits to the VMM, which prints the console, records the result and reaps the
VM.

Track BM-1 boots the same ELF, compiled with the same `offscript` AOT, with no
VMM process at all:

- **Xen PVH entry:** `XEN_ELFNOTE_PHYS32_ENTRY` → `_pvh_start32`, as used by
  `qemu-system-x86_64 -kernel`, Firecracker, Cloud Hypervisor and Xen PVH.
- **Multiboot2 header:** entry `_mb2_start32`, for GRUB `multiboot2`.
- **UEFI application:** `\EFI\BOOT\BOOTX64.EFI` on a FAT32 ESP. OVMF, or a USB
  stick or NVMe drive on real UEFI hardware, loads it. The kernel and its
  payload are embedded in the one PE file.

The payload is an **`OFFSBM01` pack**: the Slot 1 `unit.cwasm`, optional Slot 0
blobs (`runtime.cwasm` for `--link runtime` splits, regex / normalizer /
temporal engines, Intl, TZ, compiler) and a `ControlPage` template. Under PVH
and Multiboot2 it is the initrd/module. Under UEFI it is embedded in the PE.

`FLAG_BARE_METAL` (`ControlPage::flags` bit 9) switches the guest to Ring-0
replacements for everything the VMM provided:

- console and panic text go to a 16550 UART on COM1;
- the guest calibrates the TSC, reads the CMOS RTC and seeds the RNG from
  RDSEED/RDRAND;
- exit goes through `isa-debug-exit` or ACPI poweroff.

## KVM path: unchanged

The VMM never sets `FLAG_BARE_METAL`, and it still enters the ELF at
`e_entry == _unikernel_start64` (`ET_EXEC`, no relocations). The only additions
on that path are:

- one load and test of `ControlPage::flags` per hypercall, console write and
  fresh-page allocation;
- one load and test at boot (`bare_metal::active()`).

Slot 2 is read-only and never dirty-logged, so these reads add no dirty pages.

Two link-layout rules keep the Slot 3 dirty-page count unchanged. Read faults
count as dirty pages under KVM dirty logging, so a hot object that straddles a
page boundary costs a whole extra page.

- **`.bss`:** the 44 KiB of boot-only buffers (boot page tables, 16 KiB boot
  stack, `BootState` memory map) live in `.bss.bm_boot`. `linker.ld` places it
  first in `.bss` and pads it to a page boundary, so every KVM-hot `.bss`
  object keeps its page offset.
  - Cost: the KVM heap starts 44 KiB later (`__unikernel_bss_end` moves from
    `0x4022_3000` to `0x4022_e000`), so Slot 3 heap capacity is 44 KiB
    smaller. The extra pages are never touched under KVM.
  - The buffers stay in `.bss` rather than in the dead Slot 3 stack region.
    Every loader (QEMU PVH, GRUB, the UEFI stub) keeps modules away from a
    kernel `PT_LOAD`, but not from the stack region.
- **`.data`:** library CGUs are linked first (thin-LTO inputs named
  `*.rcgu.o.*.rcgu.o`), then the kernel crate.
  - Before this rule, the 1.7 KiB of `bare_metal` PIC constants in
    `.data.rel.ro` (panic `Location`s, `fmt` pieces) shifted all wasmtime,
    alloc and core `.data` by 0x6a8 bytes. That moved hot objects across page
    boundaries: `examples/loop.ts` touched 18 instead of 17 of the 29 `.data`
    pages (150 dirty pages instead of 149).
  - With the reorder, the base kernel (without bare-metal code) still measures
    596 KiB, so the rule is neutral for it. Kernel-crate changes from any
    track no longer move library data.
  - Without thin LTO the pattern matches nothing and the link order is
    unchanged.

Measured with `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1 scripts/agent-cargo.sh test
--manifest-path crates/unikernel-vmm/Cargo.toml --lib`:

| `loop.ts` dirty Slot 3 | Result |
| --- | --- |
| Base kernel (`9ac2d57b6`) | 596 KiB (149 pages) |
| BM-1, first cut (bare-metal statics in `.bss`, original `.data` order) | 600 KiB: **fails** `< 600 KiB` |
| BM-1, final | **596 KiB** (149 pages) |
| Base kernel + final `linker.ld` | 596 KiB |

The 20-VM burst still dirties 172 KiB of Slot 3. 15 of the 16 `--lib` tests
pass. `kvm_stage2_hugepages_slot0_and_cow_pss_invariant` fails identically with
the base ELF on this host: Slot 0 gets no THP backing while host
`AnonHugePages` is starved. It is environmental.

The kernel ELF (test262 profile):

| | Value |
| --- | --- |
| `e_entry` | `0x200030` (`_unikernel_start64`) |
| PVH entry | `0x2002e8` (`.note.Xen`, type 18) |
| Multiboot2 header | file offset `0x1000` (first 8 bytes of `.text`) |
| EFI entry | `0x200040` (`_bm_efi_main`) |
| RX `PT_LOAD` | 1941 KiB, still within the 2 MiB Slot 0 hugepage budget |
| RW `PT_LOAD` | `.data` 115 KiB (`0x1cc00`, base `0x1c558`) + `.bss` |

The kernel has no relocations. `readelf -n` shows the Xen note, and
`inspect_kernel` verifies all of the above.

## Building and running

```rust
use offscript_unikernel_vmm::bare_image::*;

let unit = precompile_for_unikernel(&app_wasm, 2 << 20)?;      // as for KVM
let pack = BareMetalPack::new(unit.as_slice())
    .with_runtime_cwasm(runtime_cwasm.as_slice())               // `--link runtime`
    .with_engine_cwasm(0, regex_cwasm.as_slice())?              // lazy RegExp
    .to_bytes()?;                                               // OFFSBM01
let disk = build_uefi_esp_image(&kernel_elf, &pack)?;           // GPT + FAT32 ESP
```

```sh
# PVH (ELF -kernel); exit status = (code << 1) | 1
qemu-system-x86_64 -machine q35 -m 1536M -accel kvm -cpu host -nodefaults \
  -display none -serial stdio -device isa-debug-exit,iobase=0xf4,iosize=4 \
  -kernel target/x86_64-unknown-none/test262/offscript-unikernel -initrd app.bm
# UEFI
qemu-system-x86_64 ... -drive if=pflash,format=raw,readonly=on,file=edk2-x86_64-code.fd \
  -drive format=raw,file=esp.img            # or -device nvme,drive=...
# GRUB: multiboot2 /offscript-unikernel ; module2 /app.bm
```

The default `ControlPage` template matches `RunRequest::default()`:

- `CALL_OFFSCRIPT_RUN` of `wasi:cli/run@0.2.1#run`;
- a 2 MiB GC heap;
- one call;
- host capabilities `HOST_CAP_CRYPTO | HOST_CAP_COMPRESSION`, which run in
  Ring 0.

`with_call`, `with_args_f64`, `with_flags`, `with_host_cap_flags` and
`control_mut` override it. `with_intl_data` derives the Slot 0 locale index
exactly as the VMM does.

`OFFSCRIPT_BM_KEEP_DIR=dir` makes `tests/bare_metal_boot.rs` save
`offscript-unikernel`, `native.bm`, `split.bm` and `esp.img` for manual runs.

## Guest-physical memory map

Bare-metal boot reproduces the VMM's layout in RAM, so `_unikernel_start64` and
everything after it run unchanged:

| GPA | Contents | Written by |
| --- | --- | --- |
| `0x0020_0000` | Slot 0: kernel RX `PT_LOAD` (2 MiB budget) | loader (PVH/MB2) or `_bm_efi_handoff` |
| `0x0040_0000`.. | Slot 0 blobs, 2 MiB-aligned area, 4 KiB-aligned, in `PackBlob` order | `stage64` |
| `0x2000_0000` | Slot 1: `unit.cwasm` | `stage64` |
| `0x3000_0000` | Slot 2: `ControlPage` (RW + NX here: the guest writes calibrated clocks) | `stage64` |
| `0x4000_0000` | Slot 3: output page, PML4/PDPT/PDs, GDT/TSS, TLS, Slot 1 PT pool | `stage64` (zeroed) |
| `0x4001_0000` | stack guard (unmapped), stack `0x4001_1000..0x4020_0000` | — |
| `0x4020_0000` | `.data` (`0x1cc00`), then `.bss` (`.bss.bm_boot` first) | loader / `_bm_efi_handoff`; `.bss` zeroed by `_bm_common32` |
| `__unikernel_bss_end`.. | heap, up to `slot3_len` | heap allocator |

`slot3_len` is the contiguous usable RAM from `0x4000_0000`, capped at 1 GiB and
rounded down to 2 MiB. It must cover `.bss` plus 32 MiB. On a 1536 MiB QEMU
guest it is 512 MiB, because the initrd sits at the top of RAM below 4 GiB.

The ranges come from:

- the PVH `hvm_start_info` memmap;
- Multiboot2 tag 6;
- the UEFI memory map (types 1, 2, 3, 4, 7 → usable; 9, 10 → firmware);
- otherwise, CMOS `0x30/0x34` sizes.

Every destination must be RAM. If the pack overlaps a destination it is first
moved to the top of Slot 3. A pack that a loader placed over the kernel's own
`.data`/`.bss` is reported instead of being misparsed as a bad pack.

### Fresh-memory scrubbing

Under KVM, unused Slot 3 pages are known to be zero. On bare metal they hold
firmware leftovers. Each place that hands out fresh memory calls
`bare_metal::scrub_fresh`:

- `alloc_pages_zeroed`, on both its gap and bump paths;
- `alloc_huge_frame_zeroed`.

`scrub_fresh` zeroes the range only when `FLAG_BARE_METAL` is set (a cold
call). `stage64` zeroes the fixed Slot 3 window below the stack guard. Pages
are therefore zeroed when they are allocated, not all of Slot 3 at boot.

## Boot flows

```
PVH  (_pvh_start32, ebx=hvm_start_info) ─┐
MB2  (_mb2_start32, eax=0x36d76289, ebx=MBI) ─┤  32-bit, paging off
UEFI (_bm_efi_main → ExitBootServices → _bm_efi_handoff) ─┘
        │  esi = boot info, ebp = protocol
        ▼
_bm_common32: lgdt bm_gdt, zero .bss, 0..4 GiB identity map (2 MiB pages,
              .bss.bm_boot), CR4.PAE, EFER.LME|NXE|SCE, CR0.PG → long mode
        ▼
stage64 (boot stack in .bss.bm_boot): COM1 init, parse boot info + memory map,
        ControlPage = FLAG_BARE_METAL (so failures reach COM1 + debug-exit),
        validate OFFSBM01, move pack if needed, copy Slot 0/1 blobs and the
        ControlPage template, build the VMM's page tables (Slot 2 RW+NX), CPU
        features (PGE/FSGSBASE/OSXSAVE, XCR0, MXCSR)
        ▼  CR3 = 0x4000_1000, GDT 0x4000_6000, GS_BASE = TLS, RSP = 0x4020_0000
_unikernel_start64 → unikernel_entry → init_platform (UART, tsc_khz,
        wall clock, rng seed) → the same Wasmtime/Offscript run as under KVM
```

- **PVH:** QEMU's `pvh.bin` option ROM calls the 32-bit entry with
  `hvm_start_info`. The structure has magic `0x336ec578`, its module list at
  +16 and memmap at +40/+48 (version ≥ 1). The first module is the pack.
  `rdmsr`/`wrmsr` clobber `edx`, so the info pointer travels in `esi`.
- **Multiboot2:** a 48-byte header in `.text.mb2_header`, the first thing in the
  RX segment. It has architecture 0 (i386), an entry-address tag (type 3) and
  a module-alignment tag, and `inspect_kernel` verifies its checksum. The
  ELF entry stays the KVM one, so the type 3 tag is mandatory. The first
  module (MBI tag 3) is the pack, and tag 6 is the memory map.
  - The MB2 header and checksum are verified in tests, but no test boots via
    GRUB, which is not installed on the CI host. QEMU's `-kernel` implements
    only Multiboot1, which cannot load ELF64.
- **UEFI:** `build_uefi_application` emits a PE32+ EFI application
  (subsystem 10, `DllCharacteristics` `NX_COMPAT | DYNAMIC_BASE`, ImageBase 0)
  with three sections:

  | Section | RVA | Contents |
  | --- | --- | --- |
  | `.text` | `0x1000` | the kernel's RX `PT_LOAD`, byte for byte |
  | `.data` | after `.text` | boot block (`OFFSBMEF`, located by a marker in the DOS stub at `0x40`), the kernel `.data` image, the pack, then 72 KiB of zero-fill scratch |
  | `.reloc` | after `.data` | one empty block (the stub is position-independent) |

  The stub runs these steps:

  1. `_bm_efi_main` (`extern "efiapi"`) runs from wherever the firmware loaded
     the image. It finds its base through `lea __unikernel_ro_start`.
  2. If the image overlaps `[1 MiB, align_2M(.bss end))` or lies above 4 GiB,
     the stub `AllocatePages(MaxAddress < 4 GiB)`, copies itself and continues
     there.
  3. It prints a ConOut banner.
  4. It runs `GetMemoryMap` + `ExitBootServices`, retrying up to 8 times on
     a stale map key, converts the map and jumps to `_bm_efi_handoff`.
  5. The handoff loads the transition GDT and `lretq`s to a 32-bit code
     segment. It clears `CR4.PCIDE`, `CR0.PG` and `EFER.LME`, and resets CR4
     (which drops LA57, SMEP, SMAP and CET).
  6. It copies the RX and RW images to `0x20_0000` / `0x4020_0000` with
     `rep movsb` and joins `_bm_common32`.

  The kernel is linked at fixed addresses with linker relaxation off. A call
  to another function from the stub would read a GOT slot in the image's
  `.data` copy, which is unrelocated after the move. The stub therefore uses
  only inline-asm `jmp` and `rep movsb`, and offsets computed from its own
  base.

  `build_fat32_volume` writes a reproducible FAT32 volume:

  - 512 B sectors, 2 FATs, FSInfo and a backup boot sector;
  - at least 65 525 clusters;
  - fixed timestamps.

  `build_gpt_disk` wraps it in a GPT disk:

  - a protective MBR;
  - the ESP at LBA 2048;
  - CRC32 headers;
  - a backup GPT.

  The ESP image passes `fsck.fat -n`, and `mcopy` reads back an identical
  `BOOTX64.EFI`.

### `OFFSBM01` pack

The header is 64 bytes, little-endian:

```
magic "OFFSBM01" | version u32 = 1 | header_len u32 = 64 | entry_count u32 | entry_size u32 = 32
total_len u64 | control_offset u64 = 4096 | flags u64 | reserved[16]
entries[entry_count] (32 B): kind u32 | flags u32 | offset u64 | len u64 | reserved u64
```

- **Entry kinds:** 1 `unit.cwasm` (required), 2 runtime, 3 regex, 4
  normalizer, 5 temporal, 6 intl.cwasm, 7 intl data, 8 TZ data, 9 intl
  canonical, 10 compiler.
- **Blob placement:** blobs are 4 KiB-aligned, as `Module::deserialize_raw`
  requires, and must not overlap.
- **Control template:** the page at `control_offset` is a `ControlPage`
  template. `magic`, the clocks, the seed and every address are zeroed by the
  builder and filled in by the guest.
- **Validation:** `bare_image::parse_pack` and the guest's `parse_pack` apply
  the same rules: kinds, bounds, alignment, overlaps and a required unit.

## Platform services under `FLAG_BARE_METAL`

| VMM service | Bare-metal replacement |
| --- | --- |
| `HC_CONSOLE_FLUSH`, console | `ConsoleWriter` still appends to `OutputPage::console`. It also writes each chunk to COM1: 16550 at `0x3f8`, 115200 8N1, FIFO on, `\n` → `\r\n`, THRE polled once per 16-byte FIFO burst, bounded spin. The flush hypercall becomes a no-op. |
| `HC_DONE` | Wait for UART TEMT, then `outl(0xf4, code)` (QEMU `isa-debug-exit`), ACPI poweroff (`0x604`, `0xb004`, `0x4004`), then `cli; hlt` |
| `HC_PANIC` | Panic text on COM1, then shutdown code `0x7f` |
| `tsc_khz` | Calibrated in this order, first hit wins: hypervisor leaf `0x4000_0010`, CPUID `0x15` (crystal × ratio), CPUID `0x16` (base MHz), a 10 ms PIT channel 2 gate (bounded), else 2 GHz |
| `wall_clock_ns` | CMOS RTC: wait for UIP clear and read twice until stable; BCD/binary, 12/24 h and the century register `0x32` |
| `rng_seed` | 4 × 64-bit from RDSEED (up to 32 tries), falling back to RDRAND, each XOR `splitmix64(rdtsc)` |
| `HC_HOST_CALL` | `-ENOSYS` (`-38`) response. Crypto and compression run in Ring 0 (`HOST_CAP_*`), so ordinary apps never need host calls. |
| `HC_YIELD_ASYNC` (fetch) | Empty response header (no network yet) |
| `HC_HTTP_RESPONSE` | Sets `FLAG_SHUTDOWN` (no ingress loop) |

The guest fills only fields that are zero, so a pack can pin `tsc_khz`, the
wall clock or the seed, for example for reproducible runs.

Under QEMU, the guest-visible exit status is `(code << 1) | 1`:

| Code | QEMU exit status |
| --- | --- |
| 0 (OK) | 1 |
| 1 (Wasm error) | 3 |
| `0x7e` (boot failure) | 253 |
| `0x7f` (panic) | 255 |

Calibration checks, measured with a temporary diagnostic print that has since
been removed:

- QEMU KVM `-cpu host` (CPUID max leaf `0x10`, hypervisor max `0x4000_0001`):
  the PIT gate gave 4 493 618 kHz against a host TSC of about 4 493 600 kHz.
- TCG `-cpu max` (max leaf `0xd`): the PIT gate gave 4 493 218 kHz.

The RTC read 2026-12 on both. `-cpu host,+invtsc,vmware-cpuid-freq=on` exposes
leaf `0x4000_0010` and skips the 10 ms PIT gate.

## Measured boot latency

All timings are wall time from QEMU spawn to process exit, including QEMU
start-up, firmware, the pack copy, Wasmtime deserialize and the app. Host:
Zen 4, QEMU 10.2.4, `-m 1536M -smp 1`, shared and noisy. The table gives
medians of 5 runs:

| Payload | KVM `-cpu host` | TCG `-cpu max` |
| --- | --- | --- |
| Floor: PVH + junk 4 KiB initrd (fails at pack validation, exit 253) | 131 ms | 110 ms |
| PVH native TS `examples/loop.ts` (899 KiB pack) | 166 ms | 232 ms |
| same, `-cpu host,+invtsc,vmware-cpuid-freq=on` (no PIT gate) | 104 ms | — |
| PVH split ES2025 JS (16.8 MiB pack: runtime 16 035 KiB, regex 706 KiB, unit 73 KiB) | 273 ms | 1035 ms |
| UEFI OVMF → `BOOTX64.EFI` → split ES2025 JS (34 MiB ESP) | 880–1092 ms | 2308 ms |

Most of each figure is QEMU and firmware time. The bare-metal boot itself is
short:

- **Native TS:** about 35 ms above the PVH floor, including the 10 ms PIT
  gate.
- **UEFI:** OVMF accounts for most of its time. The ESP image builds in about
  40 ms.
- **Not boot cost:** AOT of the split pack takes about 7.3 s on the host and
  happens before boot.

## Tests

`crates/unikernel-vmm/tests/bare_metal_boot.rs`. The QEMU tests are skipped
when `qemu-system-x86_64`, OVMF or the kernel ELF is missing. They use KVM when
`/dev/kvm` is usable and TCG otherwise.

- `kernel_elf_keeps_kvm_entry_and_adds_pvh_multiboot2_and_uefi_entries` checks:
  - the KVM entry contract;
  - the Xen note;
  - the MB2 header and checksum;
  - the EFI entry;
  - no relocations.
- `offsbm01_pack_roundtrip_is_deterministic_and_validated` covers byte-identical
  rebuilds, 4 KiB alignment and rejection of malformed packs.
- `uefi_esp_image_is_a_valid_gpt_fat32_with_bootx64_efi` checks:
  - the GPT/CRC32 headers;
  - the protective MBR;
  - `fsck.fat -n`;
  - an `mcopy` round trip;
  - the PE32+ headers.
- `qemu_pvh_boots_native_typescript_and_split_es2025_javascript_without_vmm`:
  - native TS prints exactly `loop: 100\n` and exits OK;
  - split `--link runtime` ES2025 JS covers JSON, Map, private class fields,
    Promise, `Date.now()` (≥ 2025 and within a day of the host), monotonic
    `performance.now()`, `Math.random()` in `[0, 1)` and the UUIDv4 format,
    with a clean exit;
  - a failing export prints `guest error:` and exits 3.
- `qemu_ovmf_uefi_bootx64_efi_boots_es2025_javascript_without_vmm` runs the
  same split app through OVMF.

## Limitations and follow-ups

- **Single CPU, no network yet:** `fetch` gets an empty response, and host
  calls return `-ENOSYS`. The NVMe, smoltcp and self-compiler ABI reserved in
  `9ac2d57b6` is for sibling tracks.
- **Multiboot2 is not booted in CI:** see above.
- **Untested UEFI path:** the EFI stub's self-relocation path only runs when
  firmware loads the image inside the kernel window. OVMF does not, so it is
  untested.
- **Untested PVH/MB2 path:** likewise, moving the pack in `stage64` only runs
  when the pack overlaps a destination, which QEMU's initrd placement never
  causes.
- **Pre-existing:** `Date.now()` returns fractional milliseconds
  (`1797001431000.4753`), under KVM too. This comes from
  `UnikernelHostState::now_ms` in `crates/unikernel-host`, not from the
  bare-metal clock.
- **Real hardware:** needs a 16550 at `0x3f8` for console output; boot works
  without it, because the UART spin is bounded. It also needs
  `isa-debug-exit` or working ACPI PM1a ports to power off, and halts
  otherwise. Proper ACPI (FADT / `\_S5`) parsing is future work.
