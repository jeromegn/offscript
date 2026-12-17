// SPDX-License-Identifier: GPL-2.0
/*
 * offscript_ring: run unikernel tenants in CPL3 under a per-VM hardware CR3,
 * without VMRUN.
 *
 * Each open of /dev/offscript-ring is one single-vCPU VM. OFFSCRIPT_RING_RUN
 * switches the calling thread's CPU to the VM's own 4-level page table, own
 * GDT/TSS/IDT and own LSTAR, and IRETQs into the tenant at CPL3. The tenant
 * comes back through SYSCALL (hypercalls), exceptions, or real hardware
 * interrupts; interrupts and NMIs are replayed into Linux's own IDT handlers
 * after host state is restored. Tenant memory is mapped lazily from the
 * registered slots (pinned host pages, 4 KiB or 2 MiB leaves), optionally
 * through the guest's own page table at guest_pml4_gpa.
 *
 * The run loop keeps the tenant's FPU state loaded, with IRQs off, across
 * the exits it handles without sleeping (hypercalls that stay in the
 * kernel, faults on pages already pinned, CPL3 fault delivery); it saves
 * it only for host events, for work that must sleep and on the way out.
 *
 * A template slot shares the pages the tenant only reads with a read-only
 * template mapping and keeps a pinned private copy of each page it writes,
 * with an exact dirty log; RESET_DIRTY restores those copies in place.
 *
 * See docs/unikernel-cpl3-ring.md for the design and the invariants.
 */
#define pr_fmt(fmt) "offscript_ring: " fmt

#include <linux/module.h>
#include <linux/miscdevice.h>
#include <linux/fs.h>
#include <linux/mm.h>
#include <linux/slab.h>
#include <linux/uaccess.h>
#include <linux/sched/signal.h>
#include <linux/sched/mm.h>
#include <linux/vmalloc.h>
#include <linux/mutex.h>
#include <linux/percpu.h>
#include <linux/cpumask.h>
#include <linux/sizes.h>
#include <linux/atomic.h>
#include <linux/gfp.h>
#include <linux/bitmap.h>
#include <linux/highmem.h>
#include <linux/xarray.h>
#include <asm/desc.h>
#include <asm/fsgsbase.h>
#include <asm/fpu/api.h>
#include <asm/fpu/types.h>
#include <asm/fpu/xcr.h>
#include <asm/special_insns.h>
#include <asm/tlbflush.h>
#include <asm/msr.h>
#include <asm/processor.h>
#include <asm/pgtable.h>
#include <asm/nospec-branch.h>
#include <asm/traps.h>
#include <asm/trap_pf.h>
#include <asm/irq_vectors.h>
#include <asm/cpuid/api.h>

#include "offscript_ring.h"
#include "ring_ctx.h"

/* ------------------------------------------------------------------------ */
/* Per-CPU context (layout mirrored in ring_ctx.h for the trampoline).       */

struct ring_cpu_ctx {
	u64 self;			/* 0x000 */
	u64 host_rsp;			/* 0x008 */
	u64 host_cr3;			/* 0x010 */
	u64 tenant_cr3;			/* 0x018 */
	u64 host_gs_base;		/* 0x020 */
	u64 host_kgs_base;		/* 0x028 */
	u64 host_fs_base;		/* 0x030 */
	u64 host_lstar;			/* 0x038 */
	struct desc_ptr host_gdtr;	/* 0x040 */
	u8 pad0[6];
	struct desc_ptr host_gdtr_rw;	/* 0x050 */
	u8 pad1[6];
	struct desc_ptr host_idtr;	/* 0x060 */
	u8 pad2[6];
	struct desc_ptr ring_gdtr;	/* 0x070 */
	u8 pad3[6];
	struct desc_ptr ring_idtr;	/* 0x080 */
	u8 pad4[6];
	u64 host_tss_type;		/* 0x090 */
	u64 ring_tss_type;		/* 0x098 */
	u16 host_sel[4];		/* 0x0a0 */
	u64 scratch;			/* 0x0a8 */
	u64 rsp0_top;			/* 0x0b0 */
	u8 pending_nmi;			/* 0x0b8 */
	u8 pending_mc;			/* 0x0b9 */
	u8 pad5[6];
	u64 exit_vector;		/* 0x0c0 */
	u64 exit_error;			/* 0x0c8 */
	u64 exit_cr2;			/* 0x0d0 */
	u64 fatal_rip;			/* 0x0d8 */
	u64 fatal_cs;			/* 0x0e0 */
	u64 fatal_rflags;		/* 0x0e8 */
	u64 fatal_rsp;			/* 0x0f0 */
	u64 entries;			/* 0x0f8 */
	struct offscript_ring_regs g;	/* 0x100 */
	/* C-only */
	u32 initialized;		/* 0x1a0 */
	u32 cpu;
	u64 host_sysenter_cs;		/* 0x1a8 */
	u8 pad6[CTX_GDT - 0x1b0];
	struct desc_struct gdt[GDT_ENTRIES];	/* 0x800 */
	u8 pad7[CTX_TSS - CTX_GDT - GDT_SIZE];
	struct x86_hw_tss tss;		/* 0x900 */
	u8 pad8[CTX_IDT - CTX_TSS - sizeof(struct x86_hw_tss)];
	gate_desc idt[256];		/* 0x1000 */
	u8 stacks[RING_CTX_BYTES - CTX_IDT - 256 * sizeof(gate_desc)];
};

/* Trampoline symbols (trampoline.S). */
extern char ring_trampoline_start[], ring_trampoline_end[], ring_isr_stubs[];
unsigned long ring_enter(struct ring_cpu_ctx *ctx);
void ring_dispatch_host_event(unsigned long handler, unsigned long rflags);

/* ------------------------------------------------------------------------ */
/* Globals                                                                   */

#define RING_USER_TOP		(1ULL << 47)	/* tenant VAs: PML4[0..255] */
#define RING_ADDR_MASK		0x000ffffffffff000ULL
#define RING_ADDR_MASK_2M	0x000fffffffe00000ULL
#define RING_ADDR_MASK_1G	0x000fffffc0000000ULL
#define RING_RFLAGS_USER	0x3c0cd5ULL
#define RING_MAX_SAME_FAULTS	8
/* Refuse to pin a folio whose refcount is this high (aliasing tenants). */
#define RING_MAX_FOLIO_REFS	(INT_MAX / 2)
/* Leaf of a template slot: its page is pinned by the page's pstate, not by the leaf. */
#define RING_LEAF_TMPL		_PAGE_SOFTW1
/* XArray mark for template pages walked as guest page tables in mode B. */
#define RING_XA_MARK_PT		XA_MARK_0
/* Tenant VAs remembered per template page; past that the oldest alias is unmapped. */
#define RING_PS_GVAS		3
/* Unpins the IRQs-off fast path may defer before it has to leave. */
#define RING_DEFER_MAX		32
/* A helper on the fast path needs to sleep: redo the exit on the slow path. */
#define RING_SLEEP		(-MAX_ERRNO - 1)

static struct ring_cpu_ctx **ring_ctxs;
static u64 *ring_khalf;			/* template PML4: entries 256..511 */
static u64 ring_xmask;
static unsigned int ring_xsize;
static unsigned int ring_xorder;
static bool ring_xsaveopt;
static bool ring_pcid;
static bool ring_ospke;
static bool ring_ushstk;
static bool ring_sysenter;		/* SYSENTER is live in 64-bit mode (Intel) */
static atomic64_t ring_pinned = ATOMIC64_INIT(0);
static atomic64_t ring_tables = ATOMIC64_INIT(0);
static atomic_t ring_vms = ATOMIC_INIT(0);
static struct kmem_cache *ring_ps_cache;
static DEFINE_PER_CPU(u64, ring_exits_fast);
static DEFINE_PER_CPU(u64, ring_exits_slow);

static int ring_param_get_pinned(char *buf, const struct kernel_param *kp)
{
	return sysfs_emit(buf, "%lld\n", (long long)atomic64_read(&ring_pinned));
}

static int ring_param_get_tables(char *buf, const struct kernel_param *kp)
{
	return sysfs_emit(buf, "%lld\n", (long long)atomic64_read(&ring_tables));
}

static int ring_param_get_vms(char *buf, const struct kernel_param *kp)
{
	return sysfs_emit(buf, "%d\n", atomic_read(&ring_vms));
}

static u64 ring_sum_percpu(u64 __percpu *v)
{
	u64 sum = 0;
	int cpu;

	for_each_possible_cpu(cpu)
		sum += *per_cpu_ptr(v, cpu);
	return sum;
}

static int ring_param_get_exits_fast(char *buf, const struct kernel_param *kp)
{
	return sysfs_emit(buf, "%llu\n", ring_sum_percpu(&ring_exits_fast));
}

static int ring_param_get_exits_slow(char *buf, const struct kernel_param *kp)
{
	return sysfs_emit(buf, "%llu\n", ring_sum_percpu(&ring_exits_slow));
}

static const struct kernel_param_ops ring_pinned_ops = { .get = ring_param_get_pinned };
static const struct kernel_param_ops ring_tables_ops = { .get = ring_param_get_tables };
static const struct kernel_param_ops ring_vms_ops = { .get = ring_param_get_vms };
static const struct kernel_param_ops ring_exits_fast_ops = { .get = ring_param_get_exits_fast };
static const struct kernel_param_ops ring_exits_slow_ops = { .get = ring_param_get_exits_slow };
module_param_cb(pinned_pages, &ring_pinned_ops, NULL, 0444);
MODULE_PARM_DESC(pinned_pages, "Tenant pages currently pinned by all VMs");
module_param_cb(table_pages, &ring_tables_ops, NULL, 0444);
MODULE_PARM_DESC(table_pages, "Shadow page-table pages currently allocated by all VMs");
module_param_cb(vms, &ring_vms_ops, NULL, 0444);
MODULE_PARM_DESC(vms, "Open VMs");
module_param_cb(exits_fast, &ring_exits_fast_ops, NULL, 0444);
MODULE_PARM_DESC(exits_fast, "Tenant exits handled with the tenant FPU state kept loaded");
module_param_cb(exits_slow, &ring_exits_slow_ops, NULL, 0444);
MODULE_PARM_DESC(exits_slow, "Tenant exits that saved the tenant FPU state (host events, sleeping work)");

static bool thp = true;
module_param(thp, bool, 0644);
MODULE_PARM_DESC(thp, "Install 2 MiB leaves for THP-backed 2 MiB windows");

static ushort devmode = 0600;
module_param(devmode, ushort, 0444);
MODULE_PARM_DESC(devmode, "Mode of /dev/offscript-ring (default 0600)");

/*
 * vmscape: an IBPB before the VMM thread returns to userspace keeps a
 * tenant's branch-predictor training from steering the VMM. It costs a
 * barrier and a cold predictor on every RUN; tenants here run AOT-compiled,
 * verified Wasm, so it is opt-in.
 */
static bool ibpb_on_exit;
module_param(ibpb_on_exit, bool, 0644);
MODULE_PARM_DESC(ibpb_on_exit, "Issue IBPB before returning to userspace (default N for AOT-verified Wasm)");

/* ------------------------------------------------------------------------ */
/* VM                                                                        */

/*
 * A template slot page the tenant (or the module on its behalf) has touched.
 * Leaves that map it carry RING_LEAF_TMPL and own no pin. Every such leaf's
 * VA is in gva[]; stale entries are pruned lazily, by checking that the leaf
 * still maps tpage or wpage. wpage is unique to this pstate (template slots
 * share no memory with other slots); tpage may not be (one template behind
 * two slots), so a match on it is only trusted for harmless operations:
 * write-protecting or unmapping.
 */
struct ring_pstate {
	struct page *tpage;		/* pinned template page (unpinned zero page past it), read-only */
	struct page *wpage;		/* pinned private slot page */
	u64 gva[RING_PS_GVAS];		/* tenant VAs | 1, oldest first; 0 = free */
	u8 pt_level;			/* guest PT level read in mode B: 0 = none, 1..4 = PT..PML4 */
	u8 pt_multi;			/* 1 if read at more than one (pt_level, pt_base_2m) site */
	u16 pt_pad;
	u32 pt_base_2m;			/* guest PT virtual window base >> 21 (valid when pt_level != 0) */
};

struct ring_tmpl {
	u64 uaddr;			/* template mapping */
	unsigned long npages;		/* pages it covers; the rest of the slot reads as zeros */
	struct xarray pages;		/* slot page index -> struct ring_pstate */
};

struct ring_slot {
	u64 gpa;
	u64 size;
	u64 uaddr;
	u32 flags;
	bool used;
	unsigned long *dirty;		/* writable slots: one bit per 4 KiB page */
	struct ring_tmpl *tmpl;		/* SET_SLOT_TEMPLATE */
};

struct ring_defer {
	struct page *page;
	unsigned int n;
	bool dirty;
};

