//! Ring-0 x86-64 GDT/TSS/IST + IDT setup and hardware exception dispatch.
//!
//! Packs the extended GDT (40 B), 64-bit TSS (104 B), and 32-entry IDT (512 B)
//! into the existing `GDT_GPA` page (`0x4000_6000`) for 0 extra dirty pages.
//!
//! - `#PF` (vector 14) runs on `IST1` (16 KiB) so even a hardware stack guard
//!   fault on `STACK_GUARD_GPA` is caught cleanly without double-faulting.
//!   Non-present faults inside accessible lazy VMAs commit a single 4 KiB
//!   Slot 3 frame and resume via `iretq`; all other `#PF`s forward directly to
//!   Wasmtime's `wasmtime_trap_handler_t` with 0 `VMEXIT`s.
//! - `#DE` (vector 0) and `#UD` (vector 6) forward directly to Wasmtime's
//!   `wasmtime_trap_handler_t` on the current stack (so any nested `#PF` can
//!   still switch cleanly to `IST1`) with 0 `VMEXIT`s.
//! - `#DF` (vector 8) runs on `IST2` (4 KiB) as a structured panic safety net.
//!
//! Under `/dev/offscript-ring` (`FLAG_CPL3_RING`) none of this is loaded: the
//! module vectors the same faults to `crate::ring`'s CPL3 entry.

use core::arch::{asm, global_asm};
use core::fmt::Write as _;
use core::sync::atomic::{AtomicU64, Ordering};
use offscript_unikernel_abi::{
    GDT_GPA, GDT_KERNEL_CS, HC_PANIC, STATUS_PANIC,
};

const GDT_TSS_SEL: u16 = 0x18;
const TSS_GPA: u64 = GDT_GPA + 0x100;
const IDT_GPA: u64 = GDT_GPA + 0x200;
const IDT_ENTRIES: usize = 32;

const IST1_SIZE: usize = 16 * 1024;
const IST2_SIZE: usize = 4 * 1024;

#[repr(C, align(16))]
struct IstStack<const N: usize>([u8; N]);

static mut IST1_STACK: IstStack<IST1_SIZE> = IstStack([0; IST1_SIZE]);
static mut IST2_STACK: IstStack<IST2_SIZE> = IstStack([0; IST2_SIZE]);

/// Counter of hardware traps forwarded to Wasmtime (for telemetry/debugging).
static WASM_TRAP_COUNT: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn wasm_trap_count() -> u64 {
    WASM_TRAP_COUNT.load(Ordering::Relaxed)
}

/// Count a hardware trap forwarded to Wasmtime from the CPL3 ring fault path.
#[inline]
pub(crate) fn count_wasm_trap() {
    WASM_TRAP_COUNT.fetch_add(1, Ordering::Relaxed);
}

#[repr(C, packed)]
struct DescriptorTablePointer {
    limit: u16,
    base: u64,
}

#[repr(C, packed)]
struct Tss64 {
    reserved0: u32,
    rsp: [u64; 3],
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iomap_base: u16,
}

const _: () = assert!(core::mem::size_of::<Tss64>() == 104);

#[repr(C)]
#[derive(Copy, Clone)]
struct IdtEntry {
    offset_lo: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_hi: u32,
    zero: u32,
}

const _: () = assert!(core::mem::size_of::<IdtEntry>() == 16);

impl IdtEntry {
    fn new(handler: u64, ist: u8) -> Self {
        Self {
            offset_lo: (handler & 0xffff) as u16,
            selector: GDT_KERNEL_CS,
            ist: ist & 0x7,
            type_attr: 0x8e, // Present, DPL=0, 64-bit Interrupt Gate
            offset_mid: ((handler >> 16) & 0xffff) as u16,
            offset_hi: (handler >> 32) as u32,
            zero: 0,
        }
    }
}

/// CPU + GPR snapshot pushed by `isr_common` (176 bytes, 16-byte aligned).
#[repr(C)]
pub struct ExceptionFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rax: u64,
    pub vector: u64,
    pub error_code: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

