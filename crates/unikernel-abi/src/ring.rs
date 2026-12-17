//! `/dev/offscript-ring` ABI: run the unmodified unikernel ELF at CPL3 under
//! the `offscript_ring.ko` Linux module instead of KVM (no `VMRUN`/`VMLAUNCH`).
//!
//! Every type here is `#[repr(C)]` and byte-identical to `offscript_ring.h`;
//! the size and offset assertions below keep C and Rust from drifting. The
//! ioctl numbers are the Linux x86-64 `_IO`/`_IOW`/`_IOWR` encodings (they
//! embed the argument size, so a size change also changes the number).
//!
//! The guest runs the same binary on KVM, the ring module and bare metal; it
//! takes the ring paths only while [`crate::FLAG_CPL3_RING`] is set in
//! `ControlPage::flags`:
//!
//! - hypercalls are `syscall` with `eax = RING_SYSCALL_HYPERCALL` instead of
//!   `out dx, eax`, and leave `OFFSCRIPT_RING_RUN` with
//!   [`OFFSCRIPT_RING_EXIT_HYPERCALL`];
//! - the guest keeps writing its page tables at `PML4_GPA` (ordinary RW user
//!   memory in Slot 3); they are the validated `gva -> gpa` specification the
//!   module mirrors into its own kernel-owned `CR3`. `invlpg` becomes
//!   [`RING_SYSCALL_INVLPG`], which re-syncs the range;
//! - there is no guest IDT: the module vectors `#PF` (not yet mirrored, guard
//!   pages, protection faults), `#UD` and `#DE` to the CPL3 handler registered
//!   with [`RING_SYSCALL_SET_FAULT_HANDLER`], which pushes a
//!   [`RingFaultFrame`] and resumes with [`RING_SYSCALL_FAULT_RETURN`].
//!
//! Template slots and the dirty log ([`OFFSCRIPT_RING_SET_SLOT_TEMPLATE`],
//! [`OFFSCRIPT_RING_RESET_DIRTY`], [`OFFSCRIPT_RING_GET_DIRTY_LOG`]) were added
//! within ABI version 1; a module without them fails them with `ENOTTY`, and
//! callers fall back to `INVAL_RANGE` resets.
//!
//! - Every writable slot keeps a dirty bitmap, one bit per 4 KiB page (bit `p`
//!   is bit `p % 8` of byte `p / 8`, which on x86-64 is also bit `p % 64` of
//!   `u64` word `p / 64`, as KVM's dirty log). Without a template a page is
//!   logged when the tenant maps it writable (a superset of the pages it
//!   writes).
//! - A template ([`RingSlotTemplate`]) is a `PROT_READ`, `MAP_SHARED` mapping
//!   (the L1 snapshot memfd) attached to a writable, private slot
//!   (`MAP_PRIVATE` of the template file, or `MAP_ANONYMOUS`). The tenant
//!   sees page `p` as the slot's own page if the VMM already holds it as
//!   private anonymous memory when the tenant first touches it (after
//!   attach, [`OFFSCRIPT_RING_RESET_RECLAIM`] or `INVAL_RANGE`), logged
//!   dirty; otherwise as the template page (zeros past `template_size`),
//!   mapped read-only and shared by every VM, until its first write copies it
//!   into the slot's page and logs it. Only tenant (and module) writes are
//!   logged. Host writes to a page the tenant has not written since the last
//!   reset still need `INVAL_RANGE`.
//! - [`OFFSCRIPT_RING_RESET_DIRTY`] with flags 0 restores every dirty page in
//!   place from the template and write-protects it; the private pages stay
//!   pinned and mapped. [`OFFSCRIPT_RING_RESET_RECLAIM`] drops every cached
//!   page of the slot instead; the VMM then `MADV_DONTNEED`s the slot so it
//!   reads as the template again. In mode B a reset that changes a guest
//!   page-table page the tenant wrote also drops every shadow leaf.
//! - A template slot shares no memory with another slot (`EEXIST` on attach
//!   and on a later overlapping `SET_MEM_SLOT`). `SET_MEM_SLOT` on the slot
//!   itself detaches its template; `INVAL_RANGE` keeps the dirty bits.

// ---------------------------------------------------------------------------
// Version and ioctls
// ---------------------------------------------------------------------------

