/* SPDX-License-Identifier: GPL-2.0 */
/*
 * Per-CPU ring context layout shared by offscript_ring.c and trampoline.S.
 *
 * One naturally aligned order-4 (64 KiB) direct-map block per possible CPU.
 * Every byte of it is mapped (U/S=0, RW, NX) into every tenant CR3 at its
 * kernel virtual address, so the trampoline can switch CR3 with RIP and RSP
 * staying valid on both sides.
 */
#ifndef OFFSCRIPT_RING_CTX_H
#define OFFSCRIPT_RING_CTX_H

#define RING_CTX_ORDER		4
#define RING_CTX_PAGES		(1 << RING_CTX_ORDER)
#define RING_CTX_BYTES		(4096 << RING_CTX_ORDER)

/* Header (page 0). */
#define CTX_SELF		0x000	/* ctx kernel VA, read via %gs:0 */
#define CTX_HOST_RSP		0x008
#define CTX_HOST_CR3		0x010	/* written back on exit (NOFLUSH when PCIDE) */
#define CTX_TENANT_CR3		0x018
#define CTX_HOST_GS_BASE	0x020	/* per-CPU base */
#define CTX_HOST_KGS_BASE	0x028	/* calling thread's user GS base */
#define CTX_HOST_FS_BASE	0x030	/* calling thread's user FS base */
#define CTX_HOST_LSTAR		0x038
#define CTX_HOST_GDTR		0x040	/* struct desc_ptr (10 bytes): read-only fixmap GDT */
#define CTX_HOST_GDTR_RW	0x050	/* struct desc_ptr: writable per-CPU gdt_page */
#define CTX_HOST_IDTR		0x060
#define CTX_RING_GDTR		0x070
#define CTX_RING_IDTR		0x080
#define CTX_HOST_TSS_TYPE	0x090	/* u64: &gdt_page[GDT_ENTRY_TSS] type byte */
#define CTX_RING_TSS_TYPE	0x098	/* u64: &ctx->gdt[GDT_ENTRY_TSS] type byte */
#define CTX_HOST_SEL		0x0a0	/* u16 ds, es, fs, gs */
#define CTX_SCRATCH		0x0a8
#define CTX_RSP0_TOP		0x0b0
#define CTX_PENDING		0x0b8	/* u8 nmi, u8 mc (tested together as u16) */
#define CTX_PENDING_NMI		0x0b8
#define CTX_PENDING_MC		0x0b9
#define CTX_EXIT_VECTOR		0x0c0
#define CTX_EXIT_ERROR		0x0c8
#define CTX_EXIT_CR2		0x0d0
#define CTX_FATAL_RIP		0x0d8
#define CTX_FATAL_CS		0x0e0
#define CTX_FATAL_RFLAGS	0x0e8
#define CTX_FATAL_RSP		0x0f0
#define CTX_ENTRIES		0x0f8	/* u64 debug counter of CPL3 entries */
#define CTX_GREGS		0x100	/* struct offscript_ring_regs (160 bytes) */
#define CTX_G_RAX		(CTX_GREGS + 0x00)
#define CTX_G_RBX		(CTX_GREGS + 0x08)
#define CTX_G_RCX		(CTX_GREGS + 0x10)
#define CTX_G_RDX		(CTX_GREGS + 0x18)
#define CTX_G_RSI		(CTX_GREGS + 0x20)
#define CTX_G_RDI		(CTX_GREGS + 0x28)
#define CTX_G_RSP		(CTX_GREGS + 0x30)
#define CTX_G_RBP		(CTX_GREGS + 0x38)
#define CTX_G_R8		(CTX_GREGS + 0x40)
#define CTX_G_R9		(CTX_GREGS + 0x48)
#define CTX_G_R10		(CTX_GREGS + 0x50)
#define CTX_G_R11		(CTX_GREGS + 0x58)
#define CTX_G_R12		(CTX_GREGS + 0x60)
#define CTX_G_R13		(CTX_GREGS + 0x68)
#define CTX_G_R14		(CTX_GREGS + 0x70)
#define CTX_G_R15		(CTX_GREGS + 0x78)
#define CTX_G_RIP		(CTX_GREGS + 0x80)
#define CTX_G_RFLAGS		(CTX_GREGS + 0x88)
#define CTX_G_FS		(CTX_GREGS + 0x90)
#define CTX_G_GS		(CTX_GREGS + 0x98)
#define CTX_GDT			0x800	/* 16 descriptors, same layout as Linux's GDT */
#define CTX_TSS			0x900	/* struct x86_hw_tss (104 bytes) */

/* Page 1: IDT. Pages 2..11: IST and RSP0 stacks (tops below). */
#define CTX_IDT			0x1000
#define CTX_DF_STACK_TOP	0x4000	/* IST1, 8 KiB (Linux's ESTACK_DF slot) */
#define CTX_NMI_STACK_TOP	0x6000	/* IST2, 8 KiB (Linux's ESTACK_NMI slot) */
#define CTX_DB_STACK_TOP	0x8000	/* IST3, 8 KiB (Linux's ESTACK_DB slot) */
#define CTX_MC_STACK_TOP	0xa000	/* IST4, 8 KiB (Linux's ESTACK_MCE slot) */
#define CTX_RSP0_STACK_TOP	0xc000	/* TSS.sp0, 8 KiB */

#define RING_IST_DF		1
#define RING_IST_NMI		2
#define RING_IST_DB		3
#define RING_IST_MC		4

/* Exit codes returned by ring_enter() besides hardware vectors 0..255. */
#define RING_VEC_SYSCALL	0x100
#define RING_VEC_ABORT		0x101	/* entry aborted: NMI/#MC latched in ring 0 */
#define RING_VEC_FATAL		0x1000	/* ORed with the vector of a ring-0 fault */

#endif /* OFFSCRIPT_RING_CTX_H */
