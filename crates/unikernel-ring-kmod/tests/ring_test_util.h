/* SPDX-License-Identifier: MIT */
/*
 * Shared helpers for ring_stress_test and ring_vs_kvm_bench: the
 * /dev/offscript-ring wrappers, guest memory slots, and the tenant code blob.
 *
 * Tenant code is assembled into this binary's .rodata (never executed by the
 * host) and copied into the guest code slot. It is position independent;
 * entry points are offsets from tenant_blob_start.
 */
#ifndef RING_TEST_UTIL_H
#define RING_TEST_UTIL_H

#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#include "offscript_ring.h"

/* Guest physical layout used by the tests (mode A: GVA == GPA). */
#define CODE_GPA	0x100000ULL	/* tenant blob, 64 KiB */
#define CODE_SIZE	0x10000ULL
#define DATA_GPA	0x200000ULL	/* data + stack, 2 MiB */
#define DATA_SIZE	0x200000ULL
#define FIXTAB_GPA	0x2ff000ULL	/* fault-handler fixup table */
#define STACK_TOP	0x3ff000ULL
#define BIG_GPA		0x40000000ULL	/* THP region */
#define SMALL_GPA	0x80000000ULL	/* 4 KiB region */

static inline uint64_t now_ns(void)
{
	struct timespec ts;

	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (uint64_t)ts.tv_sec * 1000000000ULL + ts.tv_nsec;
}

static inline void die(const char *fmt, ...)
{
	va_list ap;

	va_start(ap, fmt);
	vfprintf(stderr, fmt, ap);
	va_end(ap);
	fprintf(stderr, " (errno %d: %s)\n", errno, strerror(errno));
	exit(2);
}

static inline int ring_open(void)
{
	int fd = open("/dev/offscript-ring", O_RDWR | O_CLOEXEC);

	if (fd < 0)
		return -1;
	if (ioctl(fd, OFFSCRIPT_RING_GET_API_VERSION, 0) != OFFSCRIPT_RING_ABI_VERSION)
		die("offscript-ring API version mismatch");
	return fd;
}

