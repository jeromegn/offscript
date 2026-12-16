// SPDX-License-Identifier: MIT
/*
 * Correctness and stress suite for /dev/offscript-ring.
 *
 *   ring_stress_test [test...]      (default: all)
 *
 * Tests: api regs regs_copy rtt paging wx inval modeb faults spin1 timer perf
 *        cow alias unmap kill churn errors shstk leaks
 * Exit status is the number of failed checks (0 = pass).
 */
#include "ring_test_util.h"

#include <linux/perf_event.h>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <sys/wait.h>

static int failures;
static bool thp_available;

#define CHECK(cond, ...)                                                      \
	do {                                                                  \
		if (!(cond)) {                                                \
			printf("    FAIL %s:%d: %s: ", __func__, __LINE__, #cond); \
			printf(__VA_ARGS__);                                  \
			printf("\n");                                         \
			failures++;                                           \
		}                                                             \
	} while (0)

struct vm {
	int fd;
	bool mmap_mode;
	struct offscript_ring_run *run;
	struct offscript_ring_run copy;
	uint8_t *code, *data;
};

static void vm_open(struct vm *vm, bool mmap_mode, uint32_t code_flags)
{
	memset(vm, 0, sizeof(*vm));
	vm->fd = ring_open();
	if (vm->fd < 0)
		die("open /dev/offscript-ring");
	vm->mmap_mode = mmap_mode;
	if (mmap_mode) {
		vm->run = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, vm->fd, 0);
		if (vm->run == MAP_FAILED)
			die("mmap run");
	} else {
		vm->run = &vm->copy;
	}
	vm->code = alloc_guest_mem(CODE_SIZE, false);
	vm->data = alloc_guest_mem(DATA_SIZE, false);
	memcpy(vm->code, tenant_blob_start, tenant_blob_end - tenant_blob_start);
	if (ring_set_slot(vm->fd, 0, CODE_GPA, CODE_SIZE, vm->code, code_flags))
		die("slot 0");
	if (ring_set_slot(vm->fd, 1, DATA_GPA, DATA_SIZE, vm->data, 0))
		die("slot 1");
}

static void vm_close(struct vm *vm)
{
	if (vm->mmap_mode)
		munmap(vm->run, 4096);
	close(vm->fd);
	munmap(vm->code, CODE_SIZE);
	munmap(vm->data, DATA_SIZE);
}

static void vm_entry(struct vm *vm, const uint8_t *sym)
{
	memset(&vm->run->regs, 0, sizeof(vm->run->regs));
	vm->run->regs.rip = TENANT_RIP(sym);
	vm->run->regs.rsp = STACK_TOP;
	vm->run->regs.rflags = 0x202;
}

static int vm_run(struct vm *vm)
{
	if (vm->mmap_mode)
		return ioctl(vm->fd, OFFSCRIPT_RING_RUN_MMAP, 0);
	return ioctl(vm->fd, OFFSCRIPT_RING_RUN, &vm->copy);
}

/* Run and expect a hypercall with @op. */
static bool run_expect_hc(struct vm *vm, unsigned int op)
{
	int r = vm_run(vm);

	if (r) {
		printf("    run failed r=%d errno=%d exit=%u\n", r, errno, vm->run->exit_reason);
		return false;
	}
	if (vm->run->exit_reason != OFFSCRIPT_RING_EXIT_HYPERCALL || vm->run->hypercall_port != op) {
		printf("    expected hypercall %u, got exit %u port %u vec %u err %#llx addr %#llx rip %#llx\n",
		       op, vm->run->exit_reason, vm->run->hypercall_port, vm->run->exception_vector,
		       (unsigned long long)vm->run->exception_error_code,
		       (unsigned long long)vm->run->fault_addr, (unsigned long long)vm->run->regs.rip);
		return false;
	}
	return true;
}

static bool run_expect(struct vm *vm, unsigned int reason)
{
	int r = vm_run(vm);

	if (r || vm->run->exit_reason != reason) {
		printf("    expected exit %u, got r=%d exit %u port %u vec %u err %#llx addr %#llx rip %#llx\n",
		       reason, r, vm->run->exit_reason, vm->run->hypercall_port,
		       vm->run->exception_vector, (unsigned long long)vm->run->exception_error_code,
		       (unsigned long long)vm->run->fault_addr, (unsigned long long)vm->run->regs.rip);
		return false;
	}
	return true;
}

/* ------------------------------------------------------------------------ */

static void test_api(void)
{
	int fd = ring_open();

	CHECK(fd >= 0, "open");
	CHECK(ioctl(fd, OFFSCRIPT_RING_GET_API_VERSION, 0) == 1, "version");
	CHECK(OFFSCRIPT_RING_RUN == 0xc0f0af04UL, "RUN ioctl number %#lx", (unsigned long)OFFSCRIPT_RING_RUN);
	CHECK(sizeof(struct offscript_ring_run) == 240, "run size");
	close(fd);
}

static void test_regs_mode(bool mmap_mode)
{
	static const uint64_t pat[16] = {
		0, 0x0101010101010101ULL, 0x0202020202020202ULL, 0x0303030303030303ULL,
		0x0404040404040404ULL, 1 /* rdi = op 1 */, STACK_TOP - 64, 0x0707070707070707ULL,
		0x0808080808080808ULL, 0x0909090909090909ULL, 0x0a0a0a0a0a0a0a0aULL,
		0x0b0b0b0b0b0b0b0bULL, 0x0c0c0c0c0c0c0c0cULL, 0x0d0d0d0d0d0d0d0dULL,
		0x0e0e0e0e0e0e0e0eULL, 0x0f0f0f0f0f0f0f0fULL,
	};
	struct vm vm;
	__u64 *r;
	uint64_t syscall_rip;
	uint8_t *ymm = NULL;
	uint64_t fs = DATA_GPA + 0x100, gs = DATA_GPA + 0x200;
	int i;

	vm_open(&vm, mmap_mode, OFFSCRIPT_RING_MEM_EXECUTABLE | OFFSCRIPT_RING_MEM_READONLY);
	vm_entry(&vm, t_regs);
	r = &vm.run->regs.rax;
	for (i = 0; i < 16; i++)
		r[i] = pat[i];
	vm.run->regs.rbx = DATA_GPA + 0x1000;		/* YMM area */
	vm.run->regs.r14 = DATA_GPA + 0x300;		/* new fs base */
	vm.run->regs.r15 = DATA_GPA + 0x400;		/* new gs base */
	vm.run->regs.fs_base = fs;
	vm.run->regs.gs_base = gs;
	vm.run->regs.rflags = 0x202 | 0x1 | 0x40 | 0x800;	/* CF ZF OF */
	*(uint64_t *)(vm.data + 0x100) = 0xf5f5f5f5f5f5f5f5ULL;
	*(uint64_t *)(vm.data + 0x200) = 0x6a6a6a6a6a6a6a6aULL;
	*(uint64_t *)(vm.data + 0x208) = 0x6b6b6b6b6b6b6b6bULL;
	ymm = vm.data + 0x1000;
	for (i = 0; i < 512; i++)
		ymm[i] = (uint8_t)(i * 7 + 3);

	syscall_rip = TENANT_RIP(t_regs) + 2;
	if (run_expect_hc(&vm, 1)) {
		for (i = 0; i < 16; i++) {
			uint64_t want = pat[i];

			if (i == 1)
				want = DATA_GPA + 0x1000;
			if (i == 2)		/* rcx = RIP after syscall */
				want = syscall_rip;
			if (i == 11)		/* r11 = RFLAGS */
				continue;
			if (i == 14)
				want = DATA_GPA + 0x300;
			if (i == 15)
				want = DATA_GPA + 0x400;
			CHECK(r[i] == want, "gpr %d = %#llx want %#llx", i, (unsigned long long)r[i],
			      (unsigned long long)want);
		}
		CHECK((vm.run->regs.r11 & 0xa43) == 0xa43,
		      "r11 rflags %#llx", (unsigned long long)vm.run->regs.r11);
		CHECK(vm.run->regs.rip == syscall_rip, "rip %#llx", (unsigned long long)vm.run->regs.rip);
		CHECK(vm.run->regs.fs_base == fs && vm.run->regs.gs_base == gs, "fs/gs bases");
	}
	if (run_expect_hc(&vm, 2)) {
		CHECK(vm.run->regs.r8 == 0xf5f5f5f5f5f5f5f5ULL, "fs:0 %#llx", (unsigned long long)vm.run->regs.r8);
		CHECK(vm.run->regs.r9 == 0x6a6a6a6a6a6a6a6aULL, "gs:0 %#llx", (unsigned long long)vm.run->regs.r9);
		CHECK(vm.run->regs.r10 == 0x6b6b6b6b6b6b6b6bULL, "gs:8 %#llx", (unsigned long long)vm.run->regs.r10);
	}
	if (run_expect_hc(&vm, 3)) {
		/* The VMM uses its own YMM registers between runs; the tenant's must survive. */
		uint8_t junk[32] __attribute__((aligned(32)));
		uint8_t back[32] __attribute__((aligned(32)));

		memset(junk, 0x5a, sizeof(junk));
		__asm__ volatile("vmovdqa %1, %%ymm0\n\tvmovdqa %1, %%ymm7\n\tvmovdqa %1, %%ymm15\n\t"
				 "vpxor %%ymm1, %%ymm1, %%ymm1\n\t"
				 "vmovdqa %%ymm15, %0"
				 : "=m"(back) : "m"(junk) : "xmm0", "xmm1", "xmm7", "xmm15");
		CHECK(back[0] == 0x5a, "host ymm");
	}
	if (run_expect_hc(&vm, 4))
		CHECK(!memcmp(ymm, ymm + 512, 512), "tenant YMM0-15 not preserved across userspace exits");
	if (run_expect_hc(&vm, 0x1234))
		CHECK(vm.run->hypercall_arg == 0xdeadbeef, "out arg %#x", vm.run->hypercall_arg);
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_HLT), "hlt");
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_HLT), "cli;hlt");
	if (run_expect_hc(&vm, 8))
		CHECK(vm.run->regs.fs_base == DATA_GPA + 0x300 && vm.run->regs.gs_base == DATA_GPA + 0x400,
		      "tenant wrfsbase/wrgsbase: fs %#llx gs %#llx",
		      (unsigned long long)vm.run->regs.fs_base, (unsigned long long)vm.run->regs.gs_base);
	if (run_expect(&vm, OFFSCRIPT_RING_EXIT_EXCEPTION))
		CHECK(vm.run->exception_vector == 6, "ud2 vector %u", vm.run->exception_vector);
	vm_close(&vm);
}

