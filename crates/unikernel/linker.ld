ENTRY(_unikernel_start64)

PHDRS
{
    /* Slot 0 (0x0020_0000): Read + Execute, mapped KVM_MEM_READONLY and shared across all VMs. */
    ro PT_LOAD FLAGS(5);
    /* Slot 3 (0x4020_0000): Read + Write (NX in guest PTEs), per-VM private CoW RAM. */
    rw PT_LOAD FLAGS(6);
    /* Xen PVH `XEN_ELFNOTE_PHYS32_ENTRY` (`qemu -kernel`); ignored by unikernel-vmm. */
    note PT_NOTE FLAGS(4);
}

SECTIONS
{
    . = 0x00200000;

    .text ALIGN(4096) : {
        /* Start of the RO segment: the UEFI stub finds its PE copy from here. */
        __unikernel_ro_start = .;
        /* Multiboot2 header within the first 32 KiB of the file (bare_metal.rs). */
        KEEP(*(.text.mb2_header))
        *(.text.boot .text.boot.*)
        KEEP(*(.text.bm_efi_main))
        *(.text .text.*)
        /* Cold CPL3 ring-backend entry points (`src/ring.rs`) last, so they
           do not shift the hot kernel/Wasmtime text before them. */
        *(.ring_text .ring_text.*)
    } :ro

    .rodata ALIGN(4096) : {
        *(.rodata .rodata.*)
        /* Static ET_EXEC has 0 runtime relocations: vtables, Location tables,
           TLS root tables and GOT entries are immutable link-time constants.
           Keeping them in shared read-only Slot 0 avoids per-VM Slot 3 .data
           read-fault dirty logging and CoW duplication. */
        *(.data.rel.ro .data.rel.ro.*)
        *(.got .got.*)
    } :ro

    .note.Xen ALIGN(4) : {
        KEEP(*(.note.Xen))
    } :ro :note

    .eh_frame_hdr ALIGN(8) : {
        *(.eh_frame_hdr .eh_frame_hdr.*)
    } :ro

    .eh_frame ALIGN(8) : {
        *(.eh_frame .eh_frame.*)
    } :ro

    __unikernel_ro_end = .;

    . = 0x40200000;

    .data ALIGN(4096) : {
        /* Library CGUs first (thin-LTO inputs `<crate>.rcgu.o.<n>.rcgu.o`), then the
           kernel crate: kernel-only changes (e.g. bare-metal boot constants) no
           longer shift the KVM-hot wasmtime/alloc/core .data across page
           boundaries, which read-faults count as dirty Slot 3 pages. Without
           thin LTO the pattern matches nothing and the order is unchanged. */
        *.rcgu.o.*.rcgu.o(.data .data.*)
        *(.data .data.*)
    } :rw

    .bss ALIGN(4096) (NOLOAD) : {
        __unikernel_bss_start = .;
        /* Bare-metal boot page tables/stack/state (never touched under KVM):
           first and page-padded so every KVM-hot .bss object keeps its page
           offset. */
        *(.bss.bm_boot)
        . = ALIGN(4096);
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(4096);
        __unikernel_bss_end = .;
    } :rw

    /DISCARD/ : {
        *(.comment)
        *(.note.GNU-stack)
    }
}
