/* Nebula Mobile ARMv7-A exception vectors and the switch to and from user mode.
 * SPDX-License-Identifier: Apache-2.0
 * Trap frame (72 bytes): sp_usr, lr_usr, r0..r12, lr_svc, pc, cpsr. */
.syntax unified
.arch armv7-a
.arch_extension virt
.arm
.macro ENTRY kind, adjust
    sub     lr, lr, #\adjust
    srsdb   sp!, #0x13                  // push lr, spsr on the SVC stack
    cps     #0x13
    push    {r0-r12, lr}
    mov     r1, #\kind
    b       trap_common
.endm

.section .text.vectors, "ax"
.balign 32
.global nebula_vectors
nebula_vectors:
    b       .
    b       v_und
    b       v_svc
    b       v_pabt
    b       v_dabt
    b       .
    b       v_irq
    b       v_fiq
v_und:  ENTRY 1, 4
v_svc:  ENTRY 2, 0
v_pabt: ENTRY 3, 4
// A data abort first checks that the SVC stack still has room for a frame; otherwise
// pushing it would fault for ever. Stacks above 0xE0000000 occupy bit-14-set addresses.
v_dabt:
    cps     #0x13
    cmp     sp, #0xe0000000
    blo     8f
    sub     sp, sp, #96
    tst     sp, #0x4000
    add     sp, sp, #96
    bne     8f
    ldr     sp, =__boot_stack_top
    b       kernel_stack_overflow
8:  cps     #0x17
    ENTRY 4, 8
v_irq:  ENTRY 6, 4
v_fiq:  ENTRY 7, 4
trap_common:
    sub     sp, sp, #8
    stmia   sp, {sp, lr}^
    nop
    mov     r0, sp
    bic     sp, sp, #7                  // AAPCS alignment; r0 keeps the exact frame
    bl      trap_entry
    mov     sp, r0
    bl      kernel_unlock               // only now is the old thread's stack free
    clrex
    ldmia   sp, {sp, lr}^
    nop
    add     sp, sp, #8
    ldmia   sp!, {r0-r12, lr}
    rfeia   sp!