static void test_regs(void)
{
	test_regs_mode(true);
}

static void test_regs_copy(void)
{
	test_regs_mode(false);
}

static void test_rtt(void)
{
	struct vm vm;
	const int n = 100000;
	uint64_t t0, t1;
	int i, bad = 0;

	vm_open(&vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE);
	vm_entry(&vm, t_rtt);
	for (i = 0; i < 1000; i++)
		bad += vm_run(&vm) != 0;
	t0 = now_ns();
	for (i = 0; i < n; i++)
		bad += vm_run(&vm) != 0 || vm.run->exit_reason != OFFSCRIPT_RING_EXIT_HYPERCALL;
	t1 = now_ns();
	CHECK(!bad, "%d bad round trips", bad);
	printf("    syscall hypercall -> VMM -> tenant: %.0f ns/round trip\n", (double)(t1 - t0) / n);

	vm_entry(&vm, t_krtt);
	vm.run->regs.r12 = n;
	vm.run->regs.r13 = 0;
	t0 = now_ns();
	CHECK(run_expect_hc(&vm, 0), "krtt");
	t1 = now_ns();
	printf("    in-kernel syscall (SET_FAULT_HANDLER) round trip: %.0f ns\n", (double)(t1 - t0) / n);

	vm_entry(&vm, t_outrtt);
	vm.run->regs.rdx = 0x10;
	for (i = 0; i < 1000; i++)
		bad += vm_run(&vm) != 0;
	t0 = now_ns();
	for (i = 0; i < n; i++)
		bad += vm_run(&vm) != 0 || vm.run->hypercall_port != 0x10;
	t1 = now_ns();
	CHECK(!bad, "%d bad OUT round trips", bad);
	printf("    OUT (#GP-emulated) -> VMM -> tenant: %.0f ns/round trip\n", (double)(t1 - t0) / n);
	vm_close(&vm);
}

static void touch_and_check(struct vm *vm, uint8_t *hva, uint64_t gpa, uint64_t size, uint64_t stride)
{
	uint64_t sum = 0, a, last = (size - 1) / stride * stride;

	for (a = gpa; a < gpa + size; a += stride)
		sum += a;
	vm_entry(vm, t_touch);
	vm->run->regs.rdi = gpa;
	vm->run->regs.rsi = size;
	vm->run->regs.rdx = stride;
	if (run_expect_hc(vm, 10)) {
		CHECK(vm->run->regs.rbx == sum, "sum %#llx want %#llx",
		      (unsigned long long)vm->run->regs.rbx, (unsigned long long)sum);
		CHECK(*(uint64_t *)(hva + last) == gpa + last, "host view of tenant write");
	}
}

static void test_paging(void)
{
	const uint64_t big = 64ULL << 20, small = 16ULL << 20;
	struct vm vm;
	uint8_t *bh, *sh;
	uint64_t pf0, pf2m0;
	long pinned;

	vm_open(&vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE | OFFSCRIPT_RING_MEM_READONLY);
	bh = alloc_guest_mem(big, true);
	sh = alloc_guest_mem(small, false);
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, big, bh, 0), "slot 2");
	CHECK(!ring_set_slot(vm.fd, 3, SMALL_GPA, small, sh, 0), "slot 3");

	pf0 = vm.run->hw_pf_resolved;
	pf2m0 = vm.run->hw_pf_2m_installed;
	touch_and_check(&vm, bh, BIG_GPA, big, 4096);
	printf("    THP slot: %llu faults resolved, %llu 2 MiB leaves\n",
	       (unsigned long long)(vm.run->hw_pf_resolved - pf0),
	       (unsigned long long)(vm.run->hw_pf_2m_installed - pf2m0));
	if (thp_available)
		CHECK(vm.run->hw_pf_2m_installed - pf2m0 >= 16, "2 MiB leaves: %llu",
		      (unsigned long long)(vm.run->hw_pf_2m_installed - pf2m0));
	/* Second pass: everything is mapped, no new faults. */
	pf0 = vm.run->hw_pf_resolved;
	touch_and_check(&vm, bh, BIG_GPA, big, 4096);
	CHECK(vm.run->hw_pf_resolved - pf0 <= 4, "refaults on second pass: %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

	pf0 = vm.run->hw_pf_resolved;
	pf2m0 = vm.run->hw_pf_2m_installed;
	touch_and_check(&vm, sh, SMALL_GPA, small, 4096);
	CHECK(vm.run->hw_pf_resolved - pf0 >= small / 4096, "4K faults %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	CHECK(vm.run->hw_pf_2m_installed == pf2m0, "no 2M leaves for NOHUGEPAGE memory");

	/* Tenant sees host writes to pinned pages and vice versa. */
	*(uint64_t *)(sh + 0x5008) = 0xabcdef0123456789ULL;
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = SMALL_GPA + 0x5008;
	if (run_expect_hc(&vm, 11))
		CHECK(vm.run->regs.rbx == 0xabcdef0123456789ULL, "read %#llx", (unsigned long long)vm.run->regs.rbx);

	pinned = sysfs_param("pinned_pages");
	CHECK(pinned >= (long)((big + small) / 4096), "pinned_pages %ld", pinned);
	vm_close(&vm);
	munmap(bh, big);
	munmap(sh, small);
	CHECK(sysfs_param("pinned_pages") == 0, "pinned after close %ld", sysfs_param("pinned_pages"));
}

static void test_wx(void)
{
	struct vm vm;

	vm_open(&vm, false, OFFSCRIPT_RING_MEM_EXECUTABLE | OFFSCRIPT_RING_MEM_READONLY);
	/* Write to read-only code. */
	vm_entry(&vm, t_write);
	vm.run->regs.rdi = CODE_GPA + 0x10;
	vm.run->regs.rsi = 1;
	if (run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT))
		CHECK(vm.run->fault_addr == CODE_GPA + 0x10 && (vm.run->exception_error_code & 2),
		      "addr %#llx err %#llx", (unsigned long long)vm.run->fault_addr,
		      (unsigned long long)vm.run->exception_error_code);
	/* Execute from non-executable data. */
	vm.data[0x800] = 0xc3;
	vm_entry(&vm, t_exec);
	vm.run->regs.rdi = DATA_GPA + 0x800;
	if (run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT))
		CHECK(vm.run->fault_addr == DATA_GPA + 0x800 && (vm.run->exception_error_code & 0x10),
		      "addr %#llx err %#llx", (unsigned long long)vm.run->fault_addr,
		      (unsigned long long)vm.run->exception_error_code);
	/* Outside every slot. */
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0x50000000;
	if (run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT))
		CHECK(vm.run->fault_addr == 0x50000000, "addr %#llx", (unsigned long long)vm.run->fault_addr);
	/* Kernel half: U/S=0 everywhere, including the trampoline. */
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0xffffffff81000000ULL;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "kernel read");
	/* Executable data in the same slot as code: data slot is NX even after a write. */
	vm_entry(&vm, t_write);
	vm.run->regs.rdi = DATA_GPA + 0x900;
	vm.run->regs.rsi = 0xc3;
	CHECK(run_expect_hc(&vm, 12), "data write");
	vm_entry(&vm, t_exec);
	vm.run->regs.rdi = DATA_GPA + 0x900;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "exec after write");
	/* Executable slot: call a `ret` placed in code memory by the VMM. */
	vm.code[0x8000] = 0xc3;
	vm_entry(&vm, t_exec);
	vm.run->regs.rdi = CODE_GPA + 0x8000;
	CHECK(run_expect_hc(&vm, 13), "exec code");
	vm_close(&vm);
}

