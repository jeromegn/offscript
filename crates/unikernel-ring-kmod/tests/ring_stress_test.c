// SPDX-License-Identifier: MIT
/*
 * Correctness and stress suite for /dev/offscript-ring.
 *
 *   ring_stress_test [test...]      (default: all)
 *
 * Tests: api regs regs_copy rtt paging wx inval modeb faults spin1 timer perf
 *        cow alias tmpl tdirty treset treclaim tinval talias tptsurgical
 *        tfaultret tfpu terrors unmap kill churn errors shstk leaks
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
	long fast0, slow0;
	int i, bad = 0;

	vm_open(&vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE);
	vm_entry(&vm, t_rtt);
	for (i = 0; i < 1000; i++)
		bad += vm_run(&vm) != 0;
	/* ibpb_on_exit=1 restores the vmscape IBPB on every return to the VMM (where enabled). */
	for (int ibpb = 0; ibpb < 2; ibpb++) {
		if (sysfs_param_write("ibpb_on_exit", ibpb ? "1" : "0"))
			printf("    (could not set ibpb_on_exit)\n");
		t0 = now_ns();
		for (i = 0; i < n; i++)
			bad += vm_run(&vm) != 0 || vm.run->exit_reason != OFFSCRIPT_RING_EXIT_HYPERCALL;
		t1 = now_ns();
		printf("    syscall hypercall -> VMM -> tenant, ibpb_on_exit=%d: %.0f ns/round trip\n", ibpb,
		       (double)(t1 - t0) / n);
	}
	sysfs_param_write("ibpb_on_exit", "0");
	CHECK(!bad, "%d bad round trips", bad);

	vm_entry(&vm, t_krtt);
	vm.run->regs.r12 = n;
	vm.run->regs.r13 = 0;
	fast0 = sysfs_param("exits_fast");
	slow0 = sysfs_param("exits_slow");
	t0 = now_ns();
	CHECK(run_expect_hc(&vm, 0), "krtt");
	t1 = now_ns();
	printf("    in-kernel syscall (SET_FAULT_HANDLER) round trip: %.0f ns (%ld fast-path exits, %ld slow)\n",
	       (double)(t1 - t0) / n, sysfs_param("exits_fast") - fast0, sysfs_param("exits_slow") - slow0);
	CHECK(sysfs_param("exits_fast") - fast0 >= n * 9L / 10, "in-kernel exits mostly on the fast path");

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

/* ------------------------------------------------------------------------ */
/* Template slots, the dirty log and in-place resets                         */

#define TS_SIZE		(8ULL << 20)		/* template slot: 2048 pages */
#define TS_TSIZE	(6ULL << 20)		/* template: pages 0..1535; zeros past it */
#define TS_PAGES	(TS_SIZE >> 12)
#define TS_TPAGES	(TS_TSIZE >> 12)

struct tslot {
	int mfd;
	uint64_t *src;		/* the template file, writable view (setup and checks) */
	uint8_t *tmpl;		/* PROT_READ, MAP_SHARED: what the module pins */
	uint8_t *mem;		/* slot memory: MAP_PRIVATE of the file, or anonymous */
};

/* Template contents: first and last qword of every page; zeros past the template. */
static uint64_t tpat(uint64_t p)
{
	return p < TS_TPAGES ? 0x70000000ULL + p : 0;
}

static uint64_t tpat_last(uint64_t p)
{
	return p < TS_TPAGES ? ~tpat(p) : 0;
}

static void tslot_open(struct tslot *ts, bool anon)
{
	memset(ts, 0, sizeof(*ts));
	ts->mfd = memfd_create("ring-tmpl", MFD_CLOEXEC);
	if (ts->mfd < 0 || ftruncate(ts->mfd, TS_SIZE))
		die("template memfd");
	ts->src = mmap(NULL, TS_SIZE, PROT_READ | PROT_WRITE, MAP_SHARED, ts->mfd, 0);
	ts->tmpl = mmap(NULL, TS_TSIZE, PROT_READ, MAP_SHARED, ts->mfd, 0);
	if (ts->src == MAP_FAILED || ts->tmpl == MAP_FAILED)
		die("template maps");
	for (uint64_t p = 0; p < TS_TPAGES; p++) {
		ts->src[p * 512] = tpat(p);
		ts->src[p * 512 + 511] = tpat_last(p);
	}
	ts->mem = anon ? alloc_guest_mem(TS_SIZE, false) :
		  mmap(NULL, TS_SIZE, PROT_READ | PROT_WRITE, MAP_PRIVATE, ts->mfd, 0);
	if (ts->mem == MAP_FAILED)
		die("slot map");
}

static void tslot_close(struct tslot *ts)
{
	munmap(ts->src, TS_SIZE);
	munmap(ts->tmpl, TS_TSIZE);
	munmap(ts->mem, TS_SIZE);
	close(ts->mfd);
}

static uint64_t tmem(struct tslot *ts, uint64_t p, unsigned int q)
{
	return ((volatile uint64_t *)(ts->mem + p * 4096))[q];
}

/* Mode A VM, read-only code, template slot 2 at BIG_GPA; code and data pre-faulted. */
static void tvm_open(struct vm *vm, struct tslot *ts, bool anon);

static uint64_t tn_read(struct vm *vm, uint64_t gva)
{
	vm_entry(vm, t_read);
	vm->run->regs.rdi = gva;
	if (!run_expect_hc(vm, 11)) {
		failures++;
		return ~0ULL;
	}
	return vm->run->regs.rbx;
}

static void tn_write(struct vm *vm, uint64_t gva, uint64_t val)
{
	vm_entry(vm, t_write);
	vm->run->regs.rdi = gva;
	vm->run->regs.rsi = val;
	if (!run_expect_hc(vm, 12))
		failures++;
}

/* Sum of the qwords at every @stride of [gva, gva + size). */
static uint64_t tn_sum(struct vm *vm, uint64_t gva, uint64_t size, uint64_t stride)
{
	vm_entry(vm, t_readloop);
	vm->run->regs.rdi = gva;
	vm->run->regs.rsi = size;
	vm->run->regs.rdx = stride;
	if (!run_expect_hc(vm, 15)) {
		failures++;
		return ~0ULL;
	}
	return vm->run->regs.rbx;
}

/* Write each page's address into its first qword (t_touch). */
static void tn_touch(struct vm *vm, uint64_t gva, uint64_t size)
{
	vm_entry(vm, t_touch);
	vm->run->regs.rdi = gva;
	vm->run->regs.rsi = size;
	vm->run->regs.rdx = 4096;
	if (!run_expect_hc(vm, 10))
		failures++;
}

static void tn_invlpg(struct vm *vm, uint64_t gva, uint64_t pages)
{
	vm_entry(vm, t_invlpg);
	vm->run->regs.rdi = gva;
	vm->run->regs.rsi = pages;
	if (!run_expect_hc(vm, 17))
		failures++;
}

static void tvm_open(struct vm *vm, struct tslot *ts, bool anon)
{
	tslot_open(ts, anon);
	vm_open(vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE | OFFSCRIPT_RING_MEM_READONLY);
	if (ring_set_slot(vm->fd, 2, BIG_GPA, TS_SIZE, ts->mem, 0))
		die("template slot");
	if (ring_set_template(vm->fd, 2, ts->tmpl, TS_TSIZE, OFFSCRIPT_RING_TEMPLATE_ENABLE))
		die("SET_SLOT_TEMPLATE");
	/* Fault in the code pages and a data page, so later counts see template pages only. */
	tn_write(vm, DATA_GPA, 0);
	tn_read(vm, DATA_GPA);
	tn_sum(vm, DATA_GPA, 4096, 4096);
	tn_touch(vm, DATA_GPA, 4096);
	tn_invlpg(vm, DATA_GPA + 0x1000, 1);
}

static uint8_t dlog[TS_PAGES / 8];

/* The dirty log of @slot (@pages long): number of bits set, the first @max in @out. */
static int dirty_bits(struct vm *vm, unsigned int slot, uint64_t pages, uint32_t flags,
		      uint64_t *out, int max)
{
	int n = 0;

	memset(dlog, 0xee, sizeof(dlog));
	if (ring_dirty_log(vm->fd, slot, dlog, (pages + 7) / 8, flags)) {
		printf("    GET_DIRTY_LOG(%u) failed: errno %d\n", slot, errno);
		failures++;
		return -1;
	}
	for (uint64_t p = 0; p < pages; p++) {
		if (!(dlog[p / 8] & (1 << (p % 8))))
			continue;
		if (n < max)
			out[n] = p;
		n++;
	}
	return n;
}

/*
 * Pages of [addr, addr + pages) this process holds as private anonymous
 * memory: present, exclusively mapped (not the shared zero page), not file.
 */
static long count_private(const void *addr, uint64_t pages)
{
	int fd = open("/proc/self/pagemap", O_RDONLY);
	long n = 0;

	if (fd < 0)
		return -1;
	for (uint64_t i = 0; i < pages; i++) {
		uint64_t e = 0;

		if (pread(fd, &e, 8, ((uintptr_t)addr / 4096 + i) * 8) != 8)
			break;
		if ((e >> 63) & 1 && (e >> 56) & 1 && !((e >> 61) & 1))
			n++;
	}
	close(fd);
	return n;
}

/* "Anonymous:" of /proc/self/smaps_rollup, in KiB. */
static long anon_kb(void)
{
	char line[256];
	long kb = -1;
	FILE *f = fopen("/proc/self/smaps_rollup", "r");

	if (!f)
		return -1;
	while (fgets(line, sizeof(line), f))
		if (sscanf(line, "Anonymous: %ld kB", &kb) == 1)
			break;
	fclose(f);
	return kb;
}

static uint64_t tpat_sum(uint64_t first, uint64_t n)
{
	uint64_t sum = 0;

	for (uint64_t p = first; p < first + n; p++)
		sum += tpat(p);
	return sum;
}

