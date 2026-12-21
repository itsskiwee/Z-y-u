OUTPUT_FORMAT(elf32-i386)
ENTRY(_start)
SECTIONS
{
    . = 0x00001000;
    .text : { KEEP(*(.text._start)) *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) }
    .data : { *(.data .data.*) }
    .bss : { *(.bss .bss.*) *(COMMON) }
    __kernel_end = .;
    ASSERT(__kernel_end <= 0x00007c00, "tiny kernel overlaps the boot sector")
    /DISCARD/ : { *(.eh_frame .eh_frame_hdr .note.*) }
}