static void test_inval(void)
{
	const uint64_t big = 8ULL << 20;
	struct vm vm;
	uint8_t *bh, *nh;

	vm_open(&vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE);
	bh = alloc_guest_mem(big, true);
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, big, bh, 0), "slot");
	touch_and_check(&vm, bh, BIG_GPA, big, 4096);
	CHECK(sysfs_param("pinned_pages") > 0, "pinned");

	/* L1 CoW reset: swap the memory behind the slot, then drop everything. */
	nh = mmap(bh, big, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
	CHECK(nh == bh, "remap");
	madvise(bh, big, MADV_HUGEPAGE);
	*(uint64_t *)(bh + 0x1000) = 0x1111;
	*(uint64_t *)(bh + 0x600000) = 0x2222;
	/* Partial: only the first 2 MiB window. */
	CHECK(!ring_inval(vm.fd, BIG_GPA, 0x1000), "inval range");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = BIG_GPA + 0x1000;
	if (run_expect_hc(&vm, 11))
		CHECK(vm.run->regs.rbx == 0x1111, "after partial inval: %#llx", (unsigned long long)vm.run->regs.rbx);
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = BIG_GPA + 0x600000;
	if (run_expect_hc(&vm, 11))
		CHECK(vm.run->regs.rbx == BIG_GPA + 0x600000, "outside the range stays mapped: %#llx",
		      (unsigned long long)vm.run->regs.rbx);
	/* Full reset. */
	CHECK(!ring_inval(vm.fd, 0, ~0ULL), "inval all");
	CHECK(sysfs_param("pinned_pages") == 0, "pinned after inval all: %ld", sysfs_param("pinned_pages"));
	CHECK(sysfs_param("table_pages") == 1, "tables after inval all (PML4 only): %ld",
	      sysfs_param("table_pages"));
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = BIG_GPA + 0x600000;
	if (run_expect_hc(&vm, 11))
		CHECK(vm.run->regs.rbx == 0x2222, "after inval all: %#llx", (unsigned long long)vm.run->regs.rbx);
	vm_close(&vm);
	munmap(bh, big);
}

/* ------------------------------------------------------------------------ */
/* Mode B: the tenant's own 4-level page table at PML4_GPA.                   */

#define PT_BASE		0x300000ULL	/* page tables inside the data slot */
#define G_P		0x1ULL
#define G_RW		0x2ULL
#define G_PS		0x80ULL
#define G_NX		(1ULL << 63)

struct gpt {
	struct vm *vm;
	uint64_t next;
};

static uint64_t *gpa_ptr(struct vm *vm, uint64_t gpa)
{
	return (uint64_t *)(vm->data + (gpa - DATA_GPA));
}

static uint64_t gpt_alloc(struct gpt *g)
{
	uint64_t a = g->next;

	g->next += 4096;
	memset(gpa_ptr(g->vm, a), 0, 4096);
	return a;
}

/* Map one leaf of @level (1 = 4K, 2 = 2M); returns the GPA of the entry. */
static uint64_t gpt_map(struct gpt *g, uint64_t gva, uint64_t entry, int level)
{
	uint64_t table = PT_BASE;
	int l;

	for (l = 4; l > level; l--) {
		uint64_t *e = gpa_ptr(g->vm, table + ((gva >> (12 + 9 * (l - 1))) & 511) * 8);

		if (!(*e & G_P))
			*e = gpt_alloc(g) | G_P | G_RW;
		table = *e & 0x000ffffffffff000ULL;
	}
	table += ((gva >> (12 + 9 * (level - 1))) & 511) * 8;
	*gpa_ptr(g->vm, table) = entry;
	return table;
}

static void modeb_setup(struct vm *vm, struct gpt *g, uint8_t **bh, uint8_t **sh)
{
	uint64_t a, pml4 = PT_BASE;

	vm_open(vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE);
	*bh = alloc_guest_mem(8ULL << 20, true);
	*sh = alloc_guest_mem(1ULL << 20, false);
	CHECK(!ring_set_slot(vm->fd, 2, BIG_GPA, 8ULL << 20, *bh, 0), "slot 2");
	CHECK(!ring_set_slot(vm->fd, 3, SMALL_GPA, 1ULL << 20, *sh, 0), "slot 3");
	g->vm = vm;
	g->next = PT_BASE;
	gpt_alloc(g);
	for (a = 0; a < CODE_SIZE; a += 4096)
		gpt_map(g, CODE_GPA + a, (CODE_GPA + a) | G_P, 1);
	for (a = 0; a < DATA_SIZE; a += 4096)
		gpt_map(g, DATA_GPA + a, (DATA_GPA + a) | G_P | G_RW | G_NX, 1);
	CHECK(!ioctl(vm->fd, OFFSCRIPT_RING_SET_GUEST_PML4, &pml4), "SET_GUEST_PML4");
}