/*
 * Reads share the template: no private memory, one pin per page, no dirty
 * bits, no faults the second time; a second VM maps the same pages. A slot
 * page the VMM made private before the first touch is adopted, and dirty.
 */
static void test_tmpl_variant(bool anon)
{
	struct vm vm, vm2;
	struct tslot ts;
	uint64_t pf0, bits[4], pages, last = 0;
	uint8_t *mem2;
	long pin0, pin1, kb0, kb1;
	int n;

	for (uint64_t p = 0; p + 1 < TS_PAGES; p++)
		last += tpat_last(p);

	printf("    slot memory: %s\n", anon ? "MAP_ANONYMOUS" : "MAP_PRIVATE of the template file");
	tvm_open(&vm, &ts, anon);
	pin0 = sysfs_param("pinned_pages");
	kb0 = anon_kb();
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_sum(&vm, BIG_GPA, TS_SIZE, 4096) == tpat_sum(0, TS_PAGES), "template read sum");
	CHECK(vm.run->hw_pf_resolved - pf0 == TS_PAGES, "read faults %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	pin1 = sysfs_param("pinned_pages");
	CHECK(pin1 - pin0 == (long)TS_TPAGES, "one pin per template page read (zero page past it): %ld",
	      pin1 - pin0);
	CHECK(count_private(ts.mem, TS_PAGES) == 0, "reads made %ld slot pages private",
	      count_private(ts.mem, TS_PAGES));
	CHECK(dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4) == 0, "reads logged dirty");
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_sum(&vm, BIG_GPA + 4088, TS_SIZE - 4096, 4096) == last, "last qwords");
	CHECK(vm.run->hw_pf_resolved == pf0, "second read pass faulted %llu times",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

	/* A second VM over the same template: same view, still no private memory. */
	vm_open(&vm2, true, OFFSCRIPT_RING_MEM_EXECUTABLE | OFFSCRIPT_RING_MEM_READONLY);
	mem2 = alloc_guest_mem(TS_SIZE, false);
	CHECK(!ring_set_slot(vm2.fd, 2, BIG_GPA, TS_SIZE, mem2, 0), "vm2 slot");
	CHECK(!ring_set_template(vm2.fd, 2, ts.tmpl, TS_TSIZE, OFFSCRIPT_RING_TEMPLATE_ENABLE), "vm2 template");
	CHECK(tn_sum(&vm2, BIG_GPA, TS_SIZE, 4096) == tpat_sum(0, TS_PAGES), "vm2 read sum");
	kb1 = anon_kb();
	CHECK(count_private(mem2, TS_PAGES) == 0, "vm2 private pages %ld", count_private(mem2, TS_PAGES));
	printf("    2 VMs x %llu pages read: +%ld KiB anonymous memory, +%ld pins\n",
	       (unsigned long long)TS_PAGES, kb1 - kb0, sysfs_param("pinned_pages") - pin0);
	CHECK(kb1 - kb0 < 256, "anonymous memory grew %ld KiB", kb1 - kb0);
	vm_close(&vm2);
	munmap(mem2, TS_SIZE);

	/* Re-attach: everything cached goes. Then a page the VMM made private first is adopted. */
	CHECK(!ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, OFFSCRIPT_RING_TEMPLATE_ENABLE), "re-attach");
	CHECK(sysfs_param("pinned_pages") == 0, "pins after re-attach %ld", sysfs_param("pinned_pages"));
	*(volatile uint64_t *)(ts.mem + 3 * 4096 + 16) = 0xadad;
	CHECK(tn_read(&vm, BIG_GPA + 3 * 4096 + 16) == 0xadad, "VMM-private page adopted");
	CHECK(tn_read(&vm, BIG_GPA + 3 * 4096) == (anon ? 0 : tpat(3)), "rest of the adopted page");
	CHECK(tn_read(&vm, BIG_GPA + 4 * 4096) == tpat(4), "neighbour reads the template");
	CHECK(tn_read(&vm, BIG_GPA + 1800 * 4096) == 0, "past the template reads zero");
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4);
	CHECK(n == 1 && bits[0] == 3, "adopted page logged: %d bits, first %llu", n, (unsigned long long)bits[0]);
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 1, "reset adopted page: %llu",
	      (unsigned long long)pages);
	CHECK(tn_read(&vm, BIG_GPA + 3 * 4096 + 16) == 0, "adopted page reset");
	CHECK(tn_read(&vm, BIG_GPA + 3 * 4096) == tpat(3), "adopted page reset to the template");
	CHECK(tmem(&ts, 3, 0) == tpat(3) && tmem(&ts, 3, 2) == 0 && tmem(&ts, 3, 511) == tpat_last(3),
	      "VMM view of the reset page");
	vm_close(&vm);
	tslot_close(&ts);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
}

static void test_tmpl(void)
{
	test_tmpl_variant(true);
	test_tmpl_variant(false);
}