struct ring_vm {
	struct mutex lock;
	struct mm_struct *mm;
	u64 *pml4;			/* shadow root (direct map) */
	u64 cr3;
	u64 guest_pml4_gpa;
	struct ring_slot slots[OFFSCRIPT_RING_MAX_SLOTS];
	struct offscript_ring_run *run_page;
	void *xsave;
	struct page **pages;		/* 512-entry scratch for 2 MiB pins */
	u32 pkru;
	bool dead;
	/*
	 * Shadow MMU budget. Mode A maps each slot page at most once; mode B
	 * lets the guest alias pages and scatter mappings, so bound pins and
	 * table pages by the slot sizes and flush everything when exceeded.
	 */
	long nr_pinned;			/* pages pinned by this VM's leaves and pstates */
	long nr_tables;			/* shadow table pages incl. the PML4 */
	long max_pinned;
	long max_tables;
	/*
	 * Run-loop fast path: IRQs off and the tenant FPU state loaded, so
	 * nothing may sleep. Helpers then return RING_SLEEP (or set @again)
	 * instead, and defer unpins, which may sleep, to @defer.
	 */
	bool atomic;
	bool again;
	unsigned int nr_defer;
	struct ring_defer defer[RING_DEFER_MAX];
};

/* ------------------------------------------------------------------------ */
/* Page-table helpers                                                        */

static inline u64 ring_pa_entry(phys_addr_t pa)
{
	return __sme_set(pa);
}

static inline void *ring_entry_va(u64 e)
{
	return __va(__sme_clr(e & RING_ADDR_MASK));
}

static inline unsigned long ring_entry_pfn(u64 e, u64 mask)
{
	return __sme_clr(e & mask) >> PAGE_SHIFT;
}

static u64 *ring_alloc_table(struct ring_vm *vm)
{
	u64 *t = (u64 *)get_zeroed_page(GFP_KERNEL_ACCOUNT);

	if (t) {
		vm->nr_tables++;
		atomic64_inc(&ring_tables);
	}
	return t;
}

static void ring_free_table(struct ring_vm *vm, u64 *t)
{
	free_page((unsigned long)t);
	vm->nr_tables--;
	atomic64_dec(&ring_tables);
}

static void ring_account_pins(struct ring_vm *vm, long n)
{
	vm->nr_pinned += n;
	atomic64_add(n, &ring_pinned);
}

/* Kernel-half template tables live as long as the module: not in table_pages. */
static u64 *ring_alloc_ktable(void)
{
	return (u64 *)get_zeroed_page(GFP_KERNEL);
}

/* Map one 4 KiB kernel page into the kernel-half template. */
static int ring_khalf_map(unsigned long va, unsigned long pfn, u64 leaf_flags)
{
	u64 *table = ring_khalf;
	int level;

	for (level = 4; level > 1; level--) {
		unsigned int idx = (va >> (12 + 9 * (level - 1))) & 511;
		u64 e = table[idx];

		if (!(e & _PAGE_PRESENT)) {
			u64 *child = ring_alloc_ktable();

			if (!child)
				return -ENOMEM;
			e = ring_pa_entry(__pa(child)) | _PAGE_PRESENT | _PAGE_RW | _PAGE_ACCESSED;
			table[idx] = e;
		}
		table = ring_entry_va(e);
	}
	table[(va >> 12) & 511] = ring_pa_entry(PFN_PHYS(pfn)) | leaf_flags;
	return 0;
}

static void ring_khalf_free_level(u64 *table, int level, unsigned int first, unsigned int last)
{
	unsigned int i;

	for (i = first; i <= last; i++) {
		u64 e = table[i];

		if (!(e & _PAGE_PRESENT))
			continue;
		if (level > 2)
			ring_khalf_free_level(ring_entry_va(e), level - 1, 0, 511);
		free_page((unsigned long)ring_entry_va(e));
		table[i] = 0;
	}
}

/*
 * Release the pin a leaf of @n pages owns (template leaves own none). On the
 * fast path the unpin, which may sleep, is deferred; false (and @again) when
 * the batch is full, in which case the leaf must stay.
 */
static bool ring_unpin_leaf(struct ring_vm *vm, u64 e, unsigned int n)
{
	struct page *page;
	bool dirty = (e & (_PAGE_RW | _PAGE_DIRTY)) == (_PAGE_RW | _PAGE_DIRTY);

	if (e & RING_LEAF_TMPL)
		return true;
	page = pfn_to_page(ring_entry_pfn(e, n == 1 ? RING_ADDR_MASK : RING_ADDR_MASK_2M));
	if (vm->atomic) {
		if (vm->nr_defer == RING_DEFER_MAX) {
			vm->again = true;
			return false;
		}
		vm->defer[vm->nr_defer++] = (struct ring_defer){ page, n, dirty };
		return true;
	}
	unpin_user_page_range_dirty_lock(page, n, dirty);
	ring_account_pins(vm, -(long)n);
	return true;
}

static void ring_flush_defer(struct ring_vm *vm)
{
	unsigned int i;

	for (i = 0; i < vm->nr_defer; i++) {
		struct ring_defer *d = &vm->defer[i];

		unpin_user_page_range_dirty_lock(d->page, d->n, d->dirty);
		ring_account_pins(vm, -(long)d->n);
	}
	vm->nr_defer = 0;
}

/*
 * Drop every tenant leaf of [start, end) below @table (a @level table that
 * covers [base, base + span*512)). 2 MiB leaves are dropped whole even when
 * only partially covered; child tables covered entirely are freed. On the
 * fast path it stops with @again set once it cannot defer another unpin
 * (dropping leaves is idempotent, so the slow path just starts over).
 */
static void ring_zap_level(struct ring_vm *vm, u64 *table, int level, u64 base, u64 start, u64 end)
{
	unsigned int shift = 12 + 9 * (level - 1);
	u64 span = 1ULL << shift;
	unsigned int i = (start - base) >> shift;
	unsigned int last = (end - 1 - base) >> shift;

	for (; i <= last; i++) {
		u64 e = table[i];
		u64 eb = base + (u64)i * span, ee = eb + span;

		if (!(e & _PAGE_PRESENT))
			continue;
		if (level == 1 || (level == 2 && (e & _PAGE_PSE))) {
			if (!ring_unpin_leaf(vm, e, level == 1 ? 1 : 512))
				return;
			table[i] = 0;
			continue;
		}
		if (start <= eb && end >= ee) {
			ring_zap_level(vm, ring_entry_va(e), level - 1, eb, eb, ee);
			if (vm->again)
				return;
			ring_free_table(vm, ring_entry_va(e));
			table[i] = 0;
		} else {
			ring_zap_level(vm, ring_entry_va(e), level - 1, eb,
				       max(start, eb), min(end, ee));
			if (vm->again)
				return;
		}
	}
}

static void ring_zap(struct ring_vm *vm, u64 start, u64 end)
{
	if (end > RING_USER_TOP || end < start)
		end = RING_USER_TOP;
	if (start >= end)
		return;
	ring_zap_level(vm, vm->pml4, 4, 0, start, end);
}

/*
 * Walk (allocating) the shadow table down to @level for @gva and return the
 * table of that level. A leaf found on the way (2 MiB) is dropped. The fast
 * path allocates nothing: NULL with @again when a table is missing.
 */
static u64 *ring_shadow_table(struct ring_vm *vm, u64 gva, int level)
{
	u64 *table = vm->pml4;
	int l;

	for (l = 4; l > level; l--) {
		unsigned int idx = (gva >> (12 + 9 * (l - 1))) & 511;
		u64 e = table[idx];

		if ((e & _PAGE_PRESENT) && l == 2 && (e & _PAGE_PSE)) {
			if (!ring_unpin_leaf(vm, e, 512))
				return NULL;
			table[idx] = 0;
			e = 0;
		}
		if (!(e & _PAGE_PRESENT)) {
			u64 *child;

			if (vm->atomic) {
				vm->again = true;
				return NULL;
			}
			child = ring_alloc_table(vm);
			if (!child)
				return NULL;
			e = ring_pa_entry(__pa(child)) | _PAGE_PRESENT | _PAGE_RW |
			    _PAGE_USER | _PAGE_ACCESSED;
			table[idx] = e;
		}
		table = ring_entry_va(e);
	}
	return table;
}

/* The 4 KiB shadow leaf for @gva, or NULL (no table, or a 2 MiB leaf). Never allocates. */
static u64 *ring_shadow_leaf(struct ring_vm *vm, u64 gva)
{
	u64 *table = vm->pml4;
	int l;

	for (l = 4; l > 1; l--) {
		u64 e = table[(gva >> (12 + 9 * (l - 1))) & 511];

		if (!(e & _PAGE_PRESENT) || (l == 2 && (e & _PAGE_PSE)))
			return NULL;
		table = ring_entry_va(e);
	}
	return &table[(gva >> 12) & 511];
}

/* ------------------------------------------------------------------------ */
/* Template slots                                                            */

static inline struct page *ring_ps_page(const struct ring_pstate *ps)
{
	return ps->wpage ?: ps->tpage;
}

static inline bool ring_leaf_maps(u64 e, const struct ring_pstate *ps)
{
	unsigned long pfn;

	if ((e & (_PAGE_PRESENT | RING_LEAF_TMPL)) != (_PAGE_PRESENT | RING_LEAF_TMPL))
		return false;
	pfn = ring_entry_pfn(e, RING_ADDR_MASK);
	return (ps->wpage && pfn == page_to_pfn(ps->wpage)) ||
	       (ps->tpage && pfn == page_to_pfn(ps->tpage));
}

enum { RING_PS_WRPROTECT, RING_PS_UNMAP };

/* Apply @op to every shadow leaf that maps @ps; forget the VAs that no longer do. */
static void ring_ps_leaves(struct ring_vm *vm, struct ring_pstate *ps, int op)
{
	unsigned int i;

	for (i = 0; i < RING_PS_GVAS; i++) {
		u64 *leaf;

		if (!ps->gva[i])
			continue;
		leaf = ring_shadow_leaf(vm, ps->gva[i] & PAGE_MASK);
		if (!leaf || !ring_leaf_maps(*leaf, ps)) {
			ps->gva[i] = 0;
			continue;
		}
		if (op == RING_PS_WRPROTECT) {
			*leaf &= ~(u64)(_PAGE_RW | _PAGE_DIRTY);
		} else {
			*leaf = 0;
			ps->gva[i] = 0;
		}
	}
}

/*
 * Remember that the leaf just installed at @gva maps @ps. With RING_PS_GVAS
 * live aliases already, the oldest one is unmapped (it refaults if used).
 */
static void ring_ps_track(struct ring_vm *vm, struct ring_pstate *ps, u64 gva)
{
	u64 tag = gva | 1;
	int i, slot = -1;

	for (i = 0; i < RING_PS_GVAS; i++) {
		if (ps->gva[i] == tag)
			return;
		if (!ps->gva[i] && slot < 0)
			slot = i;
	}
	for (i = 0; slot < 0 && i < RING_PS_GVAS; i++) {
		u64 *leaf = ring_shadow_leaf(vm, ps->gva[i] & PAGE_MASK);

		if (!leaf || !ring_leaf_maps(*leaf, ps)) {
			ps->gva[i] = 0;
			slot = i;
		}
	}
	if (slot < 0) {
		u64 *leaf = ring_shadow_leaf(vm, ps->gva[0] & PAGE_MASK);

		if (leaf)
			*leaf = 0;
		memmove(&ps->gva[0], &ps->gva[1], (RING_PS_GVAS - 1) * sizeof(ps->gva[0]));
		slot = RING_PS_GVAS - 1;
	}
	ps->gva[slot] = tag;
}

/* Is the VMM's page at @hva private anonymous memory? Never faults anything in. */
static bool ring_hva_private(unsigned long hva)
{
	struct page *page;
	bool anon;

	if (!get_user_page_fast_only(hva, 0, &page))
		return false;
	anon = folio_test_anon(page_folio(page));
	put_page(page);
	return anon;
}

/* Fill @p's private page with its clean contents: the template page, or zeros past it. */
static int ring_ps_restore(struct ring_tmpl *t, struct ring_pstate *ps, unsigned long p)
{
	if (p >= t->npages)
		clear_highpage(ps->wpage);
	else if (ps->tpage)
		copy_highpage(ps->wpage, ps->tpage);
	else if (copy_from_user(page_address(ps->wpage),
				(const void __user *)(unsigned long)(t->uaddr + (p << PAGE_SHIFT)),
				PAGE_SIZE))
		return -EFAULT;
	return 0;
}

/*
 * Give @p its private page: the slot's own page, pinned writable. @adopt
 * keeps its contents (the VMM made it private before the tenant touched it)
 * and logs it dirty; otherwise it starts clean. Leaves that mapped the
 * template page are dropped and refault onto it: once per page and alias
 * for the life of the pstate, since resets keep the private page.
 */
static int ring_ps_wpage(struct ring_vm *vm, struct ring_slot *s, struct ring_pstate *ps,
			 unsigned long p, bool adopt)
{
	struct page *wp;
	struct folio *folio;
	int n;

	if (vm->atomic)
		return RING_SLEEP;
	n = pin_user_pages_fast(s->uaddr + (p << PAGE_SHIFT), 1, FOLL_WRITE | FOLL_LONGTERM, &wp);
	if (n != 1)
		return n < 0 ? n : -EFAULT;
	folio = page_folio(wp);
	/* A shared slot mapping would let the tenant write the file, maybe the template. */
	if (!folio_test_anon(folio) || folio_ref_count(folio) > RING_MAX_FOLIO_REFS) {
		unpin_user_page(wp);
		return -EFAULT;
	}
	ps->wpage = wp;
	if (adopt) {
		__set_bit(p, s->dirty);
	} else if (ring_ps_restore(s->tmpl, ps, p)) {
		ps->wpage = NULL;
		unpin_user_page(wp);
		return -EFAULT;
	}
	ring_account_pins(vm, 1);
	if (ps->tpage)
		ring_ps_leaves(vm, ps, RING_PS_UNMAP);
	return 0;
}

