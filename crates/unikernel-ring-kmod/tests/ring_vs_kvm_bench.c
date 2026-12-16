// SPDX-License-Identifier: MIT
/*
 * Native vs /dev/offscript-ring vs /dev/kvm.
 *
 *   ring_vs_kvm_bench [--only native|ring|kvm] [--rtt-iters N] [--op-iters N]
 *                     [--pmu] [--funcs N] [--insns N] [--seed N]
 *
 * 1. Host-crossing round trips: ring SYSCALL hypercall / in-kernel syscall /
 *    #GP-emulated OUT vs KVM OUT exit (KVM_EXIT_IO) / in-kernel CPUID exit,
 *    with the host getppid() syscall as the native baseline.
 * 2. Op-cache workload: a generated chain of --funcs functions (default 32)
 *    of ~--insns instructions each (default 62: ~2000 uops, ~8 KiB) mixing
 *    ALU, multiplies, LEA, loads, load-op-store and predictable branches.
 *    The same bytes run natively, as a CPL3 ring tenant and as a CPL0 KVM
 *    guest; the results must match bit for bit. --mix ilp generates
 *    independent single-uop ALU ops and loads instead, whose IPC can exceed
 *    the 4-wide decoders only when the op cache supplies the ops.
 *
 * Run one mode at a time under perf to compare front-end sources, e.g.
 *   perf stat -e cycles,instructions,de_src_op_disp.op_cache,\
 *     de_src_op_disp.loop_buffer,de_src_op_disp.decoder ring_vs_kvm_bench --only ring
 * or pass --pmu for in-process counters (AMD Zen raw encodings). The KVM
 * counters exclude host mode (exclude_host, the SVM Guest-Only bit), so they
 * count the guest alone, not KVM_RUN's entry, exit and host interrupt work.
 * With perf_event_paranoid >= 2 the in-process counters are user-mode only,
 * which excludes a CPL0 KVM guest; --kvm-cpl3 runs the KVM guest at CPL3
 * (IOPL 3 for its OUT exits) so its guest-mode front end can be counted
 * unprivileged.
 *
 * Experiment knobs for the KVM guest (environment): KVM_CR4_OR and
 * KVM_EFER_OR OR extra bits into the guest's CR4/EFER, KVM_IRQCHIP=1 creates
 * an in-kernel irqchip. See docs/unikernel-cpl3-ring.md for the open
 * question they were added for.
 */
#include "ring_test_util.h"

#include <linux/kvm.h>
#include <linux/perf_event.h>
#include <sys/syscall.h>

#define WL_OFF		0x4000ULL		/* workload offset in the code slot */
#define WL_DATA		(DATA_GPA + 0x10000)	/* workload data page */
#define KVM_MEM		0x400000ULL		/* KVM guest RAM: GPA 0..4 MiB */

static const char *only;
static long rtt_iters = 100000, op_iters = 200000;
static unsigned nfuncs = 32, ninsns = 62, seed = 0x5eed1234;
static bool use_pmu, kvm_cpl3, kvm_thp, mix_ilp;

/* ------------------------------------------------------------------------ */
/* Workload generator (x86-64 machine code)                                   */

struct wl {
	uint8_t buf[64 * 1024];
	size_t len;
	unsigned insns;
	size_t func_bytes;
};

static struct wl wl;
static uint64_t rng_state;

static uint32_t rnd(void)
{
	rng_state ^= rng_state << 13;
	rng_state ^= rng_state >> 7;
	rng_state ^= rng_state << 17;
	return (uint32_t)(rng_state >> 11);
}

/* rax rbx rcx rdx r8 r9 r10 r11: rdi = data, r12 = loop counter, rsp = stack */
static const uint8_t wl_regs[8] = { 0, 3, 1, 2, 8, 9, 10, 11 };

static void put(uint8_t **p, const uint8_t *b, size_t n)
{
	memcpy(*p, b, n);
	*p += n;
}

static void put32(uint8_t **p, uint32_t v)
{
	memcpy(*p, &v, 4);
	*p += 4;
}