/* Writes: copied on first write, logged exactly; DIRTY_CLEAR; module writes (fault frames). */
static void test_tdirty_variant(bool anon)
{
	static const uint64_t wp[] = { 1, 5, 6, 200, 2047 };
	const int nw = sizeof(wp) / sizeof(wp[0]);
	struct vm vm;
	struct tslot ts;
	uint64_t pf0, bits[16];
	int n, i;

	tvm_open(&vm, &ts, anon);
	pf0 = vm.run->hw_pf_resolved;
	for (i = 0; i < nw; i++)
		tn_write(&vm, BIG_GPA + wp[i] * 4096 + 8, 0xd0000000ULL + wp[i]);
	CHECK(vm.run->hw_pf_resolved - pf0 == (uint64_t)nw, "write faults %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 16);
	CHECK(n == nw, "dirty bits %d", n);
	for (i = 0; i < nw && i < n; i++)
		CHECK(bits[i] == wp[i], "bit %d at %llu want %llu", i, (unsigned long long)bits[i],
		      (unsigned long long)wp[i]);
	CHECK(dlog[TS_PAGES / 8 - 1] == 0x80, "last byte %#x (bit p is bit p %% 8 of byte p / 8)",
	      dlog[TS_PAGES / 8 - 1]);
	for (i = 0; i < nw; i++) {
		uint64_t p = wp[i];

		CHECK(tmem(&ts, p, 0) == tpat(p) && tmem(&ts, p, 1) == 0xd0000000ULL + p &&
		      tmem(&ts, p, 511) == tpat_last(p), "VMM view of written page %llu: %#llx %#llx %#llx",
		      (unsigned long long)p, (unsigned long long)tmem(&ts, p, 0),
		      (unsigned long long)tmem(&ts, p, 1), (unsigned long long)tmem(&ts, p, 511));
		CHECK(ts.src[p * 512 + 1] == 0, "template written through page %llu", (unsigned long long)p);
		CHECK(tn_read(&vm, BIG_GPA + p * 4096) == tpat(p), "tenant: copied page %llu",
		      (unsigned long long)p);
	}
	CHECK(count_private(ts.mem, TS_PAGES) == nw, "private slot pages %ld",
	      count_private(ts.mem, TS_PAGES));

	pf0 = vm.run->hw_pf_resolved;
	tn_write(&vm, BIG_GPA + 5 * 4096 + 8, 0x5005);
	CHECK(vm.run->hw_pf_resolved == pf0, "second write to a logged page faulted");

	/* Read, then write: the read-only template leaf turns into the private page. */
	CHECK(tn_read(&vm, BIG_GPA + 300 * 4096) == tpat(300), "read before write");
	pf0 = vm.run->hw_pf_resolved;
	tn_write(&vm, BIG_GPA + 300 * 4096 + 8, 0x300300);
	CHECK(vm.run->hw_pf_resolved - pf0 == 1, "read-then-write faults %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	CHECK(tn_read(&vm, BIG_GPA + 300 * 4096 + 8) == 0x300300, "read back");
	CHECK(tn_read(&vm, BIG_GPA + 300 * 4096) == tpat(300), "rest of the page copied");

	/* DIRTY_CLEAR: returns the log, clears it, write-protects the pages; contents stay. */
	CHECK(dirty_bits(&vm, 2, TS_PAGES, OFFSCRIPT_RING_DIRTY_CLEAR, bits, 16) == nw + 1, "log before clear");
	CHECK(dirty_bits(&vm, 2, TS_PAGES, 0, bits, 16) == 0, "log after clear");
	pf0 = vm.run->hw_pf_resolved;
	tn_write(&vm, BIG_GPA + 5 * 4096 + 8, 0x5555);
	CHECK(vm.run->hw_pf_resolved - pf0 == 1, "write after clear faults once: %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 16);
	CHECK(n == 1 && bits[0] == 5, "relogged: %d bits", n);
	CHECK(tn_read(&vm, BIG_GPA + 6 * 4096 + 8) == 0xd0000006ULL, "DIRTY_CLEAR keeps contents");

	/* The module writes a fault frame onto a tenant stack in the template slot. */
	vm_entry(&vm, t_read);
	vm.run->cpl3_fault_handler_rip = TENANT_RIP(t_trap_landing);
	vm.run->regs.rsp = BIG_GPA + 16 * 4096;
	vm.run->regs.rdi = 0x50000000;		/* no slot */
	if (run_expect_hc(&vm, 21)) {
		uint64_t f = vm.run->regs.rsi;

		CHECK(f >= BIG_GPA + 15 * 4096 && f < BIG_GPA + 16 * 4096, "frame at %#llx",
		      (unsigned long long)f);
		if (f >= BIG_GPA && f < BIG_GPA + 16 * 4096) {
			CHECK(*(volatile uint64_t *)(ts.mem + (f - BIG_GPA)) == 14 &&
			      *(volatile uint64_t *)(ts.mem + (f - BIG_GPA) + 16) == 0x50000000,
			      "frame contents in slot memory");
			n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 16);
			CHECK(n == 2 && bits[0] == 5 && bits[1] == 15, "frame page logged: %d bits", n);
		}
	}
	vm.run->cpl3_fault_handler_rip = 0;

	/* Errors. */
	CHECK(ring_dirty_log(vm.fd, 2, dlog, TS_PAGES / 8 - 1, 0) && errno == EINVAL, "short bitmap");
	CHECK(ring_dirty_log(vm.fd, 0, dlog, sizeof(dlog), 0) && errno == EINVAL, "read-only slot");
	CHECK(ring_dirty_log(vm.fd, 6, dlog, sizeof(dlog), 0) && errno == EINVAL, "unused slot");
	CHECK(ring_dirty_log(vm.fd, 9, dlog, sizeof(dlog), 0) && errno == EINVAL, "slot index");
	CHECK(ring_dirty_log(vm.fd, 2, dlog, sizeof(dlog), 2) && errno == EINVAL, "flags");
	CHECK(ring_dirty_log(vm.fd, 2, (void *)8, sizeof(dlog), 0) && errno == EFAULT, "bad buffer");

	/* A slot without a template logs the pages mapped writable: a superset. */
	CHECK(dirty_bits(&vm, 1, DATA_SIZE >> 12, OFFSCRIPT_RING_DIRTY_CLEAR, bits, 16) >= 1, "data slot log");
	CHECK(dirty_bits(&vm, 1, DATA_SIZE >> 12, 0, bits, 16) == 0, "data slot log cleared");
	tn_write(&vm, DATA_GPA + 0x5000, 1);
	n = dirty_bits(&vm, 1, DATA_SIZE >> 12, 0, bits, 16);
	CHECK(n >= 1 && bits[0] == 5, "data slot write logged: %d bits, first %llu", n,
	      (unsigned long long)bits[0]);
	vm_close(&vm);
	tslot_close(&ts);
}

static void test_tdirty(void)
{
	test_tdirty_variant(true);
	test_tdirty_variant(false);
}

/*
 * RESET_DIRTY: restored in place, pins kept, no read faults afterwards, one
 * write-protect fault per page written again. Latencies against RECLAIM.
 */
static void test_treset(void)
{
	const uint64_t first = 100, n = 20, big = 1000;
	const int iters = 2000;
	struct vm vm;
	struct tslot ts;
	uint64_t pf0, pages, bits[4], t0, t_reset = 0, t_touch = 0, t_hc = 0;
	long pin0;
	int i, bad = 0;

	tvm_open(&vm, &ts, true);
	tn_touch(&vm, BIG_GPA + first * 4096, n * 4096);
	pin0 = sysfs_param("pinned_pages");
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == n, "reset %llu pages", (unsigned long long)pages);
	CHECK(sysfs_param("pinned_pages") == pin0, "private pages stay pinned: %ld -> %ld", pin0,
	      sysfs_param("pinned_pages"));
	CHECK(dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4) == 0, "log cleared");
	for (uint64_t p = first; p < first + n; p++)
		CHECK(tmem(&ts, p, 0) == tpat(p) && tmem(&ts, p, 511) == tpat_last(p),
		      "VMM view of reset page %llu: %#llx", (unsigned long long)p,
		      (unsigned long long)tmem(&ts, p, 0));
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_sum(&vm, BIG_GPA + first * 4096, n * 4096, 4096) == tpat_sum(first, n), "tenant reads template");
	CHECK(vm.run->hw_pf_resolved == pf0, "reads after reset faulted %llu times",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	pf0 = vm.run->hw_pf_resolved;
	tn_touch(&vm, BIG_GPA + first * 4096, n * 4096);
	CHECK(vm.run->hw_pf_resolved - pf0 == n, "write-protect faults %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == n, "second reset %llu", (unsigned long long)pages);

	/* Steady state: a turn writes 20 pages, then the reset. */
	vm_entry(&vm, t_rtt);
	for (i = 0; i < 1000; i++)
		vm_run(&vm);
	t0 = now_ns();
	for (i = 0; i < iters; i++)
		vm_run(&vm);
	t_hc = now_ns() - t0;
	for (i = 0; i < iters; i++) {
		t0 = now_ns();
		tn_touch(&vm, BIG_GPA + first * 4096, n * 4096);
		t_touch += now_ns() - t0;
		t0 = now_ns();
		bad += ring_reset_dirty(vm.fd, 2, 0, &pages) || pages != n;
		t_reset += now_ns() - t0;
	}
	CHECK(!bad, "%d bad resets", bad);
	printf("    RESET_DIRTY, %llu dirty pages: %.2f us (%.0f ns/page)\n", (unsigned long long)n,
	       t_reset / 1e3 / iters, (double)t_reset / iters / n);
	printf("    turn writing %llu reset pages: %.2f us, %.0f ns per write-protect fault over a %.0f ns round trip\n",
	       (unsigned long long)n, t_touch / 1e3 / iters,
	       ((double)t_touch / iters - (double)t_hc / iters) / n, (double)t_hc / iters);

	/* Bigger resets. */
	t_reset = 0;
	for (i = 0; i < 50; i++) {
		tn_touch(&vm, BIG_GPA, big * 4096);
		t0 = now_ns();
		bad += ring_reset_dirty(vm.fd, 2, 0, &pages) || pages != big;
		t_reset += now_ns() - t0;
	}
	CHECK(!bad, "%d bad big resets", bad);
	printf("    RESET_DIRTY, %llu dirty pages: %.1f us (%.0f ns/page)\n", (unsigned long long)big,
	       t_reset / 1e3 / 50, (double)t_reset / 50 / big);

	/* The same turn with RECLAIM + MADV_DONTNEED instead: every write copies again. */
	t_reset = t_touch = 0;
	for (i = 0; i < 500; i++) {
		t0 = now_ns();
		tn_touch(&vm, BIG_GPA + first * 4096, n * 4096);
		t_touch += now_ns() - t0;
		t0 = now_ns();
		bad += ring_reset_dirty(vm.fd, 2, OFFSCRIPT_RING_RESET_RECLAIM, &pages) || pages != n;
		bad += madvise(ts.mem + first * 4096, n * 4096, MADV_DONTNEED) != 0;
		t_reset += now_ns() - t0;
	}
	CHECK(!bad, "%d bad reclaims", bad);
	printf("    RECLAIM + MADV_DONTNEED instead: %.2f us reset, %.2f us turn (%.0f ns per first-write fault)\n",
	       t_reset / 1e3 / 500, t_touch / 1e3 / 500,
	       ((double)t_touch / 500 - (double)t_hc / iters) / n);

	/* Past the template: reset to zeros. */
	tn_write(&vm, BIG_GPA + 1800 * 4096, 0x77);
	CHECK(tmem(&ts, 1800, 0) == 0x77, "VMM sees write past the template");
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 1, "reset past template %llu",
	      (unsigned long long)pages);
	CHECK(tn_read(&vm, BIG_GPA + 1800 * 4096) == 0 && tmem(&ts, 1800, 0) == 0, "reset to zeros");
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 0, "empty reset %llu", (unsigned long long)pages);

	/* Errors. */
	CHECK(ring_reset_dirty(vm.fd, 1, 0, NULL) && errno == EINVAL, "no template");
	CHECK(ring_reset_dirty(vm.fd, 0, 0, NULL) && errno == EINVAL, "read-only slot");
	CHECK(ring_reset_dirty(vm.fd, 6, 0, NULL) && errno == EINVAL, "unused slot");
	CHECK(ring_reset_dirty(vm.fd, 8, 0, NULL) && errno == EINVAL, "slot index");
	CHECK(ring_reset_dirty(vm.fd, 2, 2, NULL) && errno == EINVAL, "flags");
	vm_close(&vm);
	tslot_close(&ts);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
}

/*
 * RESET_RECLAIM drops every cached page and pin of the slot; after
 * MADV_DONTNEED the slot is just attached again. Without MADV_DONTNEED the
 * private pages are adopted again (the first-touch rule).
 */
static void test_treclaim_variant(bool anon)
{
	struct vm vm;
	struct tslot ts;
	uint64_t pages, bits[4];
	long pin0, pin1;
	int n;

	tvm_open(&vm, &ts, anon);
	pin0 = sysfs_param("pinned_pages");
	tn_touch(&vm, BIG_GPA + 50 * 4096, 50 * 4096);
	CHECK(tn_sum(&vm, BIG_GPA + 200 * 4096, 100 * 4096, 4096) == tpat_sum(200, 100), "reads");
	pin1 = sysfs_param("pinned_pages");
	CHECK(pin1 - pin0 == 150, "pins %ld", pin1 - pin0);
	CHECK(!ring_reset_dirty(vm.fd, 2, OFFSCRIPT_RING_RESET_RECLAIM, &pages) && pages == 50,
	      "reclaim %llu", (unsigned long long)pages);
	CHECK(sysfs_param("pinned_pages") == pin0, "pins after reclaim %ld, before %ld",
	      sysfs_param("pinned_pages"), pin0);
	CHECK(dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4) == 0, "log cleared");

	/* Not yet dropped by the VMM: still private, so adopted as is, and dirty. */
	CHECK(tn_read(&vm, BIG_GPA + 60 * 4096) == BIG_GPA + 60 * 4096, "kept private page adopted");
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4);
	CHECK(n == 1 && bits[0] == 60, "adopted page logged: %d", n);
	CHECK(!ring_reset_dirty(vm.fd, 2, OFFSCRIPT_RING_RESET_RECLAIM, &pages) && pages == 1, "reclaim again");

	CHECK(!madvise(ts.mem, TS_SIZE, MADV_DONTNEED), "MADV_DONTNEED");
	CHECK(count_private(ts.mem, TS_PAGES) == 0, "private pages after MADV_DONTNEED: %ld",
	      count_private(ts.mem, TS_PAGES));
	CHECK(tn_sum(&vm, BIG_GPA + 50 * 4096, 50 * 4096, 4096) == tpat_sum(50, 50), "template again");
	CHECK(dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4) == 0, "reads after reclaim not logged");
	CHECK(count_private(ts.mem, TS_PAGES) == 0, "still no private pages");
	CHECK(sysfs_param("pinned_pages") - pin0 == 50, "template pins only: %ld", sysfs_param("pinned_pages") - pin0);
	vm_close(&vm);
	tslot_close(&ts);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
}

