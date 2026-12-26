// The few steps Rust cannot say. Every function carries .cfi lines, so that an exception or a backtrace gets through.

    .text

// Called from the middle of converted code, which has only told the compiler about x16, x17 and x30: everything else
// comes back as it was.
.macro KEEPS_REGISTERS name, does
    .globl  \name
    .p2align 2
\name:
    .cfi_startproc
    stp     x29, x30, [sp, #-16]!
    .cfi_def_cfa_offset 16
    .cfi_offset w30, -8
    .cfi_offset w29, -16
    mov     x29, sp
    .cfi_def_cfa w29, 16
    sub     sp, sp, #656
    stp     x0, x1, [sp]
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    mrs     x0, nzcv
    str     x0, [sp, #128]
    add     x1, sp, #144
    stp     q0, q1, [x1]
    stp     q2, q3, [x1, #32]
    stp     q4, q5, [x1, #64]
    stp     q6, q7, [x1, #96]
    stp     q8, q9, [x1, #128]
    stp     q10, q11, [x1, #160]
    stp     q12, q13, [x1, #192]
    stp     q14, q15, [x1, #224]
    stp     q16, q17, [x1, #256]
    stp     q18, q19, [x1, #288]
    stp     q20, q21, [x1, #320]
    stp     q22, q23, [x1, #352]
    stp     q24, q25, [x1, #384]
    stp     q26, q27, [x1, #416]
    stp     q28, q29, [x1, #448]
    stp     q30, q31, [x1, #480]
    bl      \does
    add     x1, sp, #144
    ldp     q0, q1, [x1]
    ldp     q2, q3, [x1, #32]
    ldp     q4, q5, [x1, #64]
    ldp     q6, q7, [x1, #96]
    ldp     q8, q9, [x1, #128]
    ldp     q10, q11, [x1, #160]
    ldp     q12, q13, [x1, #192]
    ldp     q14, q15, [x1, #224]
    ldp     q16, q17, [x1, #256]
    ldp     q18, q19, [x1, #288]
    ldp     q20, q21, [x1, #320]
    ldp     q22, q23, [x1, #352]
    ldp     q24, q25, [x1, #384]
    ldp     q26, q27, [x1, #416]
    ldp     q28, q29, [x1, #448]
    ldp     q30, q31, [x1, #480]
    ldr     x0, [sp, #128]
    msr     nzcv, x0
    ldp     x0, x1, [sp]
    ldp     x2, x3, [sp, #16]
    ldp     x4, x5, [sp, #32]
    ldp     x6, x7, [sp, #48]
    ldp     x8, x9, [sp, #64]
    ldp     x10, x11, [sp, #80]
    ldp     x12, x13, [sp, #96]
    ldp     x14, x15, [sp, #112]
    mov     sp, x29
    .cfi_def_cfa wsp, 16
    ldp     x29, x30, [sp], #16
    .cfi_def_cfa_offset 0
    .cfi_restore w30
    .cfi_restore w29
    ret
    .cfi_endproc
.endm

KEEPS_REGISTERS _solo_give_way, _solo_swap
KEEPS_REGISTERS _solo_wait_again, _solo_yield

// A stack that is not running keeps, at the address we remember for it, what a function must preserve: x19 to x28,
// d8 to d15, the float rules, x29 and x30. FRAME in fiber.rs is this size, and new stacks are filled in the same way.
.macro PUSH
    .cfi_startproc
    sub     sp, sp, #176
    .cfi_def_cfa_offset 176
    stp     x29, x30, [sp, #160]
    .cfi_offset w30, -8
    .cfi_offset w29, -16
    stp     x19, x20, [sp]
    .cfi_offset w19, -176
    .cfi_offset w20, -168
    stp     x21, x22, [sp, #16]
    .cfi_offset w21, -160
    .cfi_offset w22, -152
    stp     x23, x24, [sp, #32]
    .cfi_offset w23, -144
    .cfi_offset w24, -136
    stp     x25, x26, [sp, #48]
    .cfi_offset w25, -128
    .cfi_offset w26, -120
    stp     x27, x28, [sp, #64]
    .cfi_offset w27, -112
    .cfi_offset w28, -104
    stp     d8, d9, [sp, #80]
    .cfi_offset b8, -96
    .cfi_offset b9, -88
    stp     d10, d11, [sp, #96]
    .cfi_offset b10, -80
    .cfi_offset b11, -72
    stp     d12, d13, [sp, #112]
    .cfi_offset b12, -64
    .cfi_offset b13, -56
    stp     d14, d15, [sp, #128]
    .cfi_offset b14, -48
    .cfi_offset b15, -40
    mrs     x9, fpcr
    str     x9, [sp, #144]
    add     x29, sp, #160
    mov     x9, sp
    str     x9, [x0]
.endm
.macro POP_AND_RETURN
    ldr     x9, [sp, #144]
    msr     fpcr, x9
    ldp     x19, x20, [sp]
    ldp     x21, x22, [sp, #16]
    ldp     x23, x24, [sp, #32]
    ldp     x25, x26, [sp, #48]
    ldp     x27, x28, [sp, #64]
    ldp     d8, d9, [sp, #80]
    ldp     d10, d11, [sp, #96]
    ldp     d12, d13, [sp, #112]
    ldp     d14, d15, [sp, #128]
    ldp     x29, x30, [sp, #160]
    add     sp, sp, #176
    .cfi_def_cfa_offset 0
    ret
    .cfi_endproc
.endm

// hn_turn_run(keep: *mut usize, function, argument): calls function(argument) after noting in *keep how to end it early.
    .globl  _hn_turn_run
    .p2align 2
_hn_turn_run:
    PUSH
    mov     x0, x2
    blr     x1
    POP_AND_RETURN

// hn_turn_switch(keep: *mut usize, to: usize): this stack stops here, the other one goes on where it stopped.
    .globl  _hn_turn_switch
    .p2align 2
_hn_turn_switch:
    PUSH
    mov     sp, x1
    POP_AND_RETURN

// hn_turn_end(to: usize): as hn_turn_switch, but this stack will never go on.
    .globl  _hn_turn_end
    .p2align 2
_hn_turn_end:
    .cfi_startproc
    mov     sp, x0
    .cfi_def_cfa_offset 176
    POP_AND_RETURN

// The first function of a fiber: x19 is what fiber.rs put there. Its caller is marked as unknown, so a backtrace or an
// exception ends here and never leaves the fiber.
    .globl  _hn_turn_fiber_start
    .p2align 2
_hn_turn_fiber_start:
    .cfi_startproc
    .cfi_undefined w30
    nop // a return address of 0 bytes into a function would be looked up in the function before it
    mov     x29, #0
    mov     x0, x19
    bl      _hn_turn_fiber_main
    b       _hn_turn_fiber_main // not reached: it never returns
    .cfi_endproc
