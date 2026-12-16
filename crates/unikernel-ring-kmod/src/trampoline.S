/* SPDX-License-Identifier: GPL-2.0 */
/*
 * offscript_ring CPL3 entry/exit trampoline.
 *
 * Everything between ring_trampoline_start and ring_trampoline_end is mapped
 * (U/S=0, RX) into every tenant CR3 at its module virtual address, together
 * with every CPU's struct ring_cpu_ctx (U/S=0, RW, NX). Nothing else of the
 * kernel is mapped there.
 *
 * Invariants (all code here runs with IF=0):
 *  - Our IDT is loaded only while our GDT and our TSS are loaded too
 *    (enter: GDT -> TR -> IDT, exit: IDT -> TR -> GDT). So an interrupt that
 *    lands in our IDT can find its ctx with SGDT, and an NMI/#MC/#DB that
 *    lands in Linux's IDT inside the windows runs on our same-index IST stack.
 *  - In CPL3: GS.base = tenant, KERNEL_GS_BASE = ctx. After the entry
 *    SWAPGS: GS.base = ctx, so %gs:CTX_* addresses the ctx.
 *  - NMI/#MC hitting ring 0 while our IDT is live are latched in the ctx and
 *    replayed by C into Linux's handlers once host state is back.
 */
#include <linux/linkage.h>
#include <linux/stringify.h>
#include <linux/objtool.h>
#include <asm/segment.h>
#include <asm/msr-index.h>
#include <asm/processor-flags.h>
#include <asm/alternative.h>
#include <asm/cpufeatures.h>
#include <asm/nospec-branch.h>
#include <asm/smap.h>
#include <asm/ibt.h>
#include "ring_ctx.h"

/* Vectors for which the CPU pushes an error code. */
#define RING_ERRCODE_MASK 0x60227d00

	.section .text.ring_trampoline, "ax"
	.balign 4096, 0xcc
	.globl ring_trampoline_start
ring_trampoline_start:

/*
 * 256 interrupt stubs, 16 bytes each (exactly one page). Each pushes a dummy
 * error code where the CPU does not, then the vector (imm8, sign-extended;
 * the common code zero-extends the low byte).
 */
	.globl ring_isr_stubs
ring_isr_stubs:
	vector = 0
	.rept 256
	.balign 16, 0xcc
	ENDBR
	.if vector < 32
	.if ((RING_ERRCODE_MASK >> vector) & 1) == 0
	pushq	$0
	.endif
	.else
	pushq	$0
	.endif
	.if vector < 128
	.byte	0x6a, vector
	.else
	.byte	0x6a, vector - 256
	.endif
	jmp	ring_isr_common
	vector = vector + 1
	.endr

	.balign 16, 0xcc
ring_isr_common:
	/* 0:vector 8:error 16:rip 24:cs 32:rflags 40:rsp 48:ss */
	testb	$3, 24(%rsp)
	jz	.Lisr_from_ring0
	swapgs				/* GS.base = ctx, KERNEL_GS = tenant */
	movq	%rax, %gs:CTX_G_RAX
	movq	%rbx, %gs:CTX_G_RBX
	movq	%rcx, %gs:CTX_G_RCX
	movq	%rdx, %gs:CTX_G_RDX
	movq	%rsi, %gs:CTX_G_RSI
	movq	%rdi, %gs:CTX_G_RDI
	movq	%rbp, %gs:CTX_G_RBP
	movq	%r8,  %gs:CTX_G_R8
	movq	%r9,  %gs:CTX_G_R9
	movq	%r10, %gs:CTX_G_R10
	movq	%r11, %gs:CTX_G_R11
	movq	%r12, %gs:CTX_G_R12
	movq	%r13, %gs:CTX_G_R13
	movq	%r14, %gs:CTX_G_R14
	movq	%r15, %gs:CTX_G_R15
	movq	16(%rsp), %rax
	movq	%rax, %gs:CTX_G_RIP
	movq	32(%rsp), %rax
	movq	%rax, %gs:CTX_G_RFLAGS
	movq	40(%rsp), %rax
	movq	%rax, %gs:CTX_G_RSP
	movzbl	0(%rsp), %eax
	movq	%rax, %gs:CTX_EXIT_VECTOR
	movq	8(%rsp), %rax
	movq	%rax, %gs:CTX_EXIT_ERROR
	movq	%cr2, %rax
	movq	%rax, %gs:CTX_EXIT_CR2
	cld
	ASM_CLAC
	movq	%gs:CTX_SELF, %rdi
	jmp	ring_exit_from_cpl3