static void test_treclaim(void)
{
	test_treclaim_variant(true);
	test_treclaim_variant(false);
}

/*
 * INVAL_RANGE drops cached template pages but keeps the log; a reset then
 * takes back the private pages; detaching and replacing the slot.
 */
static void test_tinval(void)
{
	struct vm vm;
	struct tslot ts;
	uint64_t pages, bits[4];
	int n;

	tvm_open(&vm, &ts, true);
	tn_touch(&vm, BIG_GPA + 10 * 4096, 4 * 4096);
	CHECK(tn_read(&vm, BIG_GPA + 20 * 4096) == tpat(20), "read");
	CHECK(!ring_inval(vm.fd, BIG_GPA + 11 * 4096, 4096), "partial inval");
	CHECK(dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4) == 4, "log kept");
	CHECK(tn_read(&vm, BIG_GPA + 11 * 4096) == BIG_GPA + 11 * 4096, "readopted after partial inval");
	CHECK(!ring_inval(vm.fd, 0, ~0ULL), "inval all");
	CHECK(sysfs_param("pinned_pages") == 0, "pins after inval all %ld", sysfs_param("pinned_pages"));
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4);
	CHECK(n == 4 && bits[0] == 10 && bits[3] == 13, "log kept after inval all: %d", n);
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 4, "reset without pstates %llu",
	      (unsigned long long)pages);
	CHECK(tmem(&ts, 12, 0) == tpat(12), "private page restored");
	CHECK(tn_sum(&vm, BIG_GPA + 10 * 4096, 4 * 4096, 4096) == tpat_sum(10, 4), "tenant reads template");
	CHECK(dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4) == 0, "clean");

	/* Detach: the slot is plain memory again (the VMM's pages as they are). */
	tn_write(&vm, BIG_GPA + 30 * 4096, 0x3030);
	CHECK(!ring_set_template(vm.fd, 2, NULL, 0, 0), "detach");
	CHECK(tn_read(&vm, BIG_GPA + 30 * 4096) == 0x3030, "detached: private page");
	CHECK(tn_read(&vm, BIG_GPA + 31 * 4096) == 0, "detached: anonymous zero");
	CHECK(ring_reset_dirty(vm.fd, 2, 0, NULL) && errno == EINVAL, "reset after detach");
	CHECK(!ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, OFFSCRIPT_RING_TEMPLATE_ENABLE), "attach again");
	CHECK(tn_read(&vm, BIG_GPA + 32 * 4096) == tpat(32), "attached again");
	/* The plain slot made page 31 private: the first-touch rule adopts it. */
	CHECK(tn_read(&vm, BIG_GPA + 31 * 4096) == 0, "page made private while detached");
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4);
	CHECK(n == 1 && bits[0] == 31, "adopted after re-attach: %d", n);
	/* Replacing the slot detaches too. */
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, TS_SIZE, ts.mem, 0), "replace slot");
	CHECK(ring_reset_dirty(vm.fd, 2, 0, NULL) && errno == EINVAL, "reset after replace");
	CHECK(tn_read(&vm, BIG_GPA + 33 * 4096) == 0, "replaced: anonymous zero");
	vm_close(&vm);
	tslot_close(&ts);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
}

/*
 * Mode B: one template page at two (and more) VAs, written through either;
 * guest page tables inside the template slot, changed and reset.
 */
static void test_talias(void)
{
	const uint64_t A = 0x40500000ULL, B = 0x010000100000ULL, P = (A - BIG_GPA) >> 12;
	const uint64_t T = 1400, R = 0x030000000000ULL, W = 0x030000200000ULL;
	struct vm vm;
	struct gpt g;
	struct tslot ts;
	uint8_t *bh, *sh;
	uint64_t pf0, pages, bits[4], C[6];
	int n, i;

	modeb_setup(&vm, &g, &bh, &sh);
	tslot_open(&ts, true);
	/* Template page T is a guest page table: entry 0 -> template page 1300. */
	ts.src[T * 512] = (BIG_GPA + 1300 * 4096) | G_P | G_RW | G_NX;
	ts.src[T * 512 + 511] = 0;
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, TS_SIZE, ts.mem, 0), "slot 2");
	CHECK(!ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, OFFSCRIPT_RING_TEMPLATE_ENABLE), "template");
	gpt_map(&g, A, A | G_P | G_RW | G_NX, 1);
	gpt_map(&g, B, A | G_P | G_RW | G_NX, 1);
	for (i = 0; i < 6; i++) {
		C[i] = 0x020000000000ULL + i * 0x1000;
		gpt_map(&g, C[i], A | G_P | G_RW | G_NX, 1);
	}
	gpt_map(&g, R, (BIG_GPA + T * 4096) | G_P | G_RW, 2);	/* PD entry -> table in the template */
	gpt_map(&g, W, (BIG_GPA + T * 4096) | G_P | G_RW | G_NX, 1);

	CHECK(tn_read(&vm, A) == tpat(P), "read A");
	CHECK(tn_read(&vm, B) == tpat(P), "read B");
	tn_write(&vm, B + 8, 0xb0b0);
	CHECK(tn_read(&vm, A + 8) == 0xb0b0, "A sees the write through B");
	CHECK(tn_read(&vm, A) == tpat(P), "A: rest of the page");
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4);
	CHECK(n == 1 && bits[0] == P, "dirty: %d bits, first %llu", n, (unsigned long long)bits[0]);
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 1, "reset %llu", (unsigned long long)pages);
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, A + 8) == 0 && tn_read(&vm, B + 8) == 0, "both clean after reset");
	CHECK(vm.run->hw_pf_resolved == pf0, "aliases stayed mapped: %llu faults",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	pf0 = vm.run->hw_pf_resolved;
	tn_write(&vm, B + 8, 0xc1c1);
	CHECK(vm.run->hw_pf_resolved - pf0 == 1, "write-protect fault through B: %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	CHECK(tn_read(&vm, A + 8) == 0xc1c1, "A sees the second write");
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4);
	CHECK(n == 1 && bits[0] == P, "relogged: %d", n);
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 1, "second reset");
	CHECK(tn_read(&vm, A + 8) == 0 && tn_read(&vm, B + 8) == 0, "both clean after second reset");
	tn_write(&vm, A + 16, 0xa16);
	CHECK(tn_read(&vm, B + 16) == 0xa16, "B sees the write through A");
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 1, "third reset");
	CHECK(tn_read(&vm, B + 16) == 0, "B clean");

	/* More aliases than a page tracks: the oldest are dropped and refault. */
	for (i = 0; i < 6; i++)
		CHECK(tn_read(&vm, C[i]) == tpat(P), "alias %d", i);
	tn_write(&vm, C[5] + 24, 0xc5c5);
	for (i = 0; i < 6; i++)
		CHECK(tn_read(&vm, C[i] + 24) == 0xc5c5, "alias %d sees the write", i);
	CHECK(tn_read(&vm, A + 24) == 0xc5c5 && tn_read(&vm, B + 24) == 0xc5c5, "A and B see it");
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 1, "alias reset");
	for (i = 0; i < 6; i++)
		CHECK(tn_read(&vm, C[i] + 24) == 0, "alias %d clean", i);
	CHECK(tn_read(&vm, A + 24) == 0 && tn_read(&vm, B + 24) == 0, "A and B clean");

	/* A guest page table in the template slot, rewritten by the tenant, then reset. */
	CHECK(tn_read(&vm, R) == tpat(1300), "through the template table");
	tn_write(&vm, W, (BIG_GPA + 1301 * 4096) | G_P | G_RW | G_NX);
	tn_invlpg(&vm, R, 1);
	CHECK(tn_read(&vm, R) == tpat(1301), "through the rewritten entry");
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 4);
	CHECK(n == 1 && bits[0] == T, "table page logged: %d", n);
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 1, "table reset");
	CHECK(tn_read(&vm, R) == tpat(1300), "reset table: old translation back");
	CHECK(tn_read(&vm, A) == tpat(P), "A after the table reset");
	/* A table write that changes nothing keeps the shadow leaves. */
	tn_write(&vm, W + 8, 0);
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 1, "unchanged table reset");
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, R) == tpat(1300) && tn_read(&vm, A) == tpat(P), "reads");
	CHECK(vm.run->hw_pf_resolved == pf0, "unchanged table kept leaves: %llu faults",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	/* RECLAIM after a table change drops the derived leaves too. */
	tn_write(&vm, W, (BIG_GPA + 1302 * 4096) | G_P | G_RW | G_NX);
	tn_invlpg(&vm, R, 1);
	CHECK(tn_read(&vm, R) == tpat(1302), "rewritten again");
	CHECK(!ring_reset_dirty(vm.fd, 2, OFFSCRIPT_RING_RESET_RECLAIM, &pages) && pages == 1, "reclaim");
	CHECK(!madvise(ts.mem, TS_SIZE, MADV_DONTNEED), "MADV_DONTNEED");
	CHECK(tn_read(&vm, R) == tpat(1300), "reclaimed table: old translation back");
	vm_close(&vm);
	tslot_close(&ts);
	munmap(bh, 8ULL << 20);
	munmap(sh, 1ULL << 20);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
}

/*
 * Mode B, RESET_DIRTY (flags 0): surgical per-entry guest page-table
 * invalidation keeps unrelated shadow mappings warm (e.g. PML4[0] runtime and
 * code stay mapped with zero refaults when PML4[2] demand-commits new pages or
 * allocates a new guest PT page), while dropping only changed entries. Also
 * exercises multi-site guest PT aliasing (full-zap fallback and recovery).
 */