/// `OFFSCRIPT_RING_IOC_MAGIC`.
pub const OFFSCRIPT_RING_IOC_MAGIC: u32 = 0xAF;
/// `OFFSCRIPT_RING_ABI_VERSION`, returned by [`OFFSCRIPT_RING_GET_API_VERSION`].
pub const OFFSCRIPT_RING_ABI_VERSION: u32 = 1;

const IOC_NRSHIFT: u32 = 0;
const IOC_TYPESHIFT: u32 = 8;
const IOC_SIZESHIFT: u32 = 16;
const IOC_DIRSHIFT: u32 = 30;
const IOC_NONE: u32 = 0;
const IOC_WRITE: u32 = 1;
const IOC_READ: u32 = 2;

const fn ioc(dir: u32, nr: u32, size: usize) -> u32 {
    (dir << IOC_DIRSHIFT)
        | (OFFSCRIPT_RING_IOC_MAGIC << IOC_TYPESHIFT)
        | (nr << IOC_NRSHIFT)
        | ((size as u32) << IOC_SIZESHIFT)
}

/// `_IO(0xAF, 0x00)`: returns [`OFFSCRIPT_RING_ABI_VERSION`].
pub const OFFSCRIPT_RING_GET_API_VERSION: u32 = ioc(IOC_NONE, 0x00, 0);
/// `_IOW(0xAF, 0x01, struct offscript_ring_mem_slot)`.
pub const OFFSCRIPT_RING_SET_MEM_SLOT: u32 =
    ioc(IOC_WRITE, 0x01, core::mem::size_of::<RingMemSlot>());
/// `_IOW(0xAF, 0x02, uint64_t)`: the guest `PML4_GPA` the module mirrors.
pub const OFFSCRIPT_RING_SET_GUEST_PML4: u32 = ioc(IOC_WRITE, 0x02, core::mem::size_of::<u64>());
/// `_IOW(0xAF, 0x03, struct offscript_ring_inval_range)`.
pub const OFFSCRIPT_RING_INVAL_RANGE: u32 =
    ioc(IOC_WRITE, 0x03, core::mem::size_of::<RingInvalRange>());
/// `_IOWR(0xAF, 0x04, struct offscript_ring_run)`.
pub const OFFSCRIPT_RING_RUN: u32 =
    ioc(IOC_READ | IOC_WRITE, 0x04, core::mem::size_of::<RingRun>());
/// `_IO(0xAF, 0x05)`: run on the `mmap`ed [`RingRun`] page (offset 0, 4096
/// bytes, `MAP_SHARED`) with no user copies; the argument is ignored.
pub const OFFSCRIPT_RING_RUN_MMAP: u32 = ioc(IOC_NONE, 0x05, 0);

/// `_IOW(0xAF, 0x06, struct offscript_ring_slot_template)`: attach or detach
/// a slot's template.
pub const OFFSCRIPT_RING_SET_SLOT_TEMPLATE: u32 =
    ioc(IOC_WRITE, 0x06, core::mem::size_of::<RingSlotTemplate>());
/// `_IOWR(0xAF, 0x07, struct offscript_ring_reset_dirty)`: restore (or
/// reclaim) a template slot's dirty pages.
pub const OFFSCRIPT_RING_RESET_DIRTY: u32 =
    ioc(IOC_READ | IOC_WRITE, 0x07, core::mem::size_of::<RingResetDirty>());
/// `_IOWR(0xAF, 0x08, struct offscript_ring_dirty_log)`: copy out (and
/// optionally clear) a writable slot's dirty bitmap.
pub const OFFSCRIPT_RING_GET_DIRTY_LOG: u32 =
    ioc(IOC_READ | IOC_WRITE, 0x08, core::mem::size_of::<RingDirtyLog>());

/// Length of the `mmap`able run page.
pub const OFFSCRIPT_RING_RUN_MMAP_LEN: usize = 4096;

