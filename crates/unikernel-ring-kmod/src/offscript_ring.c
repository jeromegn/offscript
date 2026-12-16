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

static const struct kernel_param_ops ring_pinned_ops = { .get = ring_param_get_pinned };
static const struct kernel_param_ops ring_tables_ops = { .get = ring_param_get_tables };
static const struct kernel_param_ops ring_vms_ops = { .get = ring_param_get_vms };
module_param_cb(pinned_pages, &ring_pinned_ops, NULL, 0444);
MODULE_PARM_DESC(pinned_pages, "Tenant pages currently pinned by all VMs");
module_param_cb(table_pages, &ring_tables_ops, NULL, 0444);
MODULE_PARM_DESC(table_pages, "Shadow page-table pages currently allocated by all VMs");
module_param_cb(vms, &ring_vms_ops, NULL, 0444);
MODULE_PARM_DESC(vms, "Open VMs");

static bool thp = true;
module_param(thp, bool, 0644);
MODULE_PARM_DESC(thp, "Install 2 MiB leaves for THP-backed 2 MiB windows");

static ushort devmode = 0600;
module_param(devmode, ushort, 0444);
MODULE_PARM_DESC(devmode, "Mode of /dev/offscript-ring (default 0600)");

/* ------------------------------------------------------------------------ */
/* VM                                                                        */