static void test_modeb(void)
{
	struct vm vm;
	struct gpt g;
	uint8_t *bh, *sh;
	uint64_t a, pte, sum = 0, pf2m0;

	modeb_setup(&vm, &g, &bh, &sh);
	/* 0x4000_0000: one guest 2 MiB leaf. 0x4020_0000: 512 guest 4K leaves. */
	gpt_map(&g, 0x40000000, BIG_GPA | G_P | G_RW | G_PS | G_NX, 2);
	for (a = 0; a < 0x200000; a += 4096)
		gpt_map(&g, 0x40200000 + a, (BIG_GPA + 0x200000 + a) | G_P | G_RW | G_NX, 1);
	/* 0x4040_0000: forged GPA, not present, read-only. */
	gpt_map(&g, 0x40400000, 0x900000000ULL | G_P | G_RW, 1);
	gpt_map(&g, 0x40401000, 0, 1);
	gpt_map(&g, 0x40402000, SMALL_GPA | G_P | G_NX, 1);
	/* A table whose next level is outside every slot. */
	{
		/* Point the PD entry for 0x4080_0000 at a forged table GPA. */
		uint64_t pdpt = *gpa_ptr(&vm, PT_BASE) & 0x000ffffffffff000ULL;
		uint64_t pd = *gpa_ptr(&vm, pdpt + 8) & 0x000ffffffffff000ULL;

		*gpa_ptr(&vm, pd + 4 * 8) = 0x7700000000ULL | G_P | G_RW;
	}

	pf2m0 = vm.run->hw_pf_2m_installed;
	vm_entry(&vm, t_touch);
	vm.run->regs.rdi = 0x40000000;
	vm.run->regs.rsi = 0x400000;
	vm.run->regs.rdx = 4096;
	for (a = 0x40000000; a < 0x40400000; a += 4096)
		sum += a;
	if (run_expect_hc(&vm, 10))
		CHECK(vm.run->regs.rbx == sum, "mode B touch sum");
	CHECK(*(uint64_t *)(bh + 0x1000) == 0x40001000, "guest 2M leaf -> slot memory");
	CHECK(*(uint64_t *)(bh + 0x201000) == 0x40201000, "guest 4K leaf -> slot memory");
	if (thp_available)
		CHECK(vm.run->hw_pf_2m_installed - pf2m0 == 1, "2M leaves %llu",
		      (unsigned long long)(vm.run->hw_pf_2m_installed - pf2m0));

	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0x40400000;
	if (run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT))
		CHECK(vm.run->fault_addr == 0x40400000, "forged GPA rejected");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0x40800000;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "forged table GPA rejected");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0x40401000;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "not present");
	*(uint64_t *)sh = 0x5151;
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0x40402000;
	if (run_expect_hc(&vm, 11))
		CHECK(vm.run->regs.rbx == 0x5151, "guest RO read");
	vm_entry(&vm, t_write);
	vm.run->regs.rdi = 0x40402000;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "guest RO write must fault");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0x50000000;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "unmapped GVA");

	/* INVLPG: the tenant rewrites a present PTE and invalidates it itself. */
	*(uint64_t *)(bh + 0x200000) = 0x01d;
	*(uint64_t *)(bh + 0x201000) = 0x0e3;
	pte = gpt_map(&g, 0x40200000, (BIG_GPA + 0x200000) | G_P | G_RW | G_NX, 1);
	vm_entry(&vm, t_remap);
	vm.run->regs.rdi = 0x40200000;
	vm.run->regs.rsi = pte;			/* identity-mapped data slot */
	vm.run->regs.rdx = (BIG_GPA + 0x201000) | G_P | G_RW | G_NX;
	if (run_expect_hc(&vm, 14)) {
		CHECK(vm.run->regs.rbx == 0x01d, "before %#llx", (unsigned long long)vm.run->regs.rbx);
		CHECK(vm.run->regs.rbp == 0x01d, "stale until INVLPG %#llx", (unsigned long long)vm.run->regs.rbp);
		CHECK(vm.run->regs.r13 == 0x0e3, "after INVLPG %#llx", (unsigned long long)vm.run->regs.r13);
	}

	/* SET_GUEST_PML4 back to 0 = mode A: GVA 0x4000_0000 is now unmapped (no slot). */
	a = 0;
	CHECK(!ioctl(vm.fd, OFFSCRIPT_RING_SET_GUEST_PML4, &a), "mode A");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0x40000000;
	if (run_expect_hc(&vm, 11))
		CHECK(vm.run->regs.rbx == BIG_GPA, "mode A identity read %#llx", (unsigned long long)vm.run->regs.rbx);
	vm_close(&vm);
	munmap(bh, 8ULL << 20);
	munmap(sh, 1ULL << 20);
}

static void test_faults(void)
{
	struct vm vm;
	struct gpt g;
	uint8_t *bh, *sh;
	uint64_t *fix, *res, pte;

	modeb_setup(&vm, &g, &bh, &sh);
	pte = gpt_map(&g, 0x40401000, 0, 1);
	fix = gpa_ptr(&vm, FIXTAB_GPA);
	memset(fix, 0, 64);
	fix[0] = 0x40401000;
	fix[1] = pte;
	fix[2] = (SMALL_GPA + 0x2000) | G_P | G_RW | G_NX;
	fix[3] = TENANT_RIP(t_trap_landing);
	*(uint64_t *)(sh + 0x2008) = 0xc0ffee;
	res = gpa_ptr(&vm, DATA_GPA + 0x1000);
	memset(res, 0, 256);

	vm_entry(&vm, t_fault_main);
	vm.run->regs.r15 = TENANT_RIP(t_handler);
	vm.run->regs.r14 = 0x40401008;
	vm.run->regs.r13 = DATA_GPA + 0x1000;
	if (run_expect_hc(&vm, 20)) {
		static const uint64_t want[12] = {
			0x1111111111111111ULL, 0x2222222222222222ULL, 0x3333333333333333ULL,
			0x4444444444444444ULL, 0x5555555555555555ULL, 0x6666666666666666ULL,
			STACK_TOP, 0x7777777777777777ULL, 0x8888888888888888ULL,
			0x9999999999999999ULL, 0xaaaaaaaaaaaaaaaaULL, 0xbbbbbbbbbbbbbbbbULL,
		};
		for (int i = 0; i < 12; i++)
			CHECK(res[i] == want[i], "reg %d after #PF+#UD vectoring: %#llx want %#llx", i,
			      (unsigned long long)res[i], (unsigned long long)want[i]);
		CHECK(res[12] == 0xc0ffee, "demand-committed load %#llx", (unsigned long long)res[12]);
		CHECK(res[13] & 0x200, "IF in rflags %#llx", (unsigned long long)res[13]);
		CHECK(res[14] == 7, "#DE skipped, rax %#llx", (unsigned long long)res[14]);
		CHECK(fix[4] == 1 && fix[5] == 1 && fix[6] == 1, "handler counts pf=%llu ud=%llu de=%llu",
		      (unsigned long long)fix[4], (unsigned long long)fix[5], (unsigned long long)fix[6]);
		CHECK(vm.run->cpl3_faults_vectored == 3, "vectored %llu",
		      (unsigned long long)vm.run->cpl3_faults_vectored);
		CHECK(vm.run->cpl3_fault_handler_rip == TENANT_RIP(t_handler), "handler rip reported");
	}

	/* Wasm-style guard page: handler turns the fault into a trap landing. */
	vm_entry(&vm, t_guard);
	vm.run->regs.r15 = TENANT_RIP(t_handler);
	vm.run->regs.r14 = 0x40400000 + 0x1000 * 7;	/* unmapped in the guest table */
	if (run_expect_hc(&vm, 21))
		CHECK(vm.run->regs.rsi == 0x40407000, "trap cr2 %#llx", (unsigned long long)vm.run->regs.rsi);

	/* Handler preset by the VMM (snapshot resume), then cleared: plain exits. */
	vm_entry(&vm, t_read);
	vm.run->cpl3_fault_handler_rip = TENANT_RIP(t_trap_landing);
	vm.run->regs.rdi = 0x40409000;
	if (run_expect_hc(&vm, 21)) {
		uint64_t f = vm.run->regs.rsi;

		CHECK(f >= DATA_GPA && f < STACK_TOP && *gpa_ptr(&vm, f) == 14 &&
		      *gpa_ptr(&vm, f + 16) == 0x40409000, "preset handler frame at %#llx",
		      (unsigned long long)f);
	}
	vm.run->cpl3_fault_handler_rip = 0;
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = 0x40409000;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "no handler");
	vm_close(&vm);
	munmap(bh, 8ULL << 20);
	munmap(sh, 1ULL << 20);
}

/* ------------------------------------------------------------------------ */
/* Timer IRQ / preemption / signal / NMI stress                               */

struct spinner {
	pthread_t thread;
	pid_t tid;
	struct vm vm;
	int perf_fd;
	void *perf_map;
	volatile int phase;
	int rc[3];
	int err[3];
	uint64_t counts[3];
	uint64_t cpus;
	bool use_perf;
};

static volatile int stop_storm;

static void on_signal(int sig)
{
	(void)sig;
}

static void *storm_thread(void *arg)
{
	(void)arg;
	while (!stop_storm) {
		/* Each munmap of a page touched here shoots down TLBs on every CPU running this mm. */
		volatile uint8_t *p = mmap(NULL, 8192, PROT_READ | PROT_WRITE,
					   MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);

		if (p != MAP_FAILED) {
			p[0] = 1;
			p[4096] = 2;
			mprotect((void *)p, 8192, PROT_READ);
			munmap((void *)p, 8192);
		}
	}
	return NULL;
}

static int perf_open_self(void)
{
	struct perf_event_attr attr;

	memset(&attr, 0, sizeof(attr));
	attr.size = sizeof(attr);
	attr.type = PERF_TYPE_HARDWARE;
	attr.config = PERF_COUNT_HW_CPU_CYCLES;
	attr.sample_period = 20000000;
	attr.sample_type = PERF_SAMPLE_IP;
	attr.exclude_hv = 1;
	attr.disabled = 0;
	return syscall(SYS_perf_event_open, &attr, 0, -1, -1, 0);
}