const _: () = assert!(OFFSCRIPT_RING_GET_API_VERSION == 0x0000_AF00);
const _: () = assert!(OFFSCRIPT_RING_SET_MEM_SLOT == 0x4020_AF01);
const _: () = assert!(OFFSCRIPT_RING_SET_GUEST_PML4 == 0x4008_AF02);
const _: () = assert!(OFFSCRIPT_RING_INVAL_RANGE == 0x4010_AF03);
const _: () = assert!(OFFSCRIPT_RING_RUN == 0xC0F0_AF04);
const _: () = assert!(OFFSCRIPT_RING_RUN_MMAP == 0x0000_AF05);
const _: () = assert!(OFFSCRIPT_RING_SET_SLOT_TEMPLATE == 0x4018_AF06);
const _: () = assert!(OFFSCRIPT_RING_RESET_DIRTY == 0xC010_AF07);
const _: () = assert!(OFFSCRIPT_RING_GET_DIRTY_LOG == 0xC018_AF08);

// ---------------------------------------------------------------------------
// Memory slots and exits
// ---------------------------------------------------------------------------

/// [`RingMemSlot::flags`]: the guest cannot write the slot.
pub const OFFSCRIPT_RING_MEM_READONLY: u32 = 1 << 0;
/// [`RingMemSlot::flags`]: the guest may execute from the slot (otherwise NX).
pub const OFFSCRIPT_RING_MEM_EXECUTABLE: u32 = 1 << 1;
pub const OFFSCRIPT_RING_MAX_SLOTS: u32 = 8;

pub const OFFSCRIPT_RING_EXIT_NONE: u32 = 0;
/// `syscall` with [`RING_SYSCALL_HYPERCALL`]: `hypercall_port` / `hypercall_arg`.
pub const OFFSCRIPT_RING_EXIT_HYPERCALL: u32 = 1;
pub const OFFSCRIPT_RING_EXIT_HLT: u32 = 2;
/// A fault the module could not vector to the CPL3 handler (none registered,
/// or a fault inside the handler): `exception_vector`, `fault_addr`.
pub const OFFSCRIPT_RING_EXIT_FAULT: u32 = 3;
pub const OFFSCRIPT_RING_EXIT_EXCEPTION: u32 = 4;
/// A host signal or `immediate_exit`: run again to continue.
pub const OFFSCRIPT_RING_EXIT_INTR: u32 = 5;

// ---------------------------------------------------------------------------
// In-guest CPL3 `syscall` numbers
// (EAX/RAX = nr, RDI = arg0, RSI = arg1, RDX = arg2; clobbers RCX, R11)
// ---------------------------------------------------------------------------

/// RDI = `u16` opcode (`HC_*`), RSI = `u32` argument: exits `OFFSCRIPT_RING_RUN`
/// with [`OFFSCRIPT_RING_EXIT_HYPERCALL`].
pub const RING_SYSCALL_HYPERCALL: u32 = 0x0000;
/// RDI = start GVA, RSI = page count: re-sync the module's page tables from
/// the guest's `PML4_GPA` tables over the range and flush the TLB (stays in
/// the kernel).
pub const RING_SYSCALL_INVLPG: u32 = 0x0001;
/// RDI = CPL3 fault entry RIP (stays in the kernel).
pub const RING_SYSCALL_SET_FAULT_HANDLER: u32 = 0x0002;
/// RDI = `*const RingFaultFrame`, RSI = GVA to sync first or 0: restores all 16
/// GPRs, RFLAGS, RSP and RIP from the frame (`IRETQ`).
pub const RING_SYSCALL_FAULT_RETURN: u32 = 0x0003;

/// `struct offscript_ring_mem_slot`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RingMemSlot {
    pub slot: u32,
    pub flags: u32,
    pub guest_phys_addr: u64,
    pub memory_size: u64,
    pub userspace_addr: u64,
}

/// `struct offscript_ring_inval_range`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RingInvalRange {
    pub guest_virt_addr: u64,
    /// Bytes, or [`RING_INVAL_ALL`].
    pub size: u64,
}

/// [`RingInvalRange::size`]: drop every leaf tenant mapping (a whole Slot 3
/// CoW reset re-faults lazily from the new backing).
pub const RING_INVAL_ALL: u64 = !0;

/// [`RingSlotTemplate::flags`]: attach the template (0 detaches it).
pub const OFFSCRIPT_RING_TEMPLATE_ENABLE: u32 = 1 << 0;
/// [`RingResetDirty::flags`]: unpin and drop the slot's cached pages instead
/// of restoring them in place.
pub const OFFSCRIPT_RING_RESET_RECLAIM: u32 = 1 << 0;
/// [`RingDirtyLog::flags`]: clear the log (and write-protect the logged
/// pages again) after copying it out.
pub const OFFSCRIPT_RING_DIRTY_CLEAR: u32 = 1 << 0;

