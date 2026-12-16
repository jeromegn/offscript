//! Bare-metal boot (`FLAG_BARE_METAL`): Xen PVH + Multiboot2 ELF entry, UEFI
//! `BOOTX64.EFI` stub, `OFFSBM01` pack unpacker, and the Ring-0 16550 UART
//! console, CPUID/PIT `tsc_khz`, CMOS RTC wall clock, `RDSEED`/`RDRAND` seed,
//! and `isa-debug-exit` / ACPI shutdown that replace `unikernel-vmm` hypercalls.
//!
//! None of this runs under `unikernel-vmm`: the VMM enters `_unikernel_start64`
//! directly and leaves `FLAG_BARE_METAL` clear, so the only cost on that path is
//! one `ControlPage::flags` load in [`active`] (Slot 2, never dirty-logged).
//!
//! Boot flow (docs/unikernel-bare-metal-boot.md):
//!
//! 1. Entry in 32-bit protected mode with paging off: `_pvh_start32` (Xen PVH
//!    `XEN_ELFNOTE_PHYS32_ENTRY`, `ebx` = `hvm_start_info`), `_mb2_start32`
//!    (Multiboot2, `ebx` = MBI) or `_bm_efi_handoff` (UEFI stub after
//!    `ExitBootServices`, which first copies the kernel segments to their linked
//!    addresses and leaves long mode).
//! 2. `_bm_common32` zeroes `.bss`, identity-maps 0..4 GiB with 2 MiB pages in
//!    `.bss` ([`BM_BOOT_PT`]), enters long mode and calls [`stage64`] on a `.bss`
//!    stack, so nothing outside the kernel's own `PT_LOAD`s (which every
//!    loader keeps modules away from) is written before the boot information
//!    is parsed. These buffers sit in `.bss.bm_boot`, linked first and
//!    page-padded, so every KVM-hot `.bss` object keeps its page offset.
//! 3. [`stage64`] parses the boot information (initrd/module = `OFFSBM01` pack,
//!    memory map), moves the pack if it overlaps a destination, unpacks Slot 0
//!    blobs, Slot 1 `unit.cwasm` and the `ControlPage` (Slot 2, RAM and RW
//!    here), builds the same page tables as `unikernel-vmm`
//!    (`populate_boot_tables`), and jumps to `_unikernel_start64` with
//!    `RSP = STACK_TOP_GPA` and `GS_BASE = TLS_GPA`.
//! 4. `unikernel_entry` calls [`init_platform`] (UART, clocks, seed) and the
//!    hypercall gate routes `HC_*` exits to [`hypercall`].

use core::arch::{asm, global_asm};
use core::fmt::Write as _;
use core::ptr;
use offscript_unikernel_abi::*;

// ---------------------------------------------------------------------------
// `OFFSBM01` pack format (mirrored by `unikernel-vmm::bare_image`)
// ---------------------------------------------------------------------------

/// Pack header: `magic[8] version:u32 header_len:u32 entry_count:u32
/// entry_size:u32 total_len:u64 control_offset:u64 flags:u64 reserved[16]`.
const PACK_HEADER_LEN: u64 = 64;
/// Entry: `kind:u32 flags:u32 offset:u64 len:u64 reserved:u64`.
const PACK_ENTRY_LEN: u64 = 32;
const PACK_MAX_ENTRIES: u64 = 16;

const KIND_UNIT_CWASM: u32 = 1;
const KIND_RUNTIME_CWASM: u32 = 2;
const KIND_REGEX_CWASM: u32 = 3;
const KIND_NORMALIZER_CWASM: u32 = 4;
const KIND_TEMPORAL_CWASM: u32 = 5;
const KIND_INTL_CWASM: u32 = 6;
const KIND_INTL_DATA: u32 = 7;
const KIND_TZ_DATA: u32 = 8;
const KIND_INTL_CANONICAL: u32 = 9;
const KIND_COMPILER_CWASM: u32 = 10;
const KIND_MAX: usize = 10;

// ---------------------------------------------------------------------------
// Boot protocols, memory classes and `.bss.bm_boot` boot state
// ---------------------------------------------------------------------------

const BOOT_PVH: u32 = 1;
const BOOT_MB2: u32 = 2;
const BOOT_UEFI: u32 = 3;

const XEN_HVM_START_MAGIC: u32 = 0x336e_c578;

/// RAM the kernel may hand out (Slot 3 heap).
const RAM_USABLE: u64 = 1;
/// RAM owned by firmware tables (ACPI reclaim / NVS): may receive the fixed
/// Slot 0-3 images, never the heap.
const RAM_FIRMWARE: u64 = 2;

const MAX_RANGES: usize = 128;

#[repr(C)]
#[derive(Clone, Copy)]
struct BmRange {
    start: u64,
    end: u64,
    class: u64,
}

struct BootState {
    pack_addr: u64,
    pack_len: u64,
    count: usize,
    ranges: [BmRange; MAX_RANGES],
}

impl BootState {
    fn add(&mut self, start: u64, end: u64, class: u64) {
        if end <= start || self.count >= MAX_RANGES {
            return;
        }
        self.ranges[self.count] = BmRange { start, end, class };
        self.count += 1;
    }

    /// End of the contiguous run of ranges with `class <= max_class` covering `from`.
    fn extent(&self, from: u64, max_class: u64) -> u64 {
        let mut end = from;
        loop {
            let mut grew = false;
            for r in &self.ranges[..self.count] {
                if r.class <= max_class && r.start <= end && r.end > end {
                    end = r.end;
                    grew = true;
                }
            }
            if !grew {
                return end;
            }
        }
    }

    fn covered(&self, start: u64, end: u64) -> bool {
        start >= end || self.extent(start, RAM_FIRMWARE) >= end
    }
}

// Boot-only buffers, zero-initialized in `.bss.bm_boot` (see `linker.ld`):
// written only on the bare-metal path, never touched under `unikernel-vmm`.

/// Boot memory map + pack location parsed by [`stage64`].
#[unsafe(link_section = ".bss.bm_boot")]
static mut BM_BOOT: BootState = unsafe { core::mem::zeroed() };

/// Boot page tables: PML4 + PDPT + 4 PDs identity-mapping 0..4 GiB (2 MiB pages).
#[repr(C, align(4096))]
struct BootPageTables([u8; 6 * 4096]);
#[unsafe(link_section = ".bss.bm_boot")]
static mut BM_BOOT_PT: BootPageTables = BootPageTables([0; 6 * 4096]);

const BOOT_STACK_LEN: usize = 16 * 1024;
#[repr(C, align(16))]
struct BootStack([u8; BOOT_STACK_LEN]);
#[unsafe(link_section = ".bss.bm_boot")]
static mut BM_BOOT_STACK: BootStack = BootStack([0; BOOT_STACK_LEN]);

unsafe extern "C" {
    static __unikernel_ro_end: u8;
    static __unikernel_bss_end: u8;
}

// ---------------------------------------------------------------------------
// Multiboot2 header, Xen PVH note, transition GDT, 32-bit entry points
// ---------------------------------------------------------------------------