static void test_tptsurgical(void)
{
	/* Template slot page indices used for guest page tables (zeroed before attach). */
	enum {
		T_PML4 = 1399,		/* Level 4 guest PML4 itself in the template slot */
		T_PDPT2 = 1400,
		T_PD2 = 1401,
		T_PT20 = 1402,
		T_PT_NEW = 1403,	/* inside TS_TPAGES, write-first (!ps->tpage) */
		T_PDPT_M1 = 1404,
		T_PD_M1 = 1405,
		T_PDPT_M2 = 1406,
		T_PD_M2 = 1407,
		T_PT_MULTI = 1408,	/* linked into both PML4[3] and PML4[4] */
		T_PD_L3 = 1409,		/* dynamic Level-3 (PDPT_2[1]) child PD */
		T_PT_L3 = 1410,
		T_PDPT_L4 = 1411,	/* dynamic Level-4 (PML4[5]) child PDPT */
		T_PD_L4 = 1412,
		T_PT_L4 = 1413,
		T_PT_PAST = 1700,	/* past TS_TPAGES (all-zero template tail) */
	};
	const uint64_t PML4_0_TMPL = 0x40200000ULL;	/* 16 clean template pages in PML4[0] */
	const uint64_t PML4_0_SLOT3 = 0x40300000ULL;	/* clean non-template Slot 3 page in PML4[0] */
	const uint64_t PML4_2_CLEAN = 0x010000000000ULL;/* 4 clean pages in PT_2_0[0..3] */
	const uint64_t PML4_2_RUN = 0x010000004000ULL;	/* 8 unmapped pages in PT_2_0[4..11] */
	const uint64_t PML4_2_DYN = 0x010000400000ULL;	/* PD_2[2]: unmapped in L1 */
	const uint64_t PML4_2_REUSE = 0x010000600000ULL;/* PD_2[3]: unmapped in L1 */
	const uint64_t PML4_2_PAST = 0x010000800000ULL;	/* PD_2[4]: unmapped in L1 */
	const uint64_t PML4_2_L3 = 0x010040000000ULL;	/* PDPT_2[1]: unmapped 1 GiB window */
	const uint64_t PML4_3_BASE = 0x018000000000ULL;	/* multi-site site A */
	const uint64_t PML4_4_BASE = 0x020000000000ULL;	/* multi-site site B */
	const uint64_t PML4_5_L4 = 0x028000000000ULL;	/* PML4[5]: unmapped 512 GiB window */
	const uint64_t TMPL_RW_BASE = 0x030000000000ULL;/* PML4[6]: tenant R/W alias to PT pages */
	struct vm vm;
	struct gpt g;
	struct tslot ts;
	uint8_t *bh, *sh;
	uint64_t pf0, pages, i, pml4_gpa;
	static const uint64_t pt_pages[] = {
		T_PML4, T_PDPT2, T_PD2, T_PT20, T_PT_NEW,
		T_PDPT_M1, T_PD_M1, T_PDPT_M2, T_PD_M2, T_PT_MULTI,
		T_PD_L3, T_PT_L3, T_PDPT_L4, T_PD_L4, T_PT_L4,
	};

#define TMPL_GPA(pg) (BIG_GPA + (uint64_t)(pg) * 4096ULL)
#define TMPL_RW(pg)  (TMPL_RW_BASE + (uint64_t)(pg) * 4096ULL)

	modeb_setup(&vm, &g, &bh, &sh);
	tslot_open(&ts, true);
	*(uint64_t *)sh = 0x51515151ULL;
	*(uint64_t *)(vm.data + 0x1000) = 0x20012001ULL;

	for (i = 0; i < sizeof(pt_pages) / sizeof(pt_pages[0]); i++)
		memset(&ts.src[pt_pages[i] * 512], 0, 4096);

	/* PML4[0] clean mappings: 16 template pages + non-template Slot 3 + Slot 1 data. */
	for (i = 0; i < 16; i++)
		gpt_map(&g, PML4_0_TMPL + i * 4096, TMPL_GPA(512 + i) | G_P | G_RW | G_NX, 1);
	gpt_map(&g, PML4_0_SLOT3, SMALL_GPA | G_P | G_RW | G_NX, 1);

	/* PML4[6]: tenant-writable view of the template PT pages so CPL3 can mutate them. */
	for (i = 0; i < sizeof(pt_pages) / sizeof(pt_pages[0]); i++)
		gpt_map(&g, TMPL_RW(pt_pages[i]), TMPL_GPA(pt_pages[i]) | G_P | G_RW | G_NX, 1);
	gpt_map(&g, TMPL_RW(T_PT_PAST), TMPL_GPA(T_PT_PAST) | G_P | G_RW | G_NX, 1);

	/* Copy PML4 (with PML4[0] and PML4[6]) into template page T_PML4, then wire PML4[2..4]. */
	memcpy(&ts.src[T_PML4 * 512], gpa_ptr(&vm, PT_BASE), 4096);
	ts.src[T_PML4 * 512 + 2] = TMPL_GPA(T_PDPT2) | G_P | G_RW;
	ts.src[T_PML4 * 512 + 3] = TMPL_GPA(T_PDPT_M1) | G_P | G_RW;
	ts.src[T_PML4 * 512 + 4] = TMPL_GPA(T_PDPT_M2) | G_P | G_RW;

	/* PML4[2] clean template hierarchy: PDPT_2 -> PD_2 -> PT_2_0[0..3]. */
	ts.src[T_PDPT2 * 512 + 0] = TMPL_GPA(T_PD2) | G_P | G_RW;
	ts.src[T_PD2 * 512 + 0] = TMPL_GPA(T_PT20) | G_P | G_RW;
	for (i = 0; i < 4; i++)
		ts.src[T_PT20 * 512 + i] = TMPL_GPA(100 + i) | G_P | G_RW | G_NX;

	/* Multi-site hierarchy: PML4[3] and PML4[4] both point to T_PT_MULTI. */
	ts.src[T_PDPT_M1 * 512 + 0] = TMPL_GPA(T_PD_M1) | G_P | G_RW;
	ts.src[T_PD_M1 * 512 + 0] = TMPL_GPA(T_PT_MULTI) | G_P | G_RW;
	ts.src[T_PDPT_M2 * 512 + 0] = TMPL_GPA(T_PD_M2) | G_P | G_RW;
	ts.src[T_PD_M2 * 512 + 0] = TMPL_GPA(T_PT_MULTI) | G_P | G_RW;
	ts.src[T_PT_MULTI * 512 + 0] = TMPL_GPA(200) | G_P | G_RW | G_NX;

	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, TS_SIZE, ts.mem, 0), "slot 2");
	CHECK(!ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, OFFSCRIPT_RING_TEMPLATE_ENABLE), "template");
	pml4_gpa = TMPL_GPA(T_PML4);
	CHECK(!ioctl(vm.fd, OFFSCRIPT_RING_SET_GUEST_PML4, &pml4_gpa), "SET_GUEST_PML4 template");

	/* Turn 1: populate PML4[0] and clean PML4[2] shadow PTEs. */
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "PML4[0] data read");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "PML4[0] slot 3 read");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "PML4[0] template sum");
	CHECK(tn_sum(&vm, PML4_2_CLEAN, 4 * 4096, 4096) == tpat_sum(100, 4), "PML4[2] clean sum");

	/* Baseline warm read: zero faults. */
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "warm data read");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "warm slot 3 read");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "warm PML4[0] sum");
	CHECK(tn_sum(&vm, PML4_2_CLEAN, 4 * 4096, 4096) == tpat_sum(100, 4), "warm PML4[2] sum");
	CHECK(vm.run->hw_pf_resolved == pf0, "baseline warm reads faulted %llu times",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

	/*
	 * Turn 1 mutations across all 4 PT levels:
	 *  (a) Level 1: 8 contiguous new PTEs in existing PT_2_0[4..11] (coalesced run)
	 *      + in-place remap of existing PT_2_0[1] (page 101 -> page 109);
	 *  (b) Level 2: dynamically allocate T_PT_NEW (write-first, !ps->tpage) at PD_2[2];
	 *  (c) Level 3: dynamically link T_PD_L3 -> T_PT_L3 at PDPT_2[1] (1 GiB window);
	 *  (d) Level 4: dynamically link T_PDPT_L4 -> T_PD_L4 -> T_PT_L4 at PML4[5] (512 GiB).
	 */
	for (i = 0; i < 8; i++) {
		tn_write(&vm, TMPL_RW(T_PT20) + (4 + i) * 8, TMPL_GPA(300 + i) | G_P | G_RW | G_NX);
		tn_write(&vm, PML4_2_RUN + i * 4096, 0xaa00ULL + i);
		CHECK(tn_read(&vm, PML4_2_RUN + i * 4096) == 0xaa00ULL + i, "run page %llu", (unsigned long long)i);
	}
	tn_write(&vm, TMPL_RW(T_PT20) + 1 * 8, TMPL_GPA(109) | G_P | G_RW | G_NX);
	tn_invlpg(&vm, PML4_2_CLEAN + 4096, 1);
	CHECK(tn_read(&vm, PML4_2_CLEAN + 4096) == tpat(109), "in-place remapped PTE");

	tn_write(&vm, TMPL_RW(T_PT_NEW) + 0, TMPL_GPA(320) | G_P | G_RW | G_NX);
	tn_write(&vm, TMPL_RW(T_PD2) + 2 * 8, TMPL_GPA(T_PT_NEW) | G_P | G_RW);
	tn_write(&vm, PML4_2_DYN, 0xbeef4000ULL);
	CHECK(tn_read(&vm, PML4_2_DYN) == 0xbeef4000ULL, "dynamic PML4[2] page written");

	tn_write(&vm, TMPL_RW(T_PT_L3) + 0, TMPL_GPA(330) | G_P | G_RW | G_NX);
	tn_write(&vm, TMPL_RW(T_PD_L3) + 0, TMPL_GPA(T_PT_L3) | G_P | G_RW);
	tn_write(&vm, TMPL_RW(T_PDPT2) + 1 * 8, TMPL_GPA(T_PD_L3) | G_P | G_RW);
	tn_write(&vm, PML4_2_L3, 0x13131313ULL);
	CHECK(tn_read(&vm, PML4_2_L3) == 0x13131313ULL, "Level 3 dynamic mapping");

	tn_write(&vm, TMPL_RW(T_PT_L4) + 0, TMPL_GPA(331) | G_P | G_RW | G_NX);
	tn_write(&vm, TMPL_RW(T_PD_L4) + 0, TMPL_GPA(T_PT_L4) | G_P | G_RW);
	tn_write(&vm, TMPL_RW(T_PDPT_L4) + 0, TMPL_GPA(T_PD_L4) | G_P | G_RW);
	tn_write(&vm, TMPL_RW(T_PML4) + 5 * 8, TMPL_GPA(T_PDPT_L4) | G_P | G_RW);
	tn_write(&vm, PML4_5_L4, 0x14141414ULL);
	CHECK(tn_read(&vm, PML4_5_L4) == 0x14141414ULL, "Level 4 dynamic mapping");

	/* Reset dirty (flags = 0): surgical invalidation must keep PML4[0] and untouched PML4[2] warm! */
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages > 0, "surgical reset %llu",
	      (unsigned long long)pages);

	/* Turn 2: assert ZERO refaults on PML4[0] and unchanged PT_2_0[0,2,3]. */
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "Turn 2 PML4[0] data");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "Turn 2 PML4[0] slot 3");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "Turn 2 PML4[0] template");
	CHECK(tn_read(&vm, PML4_2_CLEAN + 0 * 4096) == tpat(100), "Turn 2 PT_2_0[0]");
	CHECK(tn_read(&vm, PML4_2_CLEAN + 2 * 4096) == tpat(102), "Turn 2 PT_2_0[2]");
	CHECK(tn_read(&vm, PML4_2_CLEAN + 3 * 4096) == tpat(103), "Turn 2 PT_2_0[3]");
	CHECK(vm.run->hw_pf_resolved == pf0, "PML4[0] / clean PML4[2] refaulted %llu times after surgical reset",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

	/* Remapped PT_2_0[1] must refault once and see restored L1 page 101. */
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, PML4_2_CLEAN + 4096) == tpat(101), "PT_2_0[1] restored to page 101");
	CHECK(vm.run->hw_pf_resolved - pf0 == 1, "remapped PT_2_0[1] refaults once: %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

	/* Verify dynamically mapped pages at L1/L2/L3/L4 were dropped and fault cleanly. */
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_2_DYN;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_2_DYN,
	      "0x0100_0040_0000 faults as unmapped after reset");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_2_RUN;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_2_RUN,
	      "coalesced run start faults as unmapped");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_2_RUN + 7 * 4096;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_2_RUN + 7 * 4096,
	      "coalesced run end faults as unmapped");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_2_L3;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_2_L3,
	      "Level 3 window faults as unmapped");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_5_L4;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_5_L4,
	      "Level 4 window faults as unmapped");
	CHECK(tmem(&ts, 320, 0) == tpat(320) && tmem(&ts, 300, 0) == tpat(300),
	      "backing template pages restored");

	/*
	 * Turn 2: reuse the SAME T_PT_NEW frame at a DIFFERENT 2 MiB window (PD_2[3])
	 * AND allocate a PT page past TS_TPAGES (T_PT_PAST at PD_2[4]). Neither may
	 * falsely trigger pt_multi or full zap.
	 */
	tn_write(&vm, TMPL_RW(T_PT_NEW) + 0, TMPL_GPA(321) | G_P | G_RW | G_NX);
	tn_write(&vm, TMPL_RW(T_PD2) + 3 * 8, TMPL_GPA(T_PT_NEW) | G_P | G_RW);
	tn_write(&vm, PML4_2_REUSE, 0xcafe6000ULL);
	CHECK(tn_read(&vm, PML4_2_REUSE) == 0xcafe6000ULL, "reused PT frame written");

	tn_write(&vm, TMPL_RW(T_PT_PAST) + 0, TMPL_GPA(322) | G_P | G_RW | G_NX);
	tn_write(&vm, TMPL_RW(T_PD2) + 4 * 8, TMPL_GPA(T_PT_PAST) | G_P | G_RW);
	tn_write(&vm, PML4_2_PAST, 0xd00d8000ULL);
	CHECK(tn_read(&vm, PML4_2_PAST) == 0xd00d8000ULL, "past-template PT frame written");

	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages > 0, "reuse/past reset %llu",
	      (unsigned long long)pages);
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "Turn 3 PML4[0] data");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "Turn 3 PML4[0] slot 3");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "Turn 3 PML4[0] template");
	CHECK(tn_sum(&vm, PML4_2_CLEAN, 4 * 4096, 4096) == tpat_sum(100, 4), "Turn 3 PML4[2] clean");
	CHECK(vm.run->hw_pf_resolved == pf0, "frame reuse / past-template PT caused %llu refaults",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_2_REUSE;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_2_REUSE,
	      "reused window faults as unmapped");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_2_PAST;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_2_PAST,
	      "past-template window faults as unmapped");

	/*
	 * Multi-site fallback: T_PT_MULTI is linked into both PML4[3] and PML4[4].
	 * Walking both sets pt_multi = 1; mutating T_PT_MULTI and resetting must
	 * fall back to a full zap so BOTH virtual windows drop the added mapping.
	 */
	CHECK(tn_read(&vm, PML4_3_BASE) == tpat(200), "multi site A clean");
	CHECK(tn_read(&vm, PML4_4_BASE) == tpat(200), "multi site B clean (sets pt_multi)");
	tn_write(&vm, TMPL_RW(T_PT_MULTI) + 8, TMPL_GPA(201) | G_P | G_RW | G_NX);
	tn_write(&vm, PML4_3_BASE + 4096, 0x33334444ULL);
	CHECK(tn_read(&vm, PML4_4_BASE + 4096) == 0x33334444ULL, "multi site B sees site A write");

	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages >= 2, "multi reset %llu",
	      (unsigned long long)pages);

	/* Both sites' added mappings must fault cleanly as unmapped. */
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_3_BASE + 4096;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_3_BASE + 4096,
	      "multi site A +4096 dropped by full zap");
	vm_entry(&vm, t_read);
	vm.run->regs.rdi = PML4_4_BASE + 4096;
	CHECK(run_expect(&vm, OFFSCRIPT_RING_EXIT_FAULT) && vm.run->fault_addr == PML4_4_BASE + 4096,
	      "multi site B +4096 dropped by full zap");

	/* Confirm full zap actually ran (PML4[0] refaults) and clean state survives. */
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "PML4[0] repopulated after full zap");
	CHECK(vm.run->hw_pf_resolved - pf0 >= 16, "full zap refaulted PML4[0] (%llu faults)",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	CHECK(tn_read(&vm, PML4_3_BASE) == tpat(200), "multi site A clean after full zap");

	/* Recovery: after full zap cleared pt_meta, single-site edit in PML4[2] is surgical again. */
	CHECK(tn_sum(&vm, PML4_2_CLEAN, 4 * 4096, 4096) == tpat_sum(100, 4), "PML4[2] repopulated");
	tn_write(&vm, TMPL_RW(T_PT20) + 4 * 8, TMPL_GPA(300) | G_P | G_RW | G_NX);
	tn_write(&vm, PML4_2_RUN, 0x9999ULL);
	CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages >= 2, "post-recovery surgical reset");
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "PML4[0] warm after recovery");
	CHECK(vm.run->hw_pf_resolved == pf0, "post-recovery refaults %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

#undef TMPL_GPA
#undef TMPL_RW
	vm_close(&vm);
	tslot_close(&ts);
	munmap(bh, 8ULL << 20);
	munmap(sh, 1ULL << 20);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
}