/*
 * Pin @p's template page. MAP_SHARED: no unshare, every VM pins the same
 * page. Past the template it is the shared zero page, which needs no pin.
 */
static int ring_ps_tpage(struct ring_vm *vm, struct ring_tmpl *t, struct ring_pstate *ps,
			 unsigned long p)
{
	struct page *tp;
	int n;

	if (p >= t->npages) {
		ps->tpage = ZERO_PAGE(0);
		return 0;
	}
	if (vm->atomic)
		return RING_SLEEP;
	n = pin_user_pages_fast(t->uaddr + (p << PAGE_SHIFT), 1, FOLL_LONGTERM, &tp);
	if (n != 1)
		return n < 0 ? n : -EFAULT;
	if (folio_ref_count(page_folio(tp)) > RING_MAX_FOLIO_REFS) {
		unpin_user_page(tp);
		return -ENOMEM;
	}
	ring_account_pins(vm, 1);
	ps->tpage = tp;
	return 0;
}

/* Unmap (unless every leaf is already gone), unpin and free @p's pstate. */
static void ring_ps_free(struct ring_vm *vm, struct ring_tmpl *t, unsigned long p,
			 struct ring_pstate *ps, bool unmap)
{
	if (unmap)
		ring_ps_leaves(vm, ps, RING_PS_UNMAP);
	if (ps->wpage) {
		unpin_user_page_range_dirty_lock(ps->wpage, 1, true);
		ring_account_pins(vm, -1);
	}
	if (ps->tpage && !is_zero_page(ps->tpage)) {
		unpin_user_page(ps->tpage);
		ring_account_pins(vm, -1);
	}
	xa_erase(&t->pages, p);
	kmem_cache_free(ring_ps_cache, ps);
}

/*
 * @p's pstate. A new one follows the first-touch rule when @adopt: a slot
 * page the VMM already holds as private memory is the tenant's (and dirty);
 * any other page starts as the template.
 */
static struct ring_pstate *ring_ps_get(struct ring_vm *vm, struct ring_slot *s, unsigned long p,
				       bool adopt, int *err)
{
	struct ring_tmpl *t = s->tmpl;
	struct ring_pstate *ps = xa_load(&t->pages, p);
	int r;

	if (ps)
		return ps;
	if (vm->atomic) {
		*err = RING_SLEEP;
		return NULL;
	}
	ps = kmem_cache_zalloc(ring_ps_cache, GFP_KERNEL_ACCOUNT);
	if (!ps) {
		*err = -ENOMEM;
		return NULL;
	}
	r = xa_err(xa_store(&t->pages, p, ps, GFP_KERNEL_ACCOUNT));
	if (r) {
		kmem_cache_free(ring_ps_cache, ps);
		*err = r;
		return NULL;
	}
	if (adopt && ring_hva_private(s->uaddr + (p << PAGE_SHIFT))) {
		r = ring_ps_wpage(vm, s, ps, p, true);
		if (r) {
			ring_ps_free(vm, t, p, ps, false);
			*err = r;
			return NULL;
		}
	}
	return ps;
}

/*
 * The pstate of template slot page @p, set up for the tenant's view of a
 * write (private page, logged dirty) or a read (private page if any, else
 * the template page). NULL with *err on failure; RING_SLEEP on the fast path
 * when that needs pinning.
 */
static struct ring_pstate *ring_tmpl_page(struct ring_vm *vm, struct ring_slot *s,
					  unsigned long p, bool write, int *err)
{
	struct ring_pstate *ps = ring_ps_get(vm, s, p, true, err);

	if (!ps)
		return NULL;
	if (!ps->wpage) {
		if (write)
			*err = ring_ps_wpage(vm, s, ps, p, false);
		else if (!ps->tpage)
			*err = ring_ps_tpage(vm, s->tmpl, ps, p);
		if (*err)
			return NULL;
	}
	if (write)
		__set_bit(p, s->dirty);
	return ps;
}

static void ring_tmpl_clear(struct ring_vm *vm, struct ring_tmpl *t, bool unmap)
{
	struct ring_pstate *ps;
	unsigned long p;

	xa_for_each(&t->pages, p, ps) {
		ring_ps_free(vm, t, p, ps, unmap);
		cond_resched();
	}
}

static void ring_tmpl_free(struct ring_vm *vm, struct ring_slot *s, bool unmap)
{
	if (!s->tmpl)
		return;
	ring_tmpl_clear(vm, s->tmpl, unmap);
	xa_destroy(&s->tmpl->pages);
	kfree(s->tmpl);
	s->tmpl = NULL;
}

/* Every leaf is already gone: release every template slot's cached pages. */
static void ring_tmpl_clear_all(struct ring_vm *vm)
{
	unsigned int i;

	for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++)
		if (vm->slots[i].tmpl)
			ring_tmpl_clear(vm, vm->slots[i].tmpl, false);
}

static void ring_tmpl_clear_pt_meta(struct ring_tmpl *t)
{
	struct ring_pstate *ps;
	unsigned long p;

	xa_for_each_marked(&t->pages, p, ps, RING_XA_MARK_PT) {
		ps->pt_level = 0;
		ps->pt_multi = 0;
		ps->pt_base_2m = 0;
		xa_clear_mark(&t->pages, p, RING_XA_MARK_PT);
	}
}

static void ring_tmpl_clear_pt_meta_all(struct ring_vm *vm)
{
	unsigned int i;

	for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++)
		if (vm->slots[i].tmpl)
			ring_tmpl_clear_pt_meta(vm->slots[i].tmpl);
}

/* Drop every tenant leaf and forget mode-B guest PT sites (none remain live). */
static void ring_zap_all(struct ring_vm *vm)
{
	ring_zap(vm, 0, RING_USER_TOP);
	ring_tmpl_clear_pt_meta_all(vm);
}

/* ------------------------------------------------------------------------ */
/* Guest memory                                                              */

static struct ring_slot *ring_slot_for(struct ring_vm *vm, u64 gpa, u64 len)
{
	unsigned int i;

	for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++) {
		struct ring_slot *s = &vm->slots[i];

		if (s->used && gpa >= s->gpa && len <= s->size && gpa - s->gpa <= s->size - len)
			return s;
	}
	return NULL;
}

/*
 * Copy within one page of slot @s at @gpa, as the tenant sees it: a template
 * slot through its pstates, any other slot through the VMM's mapping (on the
 * fast path without faulting anything in). Writes are logged dirty.
 */
static int ring_gpa_copy(struct ring_vm *vm, struct ring_slot *s, u64 gpa, void *buf,
			 size_t len, bool to_guest)
{
	unsigned long p = (gpa - s->gpa) >> PAGE_SHIFT, left;
	void __user *u;

	if (s->tmpl) {
		struct ring_pstate *ps;
		void *k;
		int err = 0;

		ps = ring_tmpl_page(vm, s, p, to_guest, &err);
		if (!ps)
			return err;
		k = page_address(ring_ps_page(ps)) + offset_in_page(gpa);
		if (to_guest)
			memcpy(k, buf, len);
		else
			memcpy(buf, k, len);
		return 0;
	}
	u = (void __user *)(unsigned long)(s->uaddr + (gpa - s->gpa));
	if (vm->atomic)
		pagefault_disable();
	left = to_guest ? copy_to_user(u, buf, len) : copy_from_user(buf, u, len);
	if (vm->atomic)
		pagefault_enable();
	if (left)
		return vm->atomic ? RING_SLEEP : -EFAULT;
	if (to_guest && s->dirty)
		__set_bit(p, s->dirty);
	return 0;
}

/* Record that template page @p was walked as a guest page table at (@level, @table_base). */
static int ring_ps_mark_table(struct ring_vm *vm, struct ring_tmpl *t, unsigned long p,
			      struct ring_pstate *ps, u8 level, u64 table_base)
{
	u32 base_2m = table_base >> 21;

	if (likely(ps->pt_level == level && ps->pt_base_2m == base_2m))
		return 0;
	if (!ps->pt_level) {
		if (vm->atomic)
			return RING_SLEEP;
		ps->pt_level = level;
		ps->pt_base_2m = base_2m;
		xa_set_mark(&t->pages, p, RING_XA_MARK_PT);
	} else {
		ps->pt_multi = 1;
	}
	return 0;
}

/* One guest page-table entry, for ring_walk(). */
static int ring_read_gpa_u64(struct ring_vm *vm, u64 gpa, u8 level, u64 table_base, u64 *val)
{
	struct ring_slot *s;
	u64 __user *p;
	int r;

	if (gpa & 7)
		return -EFAULT;
	s = ring_slot_for(vm, gpa, 8);
	if (!s)
		return -EFAULT;
	if (s->tmpl) {
		unsigned long idx = (gpa - s->gpa) >> PAGE_SHIFT;
		struct ring_pstate *ps;

		r = 0;
		ps = ring_tmpl_page(vm, s, idx, false, &r);
		if (!ps)
			return r;
		r = ring_ps_mark_table(vm, s->tmpl, idx, ps, level, table_base);
		if (r)
			return r;
		*val = *(u64 *)(page_address(ring_ps_page(ps)) + offset_in_page(gpa));
		return 0;
	}
	p = (u64 __user *)(unsigned long)(s->uaddr + (gpa - s->gpa));
	if (vm->atomic)
		pagefault_disable();
	r = get_user(*val, p);
	if (vm->atomic)
		pagefault_enable();
	if (r)
		return vm->atomic ? RING_SLEEP : -EFAULT;
	return 0;
}

struct ring_xlate {
	u64 gpa;
	u64 leaf;	/* bytes covered by the guest leaf: 4K, 2M or 1G */
	bool write;
	bool exec;
};

/*
 * Translate a tenant VA. Mode A (no guest page table): identity, slot flags
 * only. Mode B: 4-level walk of the guest table, honouring P, RW, PS and NX
 * (US is ignored: everything the tenant maps runs in CPL3). Table reads
 * outside the slots fail closed. Returns -ENOENT for not present, and
 * RING_SLEEP when a table read needs to sleep on the fast path.
 */
static int ring_walk(struct ring_vm *vm, u64 gva, struct ring_xlate *x)
{
	u64 table, e = 0;
	bool write = true, nx = false;
	int level;

	if (gva >= RING_USER_TOP)
		return -EFAULT;
	if (!vm->guest_pml4_gpa) {
		x->gpa = gva;
		x->leaf = SZ_1G;
		x->write = true;
		x->exec = true;
		return 0;
	}
	table = vm->guest_pml4_gpa & RING_ADDR_MASK;
	for (level = 4; level >= 1; level--) {
		unsigned int shift = 12 + 9 * (level - 1);
		u64 table_base = gva & ~((512ULL << shift) - 1);
		int r = ring_read_gpa_u64(vm, table + ((gva >> shift) & 511) * 8,
					  level, table_base, &e);

		if (r)
			return r == RING_SLEEP ? r : -EFAULT;
		if (!(e & _PAGE_PRESENT))
			return -ENOENT;
		write &= !!(e & _PAGE_RW);
		nx |= !!(e & _PAGE_NX);
		if (level == 1 || ((level == 2 || level == 3) && (e & _PAGE_PSE))) {
			u64 mask = level == 1 ? RING_ADDR_MASK :
				   level == 2 ? RING_ADDR_MASK_2M : RING_ADDR_MASK_1G;

			x->leaf = 1ULL << shift;
			x->gpa = (e & mask) | (gva & (x->leaf - 1));
			x->write = write;
			x->exec = !nx;
			return 0;
		}
		if (level == 4 && (e & _PAGE_PSE))
			return -EFAULT;
		table = e & RING_ADDR_MASK;
	}
	return -EFAULT;
}

/* Effective permissions of a translation clamped by its slot. */
static struct ring_slot *ring_xlate_slot(struct ring_vm *vm, struct ring_xlate *x)
{
	struct ring_slot *s = ring_slot_for(vm, x->gpa & PAGE_MASK, PAGE_SIZE);

	if (!s)
		return NULL;
	if (s->flags & OFFSCRIPT_RING_MEM_READONLY)
		x->write = false;
	if (!(s->flags & OFFSCRIPT_RING_MEM_EXECUTABLE))
		x->exec = false;
	return s;
}

static int ring_copy_gva(struct ring_vm *vm, u64 gva, void *buf, size_t len, bool to_guest)
{
	while (len) {
		struct ring_xlate x;
		struct ring_slot *s;
		size_t chunk = min_t(size_t, len, PAGE_SIZE - (gva & ~PAGE_MASK));
		int r = ring_walk(vm, gva, &x);

		if (r)
			return r == RING_SLEEP ? r : -EFAULT;
		s = ring_xlate_slot(vm, &x);
		if (!s || (to_guest && !x.write))
			return -EFAULT;
		r = ring_gpa_copy(vm, s, x.gpa, buf, chunk, to_guest);
		if (r)
			return r == RING_SLEEP ? r : -EFAULT;
		buf += chunk;
		gva += chunk;
		len -= chunk;
	}
	return 0;
}

/*
 * Install the 4 KiB leaf of template slot page @p for @gva: the private page
 * if there is one (writable once logged dirty), else the shared template
 * page, read-only. Needs no pinning for a page already set up, so the fast
 * path can do it.
 */