global_asm!(
    // Multiboot2 header: first bytes of `.text` (file offset 0x1000 < 32 KiB).
    ".pushsection .text.mb2_header,\"ax\",@progbits",
    ".balign 8",
    "bm_mb2_header:",
    ".long 0xe85250d6",
    ".long 0",
    ".long bm_mb2_header_end - bm_mb2_header",
    ".long 0x100000000 - (0xe85250d6 + (bm_mb2_header_end - bm_mb2_header))",
    // Entry address tag: 32-bit protected-mode entry (ELF e_entry is 64-bit).
    ".balign 8",
    ".short 3",
    ".short 0",
    ".long 12",
    ".long _mb2_start32",
    // Module alignment tag: page-aligned modules.
    ".balign 8",
    ".short 6",
    ".short 0",
    ".long 8",
    ".balign 8",
    ".short 0",
    ".short 0",
    ".long 8",
    "bm_mb2_header_end:",
    ".popsection",
    // Xen PVH: XEN_ELFNOTE_PHYS32_ENTRY (18) -> `_pvh_start32`.
    ".pushsection .note.Xen,\"a\",@note",
    ".balign 4",
    ".long 4",
    ".long 8",
    ".long 18",
    ".asciz \"Xen\"",
    ".balign 4",
    ".quad _pvh_start32",
    ".popsection",
    // Transition GDT: 0x08 64-bit code, 0x10 data, 0x18 32-bit code. Accessed
    // bits are preset so the CPU never writes to this read-only copy.
    ".pushsection .rodata.bm_gdt,\"a\",@progbits",
    ".balign 16",
    ".global bm_gdt",
    "bm_gdt:",
    ".quad 0",
    ".quad 0x00af9b000000ffff",
    ".quad 0x00cf93000000ffff",
    ".quad 0x00cf9b000000ffff",
    "bm_gdt_end:",
    ".balign 4",
    "bm_gdt_ptr32:",
    ".short bm_gdt_end - bm_gdt - 1",
    ".long bm_gdt",
    ".popsection",
    ".pushsection .text.bm_boot32,\"ax\",@progbits",
    ".code32",
    ".global _pvh_start32",
    "_pvh_start32:",
    "cli",
    "cld",
    "mov %ebx, %esi",
    "mov $1, %ebp",
    "jmp _bm_common32",
    ".global _mb2_start32",
    "_mb2_start32:",
    "cli",
    "cld",
    "mov %ebx, %esi",
    "mov $2, %ebp",
    "cmp $0x36d76289, %eax",
    "je _bm_common32",
    "xor %esi, %esi",
    "jmp _bm_common32",
    // esi = boot information (physical), ebp = boot protocol (`rdmsr`/`wrmsr`
    // clobber edx, `rep stosl` eax/ecx/edi).
    ".global _bm_common32",
    "_bm_common32:",
    "lgdtl bm_gdt_ptr32",
    "mov $0x10, %eax",
    "mov %ax, %ds",
    "mov %ax, %es",
    "mov %ax, %ss",
    "mov %ax, %fs",
    "mov %ax, %gs",
    "mov $__unikernel_bss_start, %edi",
    "mov $__unikernel_bss_end, %ecx",
    "sub %edi, %ecx",
    "shr $2, %ecx",
    "xor %eax, %eax",
    "rep stosl",
    "mov ${pt}, %edi",
    "lea 0x1003(%edi), %eax",
    "mov %eax, (%edi)",
    "lea 0x2003(%edi), %eax",
    "mov %eax, 0x1000(%edi)",
    "lea 0x3003(%edi), %eax",
    "mov %eax, 0x1008(%edi)",
    "lea 0x4003(%edi), %eax",
    "mov %eax, 0x1010(%edi)",
    "lea 0x5003(%edi), %eax",
    "mov %eax, 0x1018(%edi)",
    "xor %ecx, %ecx",
    "1:",
    "mov %ecx, %eax",
    "shl $21, %eax",
    "or $0x83, %eax",
    "mov %eax, 0x2000(%edi,%ecx,8)",
    "inc %ecx",
    "cmp $2048, %ecx",
    "jb 1b",
    // CR4.PAE | OSFXSR | OSXMMEXCPT
    "mov $0x620, %eax",
    "mov %eax, %cr4",
    "mov %edi, %cr3",
    // EFER.SCE | LME | NXE
    "mov $0xc0000080, %ecx",
    "rdmsr",
    "or $0x901, %eax",
    "wrmsr",
    // CR0.PE | MP | NE | WP | PG; clear EM, TS, NW, CD.
    "mov %cr0, %eax",
    "and $0x9ffffff3, %eax",
    "or $0x80010023, %eax",
    "mov %eax, %cr0",
    "ljmp $0x08, $2f",
    ".code64",
    "2:",
    "mov $0x10, %eax",
    "mov %ax, %ds",
    "mov %ax, %es",
    "mov %ax, %ss",
    "mov %ax, %fs",
    "mov %ax, %gs",
    "lea {stack}+{stack_len}(%rip), %rsp",
    "mov %ebp, %edi",
    "mov %esi, %esi",
    "call {stage64}",
    "3:",
    "cli",
    "hlt",
    "jmp 3b",
    ".popsection",
    // UEFI: `_bm_efi_handoff(&EfiHandoff)` after `ExitBootServices`, running
    // from the relocatable PE copy: load the transition GDT, drop to 32-bit
    // compatibility mode, turn paging (and long mode) off, copy the kernel
    // `PT_LOAD`s to their linked addresses, and join `_bm_common32`.
    ".pushsection .text.bm_efi,\"ax\",@progbits",
    ".code64",
    ".global _bm_efi_handoff",
    "_bm_efi_handoff:",
    "cli",
    "mov %rdi, %rbx",
    "lgdt (%rbx)",
    "lea 4f(%rip), %rax",
    "pushq $0x18",
    "push %rax",
    "lretq",
    ".code32",
    "4:",
    "mov $0x10, %eax",
    "mov %ax, %ds",
    "mov %ax, %es",
    "mov %ax, %ss",
    "mov %ax, %fs",
    "mov %ax, %gs",
    // Clear CR4.PCIDE (clearing CR0.PG with it set is #GP), then paging.
    "mov %cr4, %eax",
    "and $0xfffdffff, %eax",
    "mov %eax, %cr4",
    "mov %cr0, %eax",
    "and $0x7fffffff, %eax",
    "mov %eax, %cr0",
    "mov $0xc0000080, %ecx",
    "rdmsr",
    "and $0xfffffeff, %eax",
    "wrmsr",
    // Drops LA57 / PGE / SMEP / SMAP / CET left by the firmware.
    "mov $0x620, %eax",
    "mov %eax, %cr4",
    "cld",
    "mov 16(%ebx), %esi",
    "mov 20(%ebx), %edi",
    "mov 24(%ebx), %ecx",
    "rep movsb",
    "mov 28(%ebx), %esi",
    "mov 32(%ebx), %edi",
    "mov 36(%ebx), %ecx",
    "rep movsb",
    "mov 40(%ebx), %esi",
    "mov $3, %ebp",
    "mov $_bm_common32, %eax",
    "jmp *%eax",
    ".code64",
    ".popsection",
    pt = sym BM_BOOT_PT,
    stack = sym BM_BOOT_STACK,
    stack_len = const BOOT_STACK_LEN,
    stage64 = sym stage64,
    options(att_syntax),
);

// ---------------------------------------------------------------------------
// Port I/O, CPUID, TSC
// ---------------------------------------------------------------------------

#[inline(always)]
fn outb(port: u16, val: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack, preserves_flags))
    };
}

#[inline(always)]
fn outw(port: u16, val: u16) {
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") val, options(nomem, nostack, preserves_flags))
    };
}

#[inline(always)]
fn outl(port: u16, val: u32) {
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") val, options(nomem, nostack, preserves_flags))
    };
}

#[inline(always)]
fn inb(port: u16) -> u8 {
    let val: u8;
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") val, options(nomem, nostack, preserves_flags))
    };
    val
}

#[inline(always)]
fn cpuid(leaf: u32, sub: u32) -> (u32, u32, u32, u32) {
    let r = core::arch::x86_64::__cpuid_count(leaf, sub);
    (r.eax, r.ebx, r.ecx, r.edx)
}

#[inline(always)]
fn rdtsc() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe {
        asm!("rdtsc", out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags))
    };
    (u64::from(hi) << 32) | u64::from(lo)
}

#[inline(always)]
fn control_page_ptr() -> *mut ControlPage {
    SLOT2_GPA as *mut ControlPage
}

/// `true` when booted by a bare-metal loader (`FLAG_BARE_METAL` in Slot 2).
/// Reads only the `ControlPage` (never dirty-logged under `unikernel-vmm`).
#[inline(always)]
pub(crate) fn active() -> bool {
    let flags = unsafe { ptr::read_volatile(&raw const (*control_page_ptr()).flags) };
    (flags & FLAG_BARE_METAL) != 0
}

// ---------------------------------------------------------------------------
// 16550 UART `COM1` console
// ---------------------------------------------------------------------------

const COM1: u16 = 0x3f8;
const LSR_THRE: u8 = 1 << 5;
const LSR_TEMT: u8 = 1 << 6;
const UART_FIFO_DEPTH: usize = 16;
/// Poll bound per wait: a missing UART must not hang the boot.
const UART_SPIN_LIMIT: u32 = 1 << 20;