/*
 * Mode B surgical INVAL_RANGE:
 *  1. High Mode-B GVA range zaps only [start, end), keeping PML4[0] code,
 *     data, non-template and template leaves warm (0 refaults).
 *  2. Sub-range inside a template slot unmaps every alias of those pages via
 *     rmap, adopts host-private writes on next touch, preserves the dirty log,
 *     and keeps untouched PML4[0] leaves warm (0 refaults).
 *  3. Host write to a clean template-slot guest PT page + sub-range INVAL_RANGE
 *     drops only changed derived entries while keeping PML4[0] warm.
 *  4. Any overlap with a non-template slot in Mode B falls back to a full clear
 *     (pinned_pages == 0).
 */
static void test_tinvalmodeb(void)
{
	enum {
		P_DIRTY = 10,
		P_ALIAS = 101,
		T_PT = 1400,
	};
	const uint64_t PML4_0_TMPL = BIG_GPA + 512 * 4096ULL;
	const uint64_t PML4_0_ALIAS = BIG_GPA + P_ALIAS * 4096ULL;
	const uint64_t PML4_0_DIRTY = BIG_GPA + P_DIRTY * 4096ULL;
	const uint64_t PML4_0_SLOT3 = SMALL_GPA;
	const uint64_t HIGH_TMPL_PT = 0x010000000000ULL;
	const uint64_t HIGH_GVA_A = 0x010000200000ULL;
	struct vm vm;
	struct gpt g;
	struct tslot ts;
	uint8_t *bh, *sh;
	uint64_t pf0, pte_high_a, bits[8], i;
	int n;

	modeb_setup(&vm, &g, &bh, &sh);
	tslot_open(&ts, false);
	*(uint64_t *)sh = 0x51515151ULL;
	*(uint64_t *)(vm.data + 0x1000) = 0x20012001ULL;

	/* Template page T_PT is a guest PT for HIGH_TMPL_PT (4 entries). */
	memset(&ts.src[T_PT * 512], 0, 4096);
	ts.src[T_PT * 512 + 0] = (BIG_GPA + 100 * 4096ULL) | G_P | G_RW | G_NX;
	ts.src[T_PT * 512 + 1] = PML4_0_ALIAS | G_P | G_RW | G_NX;
	ts.src[T_PT * 512 + 2] = (BIG_GPA + 102 * 4096ULL) | G_P | G_RW | G_NX;
	ts.src[T_PT * 512 + 3] = (BIG_GPA + 104 * 4096ULL) | G_P | G_RW | G_NX;

	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, TS_SIZE, ts.mem, 0), "slot 2");
	CHECK(!ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, OFFSCRIPT_RING_TEMPLATE_ENABLE), "template");

	for (i = 0; i < 16; i++)
		gpt_map(&g, PML4_0_TMPL + i * 4096, (PML4_0_TMPL + i * 4096) | G_P | G_RW | G_NX, 1);
	gpt_map(&g, PML4_0_ALIAS, PML4_0_ALIAS | G_P | G_RW | G_NX, 1);
	gpt_map(&g, PML4_0_DIRTY, PML4_0_DIRTY | G_P | G_RW | G_NX, 1);
	gpt_map(&g, PML4_0_SLOT3, SMALL_GPA | G_P | G_RW | G_NX, 1);
	gpt_map(&g, HIGH_TMPL_PT, (BIG_GPA + T_PT * 4096ULL) | G_P | G_RW, 2);
	pte_high_a = gpt_map(&g, HIGH_GVA_A, (BIG_GPA + 110 * 4096ULL) | G_P | G_RW | G_NX, 1);

	/* Warm PML4[0] + high Mode-B mappings, and dirty P_DIRTY so dirty log is non-empty. */
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "warm data");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "warm slot 3");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "warm tmpl");
	CHECK(tn_read(&vm, PML4_0_ALIAS) == tpat(P_ALIAS), "warm identity alias");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 1 * 4096) == tpat(P_ALIAS), "warm high alias");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 2 * 4096) == tpat(102), "warm high pt[2]");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 3 * 4096) == tpat(104), "warm high pt[3]");
	CHECK(tn_read(&vm, HIGH_GVA_A) == tpat(110), "warm high gva A");
	tn_write(&vm, PML4_0_DIRTY, 0x10101010ULL);
	CHECK(tn_read(&vm, PML4_0_DIRTY) == 0x10101010ULL, "dirty page written");

	/* Baseline warm read: zero faults. */
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "base data");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "base slot 3");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "base tmpl");
	CHECK(tn_read(&vm, PML4_0_ALIAS) == tpat(P_ALIAS), "base identity alias");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 1 * 4096) == tpat(P_ALIAS), "base high alias");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 3 * 4096) == tpat(104), "base high pt[3]");
	CHECK(vm.run->hw_pf_resolved == pf0, "baseline warm reads faulted %llu",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

	/* 1. High Mode-B GVA INVAL_RANGE: zaps HIGH_GVA_A with 0 refaults on PML4[0]. */
	*gpa_ptr(&vm, pte_high_a) = (BIG_GPA + 111 * 4096ULL) | G_P | G_RW | G_NX;
	CHECK(!ring_inval(vm.fd, HIGH_GVA_A, 4096), "high GVA inval");
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "post-high-inval data");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "post-high-inval slot 3");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "post-high-inval tmpl");
	CHECK(tn_read(&vm, PML4_0_ALIAS) == tpat(P_ALIAS), "post-high-inval identity alias");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 1 * 4096) == tpat(P_ALIAS), "post-high-inval high alias");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 3 * 4096) == tpat(104), "post-high-inval pt[3]");
	CHECK(vm.run->hw_pf_resolved == pf0, "high GVA inval refaulted PML4[0] %llu times",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, HIGH_GVA_A) == tpat(111), "high GVA sees updated guest PTE");
	CHECK(vm.run->hw_pf_resolved - pf0 == 1, "high GVA refaulted %llu times (want 1)",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));

	/* 2. Host write to clean template-slot page P_ALIAS + sub-range INVAL_RANGE. */
	*(uint64_t *)(ts.mem + P_ALIAS * 4096ULL) = 0xdeadbeef101ULL;
	CHECK(!ring_inval(vm.fd, PML4_0_ALIAS, 4096), "template sub-range inval");
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 8);
	CHECK(n == 1 && bits[0] == P_DIRTY, "dirty log preserved across sub-range inval: n=%d b0=%llu",
	      n, n > 0 ? (unsigned long long)bits[0] : 0ULL);
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "post-tmpl-inval data");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "post-tmpl-inval slot 3");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "post-tmpl-inval tmpl");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 3 * 4096) == tpat(104), "post-tmpl-inval pt[3]");
	CHECK(vm.run->hw_pf_resolved == pf0, "template sub-range inval refaulted PML4[0] %llu times",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	/* Both identity and high aliases were unmapped via rmap and adopt the new host value. */
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 1 * 4096) == 0xdeadbeef101ULL, "high alias adopted host write");
	CHECK(tn_read(&vm, PML4_0_ALIAS) == 0xdeadbeef101ULL, "identity alias adopted host write");
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 8);
	CHECK(n == 2 && bits[0] == P_DIRTY && bits[1] == P_ALIAS, "adopted page logged: n=%d", n);

	/* 3. Host write to clean template-slot guest PT page T_PT + sub-range INVAL_RANGE. */
	((uint64_t *)(ts.mem + T_PT * 4096ULL))[2] = (BIG_GPA + 103 * 4096ULL) | G_P | G_RW | G_NX;
	CHECK(!ring_inval(vm.fd, BIG_GPA + T_PT * 4096ULL, 4096), "template PT sub-range inval");
	pf0 = vm.run->hw_pf_resolved;
	CHECK(tn_read(&vm, DATA_GPA + 0x1000) == 0x20012001ULL, "post-pt-inval data");
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "post-pt-inval slot 3");
	CHECK(tn_sum(&vm, PML4_0_TMPL, 16 * 4096, 4096) == tpat_sum(512, 16), "post-pt-inval tmpl");
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 3 * 4096) == tpat(104), "post-pt-inval untouched pt[3]");
	CHECK(vm.run->hw_pf_resolved == pf0, "template PT inval refaulted untouched pages %llu times",
	      (unsigned long long)(vm.run->hw_pf_resolved - pf0));
	CHECK(tn_read(&vm, HIGH_TMPL_PT + 2 * 4096) == tpat(103), "changed PT entry sees page 103");

	/* 4. Overlap with a non-template slot in Mode B falls back to full clear. */
	CHECK(sysfs_param("pinned_pages") > 0, "pins before non-tmpl inval: %ld",
	      sysfs_param("pinned_pages"));
	CHECK(!ring_inval(vm.fd, SMALL_GPA, 4096), "non-template slot inval in Mode B");
	CHECK(sysfs_param("pinned_pages") == 0, "pinned after non-tmpl Mode-B inval: %ld",
	      sysfs_param("pinned_pages"));
	n = dirty_bits(&vm, 2, TS_PAGES, 0, bits, 8);
	CHECK(n >= 2 && bits[0] == P_DIRTY && bits[1] == P_ALIAS, "dirty log kept after fallback: n=%d", n);
	CHECK(tn_read(&vm, PML4_0_SLOT3) == 0x51515151ULL, "post-fallback slot 3 readable");
	CHECK(tn_read(&vm, PML4_0_ALIAS) == 0xdeadbeef101ULL, "post-fallback alias readable");

	vm_close(&vm);
	tslot_close(&ts);
	munmap(bh, 8ULL << 20);
	munmap(sh, 1ULL << 20);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
}