static void *spinner_thread(void *arg)
{
	struct spinner *s = arg;
	struct sigevent sev;
	struct itimerspec its = { .it_value = { .tv_nsec = 500000000 } };
	timer_t timer;
	int r;

	s->tid = syscall(SYS_gettid);
	vm_open(&s->vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE);
	vm_entry(&s->vm, t_spin);
	if (s->use_perf) {
		s->perf_fd = perf_open_self();
		if (s->perf_fd >= 0)
			s->perf_map = mmap(NULL, 9 * 4096, PROT_READ | PROT_WRITE, MAP_SHARED, s->perf_fd, 0);
	}

	/* Phase 0: 500 ms of CPL3 compute ended by a thread-directed SIGALRM. */
	memset(&sev, 0, sizeof(sev));
	sev.sigev_notify = SIGEV_THREAD_ID;
	sev.sigev_signo = SIGALRM;
	sev._sigev_un._tid = s->tid;
	if (timer_create(CLOCK_MONOTONIC, &sev, &timer))
		die("timer_create");
	timer_settime(timer, 0, &its, NULL);
	r = vm_run(&s->vm);
	s->rc[0] = r;
	s->err[0] = errno;
	if (getenv("RING_DEBUG"))
		printf("    tid %d: phase 0 r=%d errno=%d exit=%u count=%llu irqs=%llu\n", s->tid, r, errno,
		       s->vm.run->exit_reason, (unsigned long long)s->vm.run->regs.rbx,
		       (unsigned long long)s->vm.run->host_irqs_handled);
	s->counts[0] = s->vm.run->regs.rbx;
	timer_delete(timer);

	/* Phase 1: run until the main thread sets immediate_exit and kicks us. */
	s->phase = 1;
	for (;;) {
		r = vm_run(&s->vm);
		if (s->vm.run->exit_reason != OFFSCRIPT_RING_EXIT_INTR || s->vm.run->immediate_exit)
			break;
	}
	s->rc[1] = s->vm.run->exit_reason;
	s->err[1] = errno;
	s->counts[1] = s->vm.run->regs.rbx;
	s->cpus = s->vm.run->regs.r13;
	s->phase = 2;
	return NULL;
}

static void test_timer_common(bool perf)
{
	int ncpu = sysconf(_SC_NPROCESSORS_ONLN), n = ncpu * 2 < 8 ? 8 : ncpu * 2, i;
	struct spinner *s = calloc(n, sizeof(*s));
	pthread_t storm;
	uint64_t cpus = 0, irqs = 0;
	struct sigaction sa = { .sa_handler = on_signal };
	bool perf_ok = false;

	sigaction(SIGALRM, &sa, NULL);
	sigaction(SIGUSR1, &sa, NULL);
	sigaction(SIGINT, &sa, NULL);
	stop_storm = 0;
	pthread_create(&storm, NULL, storm_thread, NULL);
	if (getenv("RING_DEBUG"))
		printf("    starting %d tenant threads\n", n);
	for (i = 0; i < n; i++) {
		s[i].use_perf = perf;
		s[i].perf_fd = -1;
		pthread_create(&s[i].thread, NULL, spinner_thread, &s[i]);
	}
	/* Wait for phase 1, let it run, then stop everyone KVM-style. */
	for (i = 0; i < n; i++)
		while (s[i].phase < 1)
			usleep(1000);
	if (getenv("RING_DEBUG"))
		printf("    all %d threads in phase 1\n", n);
	usleep(300000);
	/* One thread gets SIGINT instead of SIGUSR1. */
	for (i = 0; i < n; i++) {
		s[i].vm.run->immediate_exit = 1;
		__sync_synchronize();
		pthread_kill(s[i].thread, i == 0 ? SIGINT : SIGUSR1);
	}
	for (i = 0; i < n; i++)
		pthread_join(s[i].thread, NULL);
	if (getenv("RING_DEBUG"))
		printf("    all tenant threads joined\n");
	stop_storm = 1;
	pthread_join(storm, NULL);

	for (i = 0; i < n; i++) {
		CHECK(s[i].rc[0] == -1 && s[i].err[0] == EINTR, "thread %d: SIGALRM run r=%d errno=%d", i,
		      s[i].rc[0], s[i].err[0]);
		CHECK(s[i].counts[0] > 1000000, "thread %d: phase 0 progress %llu", i,
		      (unsigned long long)s[i].counts[0]);
		CHECK(s[i].rc[1] == OFFSCRIPT_RING_EXIT_INTR, "thread %d: phase 1 exit %d", i, s[i].rc[1]);
		CHECK(s[i].counts[1] > s[i].counts[0], "thread %d: state preserved across EXIT_INTR", i);
		CHECK(s[i].vm.run->host_irqs_handled > 0, "thread %d: no host IRQs", i);
		cpus |= s[i].cpus;
		irqs += s[i].vm.run->host_irqs_handled;
		if (s[i].perf_map && s[i].perf_map != MAP_FAILED) {
			struct perf_event_mmap_page *pg = s[i].perf_map;

			if (pg->data_head > 0)
				perf_ok = true;
			munmap(s[i].perf_map, 9 * 4096);
		}
		if (s[i].perf_fd >= 0)
			close(s[i].perf_fd);
		vm_close(&s[i].vm);
	}
	printf("    %d tenant threads on %d CPUs: %llu host IRQs replayed, tenant saw CPUs %#llx\n",
	       n, ncpu, (unsigned long long)irqs, (unsigned long long)cpus);
	if (ncpu > 1)
		CHECK(__builtin_popcountll(cpus) > 1, "tenants only ever ran on CPUs %#llx", (unsigned long long)cpus);
	if (perf) {
		if (s[0].perf_fd < 0 && !perf_ok)
			printf("    perf_event_open unavailable here: NMI sampling not exercised\n");
		else
			CHECK(perf_ok, "no perf samples (NMIs) recorded while tenants ran");
		if (perf_ok)
			printf("    perf cycle-overflow NMIs sampled while tenants ran\n");
	}
	free(s);
}

static volatile int kicker_go;
static struct vm *kick_vm;

static void *kicker(void *arg)
{
	usleep(200000);
	kick_vm->run->immediate_exit = 1;
	printf("    kicker: immediate_exit set\n");
	return NULL;
}

static void show_loc(const char *when)
{
	char buf[16384], *l;
	int fd = open("/proc/interrupts", O_RDONLY);
	ssize_t n;

	if (fd < 0)
		return;
	n = read(fd, buf, sizeof(buf) - 1);
	close(fd);
	buf[n > 0 ? n : 0] = 0;
	for (l = strtok(buf, "\n"); l; l = strtok(NULL, "\n"))
		if (strstr(l, "LOC:") || strstr(l, "RES:") || strstr(l, "CAL:") || strstr(l, "TLB:"))
			printf("    %s %s\n", when, l);
}

#include <sys/mount.h>
static void trace_write(const char *path, const char *val)
{
	char p[256];
	int fd;

	snprintf(p, sizeof(p), "/sys/kernel/tracing/%s", path);
	fd = open(p, O_WRONLY | O_TRUNC);
	if (fd < 0 || write(fd, val, strlen(val)) < 0)
		printf("    trace: %s: %s\n", p, strerror(errno));
	if (fd >= 0)
		close(fd);
}

static void trace_dump(void)
{
	char buf[65536];
	int fd = open("/sys/kernel/tracing/trace", O_RDONLY);
	ssize_t n;

	while (fd >= 0 && (n = read(fd, buf, sizeof(buf))) > 0)
		fwrite(buf, 1, n, stdout);
	if (fd >= 0)
		close(fd);
}

