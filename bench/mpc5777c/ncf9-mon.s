# NCF 9 watcher, for the G7399 bisect (ncf9.md). Run from SRAM on Core0 with `dory e200 run-ram ncf9-mon.bin
# --at 0x40010000 --swt-off` after `e200 reset --halt`.
# Turns the timebase on, then forever: FCCU OP10, a short wait, NCF_S0. Each time NCF 9 (bit 9, 0x200) is set it
# logs TBL and NCF_S0, then clears it (NCFK key, then w1c 0x200). Also writes TBL to HB every pass, so the host can
# line the log up with its own clock.
# The log is zeroed first (130 words: SRAM ECC, so the host can read all of it).
# LOG = 0x40010400: +0 events, +4 HB (TBL, every pass), +8 passes, +0x10.. 64 x (TBL, NCF_S0).
        .section .text
        .globl _start
_start:
        mfspr   %r3, 1008
        e_or2i  %r3, 0x4000
        mtspr   1008, %r3
        e_lis   %r4, 0x4001
        e_or2i  %r4, 0x0400
        e_lis   %r9, 0xC3F8
        e_lis   %r8, 0xAB34
        e_or2i  %r8, 0x98FE
        e_li    %r15, 0
        e_li    %r17, 0
        e_stw   %r15, 0(%r4)
        e_stw   %r15, 8(%r4)
        e_addi  %r16, %r4, 0x10
        e_li    %r11, 130
z1:
        e_stw   %r15, 0(%r16)
        e_addi  %r16, %r16, 4
        e_addi  %r11, %r11, -1
        e_cmp16i %r11, 0
        e_bne   z1
        e_addi  %r16, %r4, 0x10
loop:
        e_li    %r10, 0xA
        e_stw   %r10, 0(%r9)
        e_li    %r11, 64
d1:
        e_addi  %r11, %r11, -1
        e_cmp16i %r11, 0
        e_bne   d1
        e_lwz   %r12, 0x80(%r9)
        mfspr   %r14, 268
        e_stw   %r14, 4(%r4)
        e_addi  %r17, %r17, 1
        e_stw   %r17, 8(%r4)
        or      %r13, %r12, %r12
        e_and2i. %r13, 0x200
        e_beq   loop
        e_cmp16i %r15, 64
        e_bge   full
        e_stw   %r14, 0(%r16)
        e_stw   %r12, 4(%r16)
        e_addi  %r16, %r16, 8
full:
        e_addi  %r15, %r15, 1
        e_stw   %r15, 0(%r4)
        e_stw   %r8, 0x90(%r9)
        e_li    %r10, 0x200
        e_stw   %r10, 0x80(%r9)
        e_li    %r11, 64
d2:
        e_addi  %r11, %r11, -1
        e_cmp16i %r11, 0
        e_bne   d2
        e_b     loop