/// `struct offscript_ring_slot_template`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RingSlotTemplate {
    pub slot: u32,
    /// [`OFFSCRIPT_RING_TEMPLATE_ENABLE`], or 0 to detach the template.
    pub flags: u32,
    /// `PROT_READ`, `MAP_SHARED` mapping of the L0/L1 template memfd.
    pub template_userspace_addr: u64,
    /// Bytes covered by the template: a multiple of 4096, at most the slot
    /// size. The rest of the slot reads as zeros.
    pub template_size: u64,
}

/// `struct offscript_ring_reset_dirty`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RingResetDirty {
    pub slot: u32,
    /// 0 (restore in place) or [`OFFSCRIPT_RING_RESET_RECLAIM`].
    pub flags: u32,
    /// Out: dirty 4 KiB pages restored or reclaimed.
    pub pages_reset: u64,
}

/// `struct offscript_ring_dirty_log`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RingDirtyLog {
    pub slot: u32,
    /// 0 (read only) or [`OFFSCRIPT_RING_DIRTY_CLEAR`].
    pub flags: u32,
    /// Receives one bit per 4 KiB page of the slot.
    pub bitmap_userspace_addr: u64,
    /// Byte length of that buffer: at least `ceil(slot pages / 8)`.
    pub bitmap_size: u64,
}

/// `struct offscript_ring_regs`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RingRegs {
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rsp: u64,
    pub rbp: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub rip: u64,
    pub rflags: u64,
    pub fs_base: u64,
    pub gs_base: u64,
}

/// `struct offscript_ring_fault_frame`: pushed by the module below
/// `(guest_rsp - 128) & !15` before it enters the CPL3 fault handler with
/// `rdi` pointing at it.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RingFaultFrame {
    pub vector: u64,
    pub error_code: u64,
    pub cr2: u64,
    pub reserved: u64,
    pub regs: RingRegs,
}

/// `struct offscript_ring_run`: in/out state of one `OFFSCRIPT_RING_RUN`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RingRun {
    pub regs: RingRegs,
    pub immediate_exit: u8,
    pub pad0: [u8; 7],
    pub cpl3_fault_handler_rip: u64,

    pub exit_reason: u32,
    pub hypercall_port: u16,
    pub pad1: u16,
    pub hypercall_arg: u32,
    pub exception_vector: u32,
    pub exception_error_code: u64,
    pub fault_addr: u64,

    pub hw_pf_resolved: u64,
    pub hw_pf_2m_installed: u64,
    pub cpl3_faults_vectored: u64,
    pub host_irqs_handled: u64,
}