/* One tenant: preemption by host IRQs, immediate_exit, then a process signal. */
static void test_spin1(void)
{
	struct vm vm;
	struct sigaction sa = { .sa_handler = on_signal };
	struct itimerval it = { .it_value = { .tv_usec = 200000 } };
	pthread_t t;
	int r;

	sigaction(SIGALRM, &sa, NULL);
	vm_open(&vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE);
	vm_entry(&vm, t_spin);
	kick_vm = &vm;
	if (getenv("RING_DEBUG")) {
		cpu_set_t set;

		CPU_ZERO(&set);
		CPU_SET(3, &set);
		sched_setaffinity(0, sizeof(set), &set);
	}
	if (getenv("RING_DEBUG")) {
		uint64_t t0 = now_ns();

		show_loc("before native spin");
		while (now_ns() - t0 < 200000000)
			;
		show_loc("after native spin ");
	}
	if (getenv("RING_TRACE")) {
		mount("tracefs", "/sys/kernel/tracing", "tracefs", 0, NULL);
		trace_write("buffer_size_kb", "4096");
		trace_write("tracing_cpumask", "8");
		trace_write("events/timer/enable", "1");
		trace_write("events/irq_vectors/local_timer_entry/enable", "1");
		trace_write("events/irq_vectors/reschedule_entry/enable", "1");
		trace_write("trace", "");
		trace_write("tracing_on", "1");
	}
	pthread_create(&t, NULL, kicker, NULL);
	r = vm_run(&vm);
	if (getenv("RING_TRACE")) {
		trace_write("tracing_on", "0");
		trace_dump();
	}
	printf("    immediate_exit run: r=%d errno=%d exit=%u count=%llu irqs=%llu\n", r, errno,
	       vm.run->exit_reason, (unsigned long long)vm.run->regs.rbx,
	       (unsigned long long)vm.run->host_irqs_handled);
	pthread_join(t, NULL);
	if (getenv("RING_DEBUG"))
		show_loc("after tenant spin ");
	CHECK(r == 0 && vm.run->exit_reason == OFFSCRIPT_RING_EXIT_INTR, "immediate_exit");
	CHECK(vm.run->host_irqs_handled > 0, "host IRQs");
	vm.run->immediate_exit = 0;
	setitimer(ITIMER_REAL, &it, NULL);
	r = vm_run(&vm);
	printf("    SIGALRM run: r=%d errno=%d exit=%u count=%llu irqs=%llu\n", r, errno,
	       vm.run->exit_reason, (unsigned long long)vm.run->regs.rbx,
	       (unsigned long long)vm.run->host_irqs_handled);
	CHECK(r == -1 && errno == EINTR && vm.run->exit_reason == OFFSCRIPT_RING_EXIT_INTR, "SIGALRM");
	CHECK(vm.run->host_irqs_handled > 100, "host timer ticks reach a busy tenant: %llu",
	      (unsigned long long)vm.run->host_irqs_handled);
	vm_close(&vm);
	if (getenv("RING_DEBUG")) {
		cpu_set_t set;

		CPU_ZERO(&set);
		for (int c = 0; c < CPU_SETSIZE; c++)
			CPU_SET(c, &set);
		sched_setaffinity(0, sizeof(set), &set);
	}
}

static void test_timer(void)
{
	test_timer_common(false);
}

static void test_perf(void)
{
	/*
	 * Sampling at ~250 Hz per thread: cap frequency-mode sampling so perf's
	 * NMI-duration throttle (25% of 1/max_sample_rate) does not log about a
	 * slow virtualized PMU inside the test VM.
	 */
	const char *path = "/proc/sys/kernel/perf_event_max_sample_rate";
	char old[32] = "";
	int fd = open(path, O_RDONLY);
	ssize_t n = fd >= 0 ? read(fd, old, sizeof(old) - 1) : -1;

	if (fd >= 0)
		close(fd);
	old[n > 0 ? n : 0] = 0;
	fd = open(path, O_WRONLY);
	if (fd < 0 || write(fd, "1000", 4) != 4)
		printf("    (could not lower perf_event_max_sample_rate)\n");
	if (fd >= 0)
		close(fd);
	test_timer_common(true);
	/* Leave the host's setting as it was (this suite also runs on bare metal). */
	fd = n > 0 ? open(path, O_WRONLY) : -1;
	if (fd >= 0) {
		if (write(fd, old, strlen(old)) < 0)
			printf("    (could not restore perf_event_max_sample_rate)\n");
		close(fd);
	}
}

/*
 * CoW coherence with a MAP_PRIVATE memfd (an L1 snapshot) and anonymous
 * memory: the first tenant touch breaks CoW once (FOLL_WRITE for writable
 * slots, GUP's FOLL_LONGTERM unshare for read-only ones), after which VMM
 * writes are visible to the tenant without INVAL_RANGE; the page cache (the
 * snapshot) is never written.
 */
static void test_cow(void)
{
	const size_t sz = 4 << 20;
	struct vm vm;
	int mfd = memfd_create("ring-cow", MFD_CLOEXEC);
	uint64_t *src;
	uint8_t *m;
	size_t i;

	CHECK(mfd >= 0 && !ftruncate(mfd, sz), "memfd");
	src = mmap(NULL, sz, PROT_READ | PROT_WRITE, MAP_SHARED, mfd, 0);
	for (i = 0; i < sz / 4096; i++)
		src[i * 512] = 0xa000 + i;
	m = mmap(NULL, sz, PROT_READ | PROT_WRITE, MAP_PRIVATE, mfd, 0);
	CHECK(m != MAP_FAILED, "private map");
	vm_open(&vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE | OFFSCRIPT_RING_MEM_READONLY);
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, sz, m, 0), "slot");

#define COW_READ(page, want, what) do {                                                    \
		vm_entry(&vm, t_read);                                                     \
		vm.run->regs.rdi = BIG_GPA + (page) * 4096;                                \
		if (run_expect_hc(&vm, 11))                                                \
			CHECK(vm.run->regs.rbx == (want), "%s: %#llx", what,               \
			      (unsigned long long)vm.run->regs.rbx);                       \
	} while (0)
#define COW_WRITE(page, val) do {                                                          \
		vm_entry(&vm, t_write);                                                    \
		vm.run->regs.rdi = BIG_GPA + (page) * 4096;                                \
		vm.run->regs.rsi = (val);                                                  \
		CHECK(run_expect_hc(&vm, 12), "write page %d", page);                      \
	} while (0)

	/* Read first, then a VMM write: coherent, and the snapshot is untouched. */
	COW_READ(5, 0xa005, "tenant read");
	*(uint64_t *)(m + 5 * 4096) = 0xbeef;
	COW_READ(5, 0xbeef, "VMM write after tenant read");
	CHECK(src[5 * 512] == 0xa005, "page cache untouched by VMM write");

	/* A write breaks CoW once; from then on VMM and tenant share the page. */
	COW_WRITE(7, 0x1234);
	CHECK(*(uint64_t *)(m + 7 * 4096) == 0x1234, "VMM sees tenant write");
	CHECK(src[7 * 512] == 0xa007, "page cache untouched by tenant write");
	*(uint64_t *)(m + 7 * 4096) = 0x5678;
	COW_READ(7, 0x5678, "tenant sees VMM write to a tenant-written page");

	/* Read then write: the read-only leaf is upgraded. */
	COW_READ(9, 0xa009, "read before upgrade");
	COW_WRITE(9, 0x9999);
	CHECK(*(uint64_t *)(m + 9 * 4096) == 0x9999, "VMM sees upgraded write");
	CHECK(src[9 * 512] == 0xa009, "page cache untouched after upgrade");

	/* Read-only slot over the same memfd: never writable, still coherent. */
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, sz, m, OFFSCRIPT_RING_MEM_READONLY), "ro slot");
	COW_READ(11, 0xa00b, "ro slot read");
	vm_entry(&vm, t_write);
	vm.run->regs.rdi = BIG_GPA + 11 * 4096;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "ro slot write faults");
	CHECK(src[11 * 512] == 0xa00b, "ro slot page cache intact");
	*(uint64_t *)(m + 11 * 4096) = 0xb0b0;
	COW_READ(11, 0xb0b0, "ro slot: VMM write after tenant read");

	/* Never-touched anonymous memory (the zero page), writable and read-only. */
	munmap(m, sz);
	m = alloc_guest_mem(sz, false);
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, sz, m, 0), "anon slot");
	COW_READ(13, 0, "anon read");
	*(uint64_t *)(m + 13 * 4096) = 0x4242;
	COW_READ(13, 0x4242, "anon: VMM write after tenant read");
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, sz, m, OFFSCRIPT_RING_MEM_READONLY), "anon ro slot");
	COW_READ(15, 0, "anon ro read");
	*(uint64_t *)(m + 15 * 4096) = 0x4343;
	COW_READ(15, 0x4343, "anon ro: VMM write after tenant read");
#undef COW_READ
#undef COW_WRITE
	vm_close(&vm);
	munmap(m, sz);
	munmap(src, sz);
	close(mfd);
}