/* op r/m64(dst), r64(src) */
static void e_rr(uint8_t **p, uint8_t op, int dst, int src)
{
	uint8_t b[3] = { 0x48 | ((src >> 3) << 2) | (dst >> 3), op,
			 0xc0 | ((src & 7) << 3) | (dst & 7) };
	put(p, b, 3);
}

static void e_imul(uint8_t **p, int dst, int src)
{
	uint8_t b[4] = { 0x48 | ((dst >> 3) << 2) | (src >> 3), 0x0f, 0xaf,
			 0xc0 | ((dst & 7) << 3) | (src & 7) };
	put(p, b, 4);
}

static void e_shift(uint8_t **p, int ext, int dst, uint8_t imm)
{
	uint8_t b[4] = { 0x48 | (dst >> 3), 0xc1, 0xc0 | (ext << 3) | (dst & 7), imm };
	put(p, b, 4);
}

/* lea dst, [base + idx + disp8] */
static void e_lea(uint8_t **p, int dst, int base, int idx, int8_t disp)
{
	uint8_t b[5] = { 0x48 | ((dst >> 3) << 2) | ((idx >> 3) << 1) | (base >> 3), 0x8d,
			 0x44 | ((dst & 7) << 3), ((idx & 7) << 3) | (base & 7), (uint8_t)disp };
	put(p, b, 5);
}

/* op reg, [rdi + disp32] or op [rdi + disp32], reg */
static void e_mem(uint8_t **p, uint8_t op, int reg, uint32_t disp)
{
	uint8_t b[3] = { 0x48 | ((reg >> 3) << 2), op, 0x80 | ((reg & 7) << 3) | 7 };
	put(p, b, 3);
	put32(p, disp);
}

/*
 * --mix ilp: independent single-uop work, 2 ALU ops per load, round-robin over
 * the 8 registers (loads overwrite their register and cut the chains). Its
 * throughput can exceed the 4-wide x86 decoders only when the op cache feeds
 * dispatch, so it shows the front-end difference in time, not just in counts.
 */
static unsigned ilp_slot;

static void e_insn_ilp(uint8_t **p)
{
	int r = wl_regs[ilp_slot % 8];

	if (ilp_slot % 3 == 2) {
		e_mem(p, 0x8b, r, (rnd() % 512) * 8);
	} else {
		uint8_t b[4] = { 0x48 | (r >> 3), 0x83, 0xc0 | (r & 7), (uint8_t)(1 + rnd() % 100) };

		put(p, b, 4);					/* add r, imm8 */
	}
	ilp_slot++;
}

/* One random non-branch instruction. */
static void e_insn(uint8_t **p)
{
	if (mix_ilp) {
		e_insn_ilp(p);
		return;
	}

	static const uint8_t alu[5] = { 0x01, 0x29, 0x31, 0x21, 0x09 };	/* add sub xor and or */
	unsigned r = rnd() % 92;
	int d = wl_regs[rnd() % 8], s = wl_regs[rnd() % 8], t = wl_regs[rnd() % 8];
	uint32_t disp = (rnd() % 512) * 8;

	if (r < 10)
		e_imul(p, d, s);
	else if (r < 45)
		e_rr(p, alu[rnd() % 5], d, s);
	else if (r < 55)
		e_shift(p, rnd() & 1, d, 1 + rnd() % 63);		/* rol / ror */
	else if (r < 65)
		e_lea(p, d, s, t, (int8_t)(rnd() & 0x7f));
	else if (r < 77)
		e_mem(p, 0x8b, d, disp);				/* mov d, [mem] */
	else if (r < 83)
		e_mem(p, 0x03, d, disp);				/* add d, [mem] */
	else if (r < 88)
		e_mem(p, 0x01, s, disp);				/* add [mem], s */
	else
		e_mem(p, 0x89, s, disp);				/* mov [mem], s */
}