global_asm!(
    ".section .text.idt,\"ax\",@progbits",
    ".macro ISR_NOERR vec",
    ".align 16",
    "isr_stub_\\vec:",
    "    push 0",
    "    push \\vec",
    "    jmp isr_common",
    ".endm",
    ".macro ISR_ERR vec",
    ".align 16",
    "isr_stub_\\vec:",
    "    push \\vec",
    "    jmp isr_common",
    ".endm",
    "ISR_NOERR 0",
    "ISR_NOERR 1",
    "ISR_NOERR 2",
    "ISR_NOERR 3",
    "ISR_NOERR 4",
    "ISR_NOERR 5",
    "ISR_NOERR 6",
    "ISR_NOERR 7",
    "ISR_ERR   8",
    "ISR_NOERR 9",
    "ISR_ERR   10",
    "ISR_ERR   11",
    "ISR_ERR   12",
    "ISR_ERR   13",
    "ISR_ERR   14",
    "ISR_NOERR 15",
    "ISR_NOERR 16",
    "ISR_ERR   17",
    "ISR_NOERR 18",
    "ISR_NOERR 19",
    "ISR_NOERR 20",
    "ISR_ERR   21",
    "ISR_NOERR 22",
    "ISR_NOERR 23",
    "ISR_NOERR 24",
    "ISR_NOERR 25",
    "ISR_NOERR 26",
    "ISR_NOERR 27",
    "ISR_NOERR 28",
    "ISR_ERR   29",
    "ISR_ERR   30",
    "ISR_NOERR 31",
    ".align 16",
    "isr_common:",
    "    push rax",
    "    push rcx",
    "    push rdx",
    "    push rbx",
    "    push rbp",
    "    push rsi",
    "    push rdi",
    "    push r8",
    "    push r9",
    "    push r10",
    "    push r11",
    "    push r12",
    "    push r13",
    "    push r14",
    "    push r15",
    "    mov rdi, rsp",
    "    sub rsp, 256",
    "    movaps [rsp +   0], xmm0",
    "    movaps [rsp +  16], xmm1",
    "    movaps [rsp +  32], xmm2",
    "    movaps [rsp +  48], xmm3",
    "    movaps [rsp +  64], xmm4",
    "    movaps [rsp +  80], xmm5",
    "    movaps [rsp +  96], xmm6",
    "    movaps [rsp + 112], xmm7",
    "    movaps [rsp + 128], xmm8",
    "    movaps [rsp + 144], xmm9",
    "    movaps [rsp + 160], xmm10",
    "    movaps [rsp + 176], xmm11",
    "    movaps [rsp + 192], xmm12",
    "    movaps [rsp + 208], xmm13",
    "    movaps [rsp + 224], xmm14",
    "    movaps [rsp + 240], xmm15",
    "    cld",
    "    call {dispatch}",
    "    movaps xmm0,  [rsp +   0]",
    "    movaps xmm1,  [rsp +  16]",
    "    movaps xmm2,  [rsp +  32]",
    "    movaps xmm3,  [rsp +  48]",
    "    movaps xmm4,  [rsp +  64]",
    "    movaps xmm5,  [rsp +  80]",
    "    movaps xmm6,  [rsp +  96]",
    "    movaps xmm7,  [rsp + 112]",
    "    movaps xmm8,  [rsp + 128]",
    "    movaps xmm9,  [rsp + 144]",
    "    movaps xmm10, [rsp + 160]",
    "    movaps xmm11, [rsp + 176]",
    "    movaps xmm12, [rsp + 192]",
    "    movaps xmm13, [rsp + 208]",
    "    movaps xmm14, [rsp + 224]",
    "    movaps xmm15, [rsp + 240]",
    "    add rsp, 256",
    "    pop r15",
    "    pop r14",
    "    pop r13",
    "    pop r12",
    "    pop r11",
    "    pop r10",
    "    pop r9",
    "    pop r8",
    "    pop rdi",
    "    pop rsi",
    "    pop rbp",
    "    pop rbx",
    "    pop rdx",
    "    pop rcx",
    "    pop rax",
    "    add rsp, 16",
    "    iretq",
    ".section .rodata",
    ".align 8",
    ".global UNIKERNEL_ISR_STUBS",
    "UNIKERNEL_ISR_STUBS:",
    "    .quad isr_stub_0",
    "    .quad isr_stub_1",
    "    .quad isr_stub_2",
    "    .quad isr_stub_3",
    "    .quad isr_stub_4",
    "    .quad isr_stub_5",
    "    .quad isr_stub_6",
    "    .quad isr_stub_7",
    "    .quad isr_stub_8",
    "    .quad isr_stub_9",
    "    .quad isr_stub_10",
    "    .quad isr_stub_11",
    "    .quad isr_stub_12",
    "    .quad isr_stub_13",
    "    .quad isr_stub_14",
    "    .quad isr_stub_15",
    "    .quad isr_stub_16",
    "    .quad isr_stub_17",
    "    .quad isr_stub_18",
    "    .quad isr_stub_19",
    "    .quad isr_stub_20",
    "    .quad isr_stub_21",
    "    .quad isr_stub_22",
    "    .quad isr_stub_23",
    "    .quad isr_stub_24",
    "    .quad isr_stub_25",
    "    .quad isr_stub_26",
    "    .quad isr_stub_27",
    "    .quad isr_stub_28",
    "    .quad isr_stub_29",
    "    .quad isr_stub_30",
    "    .quad isr_stub_31",
    dispatch = sym exception_dispatch,
);

unsafe extern "C" {
    static UNIKERNEL_ISR_STUBS: [u64; IDT_ENTRIES];
}