static int ring_install_tmpl(struct ring_vm *vm, u64 gva, struct ring_xlate *x,
			     struct ring_slot *s, bool write)
{
	unsigned long p = ((x->gpa & PAGE_MASK) - s->gpa) >> PAGE_SHIFT;
	struct ring_pstate *ps;
	unsigned int idx;
	u64 *table, flags;
	int err = 0;

	ps = ring_tmpl_page(vm, s, p, write, &err);
	if (!ps)
		return err;
	table = ring_shadow_table(vm, gva, 1);
	if (!table)
		return vm->atomic ? RING_SLEEP : -ENOMEM;
	idx = (gva >> 12) & 511;
	if ((table[idx] & _PAGE_PRESENT) && !ring_unpin_leaf(vm, table[idx], 1))
		return RING_SLEEP;
	flags = _PAGE_PRESENT | _PAGE_USER | _PAGE_ACCESSED | RING_LEAF_TMPL |
		(x->exec ? 0 : (_PAGE_NX & __supported_pte_mask));
	/* Writable only once logged: the first write after a reset or clear faults. */
	if (ps->wpage && x->write && test_bit(p, s->dirty))
		flags |= _PAGE_RW | _PAGE_DIRTY;
	table[idx] = ring_pa_entry(page_to_phys(ring_ps_page(ps))) | flags;
	ring_ps_track(vm, ps, gva & PAGE_MASK);
	return 0;
}

/*
 * Install the shadow leaf for @gva.
 *
 * Template slots: see ring_install_tmpl(). Otherwise writable translations
 * are pinned with FOLL_WRITE on first touch, read or write: CoW breaks once
 * and the VMM and the tenant share that private page from then on, so VMM
 * writes are visible without INVAL_RANGE and the first tenant write costs no
 * second fault (the page is logged dirty right away). Read-only translations
 * are pinned without FOLL_WRITE; for those Linux itself unshares pages of
 * MAP_PRIVATE mappings (R/O FOLL_LONGTERM pins must stay coherent), while
 * MAP_SHARED page cache stays shared between VMs. Either way only remapping
 * slot memory (munmap, MAP_FIXED, MADV_DONTNEED/REMOVE) needs INVAL_RANGE.
 */
static int ring_install(struct ring_vm *vm, struct offscript_ring_run *run, u64 gva,
			struct ring_xlate *x, struct ring_slot *s, bool write)
{
	u64 gpa = x->gpa & PAGE_MASK;
	unsigned long hva = s->uaddr + (gpa - s->gpa);
	bool wr = x->write;
	unsigned int gup = FOLL_LONGTERM | (wr ? FOLL_WRITE : 0);
	u64 flags = _PAGE_PRESENT | _PAGE_USER | _PAGE_ACCESSED |
		    (wr ? _PAGE_RW : 0) | (x->exec ? 0 : (_PAGE_NX & __supported_pte_mask));
	struct page *page;
	u64 *table;
	int n;

	/* Over budget (a mode B guest aliasing or scattering mappings): start over. */
	if (vm->nr_pinned + 512 > vm->max_pinned || vm->nr_tables + 4 > vm->max_tables) {
		if (vm->atomic)
			return RING_SLEEP;
		ring_zap_all(vm);
	}
	if (s->tmpl)
		return ring_install_tmpl(vm, gva, x, s, write);
	if (vm->atomic)
		return RING_SLEEP;

	n = pin_user_pages_fast(hva, 1, gup, &page);
	if (n != 1)
		return n < 0 ? n : -EFAULT;
	if (unlikely(folio_ref_count(page_folio(page)) > RING_MAX_FOLIO_REFS)) {
		unpin_user_page(page);
		return -ENOMEM;
	}
	ring_account_pins(vm, 1);

	if (thp && x->leaf >= SZ_2M) {
		u64 gpa2 = x->gpa & ~(u64)(SZ_2M - 1);
		u64 gva2 = gva & ~(u64)(SZ_2M - 1);
		unsigned long hva2 = s->uaddr + (gpa2 - s->gpa);
		struct folio *folio = page_folio(page);
		unsigned long base_pfn = page_to_pfn(page) - ((hva - hva2) >> PAGE_SHIFT);

		if (gpa2 >= s->gpa && gpa2 - s->gpa <= s->size - SZ_2M &&
		    !(hva2 & (SZ_2M - 1)) && folio_nr_pages(folio) >= 512 &&
		    !(base_pfn & 511) && base_pfn >= folio_pfn(folio) &&
		    base_pfn + 512 <= folio_pfn(folio) + folio_nr_pages(folio)) {
			int i;

			n = pin_user_pages_fast(hva2, 512, gup, vm->pages);
			if (n > 0)
				ring_account_pins(vm, n);
			for (i = 0; i < n; i++)
				if (page_to_pfn(vm->pages[i]) != base_pfn + i)
					break;
			if (n == 512 && i == 512 && (table = ring_shadow_table(vm, gva2, 2))) {
				unsigned int idx = (gva2 >> 21) & 511;
				u64 e = table[idx];

				if (e & _PAGE_PRESENT) {
					if (e & _PAGE_PSE) {
						ring_unpin_leaf(vm, e, 512);
					} else {
						ring_zap_level(vm, ring_entry_va(e), 1, gva2, gva2, gva2 + SZ_2M);
						ring_free_table(vm, ring_entry_va(e));
					}
				}
				table[idx] = ring_pa_entry(PFN_PHYS(base_pfn)) | flags | _PAGE_PSE;
				unpin_user_page(page);
				ring_account_pins(vm, -1);
				if (wr && s->dirty)
					bitmap_set(s->dirty, (gpa2 - s->gpa) >> PAGE_SHIFT, 512);
				run->hw_pf_2m_installed++;
				return 0;
			}
			if (n > 0) {
				unpin_user_pages(vm->pages, n);
				ring_account_pins(vm, -n);
			}
		}
	}

	table = ring_shadow_table(vm, gva, 1);
	if (!table) {
		unpin_user_page(page);
		ring_account_pins(vm, -1);
		return -ENOMEM;
	}
	n = (gva >> 12) & 511;
	if (table[n] & _PAGE_PRESENT)
		ring_unpin_leaf(vm, table[n], 1);
	table[n] = ring_pa_entry(page_to_phys(page)) | flags;
	if (wr && s->dirty)
		__set_bit((gpa - s->gpa) >> PAGE_SHIFT, s->dirty);
	return 0;
}

/* Resolve an access to @gva from the guest tables. 0 if a leaf is installed. */
static int ring_resolve(struct ring_vm *vm, struct offscript_ring_run *run, u64 gva,
			bool write, bool fetch)
{
	struct ring_xlate x;
	struct ring_slot *s;
	int r;

	r = ring_walk(vm, gva, &x);
	if (r)
		return r;
	s = ring_xlate_slot(vm, &x);
	if (!s)
		return -EFAULT;
	if ((write && !x.write) || (fetch && !x.exec))
		return -EACCES;
	return ring_install(vm, run, gva, &x, s, write);
}

/* ------------------------------------------------------------------------ */
/* Per-CPU context setup                                                     */

static unsigned int ring_ist_for(unsigned int vector)
{
	switch (vector) {
	case X86_TRAP_DF:	return RING_IST_DF;
	case X86_TRAP_NMI:	return RING_IST_NMI;
	case X86_TRAP_DB:	return RING_IST_DB;
	case X86_TRAP_MC:	return RING_IST_MC;
	default:		return 0;
	}
}

/* Runs on @cpu with IRQs off, the first time a tenant enters there. */
static int ring_ctx_init_this_cpu(struct ring_cpu_ctx *ctx, unsigned int cpu)
{
	struct desc_struct *hgdt = get_cpu_gdt_rw(cpu);
	unsigned long base = (unsigned long)ctx;
	tss_desc tss;
	unsigned int v;
	u16 tr;

	asm volatile("str %0" : "=r" (tr));
	if (tr != GDT_ENTRY_TSS * 8)
		return -ENODEV;

	native_store_gdt(&ctx->host_gdtr);
	store_idt(&ctx->host_idtr);
	ctx->host_gdtr_rw.size = GDT_SIZE - 1;
	ctx->host_gdtr_rw.address = (unsigned long)hgdt;
	ctx->host_tss_type = (u64)((u8 *)&hgdt[GDT_ENTRY_TSS] + 5);
	rdmsrq(MSR_LSTAR, ctx->host_lstar);
	if (ring_sysenter)
		rdmsrq(MSR_IA32_SYSENTER_CS, ctx->host_sysenter_cs);

	/*
	 * Linux's GDT layout, minus every descriptor the tenant must not load:
	 * 32-bit code (no compat mode, so CSTAR/SYSENTER stay unreachable), LDT
	 * and TLS. The CPUNODE entry stays so that Linux's paranoid entry code
	 * can find the CPU number with LSL if an NMI lands in Linux's IDT while
	 * our GDT is loaded.
	 */
	memcpy(ctx->gdt, hgdt, GDT_SIZE);
	memset(&ctx->gdt[GDT_ENTRY_KERNEL32_CS], 0, sizeof(ctx->gdt[0]));
	memset(&ctx->gdt[GDT_ENTRY_DEFAULT_USER32_CS], 0, sizeof(ctx->gdt[0]));
	memset(&ctx->gdt[GDT_ENTRY_LDT], 0, 2 * sizeof(ctx->gdt[0]));
	memset(&ctx->gdt[GDT_ENTRY_TLS_MIN], 0,
	       (GDT_ENTRY_TLS_MAX - GDT_ENTRY_TLS_MIN + 1) * sizeof(ctx->gdt[0]));
	set_tssldt_descriptor(&tss, (unsigned long)&ctx->tss, DESC_TSS,
			      sizeof(struct x86_hw_tss) - 1);
	memcpy(&ctx->gdt[GDT_ENTRY_TSS], &tss, sizeof(tss));
	ctx->ring_gdtr.size = GDT_SIZE - 1;
	ctx->ring_gdtr.address = (unsigned long)ctx->gdt;
	ctx->ring_tss_type = (u64)((u8 *)&ctx->gdt[GDT_ENTRY_TSS] + 5);

	/* No I/O bitmap (base beyond the limit): every port access #GPs. */
	memset(&ctx->tss, 0, sizeof(ctx->tss));
	ctx->tss.sp0 = base + CTX_RSP0_STACK_TOP;
	ctx->tss.ist[RING_IST_DF - 1] = base + CTX_DF_STACK_TOP;
	ctx->tss.ist[RING_IST_NMI - 1] = base + CTX_NMI_STACK_TOP;
	ctx->tss.ist[RING_IST_DB - 1] = base + CTX_DB_STACK_TOP;
	ctx->tss.ist[RING_IST_MC - 1] = base + CTX_MC_STACK_TOP;
	ctx->tss.ist[4] = base + CTX_DF_STACK_TOP;
	ctx->tss.ist[5] = base + CTX_DF_STACK_TOP;
	ctx->tss.ist[6] = base + CTX_DF_STACK_TOP;
	ctx->tss.io_bitmap_base = sizeof(struct x86_hw_tss);

	/* DPL 0 everywhere: `int N` from CPL3 is a #GP, never a fake IRQ. */
	for (v = 0; v < 256; v++)
		pack_gate(&ctx->idt[v], GATE_INTERRUPT,
			  (unsigned long)ring_isr_stubs + 16 * v, 0, ring_ist_for(v), __KERNEL_CS);
	ctx->ring_idtr.size = sizeof(ctx->idt) - 1;
	ctx->ring_idtr.address = (unsigned long)ctx->idt;

	ctx->rsp0_top = base + CTX_RSP0_STACK_TOP;
	ctx->self = base;
	ctx->cpu = cpu;
	ctx->initialized = 1;
	return 0;
}

static inline unsigned long ring_host_gate(struct ring_cpu_ctx *ctx, unsigned int vector)
{
	return gate_offset((gate_desc *)ctx->host_idtr.address + vector);
}

/* ------------------------------------------------------------------------ */
/* FPU                                                                       */

static inline void ring_xrstor(void *buf)
{
	u32 lo = ring_xmask, hi = ring_xmask >> 32;

	asm volatile("xrstor64 (%0)" : : "r" (buf), "a" (lo), "d" (hi) : "memory");
}

static inline void ring_xsave(void *buf)
{
	u32 lo = ring_xmask, hi = ring_xmask >> 32;

	if (ring_xsaveopt)
		asm volatile("xsaveopt64 (%0)" : : "r" (buf), "a" (lo), "d" (hi) : "memory");
	else
		asm volatile("xsave64 (%0)" : : "r" (buf), "a" (lo), "d" (hi) : "memory");
}

/* ------------------------------------------------------------------------ */
/* Run loop                                                                  */

struct ring_exit {
	unsigned long vector;
	u64 error;
	u64 cr2;
};

/*
 * Run-loop state. While @fpu is set, IRQs are off, the kernel FPU section is
 * open and the tenant's FPU state is in the registers; @ctx is this CPU's.
 */
struct ring_loop {
	struct ring_cpu_ctx *ctx;
	u64 host_fs;
	u64 host_kgs;
	bool fpu;
};

static bool ring_user_addr(u64 a)
{
	return a < RING_USER_TOP;
}