.Lisr_from_ring0:
	/*
	 * An event hit the trampoline itself (IF=0, so only NMI, #MC, #DB or a
	 * fault). Find the ctx through GDTR; leave GS alone.
	 */
	pushq	%rax
	pushq	%rcx
	subq	$16, %rsp
	sgdt	(%rsp)
	movq	2(%rsp), %rax
	addq	$16, %rsp
	subq	$CTX_GDT, %rax
	/* 0:rcx 8:rax 16:vector 24:error 32:rip 40:cs 48:rflags 56:rsp 64:ss */
	movzbl	16(%rsp), %ecx
	cmpl	$2, %ecx
	je	.Lr0_nmi
	cmpl	$18, %ecx
	je	.Lr0_mc
	cmpl	$1, %ecx
	je	.Lr0_db
	/* Anything else in ring 0 is a trampoline bug: bail out to the host. */
	orq	$RING_VEC_FATAL, %rcx
	movq	%rcx, CTX_EXIT_VECTOR(%rax)
	movq	24(%rsp), %rcx
	movq	%rcx, CTX_EXIT_ERROR(%rax)
	movq	32(%rsp), %rcx
	movq	%rcx, CTX_FATAL_RIP(%rax)
	movq	40(%rsp), %rcx
	movq	%rcx, CTX_FATAL_CS(%rax)
	movq	48(%rsp), %rcx
	movq	%rcx, CTX_FATAL_RFLAGS(%rax)
	movq	56(%rsp), %rcx
	movq	%rcx, CTX_FATAL_RSP(%rax)
	movq	%cr2, %rcx
	movq	%rcx, CTX_EXIT_CR2(%rax)
	cld
	ASM_CLAC
	movq	%rax, %rdi
	jmp	ring_exit_fatal
.Lr0_nmi:
	movb	$1, CTX_PENDING_NMI(%rax)
	jmp	.Lr0_iret
.Lr0_mc:
	movb	$1, CTX_PENDING_MC(%rax)
	jmp	.Lr0_iret
.Lr0_db:
	orq	$X86_EFLAGS_RF, 48(%rsp)
.Lr0_iret:
	popq	%rcx
	popq	%rax
	addq	$16, %rsp
	iretq

/*
 * SYSCALL from the tenant. FMASK (Linux's value) already cleared IF, TF, DF
 * and AC. CS=0x10, SS=0x18 come from STAR. RCX = next RIP, R11 = RFLAGS.
 */
	.balign 16, 0xcc
	.globl ring_syscall_entry
ring_syscall_entry:
	ENDBR
	swapgs				/* GS.base = ctx, KERNEL_GS = tenant */
	movq	%rsp, %gs:CTX_G_RSP
	movq	%gs:CTX_RSP0_TOP, %rsp
	movq	%rax, %gs:CTX_G_RAX
	movq	%rbx, %gs:CTX_G_RBX
	movq	%rcx, %gs:CTX_G_RCX
	movq	%rdx, %gs:CTX_G_RDX
	movq	%rsi, %gs:CTX_G_RSI
	movq	%rdi, %gs:CTX_G_RDI
	movq	%rbp, %gs:CTX_G_RBP
	movq	%r8,  %gs:CTX_G_R8
	movq	%r9,  %gs:CTX_G_R9
	movq	%r10, %gs:CTX_G_R10
	movq	%r11, %gs:CTX_G_R11
	movq	%r12, %gs:CTX_G_R12
	movq	%r13, %gs:CTX_G_R13
	movq	%r14, %gs:CTX_G_R14
	movq	%r15, %gs:CTX_G_R15
	movq	%rcx, %gs:CTX_G_RIP
	movq	%r11, %gs:CTX_G_RFLAGS
	movq	$RING_VEC_SYSCALL, %gs:CTX_EXIT_VECTOR
	movq	%gs:CTX_SELF, %rdi
	/* fall through */