// Sizes and offsets shared with `offscript_ring.h` (`BUILD_BUG_ON` /
// `_Static_assert` there).
const _: () = {
    use core::mem::{offset_of, size_of};
    assert!(size_of::<RingMemSlot>() == 32);
    assert!(offset_of!(RingMemSlot, slot) == 0);
    assert!(offset_of!(RingMemSlot, flags) == 4);
    assert!(offset_of!(RingMemSlot, guest_phys_addr) == 8);
    assert!(offset_of!(RingMemSlot, memory_size) == 16);
    assert!(offset_of!(RingMemSlot, userspace_addr) == 24);

    assert!(size_of::<RingInvalRange>() == 16);
    assert!(offset_of!(RingInvalRange, guest_virt_addr) == 0);
    assert!(offset_of!(RingInvalRange, size) == 8);

    assert!(size_of::<RingRegs>() == 160);
    assert!(offset_of!(RingRegs, rax) == 0);
    assert!(offset_of!(RingRegs, rbx) == 8);
    assert!(offset_of!(RingRegs, rcx) == 16);
    assert!(offset_of!(RingRegs, rdx) == 24);
    assert!(offset_of!(RingRegs, rsi) == 32);
    assert!(offset_of!(RingRegs, rdi) == 40);
    assert!(offset_of!(RingRegs, rsp) == 48);
    assert!(offset_of!(RingRegs, rbp) == 56);
    assert!(offset_of!(RingRegs, r8) == 64);
    assert!(offset_of!(RingRegs, r9) == 72);
    assert!(offset_of!(RingRegs, r10) == 80);
    assert!(offset_of!(RingRegs, r11) == 88);
    assert!(offset_of!(RingRegs, r12) == 96);
    assert!(offset_of!(RingRegs, r13) == 104);
    assert!(offset_of!(RingRegs, r14) == 112);
    assert!(offset_of!(RingRegs, r15) == 120);
    assert!(offset_of!(RingRegs, rip) == 128);
    assert!(offset_of!(RingRegs, rflags) == 136);
    assert!(offset_of!(RingRegs, fs_base) == 144);
    assert!(offset_of!(RingRegs, gs_base) == 152);

    assert!(size_of::<RingFaultFrame>() == 192);
    assert!(offset_of!(RingFaultFrame, vector) == 0);
    assert!(offset_of!(RingFaultFrame, error_code) == 8);
    assert!(offset_of!(RingFaultFrame, cr2) == 16);
    assert!(offset_of!(RingFaultFrame, reserved) == 24);
    assert!(offset_of!(RingFaultFrame, regs) == 32);

    assert!(size_of::<RingRun>() == 240);
    assert!(offset_of!(RingRun, regs) == 0);
    assert!(offset_of!(RingRun, immediate_exit) == 160);
    assert!(offset_of!(RingRun, pad0) == 161);
    assert!(offset_of!(RingRun, cpl3_fault_handler_rip) == 168);
    assert!(offset_of!(RingRun, exit_reason) == 176);
    assert!(offset_of!(RingRun, hypercall_port) == 180);
    assert!(offset_of!(RingRun, pad1) == 182);
    assert!(offset_of!(RingRun, hypercall_arg) == 184);
    assert!(offset_of!(RingRun, exception_vector) == 188);
    assert!(offset_of!(RingRun, exception_error_code) == 192);
    assert!(offset_of!(RingRun, fault_addr) == 200);
    assert!(offset_of!(RingRun, hw_pf_resolved) == 208);
    assert!(offset_of!(RingRun, hw_pf_2m_installed) == 216);
    assert!(offset_of!(RingRun, cpl3_faults_vectored) == 224);
    assert!(offset_of!(RingRun, host_irqs_handled) == 232);
    assert!(size_of::<RingRun>() <= OFFSCRIPT_RING_RUN_MMAP_LEN);

    assert!(size_of::<RingSlotTemplate>() == 24);
    assert!(offset_of!(RingSlotTemplate, slot) == 0);
    assert!(offset_of!(RingSlotTemplate, flags) == 4);
    assert!(offset_of!(RingSlotTemplate, template_userspace_addr) == 8);
    assert!(offset_of!(RingSlotTemplate, template_size) == 16);

    assert!(size_of::<RingResetDirty>() == 16);
    assert!(offset_of!(RingResetDirty, slot) == 0);
    assert!(offset_of!(RingResetDirty, flags) == 4);
    assert!(offset_of!(RingResetDirty, pages_reset) == 8);

    assert!(size_of::<RingDirtyLog>() == 24);
    assert!(offset_of!(RingDirtyLog, slot) == 0);
    assert!(offset_of!(RingDirtyLog, flags) == 4);
    assert!(offset_of!(RingDirtyLog, bitmap_userspace_addr) == 8);
    assert!(offset_of!(RingDirtyLog, bitmap_size) == 16);
};

/// Byte offset of [`RingFaultFrame::regs`] (`RingRegs` field `n` is at
/// `RING_FRAME_REGS + 8 * n`), for the guest's assembly fault entry.
pub const RING_FRAME_REGS: usize = core::mem::offset_of!(RingFaultFrame, regs);

/// `RFLAGS` bits the module lets the guest own on entry (CF PF AF ZF SF DF
/// OF AC VIF VIP ID); it always sets IF and the reserved bit 1:
/// `rflags = (regs.rflags & RING_RFLAGS_GUEST_MASK) | RING_RFLAGS_FIXED`.
pub const RING_RFLAGS_GUEST_MASK: u64 = 0x003c_0cd5;
pub const RING_RFLAGS_FIXED: u64 = 0x202;