struct ring_slot {
	u64 gpa;
	u64 size;
	u64 uaddr;
	u32 flags;
	bool used;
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
	long nr_pinned;			/* pages pinned by this VM's leaves */
	long nr_tables;			/* shadow table pages incl. the PML4 */
	long max_pinned;
	long max_tables;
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

static void ring_unpin_range(struct ring_vm *vm, unsigned long pfn, unsigned long n, u64 leaf)
{
	bool dirty = (leaf & (_PAGE_RW | _PAGE_DIRTY)) == (_PAGE_RW | _PAGE_DIRTY);

	unpin_user_page_range_dirty_lock(pfn_to_page(pfn), n, dirty);
	ring_account_pins(vm, -(long)n);
}

/*
 * Drop every tenant leaf of [start, end) below @table (a @level table that
 * covers [base, base + span*512)). 2 MiB leaves are dropped whole even when
 * only partially covered; child tables covered entirely are freed.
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
		if (level == 1) {
			ring_unpin_range(vm, ring_entry_pfn(e, RING_ADDR_MASK), 1, e);
			table[i] = 0;
			continue;
		}
		if (level == 2 && (e & _PAGE_PSE)) {
			ring_unpin_range(vm, ring_entry_pfn(e, RING_ADDR_MASK_2M), 512, e);
			table[i] = 0;
			continue;
		}
		if (start <= eb && end >= ee) {
			ring_zap_level(vm, ring_entry_va(e), level - 1, eb, eb, ee);
			ring_free_table(vm, ring_entry_va(e));
			table[i] = 0;
		} else {
			ring_zap_level(vm, ring_entry_va(e), level - 1, eb,
				       max(start, eb), min(end, ee));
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
 * table of that level. A leaf found on the way (2 MiB) is dropped.
 */
static u64 *ring_shadow_table(struct ring_vm *vm, u64 gva, int level)
{
	u64 *table = vm->pml4;
	int l;

	for (l = 4; l > level; l--) {
		unsigned int idx = (gva >> (12 + 9 * (l - 1))) & 511;
		u64 e = table[idx];

		if ((e & _PAGE_PRESENT) && l == 2 && (e & _PAGE_PSE)) {
			ring_unpin_range(vm, ring_entry_pfn(e, RING_ADDR_MASK_2M), 512, e);
			table[idx] = 0;
			e = 0;
		}
		if (!(e & _PAGE_PRESENT)) {
			u64 *child = ring_alloc_table(vm);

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

static int ring_read_gpa_u64(struct ring_vm *vm, u64 gpa, u64 *val)
{
	struct ring_slot *s;
	u64 __user *p;

	if (gpa & 7)
		return -EFAULT;
	s = ring_slot_for(vm, gpa, 8);
	if (!s)
		return -EFAULT;
	p = (u64 __user *)(unsigned long)(s->uaddr + (gpa - s->gpa));
	return get_user(*val, p) ? -EFAULT : 0;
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
 * outside the slots fail closed. Returns -ENOENT for not present.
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

		if (ring_read_gpa_u64(vm, table + ((gva >> shift) & 511) * 8, &e))
			return -EFAULT;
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
		void __user *p;

		if (ring_walk(vm, gva, &x))
			return -EFAULT;
		s = ring_xlate_slot(vm, &x);
		if (!s || (to_guest && !x.write))
			return -EFAULT;
		p = (void __user *)(unsigned long)(s->uaddr + (x.gpa - s->gpa));
		if (to_guest ? copy_to_user(p, buf, chunk) : copy_from_user(buf, p, chunk))
			return -EFAULT;
		buf += chunk;
		gva += chunk;
		len -= chunk;
	}
	return 0;
}

/*
 * Install the shadow leaf for @gva.
 *
 * Writable translations are pinned with FOLL_WRITE on first touch, read or
 * write: CoW breaks once and the VMM and the tenant share that private page
 * from then on, so VMM writes are visible without INVAL_RANGE and the first
 * tenant write costs no second fault. Read-only translations are pinned
 * without FOLL_WRITE; for those Linux itself unshares pages of MAP_PRIVATE
 * mappings (R/O FOLL_LONGTERM pins must stay coherent), while MAP_SHARED
 * page cache stays shared between VMs. Either way only remapping slot memory
 * (munmap, MAP_FIXED, MADV_DONTNEED/REMOVE) needs INVAL_RANGE.
 */
static int ring_install(struct ring_vm *vm, struct offscript_ring_run *run, u64 gva,
			struct ring_xlate *x, struct ring_slot *s)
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
	if (vm->nr_pinned + 512 > vm->max_pinned || vm->nr_tables + 4 > vm->max_tables)
		ring_zap(vm, 0, RING_USER_TOP);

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
						ring_unpin_range(vm, ring_entry_pfn(e, RING_ADDR_MASK_2M), 512, e);
					} else {
						ring_zap_level(vm, ring_entry_va(e), 1, gva2, gva2, gva2 + SZ_2M);
						ring_free_table(vm, ring_entry_va(e));
					}
				}
				table[idx] = ring_pa_entry(PFN_PHYS(base_pfn)) | flags | _PAGE_PSE;
				unpin_user_page(page);
				ring_account_pins(vm, -1);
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
		ring_unpin_range(vm, ring_entry_pfn(table[n], RING_ADDR_MASK), 1, table[n]);
	table[n] = ring_pa_entry(page_to_phys(page)) | flags;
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
	return ring_install(vm, run, gva, &x, s);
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

static bool ring_user_addr(u64 a)
{
	return a < RING_USER_TOP;
}

/*
 * One CPL3 excursion. IRQs are off from before the descriptor tables change
 * until the host has consumed whatever event ended the excursion.
 */
static int ring_enter_once(struct ring_vm *vm, struct offscript_ring_run *run,
			   struct offscript_ring_regs *regs, u64 host_fs, u64 host_kgs,
			   struct ring_exit *ex)
{
	struct ring_cpu_ctx *ctx;
	unsigned long vec;
	unsigned int cpu;
	u32 host_pkru = 0;
	u64 ucet = 0;

	local_irq_disable();
	cpu = smp_processor_id();
	ctx = ring_ctxs[cpu];
	if (unlikely(!ctx->initialized) && ring_ctx_init_this_cpu(ctx, cpu)) {
		local_irq_enable();
		return -ENODEV;
	}

	ctx->g = *regs;
	ctx->g.rflags = (regs->rflags & RING_RFLAGS_USER) | X86_EFLAGS_IF | X86_EFLAGS_FIXED;
	ctx->tenant_cr3 = vm->cr3;
	ctx->host_cr3 = __read_cr3() | (ring_pcid ? CR3_NOFLUSH : 0);
	ctx->host_gs_base = rdgsbase();
	ctx->host_kgs_base = host_kgs;
	ctx->host_fs_base = host_fs;