static void wl_generate(void)
{
	uint8_t *p = wl.buf, *loop, *funcs_start;
	uint8_t *calls[256];
	uint8_t *fstart[256];
	unsigned f, i;

	rng_state = seed | 1;
	wl.insns = 0;
	/* Driver: uint64_t driver(void *data, uint64_t iterations) */
	put(&p, (const uint8_t[]){ 0x53, 0x41, 0x54, 0x49, 0x89, 0xf4 }, 6); /* push rbx; push r12; mov r12, rsi */
	put(&p, (const uint8_t[]){ 0x31, 0xc0 }, 2);
	for (i = 1; i < 8; i++) {
		int r = wl_regs[i];

		if (r >= 8)
			*p++ = 0x41;
		*p++ = 0xb8 + (r & 7);
		put32(&p, 0x9e3779b9u * i);
	}
	loop = p;
	for (f = 0; f < nfuncs; f++) {
		calls[f] = p;
		*p++ = 0xe8;
		put32(&p, 0);
	}
	put(&p, (const uint8_t[]){ 0x49, 0xff, 0xcc, 0x0f, 0x85 }, 5);	/* dec r12; jnz loop */
	put32(&p, (uint32_t)(loop - (p + 4)));
	for (i = 1; i < 8; i++)
		e_rr(&p, (i & 1) ? 0x31 : 0x01, 0, wl_regs[i]);
	put(&p, (const uint8_t[]){ 0x41, 0x5c, 0x5b, 0xc3 }, 4);		/* pop r12; pop rbx; ret */

	funcs_start = p;
	for (f = 0; f < nfuncs; f++) {
		while ((p - wl.buf) & 15)
			*p++ = 0xcc;
		fstart[f] = p;
		for (i = 0; i < ninsns; i++) {
			if (!mix_ilp && rnd() % 100 < 9 && i + 3 <= ninsns) {
				/* cmp s, s; je (always) / jne (never) over one instruction */
				uint8_t tmp[16], *q = tmp;
				int s = wl_regs[rnd() % 8];

				e_insn(&q);
				e_rr(&p, 0x39, s, s);
				*p++ = (rnd() & 1) ? 0x74 : 0x75;
				*p++ = (uint8_t)(q - tmp);
				put(&p, tmp, q - tmp);
				wl.insns += 3;
				i += 2;
			} else {
				e_insn(&p);
				wl.insns++;
			}
		}
		*p++ = 0xc3;
		wl.insns++;
	}
	wl.func_bytes = p - funcs_start;
	for (f = 0; f < nfuncs; f++) {
		uint32_t rel = (uint32_t)(fstart[f] - (calls[f] + 5));

		memcpy(calls[f] + 1, &rel, 4);
	}
	wl.len = p - wl.buf;
	if (wl.len > sizeof(wl.buf) || WL_OFF + wl.len > CODE_SIZE)
		die("workload too large: %zu bytes", wl.len);
}

static void wl_init_data(uint8_t *data)
{
	for (int i = 0; i < 4096; i++)
		data[i] = (uint8_t)(i * 131 + 7);
}

/* ------------------------------------------------------------------------ */
/* PMU                                                                        */

struct pmu {
	int fd[5];
	int n;
	uint64_t v[5];
};

static const struct {
	const char *name;
	uint32_t type;
	uint64_t config;
} pmu_events[5] = {
	{ "cycles", PERF_TYPE_HARDWARE, PERF_COUNT_HW_CPU_CYCLES },
	{ "instructions", PERF_TYPE_HARDWARE, PERF_COUNT_HW_INSTRUCTIONS },
	{ "de_src_op_disp.decoder", PERF_TYPE_RAW, 0x1aa },
	{ "de_src_op_disp.op_cache", PERF_TYPE_RAW, 0x2aa },
	{ "de_src_op_disp.loop_buffer", PERF_TYPE_RAW, 0x4aa },
};

static void pmu_open(struct pmu *m, bool guest_only)
{
	m->n = 0;
	if (!use_pmu)
		return;
	for (int i = 0; i < 5; i++) {
		struct perf_event_attr a = { .size = sizeof(a), .type = pmu_events[i].type,
					     .config = pmu_events[i].config, .disabled = 1,
					     .exclude_host = guest_only };

		m->fd[i] = syscall(SYS_perf_event_open, &a, 0, -1, -1, 0);
		if (m->fd[i] < 0 && errno == EACCES) {
			/* perf_event_paranoid >= 2: user-mode (and guest) events only. */
			a.exclude_kernel = 1;
			a.exclude_hv = 1;
			m->fd[i] = syscall(SYS_perf_event_open, &a, 0, -1, -1, 0);
		}
		if (m->fd[i] < 0)
			printf("    (pmu: %s unavailable: %s)\n", pmu_events[i].name, strerror(errno));
	}
	m->n = 5;
}