/* IRQs off, kernel FPU section, tenant FPU state loaded. */
static int ring_fpu_enter(struct ring_vm *vm, struct ring_loop *l)
{
	unsigned int cpu;

	local_irq_disable();
	cpu = smp_processor_id();
	l->ctx = ring_ctxs[cpu];
	if (unlikely(!l->ctx->initialized) && ring_ctx_init_this_cpu(l->ctx, cpu)) {
		local_irq_enable();
		return -ENODEV;
	}
	/* Saves the VMM's user FPU state once per RUN (TIF_NEED_FPU_LOAD). */
	kernel_fpu_begin_mask(0);
	ring_xrstor(vm->xsave);
	l->fpu = true;
	return 0;
}

/* Save the tenant FPU state and close the kernel FPU section; IRQs stay off. */
static void ring_fpu_save(struct ring_vm *vm, struct ring_loop *l)
{
	ring_xsave(vm->xsave);
	kernel_fpu_end();
	l->fpu = false;
}

static void ring_fpu_leave(struct ring_vm *vm, struct ring_loop *l)
{
	ring_fpu_save(vm, l);
	local_irq_enable();
}

/*
 * One CPL3 excursion, with IRQs off and the tenant FPU state loaded. The
 * caller consumes whatever event ended it before IRQs come back on.
 */
static void ring_enter_once(struct ring_vm *vm, struct ring_loop *l,
			    struct offscript_ring_regs *regs, struct ring_exit *ex)
{
	struct ring_cpu_ctx *ctx = l->ctx;
	unsigned long vec;
	u32 host_pkru = 0;
	u64 ucet = 0;

	ctx->g = *regs;
	ctx->g.rflags = (regs->rflags & RING_RFLAGS_USER) | X86_EFLAGS_IF | X86_EFLAGS_FIXED;
	ctx->tenant_cr3 = vm->cr3;
	ctx->host_cr3 = __read_cr3() | (ring_pcid ? CR3_NOFLUSH : 0);
	ctx->host_gs_base = rdgsbase();
	ctx->host_kgs_base = l->host_kgs;
	ctx->host_fs_base = l->host_fs;

	if (ring_ospke) {
		host_pkru = rdpkru();
		if (host_pkru != vm->pkru)
			wrpkru(vm->pkru);
	}
	/*
	 * The VMM thread's user shadow stack must not apply to the tenant.
	 * PL3_SSP needs no save: with U_CET.SH_STK_EN clear, CPL3 cannot
	 * change SSP and no CPL3->0 transition stores it into PL3_SSP.
	 */
	if (ring_ushstk) {
		rdmsrq(MSR_IA32_U_CET, ucet);
		if (ucet)
			wrmsrq(MSR_IA32_U_CET, 0);
	}
	/* Intel runs SYSENTER in 64-bit mode: make it #GP instead of entering Linux. */
	if (ring_sysenter)
		wrmsrq(MSR_IA32_SYSENTER_CS, 0);

	vec = ring_enter(ctx);

	/*
	 * Put the VMM's U_CET back now rather than leaving it to the
	 * TIF_NEED_FPU_LOAD XRSTORS on the way to userspace.
	 */
	if (ucet)
		wrmsrq(MSR_IA32_U_CET, ucet);
	if (ring_sysenter)
		wrmsrq(MSR_IA32_SYSENTER_CS, ctx->host_sysenter_cs);
	if (ring_ospke) {
		vm->pkru = rdpkru();
		if (vm->pkru != host_pkru)
			wrpkru(host_pkru);
	}

	*regs = ctx->g;
	ex->vector = vec;
	ex->error = ctx->exit_error;
	ex->cr2 = ctx->exit_cr2;

	if (unlikely(ibpb_on_exit) && cpu_feature_enabled(X86_FEATURE_IBPB_EXIT_TO_USER))
		this_cpu_write(x86_ibpb_exit_to_user, true);

	if (unlikely(vec & RING_VEC_FATAL))
		pr_err("cpu %u: ring-0 fault vector %lu err %#llx rip %#llx cs %#llx rflags %#llx rsp %#llx cr2 %#llx\n",
		       ctx->cpu, vec & 0xff, ctx->exit_error, ctx->fatal_rip, ctx->fatal_cs,
		       ctx->fatal_rflags, ctx->fatal_rsp, ctx->exit_cr2);
}

/* Did the excursion end with something Linux must handle (or a module bug)? */
static inline bool ring_host_event(const struct ring_cpu_ctx *ctx, unsigned long vec)
{
	return vec == X86_TRAP_NMI || vec == X86_TRAP_MC || vec == RING_VEC_ABORT ||
	       vec == X86_TRAP_DF || (vec & RING_VEC_FATAL) || ctx->pending_nmi ||
	       ctx->pending_mc || (vec >= FIRST_EXTERNAL_VECTOR && vec < NR_VECTORS);
}

/*
 * Replay host events into Linux's IDT. Called with IRQs off and the tenant
 * FPU state saved (IRQ handlers and preemption need the FPU section closed);
 * returns with IRQs on.
 */
static void ring_replay(struct ring_cpu_ctx *ctx, struct offscript_ring_run *run, unsigned long vec)
{
	/* NMI and #MC as if they hit IRQs-off kernel code. */
	if (vec == X86_TRAP_NMI || ctx->pending_nmi) {
		ctx->pending_nmi = 0;
		ring_dispatch_host_event(ring_host_gate(ctx, X86_TRAP_NMI), X86_EFLAGS_FIXED);
	}
	if (vec == X86_TRAP_MC || ctx->pending_mc) {
		ctx->pending_mc = 0;
		ring_dispatch_host_event(ring_host_gate(ctx, X86_TRAP_MC), X86_EFLAGS_FIXED);
	}
	/*
	 * Replay an external interrupt as if it had hit IRQs-on kernel code,
	 * i.e. this ioctl with interrupts enabled: the tenant ran with IF=1.
	 * Its irqentry exit then does what it does for any preemptible kernel
	 * code: the deferred hrtimer rearm (CONFIG_HRTIMER_REARM_DEFERRED skips
	 * it on IF=0 frames, which would stop the tick under a busy tenant) and
	 * IRQ preemption. So this must come last: nothing per-CPU after it, and
	 * IRQs are on when it returns.
	 */
	if (vec >= FIRST_EXTERNAL_VECTOR && vec < NR_VECTORS) {
		run->host_irqs_handled++;
		ring_dispatch_host_event(ring_host_gate(ctx, vec), X86_EFLAGS_FIXED | X86_EFLAGS_IF);
	}
	local_irq_enable();
}

enum { RING_CONTINUE = 0, RING_EXIT = 1 };

static int ring_exit_exception(struct offscript_ring_run *run, u32 vector, u64 err)
{
	run->exit_reason = OFFSCRIPT_RING_EXIT_EXCEPTION;
	run->exception_vector = vector;
	run->exception_error_code = err;
	return RING_EXIT;
}

static int ring_exit_fault(struct offscript_ring_run *run, u64 addr, u64 err)
{
	run->exit_reason = OFFSCRIPT_RING_EXIT_FAULT;
	run->exception_vector = X86_TRAP_PF;
	run->exception_error_code = err;
	run->fault_addr = addr;
	return RING_EXIT;
}

/*
 * The exit handlers below return RING_CONTINUE, RING_EXIT, or RING_SLEEP on
 * the fast path when they need to sleep. RING_SLEEP must come before any
 * change to the registers or the run page: the exit is then handled again
 * from the start, with IRQs on.
 */

/* Vector a fault to the CPL3 handler, or exit to the VMM. */
static int ring_deliver(struct ring_vm *vm, struct offscript_ring_run *run,
			struct offscript_ring_regs *regs, u64 *handler,
			u32 vector, u64 err, u64 cr2)
{
	struct offscript_ring_fault_frame frame;
	u64 fva;
	int r;

	if (!*handler || regs->rip == *handler)
		goto out;
	fva = ((regs->rsp - 128) & ~0xfULL) - sizeof(frame);
	if (!ring_user_addr(fva) || regs->rsp < 128 + sizeof(frame) + 16)
		goto out;
	frame.vector = vector;
	frame.error_code = err;
	frame.cr2 = cr2;
	frame.reserved = 0;
	frame.regs = *regs;
	r = ring_copy_gva(vm, fva, &frame, sizeof(frame), true);
	if (r == RING_SLEEP)
		return r;
	if (r)
		goto out;
	regs->rdi = fva;
	regs->rsp = fva - 8;
	regs->rip = *handler;
	regs->rflags &= ~(u64)(X86_EFLAGS_DF | X86_EFLAGS_TF);
	run->cpl3_faults_vectored++;
	return RING_CONTINUE;
out:
	if (vector == X86_TRAP_PF)
		return ring_exit_fault(run, cr2, err);
	return ring_exit_exception(run, vector, err);
}

static bool ring_regs_ok(const struct offscript_ring_regs *r)
{
	return ring_user_addr(r->rip) && ring_user_addr(r->rsp) &&
	       ring_user_addr(r->fs_base) && ring_user_addr(r->gs_base);
}

static int ring_syscall(struct ring_vm *vm, struct offscript_ring_run *run,
			struct offscript_ring_regs *regs, u64 *handler)
{
	switch ((u32)regs->rax) {
	case RING_SYSCALL_HYPERCALL:
		run->exit_reason = OFFSCRIPT_RING_EXIT_HYPERCALL;
		run->hypercall_port = (u16)regs->rdi;
		run->hypercall_arg = (u32)regs->rsi;
		return RING_EXIT;
	case RING_SYSCALL_INVLPG: {
		u64 start = regs->rdi & PAGE_MASK;
		u64 pages = regs->rsi;
		u64 end = pages >= (RING_USER_TOP >> PAGE_SHIFT) ? RING_USER_TOP :
			  start + (pages << PAGE_SHIFT);

		if (ring_user_addr(start) && pages) {
			/* Bound the IRQs-off work: more than one 2 MiB table goes the slow way. */
			if (vm->atomic && pages > 512)
				return RING_SLEEP;
			ring_zap(vm, start, end);
			if (vm->again)
				return RING_SLEEP;
		}
		regs->rax = 0;
		return RING_CONTINUE;
	}
	case RING_SYSCALL_SET_FAULT_HANDLER:
		if (regs->rdi && !ring_user_addr(regs->rdi)) {
			regs->rax = (u64)-EINVAL;
		} else {
			*handler = regs->rdi;
			regs->rax = 0;
		}
		return RING_CONTINUE;
	case RING_SYSCALL_FAULT_RETURN: {
		struct offscript_ring_fault_frame frame;
		u64 sync = regs->rsi;
		int r;

		r = ring_copy_gva(vm, regs->rdi, &frame, sizeof(frame), false);
		if (r == RING_SLEEP)
			return r;
		if (r)
			return ring_exit_fault(run, regs->rdi, X86_PF_USER);
		if (!ring_regs_ok(&frame.regs))
			return ring_exit_exception(run, X86_TRAP_GP, 0);
		if (sync && ring_user_addr(sync)) {
			u64 page = sync & PAGE_MASK;
			/* A demand commit retries a write: resolve it as one, saving a fault. */
			bool write = frame.vector == X86_TRAP_PF && (frame.error_code & X86_PF_WRITE) &&
				     (frame.cr2 & PAGE_MASK) == page;

			ring_zap(vm, page, page + PAGE_SIZE);
			if (vm->again)
				return RING_SLEEP;
			r = ring_resolve(vm, run, page, write, false);
			if (r == -EACCES && write)
				r = ring_resolve(vm, run, page, false, false);
			if (r == RING_SLEEP)
				return r;
			if (!r)
				run->hw_pf_resolved++;
		}
		*regs = frame.regs;
		return RING_CONTINUE;
	}
	default:
		regs->rax = (u64)-ENOSYS;
		return RING_CONTINUE;
	}
}

static int ring_gp(struct ring_vm *vm, struct offscript_ring_run *run,
		   struct offscript_ring_regs *regs, u64 *handler, u64 err)
{
	u8 insn[2] = { 0, 0 };
	int r;

	if (!err) {
		r = ring_copy_gva(vm, regs->rip, insn, 1, false);
		if (r == RING_SLEEP)
			return r;
		if (!r && insn[0] == 0xef) {		/* out %eax, (%dx) */
			regs->rip += 1;
			run->exit_reason = OFFSCRIPT_RING_EXIT_HYPERCALL;
			run->hypercall_port = (u16)regs->rdx;
			run->hypercall_arg = (u32)regs->rax;
			return RING_EXIT;
		}
		if (!r && insn[0] == 0xf4) {		/* hlt */
			regs->rip += 1;
			run->exit_reason = OFFSCRIPT_RING_EXIT_HLT;
			return RING_EXIT;
		}
		if (!r && insn[0] == 0xfa) {		/* cli; hlt */
			r = ring_copy_gva(vm, regs->rip + 1, &insn[1], 1, false);
			if (r == RING_SLEEP)
				return r;
			if (!r && insn[1] == 0xf4) {
				regs->rip += 2;
				run->exit_reason = OFFSCRIPT_RING_EXIT_HLT;
				return RING_EXIT;
			}
		}
	}
	return ring_deliver(vm, run, regs, handler, X86_TRAP_GP, err, 0);
}

static int ring_handle(struct ring_vm *vm, struct offscript_ring_run *run,
		       struct offscript_ring_regs *regs, u64 *handler, const struct ring_exit *ex)
{
	int r;

