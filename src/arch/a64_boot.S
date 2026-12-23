/* Nebula Mobile AArch64 entry + EL1 vectors. SPDX-License-Identifier: Apache-2.0
 * Trap frame (288 bytes): x0..x30 @ i*8, sp_el0 @248, elr_el1 @256, spsr_el1 @264. */
.section .text.boot, "ax"
.global _start
_start:
    /* Linux arm64 Image header: bootloaders and QEMU pass the DTB in x0 for this format. */
    b       primary_entry
    .long   0
    .quad   0x80000                     // text_offset from the 2 MiB-aligned RAM base
    .quad   __image_size                // includes BSS so the DTB is not placed over it
    .quad   0x2                         // little-endian, 4 KiB pages
    .quad   0
    .quad   0
    .quad   0
    .ascii  "ARM\x64"
    .long   0
primary_entry:
    msr     daifset, #0xf
    mov     x19, x0                     // DTB pointer from the loader
    mrs     x9, CurrentEL
    lsr     x9, x9, #2
    cmp     x9, #2
    b.eq    1f
    cmp     x9, #1
    b.eq    2f
    b       park
1:  // Drop EL2 -> EL1 (AArch64), leaving the generic timer reachable.
    mov     x9, #(1 << 31)
    msr     hcr_el2, x9
    mov     x9, #0x33ff
    msr     cptr_el2, x9
    msr     hstr_el2, xzr
    mrs     x9, cnthctl_el2
    orr     x9, x9, #3
    msr     cnthctl_el2, x9
    msr     cntvoff_el2, xzr
    mrs     x9, id_aa64pfr0_el1
    ubfx    x9, x9, #24, #4
    cbz     x9, 7f
    mrs     x9, S3_4_C12_C9_5           // ICC_SRE_EL2
    orr     x9, x9, #1                  // SRE
    orr     x9, x9, #8                  // Enable
    msr     S3_4_C12_C9_5, x9
    isb
7:
    ldr     x9, =0x30d00800             // SCTLR_EL1 RES1, MMU and caches off
    msr     sctlr_el1, x9
    mov     x9, #0x3c5                  // EL1h, DAIF masked
    msr     spsr_el2, x9
    adr     x9, 2f
    msr     elr_el2, x9
    eret
2:
    ldr     x9, =0x30d00800
    msr     sctlr_el1, x9
    msr     cpacr_el1, xzr              // FP/SIMD traps: the kernel is soft-float
    msr     cntkctl_el1, xzr            // no EL0 counter/timer access
    msr     tpidr_el0, xzr
    isb
    adrp    x9, __bss_start
    add     x9, x9, :lo12:__bss_start
    adrp    x10, __bss_end
    add     x10, x10, :lo12:__bss_end
3:  cmp     x9, x10
    b.hs    4f
    str     xzr, [x9], #8
    b       3b
4:  // Drop any stale cache lines over BSS (page tables live there) before caches go on.
    dsb     sy
    mrs     x11, ctr_el0
    ubfx    x11, x11, #16, #4
    mov     x12, #4
    lsl     x12, x12, x11
    adrp    x9, __bss_start
    add     x9, x9, :lo12:__bss_start
6:  dc      ivac, x9
    add     x9, x9, x12
    cmp     x9, x10
    b.lo    6b
    dsb     sy
    adrp    x9, __boot_stack_top
    add     x9, x9, :lo12:__boot_stack_top
    mov     sp, x9
    adrp    x9, nebula_vectors
    add     x9, x9, :lo12:nebula_vectors
    msr     vbar_el1, x9
    isb
    mov     x0, x19
    bl      kmain
park:
    msr     daifset, #0xf
5:  wfe
    b       5b
.ltorg

// Kernel synchronous faults first check that the frame still fits on the stack. Guarded
// stacks have address bit 37 set and occupy the upper 16 KiB (bit 14) of their slot.
.macro VENTRY_EL1_SYNC
    .balign 128
    sub     sp, sp, #288
    msr     tpidrro_el0, x0
    mov     x0, sp
    tbz     x0, #37, 8f
    tbnz    x0, #14, 8f
    b       stack_overflow