static void pmu_start(struct pmu *m)
{
	for (int i = 0; i < m->n; i++)
		if (m->fd[i] >= 0) {
			ioctl(m->fd[i], PERF_EVENT_IOC_RESET, 0);
			ioctl(m->fd[i], PERF_EVENT_IOC_ENABLE, 0);
		}
}

static void pmu_stop(struct pmu *m, const char *label)
{
	for (int i = 0; i < m->n; i++) {
		m->v[i] = 0;
		if (m->fd[i] >= 0) {
			ioctl(m->fd[i], PERF_EVENT_IOC_DISABLE, 0);
			if (read(m->fd[i], &m->v[i], 8) != 8)
				m->v[i] = 0;
		}
	}
	if (!m->n)
		return;
	printf("    %-7s pmu: cycles %llu insns %llu IPC %.2f | ops: decoder %llu op_cache %llu loop_buffer %llu",
	       label, (unsigned long long)m->v[0], (unsigned long long)m->v[1],
	       m->v[0] ? (double)m->v[1] / m->v[0] : 0.0, (unsigned long long)m->v[2],
	       (unsigned long long)m->v[3], (unsigned long long)m->v[4]);
	if (m->v[2] + m->v[3] + m->v[4])
		printf(" (op cache %.1f%%)", 100.0 * m->v[3] / (m->v[2] + m->v[3] + m->v[4]));
	printf("\n");
}

static void pmu_close(struct pmu *m)
{
	for (int i = 0; i < m->n; i++)
		if (m->fd[i] >= 0)
			close(m->fd[i]);
}

/* ------------------------------------------------------------------------ */
/* Native                                                                     */

static uint64_t native_result, warm_result;
static bool have_native;

#define WARM_ITERS 1000

