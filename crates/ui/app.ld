OUTPUT_FORMAT(elf32-i386)
ENTRY(_start)
PHDRS { text PT_LOAD FLAGS(5); data PT_LOAD FLAGS(6); }
SECTIONS {
    . = 0x400000;
    .text : { KEEP(*(.text._start)) *(.text .text.*) } :text
    .rodata : { *(.rodata .rodata.*) } :text
    ASSERT(. <= 0x500000, "application text exceeds 1 MiB")
    . = 0x500000;
    .data : { *(.data .data.*) *(.got .got.*) } :data
    .bss : { *(.bss .bss.*) *(COMMON) } :data
    ASSERT(. <= 0x700000, "application data exceeds 2 MiB")
    /DISCARD/ : { *(.eh_frame* .note.* .comment) }
}
