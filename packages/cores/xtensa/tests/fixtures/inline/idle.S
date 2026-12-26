    .include "vectors.inc"
    .org 0x3e0
data:   .word 0x40208000
stack:  .word 0x4020c000
callee: .word idle
    .org 0x400
    .global start
start:
    l32r a1, stack
    l32r a2, data
    movi a6, 0
    # Waits for the flag at `data` through two calls, a literal and a second word, with a jump
    # back. Each pass that finds the flag clear changes nothing.
wait:
    l32i a3, a2, 0
    bnez a3, seen
    l32r a10, callee
    callx8 a10
    call8 idle
    l8ui a4, a2, 9
    memw
    j wait
seen:
    rsr.ccount a7
    s32i a7, a2, 16
    s32i a3, a2, 20
    movi a3, 0
    s32i a3, a2, 0
    addi a6, a6, 1
    bnei a6, 3, wait
    # Loops that jump back and do change something. First a count in memory, with the registers
    # the same at each jump, while the last wait has just been skipped, so a look comes at once.
    movi a8, 700
store:
    l32i a9, a2, 32
    addi a9, a9, 1
    s32i a9, a2, 32
    beq a9, a8, stored
    movi a9, 0
    j store
stored:
    s32i a9, a2, 36
    movi a8, 1000
    # A register that counts.
    movi a9, 400
count:
    addi a9, a9, -1
    beqz a9, counted
    j count
counted:
    # The cycle, read and thrown away each pass that goes on.
    rsr.ccount a7
    add a7, a7, a8
clock:
    rsr.ccount a9
    bgeu a9, a7, struck
    movi a9, 0
    j clock
struck:
    s32i a9, a2, 24
    # A word that reads the time, thrown away the same.
    l32i a7, a2, 64
    add a7, a7, a8
timer:
    l32i a9, a2, 64
    bgeu a9, a7, rang
    movi a9, 0
    j timer
rang:
    s32i a9, a2, 28
end:
    j end

    .align 4
idle:
    entry a1, 32
    l32i a8, a2, 0
    retw