/* Reference result of a short run, checked by every mode's warm-up run. */
static void native_warm_ref(void)
{
	uint8_t *code = mmap(NULL, 64 * 1024, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	uint8_t *data = aligned_alloc(4096, 4096);
	uint64_t (*fn)(void *, uint64_t);

	if (code == MAP_FAILED || !data)
		die("alloc");
	memcpy(code, wl.buf, wl.len);
	mprotect(code, 64 * 1024, PROT_READ | PROT_EXEC);
	fn = (uint64_t (*)(void *, uint64_t))(void *)code;
	wl_init_data(data);
	warm_result = fn(data, WARM_ITERS);
	munmap(code, 64 * 1024);
	free(data);
}

static void bench_native(void)
{
	uint8_t *code, *data;
	uint64_t (*fn)(void *, uint64_t);
	uint64_t t0, t1, r;
	struct pmu m;
	long i;

	printf("native:\n");
	t0 = now_ns();
	for (i = 0; i < rtt_iters; i++)
		syscall(SYS_getppid);
	t1 = now_ns();
	printf("    host syscall (getppid) round trip: %.1f ns\n", (double)(t1 - t0) / rtt_iters);

	code = mmap(NULL, 64 * 1024, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	data = aligned_alloc(4096, 4096);
	memcpy(code, wl.buf, wl.len);
	mprotect(code, 64 * 1024, PROT_READ | PROT_EXEC);
	fn = (uint64_t (*)(void *, uint64_t))(void *)code;
	wl_init_data(data);
	pmu_open(&m, false);
	pmu_start(&m);
	t0 = now_ns();
	r = fn(data, op_iters);
	t1 = now_ns();
	pmu_stop(&m, "native");
	pmu_close(&m);
	printf("    op-cache workload: %.3f ms, %.2f ns/iteration, result %#llx\n", (t1 - t0) / 1e6,
	       (double)(t1 - t0) / op_iters, (unsigned long long)r);
	native_result = r;
	have_native = true;
	munmap(code, 64 * 1024);
	free(data);
}

/* ------------------------------------------------------------------------ */
/* Ring                                                                       */

static void bench_ring(void)
{
	struct offscript_ring_run *run;
	uint8_t *code, *data;
	uint64_t t0, t1, r;
	struct pmu m;
	int fd;
	long i, bad = 0;

	printf("ring (/dev/offscript-ring, CPL3 tenant):\n");
	fd = ring_open();
	if (fd < 0) {
		printf("    skipped: /dev/offscript-ring unavailable (%s)\n", strerror(errno));
		return;
	}
	run = mmap(NULL, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	if (run == MAP_FAILED)
		die("mmap run");
	code = alloc_guest_mem(CODE_SIZE, false);
	data = alloc_guest_mem(DATA_SIZE, false);
	memcpy(code, tenant_blob_start, tenant_blob_end - tenant_blob_start);
	memcpy(code + WL_OFF, wl.buf, wl.len);
	if (ring_set_slot(fd, 0, CODE_GPA, CODE_SIZE, code,
			  OFFSCRIPT_RING_MEM_EXECUTABLE | OFFSCRIPT_RING_MEM_READONLY) ||
	    ring_set_slot(fd, 1, DATA_GPA, DATA_SIZE, data, 0))
		die("ring slots");

#define RING_ENTRY(sym) do {                                   \
		memset(&run->regs, 0, sizeof(run->regs));      \
		run->regs.rip = TENANT_RIP(sym);               \
		run->regs.rsp = STACK_TOP;                     \
		run->regs.rflags = 0x202;                      \
	} while (0)

	RING_ENTRY(t_rtt);
	for (i = 0; i < 1000; i++)
		bad += ioctl(fd, OFFSCRIPT_RING_RUN_MMAP, 0) != 0;
	t0 = now_ns();
	for (i = 0; i < rtt_iters; i++)
		bad += ioctl(fd, OFFSCRIPT_RING_RUN_MMAP, 0) != 0 ||
		       run->exit_reason != OFFSCRIPT_RING_EXIT_HYPERCALL;
	t1 = now_ns();
	printf("    SYSCALL hypercall -> VMM -> tenant round trip: %.1f ns\n", (double)(t1 - t0) / rtt_iters);

	RING_ENTRY(t_outrtt);
	run->regs.rdx = 0x10;
	for (i = 0; i < 1000; i++)
		bad += ioctl(fd, OFFSCRIPT_RING_RUN_MMAP, 0) != 0;
	t0 = now_ns();
	for (i = 0; i < rtt_iters; i++)
		bad += ioctl(fd, OFFSCRIPT_RING_RUN_MMAP, 0) != 0 || run->hypercall_port != 0x10;
	t1 = now_ns();
	printf("    OUT (#GP-emulated) -> VMM -> tenant round trip: %.1f ns\n", (double)(t1 - t0) / rtt_iters);

	RING_ENTRY(t_krtt);
	run->regs.r12 = rtt_iters;
	t0 = now_ns();
	bad += ioctl(fd, OFFSCRIPT_RING_RUN_MMAP, 0) != 0 || run->exit_reason != OFFSCRIPT_RING_EXIT_HYPERCALL;
	t1 = now_ns();
	printf("    in-kernel SYSCALL (SET_FAULT_HANDLER) round trip: %.1f ns\n", (double)(t1 - t0) / rtt_iters);

	RING_ENTRY(t_bench);
	run->regs.r15 = CODE_GPA + WL_OFF;
	run->regs.rdi = WL_DATA;
	run->regs.rsi = WARM_ITERS;
	wl_init_data(data + (WL_DATA - DATA_GPA));
	bad += ioctl(fd, OFFSCRIPT_RING_RUN_MMAP, 0) != 0 || run->hypercall_port != 30;
	if (run->regs.rbx != warm_result) {
		printf("    MISMATCH: ring warm-up result %#llx, native %#llx\n",
		       (unsigned long long)run->regs.rbx, (unsigned long long)warm_result);
		bad++;
	}
	wl_init_data(data + (WL_DATA - DATA_GPA));
	RING_ENTRY(t_bench);
	run->regs.r15 = CODE_GPA + WL_OFF;
	run->regs.rdi = WL_DATA;
	run->regs.rsi = op_iters;
	pmu_open(&m, false);
	pmu_start(&m);
	t0 = now_ns();
	for (;;) {
		int rc = ioctl(fd, OFFSCRIPT_RING_RUN_MMAP, 0);

		if (rc == 0 || errno != EINTR)
			break;
	}
	t1 = now_ns();
	pmu_stop(&m, "ring");
	pmu_close(&m);
	r = run->regs.rbx;
	if (run->exit_reason != OFFSCRIPT_RING_EXIT_HYPERCALL || run->hypercall_port != 30) {
		printf("    op-cache workload: unexpected exit %u port %u\n", run->exit_reason, run->hypercall_port);
		bad++;
	}
	printf("    op-cache workload: %.3f ms, %.2f ns/iteration, result %#llx, %llu host IRQs replayed\n",
	       (t1 - t0) / 1e6, (double)(t1 - t0) / op_iters, (unsigned long long)r,
	       (unsigned long long)run->host_irqs_handled);
	if (have_native && r != native_result) {
		printf("    MISMATCH: ring result differs from native\n");
		bad++;
	}
	if (bad)
		printf("    %ld errors\n", bad);
	munmap(run, 4096);
	close(fd);
	munmap(code, CODE_SIZE);
	munmap(data, DATA_SIZE);
	if (bad)
		exit(1);
}

/* ------------------------------------------------------------------------ */
/* KVM                                                                        */

struct kvm_vm {
	int kvm, vm, vcpu;
	struct kvm_run *run;
	uint8_t *mem;
};

static void kvm_seg(struct kvm_segment *s, uint16_t sel, uint8_t type, bool code)
{
	memset(s, 0, sizeof(*s));
	s->base = 0;
	s->limit = 0xffffffff;
	s->selector = sel | (kvm_cpl3 ? 3 : 0);
	s->dpl = kvm_cpl3 ? 3 : 0;
	s->type = type;
	s->present = 1;
	s->s = 1;
	s->g = 1;
	s->l = code;
	s->db = !code;
}

static bool kvm_setup(struct kvm_vm *k)
{
	struct kvm_userspace_memory_region region;
	struct kvm_sregs sregs;
	struct kvm_cpuid2 *cpuid;
	uint64_t *pml4, *pdpt, *pd;
	int mmap_size, i;

	k->kvm = open("/dev/kvm", O_RDWR | O_CLOEXEC);
	if (k->kvm < 0)
		return false;
	k->vm = ioctl(k->kvm, KVM_CREATE_VM, 0);
	if (k->vm < 0)
		die("KVM_CREATE_VM");
	if (getenv("KVM_IRQCHIP") && ioctl(k->vm, KVM_CREATE_IRQCHIP, 0))
		die("KVM_CREATE_IRQCHIP");
	k->mem = alloc_guest_mem(KVM_MEM, kvm_thp);
	region = (struct kvm_userspace_memory_region){ .slot = 0, .guest_phys_addr = 0,
		.memory_size = KVM_MEM, .userspace_addr = (uintptr_t)k->mem };
	if (ioctl(k->vm, KVM_SET_USER_MEMORY_REGION, &region))
		die("KVM_SET_USER_MEMORY_REGION");
	k->vcpu = ioctl(k->vm, KVM_CREATE_VCPU, 0);
	if (k->vcpu < 0)
		die("KVM_CREATE_VCPU");
	mmap_size = ioctl(k->kvm, KVM_GET_VCPU_MMAP_SIZE, 0);
	k->run = mmap(NULL, mmap_size, PROT_READ | PROT_WRITE, MAP_SHARED, k->vcpu, 0);
	if (k->run == MAP_FAILED)
		die("mmap kvm_run");

	cpuid = calloc(1, sizeof(*cpuid) + 256 * sizeof(struct kvm_cpuid_entry2));
	cpuid->nent = 256;
	if (!ioctl(k->kvm, KVM_GET_SUPPORTED_CPUID, cpuid))
		ioctl(k->vcpu, KVM_SET_CPUID2, cpuid);
	free(cpuid);

	/* Identity map the first GiB with 2 MiB pages. */
	pml4 = (uint64_t *)(k->mem + 0x1000);
	pdpt = (uint64_t *)(k->mem + 0x2000);
	pd = (uint64_t *)(k->mem + 0x3000);
	pml4[0] = 0x2000 | 3;
	pdpt[0] = 0x3000 | 3;
	for (i = 0; i < 512; i++)
		pd[i] = ((uint64_t)i << 21) | 0x83 | (kvm_cpl3 ? 4 : 0);
	if (kvm_cpl3) {
		pml4[0] |= 4;
		pdpt[0] |= 4;
	}

	if (ioctl(k->vcpu, KVM_GET_SREGS, &sregs))
		die("KVM_GET_SREGS");
	kvm_seg(&sregs.cs, kvm_cpl3 ? 0x30 : 8, 11, true);
	kvm_seg(&sregs.ds, kvm_cpl3 ? 0x28 : 16, 3, false);
	sregs.es = sregs.fs = sregs.gs = sregs.ss = sregs.ds;
	sregs.cr3 = 0x1000;
	sregs.cr4 = (1 << 5) | (1 << 9) | (1 << 10);		/* PAE OSFXSR OSXMMEXCPT */
	sregs.cr0 = 0x80050033;					/* PG WP NE ET MP PE */
	sregs.efer = 0x500;					/* LMA LME */
	/* Experiments: OR extra guest CR0/CR4/EFER bits from the environment. */
	if (getenv("KVM_CR4_OR"))
		sregs.cr4 |= strtoull(getenv("KVM_CR4_OR"), NULL, 0);
	if (getenv("KVM_EFER_OR"))
		sregs.efer |= strtoull(getenv("KVM_EFER_OR"), NULL, 0);
	if (ioctl(k->vcpu, KVM_SET_SREGS, &sregs))
		die("KVM_SET_SREGS");

	memcpy(k->mem + CODE_GPA, tenant_blob_start, tenant_blob_end - tenant_blob_start);
	memcpy(k->mem + CODE_GPA + WL_OFF, wl.buf, wl.len);
	return true;
}

static void kvm_entry(struct kvm_vm *k, const uint8_t *sym, struct kvm_regs *regs)
{
	regs->rip = TENANT_RIP(sym);
	regs->rsp = STACK_TOP;
	regs->rflags = kvm_cpl3 ? 0x3002 : 2;	/* CPL3 guest: IOPL 3 for the OUT exits */
	if (ioctl(k->vcpu, KVM_SET_REGS, regs))
		die("KVM_SET_REGS");
}

static bool kvm_run_io(struct kvm_vm *k, uint16_t port)
{
	for (;;) {
		if (ioctl(k->vcpu, KVM_RUN, 0)) {
			if (errno == EINTR)
				continue;
			return false;
		}
		if (k->run->exit_reason == KVM_EXIT_INTR)
			continue;
		return k->run->exit_reason == KVM_EXIT_IO && k->run->io.port == port;
	}
}

static void bench_kvm(void)
{
	struct kvm_vm k;
	struct kvm_regs regs;
	uint64_t t0, t1, r;
	struct pmu m;
	long i, bad = 0;

	printf("kvm (/dev/kvm, CPL%d long-mode guest):\n", kvm_cpl3 ? 3 : 0);
	if (!kvm_setup(&k)) {
		printf("    skipped: /dev/kvm unavailable (%s)\n", strerror(errno));
		return;
	}
	memset(&regs, 0, sizeof(regs));
	regs.rdx = 0x10;
	kvm_entry(&k, t_outrtt, &regs);
	for (i = 0; i < 1000; i++)
		bad += !kvm_run_io(&k, 0x10);
	t0 = now_ns();
	for (i = 0; i < rtt_iters; i++)
		bad += !kvm_run_io(&k, 0x10);
	t1 = now_ns();
	printf("    OUT exit (KVM_EXIT_IO) -> VMM -> guest round trip: %.1f ns\n",
	       (double)(t1 - t0) / rtt_iters);

	memset(&regs, 0, sizeof(regs));
	regs.r12 = rtt_iters;
	kvm_entry(&k, k_cpuid, &regs);
	t0 = now_ns();
	bad += !kvm_run_io(&k, 0x31);
	t1 = now_ns();
	printf("    in-kernel exit (CPUID) round trip: %.1f ns\n", (double)(t1 - t0) / rtt_iters);

	memset(&regs, 0, sizeof(regs));
	regs.r15 = CODE_GPA + WL_OFF;
	regs.rdi = WL_DATA;
	regs.rsi = WARM_ITERS;
	wl_init_data(k.mem + WL_DATA);
	kvm_entry(&k, k_bench, &regs);
	bad += !kvm_run_io(&k, 0x30);
	ioctl(k.vcpu, KVM_GET_REGS, &regs);
	if (regs.rbx != warm_result) {
		printf("    MISMATCH: kvm warm-up result %#llx, native %#llx\n",
		       (unsigned long long)regs.rbx, (unsigned long long)warm_result);
		bad++;
	}
	wl_init_data(k.mem + WL_DATA);
	memset(&regs, 0, sizeof(regs));
	regs.r15 = CODE_GPA + WL_OFF;
	regs.rdi = WL_DATA;
	regs.rsi = op_iters;
	kvm_entry(&k, k_bench, &regs);
	pmu_open(&m, true);
	pmu_start(&m);
	t0 = now_ns();
	bad += !kvm_run_io(&k, 0x30);
	t1 = now_ns();
	pmu_stop(&m, "kvm(G)");
	pmu_close(&m);
	ioctl(k.vcpu, KVM_GET_REGS, &regs);
	r = regs.rbx;
	printf("    op-cache workload: %.3f ms, %.2f ns/iteration, result %#llx\n", (t1 - t0) / 1e6,
	       (double)(t1 - t0) / op_iters, (unsigned long long)r);
	if (have_native && r != native_result) {
		printf("    MISMATCH: kvm result differs from native\n");
		bad++;
	}
	if (bad)
		printf("    %ld errors\n", bad);
	close(k.vcpu);
	close(k.vm);
	close(k.kvm);
	munmap(k.mem, KVM_MEM);
	if (bad)
		exit(1);
}

int main(int argc, char **argv)
{
	setvbuf(stdout, NULL, _IOLBF, 0);
	for (int i = 1; i < argc; i++) {
		if (!strcmp(argv[i], "--only") && i + 1 < argc)
			only = argv[++i];
		else if (!strcmp(argv[i], "--rtt-iters") && i + 1 < argc)
			rtt_iters = strtol(argv[++i], NULL, 0);
		else if (!strcmp(argv[i], "--op-iters") && i + 1 < argc)
			op_iters = strtol(argv[++i], NULL, 0);
		else if (!strcmp(argv[i], "--funcs") && i + 1 < argc)
			nfuncs = strtoul(argv[++i], NULL, 0);
		else if (!strcmp(argv[i], "--insns") && i + 1 < argc)
			ninsns = strtoul(argv[++i], NULL, 0);
		else if (!strcmp(argv[i], "--seed") && i + 1 < argc)
			seed = strtoul(argv[++i], NULL, 0);
		else if (!strcmp(argv[i], "--pmu"))
			use_pmu = true;
		else if (!strcmp(argv[i], "--kvm-cpl3"))
			kvm_cpl3 = true;
		else if (!strcmp(argv[i], "--kvm-thp"))
			kvm_thp = true;
		else if (!strcmp(argv[i], "--mix") && i + 1 < argc)
			mix_ilp = !strcmp(argv[++i], "ilp");
		else {
			fprintf(stderr, "usage: %s [--only native|ring|kvm] [--rtt-iters N] [--op-iters N] "
					"[--funcs N] [--insns N] [--seed N] [--pmu] [--kvm-cpl3] [--kvm-thp] [--mix default|ilp]\n", argv[0]);
			return 2;
		}
	}
	if (nfuncs < 1 || nfuncs > 256 || ninsns < 4 || ninsns > 4096 || rtt_iters < 1 || op_iters < 1)
		die("bad parameters");
	wl_generate();
	printf("ring_vs_kvm_bench: %s workload %u functions, %u instructions, %zu bytes of function code "
	       "(%zu total), %ld iterations; %ld round trips\n", mix_ilp ? "ilp" : "default",
	       nfuncs, wl.insns, wl.func_bytes, wl.len, op_iters, rtt_iters);
	native_warm_ref();
	if (!only || !strcmp(only, "native"))
		bench_native();
	if (!only || !strcmp(only, "ring"))
		bench_ring();
	if (!only || !strcmp(only, "kvm"))
		bench_kvm();
	return 0;
}