/*
 * Leave the tenant: rdi = ctx, GS.base = ctx, KERNEL_GS = tenant GS.
 */
ring_exit_from_cpl3:
	movq	CTX_HOST_CR3(%rdi), %rax
	movq	%rax, %cr3
	movq	CTX_HOST_RSP(%rdi), %rsp
	rdfsbase %rax
	movq	%rax, CTX_G_FS(%rdi)
	swapgs				/* GS.base = tenant GS, KERNEL_GS = ctx */
	rdgsbase %rax
	movq	%rax, CTX_G_GS(%rdi)
	jmp	ring_exit_common

/* A ring-0 fault inside the trampoline: CR3, RSP and GS are unknown. */
ring_exit_fatal:
	movq	CTX_HOST_CR3(%rdi), %rax
	movq	%rax, %cr3
	movq	CTX_HOST_RSP(%rdi), %rsp
	/* fall through */

/* Host CR3 and host stack are live; restore everything else absolutely. */
ring_exit_common:
	lidt	CTX_HOST_IDTR(%rdi)
	/* LTR sets the busy bit, so load it through the writable GDT alias. */
	lgdt	CTX_HOST_GDTR_RW(%rdi)
	movq	CTX_HOST_TSS_TYPE(%rdi), %rax
	andb	$~0x2, (%rax)
	movl	$(GDT_ENTRY_TSS * 8), %eax
	ltr	%ax
	lgdt	CTX_HOST_GDTR(%rdi)
	/* Selector loads may clobber the FS/GS bases: restore them first. */
	movzwl	CTX_HOST_SEL + 0(%rdi), %eax
	movl	%eax, %ds
	movzwl	CTX_HOST_SEL + 2(%rdi), %eax
	movl	%eax, %es
	movzwl	CTX_HOST_SEL + 4(%rdi), %eax
	movl	%eax, %fs
	movzwl	CTX_HOST_SEL + 6(%rdi), %eax
	movl	%eax, %gs
	movq	CTX_HOST_FS_BASE(%rdi), %rax
	wrfsbase %rax
	movq	CTX_HOST_KGS_BASE(%rdi), %rax
	wrgsbase %rax
	swapgs
	movq	CTX_HOST_GS_BASE(%rdi), %rax
	wrgsbase %rax			/* GS.base = per-CPU, KERNEL_GS = user */
	movl	$MSR_LSTAR, %ecx
	movl	CTX_HOST_LSTAR(%rdi), %eax
	movl	CTX_HOST_LSTAR + 4(%rdi), %edx
	wrmsr
	/* Same speculation hygiene as a kernel entry from user mode. */
	CALL_UNTRAIN_RET
	ALTERNATIVE "", __stringify(movl $MSR_IA32_PRED_CMD, %ecx; movl $PRED_CMD_IBPB, %eax; xorl %edx, %edx; wrmsr), X86_FEATURE_ENTRY_IBPB
	movq	CTX_EXIT_VECTOR(%rdi), %rax
	popq	%r15
	popq	%r14
	popq	%r13
	popq	%r12
	popq	%rbx
	popq	%rbp
	RET

/*
 * unsigned long ring_enter(struct ring_cpu_ctx *ctx)
 *
 * Called with IF=0 after C filled ctx (tenant regs, CR3s, host bases).
 * Returns the exit vector (0..255, RING_VEC_*).
 */
	.balign 16, 0xcc
	.globl ring_enter
