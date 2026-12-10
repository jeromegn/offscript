ENTRY(_unikernel_start64)

PHDRS
{
    /* Slot 0 (0x0020_0000): Read + Execute, mapped KVM_MEM_READONLY and shared across all VMs. */
    ro PT_LOAD FLAGS(5);
    /* Slot 3 (0x4020_0000): Read + Write (NX in guest PTEs), per-VM private CoW RAM. */
    rw PT_LOAD FLAGS(6);
}

SECTIONS
{
    . = 0x00200000;

    .text ALIGN(4096) : {
        *(.text.boot .text.boot.*)
        *(.text .text.*)
    } :ro

    .rodata ALIGN(4096) : {
        *(.rodata .rodata.*)
    } :ro

    .eh_frame_hdr ALIGN(8) : {
        *(.eh_frame_hdr .eh_frame_hdr.*)
    } :ro

    .eh_frame ALIGN(8) : {
        *(.eh_frame .eh_frame.*)
    } :ro

    . = 0x40200000;

    .data ALIGN(4096) : {
        *(.data .data.*)
        *(.got .got.*)
    } :rw

    .bss ALIGN(4096) (NOLOAD) : {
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
