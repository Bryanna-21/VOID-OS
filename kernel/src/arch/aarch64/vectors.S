/* Nebula Mobile AArch64 EL1 exception vectors and the switch to and from EL0.
 * SPDX-License-Identifier: Apache-2.0
 * Trap frame (288 bytes): x0..x30 @ i*8, sp_el0 @248, elr_el1 @256, spsr_el1 @264. */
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