ring_enter:
	ENDBR
	pushq	%rbp
	pushq	%rbx
	pushq	%r12
	pushq	%r13
	pushq	%r14
	pushq	%r15
	movq	%rsp, CTX_HOST_RSP(%rdi)
	movw	%ds, CTX_HOST_SEL + 0(%rdi)
	movw	%es, CTX_HOST_SEL + 2(%rdi)
	movw	%fs, CTX_HOST_SEL + 4(%rdi)
	movw	%gs, CTX_HOST_SEL + 6(%rdi)
	/* GDT -> TR -> IDT, see the invariants above. */
	lgdt	CTX_RING_GDTR(%rdi)
	movq	CTX_RING_TSS_TYPE(%rdi), %rax
	andb	$~0x2, (%rax)
	movl	$(GDT_ENTRY_TSS * 8), %eax
	ltr	%ax
	lidt	CTX_RING_IDTR(%rdi)
	leaq	ring_syscall_entry(%rip), %rax
	movq	%rax, %rdx
	shrq	$32, %rdx
	movl	$MSR_LSTAR, %ecx
	wrmsr
	/* GS: (per-CPU, user) -> (tenant, user) -> (user, tenant) -> (ctx, tenant) */
	movq	CTX_G_FS(%rdi), %rax
	wrfsbase %rax
	movq	CTX_G_GS(%rdi), %rax
	wrgsbase %rax
	swapgs
	wrgsbase %rdi
	movq	CTX_RSP0_TOP(%rdi), %rsp
	movq	CTX_TENANT_CR3(%rdi), %rax
	movq	%rax, %cr3
	/* Tenant CR3 is live: only the trampoline and the ctx are mapped. */
	cmpw	$0, %gs:CTX_PENDING
	jne	.Lenter_abort
	incq	%gs:CTX_ENTRIES
	pushq	$__USER_DS
	pushq	%gs:CTX_G_RSP
	pushq	%gs:CTX_G_RFLAGS
	pushq	$__USER_CS
	pushq	%gs:CTX_G_RIP
	movq	%gs:CTX_G_RAX, %rax
	movq	%gs:CTX_G_RBX, %rbx
	movq	%gs:CTX_G_RCX, %rcx
	movq	%gs:CTX_G_RDX, %rdx
	movq	%gs:CTX_G_RSI, %rsi
	movq	%gs:CTX_G_RDI, %rdi
	movq	%gs:CTX_G_RBP, %rbp
	movq	%gs:CTX_G_R8,  %r8
	movq	%gs:CTX_G_R9,  %r9
	movq	%gs:CTX_G_R10, %r10
	movq	%gs:CTX_G_R11, %r11
	movq	%gs:CTX_G_R12, %r12
	movq	%gs:CTX_G_R13, %r13
	movq	%gs:CTX_G_R14, %r14
	movq	%gs:CTX_G_R15, %r15
	swapgs				/* GS.base = tenant, KERNEL_GS = ctx */
	ALTERNATIVE "", "verw ring_verw_sel(%rip)", X86_FEATURE_CLEAR_CPU_BUF
	iretq

.Lenter_abort:
	movq	$RING_VEC_ABORT, %gs:CTX_EXIT_VECTOR
	movq	%gs:CTX_SELF, %rdi
	jmp	ring_exit_from_cpl3

	.balign 2, 0xcc
ring_verw_sel:
	ANNOTATE_NOENDBR
	.word	__KERNEL_DS

	.balign 4096, 0xcc
	.globl ring_trampoline_end
ring_trampoline_end:

/*
 * void ring_dispatch_host_event(unsigned long handler, unsigned long rflags)
 *
 * Run a Linux IDT handler for an event that was delivered to our IDT, as if
 * the CPU had delivered it in kernel mode with the interrupted context's
 * RFLAGS = @rflags (KVM/VMX's VMX_DO_EVENT_IRQOFF frame). Called with IRQs
 * off. The handler returns here with IRETQ, which also unblocks NMIs and
 * loads @rflags. The qword below the frame is asm_exc_nmi's "NMI executing"
 * slot; zero it so a stale 1 there cannot make an NMI look nested.
 */
	.text
	.balign 16, 0xcc
	.globl ring_dispatch_host_event
ring_dispatch_host_event:
	ENDBR
	pushq	%rbp
	movq	%rsp, %rbp
	andq	$-16, %rsp
	pushq	$__KERNEL_DS
	pushq	%rbp
	pushq	%rsi
	pushq	$__KERNEL_CS
	movq	$0, -24(%rsp)
	CALL_NOSPEC rdi
	leave
	RET