	/* Tenant FPU state is private to the VM; IRQs off keeps it ours. */
	kernel_fpu_begin_mask(0);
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
	ring_xrstor(vm->xsave);

	vec = ring_enter(ctx);

	/*
	 * Put the VMM's U_CET back now rather than leaving it to the
	 * TIF_NEED_FPU_LOAD XRSTORS on the way to userspace.
	 */
	if (ucet)
		wrmsrq(MSR_IA32_U_CET, ucet);
	ring_xsave(vm->xsave);
	if (ring_sysenter)
		wrmsrq(MSR_IA32_SYSENTER_CS, ctx->host_sysenter_cs);
	if (ring_ospke) {
		vm->pkru = rdpkru();
		if (vm->pkru != host_pkru)
			wrpkru(host_pkru);
	}
	kernel_fpu_end();

	*regs = ctx->g;
	ex->vector = vec;
	ex->error = ctx->exit_error;
	ex->cr2 = ctx->exit_cr2;

	if (cpu_feature_enabled(X86_FEATURE_IBPB_EXIT_TO_USER))
		this_cpu_write(x86_ibpb_exit_to_user, true);

	if (unlikely(vec & RING_VEC_FATAL))
		pr_err("cpu %u: ring-0 fault vector %lu err %#llx rip %#llx cs %#llx rflags %#llx rsp %#llx cr2 %#llx\n",
		       cpu, vec & 0xff, ctx->exit_error, ctx->fatal_rip, ctx->fatal_cs,
		       ctx->fatal_rflags, ctx->fatal_rsp, ctx->exit_cr2);