	switch (ex->vector) {
	case RING_VEC_SYSCALL:
		return ring_syscall(vm, run, regs, handler);
	case X86_TRAP_PF:
		r = ring_resolve(vm, run, ex->cr2, ex->error & X86_PF_WRITE, ex->error & X86_PF_INSTR);
		if (r == RING_SLEEP)
			return r;
		if (!r) {
			run->hw_pf_resolved++;
			return RING_CONTINUE;
		}
		return ring_deliver(vm, run, regs, handler, X86_TRAP_PF, ex->error, ex->cr2);
	case X86_TRAP_GP:
		return ring_gp(vm, run, regs, handler, ex->error);
	case X86_TRAP_DE:
	case X86_TRAP_UD:
		return ring_deliver(vm, run, regs, handler, ex->vector, ex->error, 0);
	case X86_TRAP_NMI:
	case X86_TRAP_MC:
	case RING_VEC_ABORT:
		return RING_CONTINUE;
	default:
		if (ex->vector < FIRST_EXTERNAL_VECTOR)
			return ring_exit_exception(run, ex->vector, ex->error);
		return RING_CONTINUE;
	}
}

static long ring_run(struct ring_vm *vm, struct offscript_ring_run *run)
{
	struct offscript_ring_regs regs;
	struct ring_loop l = { };
	struct ring_exit ex;
	u64 handler, last_pf = ~0ULL;
	unsigned int same_pf = 0;
	long ret = 0;
	u16 ldt;

	if (vm->dead)
		return -EIO;
	if (current->mm != vm->mm)
		return -EPERM;
	asm volatile("sldt %0" : "=r" (ldt));
	if (ldt)
		return -EBUSY;

	memcpy(&regs, &run->regs, sizeof(regs));
	handler = READ_ONCE(run->cpl3_fault_handler_rip);
	if (!ring_regs_ok(&regs) || (handler && !ring_user_addr(handler)))
		return -EINVAL;
	run->exit_reason = OFFSCRIPT_RING_EXIT_NONE;
	l.host_fs = rdfsbase();
	rdmsrq(MSR_KERNEL_GS_BASE, l.host_kgs);

	for (;;) {
		int r;

		/* Fast path: anything the slow checks below would act on leaves it. */
		if (l.fpu && unlikely(READ_ONCE(run->immediate_exit) || signal_pending(current) ||
				      need_resched() || test_thread_flag(TIF_NEED_RESCHED_LAZY)))
			ring_fpu_leave(vm, &l);
		if (!l.fpu) {
			ring_flush_defer(vm);
			if (READ_ONCE(run->immediate_exit)) {
				run->exit_reason = OFFSCRIPT_RING_EXIT_INTR;
				break;
			}
			if (signal_pending(current)) {
				run->exit_reason = OFFSCRIPT_RING_EXIT_INTR;
				ret = -EINTR;
				break;
			}
			if (need_resched() || test_thread_flag(TIF_NEED_RESCHED_LAZY))
				schedule();
			r = ring_fpu_enter(vm, &l);
			if (r) {
				ret = r;
				break;
			}
		}

		ring_enter_once(vm, &l, &regs, &ex);
		if (ring_host_event(l.ctx, ex.vector)) {
			ring_fpu_save(vm, &l);
			ring_replay(l.ctx, run, ex.vector);
		}

		if (unlikely(ex.vector & RING_VEC_FATAL) || ex.vector == X86_TRAP_DF) {
			WARN_ONCE(1, "offscript_ring: trampoline fault, VM killed\n");
			vm->dead = true;
			ret = -EIO;
			break;
		}
		if (ex.vector == X86_TRAP_PF) {
			if (unlikely(ex.error & X86_PF_RSVD)) {
				if (l.fpu)
					ring_fpu_leave(vm, &l);
				WARN_ONCE(1, "offscript_ring: reserved-bit fault, VM killed\n");
				vm->dead = true;
				ret = -EIO;
				break;
			}
			if (ex.cr2 == last_pf && ++same_pf > RING_MAX_SAME_FAULTS) {
				ring_exit_fault(run, ex.cr2, ex.error);
				break;
			}
			if (ex.cr2 != last_pf) {
				last_pf = ex.cr2;
				same_pf = 0;
			}
		} else {
			last_pf = ~0ULL;
			same_pf = 0;
		}

		vm->atomic = l.fpu;
		vm->again = false;
		r = ring_handle(vm, run, &regs, &handler, &ex);
		/*
		 * @again only means something on the fast path. Left set, the slow
		 * pass below (or a later ring_zap() from an ioctl) would stop a zap
		 * early and return RING_SLEEP: FAULT_RETURN and INVLPG would then
		 * resume the tenant after its syscall without having done anything.
		 */
		vm->atomic = false;
		vm->again = false;
		if (r == RING_SLEEP) {
			/* It needs to sleep: leave the fast path and handle the exit again. */
			ring_fpu_leave(vm, &l);
			ring_flush_defer(vm);
			r = ring_handle(vm, run, &regs, &handler, &ex);
			if (WARN_ON_ONCE(r == RING_SLEEP)) {
				vm->dead = true;
				ret = -EIO;
				break;
			}
		}
		if (l.fpu)
			this_cpu_inc(ring_exits_fast);
		else
			this_cpu_inc(ring_exits_slow);
		if (r == RING_EXIT)
			break;
	}
	if (l.fpu)
		ring_fpu_leave(vm, &l);
	ring_flush_defer(vm);
	memcpy(&run->regs, &regs, sizeof(regs));
	WRITE_ONCE(run->cpl3_fault_handler_rip, handler);
	return ret;
}

/* ------------------------------------------------------------------------ */
/* File operations                                                           */

static int ring_open(struct inode *inode, struct file *file)
{
	struct ring_vm *vm;
	struct fxregs_state *fx;

	if (!current->mm)
		return -EINVAL;
	vm = kzalloc(sizeof(*vm), GFP_KERNEL_ACCOUNT);
	if (!vm)
		return -ENOMEM;
	mutex_init(&vm->lock);
	vm->pml4 = ring_alloc_table(vm);
	vm->max_pinned = 4096;
	vm->max_tables = 64;
	vm->run_page = (void *)get_zeroed_page(GFP_KERNEL_ACCOUNT);
	vm->xsave = (void *)__get_free_pages(GFP_KERNEL_ACCOUNT | __GFP_ZERO, ring_xorder);
	vm->pages = kvmalloc_array(512, sizeof(struct page *), GFP_KERNEL_ACCOUNT);
	if (!vm->pml4 || !vm->run_page || !vm->xsave || !vm->pages) {
		if (vm->pml4)
			ring_free_table(vm, vm->pml4);
		free_page((unsigned long)vm->run_page);
		free_pages((unsigned long)vm->xsave, ring_xorder);
		kvfree(vm->pages);
		kfree(vm);
		return -ENOMEM;
	}
	memcpy(&vm->pml4[256], &ring_khalf[256], 256 * sizeof(u64));
	vm->cr3 = __sme_pa(vm->pml4);
	/* XSTATE_BV = 0: everything starts in its init state; MXCSR is explicit. */
	fx = vm->xsave;
	fx->cwd = 0x37f;
	fx->mxcsr = MXCSR_DEFAULT;
	vm->pkru = 0;
	vm->mm = current->mm;
	mmgrab(vm->mm);
	file->private_data = vm;
	atomic_inc(&ring_vms);
	return 0;
}

static int ring_release(struct inode *inode, struct file *file)
{
	struct ring_vm *vm = file->private_data;
	unsigned int i;

	ring_zap(vm, 0, RING_USER_TOP);
	for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++) {
		ring_tmpl_free(vm, &vm->slots[i], false);
		kvfree(vm->slots[i].dirty);
	}
	ring_free_table(vm, vm->pml4);
	free_page((unsigned long)vm->run_page);
	free_pages((unsigned long)vm->xsave, ring_xorder);
	kvfree(vm->pages);
	mmdrop(vm->mm);
	kfree(vm);
	atomic_dec(&ring_vms);
	return 0;
}

/* Does [uaddr, uaddr + size) overlap the memory of a used slot other than @skip? */
static bool ring_uaddr_shared(struct ring_vm *vm, unsigned int skip, u64 uaddr, u64 size,
			      bool tmpl_only)
{
	unsigned int i;

	for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++) {
		struct ring_slot *s = &vm->slots[i];

		if (i == skip || !s->used || (tmpl_only && !s->tmpl))
			continue;
		if (uaddr < s->uaddr + s->size && s->uaddr < uaddr + size)
			return true;
	}
	return false;
}

static long ring_set_slot(struct ring_vm *vm, const struct offscript_ring_mem_slot *m)
{
	struct ring_slot *ns = &vm->slots[m->slot < OFFSCRIPT_RING_MAX_SLOTS ? m->slot : 0];
	unsigned long slot_pages, *dirty = NULL;
	unsigned int i;

	if (m->slot >= OFFSCRIPT_RING_MAX_SLOTS)
		return -EINVAL;
	if (m->flags & ~(OFFSCRIPT_RING_MEM_READONLY | OFFSCRIPT_RING_MEM_EXECUTABLE))
		return -EINVAL;
	if (m->memory_size) {
		if ((m->guest_phys_addr | m->memory_size | m->userspace_addr) & ~PAGE_MASK)
			return -EINVAL;
		if (m->guest_phys_addr + m->memory_size < m->guest_phys_addr ||
		    m->guest_phys_addr + m->memory_size > (1ULL << 52))
			return -EINVAL;
		if (!access_ok((void __user *)(unsigned long)m->userspace_addr, m->memory_size))
			return -EFAULT;
		for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++) {
			struct ring_slot *s = &vm->slots[i];

			if (i == m->slot || !s->used)
				continue;
			if (m->guest_phys_addr < s->gpa + s->size &&
			    s->gpa < m->guest_phys_addr + m->memory_size)
				return -EEXIST;
		}
		/* A template slot's private pages must be its own (see struct ring_pstate). */
		if (ring_uaddr_shared(vm, m->slot, m->userspace_addr, m->memory_size, true))
			return -EEXIST;
		if (!(m->flags & OFFSCRIPT_RING_MEM_READONLY)) {
			dirty = kvzalloc(BITS_TO_LONGS(m->memory_size >> PAGE_SHIFT) * sizeof(long),
					 GFP_KERNEL_ACCOUNT);
			if (!dirty)
				return -ENOMEM;
		}
	}
	/* Any slot change drops every shadow leaf, and the slot's template: refaults rebuild them. */
	ring_zap_all(vm);
	ring_tmpl_free(vm, ns, false);
	kvfree(ns->dirty);
	ns->dirty = dirty;
	ns->used = m->memory_size != 0;
	ns->gpa = m->guest_phys_addr;
	ns->size = m->memory_size;
	ns->uaddr = m->userspace_addr;
	ns->flags = m->flags;

	/*
	 * Mode A needs at most one pin per slot page and one table page per
	 * 2 MiB; allow 4x that for mode B aliasing (e.g. identity map plus a
	 * higher-half direct map) before flushing.
	 */
	slot_pages = 0;
	for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++)
		if (vm->slots[i].used)
			slot_pages += vm->slots[i].size >> PAGE_SHIFT;
	vm->max_pinned = 4 * slot_pages + 4096;
	vm->max_tables = slot_pages / 128 + 64;
	return 0;
}

static long ring_set_template(struct ring_vm *vm, const struct offscript_ring_slot_template *st)
{
	struct ring_tmpl *t = NULL;
	struct ring_slot *s;

	if (st->slot >= OFFSCRIPT_RING_MAX_SLOTS || (st->flags & ~OFFSCRIPT_RING_TEMPLATE_ENABLE))
		return -EINVAL;
	s = &vm->slots[st->slot];
	if (!s->used || !s->dirty)		/* writable slots only */
		return -EINVAL;
	if (st->flags & OFFSCRIPT_RING_TEMPLATE_ENABLE) {
		if (ring_uaddr_shared(vm, st->slot, s->uaddr, s->size, false))
			return -EEXIST;
		u64 ua = st->template_userspace_addr, sz = st->template_size;

		if (((ua | sz) & ~PAGE_MASK) || sz > s->size)
			return -EINVAL;
		if (!access_ok((void __user *)(unsigned long)ua, sz))
			return -EFAULT;
		/* Not the slot's own memory: tenant writes would land in the template. */
		if (sz && ua < s->uaddr + s->size && s->uaddr < ua + sz)
			return -EINVAL;
		t = kzalloc(sizeof(*t), GFP_KERNEL_ACCOUNT);
		if (!t)
			return -ENOMEM;
		t->uaddr = ua;
		t->npages = sz >> PAGE_SHIFT;
		xa_init(&t->pages);
	}
	/* The slot's leaves were installed under the old rules: rebuild them all. */
	ring_zap_all(vm);
	ring_tmpl_free(vm, s, false);
	s->tmpl = t;
	if (t)
		bitmap_zero(s->dirty, s->size >> PAGE_SHIFT);
	return 0;
}

/*
 * Mode B: does dirty page @p, which the walker has read as a guest page
 * table, differ from what a reset brings back? Used by RESET_RECLAIM, which
 * drops every shadow leaf if any walked guest table page changed.
 */
static bool ring_ps_table_changed(struct ring_vm *vm, struct ring_tmpl *t,
				  struct ring_pstate *ps, unsigned long p)
{
	const void *cur;