/* Mode B aliasing: one page mapped at 64K GVAs, 2 MiB leaves aliased too. */
static void test_alias(void)
{
	const uint64_t base = 0x1000000000ULL, n = 65536, base2 = 0x2000000000ULL, n2 = 64;
	struct vm vm;
	struct gpt g;
	uint8_t *bh, *sh;
	uint64_t i, pf0;

	modeb_setup(&vm, &g, &bh, &sh);
	*(uint64_t *)sh = 0x77;
	for (i = 0; i < n; i++)
		gpt_map(&g, base + i * 4096, SMALL_GPA | G_P | G_NX, 1);
	pf0 = vm.run->hw_pf_resolved;
	vm_entry(&vm, t_readloop);
	vm.run->regs.rdi = base;
	vm.run->regs.rsi = n * 4096;
	vm.run->regs.rdx = 4096;
	if (run_expect_hc(&vm, 15))
		CHECK(vm.run->regs.rbx == 0x77 * n, "alias sum %#llx", (unsigned long long)vm.run->regs.rbx);
	CHECK(vm.run->hw_pf_resolved - pf0 >= n, "faults %llu", (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	/* slots: 16 + 512 + 2048 + 256 pages -> budget 4 * 2832 + 4096 pins, 86 tables */
	CHECK(sysfs_param("pinned_pages") <= 4 * 2832 + 4096 + 512, "pins bounded: %ld", sysfs_param("pinned_pages"));
	CHECK(sysfs_param("table_pages") <= 2832 / 128 + 64 + 4, "tables bounded: %ld", sysfs_param("table_pages"));

	*(uint64_t *)(bh + 0x1000) = 0x99;
	for (i = 0; i < n2; i++)
		gpt_map(&g, base2 + i * 0x200000, BIG_GPA | G_P | G_PS | G_NX, 2);
	vm_entry(&vm, t_readloop);
	vm.run->regs.rdi = base2 + 0x1000;
	vm.run->regs.rsi = n2 * 0x200000;
	vm.run->regs.rdx = 0x200000;
	if (run_expect_hc(&vm, 15))
		CHECK(vm.run->regs.rbx == 0x99 * n2, "2M alias sum %#llx", (unsigned long long)vm.run->regs.rbx);
	CHECK(sysfs_param("pinned_pages") <= 4 * 2832 + 4096 + 512, "pins bounded: %ld", sysfs_param("pinned_pages"));
	vm_close(&vm);
	munmap(bh, 8ULL << 20);
	munmap(sh, 1ULL << 20);
}

/* The VMM unmaps and replaces slot memory while the tenant hammers it. */
struct unmap_ctx {
	struct vm *vm;
	uint8_t *mem;
	size_t size;
	pthread_t main;
};

static void *unmap_thread(void *arg)
{
	struct unmap_ctx *u = arg;

	usleep(100000);
	munmap(u->mem, u->size);
	usleep(20000);
	mmap(u->mem, u->size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0);
	usleep(100000);
	u->vm->run->immediate_exit = 1;
	pthread_kill(u->main, SIGUSR1);
	return NULL;
}

static void test_unmap(void)
{
	const size_t sz = 8 << 20;
	struct sigaction sa = { .sa_handler = on_signal };
	struct unmap_ctx u;
	struct vm vm;
	pthread_t t;
	int r;

	sigaction(SIGUSR1, &sa, NULL);
	vm_open(&vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE);
	u = (struct unmap_ctx){ .vm = &vm, .mem = alloc_guest_mem(sz, true), .size = sz, .main = pthread_self() };
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, sz, u.mem, 0), "slot");
	vm_entry(&vm, t_touchloop);
	vm.run->regs.rdi = BIG_GPA;
	vm.run->regs.rsi = sz;
	vm.run->regs.rdx = 4096;
	pthread_create(&t, NULL, unmap_thread, &u);
	do
		r = vm_run(&vm);
	while (!vm.run->immediate_exit || (r && errno != EINTR));
	pthread_join(t, NULL);
	CHECK(vm.run->exit_reason == OFFSCRIPT_RING_EXIT_INTR, "exit %u", vm.run->exit_reason);
	CHECK(vm.run->regs.r13 > 10, "tenant passes %llu", (unsigned long long)vm.run->regs.r13);
	/* The old pages stayed pinned and mapped; INVAL_RANGE switches to the new mapping. */
	CHECK(sysfs_param("pinned_pages") >= (long)(sz / 4096), "old pages still pinned: %ld",
	      sysfs_param("pinned_pages"));
	CHECK(!ring_inval(vm.fd, 0, ~0ULL), "inval");
	CHECK(sysfs_param("pinned_pages") == 0, "pinned after inval: %ld", sysfs_param("pinned_pages"));
	vm.run->immediate_exit = 0;
	vm_entry(&vm, t_readloop);
	vm.run->regs.rdi = BIG_GPA;
	vm.run->regs.rsi = sz;
	vm.run->regs.rdx = 4096;
	if (run_expect_hc(&vm, 15))
		CHECK(vm.run->regs.rbx == 0, "new zero memory: %#llx", (unsigned long long)vm.run->regs.rbx);
	vm_close(&vm);
	munmap(u.mem, sz);
}

/* SIGKILL a VMM with tenants running on several CPUs: teardown unpins all. */
static void *kill_spinner(void *arg)
{
	struct vm vm;
	uint8_t *mem = alloc_guest_mem(4 << 20, (uintptr_t)arg & 1);

	vm_open(&vm, (uintptr_t)arg & 2, OFFSCRIPT_RING_MEM_EXECUTABLE);
	ring_set_slot(vm.fd, 2, BIG_GPA, 4 << 20, mem, 0);
	vm_entry(&vm, t_touchloop);
	vm.run->regs.rdi = BIG_GPA;
	vm.run->regs.rsi = 4 << 20;
	vm.run->regs.rdx = 4096;
	for (;;)
		vm_run(&vm);
	return NULL;
}

static void test_kill(void)
{
	for (int round = 0; round < 4; round++) {
		pid_t pid = fork();
		int status;

		if (pid == 0) {
			pthread_t t;

			for (uintptr_t i = 0; i < 6; i++)
				pthread_create(&t, NULL, kill_spinner, (void *)i);
			for (;;)
				pause();
		}
		usleep(50000 + round * 100000);
		CHECK(sysfs_param("vms") == 6 || round == 0, "vms while running: %ld", sysfs_param("vms"));
		kill(pid, SIGKILL);
		waitpid(pid, &status, 0);
		CHECK(WIFSIGNALED(status) && WTERMSIG(status) == SIGKILL, "child status %#x", status);
		CHECK(sysfs_param("vms") == 0, "vms after kill: %ld", sysfs_param("vms"));
		CHECK(sysfs_param("pinned_pages") == 0, "pinned after kill: %ld", sysfs_param("pinned_pages"));
		CHECK(sysfs_param("table_pages") == 0, "tables after kill: %ld", sysfs_param("table_pages"));
	}
}

/* Many VMs opened, faulted in, closed; and the fd used across fork. */
static void test_churn(void)
{
	for (int round = 0; round < 20; round++) {
		struct vm vms[8];
		uint8_t *mem[8];

		for (int i = 0; i < 8; i++) {
			vm_open(&vms[i], i & 1, OFFSCRIPT_RING_MEM_EXECUTABLE);
			mem[i] = alloc_guest_mem(4ULL << 20, i & 2);
			ring_set_slot(vms[i].fd, 2, BIG_GPA, 4ULL << 20, mem[i], 0);
			touch_and_check(&vms[i], mem[i], BIG_GPA, 4ULL << 20, 4096 * (1 + (round & 3)));
		}
		for (int i = 0; i < 8; i++) {
			vm_close(&vms[i]);
			munmap(mem[i], 4ULL << 20);
		}
	}
	CHECK(sysfs_param("pinned_pages") == 0, "pinned %ld", sysfs_param("pinned_pages"));
	CHECK(sysfs_param("table_pages") == 0, "tables %ld", sysfs_param("table_pages"));
	CHECK(sysfs_param("vms") == 0, "vms %ld", sysfs_param("vms"));
}