/// Install the 64-bit TSS (with `IST1`/`IST2`) and 32-entry Ring-0 IDT, or,
/// at CPL3 under `/dev/offscript-ring` (`FLAG_CPL3_RING`), where `lgdt`,
/// `ltr` and `lidt` are privileged and the module delivers faults itself,
/// register the CPL3 fault entry instead (`crate::ring`).
pub fn init() {
    if crate::ring::active() {
        crate::ring::install_fault_handler();
    } else {
        init_ring0();
    }
}

/// The Ring-0 half of [`init`] (also used when an `L0` snapshot taken on the
/// ring module wakes on KVM).
pub(crate) fn init_ring0() {
    unsafe {
        let gdt = GDT_GPA as *mut u64;
        // Preserve existing entries [0..3], append 16-byte 64-bit TSS descriptor at 0x18.
        let tss_base = TSS_GPA;
        let tss_limit = (core::mem::size_of::<Tss64>() - 1) as u64;
        let tss_low = (tss_limit & 0xffff)
            | ((tss_base & 0xffff) << 16)
            | (((tss_base >> 16) & 0xff) << 32)
            | (0x89u64 << 40)
            | (((tss_limit >> 16) & 0xf) << 48)
            | (((tss_base >> 24) & 0xff) << 56);
        let tss_high = tss_base >> 32;
        core::ptr::write_volatile(gdt.add(3), tss_low);
        core::ptr::write_volatile(gdt.add(4), tss_high);

        let ist1_top = (&raw mut IST1_STACK as u64) + (IST1_SIZE as u64);
        let ist2_top = (&raw mut IST2_STACK as u64) + (IST2_SIZE as u64);
        let tss = TSS_GPA as *mut Tss64;
        core::ptr::write_bytes(tss, 0, 1);
        core::ptr::write_unaligned(
            core::ptr::addr_of_mut!((*tss).ist),
            [ist1_top, ist2_top, 0, 0, 0, 0, 0],
        );
        core::ptr::write_unaligned(
            core::ptr::addr_of_mut!((*tss).iomap_base),
            core::mem::size_of::<Tss64>() as u16,
        );

        let gdtr = DescriptorTablePointer {
            limit: (5 * 8 - 1) as u16,
            base: GDT_GPA,
        };
        asm!("lgdt [{}]", in(reg) &gdtr, options(readonly, nostack, preserves_flags));
        asm!("ltr ax", in("ax") GDT_TSS_SEL, options(nostack, preserves_flags));

        let idt = IDT_GPA as *mut IdtEntry;
        for vec in 0..IDT_ENTRIES {
            let ist = match vec {
                14 => 1, // #PF -> IST1
                8 => 2,  // #DF -> IST2
                _ => 0,  // #DE, #UD, etc. -> current stack
            };
            core::ptr::write_volatile(idt.add(vec), IdtEntry::new(UNIKERNEL_ISR_STUBS[vec], ist));
        }

        let idtr = DescriptorTablePointer {
            limit: (IDT_ENTRIES * core::mem::size_of::<IdtEntry>() - 1) as u16,
            base: IDT_GPA,
        };
        asm!("lidt [{}]", in(reg) &idtr, options(readonly, nostack, preserves_flags));
    }
}

extern "C" fn exception_dispatch(frame: &ExceptionFrame) {
    match frame.vector {
        14 => {
            let cr2: u64;
            unsafe {
                asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags));
            }
            // Fast path: demand-commit lazy accessible virtual pages in `LAZY_VMA_MIN..`.
            if crate::vm_traps::try_demand_commit(cr2, frame.error_code) {
                return;
            }
            // Otherwise, forward to Wasmtime's hardware trap handler (e.g. linear-memory
            // guard `#PF` or stack guard `#PF`). On a recognized Wasm trap this never returns.
            WASM_TRAP_COUNT.fetch_add(1, Ordering::Relaxed);
            crate::vm_traps::dispatch_wasm_trap(
                frame.rip as usize,
                frame.rbp as usize,
                true,
                cr2 as usize,
            );
            fatal_exception(frame, cr2);
        }
        0 | 6 => {
            // `#DE` (integer divide by zero / overflow) or `#UD` (`ud2` Wasm trap / stack limit).
            WASM_TRAP_COUNT.fetch_add(1, Ordering::Relaxed);
            crate::vm_traps::dispatch_wasm_trap(
                frame.rip as usize,
                frame.rbp as usize,
                false,
                0,
            );
            fatal_exception(frame, 0);
        }
        _ => fatal_exception(frame, 0),
    }
}

fn fatal_exception(frame: &ExceptionFrame, cr2: u64) -> ! {
    let _ = writeln!(
        crate::ConsoleWriter,
        "unhandled Ring-0 exception vec={} err={:#x} rip={:#x} rsp={:#x} rbp={:#x} cr2={:#x}",
        frame.vector, frame.error_code, frame.rip, frame.rsp, frame.rbp, cr2,
    );
    let out = crate::output_page_mut();
    out.status = STATUS_PANIC;
    crate::hypercall(HC_PANIC, out.console_len);
    loop {
        unsafe { asm!("cli; hlt", options(nomem, nostack)) };
    }
}