	if (!ps->pt_level || !ps->wpage || !vm->guest_pml4_gpa)
		return false;
	cur = page_address(ps->wpage);
	if (p >= t->npages)
		return memchr_inv(cur, 0, PAGE_SIZE) != NULL;
	if (ps->tpage)
		return memcmp(cur, page_address(ps->tpage), PAGE_SIZE) != 0;
	return true;
}

/*
 * Mode B, RESET_DIRTY (flags 0): dirty page @p was walked as a guest page
 * table. Compare its current PTEs against the template page about to be
 * restored and zap only the shadow ranges whose guest PTEs changed (coalescing
 * adjacent changed indices). Sets *@full_zap if @p was walked at more than one
 * (level, gva_base) site.
 *
 * When @p < t->npages and !ps->tpage, loads the template page once into
 * vm->pages (4 KiB scratch, unused outside ring_install) and sets
 * *@loaded_scratch so the caller restores ps->wpage with memcpy instead of a
 * second copy_from_user.
 */
static int ring_ps_zap_table(struct ring_vm *vm, struct ring_tmpl *t,
			     struct ring_pstate *ps, unsigned long p,
			     bool *full_zap, bool *loaded_scratch)
{
	const u64 *cur, *old = NULL;
	unsigned int shift, limit, idx;
	bool old_has_present = false;
	u64 gva_base;
	int run_start = -1;

	*loaded_scratch = false;
	if (!ps->pt_level || !ps->wpage || !vm->guest_pml4_gpa)
		return 0;
	if (ps->pt_multi || ps->pt_level > 4) {
		*full_zap = true;
		return 0;
	}
	cur = (const u64 *)page_address(ps->wpage);
	if (p < t->npages) {
		if (ps->tpage) {
			old = (const u64 *)page_address(ps->tpage);
		} else {
			if (copy_from_user(vm->pages,
					   (const void __user *)(unsigned long)(t->uaddr + (p << PAGE_SHIFT)),
					   PAGE_SIZE))
				return -EFAULT;
			old = (const u64 *)vm->pages;
			*loaded_scratch = true;
		}
	}

	shift = 12 + 9 * (ps->pt_level - 1);
	gva_base = (u64)ps->pt_base_2m << 21;
	limit = ps->pt_level == 4 ? 256 : 512;

	if (!old) {
		if (ps->pt_level == 4) {
			*full_zap = true;
			return 0;
		}
		if (gva_base < RING_USER_TOP)
			ring_zap(vm, gva_base,
				 min_t(u64, gva_base + ((u64)limit << shift), RING_USER_TOP));
		ps->pt_level = 0;
		ps->pt_multi = 0;
		ps->pt_base_2m = 0;
		xa_clear_mark(&t->pages, p, RING_XA_MARK_PT);
		return 0;
	}

	for (idx = 0; idx < limit; idx++) {
		u64 ov = old[idx];

		if (ov & _PAGE_PRESENT)
			old_has_present = true;
		if (cur[idx] != ov) {
			if (run_start < 0)
				run_start = idx;
		} else if (run_start >= 0) {
			u64 start = gva_base + ((u64)run_start << shift);
			u64 end = min_t(u64, gva_base + ((u64)idx << shift), RING_USER_TOP);

			if (start < RING_USER_TOP)
				ring_zap(vm, start, end);
			run_start = -1;
		}
	}
	if (run_start >= 0) {
		u64 start = gva_base + ((u64)run_start << shift);
		u64 end = min_t(u64, gva_base + ((u64)limit << shift), RING_USER_TOP);

		if (start < RING_USER_TOP)
			ring_zap(vm, start, end);
	}
	if (!old_has_present) {
		if (ps->pt_level == 4) {
			*full_zap = true;
			return 0;
		}
		if (gva_base < RING_USER_TOP)
			ring_zap(vm, gva_base,
				 min_t(u64, gva_base + ((u64)limit << shift), RING_USER_TOP));
		ps->pt_level = 0;
		ps->pt_multi = 0;
		ps->pt_base_2m = 0;
		xa_clear_mark(&t->pages, p, RING_XA_MARK_PT);
	}
	return 0;
}

/*
 * Restore every dirty page of a template slot to the template, in place.
 * Each private page stays pinned and mapped, read-only, at every tenant VA:
 * the next turn reads it without faulting and pays one write-protect fault,
 * with no pinning or copying, per page it writes.
 */
static long ring_reset_dirty(struct ring_vm *vm, struct offscript_ring_reset_dirty *rd)
{
	unsigned long nr, p, count = 0;
	struct ring_slot *s;
	struct ring_tmpl *t;
	bool full_zap = false;
	long r = 0;

	if (rd->slot >= OFFSCRIPT_RING_MAX_SLOTS || (rd->flags & ~OFFSCRIPT_RING_RESET_RECLAIM))
		return -EINVAL;
	s = &vm->slots[rd->slot];
	t = s->tmpl;
	if (!s->used || !t)
		return -EINVAL;
	nr = s->size >> PAGE_SHIFT;

	if (rd->flags & OFFSCRIPT_RING_RESET_RECLAIM) {
		/* Back to just attached: every cached page and mapping of the slot goes. */
		rd->pages_reset = bitmap_weight(s->dirty, nr);
		for_each_set_bit(p, s->dirty, nr) {
			struct ring_pstate *ps = xa_load(&t->pages, p);

			if (ps && ring_ps_table_changed(vm, t, ps, p)) {
				ring_zap_all(vm);
				break;
			}
		}
		ring_tmpl_clear(vm, t, true);
		bitmap_zero(s->dirty, nr);
		return 0;
	}
	for_each_set_bit(p, s->dirty, nr) {
		struct ring_pstate *ps = xa_load(&t->pages, p);

		if (ps && ps->wpage) {
			bool loaded_scratch = false;

			if (!full_zap && ps->pt_level && vm->guest_pml4_gpa) {
				r = ring_ps_zap_table(vm, t, ps, p, &full_zap, &loaded_scratch);
				if (r)
					break;
			}
			ring_ps_leaves(vm, ps, RING_PS_WRPROTECT);
			if (loaded_scratch)
				memcpy(page_address(ps->wpage), vm->pages, PAGE_SIZE);
			else
				r = ring_ps_restore(t, ps, p);
		} else if (!ps && ring_hva_private(s->uaddr + (p << PAGE_SHIFT))) {
			/* INVAL_RANGE dropped its pstate, not its private page: take it back, clean. */
			int err = 0;

			ps = ring_ps_get(vm, s, p, false, &err);
			r = ps ? ring_ps_wpage(vm, s, ps, p, false) : err;
			if (r && ps)
				ring_ps_free(vm, t, p, ps, false);
		}
		if (r)
			break;
		__clear_bit(p, s->dirty);
		if (!(++count & 255))
			cond_resched();
	}
	if (full_zap)
		ring_zap_all(vm);
	rd->pages_reset = count;
	return r;
}

static long ring_get_dirty_log(struct ring_vm *vm, const struct offscript_ring_dirty_log *dl)
{
	unsigned long nr, bytes, p;
	struct ring_slot *s;

	if (dl->slot >= OFFSCRIPT_RING_MAX_SLOTS || (dl->flags & ~OFFSCRIPT_RING_DIRTY_CLEAR))
		return -EINVAL;
	s = &vm->slots[dl->slot];
	if (!s->used || !s->dirty)
		return -EINVAL;
	nr = s->size >> PAGE_SHIFT;
	bytes = DIV_ROUND_UP(nr, 8);
	if (dl->bitmap_size < bytes)
		return -EINVAL;
	if (copy_to_user((void __user *)(unsigned long)dl->bitmap_userspace_addr, s->dirty, bytes))
		return -EFAULT;
	if (!(dl->flags & OFFSCRIPT_RING_DIRTY_CLEAR))
		return 0;
	if (s->tmpl) {
		for_each_set_bit(p, s->dirty, nr) {
			struct ring_pstate *ps = xa_load(&s->tmpl->pages, p);

			if (ps)
				ring_ps_leaves(vm, ps, RING_PS_WRPROTECT);
		}
	} else if (vm->guest_pml4_gpa) {
		/* Without a template every writable leaf is logged: drop them to log again. */
		ring_zap_all(vm);
	} else {
		ring_zap(vm, s->gpa, s->gpa + s->size);
	}
	bitmap_zero(s->dirty, nr);
	return 0;
}

/*
 * Mode B, sub-range INVAL_RANGE on a template slot page @p that was walked as
 * a guest page table: drop derived shadow leaves whose guest PTEs may differ
 * once @ps is evicted. For a clean template page (no wpage), compare ps->tpage
 * against the VMM's private page (if any) and zap only changed entry runs; for
 * an already-private page (wpage may have been overwritten in place), zap its
 * window (or set *@full_zap for PML4 / multi-site tables).
 */
static void ring_ps_inval_table(struct ring_vm *vm, struct ring_slot *s,
				struct ring_pstate *ps, unsigned long p,
				bool *full_zap)
{
	const u64 *old, *cur;
	unsigned int shift, limit, idx;
	u64 gva_base;
	int run_start = -1;

	if (!ps->pt_level || !vm->guest_pml4_gpa)
		return;
	if (ps->pt_multi || ps->pt_level > 4) {
		*full_zap = true;
		return;
	}
	shift = 12 + 9 * (ps->pt_level - 1);
	gva_base = (u64)ps->pt_base_2m << 21;
	limit = ps->pt_level == 4 ? 256 : 512;

	if (ps->wpage) {
		if (ps->pt_level == 4) {
			*full_zap = true;
			return;
		}
		if (gva_base < RING_USER_TOP)
			ring_zap(vm, gva_base,
				 min_t(u64, gva_base + ((u64)limit << shift), RING_USER_TOP));
		return;
	}
	if (!ps->tpage) {
		*full_zap = true;
		return;
	}
	if (!ring_hva_private(s->uaddr + (p << PAGE_SHIFT)))
		return;
	if (copy_from_user(vm->pages,
			   (const void __user *)(unsigned long)(s->uaddr + (p << PAGE_SHIFT)),
			   PAGE_SIZE)) {
		*full_zap = true;
		return;
	}
	old = (const u64 *)page_address(ps->tpage);
	cur = (const u64 *)vm->pages;
	for (idx = 0; idx < limit; idx++) {
		if (old[idx] != cur[idx]) {
			if (run_start < 0)
				run_start = idx;
		} else if (run_start >= 0) {
			u64 rs = gva_base + ((u64)run_start << shift);
			u64 re = min_t(u64, gva_base + ((u64)idx << shift), RING_USER_TOP);

			if (rs < RING_USER_TOP)
				ring_zap(vm, rs, re);
			run_start = -1;
		}
	}
	if (run_start >= 0) {
		u64 rs = gva_base + ((u64)run_start << shift);
		u64 re = min_t(u64, gva_base + ((u64)limit << shift), RING_USER_TOP);

		if (rs < RING_USER_TOP)
			ring_zap(vm, rs, re);
	}
}

/*
 * Drop shadow leaves in [start, end) and any template-slot pstates cached in
 * that GPA range. In mode B:
 *  - full range [0, RING_USER_TOP) zaps everything and clears all templates;
 *  - any overlap with a non-template used slot (no reverse map for potential
 *    non-identity high-GVA aliases) falls back to a full clear;
 *  - high mode-B GVAs overlap no slot GPAs and zap only [start, end), keeping
 *    PML4[0] (Slot 0 2 MiB leaves, Slots 1..3) and template pstates warm;
 *  - sub-ranges inside a template slot zap [start, end) and free only the
 *    overlapping pstates (ring_ps_free unmaps every alias via ring_ps_leaves).
 */
static void ring_inval(struct ring_vm *vm, u64 start, u64 end)
{
	bool full_zap = false;
	unsigned int i;

	if (start == 0 && end == RING_USER_TOP) {
		ring_zap(vm, 0, RING_USER_TOP);
		ring_tmpl_clear_all(vm);
		return;
	}
	if (vm->guest_pml4_gpa) {
		for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++) {
			struct ring_slot *s = &vm->slots[i];

			if (s->used && !s->tmpl && end > s->gpa && start < s->gpa + s->size) {
				ring_inval(vm, 0, RING_USER_TOP);
				return;
			}
		}
	}
	ring_zap(vm, start, end);
	for (i = 0; i < OFFSCRIPT_RING_MAX_SLOTS; i++) {
		struct ring_slot *s = &vm->slots[i];
		struct ring_pstate *ps;
		unsigned long p;

		if (!s->tmpl || end <= s->gpa || start >= s->gpa + s->size)
			continue;
		xa_for_each_range(&s->tmpl->pages, p, ps,
				  (max(start, s->gpa) - s->gpa) >> PAGE_SHIFT,
				  ((min(end, s->gpa + s->size) - s->gpa) >> PAGE_SHIFT) - 1) {
			if (!full_zap && vm->guest_pml4_gpa && ps->pt_level)
				ring_ps_inval_table(vm, s, ps, p, &full_zap);
			ring_ps_free(vm, s->tmpl, p, ps, true);
		}
	}
	if (full_zap)
		ring_zap_all(vm);
}