/// `115200 8N1`, FIFOs enabled and cleared, interrupts off. Idempotent.
fn uart_init() {
    outb(COM1 + 1, 0x00);
    outb(COM1 + 3, 0x80);
    outb(COM1, 0x01);
    outb(COM1 + 1, 0x00);
    outb(COM1 + 3, 0x03);
    outb(COM1 + 2, 0xc7);
    outb(COM1 + 4, 0x03);
}

#[inline]
fn uart_wait(mask: u8) {
    let mut spins = 0u32;
    while (inb(COM1 + 5) & mask) == 0 && spins < UART_SPIN_LIMIT {
        core::hint::spin_loop();
        spins += 1;
    }
}

/// Stream `bytes` to `COM1` (`\n` -> `\r\n`). `THRE` means the 16-byte
/// transmit FIFO is empty, so one `LSR` poll covers up to 16 bytes: about
/// 1.06 port exits per byte under QEMU/KVM instead of 2.
pub(crate) fn uart_write(bytes: &[u8]) {
    let mut room = 0usize;
    for &b in bytes {
        if b == b'\n' {
            if room == 0 {
                uart_wait(LSR_THRE);
                room = UART_FIFO_DEPTH;
            }
            outb(COM1, b'\r');
            room -= 1;
        }
        if room == 0 {
            uart_wait(LSR_THRE);
            room = UART_FIFO_DEPTH;
        }
        outb(COM1, b);
        room -= 1;
    }
}

struct Uart;

impl core::fmt::Write for Uart {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        uart_write(s.as_bytes());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Shutdown & hypercall replacement
// ---------------------------------------------------------------------------

/// QEMU `isa-debug-exit` code for a panic or fatal exception (QEMU exits 255).
const EXIT_PANIC: u32 = 0x7f;
/// Boot-stub failure (QEMU exits 253).
const EXIT_BOOT_FAILED: u32 = 0x7e;

/// Flush `COM1`, then QEMU `isa-debug-exit` (`iobase=0xf4`: QEMU exits with
/// `(code << 1) | 1`), ACPI PM1a `S5` on QEMU q35/PIIX (`0x604`), legacy
/// Bochs/QEMU (`0xb004`) and VirtualBox (`0x4004`), then `cli; hlt` forever.
pub(crate) fn shutdown(code: u32) -> ! {
    uart_wait(LSR_TEMT);
    outl(0xf4, code);
    outw(0x604, 0x2000);
    outw(0xb004, 0x2000);
    outw(0x4004, 0x3400);
    loop {
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) };
    }
}

/// Bare-metal replacement for the `OUT dx, eax` hypercall gate: no VMM is
/// listening, so each exit is completed in place.
#[cold]
#[inline(never)]
pub(crate) fn hypercall(opcode: u16, arg: u32) {
    match opcode {
        HC_DONE => shutdown(arg.min(EXIT_BOOT_FAILED - 1)),
        HC_PANIC => shutdown(EXIT_PANIC),
        HC_HOST_CALL => unsafe {
            // No host capabilities: `-ENOSYS` with an empty payload.
            ptr::write_volatile(
                SLOT2_HOST_RESP_GPA as *mut HostCallResponse,
                HostCallResponse {
                    status: -38,
                    ..HostCallResponse::default()
                },
            );
        },
        HC_YIELD_ASYNC => unsafe {
            // No host network: the guest reads a non-matching header and
            // rejects the `fetch()` with a network error.
            ptr::write_volatile(
                SLOT2_HOST_RESP_GPA as *mut AsyncFetchRespHeader,
                AsyncFetchRespHeader::default(),
            );
        },
        HC_HTTP_RESPONSE => unsafe {
            // No request producer: stop a `FLAG_REQUEST_LOOP` guest cleanly.
            let flags = &raw mut (*control_page_ptr()).flags;
            ptr::write_volatile(flags, ptr::read_volatile(flags) | FLAG_SHUTDOWN);
        },
        // `HC_CONSOLE_FLUSH`: already streamed to `COM1`. Checkpoints
        // (`HC_READY_FOR_REQUEST`, `HC_SNAPSHOT_L0_READY`): continue.
        _ => {}
    }
}

/// Zero `[addr, addr + len)` of fresh Slot 3 RAM: firmware and loaders leave
/// RAM dirty, whereas the KVM host hands the guest zero pages. Called by the
/// physical allocators for each newly carved range only (zeroing on demand
/// avoids touching all of Slot 3 at boot).
#[inline(always)]
pub(crate) fn scrub_fresh(addr: u64, len: u64) {
    if active() {
        scrub_cold(addr, len);
    }
}

#[cold]
#[inline(never)]
fn scrub_cold(addr: u64, len: u64) {
    unsafe { crate::mem::memset(addr as *mut _, 0, len as usize) };
}

// ---------------------------------------------------------------------------
// Hardware clocks & entropy (`init_platform`)
// ---------------------------------------------------------------------------

/// Called by `unikernel_entry` when [`active`]: UART, then `tsc_khz`,
/// `wall_clock_ns` and `rng_seed` for any field the loader left zero.
pub(crate) fn init_platform() {
    uart_init();
    let ctrl = control_page_ptr();
    unsafe {
        if ptr::read_volatile(&raw const (*ctrl).tsc_khz) == 0 {
            ptr::write_volatile(&raw mut (*ctrl).tsc_khz, calibrate_tsc_khz());
        }
        if ptr::read_volatile(&raw const (*ctrl).wall_clock_ns) == 0 {
            ptr::write_volatile(&raw mut (*ctrl).wall_clock_ns, rtc_unix_ns());
        }
        if ptr::read_volatile(&raw const (*ctrl).rng_seed) == [0; 4] {
            ptr::write_volatile(&raw mut (*ctrl).rng_seed, hardware_seed());
        }
    }
}

fn plausible_khz(khz: u64) -> Option<u64> {
    (100_000..=20_000_000).contains(&khz).then_some(khz)
}

/// TSC frequency: hypervisor timing leaf `0x4000_0010` (KVM/VMware), CPUID
/// `0x15` (crystal x ratio), CPUID `0x16` (base MHz), then a 10 ms
/// 8254 PIT channel 2 gate; 2 GHz only if all of them fail.
fn calibrate_tsc_khz() -> u64 {
    let (hv_max, ..) = cpuid(0x4000_0000, 0);
    if (0x4000_0010..0x4000_0100).contains(&hv_max)
        && let Some(khz) = plausible_khz(u64::from(cpuid(0x4000_0010, 0).0))
    {
        return khz;
    }
    let (max_leaf, ..) = cpuid(0, 0);
    if max_leaf >= 0x15 {
        let (den, num, crystal_hz, _) = cpuid(0x15, 0);
        if den != 0 && num != 0 && crystal_hz != 0 {
            let hz = u64::from(crystal_hz) * u64::from(num) / u64::from(den);
            if let Some(khz) = plausible_khz(hz / 1000) {
                return khz;
            }
        }
    }
    if max_leaf >= 0x16
        && let Some(khz) = plausible_khz(u64::from(cpuid(0x16, 0).0 & 0xffff) * 1000)
    {
        return khz;
    }
    pit_calibrate_khz().unwrap_or(2_000_000)
}

/// `RDTSC` across a 10.0002 ms one-shot on PIT channel 2 (mode 0, reload
/// 11932 at 1.193182 MHz), polling `OUT2` in port `0x61` bit 5.
fn pit_calibrate_khz() -> Option<u64> {
    const PIT_HZ: u64 = 1_193_182;
    const LATCH: u64 = 11_932;
    let gate = inb(0x61);
    // Gate high (bit 0), speaker off (bit 1).
    outb(0x61, (gate & !0x02) | 0x01);
    outb(0x43, 0xb0);
    outb(0x42, (LATCH & 0xff) as u8);
    outb(0x42, (LATCH >> 8) as u8);
    let t0 = rdtsc();
    let mut polls = 0u32;
    while (inb(0x61) & 0x20) == 0 {
        polls += 1;
        if polls > 4_000_000 {
            return None;
        }
    }
    let t1 = rdtsc();
    outb(0x61, gate & !0x03);
    // An `OUT2` already high after a few polls is a stuck or absent PIT.
    if polls < 8 {
        return None;
    }
    plausible_khz((t1 - t0) * PIT_HZ / (LATCH * 1000))
}

fn cmos(reg: u8) -> u8 {
    outb(0x70, reg);
    inb(0x71)
}