/*
 * A demand commit onto a template page that is already set up, at an
 * address with no shadow tables yet: FAULT_RETURN's install needs a table,
 * which the fast path cannot allocate (it sets @again and goes the slow way).
 * The slow pass must start with @again clear, or it returns before restoring
 * the frame and the tenant resumes after its FAULT_RETURN syscall.
 */
static void test_tfaultret(void)
{
	const uint64_t A = 0x40500000ULL, P = (A - BIG_GPA) >> 12;
	const uint64_t D = 0x050000000000ULL;	/* a PML4 entry of its own */
	struct vm vm;
	struct gpt g;
	struct tslot ts;
	uint8_t *bh, *sh;
	uint64_t *fix, *res, pte;

	modeb_setup(&vm, &g, &bh, &sh);
	tslot_open(&ts, false);
	ts.src[P * 512 + 1] = 0xc0ffee;
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, TS_SIZE, ts.mem, 0), "slot 2");
	CHECK(!ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, OFFSCRIPT_RING_TEMPLATE_ENABLE), "template");
	gpt_map(&g, A, A | G_P | G_RW | G_NX, 1);
	pte = gpt_map(&g, D, 0, 1);
	/* Pins template page P, so the commit below needs only a shadow table. */
	CHECK(tn_read(&vm, A) == tpat(P), "read A");

	fix = gpa_ptr(&vm, FIXTAB_GPA);
	memset(fix, 0, 64);
	fix[0] = D;
	fix[1] = pte;
	fix[2] = A | G_P | G_RW | G_NX;
	fix[3] = TENANT_RIP(t_trap_landing);
	res = gpa_ptr(&vm, DATA_GPA + 0x1000);
	memset(res, 0, 256);
	vm_entry(&vm, t_fault_main);
	vm.run->regs.r15 = TENANT_RIP(t_handler);
	vm.run->regs.r14 = D + 8;
	vm.run->regs.r13 = DATA_GPA + 0x1000;
	if (!run_expect_hc(&vm, 20)) {
		failures++;	/* hypercall 21: resumed after FAULT_RETURN, into the trap path */
	} else {
		CHECK(res[12] == 0xc0ffee, "committed load through the template %#llx",
		      (unsigned long long)res[12]);
		CHECK(res[0] == 0x1111111111111111ULL && res[11] == 0xbbbbbbbbbbbbbbbbULL,
		      "registers restored: rax %#llx r11 %#llx", (unsigned long long)res[0],
		      (unsigned long long)res[11]);
		CHECK(fix[4] == 1 && fix[5] == 1 && fix[6] == 1, "handler counts pf=%llu ud=%llu de=%llu",
		      (unsigned long long)fix[4], (unsigned long long)fix[5], (unsigned long long)fix[6]);
	}
	CHECK(tn_read(&vm, D) == tpat(P), "D aliases A");
	vm_close(&vm);
	tslot_close(&ts);
	munmap(bh, 8ULL << 20);
	munmap(sh, 1ULL << 20);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
}