static long ring_ioctl(struct file *file, unsigned int cmd, unsigned long arg)
{
	struct ring_vm *vm = file->private_data;
	void __user *argp = (void __user *)arg;
	long r;

	if (cmd == OFFSCRIPT_RING_GET_API_VERSION)
		return OFFSCRIPT_RING_ABI_VERSION;
	if (current->mm != vm->mm)
		return -EPERM;
	if (mutex_lock_killable(&vm->lock))
		return -EINTR;

	switch (cmd) {
	case OFFSCRIPT_RING_SET_MEM_SLOT: {
		struct offscript_ring_mem_slot m;

		r = copy_from_user(&m, argp, sizeof(m)) ? -EFAULT : ring_set_slot(vm, &m);
		break;
	}
	case OFFSCRIPT_RING_SET_GUEST_PML4: {
		u64 gpa;

		r = -EFAULT;
		if (copy_from_user(&gpa, argp, sizeof(gpa)))
			break;
		r = -EINVAL;
		if (gpa & ~RING_ADDR_MASK)
			break;
		ring_zap_all(vm);
		vm->guest_pml4_gpa = gpa;
		r = 0;
		break;
	}
	case OFFSCRIPT_RING_INVAL_RANGE: {
		struct offscript_ring_inval_range ir;

		r = -EFAULT;
		if (copy_from_user(&ir, argp, sizeof(ir)))
			break;
		if (ir.size == ~0ULL)
			ring_inval(vm, 0, RING_USER_TOP);
		else if (ir.size && ring_user_addr(ir.guest_virt_addr))
			ring_inval(vm, ir.guest_virt_addr & PAGE_MASK,
				   ir.size > RING_USER_TOP ? RING_USER_TOP :
				   min_t(u64, PAGE_ALIGN(ir.guest_virt_addr + ir.size), RING_USER_TOP));
		r = 0;
		break;
	}
	case OFFSCRIPT_RING_SET_SLOT_TEMPLATE: {
		struct offscript_ring_slot_template st;

		r = copy_from_user(&st, argp, sizeof(st)) ? -EFAULT : ring_set_template(vm, &st);
		break;
	}
	case OFFSCRIPT_RING_RESET_DIRTY: {
		struct offscript_ring_reset_dirty rd;

		r = -EFAULT;
		if (copy_from_user(&rd, argp, sizeof(rd)))
			break;
		rd.pages_reset = 0;
		r = ring_reset_dirty(vm, &rd);
		if (copy_to_user(argp, &rd, sizeof(rd)))
			r = -EFAULT;
		break;
	}
	case OFFSCRIPT_RING_GET_DIRTY_LOG: {
		struct offscript_ring_dirty_log dl;

		r = copy_from_user(&dl, argp, sizeof(dl)) ? -EFAULT : ring_get_dirty_log(vm, &dl);
		break;
	}
	case OFFSCRIPT_RING_RUN: {
		struct offscript_ring_run run;

		r = -EFAULT;
		if (copy_from_user(&run, argp, sizeof(run)))
			break;
		r = ring_run(vm, &run);
		if (copy_to_user(argp, &run, sizeof(run)))
			r = -EFAULT;
		break;
	}
	case OFFSCRIPT_RING_RUN_MMAP:
		r = ring_run(vm, vm->run_page);
		break;
	default:
		r = -ENOTTY;
		break;
	}
	mutex_unlock(&vm->lock);
	return r;
}

static int ring_mmap(struct file *file, struct vm_area_struct *vma)
{
	struct ring_vm *vm = file->private_data;

	if (vma->vm_pgoff || vma->vm_end - vma->vm_start != PAGE_SIZE)
		return -EINVAL;
	if (vma->vm_flags & VM_EXEC)
		return -EPERM;
	vm_flags_set(vma, VM_DONTEXPAND | VM_DONTDUMP);
	return vm_insert_page(vma, vma->vm_start, virt_to_page(vm->run_page));
}

static const struct file_operations ring_fops = {
	.owner		= THIS_MODULE,
	.open		= ring_open,
	.release	= ring_release,
	.unlocked_ioctl	= ring_ioctl,
	.mmap		= ring_mmap,
	.llseek		= noop_llseek,
};

static struct miscdevice ring_misc = {
	.minor	= MISC_DYNAMIC_MINOR,
	.name	= "offscript-ring",
	.fops	= &ring_fops,
};

/* ------------------------------------------------------------------------ */
/* Module init/exit                                                          */

static void ring_free_global(void)
{
	unsigned int cpu;

	if (ring_khalf) {
		ring_khalf_free_level(ring_khalf, 4, 256, 511);
		free_page((unsigned long)ring_khalf);
		ring_khalf = NULL;
	}
	if (ring_ctxs) {
		for_each_possible_cpu(cpu)
			if (ring_ctxs[cpu])
				free_pages((unsigned long)ring_ctxs[cpu], RING_CTX_ORDER);
		kfree(ring_ctxs);
		ring_ctxs = NULL;
	}
	kmem_cache_destroy(ring_ps_cache);
	ring_ps_cache = NULL;
}

static int __init ring_init(void)
{
	const u64 kx = _PAGE_PRESENT | _PAGE_ACCESSED;
	const u64 krw = _PAGE_PRESENT | _PAGE_RW | _PAGE_ACCESSED | _PAGE_DIRTY |
			(_PAGE_NX & __supported_pte_mask);
	unsigned long va;
	unsigned int cpu, eax, ebx, ecx, edx;
	int r;

	BUILD_BUG_ON(sizeof(struct offscript_ring_mem_slot) != 32);
	BUILD_BUG_ON(sizeof(struct offscript_ring_inval_range) != 16);
	BUILD_BUG_ON(sizeof(struct offscript_ring_regs) != 160);
	BUILD_BUG_ON(sizeof(struct offscript_ring_fault_frame) != 192);
	BUILD_BUG_ON(sizeof(struct offscript_ring_run) != 240);
	BUILD_BUG_ON(sizeof(struct offscript_ring_slot_template) != 24);
	BUILD_BUG_ON(sizeof(struct offscript_ring_reset_dirty) != 16);
	BUILD_BUG_ON(sizeof(struct offscript_ring_dirty_log) != 24);
	BUILD_BUG_ON(OFFSCRIPT_RING_SET_SLOT_TEMPLATE != 0x4018af06);
	BUILD_BUG_ON(OFFSCRIPT_RING_RESET_DIRTY != 0xc010af07);
	BUILD_BUG_ON(OFFSCRIPT_RING_GET_DIRTY_LOG != 0xc018af08);
	BUILD_BUG_ON(sizeof(struct ring_pstate) != 48);	/* 85 per slab page */
	BUILD_BUG_ON(512 * sizeof(struct page *) != PAGE_SIZE);
	BUILD_BUG_ON(sizeof(struct ring_cpu_ctx) != RING_CTX_BYTES);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_rsp) != CTX_HOST_RSP);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_cr3) != CTX_HOST_CR3);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, tenant_cr3) != CTX_TENANT_CR3);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_gs_base) != CTX_HOST_GS_BASE);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_kgs_base) != CTX_HOST_KGS_BASE);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_fs_base) != CTX_HOST_FS_BASE);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_lstar) != CTX_HOST_LSTAR);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_gdtr) != CTX_HOST_GDTR);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_gdtr_rw) != CTX_HOST_GDTR_RW);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_idtr) != CTX_HOST_IDTR);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, ring_gdtr) != CTX_RING_GDTR);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, ring_idtr) != CTX_RING_IDTR);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_tss_type) != CTX_HOST_TSS_TYPE);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, ring_tss_type) != CTX_RING_TSS_TYPE);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, host_sel) != CTX_HOST_SEL);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, scratch) != CTX_SCRATCH);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, rsp0_top) != CTX_RSP0_TOP);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, pending_nmi) != CTX_PENDING_NMI);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, pending_mc) != CTX_PENDING_MC);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, exit_vector) != CTX_EXIT_VECTOR);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, exit_error) != CTX_EXIT_ERROR);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, exit_cr2) != CTX_EXIT_CR2);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, fatal_rip) != CTX_FATAL_RIP);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, fatal_rsp) != CTX_FATAL_RSP);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, entries) != CTX_ENTRIES);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, g) != CTX_GREGS);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, g.rip) != CTX_G_RIP);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, g.gs_base) != CTX_G_GS);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, gdt) != CTX_GDT);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, tss) != CTX_TSS);
	BUILD_BUG_ON(offsetof(struct ring_cpu_ctx, idt) != CTX_IDT);
	BUILD_BUG_ON(sizeof(struct desc_ptr) != 10);

	if (pgtable_l5_enabled()) {
		pr_err("5-level paging is not supported\n");
		return -ENODEV;
	}
	if (cpu_feature_enabled(X86_FEATURE_FRED)) {
		pr_err("FRED is not supported\n");
		return -ENODEV;
	}
	if (!cpu_feature_enabled(X86_FEATURE_FSGSBASE) || !boot_cpu_has(X86_FEATURE_XSAVE) ||
	    !boot_cpu_has(X86_FEATURE_OSXSAVE) || !(__supported_pte_mask & _PAGE_NX)) {
		pr_err("needs FSGSBASE, XSAVE and NX\n");
		return -ENODEV;
	}
	if (((unsigned long)ring_trampoline_start & ~PAGE_MASK) ||
	    ring_trampoline_end - ring_trampoline_start > 2 * PAGE_SIZE) {
		pr_err("bad trampoline layout %px..%px\n", ring_trampoline_start, ring_trampoline_end);
		return -EINVAL;
	}

	ring_xmask = xgetbv(XCR_XFEATURE_ENABLED_MASK) &
		     (XFEATURE_MASK_FPSSE | XFEATURE_MASK_YMM | XFEATURE_MASK_AVX512);
	cpuid_count(0xd, 0, &eax, &ebx, &ecx, &edx);
	ring_xsize = ebx;
	ring_xorder = get_order(max_t(unsigned int, ring_xsize, PAGE_SIZE));
	ring_xsaveopt = boot_cpu_has(X86_FEATURE_XSAVEOPT);
	ring_pcid = !!(__read_cr4() & X86_CR4_PCIDE);
	ring_ospke = cpu_feature_enabled(X86_FEATURE_OSPKE);
	ring_ushstk = cpu_feature_enabled(X86_FEATURE_USER_SHSTK);
	ring_sysenter = boot_cpu_has(X86_FEATURE_SEP) &&
			boot_cpu_data.x86_vendor != X86_VENDOR_AMD &&
			boot_cpu_data.x86_vendor != X86_VENDOR_HYGON;

	ring_ctxs = kcalloc(nr_cpu_ids, sizeof(*ring_ctxs), GFP_KERNEL);
	ring_khalf = ring_alloc_ktable();
	ring_ps_cache = kmem_cache_create("offscript_ring_pstate", sizeof(struct ring_pstate), 0,
					  SLAB_ACCOUNT, NULL);
	r = -ENOMEM;
	if (!ring_ctxs || !ring_khalf || !ring_ps_cache)
		goto fail;

	for (va = (unsigned long)ring_trampoline_start; va < (unsigned long)ring_trampoline_end;
	     va += PAGE_SIZE) {
		unsigned long pfn = vmalloc_to_pfn((void *)va);

		r = -EINVAL;
		if (!pfn || va < 0xffff800000000000UL)
			goto fail;
		r = ring_khalf_map(va, pfn, kx);
		if (r)
			goto fail;
	}
	for_each_possible_cpu(cpu) {
		struct page *p = alloc_pages_node(cpu_to_node(cpu), GFP_KERNEL | __GFP_ZERO,
						  RING_CTX_ORDER);
		unsigned long base;
		unsigned int i;

		r = -ENOMEM;
		if (!p)
			goto fail;
		base = (unsigned long)page_address(p);
		ring_ctxs[cpu] = (void *)base;
		r = -EINVAL;
		if (base & (RING_CTX_BYTES - 1))
			goto fail;
		for (i = 0; i < RING_CTX_PAGES; i++) {
			r = ring_khalf_map(base + i * PAGE_SIZE, page_to_pfn(p) + i, krw);
			if (r)
				goto fail;
		}
	}

	ring_misc.mode = devmode;
	r = misc_register(&ring_misc);
	if (r)
		goto fail;
	pr_info("ready: trampoline %u pages, xsave %u bytes mask %#llx, pcid=%d pke=%d ushstk=%d sysenter=%d umip=%d\n",
		(unsigned int)((ring_trampoline_end - ring_trampoline_start) >> PAGE_SHIFT),
		ring_xsize, ring_xmask, ring_pcid, ring_ospke, ring_ushstk, ring_sysenter,
		!!(__read_cr4() & X86_CR4_UMIP));
	return 0;
fail:
	ring_free_global();
	return r;
}

static void __exit ring_exit(void)
{
	misc_deregister(&ring_misc);
	ring_free_global();
	WARN(atomic64_read(&ring_pinned), "offscript_ring: %lld pages still pinned\n",
	     (long long)atomic64_read(&ring_pinned));
	WARN(atomic64_read(&ring_tables), "offscript_ring: %lld table pages leaked\n",
	     (long long)atomic64_read(&ring_tables));
	pr_info("unloaded: pinned=%lld tables=%lld\n", (long long)atomic64_read(&ring_pinned),
		(long long)atomic64_read(&ring_tables));
}

module_init(ring_init);
module_exit(ring_exit);
MODULE_LICENSE("GPL");
MODULE_DESCRIPTION("offscript CPL3 ring: run unikernel tenants under a per-VM CR3 without VMRUN");