fn bcd(v: u8) -> u8 {
    (v & 0x0f) + (v >> 4) * 10
}

/// Days since 1970-01-01 of the proleptic Gregorian `y-m-d` (Howard Hinnant).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// MC146818 CMOS RTC (UTC) as Unix nanoseconds, read between updates
/// (Status A `UIP` clear, two identical consecutive reads). 0 if implausible.
fn rtc_unix_ns() -> u64 {
    let read = || {
        let mut spins = 0u32;
        while (cmos(0x0a) & 0x80) != 0 && spins < 1_000_000 {
            spins += 1;
        }
        [
            cmos(0x00),
            cmos(0x02),
            cmos(0x04),
            cmos(0x07),
            cmos(0x08),
            cmos(0x09),
            cmos(0x32),
        ]
    };
    let mut cur = read();
    for _ in 0..8 {
        let next = read();
        if next == cur {
            break;
        }
        cur = next;
    }
    let status_b = cmos(0x0b);
    let binary = (status_b & 0x04) != 0;
    let conv = |v: u8| if binary { v } else { bcd(v) };
    let [sec, min, hour_raw, day, month, year, century] = cur;
    let pm = (hour_raw & 0x80) != 0;
    let mut hour = conv(hour_raw & 0x7f);
    if (status_b & 0x02) == 0 {
        hour %= 12;
        if pm {
            hour += 12;
        }
    }
    let (sec, min, day, month, year) = (conv(sec), conv(min), conv(day), conv(month), conv(year));
    let century = match conv(century) {
        c @ 19..=21 => c,
        _ => 20,
    };
    if sec > 59 || min > 59 || hour > 23 || !(1..=31).contains(&day) || !(1..=12).contains(&month) {
        return 0;
    }
    let full_year = i64::from(century) * 100 + i64::from(year);
    let days = days_from_civil(full_year, i64::from(month), i64::from(day));
    let secs = days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec);
    u64::try_from(secs).map_or(0, |s| s * 1_000_000_000)
}

fn rdseed64() -> Option<u64> {
    for _ in 0..32 {
        let v: u64;
        let ok: u8;
        unsafe {
            asm!("rdseed {}", "setc {}", out(reg) v, out(reg_byte) ok, options(nomem, nostack))
        };
        if ok != 0 {
            return Some(v);
        }
        core::hint::spin_loop();
    }
    None
}

fn rdrand64() -> Option<u64> {
    for _ in 0..32 {
        let v: u64;
        let ok: u8;
        unsafe {
            asm!("rdrand {}", "setc {}", out(reg) v, out(reg_byte) ok, options(nomem, nostack))
        };
        if ok != 0 {
            return Some(v);
        }
    }
    None
}

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Four seed words from `RDSEED`, else `RDRAND`, each mixed with `RDTSC`
/// (the only entropy source on CPUs without either instruction).
fn hardware_seed() -> [u64; 4] {
    let has_rdrand = (cpuid(1, 0).2 & (1 << 30)) != 0;
    let has_rdseed = cpuid(0, 0).0 >= 7 && (cpuid(7, 0).1 & (1 << 18)) != 0;
    let mut seed = [0u64; 4];
    for (i, word) in seed.iter_mut().enumerate() {
        let hw = has_rdseed
            .then(rdseed64)
            .flatten()
            .or_else(|| has_rdrand.then(rdrand64).flatten())
            .unwrap_or(0);
        *word = hw ^ splitmix(rdtsc() ^ ((i as u64) << 56));
    }
    seed
}

// ---------------------------------------------------------------------------
// `stage64`: boot information, `OFFSBM01` unpack, page tables, handoff
// ---------------------------------------------------------------------------

fn fail(msg: core::fmt::Arguments<'_>) -> ! {
    let _ = writeln!(Uart, "offscript bare-metal boot: {msg}");
    shutdown(EXIT_BOOT_FAILED)
}

#[inline(always)]
unsafe fn rd32(addr: u64) -> u32 {
    unsafe { ptr::read_unaligned(addr as *const u32) }
}

#[inline(always)]
unsafe fn rd64(addr: u64) -> u64 {
    unsafe { ptr::read_unaligned(addr as *const u64) }
}

#[inline(always)]
const fn align_up(v: u64, a: u64) -> u64 {
    (v + a - 1) & !(a - 1)
}

fn overlaps(a0: u64, a1: u64, b0: u64, b1: u64) -> bool {
    a0 < b1 && b0 < a1
}

/// E820 / Multiboot2 memory type -> class (0 = not RAM we may use).
fn e820_class(ty: u32) -> u64 {
    match ty {
        1 => RAM_USABLE,
        3 | 4 => RAM_FIRMWARE,
        _ => 0,
    }
}

unsafe fn parse_pvh(info: u64, bs: &mut BootState) {
    if info == 0 || unsafe { rd32(info) } != XEN_HVM_START_MAGIC {
        fail(format_args!("bad PVH hvm_start_info at {info:#x}"));
    }
    let version = unsafe { rd32(info + 4) };
    let nr_modules = unsafe { rd32(info + 12) };
    if nr_modules == 0 {
        fail(format_args!(
            "PVH: no module; pass the OFFSBM01 pack as -initrd"
        ));
    }
    let modlist = unsafe { rd64(info + 16) };
    bs.pack_addr = unsafe { rd64(modlist) };
    bs.pack_len = unsafe { rd64(modlist + 8) };
    if version >= 1 {
        let map = unsafe { rd64(info + 40) };
        let entries = unsafe { rd32(info + 48) } as u64;
        for i in 0..entries {
            let e = map + i * 24;
            let (addr, size, ty) = unsafe { (rd64(e), rd64(e + 8), rd32(e + 16)) };
            bs.add(addr, addr.saturating_add(size), e820_class(ty));
        }
    }
}

unsafe fn parse_mb2(info: u64, bs: &mut BootState) {
    if info == 0 {
        fail(format_args!("bad Multiboot2 magic"));
    }
    let end = info + u64::from(unsafe { rd32(info) });
    let mut tag = info + 8;
    while tag + 8 <= end {
        let (ty, size) = unsafe { (rd32(tag), rd32(tag + 4)) };
        if ty == 0 || size < 8 {
            break;
        }
        match ty {
            3 if bs.pack_len == 0 => {
                let (start, stop) = unsafe { (rd32(tag + 8), rd32(tag + 12)) };
                bs.pack_addr = u64::from(start);
                bs.pack_len = u64::from(stop.saturating_sub(start));
            }
            6 => {
                let entry_size = u64::from(unsafe { rd32(tag + 8) }).max(24);
                let mut e = tag + 16;
                while e + 24 <= tag + u64::from(size) {
                    let (addr, len, ty) = unsafe { (rd64(e), rd64(e + 8), rd32(e + 16)) };
                    bs.add(addr, addr.saturating_add(len), e820_class(ty));
                    e += entry_size;
                }
            }
            _ => {}
        }
        tag += align_up(u64::from(size), 8);
    }
    if bs.pack_len == 0 {
        fail(format_args!(
            "Multiboot2: no module; load the OFFSBM01 pack with `module2`"
        ));
    }
}

unsafe fn parse_uefi(info: u64, bs: &mut BootState) {
    let info = info as *const BmUefiInfo;
    if info.is_null() || unsafe { (*info).magic } != UEFI_INFO_MAGIC {
        fail(format_args!("bad UEFI boot information"));
    }
    unsafe {
        bs.pack_addr = (*info).pack_addr;
        bs.pack_len = (*info).pack_len;
        let count = ((*info).count as usize).min(UEFI_MAX_RANGES);
        let ranges = (&raw const (*info).ranges) as *const BmRange;
        for i in 0..count {
            let r = ptr::read(ranges.add(i));
            bs.add(r.start, r.end, r.class);
        }
    }
}

/// Fallback without a memory map: CMOS `0x34/0x35` (64 KiB units above 16 MiB).
fn cmos_ram_ranges(bs: &mut BootState) {
    let above_16m = (u64::from(cmos(0x35)) << 8 | u64::from(cmos(0x34))) << 16;
    bs.add(0x10_0000, (16 << 20) + above_16m, RAM_USABLE);
}

struct PackView {
    base: u64,
    control_off: u64,
    blobs: [(u64, u64); KIND_MAX + 1],
}