static void test_errors(void)
{
	struct vm vm;
	uint64_t gpa = 0x123;
	pid_t pid;
	int status;
	void *p;

	vm_open(&vm, false, OFFSCRIPT_RING_MEM_EXECUTABLE);
	CHECK(ring_set_slot(vm.fd, 8, 0, 4096, vm.data, 0) && errno == EINVAL, "slot index");
	CHECK(ring_set_slot(vm.fd, 4, DATA_GPA + 4096, 4096, vm.data, 0) && errno == EEXIST, "overlap");
	CHECK(ring_set_slot(vm.fd, 4, 0x10000001, 4096, vm.data, 0) && errno == EINVAL, "unaligned");
	CHECK(ring_set_slot(vm.fd, 4, 0x10000000, 4096, vm.data, 4) && errno == EINVAL, "flags");
	CHECK(ioctl(vm.fd, OFFSCRIPT_RING_SET_GUEST_PML4, &gpa) && errno == EINVAL, "pml4 alignment");
	CHECK(ioctl(vm.fd, 0xaf99, 0) && errno == ENOTTY, "unknown ioctl");
	p = mmap(NULL, 8192, PROT_READ, MAP_SHARED, vm.fd, 0);
	CHECK(p == MAP_FAILED, "mmap of two pages must fail");
	p = mmap(NULL, 4096, PROT_READ, MAP_SHARED, vm.fd, 4096);
	CHECK(p == MAP_FAILED, "mmap at offset 4096 must fail");
	vm_entry(&vm, t_rtt);
	vm.run->regs.rip = 0x800000000000ULL;
	CHECK(vm_run(&vm) && errno == EINVAL, "non-canonical rip");
	vm_entry(&vm, t_rtt);
	vm.run->regs.rsp = 0xffff800000000000ULL;
	CHECK(vm_run(&vm) && errno == EINVAL, "kernel rsp");
	vm_entry(&vm, t_rtt);
	vm.run->regs.fs_base = 0xffffffff81000000ULL;
	CHECK(vm_run(&vm) && errno == EINVAL, "kernel fs_base");
	vm_entry(&vm, t_rtt);
	vm.run->cpl3_fault_handler_rip = 0xffffffff81000000ULL;
	CHECK(vm_run(&vm) && errno == EINVAL, "kernel handler rip");
	vm.run->cpl3_fault_handler_rip = 0;
	/* rflags: IOPL, NT, TF, VM must not reach CPL3. */
	vm_entry(&vm, t_rtt);
	vm.run->regs.rflags = 0x3000 | 0x4000 | 0x100 | 0x20000 | 0x202;
	if (run_expect_hc(&vm, 0))
		CHECK((vm.run->regs.r11 & (0x3000 | 0x4000 | 0x100 | 0x20000)) == 0, "rflags %#llx",
		      (unsigned long long)vm.run->regs.r11);
	/* A forked child has another mm: the VM refuses it. */
	pid = fork();
	if (pid == 0) {
		vm_entry(&vm, t_rtt);
		_exit(vm_run(&vm) == -1 && errno == EPERM ? 0 : 1);
	}
	waitpid(pid, &status, 0);
	CHECK(WIFEXITED(status) && WEXITSTATUS(status) == 0, "child mm refused");
	/* Slot removal drops mappings: the tenant faults afterwards. */
	CHECK(!ring_set_slot(vm.fd, 1, DATA_GPA, 0, NULL, 0), "remove slot");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = DATA_GPA + 0x10;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT), "removed slot");
	vm_close(&vm);
}

/*
 * User shadow stacks (CET). A VMM thread with SH_STK_EN set must not pass it
 * to the tenant (the tenant's unbalanced call/ret would #CP), and must get
 * it back with SSP unchanged after every excursion. Skipped where the CPU or
 * kernel has no user shadow stack (QEMU's -cpu host has none).
 */
#define ARCH_SHSTK_ENABLE 0x5001
#define ARCH_SHSTK_STATUS 0x5005
#define ARCH_SHSTK_SHSTK  (1ULL << 0)

static inline __attribute__((always_inline)) long raw_arch_prctl(long op, long arg)
{
	long ret;

	asm volatile("syscall" : "=a" (ret) : "0" ((long)SYS_arch_prctl), "D" (op), "S" (arg)
		     : "rcx", "r11", "memory");
	return ret;
}

static inline __attribute__((always_inline)) uint64_t read_ssp(void)
{
	uint64_t ssp = 0;

	asm volatile("rdsspq %0" : "+r" (ssp));	/* a NOP while SH_STK_EN is clear */
	return ssp;
}

/* Runs with the shadow stack enabled; every frame it returns to was pushed after that. */
static __attribute__((noinline)) int shstk_child(void)
{
	uint64_t features = 0, ssp0, ssp;
	struct vm vm;
	int bad = 0;

	if (raw_arch_prctl(ARCH_SHSTK_STATUS, (long)&features) || !(features & ARCH_SHSTK_SHSTK))
		return 2;
	ssp0 = read_ssp();
	if (!ssp0)
		return 3;
	for (int mode = 0; mode < 2 && !bad; mode++) {
		vm_open(&vm, mode, OFFSCRIPT_RING_MEM_EXECUTABLE);
		vm_entry(&vm, t_callret);
		for (int i = 0; i < 20000 && !bad; i++) {
			if (!run_expect_hc(&vm, 11))
				bad = 4;
			else if ((ssp = read_ssp()) != ssp0) {
				printf("    SSP %#llx after run %d, was %#llx\n", (unsigned long long)ssp, i,
				       (unsigned long long)ssp0);
				bad = 5;
			}
		}
		vm_close(&vm);
	}
	features = 0;
	if (!bad && (raw_arch_prctl(ARCH_SHSTK_STATUS, (long)&features) || !(features & ARCH_SHSTK_SHSTK)))
		bad = 6;
	return bad;
}

static void test_shstk(void)
{
	int status;
	pid_t pid;

	fflush(stdout);
	pid = fork();
	if (pid == 0) {
		long r = raw_arch_prctl(ARCH_SHSTK_ENABLE, ARCH_SHSTK_SHSTK);

		/* Never return from here: this frame predates the shadow stack. */
		if (r)
			_exit(77);
		_exit(shstk_child());
	}
	CHECK(pid > 0, "fork");
	if (waitpid(pid, &status, 0) != pid) {
		CHECK(0, "waitpid");
		return;
	}
	if (WIFEXITED(status) && WEXITSTATUS(status) == 77) {
		printf("    skipped: no user shadow stack here\n");
		return;
	}
	CHECK(WIFEXITED(status) && WEXITSTATUS(status) == 0, "shadow-stack child status %#x", status);
	if (WIFEXITED(status) && WEXITSTATUS(status) == 0)
		printf("    40000 excursions with the VMM shadow stack on: tenant unaffected, SSP and SH_STK_EN restored\n");
}

static void test_leaks(void)
{
	CHECK(sysfs_param("pinned_pages") == 0, "pinned %ld", sysfs_param("pinned_pages"));
	CHECK(sysfs_param("table_pages") == 0, "tables %ld", sysfs_param("table_pages"));
	CHECK(sysfs_param("vms") == 0, "vms %ld", sysfs_param("vms"));
}

static const struct {
	const char *name;
	void (*fn)(void);
} tests[] = {
	{ "api", test_api },
	{ "regs", test_regs },
	{ "regs_copy", test_regs_copy },
	{ "rtt", test_rtt },
	{ "paging", test_paging },
	{ "wx", test_wx },
	{ "inval", test_inval },
	{ "modeb", test_modeb },
	{ "faults", test_faults },
	{ "spin1", test_spin1 },
	{ "timer", test_timer },
	{ "perf", test_perf },
	{ "cow", test_cow },
	{ "alias", test_alias },
	{ "unmap", test_unmap },
	{ "kill", test_kill },
	{ "churn", test_churn },
	{ "errors", test_errors },
	{ "shstk", test_shstk },
	{ "leaks", test_leaks },
};

int main(int argc, char **argv)
{
	char buf[256] = "";
	int fd;

	setvbuf(stdout, NULL, _IOLBF, 0);
	fd = open("/sys/kernel/mm/transparent_hugepage/enabled", O_RDONLY);
	if (fd >= 0) {
		ssize_t n = read(fd, buf, sizeof(buf) - 1);

		buf[n > 0 ? n : 0] = 0;
		close(fd);
		thp_available = !strstr(buf, "[never]");
	}
	printf("ring_stress_test: THP %s\n", thp_available ? "available" : "unavailable");
	for (size_t t = 0; t < sizeof(tests) / sizeof(tests[0]); t++) {
		bool want = argc < 2;
		int before = failures;
		uint64_t t0;

		for (int i = 1; i < argc; i++)
			if (!strcmp(argv[i], tests[t].name) || !strcmp(argv[i], "all"))
				want = true;
		if (!want)
			continue;
		printf("  [%s]\n", tests[t].name);
		t0 = now_ns();
		tests[t].fn();
		printf("  [%s] %s (%.1f ms)\n", tests[t].name, failures == before ? "ok" : "FAILED",
		       (now_ns() - t0) / 1e6);
	}
	printf("ring_stress_test: %s, %d failed checks\n", failures ? "FAIL" : "PASS", failures);
	return failures > 125 ? 125 : failures;
}