	/* Replay NMI and #MC into Linux's IDT as if they hit IRQs-off kernel code. */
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
	return 0;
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

/* Vector a fault to the CPL3 handler, or exit to the VMM. */
static int ring_deliver(struct ring_vm *vm, struct offscript_ring_run *run,
			struct offscript_ring_regs *regs, u64 *handler,
			u32 vector, u64 err, u64 cr2)
{
	struct offscript_ring_fault_frame frame;
	u64 fva;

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
	if (ring_copy_gva(vm, fva, &frame, sizeof(frame), true))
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

		if (ring_user_addr(start) && pages)
			ring_zap(vm, start, end);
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

		if (ring_copy_gva(vm, regs->rdi, &frame, sizeof(frame), false))
			return ring_exit_fault(run, regs->rdi, X86_PF_USER);
		if (!ring_regs_ok(&frame.regs))
			return ring_exit_exception(run, X86_TRAP_GP, 0);
		if (sync && ring_user_addr(sync)) {
			ring_zap(vm, sync & PAGE_MASK, (sync & PAGE_MASK) + PAGE_SIZE);
			if (!ring_resolve(vm, run, sync & PAGE_MASK, false, false))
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

	if (!err && !ring_copy_gva(vm, regs->rip, insn, 1, false)) {
		if (insn[0] == 0xef) {			/* out %eax, (%dx) */
			regs->rip += 1;
			run->exit_reason = OFFSCRIPT_RING_EXIT_HYPERCALL;
			run->hypercall_port = (u16)regs->rdx;
			run->hypercall_arg = (u32)regs->rax;
			return RING_EXIT;
		}
		if (insn[0] == 0xf4) {			/* hlt */
			regs->rip += 1;
			run->exit_reason = OFFSCRIPT_RING_EXIT_HLT;
			return RING_EXIT;
		}
		if (insn[0] == 0xfa && !ring_copy_gva(vm, regs->rip + 1, &insn[1], 1, false) &&
		    insn[1] == 0xf4) {			/* cli; hlt */
			regs->rip += 2;
			run->exit_reason = OFFSCRIPT_RING_EXIT_HLT;
			return RING_EXIT;
		}
	}
	return ring_deliver(vm, run, regs, handler, X86_TRAP_GP, err, 0);
}

static long ring_run(struct ring_vm *vm, struct offscript_ring_run *run)
{
	struct offscript_ring_regs regs;
	struct ring_exit ex;
	u64 handler, host_fs, host_kgs, last_pf = ~0ULL;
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
	host_fs = rdfsbase();
	rdmsrq(MSR_KERNEL_GS_BASE, host_kgs);

	for (;;) {
		int r;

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

		r = ring_enter_once(vm, run, &regs, host_fs, host_kgs, &ex);
		if (r) {
			ret = r;
			break;
		}

		if (unlikely(ex.vector & RING_VEC_FATAL) || ex.vector == X86_TRAP_DF) {
			WARN_ONCE(1, "offscript_ring: trampoline fault, VM killed\n");
			vm->dead = true;
			ret = -EIO;
			break;
		}

		r = RING_CONTINUE;
		switch (ex.vector) {
		case RING_VEC_SYSCALL:
			r = ring_syscall(vm, run, &regs, &handler);
			break;
		case X86_TRAP_PF:
			if (WARN_ON_ONCE(ex.error & X86_PF_RSVD)) {
				vm->dead = true;
				ret = -EIO;
				goto out;
			}
			if (ex.cr2 == last_pf && ++same_pf > RING_MAX_SAME_FAULTS) {
				r = ring_exit_fault(run, ex.cr2, ex.error);
				break;
			}
			if (ex.cr2 != last_pf) {
				last_pf = ex.cr2;
				same_pf = 0;
			}
			if (!ring_resolve(vm, run, ex.cr2, ex.error & X86_PF_WRITE,
					  ex.error & X86_PF_INSTR)) {
				run->hw_pf_resolved++;
				break;
			}
			r = ring_deliver(vm, run, &regs, &handler, X86_TRAP_PF, ex.error, ex.cr2);
			break;
		case X86_TRAP_GP:
			r = ring_gp(vm, run, &regs, &handler, ex.error);
			break;
		case X86_TRAP_DE:
		case X86_TRAP_UD:
			r = ring_deliver(vm, run, &regs, &handler, ex.vector, ex.error, 0);
			break;
		case X86_TRAP_NMI:
		case X86_TRAP_MC:
		case RING_VEC_ABORT:
			break;
		default:
			if (ex.vector < FIRST_EXTERNAL_VECTOR)
				r = ring_exit_exception(run, ex.vector, ex.error);
			break;
		}
		if (r == RING_EXIT)
			break;
		if (ex.vector != X86_TRAP_PF) {
			last_pf = ~0ULL;
			same_pf = 0;
		}
	}
out:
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

	ring_zap(vm, 0, RING_USER_TOP);
	ring_free_table(vm, vm->pml4);
	free_page((unsigned long)vm->run_page);
	free_pages((unsigned long)vm->xsave, ring_xorder);
	kvfree(vm->pages);
	mmdrop(vm->mm);
	kfree(vm);
	atomic_dec(&ring_vms);
	return 0;
}

static long ring_set_slot(struct ring_vm *vm, const struct offscript_ring_mem_slot *m)
{
	unsigned long slot_pages;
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
	}
	/* Any slot change drops every shadow leaf: refaults rebuild them. */
	ring_zap(vm, 0, RING_USER_TOP);
	vm->slots[m->slot].used = m->memory_size != 0;
	vm->slots[m->slot].gpa = m->guest_phys_addr;
	vm->slots[m->slot].size = m->memory_size;
	vm->slots[m->slot].uaddr = m->userspace_addr;
	vm->slots[m->slot].flags = m->flags;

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
		ring_zap(vm, 0, RING_USER_TOP);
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
			ring_zap(vm, 0, RING_USER_TOP);
		else if (ir.size && ring_user_addr(ir.guest_virt_addr))
			ring_zap(vm, ir.guest_virt_addr & PAGE_MASK,
				 ir.size > RING_USER_TOP ? RING_USER_TOP :
				 PAGE_ALIGN(ir.guest_virt_addr + ir.size));
		r = 0;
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
	r = -ENOMEM;
	if (!ring_ctxs || !ring_khalf)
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