fn parse_pack(base: u64, avail: u64) -> PackView {
    let header_ok = avail >= PACK_HEADER_LEN
        && unsafe { ptr::read_unaligned(base as *const [u8; 8]) } == BARE_METAL_PACK_MAGIC;
    if !header_ok {
        fail(format_args!(
            "module at {base:#x} ({avail} B) is not an OFFSBM01 pack"
        ));
    }
    let (version, header_len, count, entry_size, total, control_off) = unsafe {
        (
            rd32(base + 8),
            rd32(base + 12),
            u64::from(rd32(base + 16)),
            u64::from(rd32(base + 20)),
            rd64(base + 24),
            rd64(base + 32),
        )
    };
    if version != BARE_METAL_PACK_VERSION
        || u64::from(header_len) != PACK_HEADER_LEN
        || entry_size != PACK_ENTRY_LEN
        || count > PACK_MAX_ENTRIES
        || total > avail
        || PACK_HEADER_LEN + count * PACK_ENTRY_LEN > total
        || control_off % PAGE_SIZE != 0
        || control_off.checked_add(PAGE_SIZE).is_none_or(|e| e > total)
    {
        fail(format_args!(
            "invalid OFFSBM01 header (version {version}, {count} entries, {total} of {avail} B)"
        ));
    }
    let mut view = PackView {
        base,
        control_off,
        blobs: [(0, 0); KIND_MAX + 1],
    };
    for i in 0..count {
        let e = base + PACK_HEADER_LEN + i * PACK_ENTRY_LEN;
        let (kind, off, len) = unsafe { (rd32(e), rd64(e + 8), rd64(e + 16)) };
        let k = kind as usize;
        if k == 0 || k > KIND_MAX || view.blobs[k].1 != 0 || len == 0 {
            fail(format_args!("invalid OFFSBM01 entry {i} (kind {kind})"));
        }
        if off % PAGE_SIZE != 0 || off.checked_add(len).is_none_or(|e| e > total) {
            fail(format_args!("OFFSBM01 entry {i} out of bounds"));
        }
        view.blobs[k] = (off, len);
    }
    view
}

/// Slot 0 blob order, identical to `UnikernelImage::load_elf_with_capabilities`
/// (+ the self-hosted compiler last).
const SLOT0_ORDER: [u32; 9] = [
    KIND_RUNTIME_CWASM,
    KIND_REGEX_CWASM,
    KIND_NORMALIZER_CWASM,
    KIND_TEMPORAL_CWASM,
    KIND_INTL_CWASM,
    KIND_INTL_DATA,
    KIND_TZ_DATA,
    KIND_INTL_CANONICAL,
    KIND_COMPILER_CWASM,
];

const PTE_P: u64 = 1 << 0;
const PTE_RW: u64 = 1 << 1;
const PTE_PS: u64 = 1 << 7;
const PTE_NX: u64 = 1 << 63;

#[inline(always)]
unsafe fn pte(table: u64, index: u64, val: u64) {
    unsafe { ptr::write_volatile((table + index * 8) as *mut u64, val) };
}

/// The page tables `unikernel-vmm::populate_boot_tables` builds, except that
/// Slot 2 is RAM and mapped `RW` (the guest completes its own "hypercalls").
unsafe fn build_page_tables(slot0_len: u64, slot1_len: u64, slot3_len: u64) {
    unsafe {
        pte(PML4_GPA, 0, PDPT_GPA | PTE_P | PTE_RW);
        pte(PDPT_GPA, 0, PD0_GPA | PTE_P | PTE_RW);
        pte(PDPT_GPA, 1, PD1_GPA | PTE_P | PTE_RW);
        for i in 0..slot0_len / HUGE_PAGE_SIZE {
            let gpa = SLOT0_GPA + i * HUGE_PAGE_SIZE;
            pte(PD0_GPA, gpa >> 21, gpa | PTE_P | PTE_PS);
        }
        let slot1_4k = slot1_len.div_ceil(PAGE_SIZE);
        let slot1_pts = slot1_4k.div_ceil(512).min(PT_SLOT1_COUNT);
        for i in 0..slot1_pts {
            pte(
                PD0_GPA,
                256 + i,
                (PT_SLOT1_POOL_GPA + i * PAGE_SIZE) | PTE_P,
            );
        }
        for i in 0..slot1_4k.min(PT_SLOT1_COUNT * 512) {
            pte(
                PT_SLOT1_POOL_GPA,
                i,
                (SLOT1_GPA + i * PAGE_SIZE) | PTE_P | PTE_NX,
            );
        }
        for i in PT_SLOT1_COUNT..slot1_len.div_ceil(HUGE_PAGE_SIZE) {
            let gpa = SLOT1_GPA + i * HUGE_PAGE_SIZE;
            pte(PD0_GPA, 256 + i, gpa | PTE_P | PTE_PS | PTE_NX);
        }
        pte(
            PD0_GPA,
            SLOT2_GPA >> 21,
            SLOT2_GPA | PTE_P | PTE_RW | PTE_PS | PTE_NX,
        );
        pte(PD1_GPA, 0, PT_SLOT3_LOW_GPA | PTE_P | PTE_RW | PTE_NX);
        let guard = (STACK_GUARD_GPA - SLOT3_GPA) / PAGE_SIZE;
        for p in 0..512 {
            if p != guard {
                pte(
                    PT_SLOT3_LOW_GPA,
                    p,
                    (SLOT3_GPA + p * PAGE_SIZE) | PTE_P | PTE_RW | PTE_NX,
                );
            }
        }
        for j in 1..slot3_len / HUGE_PAGE_SIZE {
            let gpa = SLOT3_GPA + j * HUGE_PAGE_SIZE;
            pte(PD1_GPA, j, gpa | PTE_P | PTE_RW | PTE_PS | PTE_NX);
        }
        pte(GDT_GPA, 0, 0);
        pte(GDT_GPA, 1, 0x00af_9b00_0000_ffff);
        pte(GDT_GPA, 2, 0x00cf_9300_0000_ffff);
    }
}

/// CR4 / XCR0 / EFER / x87 / MXCSR as `configure_vcpu_long_mode` sets them.
unsafe fn cpu_setup() {
    const CR4_PAE: u64 = 1 << 5;
    const CR4_PGE: u64 = 1 << 7;
    const CR4_OSFXSR: u64 = 1 << 9;
    const CR4_OSXMMEXCPT: u64 = 1 << 10;
    const CR4_FSGSBASE: u64 = 1 << 16;
    const CR4_OSXSAVE: u64 = 1 << 18;
    let (_, _, ecx1, edx1) = cpuid(1, 0);
    let ebx7 = if cpuid(0, 0).0 >= 7 { cpuid(7, 0).1 } else { 0 };
    let has_xsave = (ecx1 & (1 << 26)) != 0;
    let has_avx = (ecx1 & (1 << 28)) != 0;
    let mut cr4 = CR4_PAE | CR4_OSFXSR | CR4_OSXMMEXCPT;
    if (edx1 & (1 << 13)) != 0 {
        cr4 |= CR4_PGE;
    }
    if (ebx7 & 1) != 0 {
        cr4 |= CR4_FSGSBASE;
    }
    if has_xsave {
        cr4 |= CR4_OSXSAVE;
    }
    unsafe {
        asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
        if has_xsave {
            let xcr0: u32 = if has_avx { 0x7 } else { 0x3 };
            asm!("xsetbv", in("ecx") 0u32, in("eax") xcr0, in("edx") 0u32, options(nostack));
        }
        let mxcsr: u32 = 0x1f80;
        asm!("fninit", "ldmxcsr [{}]", in(reg) &mxcsr, options(nostack));
    }
}