/*
 * Tenant YMM state survives in-kernel exits (syscalls and template write
 * faults, which pin on the slow path the first time and only write-protect
 * after a reset).
 */
static void test_tfpu(void)
{
	struct vm vm;
	struct tslot ts;
	uint8_t *ymm;
	uint64_t pages;
	long fast0, slow0;
	int round, i;

	tvm_open(&vm, &ts, true);
	ymm = vm.data + 0x1000;
	for (round = 0; round < 3; round++) {
		for (i = 0; i < 512; i++)
			ymm[i] = (uint8_t)(i * 13 + 7 + round);
		memset(ymm + 512, 0, 512);
		fast0 = sysfs_param("exits_fast");
		slow0 = sysfs_param("exits_slow");
		vm_entry(&vm, t_fpu);
		vm.run->regs.rbx = DATA_GPA + 0x1000;
		vm.run->regs.r12 = 64;
		vm.run->regs.r13 = 4096;
		vm.run->regs.r14 = BIG_GPA + 0x10;
		if (run_expect_hc(&vm, 16))
			CHECK(!memcmp(ymm, ymm + 512, 512), "round %d: tenant YMM0-15 changed across in-kernel exits",
			      round);
		printf("    round %d: in-kernel exits %ld fast, %ld slow\n", round,
		       sysfs_param("exits_fast") - fast0, sysfs_param("exits_slow") - slow0);
		CHECK(tmem(&ts, 63, 2) == 1 && tmem(&ts, 0, 2) == 64, "stores landed");
		CHECK(!ring_reset_dirty(vm.fd, 2, 0, &pages) && pages == 64, "reset %llu", (unsigned long long)pages);
	}
	vm_close(&vm);
	tslot_close(&ts);
}

/* Template attach errors. */
static void test_terrors(void)
{
	struct vm vm;
	struct tslot ts;
	uint8_t *other;

	tslot_open(&ts, true);
	vm_open(&vm, true, OFFSCRIPT_RING_MEM_EXECUTABLE | OFFSCRIPT_RING_MEM_READONLY);
	CHECK(!ring_set_slot(vm.fd, 2, BIG_GPA, TS_SIZE, ts.mem, 0), "slot");
	CHECK(ring_set_template(vm.fd, 0, ts.tmpl, 4096, 1) && errno == EINVAL, "read-only slot");
	CHECK(ring_set_template(vm.fd, 5, ts.tmpl, 4096, 1) && errno == EINVAL, "unused slot");
	CHECK(ring_set_template(vm.fd, 8, ts.tmpl, 4096, 1) && errno == EINVAL, "slot index");
	CHECK(ring_set_template(vm.fd, 2, ts.tmpl, 4096, 3) && errno == EINVAL, "flags");
	CHECK(ring_set_template(vm.fd, 2, ts.tmpl + 8, 4096, 1) && errno == EINVAL, "unaligned address");
	CHECK(ring_set_template(vm.fd, 2, ts.tmpl, 4095, 1) && errno == EINVAL, "unaligned size");
	CHECK(ring_set_template(vm.fd, 2, ts.tmpl, TS_SIZE + 4096, 1) && errno == EINVAL, "larger than the slot");
	CHECK(ring_set_template(vm.fd, 2, ts.mem + 4096, 4096, 1) && errno == EINVAL, "slot's own memory");
	CHECK(ring_set_template(vm.fd, 2, (void *)0xffff800000000000ULL, 4096, 1) && errno == EFAULT,
	      "kernel address");
	/* A template slot shares memory with no other slot, either way round. */
	CHECK(!ring_set_slot(vm.fd, 4, SMALL_GPA, 4096, ts.mem + 8192, 0), "aliasing slot");
	CHECK(ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, 1) && errno == EEXIST, "shared slot memory");
	CHECK(!ring_set_slot(vm.fd, 4, SMALL_GPA, 0, NULL, 0), "remove aliasing slot");
	CHECK(!ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, 1), "attach");
	CHECK(ring_set_slot(vm.fd, 4, SMALL_GPA, 4096, ts.mem + 8192, OFFSCRIPT_RING_MEM_READONLY) &&
	      errno == EEXIST, "later aliasing slot");
	other = alloc_guest_mem(1 << 20, false);
	CHECK(!ring_set_slot(vm.fd, 4, SMALL_GPA, 1 << 20, other, 0), "unrelated slot");
	CHECK(ring_reset_dirty(vm.fd, 4, 0, NULL) && errno == EINVAL, "reset without template");
	/* A template may be empty (all zeros) or as large as the slot. */
	CHECK(!ring_set_template(vm.fd, 4, NULL, 0, 1), "empty template");
	CHECK(tn_read(&vm, SMALL_GPA + 4096) == 0, "empty template reads zero");
	CHECK(!ring_set_template(vm.fd, 2, ts.tmpl, TS_TSIZE, 1), "re-attach");
	vm_close(&vm);
	munmap(other, 1 << 20);
	tslot_close(&ts);
	CHECK(sysfs_param("pinned_pages") == 0, "pins after close %ld", sysfs_param("pinned_pages"));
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

/*
 * SIGKILL a VMM with tenants running on several CPUs: teardown unpins all.
 * arg bit 0: THP slot memory, bit 1: mmap'd run page, bit 2: template slot.
 */
static void *kill_spinner(void *arg)
{
	struct vm vm;
	uint8_t *mem = alloc_guest_mem(4 << 20, (uintptr_t)arg & 1);

	vm_open(&vm, (uintptr_t)arg & 2, OFFSCRIPT_RING_MEM_EXECUTABLE);
	ring_set_slot(vm.fd, 2, BIG_GPA, 4 << 20, mem, 0);
	if ((uintptr_t)arg & 4) {
		int mfd = memfd_create("ring-kill-tmpl", MFD_CLOEXEC);
		void *t;

		if (mfd < 0 || ftruncate(mfd, 2 << 20))
			die("memfd");
		t = mmap(NULL, 2 << 20, PROT_READ, MAP_SHARED, mfd, 0);
		if (t == MAP_FAILED || ring_set_template(vm.fd, 2, t, 2 << 20, OFFSCRIPT_RING_TEMPLATE_ENABLE))
			die("kill template");
	}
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

			for (uintptr_t i = 0; i < 8; i++)
				pthread_create(&t, NULL, kill_spinner, (void *)i);
			for (;;)
				pause();
		}
		usleep(50000 + round * 100000);
		CHECK(sysfs_param("vms") == 8 || round == 0, "vms while running: %ld", sysfs_param("vms"));
		kill(pid, SIGKILL);
		waitpid(pid, &status, 0);
		CHECK(WIFSIGNALED(status) && WTERMSIG(status) == SIGKILL, "child status %#x", status);
		CHECK(sysfs_param("vms") == 0, "vms after kill: %ld", sysfs_param("vms"));
		CHECK(sysfs_param("pinned_pages") == 0, "pinned after kill: %ld", sysfs_param("pinned_pages"));
		CHECK(sysfs_param("table_pages") == 0, "tables after kill: %ld", sysfs_param("table_pages"));
	}
}

/* Many VMs opened, faulted in, closed (half over one shared template). */
static void test_churn(void)
{
	int mfd = memfd_create("ring-churn-tmpl", MFD_CLOEXEC);
	uint8_t *tmpl;

	if (mfd < 0 || ftruncate(mfd, 4ULL << 20))
		die("memfd");
	tmpl = mmap(NULL, 4ULL << 20, PROT_READ, MAP_SHARED, mfd, 0);
	if (tmpl == MAP_FAILED)
		die("template map");
	for (int round = 0; round < 20; round++) {
		struct vm vms[8];
		uint8_t *mem[8];

		for (int i = 0; i < 8; i++) {
			uint64_t stride = 4096 * (1 + (round & 3)), pages = 0;

			vm_open(&vms[i], i & 1, OFFSCRIPT_RING_MEM_EXECUTABLE);
			mem[i] = alloc_guest_mem(4ULL << 20, i & 2);
			ring_set_slot(vms[i].fd, 2, BIG_GPA, 4ULL << 20, mem[i], 0);
			if (i & 4)
				CHECK(!ring_set_template(vms[i].fd, 2, tmpl, 4ULL << 20,
							 OFFSCRIPT_RING_TEMPLATE_ENABLE), "template");
			touch_and_check(&vms[i], mem[i], BIG_GPA, 4ULL << 20, stride);
			if (!(i & 4))
				continue;
			CHECK(!ring_reset_dirty(vms[i].fd, 2, 0, &pages) &&
			      pages == ((4ULL << 20) + stride - 1) / stride, "reset %llu", (unsigned long long)pages);
			vm_entry(&vms[i], t_readloop);
			vms[i].run->regs.rdi = BIG_GPA;
			vms[i].run->regs.rsi = 4ULL << 20;
			vms[i].run->regs.rdx = stride;
			if (run_expect_hc(&vms[i], 15))
				CHECK(vms[i].run->regs.rbx == 0, "template after reset: %#llx",
				      (unsigned long long)vms[i].run->regs.rbx);
			/* Leave some dirty for close to unpin. */
			touch_and_check(&vms[i], mem[i], BIG_GPA, 1ULL << 20, stride);
		}
		for (int i = 0; i < 8; i++) {
			vm_close(&vms[i]);
			munmap(mem[i], 4ULL << 20);
		}
	}
	munmap(tmpl, 4ULL << 20);
	close(mfd);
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
	{ "tmpl", test_tmpl },
	{ "tdirty", test_tdirty },
	{ "treset", test_treset },
	{ "treclaim", test_treclaim },
	{ "tinval", test_tinval },
	{ "talias", test_talias },
	{ "tptsurgical", test_tptsurgical },
	{ "tinvalmodeb", test_tinvalmodeb },
	{ "tfaultret", test_tfaultret },
	{ "tfpu", test_tfpu },
	{ "terrors", test_terrors },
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
