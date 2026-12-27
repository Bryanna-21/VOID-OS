/* Nebula Boot, both processors. Linked at 256 MiB into RAM; the entry code moves itself
 * there from wherever it was loaded, leaving the kernel's load address free. */
ENTRY(_start)
SECTIONS
{
    . = 0x50000000;
    __start = .;
    .text : { KEEP(*(.text.boot)) *(.text .text.*) }
    .rodata : ALIGN(16) { *(.rodata .rodata.*) }
    .data : ALIGN(16) { *(.data .data.*) . = ALIGN(16); }
    __load_end = .;
    .bss (NOLOAD) : ALIGN(16) { __bss_start = .; *(.bss .bss.* COMMON) . = ALIGN(16); __bss_end = .; }
    .stack (NOLOAD) : ALIGN(16) { . += 64K; __stack_top = .; }
    __image_size = . - __start;
    /DISCARD/ : { *(.ARM.exidx*) *(.eh_frame*) *(.comment) *(.note*) }
}