/// Common 64-bit boot stage, entered from `_bm_common32` on the `.bss` boot
/// stack with the 0..4 GiB identity map.
extern "C" fn stage64(kind: u32, info: u64) -> ! {
    uart_init();
    let bs = unsafe { &mut *(&raw mut BM_BOOT) };
    match kind {
        BOOT_PVH => unsafe { parse_pvh(info, bs) },
        BOOT_MB2 => unsafe { parse_mb2(info, bs) },
        BOOT_UEFI => unsafe { parse_uefi(info, bs) },
        _ => fail(format_args!("unknown boot protocol {kind}")),
    }
    if bs.count == 0 {
        cmos_ram_ranges(bs);
    }
    // Mark the ControlPage bare-metal now (unless the pack sits on it) so a
    // panic below still reaches COM1 and `isa-debug-exit` instead of `hlt`.
    let pack_end = bs.pack_addr.saturating_add(bs.pack_len);
    if !overlaps(bs.pack_addr, pack_end, SLOT2_GPA, SLOT2_GPA + PAGE_SIZE) {
        unsafe {
            ptr::write_bytes(control_page_ptr() as *mut u8, 0, PAGE_SIZE as usize);
            ptr::write_volatile(&raw mut (*control_page_ptr()).flags, FLAG_BARE_METAL);
        }
    }

    let ro_end = (&raw const __unikernel_ro_end) as u64;
    let bss_end = align_up((&raw const __unikernel_bss_end) as u64, PAGE_SIZE);
    // `_bm_common32` already zeroed `.bss`: a pack the loader placed over the
    // kernel image is corrupt, so say so instead of a bad-magic error.
    if overlaps(bs.pack_addr, pack_end, STACK_TOP_GPA, bss_end) {
        fail(format_args!(
            "pack {:#x}..{:#x} overlaps the kernel .data/.bss or boot scratch",
            bs.pack_addr, pack_end
        ));
    }
    let pack = parse_pack(bs.pack_addr, bs.pack_len);

    // Layout, mirroring `unikernel-vmm` (2 MiB-aligned blobs area after the
    // kernel, 4 KiB-aligned blobs).
    let blobs_start = align_up(ro_end - SLOT0_GPA, HUGE_PAGE_SIZE).max(HUGE_PAGE_SIZE);
    let mut cursor = blobs_start;
    let mut slot0_dst = [0u64; KIND_MAX + 1];
    for kind in SLOT0_ORDER {
        let (_, len) = pack.blobs[kind as usize];
        if len != 0 {
            slot0_dst[kind as usize] = SLOT0_GPA + cursor;
            cursor = align_up(cursor + len, PAGE_SIZE);
        }
    }
    let slot0_len = align_up(cursor, HUGE_PAGE_SIZE).max(HUGE_PAGE_SIZE);
    let (unit_off, unit_len) = pack.blobs[KIND_UNIT_CWASM as usize];
    if unit_len == 0 {
        fail(format_args!("OFFSBM01 pack has no Slot 1 unit.cwasm"));
    }
    let slot1_len = if unit_len > PT_SLOT1_COUNT * HUGE_PAGE_SIZE {
        align_up(unit_len, HUGE_PAGE_SIZE)
    } else {
        align_up(unit_len.max(PAGE_SIZE), PAGE_SIZE)
    };
    if slot0_len > SLOT0_MAX_LEN || slot1_len > SLOT1_MAX_LEN {
        fail(format_args!(
            "Slot 0 ({slot0_len} B) or Slot 1 ({slot1_len} B) too large"
        ));
    }
    let slot3_end = bs.extent(SLOT3_GPA, RAM_USABLE).min(SLOT3_GPA + (1 << 30));
    let slot3_len = slot3_end.saturating_sub(SLOT3_GPA) & !(HUGE_PAGE_SIZE - 1);
    let slot3_min = align_up(bss_end - SLOT3_GPA, HUGE_PAGE_SIZE) + (32 << 20);
    if slot3_len < slot3_min {
        fail(format_args!(
            "need {} MiB of contiguous RAM from {SLOT3_GPA:#x}, found {} MiB",
            slot3_min >> 20,
            slot3_len >> 20
        ));
    }
    let slot3_end = SLOT3_GPA + slot3_len;

    // Fixed destinations, written below; all must be RAM.
    let dests = [
        (SLOT0_GPA + blobs_start, SLOT0_GPA + slot0_len),
        (SLOT1_GPA, SLOT1_GPA + slot1_len),
        (SLOT2_GPA, SLOT2_GPA + HUGE_PAGE_SIZE),
        (SLOT3_GPA, bss_end),
    ];
    for &(start, end) in &dests {
        if !bs.covered(start, end) {
            fail(format_args!("no RAM at {start:#x}..{end:#x}"));
        }
    }

    // A pack overlapping a destination moves to the top of Slot 3 first.
    let (mut pack_base, pack_len) = (pack.base, bs.pack_len);
    let pack_end = pack_base.saturating_add(pack_len);
    if dests
        .iter()
        .any(|&(s, e)| overlaps(pack_base, pack_end, s, e))
    {
        let target = slot3_end.saturating_sub(pack_len) & !(PAGE_SIZE - 1);
        if target < bss_end {
            fail(format_args!(
                "no room to move the {pack_len} B pack out of the boot window"
            ));
        }
        unsafe { ptr::copy(pack_base as *const u8, target as *mut u8, pack_len as usize) };
        pack_base = target;
    }
    let src = |off: u64| (pack_base + off) as *const u8;

    unsafe {
        ptr::copy_nonoverlapping(src(unit_off), SLOT1_GPA as *mut u8, unit_len as usize);
        for kind in SLOT0_ORDER {
            let (off, len) = pack.blobs[kind as usize];
            if len != 0 {
                ptr::copy_nonoverlapping(
                    src(off),
                    slot0_dst[kind as usize] as *mut u8,
                    len as usize,
                );
            }
        }

        // ControlPage: the pack's template + addresses resolved here.
        let ctrl = control_page_ptr();
        ptr::copy_nonoverlapping(src(pack.control_off), ctrl as *mut u8, PAGE_SIZE as usize);
        let c = &mut *ctrl;
        c.magic = CONTROL_MAGIC;
        c.cwasm_gpa = SLOT1_GPA;
        c.cwasm_len = unit_len;
        c.slot3_gpa = SLOT3_GPA;
        c.slot3_len = slot3_len;
        c.heap_start_gpa = bss_end;
        c.flags |= FLAG_BARE_METAL;
        c.flags &= !(FLAG_SHUTDOWN | FLAG_SPSC_RING);
        c.resume_generation = 0;
        c.ingress_len = 0;
        c.request_id = 0;
        let slot0 = |kind: u32| {
            let (_, len) = pack.blobs[kind as usize];
            (slot0_dst[kind as usize], len)
        };
        (c.runtime_cwasm_gpa, c.runtime_cwasm_len) = slot0(KIND_RUNTIME_CWASM);
        for (i, kind) in [KIND_REGEX_CWASM, KIND_NORMALIZER_CWASM, KIND_TEMPORAL_CWASM]
            .into_iter()
            .enumerate()
        {
            (c.engine_cwasm_gpa[i], c.engine_cwasm_len[i]) = slot0(kind);
        }
        (c.intl_cwasm_gpa, c.intl_cwasm_len) = slot0(KIND_INTL_CWASM);
        (c.intl_data_gpa, c.intl_data_len) = slot0(KIND_INTL_DATA);
        (c.tz_data_gpa, c.tz_data_len) = slot0(KIND_TZ_DATA);
        (c.intl_canonical_gpa, c.intl_canonical_len) = slot0(KIND_INTL_CANONICAL);
        (c.compiler_cwasm_gpa, c.compiler_cwasm_len) = slot0(KIND_COMPILER_CWASM);

        // Output page, page tables, GDT/TSS/IDT, TLS and the Slot 1 PT pool.
        ptr::write_bytes(
            SLOT3_GPA as *mut u8,
            0,
            (STACK_GUARD_GPA - SLOT3_GPA) as usize,
        );
        build_page_tables(slot0_len, slot1_len, slot3_len);
        cpu_setup();

        let mut gdtr = [0u8; 10];
        gdtr[..2].copy_from_slice(&23u16.to_le_bytes());
        gdtr[2..].copy_from_slice(&GDT_GPA.to_le_bytes());
        // Never returns, so rax/rcx/rdx/r10 are free scratch registers.
        asm!(
            "mov cr3, rdi",
            "lgdt [rsi]",
            "push 0x08",
            "lea r10, [rip + 2f]",
            "push r10",
            "retfq",
            "2:",
            "mov eax, 0x10",
            "mov ds, ax",
            "mov es, ax",
            "mov ss, ax",
            "mov fs, ax",
            "mov gs, ax",
            "mov ecx, 0xc0000101",
            "mov eax, r8d",
            "xor edx, edx",
            "wrmsr",
            "mov rsp, r9",
            "xor ebp, ebp",
            "jmp _unikernel_start64",
            in("rdi") PML4_GPA,
            in("rsi") gdtr.as_ptr(),
            in("r8") TLS_GPA,
            in("r9") STACK_TOP_GPA,
            options(noreturn),
        );
    }
}