/* Anonymous memory, 2 MiB aligned; THP advice on or off. */
static inline void *alloc_guest_mem(size_t size, bool huge)
{
	size_t pad = 2UL << 20;
	uint8_t *p = mmap(NULL, size + pad, PROT_READ | PROT_WRITE,
			  MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
	uintptr_t a;

	if (p == MAP_FAILED)
		die("mmap %zu", size);
	a = ((uintptr_t)p + pad - 1) & ~(pad - 1);
	if (a > (uintptr_t)p)
		munmap(p, a - (uintptr_t)p);
	munmap((void *)(a + size), (uintptr_t)p + size + pad - (a + size));
	madvise((void *)a, size, huge ? MADV_HUGEPAGE : MADV_NOHUGEPAGE);
	return (void *)a;
}

static inline int ring_set_slot(int fd, uint32_t slot, uint64_t gpa, uint64_t size,
				void *hva, uint32_t flags)
{
	struct offscript_ring_mem_slot m = {
		.slot = slot, .flags = flags, .guest_phys_addr = gpa,
		.memory_size = size, .userspace_addr = (uintptr_t)hva,
	};

	return ioctl(fd, OFFSCRIPT_RING_SET_MEM_SLOT, &m);
}

static inline int ring_inval(int fd, uint64_t gva, uint64_t size)
{
	struct offscript_ring_inval_range r = { .guest_virt_addr = gva, .size = size };

	return ioctl(fd, OFFSCRIPT_RING_INVAL_RANGE, &r);
}

static inline int ring_set_template(int fd, uint32_t slot, const void *tmpl, uint64_t size,
				    uint32_t flags)
{
	struct offscript_ring_slot_template t = {
		.slot = slot, .flags = flags, .template_userspace_addr = (uintptr_t)tmpl,
		.template_size = size,
	};

	return ioctl(fd, OFFSCRIPT_RING_SET_SLOT_TEMPLATE, &t);
}

/* Returns the ioctl result; *pages (if non-NULL) receives pages_reset. */
static inline int ring_reset_dirty(int fd, uint32_t slot, uint32_t flags, uint64_t *pages)
{
	struct offscript_ring_reset_dirty r = { .slot = slot, .flags = flags, .pages_reset = ~0ULL };
	int ret = ioctl(fd, OFFSCRIPT_RING_RESET_DIRTY, &r);

	if (pages)
		*pages = r.pages_reset;
	return ret;
}

static inline int ring_dirty_log(int fd, uint32_t slot, void *bitmap, uint64_t size, uint32_t flags)
{
	struct offscript_ring_dirty_log d = {
		.slot = slot, .flags = flags, .bitmap_userspace_addr = (uintptr_t)bitmap,
		.bitmap_size = size,
	};

	return ioctl(fd, OFFSCRIPT_RING_GET_DIRTY_LOG, &d);
}

static inline int sysfs_param_write(const char *name, const char *val)
{
	char path[256];
	int fd, ok;

	snprintf(path, sizeof(path), "/sys/module/offscript_ring/parameters/%s", name);
	fd = open(path, O_WRONLY);
	if (fd < 0)
		return -1;
	ok = write(fd, val, strlen(val)) == (ssize_t)strlen(val);
	close(fd);
	return ok ? 0 : -1;
}

static inline long sysfs_param(const char *name)
{
	char path[256], buf[64];
	int fd;
	ssize_t n;

	snprintf(path, sizeof(path), "/sys/module/offscript_ring/parameters/%s", name);
	fd = open(path, O_RDONLY);
	if (fd < 0)
		return -1;
	n = read(fd, buf, sizeof(buf) - 1);
	close(fd);
	if (n <= 0)
		return -1;
	buf[n] = 0;
	return strtol(buf, NULL, 10);
}

/* ------------------------------------------------------------------------ */
/* Tenant code                                                               */

extern const uint8_t tenant_blob_start[], tenant_blob_end[];
extern const uint8_t t_regs[], t_rtt[], t_krtt[], t_outrtt[], t_touch[], t_read[],
	t_write[], t_exec[], t_remap[], t_fault_main[], t_handler[], t_trap_landing[],
	t_spin[], t_guard[], t_bench[], k_bench[], k_cpuid[], t_readloop[], t_touchloop[],
	t_callret[], t_fpu[], t_invlpg[];

#define TENANT_RIP(sym) (CODE_GPA + (uint64_t)((sym) - tenant_blob_start))

/*
 * Hypercall convention used below: rax = 0 (RING_SYSCALL_HYPERCALL),
 * rdi = opcode reported as run.hypercall_port.
 */
__asm__(
	".pushsection .rodata.tenant, \"a\"\n"
	".balign 4096\n"
	".set FIXTAB, 0x2ff000\n"
	".globl tenant_blob_start\n"
	"tenant_blob_start:\n"

	/* Registers, FS/GS, AVX state across userspace exits, OUT/HLT. */
	".globl t_regs\n"
	"t_regs:\n"
	"	syscall\n"				/* exit 1: preset GPRs intact */
	"	movq %fs:0, %r8\n"
	"	movq %gs:0, %r9\n"
	"	movq %gs:8, %r10\n"
	"	xorl %eax, %eax\n"
	"	movl $2, %edi\n"
	"	syscall\n"				/* exit 2: r8, r9, r10 */
	"	vmovdqu 0(%rbx), %ymm0\n"
	"	vmovdqu 32(%rbx), %ymm1\n"
	"	vmovdqu 64(%rbx), %ymm2\n"
	"	vmovdqu 96(%rbx), %ymm3\n"
	"	vmovdqu 128(%rbx), %ymm4\n"
	"	vmovdqu 160(%rbx), %ymm5\n"
	"	vmovdqu 192(%rbx), %ymm6\n"
	"	vmovdqu 224(%rbx), %ymm7\n"
	"	vmovdqu 256(%rbx), %ymm8\n"
	"	vmovdqu 288(%rbx), %ymm9\n"
	"	vmovdqu 320(%rbx), %ymm10\n"
	"	vmovdqu 352(%rbx), %ymm11\n"
	"	vmovdqu 384(%rbx), %ymm12\n"
	"	vmovdqu 416(%rbx), %ymm13\n"
	"	vmovdqu 448(%rbx), %ymm14\n"
	"	vmovdqu 480(%rbx), %ymm15\n"
	"	xorl %eax, %eax\n"
	"	movl $3, %edi\n"
	"	syscall\n"				/* exit 3: VMM clobbers its YMMs */
	"	vmovdqu %ymm0, 512(%rbx)\n"
	"	vmovdqu %ymm1, 544(%rbx)\n"
	"	vmovdqu %ymm2, 576(%rbx)\n"
	"	vmovdqu %ymm3, 608(%rbx)\n"
	"	vmovdqu %ymm4, 640(%rbx)\n"
	"	vmovdqu %ymm5, 672(%rbx)\n"
	"	vmovdqu %ymm6, 704(%rbx)\n"
	"	vmovdqu %ymm7, 736(%rbx)\n"
	"	vmovdqu %ymm8, 768(%rbx)\n"
	"	vmovdqu %ymm9, 800(%rbx)\n"
	"	vmovdqu %ymm10, 832(%rbx)\n"
	"	vmovdqu %ymm11, 864(%rbx)\n"
	"	vmovdqu %ymm12, 896(%rbx)\n"
	"	vmovdqu %ymm13, 928(%rbx)\n"
	"	vmovdqu %ymm14, 960(%rbx)\n"
	"	vmovdqu %ymm15, 992(%rbx)\n"
	"	xorl %eax, %eax\n"
	"	movl $4, %edi\n"
	"	syscall\n"				/* exit 4: compare */
	"	movl $0x1234, %edx\n"
	"	movl $0xdeadbeef, %eax\n"
	"	outl %eax, (%dx)\n"			/* exit 5: #GP-emulated OUT */
	"	hlt\n"					/* exit 6: HLT */
	"	cli\n"
	"	hlt\n"					/* exit 7: cli; hlt */
	"	wrfsbase %r14\n"
	"	wrgsbase %r15\n"
	"	xorl %eax, %eax\n"
	"	movl $8, %edi\n"
	"	syscall\n"				/* exit 8: fs/gs base changed by tenant */
	"	ud2\n"					/* exit 9: EXCEPTION #UD, no handler */

	/* Userspace round trip: one hypercall per RUN. */
	".globl t_rtt\n"
	"t_rtt:\n"
	"1:	xorl %eax, %eax\n"
	"	syscall\n"
	"	jmp 1b\n"

	/* In-kernel round trip: r12 SET_FAULT_HANDLER(r13) syscalls, then exit. */
	".globl t_krtt\n"
	"t_krtt:\n"
	"1:	movl $2, %eax\n"
	"	movq %r13, %rdi\n"
	"	syscall\n"
	"	decq %r12\n"
	"	jnz 1b\n"
	"	xorl %eax, %eax\n"
	"	syscall\n"
	"	jmp t_krtt\n"

	/* KVM-style port I/O round trip through the #GP emulation. */
	".globl t_outrtt\n"
	"t_outrtt:\n"
	"1:	outl %eax, (%dx)\n"
	"	jmp 1b\n"

	/* Write the address into every stride of [rdi, rdi+rsi), sum it back. */
	".globl t_touch\n"
	"t_touch:\n"
	"	movq %rdi, %r8\n"
	"	leaq (%rdi,%rsi), %r9\n"
	"1:	movq %r8, (%r8)\n"
	"	addq %rdx, %r8\n"
	"	cmpq %r9, %r8\n"
	"	jb 1b\n"
	"	xorl %r10d, %r10d\n"
	"	movq %rdi, %r8\n"
	"2:	addq (%r8), %r10\n"
	"	addq %rdx, %r8\n"
	"	cmpq %r9, %r8\n"
	"	jb 2b\n"
	"	movq %r10, %rbx\n"
	"	xorl %eax, %eax\n"
	"	movl $10, %edi\n"
	"	syscall\n"
	"	ud2\n"

	/*
	 * Returns that no shadow stack would accept: a ret without a call, then
	 * a call whose return address is popped. #CP (vector 21) if the VMM
	 * thread's U_CET.SH_STK_EN reached CPL3; hypercall 11 otherwise.
	 */
	".globl t_callret\n"
	"t_callret:\n"
	"	leaq 1f(%rip), %rax\n"
	"	pushq %rax\n"
	"	ret\n"
	"1:	call 2f\n"
	"2:	popq %rax\n"
	"	xorl %eax, %eax\n"
	"	movl $11, %edi\n"
	"	syscall\n"
	"	jmp t_callret\n"

	/*
	 * Tenant FPU state across in-kernel exits: load YMM0-15 from rbx, then
	 * r12 times an in-kernel syscall plus a store at r14 (advancing by r13),
	 * then store YMM0-15 at rbx + 512 and exit with hypercall 16.
	 */
	".globl t_fpu\n"
	"t_fpu:\n"
	"	vmovdqu 0(%rbx), %ymm0\n"
	"	vmovdqu 32(%rbx), %ymm1\n"
	"	vmovdqu 64(%rbx), %ymm2\n"
	"	vmovdqu 96(%rbx), %ymm3\n"
	"	vmovdqu 128(%rbx), %ymm4\n"
	"	vmovdqu 160(%rbx), %ymm5\n"
	"	vmovdqu 192(%rbx), %ymm6\n"
	"	vmovdqu 224(%rbx), %ymm7\n"
	"	vmovdqu 256(%rbx), %ymm8\n"
	"	vmovdqu 288(%rbx), %ymm9\n"
	"	vmovdqu 320(%rbx), %ymm10\n"
	"	vmovdqu 352(%rbx), %ymm11\n"
	"	vmovdqu 384(%rbx), %ymm12\n"
	"	vmovdqu 416(%rbx), %ymm13\n"
	"	vmovdqu 448(%rbx), %ymm14\n"
	"	vmovdqu 480(%rbx), %ymm15\n"
	"	movq %r14, %r8\n"
	"	movq %r12, %r9\n"
	"1:	movl $2, %eax\n"
	"	xorl %edi, %edi\n"
	"	syscall\n"				/* SET_FAULT_HANDLER(0): stays in the kernel */
	"	movq %r9, (%r8)\n"
	"	addq %r13, %r8\n"
	"	decq %r9\n"
	"	jnz 1b\n"
	"	vmovdqu %ymm0, 512(%rbx)\n"
	"	vmovdqu %ymm1, 544(%rbx)\n"
	"	vmovdqu %ymm2, 576(%rbx)\n"
	"	vmovdqu %ymm3, 608(%rbx)\n"
	"	vmovdqu %ymm4, 640(%rbx)\n"
	"	vmovdqu %ymm5, 672(%rbx)\n"
	"	vmovdqu %ymm6, 704(%rbx)\n"
	"	vmovdqu %ymm7, 736(%rbx)\n"
	"	vmovdqu %ymm8, 768(%rbx)\n"
	"	vmovdqu %ymm9, 800(%rbx)\n"
	"	vmovdqu %ymm10, 832(%rbx)\n"
	"	vmovdqu %ymm11, 864(%rbx)\n"
	"	vmovdqu %ymm12, 896(%rbx)\n"
	"	vmovdqu %ymm13, 928(%rbx)\n"
	"	vmovdqu %ymm14, 960(%rbx)\n"
	"	vmovdqu %ymm15, 992(%rbx)\n"
	"	xorl %eax, %eax\n"
	"	movl $16, %edi\n"
	"	syscall\n"
	"	ud2\n"

	/* Sum the qwords at every stride of [rdi, rdi+rsi) into rbx (read only). */
	".globl t_readloop\n"
	"t_readloop:\n"
	"	movq %rdi, %r8\n"
	"	leaq (%rdi,%rsi), %r9\n"
	"	xorl %ebx, %ebx\n"
	"1:	addq (%r8), %rbx\n"
	"	addq %rdx, %r8\n"
	"	cmpq %r9, %r8\n"
	"	jb 1b\n"
	"	xorl %eax, %eax\n"
	"	movl $15, %edi\n"
	"	syscall\n"
	"	ud2\n"

	/* Forever: write+read every stride of [rdi, rdi+rsi); r13 counts passes. */
	".globl t_touchloop\n"
	"t_touchloop:\n"
	"	movq %rdi, %r8\n"
	"	leaq (%rdi,%rsi), %r9\n"
	"1:	movq %r8, (%r8)\n"
	"	addq (%r8), %r10\n"
	"	addq %rdx, %r8\n"
	"	cmpq %r9, %r8\n"
	"	jb 1b\n"
	"	incq %r13\n"
	"	jmp t_touchloop\n"

	".globl t_read\n"
	"t_read:\n"
	"	movq (%rdi), %rbx\n"
	"	xorl %eax, %eax\n"
	"	movl $11, %edi\n"
	"	syscall\n"
	"	ud2\n"

	/* INVLPG(rdi, rsi pages) from the tenant, then hypercall 17. */
	".globl t_invlpg\n"
	"t_invlpg:\n"
	"	movl $1, %eax\n"
	"	syscall\n"
	"	xorl %eax, %eax\n"
	"	movl $17, %edi\n"
	"	syscall\n"
	"	ud2\n"

	".globl t_write\n"
	"t_write:\n"
	"	movq %rsi, (%rdi)\n"
	"	xorl %eax, %eax\n"
	"	movl $12, %edi\n"
	"	syscall\n"
	"	ud2\n"

	".globl t_exec\n"
	"t_exec:\n"
	"	call *%rdi\n"
	"	xorl %eax, %eax\n"
	"	movl $13, %edi\n"
	"	syscall\n"
	"	ud2\n"

	/* Mode B: read A, rewrite A's guest PTE, read again, INVLPG, read again. */
	".globl t_remap\n"
	"t_remap:\n"
	"	movq (%rdi), %rbx\n"
	"	movq %rdx, (%rsi)\n"
	"	movq (%rdi), %rbp\n"
	"	movq %rdi, %r12\n"
	"	movl $1, %eax\n"
	"	movl $1, %esi\n"
	"	syscall\n"				/* INVLPG(A, 1): stays in kernel */
	"	movq (%r12), %r13\n"
	"	xorl %eax, %eax\n"
	"	movl $14, %edi\n"
	"	syscall\n"
	"	ud2\n"

	/*
	 * Fault-handler test. r15 = handler, r14 = lazily committed address,
	 * r13 = result area. Every GPR gets a pattern before each trap.
	 */
	".globl t_fault_main\n"
	"t_fault_main:\n"
	"	movl $2, %eax\n"
	"	movq %r15, %rdi\n"
	"	syscall\n"				/* SET_FAULT_HANDLER */
	"	movabsq $0x1111111111111111, %rax\n"
	"	movabsq $0x2222222222222222, %rbx\n"
	"	movabsq $0x3333333333333333, %rcx\n"
	"	movabsq $0x4444444444444444, %rdx\n"
	"	movabsq $0x5555555555555555, %rsi\n"
	"	movabsq $0x6666666666666666, %rdi\n"
	"	movabsq $0x7777777777777777, %rbp\n"
	"	movabsq $0x8888888888888888, %r8\n"
	"	movabsq $0x9999999999999999, %r9\n"
	"	movabsq $0xaaaaaaaaaaaaaaaa, %r10\n"
	"	movabsq $0xbbbbbbbbbbbbbbbb, %r11\n"
	"	movq (%r14), %r12\n"			/* #PF -> handler commits -> retry */
	"	ud2\n"					/* #UD -> handler skips */
	"	movq %rax, 0(%r13)\n"
	"	movq %rbx, 8(%r13)\n"
	"	movq %rcx, 16(%r13)\n"
	"	movq %rdx, 24(%r13)\n"
	"	movq %rsi, 32(%r13)\n"
	"	movq %rdi, 40(%r13)\n"
	"	movq %rsp, 48(%r13)\n"
	"	movq %rbp, 56(%r13)\n"
	"	movq %r8, 64(%r13)\n"
	"	movq %r9, 72(%r13)\n"
	"	movq %r10, 80(%r13)\n"
	"	movq %r11, 88(%r13)\n"
	"	movq %r12, 96(%r13)\n"
	"	pushfq\n"
	"	popq %rax\n"
	"	movq %rax, 104(%r13)\n"
	"	xorl %edx, %edx\n"
	"	xorl %ecx, %ecx\n"
	"	movl $7, %eax\n"
	"	divq %rcx\n"				/* #DE -> handler skips 3 bytes */
	"	movq %rax, 112(%r13)\n"
	"	xorl %eax, %eax\n"
	"	movl $20, %edi\n"
	"	syscall\n"
	"	ud2\n"

	/* Wasm-style guard: touch r14 (unmapped) with a handler that traps. */
	".globl t_guard\n"
	"t_guard:\n"
	"	movl $2, %eax\n"
	"	movq %r15, %rdi\n"
	"	syscall\n"
	"	movabsq $0x1234567812345678, %rbx\n"
	"	movq (%r14), %rax\n"
	"	ud2\n"

	/* The CPL3 fault handler: rdi = &frame, rsp = &frame - 8. */
	".globl t_handler\n"
	"t_handler:\n"
	"	movq 0(%rdi), %rax\n"
	"	cmpq $14, %rax\n"
	"	je 3f\n"
	"	cmpq $6, %rax\n"
	"	je 1f\n"
	"	testq %rax, %rax\n"
	"	je 2f\n"
	"	movq %rax, %rsi\n"
	"	movl $0xee, %edi\n"
	"	xorl %eax, %eax\n"
	"	syscall\n"
	"	ud2\n"
	"1:	addq $2, 160(%rdi)\n"			/* frame.regs.rip += 2 (ud2) */
	"	movabsq $FIXTAB, %rcx\n"
	"	incq 40(%rcx)\n"
	"	xorl %esi, %esi\n"
	"	movl $3, %eax\n"
	"	syscall\n"				/* FAULT_RETURN(frame, 0) */
	"2:	addq $3, 160(%rdi)\n"			/* div %rcx */
	"	movabsq $FIXTAB, %rcx\n"
	"	incq 48(%rcx)\n"
	"	xorl %esi, %esi\n"
	"	movl $3, %eax\n"
	"	syscall\n"
	"3:	movq 16(%rdi), %rsi\n"			/* cr2 */
	"	movq %rsi, %rax\n"
	"	andq $-4096, %rax\n"
	"	movabsq $FIXTAB, %rcx\n"
	"	cmpq 0(%rcx), %rax\n"
	"	jne 4f\n"
	"	movq 8(%rcx), %rdx\n"			/* guest PTE address */
	"	movq 16(%rcx), %rax\n"			/* guest PTE value */
	"	movq %rax, (%rdx)\n"
	"	incq 32(%rcx)\n"
	"	movl $3, %eax\n"
	"	syscall\n"				/* FAULT_RETURN(frame, cr2) */
	"4:	movq 24(%rcx), %rax\n"			/* trap: resume at the landing pad */
	"	movq %rax, 160(%rdi)\n"
	"	movq %rsi, 72(%rdi)\n"			/* regs.rdi = cr2 */
	"	movq %rdi, %rax\n"
	"	andq $-16, %rax\n"
	"	movq %rax, 80(%rdi)\n"			/* regs.rsp = frame & ~15 */
	"	xorl %esi, %esi\n"
	"	movl $3, %eax\n"
	"	syscall\n"

	".globl t_trap_landing\n"
	"t_trap_landing:\n"
	"	movq %rdi, %rsi\n"
	"	xorl %eax, %eax\n"
	"	movl $21, %edi\n"
	"	syscall\n"
	"	ud2\n"

	/* Spin forever: rbx counts, r13 collects TSC_AUX CPU numbers. */
	".globl t_spin\n"
	"t_spin:\n"
	"1:	incq %rbx\n"
	"	testl $0xfffff, %ebx\n"
	"	jnz 1b\n"
	"	rdtscp\n"
	"	andl $63, %ecx\n"
	"	btsq %rcx, %r13\n"
	"	jmp 1b\n"

	/* Benchmark wrappers: call *r15(rdi = data, rsi = iterations), result in rbx. */
	".globl t_bench\n"
	"t_bench:\n"
	"	call *%r15\n"
	"	movq %rax, %rbx\n"
	"	xorl %eax, %eax\n"
	"	movl $30, %edi\n"
	"	syscall\n"
	"	jmp t_bench\n"

	/* Same, for a CPL0 KVM guest: exits through port 0x30. */
	".globl k_bench\n"
	"k_bench:\n"
	"	call *%r15\n"
	"	movq %rax, %rbx\n"
	"	movl $0x30, %edx\n"
	"	outl %eax, (%dx)\n"
	"	jmp k_bench\n"

	/* KVM in-kernel exit round trip: r12 CPUIDs, then exit through port 0x31. */
	".globl k_cpuid\n"
	"k_cpuid:\n"
	"	movq %r12, %r13\n"
	"1:	xorl %eax, %eax\n"
	"	cpuid\n"
	"	decq %r13\n"
	"	jnz 1b\n"
	"	movl $0x31, %edx\n"
	"	outl %eax, (%dx)\n"
	"	jmp k_cpuid\n"

	".balign 64\n"
	".globl tenant_blob_end\n"
	"tenant_blob_end:\n"
	".popsection\n");

#endif /* RING_TEST_UTIL_H */
