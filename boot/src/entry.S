// Nebula Boot entry and hand-over code for both processors. main.rs defines NEBULA_A64
// as 1 or 0 ahead of this file, and the assembler drops the other half.
//
// _start: image header, mask interrupts, move to the linked address, clear .bss, set the
// stack, call loader_main(device tree).
// handoff(entry, device tree): make the copied kernel visible to instruction fetch and
// jump to it the way the Linux boot protocol expects.

.if NEBULA_A64

.section .text.boot, "ax"
.global _start
_start:
    b       1f
    .long   0
    .quad   0x80000
    .quad   __image_size
    .quad   0x2
    .quad   0, 0, 0
    .ascii  "ARM\x64"
    .long   0
1:  msr     daifset, #0xf
    mov     x19, x0                 // device tree
    adr     x1, _start              // where we are
    ldr     x2, =_start             // where we were linked
    cmp     x1, x2
    b.eq    3f
    ldr     x3, =__load_end
    mov     x4, x2
2:  ldr     x5, [x1], #8
    str     x5, [x4], #8
    cmp     x4, x3
    b.lo    2b
    dsb     sy
    ic      iallu
    dsb     sy
    isb
    ldr     x1, =3f
    br      x1
3:  ldr     x1, =__bss_start
    ldr     x2, =__bss_end
4:  cmp     x1, x2
    b.hs    5f
    str     xzr, [x1], #8
    b       4b
5:  ldr     x1, =__stack_top
    mov     sp, x1
    mov     x0, x19
    bl      loader_main
6:  wfe
    b       6b
.ltorg

.section .text.handoff, "ax"
.global handoff
handoff:                            // x0 = entry, x1 = device tree
    dsb     sy
    ic      iallu
    dsb     sy
    isb
    mov     x9, x0
    mov     x0, x1
    mov     x1, xzr
    mov     x2, xzr
    mov     x3, xzr
    br      x9

.else

.syntax unified
.arm
.section .text.boot, "ax"
.global _start
_start:
    .rept 8
    mov     r0, r0
    .endr
    b       1f
    .word   0x016f2818
    .word   0
    .word   __image_size
    .word   0x04030201
1:  cpsid   aif
    mov     r8, r2                  // device tree
    adr     r1, _start
    ldr     r2, =_start
    cmp     r1, r2
    beq     3f
    ldr     r3, =__load_end
    mov     r4, r2
2:  ldr     r5, [r1], #4
    str     r5, [r4], #4
    cmp     r4, r3
    blo     2b
    dsb
    mov     r0, #0
    mcr     p15, 0, r0, c7, c5, 0
    dsb
    isb
    ldr     r1, =3f
    bx      r1
3:  ldr     r1, =__bss_start
    ldr     r2, =__bss_end
    mov     r0, #0
4:  cmp     r1, r2
    strlo   r0, [r1], #4
    blo     4b
    ldr     sp, =__stack_top
    mov     r0, r8
    bl      loader_main
5:  wfe
    b       5b
.ltorg

.section .text.handoff, "ax"
.global handoff
handoff:                            // r0 = entry, r1 = device tree
    dsb
    mov     r3, #0
    mcr     p15, 0, r3, c7, c5, 0
    dsb
    isb
    mov     r12, r0
    mov     r2, r1
    mov     r0, #0
    mvn     r1, #0
    bx      r12

.endif