// ---------------------------------------------------------------------------
// UEFI `BOOTX64.EFI` stub
// ---------------------------------------------------------------------------
//
// `unikernel-vmm::bare_image::build_uefi_application` wraps this kernel's RO
// `PT_LOAD` (at RVA 0x1000), its `.data` and the `OFFSBM01` pack into a PE32+
// EFI application whose entry point is `_bm_efi_main`. The firmware loads that
// image at an arbitrary address; the RO segment is position-independent (PIC
// codegen, statically linked), so the code below runs correctly from the copy
// as long as it never touches `.data`/`.bss` (absolute addresses near
// `0x4020_0000`), formats nothing (vtables live in `.data`) and cannot panic.
// It therefore uses raw pointers and no `core::fmt`, and reaches code outside
// Rust (`_bm_efi_handoff`) and bulk copies through inline assembly: this
// target leaves ELF relocation relaxation off, so a call to an `extern` symbol
// is `call *GOT(%rip)`, whose slot lives in `.data` and is only valid at the
// linked addresses. (The panic paths LLVM emits the same way are unreachable
// unless an invariant breaks.)

const EFI_BOOT_BLOCK_MAGIC: [u8; 8] = *b"OFFSBMEF";
/// Image offset of `{ magic: [u8; 8], boot_block_rva: u32 }` in the DOS stub.
const EFI_DOS_STUB_MARKER: u64 = 0x40;
/// RVA of the RO segment copy in the PE image.
const EFI_RO_RVA: u64 = 0x1000;
const UEFI_INFO_MAGIC: u32 = 0x4f46_5549;
const UEFI_MAX_RANGES: usize = 320;
/// Scratch layout (zero-filled tail of the PE `.data` section).
const SCRATCH_INFO_OFF: u64 = 0x100;
const SCRATCH_MMAP_OFF: u64 = 0x2000;

type EfiStatus = usize;
type EfiHandle = *mut core::ffi::c_void;
const EFI_ERROR_BIT: usize = 1 << 63;
const EFI_LOAD_ERROR: EfiStatus = EFI_ERROR_BIT | 1;
const EFI_OUT_OF_RESOURCES: EfiStatus = EFI_ERROR_BIT | 9;
const EFI_ABORTED: EfiStatus = EFI_ERROR_BIT | 21;

/// Written by `bare_image.rs` at the start of the PE `.data` section.
#[repr(C)]
#[derive(Clone, Copy)]
struct EfiBootBlock {
    magic: [u8; 8],
    version: u32,
    block_len: u32,
    ro_rva: u32,
    ro_len: u32,
    rw_rva: u32,
    rw_len: u32,
    pack_rva: u32,
    pack_len: u32,
    scratch_rva: u32,
    scratch_len: u32,
    rw_dst: u64,
    /// Exclusive end of the region the kernel images occupy
    /// (`[1 MiB, danger_end)`); the running image must lie outside it.
    danger_end: u64,
}

/// Read by `_bm_efi_handoff` (offsets fixed in its assembly).
#[repr(C)]
struct EfiHandoff {
    gdtr: [u8; 16],
    ro_src: u32,
    ro_dst: u32,
    ro_len: u32,
    rw_src: u32,
    rw_dst: u32,
    rw_len: u32,
    info: u32,
    _pad: u32,
}

#[repr(C)]
struct BmUefiInfo {
    magic: u32,
    count: u32,
    pack_addr: u64,
    pack_len: u64,
    _pad: u64,
    ranges: [BmRange; UEFI_MAX_RANGES],
}

const _: () = assert!(
    SCRATCH_INFO_OFF as usize + core::mem::size_of::<BmUefiInfo>() <= SCRATCH_MMAP_OFF as usize
);

#[repr(C)]
struct EfiTableHeader {
    signature: u64,
    revision: u32,
    header_size: u32,
    crc32: u32,
    reserved: u32,
}

#[repr(C)]
struct EfiSimpleTextOutput {
    reset: usize,
    output_string: unsafe extern "efiapi" fn(*mut EfiSimpleTextOutput, *const u16) -> EfiStatus,
}

#[repr(C)]
struct EfiSystemTable {
    hdr: EfiTableHeader,
    firmware_vendor: *const u16,
    firmware_revision: u32,
    console_in_handle: EfiHandle,
    con_in: usize,
    console_out_handle: EfiHandle,
    con_out: *mut EfiSimpleTextOutput,
    standard_error_handle: EfiHandle,
    std_err: usize,
    runtime_services: usize,
    boot_services: *mut EfiBootServices,
}

#[repr(C)]
struct EfiBootServices {
    hdr: EfiTableHeader,
    raise_tpl: usize,
    restore_tpl: usize,
    allocate_pages: unsafe extern "efiapi" fn(u32, u32, usize, *mut u64) -> EfiStatus,
    free_pages: usize,
    get_memory_map: unsafe extern "efiapi" fn(
        *mut usize,
        *mut u8,
        *mut usize,
        *mut usize,
        *mut u32,
    ) -> EfiStatus,
    allocate_pool: usize,
    free_pool: usize,
    create_event: usize,
    set_timer: usize,
    wait_for_event: usize,
    signal_event: usize,
    close_event: usize,
    check_event: usize,
    install_protocol_interface: usize,
    reinstall_protocol_interface: usize,
    uninstall_protocol_interface: usize,
    handle_protocol: usize,
    reserved: usize,
    register_protocol_notify: usize,
    locate_handle: usize,
    locate_device_path: usize,
    install_configuration_table: usize,
    load_image: usize,
    start_image: usize,
    exit: usize,
    unload_image: usize,
    exit_boot_services: unsafe extern "efiapi" fn(EfiHandle, usize) -> EfiStatus,
}

const EFI_ALLOCATE_MAX_ADDRESS: u32 = 1;
const EFI_LOADER_CODE: u32 = 1;

/// ASCII -> NUL-terminated UCS-2 at compile time (lives in `.rodata`).
const fn ucs2<const N: usize>(s: &str) -> [u16; N] {
    let b = s.as_bytes();
    let mut out = [0u16; N];
    let mut i = 0;
    while i < b.len() && i + 1 < N {
        out[i] = b[i] as u16;
        i += 1;
    }
    out
}

static EFI_MSG_BANNER: [u16; 64] = ucs2("offscript: OFFSBM01 -> ExitBootServices -> Ring 0\r\n");
static EFI_MSG_BAD_IMAGE: [u16; 48] = ucs2("offscript: malformed BOOTX64.EFI image\r\n");
static EFI_MSG_NO_ROOM: [u16; 64] =
    ucs2("offscript: no memory below 4 GiB outside 1 MiB..boot window\r\n");
static EFI_MSG_MMAP: [u16; 48] = ucs2("offscript: GetMemoryMap failed\r\n");

#[inline(always)]
fn efi_error(s: EfiStatus) -> bool {
    (s & EFI_ERROR_BIT) != 0
}

unsafe fn efi_print(st: *mut EfiSystemTable, msg: &[u16]) {
    unsafe {
        let out = (*st).con_out;
        if !out.is_null() {
            ((*out).output_string)(out, msg.as_ptr());
        }
    }
}

/// Runtime address of the RO segment copy (RIP-relative, valid in any copy).
#[inline(always)]
fn ro_runtime_base() -> u64 {
    let addr: u64;
    unsafe {
        asm!("lea {}, [rip + __unikernel_ro_start]", out(reg) addr, options(nomem, nostack, preserves_flags))
    };
    addr
}

#[inline(always)]
fn gdt_runtime_base() -> u64 {
    let addr: u64;
    unsafe {
        asm!("lea {}, [rip + bm_gdt]", out(reg) addr, options(nomem, nostack, preserves_flags))
    };
    addr
}

/// `rep movsb` (no call, so no GOT slot).
#[inline(always)]
unsafe fn efi_copy(dst: u64, src: u64, len: u64) {
    unsafe {
        asm!(
            "rep movsb",
            inout("rdi") dst => _,
            inout("rsi") src => _,
            inout("rcx") len => _,
            options(nostack, preserves_flags),
        );
    }
}