8:  mrs     x0, tpidrro_el0
    stp     x0, x1, [sp, #0]
    mov     x0, #4
    b       trap_common
.endm

.macro VENTRY n
    .balign 128
    sub     sp, sp, #288
    stp     x0, x1, [sp, #0]
    mov     x0, #\n
    b       trap_common
.endm

.section .text.vectors, "ax"
.balign 2048
.global nebula_vectors
nebula_vectors:
    VENTRY 0
    VENTRY 1
    VENTRY 2
    VENTRY 3
    VENTRY_EL1_SYNC
    VENTRY 5
    VENTRY 6
    VENTRY 7
    VENTRY 8
    VENTRY 9
    VENTRY 10
    VENTRY 11
    VENTRY 12
    VENTRY 13
    VENTRY 14
    VENTRY 15

.balign 128
trap_common:
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    str     x30, [sp, #240]
    mrs     x21, sp_el0
    str     x21, [sp, #248]
    mrs     x21, elr_el1
    mrs     x22, spsr_el1
    stp     x21, x22, [sp, #256]
    mov     x1, x0                      // slot number
    mov     x0, sp                      // frame pointer
    bl      trap_entry                  // returns frame pointer to resume
    mov     sp, x0
    bl      kernel_unlock               // only now is the old thread's stack free
    ldp     x21, x22, [sp, #256]
    msr     elr_el1, x21
    msr     spsr_el1, x22
    ldr     x21, [sp, #248]
    msr     sp_el0, x21
    ldp     x0, x1, [sp, #0]
    ldp     x2, x3, [sp, #16]
    ldp     x4, x5, [sp, #32]
    ldp     x6, x7, [sp, #48]
    ldp     x8, x9, [sp, #64]
    ldp     x10, x11, [sp, #80]
    ldp     x12, x13, [sp, #96]
    ldp     x14, x15, [sp, #112]
    ldp     x16, x17, [sp, #128]
    ldp     x18, x19, [sp, #144]
    ldp     x20, x21, [sp, #160]
    ldp     x22, x23, [sp, #176]
    ldp     x24, x25, [sp, #192]
    ldp     x26, x27, [sp, #208]
    ldp     x28, x29, [sp, #224]
    ldr     x30, [sp, #240]
    add     sp, sp, #288
    eret

stack_overflow:
    adrp    x0, __boot_stack_top
    add     x0, x0, :lo12:__boot_stack_top
    mov     sp, x0
    bl      kernel_stack_overflow

// PSCI CPU_ON target: MMU and caches off, x0 = logical CPU index. Nothing is loaded from
// memory except SECONDARY_MMU, which the boot CPU cleaned to the point of coherency.
.section .text.secondary, "ax"
.global secondary_entry
secondary_entry:
    msr     daifset, #0xf
    mov     x19, x0
    mrs     x9, CurrentEL
    lsr     x9, x9, #2
    cmp     x9, #2
    b.ne    2f
    mov     x9, #(1 << 31)
    msr     hcr_el2, x9
    mov     x9, #0x33ff
    msr     cptr_el2, x9
    msr     hstr_el2, xzr
    mrs     x9, cnthctl_el2
    orr     x9, x9, #3
    msr     cnthctl_el2, x9
    msr     cntvoff_el2, xzr
    mrs     x9, id_aa64pfr0_el1
    ubfx    x9, x9, #24, #4
    cbz     x9, 1f
    mrs     x9, S3_4_C12_C9_5
    orr     x9, x9, #1                  // SRE
    orr     x9, x9, #8                  // Enable
    msr     S3_4_C12_C9_5, x9
1:  ldr     x9, =0x30d00800
    msr     sctlr_el1, x9
    mov     x9, #0x3c5
    msr     spsr_el2, x9
    adr     x9, 2f
    msr     elr_el2, x9
    eret
2:  ldr     x9, =0x30d00800
    msr     sctlr_el1, x9
    msr     cpacr_el1, xzr
    msr     cntkctl_el1, xzr
    msr     tpidr_el0, xzr
    adrp    x9, nebula_vectors
    add     x9, x9, :lo12:nebula_vectors
    msr     vbar_el1, x9
    adrp    x9, SECONDARY_MMU
    add     x9, x9, :lo12:SECONDARY_MMU
    ldp     x10, x11, [x9]
    ldp     x12, x13, [x9, #16]
    msr     mair_el1, x10
    msr     tcr_el1, x11
    msr     ttbr0_el1, x12
    isb
    tlbi    vmalle1
    ic      iallu
    dsb     nsh
    isb
    mrs     x9, sctlr_el1
    orr     x9, x9, x13
    msr     sctlr_el1, x9
    isb
    adrp    x9, SECONDARY_STACKS
    add     x9, x9, :lo12:SECONDARY_STACKS
    add     x10, x19, #1
    add     x9, x9, x10, lsl #14
    mov     sp, x9
    mov     x0, x19
    bl      ksecondary
3:  wfe
    b       3b
.ltorg

.section .bss.boot_stack, "aw", %nobits
.balign 4096
.skip 32768
.global __boot_stack_top
__boot_stack_top:
