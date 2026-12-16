/* SPDX-License-Identifier: (GPL-2.0 WITH Linux-syscall-note) OR MIT */
/*
 * /dev/offscript-ring UAPI.
 *
 * The Rust mirror lives in crates/unikernel-abi/src/ring.rs and must stay
 * byte-identical: field order, types, sizes and ioctl numbers are frozen for
 * OFFSCRIPT_RING_ABI_VERSION 1.
 */
#ifndef OFFSCRIPT_RING_H
#define OFFSCRIPT_RING_H

#include <linux/types.h>
#include <linux/ioctl.h>

#define OFFSCRIPT_RING_IOC_MAGIC   0xAF
#define OFFSCRIPT_RING_ABI_VERSION 1U

#define OFFSCRIPT_RING_MEM_READONLY   (1U << 0)
#define OFFSCRIPT_RING_MEM_EXECUTABLE (1U << 1)
#define OFFSCRIPT_RING_MAX_SLOTS      8U

#define OFFSCRIPT_RING_EXIT_NONE      0U
#define OFFSCRIPT_RING_EXIT_HYPERCALL 1U
#define OFFSCRIPT_RING_EXIT_HLT       2U
#define OFFSCRIPT_RING_EXIT_FAULT     3U
#define OFFSCRIPT_RING_EXIT_EXCEPTION 4U
#define OFFSCRIPT_RING_EXIT_INTR      5U

/* In-guest CPL3 `syscall` numbers (EAX/RAX = nr, RDI = arg0, RSI = arg1, RDX = arg2; `syscall` saves next RIP in RCX and RFLAGS in R11): */
#define RING_SYSCALL_HYPERCALL         0x0000U /* RDI = u16 opcode (HC_*), RSI = u32 arg -> exits OFFSCRIPT_RING_RUN with EXIT_HYPERCALL */
#define RING_SYSCALL_INVLPG            0x0001U /* RDI = start_gva, RSI = page_count -> sync/invalidate hardware PT from guest PML4_GPA & flush TLB in Ring 0, stays in kernel and resumes CPL3 at RCX! */
#define RING_SYSCALL_SET_FAULT_HANDLER 0x0002U /* RDI = cpl3_fault_handler_rip -> sets run.cpl3_fault_handler_rip, stays in kernel and resumes CPL3 at RCX! */
#define RING_SYSCALL_FAULT_RETURN      0x0003U /* RDI = user ptr to struct offscript_ring_fault_frame, RSI = sync_gva_or_0 -> if RSI != 0 syncs PTE/2M-PDE for RSI from guest PML4_GPA, restores all 16 GPRs + RFLAGS + RSP + RIP from frame via IRETQ! */

struct offscript_ring_mem_slot {
    __u32 slot;
    __u32 flags;
    __u64 guest_phys_addr;
    __u64 memory_size;
    __u64 userspace_addr;
}; /* 32 bytes */

struct offscript_ring_inval_range {
    __u64 guest_virt_addr;
    __u64 size; /* bytes, or ~0ULL to drop all tenant leaf PTEs/PDEs (fast L1 CoW reset!) */
}; /* 16 bytes */

struct offscript_ring_regs {
    __u64 rax, rbx, rcx, rdx;
    __u64 rsi, rdi, rsp, rbp;
    __u64 r8,  r9,  r10, r11;
    __u64 r12, r13, r14, r15;
    __u64 rip, rflags;
    __u64 fs_base, gs_base;
}; /* 160 bytes */

struct offscript_ring_fault_frame {
    __u64 vector;
    __u64 error_code;
    __u64 cr2;
    __u64 reserved;
    struct offscript_ring_regs regs;
}; /* 192 bytes */

struct offscript_ring_run {
    struct offscript_ring_regs regs;
    __u8  immediate_exit;
    __u8  pad0[7];
    __u64 cpl3_fault_handler_rip;

    __u32 exit_reason;
    __u16 hypercall_port;
    __u16 pad1;
    __u32 hypercall_arg;
    __u32 exception_vector;
    __u64 exception_error_code;
    __u64 fault_addr;

    __u64 hw_pf_resolved;
    __u64 hw_pf_2m_installed;
    __u64 cpl3_faults_vectored;
    __u64 host_irqs_handled;
}; /* 240 bytes (the coordinator brief's "272" was an arithmetic slip; layout unchanged) */

#define OFFSCRIPT_RING_GET_API_VERSION _IO(OFFSCRIPT_RING_IOC_MAGIC, 0x00)
#define OFFSCRIPT_RING_SET_MEM_SLOT    _IOW(OFFSCRIPT_RING_IOC_MAGIC, 0x01, struct offscript_ring_mem_slot)
#define OFFSCRIPT_RING_SET_GUEST_PML4  _IOW(OFFSCRIPT_RING_IOC_MAGIC, 0x02, __u64)
#define OFFSCRIPT_RING_INVAL_RANGE     _IOW(OFFSCRIPT_RING_IOC_MAGIC, 0x03, struct offscript_ring_inval_range)
#define OFFSCRIPT_RING_RUN             _IOWR(OFFSCRIPT_RING_IOC_MAGIC, 0x04, struct offscript_ring_run)
#define OFFSCRIPT_RING_RUN_MMAP        _IO(OFFSCRIPT_RING_IOC_MAGIC, 0x05)

/*
 * Layout checks shared by C11 userspace and the kernel module (which also
 * BUILD_BUG_ONs the sizes). The Rust mirror asserts the same offsets.
 */
#if defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L && !defined(__cplusplus)
#ifndef __KERNEL__
#include <stddef.h>
#endif
#define OFFSCRIPT_RING_ASSERT_OFF(type, field, off) \
    _Static_assert(offsetof(type, field) == (off), #type "." #field " offset")
_Static_assert(sizeof(struct offscript_ring_mem_slot) == 32, "mem_slot size");
_Static_assert(sizeof(struct offscript_ring_inval_range) == 16, "inval_range size");
_Static_assert(sizeof(struct offscript_ring_regs) == 160, "regs size");
_Static_assert(sizeof(struct offscript_ring_fault_frame) == 192, "fault_frame size");
_Static_assert(sizeof(struct offscript_ring_run) == 240, "run size");
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_mem_slot, guest_phys_addr, 8);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_mem_slot, memory_size, 16);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_mem_slot, userspace_addr, 24);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_regs, rsp, 48);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_regs, r15, 120);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_regs, rip, 128);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_regs, rflags, 136);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_regs, fs_base, 144);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_regs, gs_base, 152);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_fault_frame, cr2, 16);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_fault_frame, regs, 32);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, immediate_exit, 160);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, cpl3_fault_handler_rip, 168);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, exit_reason, 176);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, hypercall_port, 180);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, hypercall_arg, 184);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, exception_vector, 188);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, exception_error_code, 192);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, fault_addr, 200);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, hw_pf_resolved, 208);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, hw_pf_2m_installed, 216);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, cpl3_faults_vectored, 224);
OFFSCRIPT_RING_ASSERT_OFF(struct offscript_ring_run, host_irqs_handled, 232);
#undef OFFSCRIPT_RING_ASSERT_OFF
#endif

#endif /* OFFSCRIPT_RING_H */
