/* Nebula Mobile: ARMv7-A, QEMU virt. RAM 0x4000_0000, raw zImage loaded at +64K. */
ENTRY(_start)
SECTIONS
{
    . = 0x40010000;
    __kernel_start = .;
    .text : ALIGN(4096) {
        __text_start = .;
        KEEP(*(.text.boot))
        KEEP(*(.text.vectors))
        *(.text .text.*)
        . = ALIGN(4096);
        __text_end = .;
    }
    .rodata : ALIGN(4096) {
        __rodata_start = .;
        *(.rodata .rodata.*)
        . = ALIGN(4096);
        __rodata_end = .;
    }
    .ARM.exidx : { *(.ARM.exidx*) }
    .data : ALIGN(4096) { *(.data .data.*) . = ALIGN(4096); }
    .bss (NOLOAD) : ALIGN(16384) {
        __bss_start = .;
        *(.bss .bss.* COMMON)
        . = ALIGN(4096);
        __bss_end = .;
    }
    __kernel_end = .;
    __image_size = __kernel_end - __kernel_start;
    ASSERT(__kernel_end <= 0x40100000, "image must fit in the first 1 MiB of RAM")
    /DISCARD/ : { *(.eh_frame*) *(.comment) *(.note*) }
}