/// PE entry point (`AddressOfEntryPoint`), MS x64 ABI.
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.bm_efi_main")]
unsafe extern "efiapi" fn _bm_efi_main(image: EfiHandle, st: *mut EfiSystemTable) -> EfiStatus {
    unsafe {
        let base = ro_runtime_base().wrapping_sub(EFI_RO_RVA);
        if ptr::read_unaligned(base as *const u16) != 0x5a4d
            || ptr::read_unaligned((base + EFI_DOS_STUB_MARKER) as *const [u8; 8])
                != EFI_BOOT_BLOCK_MAGIC
        {
            efi_print(st, &EFI_MSG_BAD_IMAGE);
            return EFI_LOAD_ERROR;
        }
        let block_rva = u64::from(rd32(base + EFI_DOS_STUB_MARKER + 8));
        let pe = base + u64::from(rd32(base + 0x3c));
        let image_size = u64::from(rd32(pe + 24 + 56));
        let block = ptr::read_unaligned((base + block_rva) as *const EfiBootBlock);
        if block.magic != EFI_BOOT_BLOCK_MAGIC {
            efi_print(st, &EFI_MSG_BAD_IMAGE);
            return EFI_LOAD_ERROR;
        }
        let image_end = base.wrapping_add(image_size);
        let stage2_here = efi_stage2
            as extern "C" fn(EfiHandle, *mut EfiSystemTable, u64) -> EfiStatus
            as usize as u64;
        if !overlaps(base, image_end, 0x10_0000, block.danger_end) && image_end <= (1 << 32) {
            return efi_stage2(image, st, base);
        }
        // Firmware placed us inside the boot window (or above 4 GiB): copy the
        // whole image to LoaderCode pages below 4 GiB and continue there.
        let bs = (*st).boot_services;
        let mut addr: u64 = 0xffff_ffff;
        let pages = (image_size as usize).div_ceil(4096);
        let status =
            ((*bs).allocate_pages)(EFI_ALLOCATE_MAX_ADDRESS, EFI_LOADER_CODE, pages, &mut addr);
        if efi_error(status)
            || overlaps(
                addr,
                addr.wrapping_add(image_size),
                0x10_0000,
                block.danger_end,
            )
        {
            efi_print(st, &EFI_MSG_NO_ROOM);
            return EFI_OUT_OF_RESOURCES;
        }
        efi_copy(addr, base, image_size);
        let stage2: extern "C" fn(EfiHandle, *mut EfiSystemTable, u64) -> EfiStatus =
            core::mem::transmute(stage2_here.wrapping_sub(base).wrapping_add(addr) as usize);
        stage2(image, st, addr)
    }
}

/// UEFI class of a memory descriptor type after `ExitBootServices`.
fn efi_class(ty: u32) -> u64 {
    match ty {
        // LoaderCode/Data, BootServicesCode/Data, Conventional.
        1 | 2 | 3 | 4 | 7 => RAM_USABLE,
        // ACPI reclaim / NVS.
        9 | 10 => RAM_FIRMWARE,
        _ => 0,
    }
}

#[inline(never)]
extern "C" fn efi_stage2(image: EfiHandle, st: *mut EfiSystemTable, base: u64) -> EfiStatus {
    unsafe {
        let block_rva = u64::from(rd32(base + EFI_DOS_STUB_MARKER + 8));
        let block = ptr::read_unaligned((base + block_rva) as *const EfiBootBlock);
        let scratch = base + u64::from(block.scratch_rva);
        let handoff = scratch as *mut EfiHandoff;
        let info = (scratch + SCRATCH_INFO_OFF) as *mut BmUefiInfo;
        let mmap = (scratch + SCRATCH_MMAP_OFF) as *mut u8;
        let mmap_cap = u64::from(block.scratch_len).wrapping_sub(SCRATCH_MMAP_OFF) as usize;
        efi_print(st, &EFI_MSG_BANNER);

        let bs = (*st).boot_services;
        let mut map_size = 0usize;
        let mut desc_size = 0usize;
        let mut exited = false;
        for _ in 0..8 {
            map_size = mmap_cap;
            let mut key = 0usize;
            let mut version = 0u32;
            let status =
                ((*bs).get_memory_map)(&mut map_size, mmap, &mut key, &mut desc_size, &mut version);
            if efi_error(status) || desc_size < 40 {
                efi_print(st, &EFI_MSG_MMAP);
                return status | EFI_ERROR_BIT;
            }
            if !efi_error(((*bs).exit_boot_services)(image, key)) {
                exited = true;
                break;
            }
        }
        if !exited {
            return EFI_ABORTED;
        }
        asm!("cli", options(nomem, nostack));

        // Coalesced RAM ranges (descriptors are sorted by address in practice).
        let mut count = 0usize;
        let mut off = 0usize;
        while off + desc_size <= map_size && count < UEFI_MAX_RANGES {
            let d = mmap.add(off);
            off += desc_size;
            let class = efi_class(ptr::read_unaligned(d as *const u32));
            if class == 0 {
                continue;
            }
            let start = ptr::read_unaligned(d.add(8) as *const u64);
            let end =
                start.wrapping_add(ptr::read_unaligned(d.add(24) as *const u64).wrapping_mul(4096));
            let ranges = &raw mut (*info).ranges;
            if count > 0 {
                let prev = (ranges as *mut BmRange).add(count - 1);
                if (*prev).end == start && (*prev).class == class {
                    (*prev).end = end;
                    continue;
                }
            }
            ptr::write(
                (ranges as *mut BmRange).add(count),
                BmRange { start, end, class },
            );
            count += 1;
        }
        (*info).magic = UEFI_INFO_MAGIC;
        (*info).count = count as u32;
        (*info).pack_addr = base + u64::from(block.pack_rva);
        (*info).pack_len = u64::from(block.pack_len);

        let gdt = gdt_runtime_base();
        let gdtr = &raw mut (*handoff).gdtr as *mut u8;
        ptr::write_unaligned(gdtr as *mut u16, 31);
        ptr::write_unaligned(gdtr.add(2) as *mut u64, gdt);
        (*handoff).ro_src = (base + u64::from(block.ro_rva)) as u32;
        (*handoff).ro_dst = SLOT0_GPA as u32;
        (*handoff).ro_len = block.ro_len;
        (*handoff).rw_src = (base + u64::from(block.rw_rva)) as u32;
        (*handoff).rw_dst = block.rw_dst as u32;
        (*handoff).rw_len = block.rw_len;
        (*handoff).info = info as u64 as u32;
        // Direct `jmp rel32` (see the module note on GOT calls).
        asm!("jmp _bm_efi_handoff", in("rdi") handoff, options(noreturn));
    }
}

/// Sleep until `target_tsc` on bare metal / Ring 0 (`PlatformCallbacks::sleep_until_tsc`).
///
/// Interrupts stay masked and no timer vector is armed in the IDT, so `HLT`
/// could never wake: waits use `PAUSE` only. Short waits (< 50 µs) re-read the
/// TSC after every `PAUSE`; longer bare-metal waits run bursts of
/// [`PAUSE_BURST`] `PAUSE`s (~5-40 µs depending on the core's `PAUSE` latency)
/// between TSC reads, switching to single `PAUSE`s for the final 50 µs so the
/// overshoot stays below one burst. Under `unikernel-vmm` the host serves
/// timer waits (`HOST_OP_TIMER_WAIT` / `HC_YIELD_ASYNC`), so this only runs
/// for sub-50 µs residuals or hosts without that op.
pub fn sleep_until_tsc(target_tsc: u64) {
    const PAUSE_BURST: u32 = 256;
    let now = rdtsc();
    if now >= target_tsc {
        return;
    }
    let khz = unsafe { ptr::read_volatile(&raw const (*control_page_ptr()).tsc_khz) }.max(1);
    let short = khz / 20; // 50 µs of TSC cycles.
    if !active() || target_tsc - now <= short {
        while rdtsc() < target_tsc {
            core::hint::spin_loop();
        }
        return;
    }
    loop {
        let now = rdtsc();
        if now >= target_tsc {
            return;
        }
        let burst = if target_tsc - now > short { PAUSE_BURST } else { 1 };
        for _ in 0..burst {
            core::hint::spin_loop();
        }
    }
}
