# eDMA_A channel 0 copying 16 bytes SRC -> DST again and again, for the NXDM watchpoint checks (nexus-bus.md).
# Run from SRAM on Core0 with `dory e200 run-ram edma-loop.bin --at 0x40010000 --swt-off` after `e200 reset --halt`.
# eDMA_A is at 0xFFF4_4000 on the board (read 2026-12-05: DCHPRI0-3 0x00010203 at +0x100; the RM's memory map prints
# it a row low), so TCD0 is at 0xFFF4_5000. One major loop of one 16-byte minor loop, SLAST/DLAST -16 so every START
# copies the same 16 bytes. Each pass: START (CSR 1), wait for DONE (CSR bit 7), COUNT + 1, SRC[0] = COUNT, so DST[0]
# trails COUNT by one when the DMA works. SRC 0x4001_0200, DST 0x4001_0300, COUNT 0x4001_0400, each in the image (so
# run-ram's doubleword writes set their ECC). The core only ever touches TCD0, SRC and COUNT; the eDMA reads SRC and
# writes DST. MSR[EE] 0.
        .section .text
        .globl _start
_start:
        e_lis   %r4, 0xFFF4
        e_or2i  %r4, 0x5000
        e_lis   %r5, 0x4001
        e_or2i  %r5, 0x0200
        e_lis   %r7, 0x4001
        e_or2i  %r7, 0x0300
        e_lis   %r8, 0x4001
        e_or2i  %r8, 0x0400
        e_stw   %r5, 0(%r4)
        e_lis   %r6, 0x0202
        e_or2i  %r6, 0x0004
        e_stw   %r6, 4(%r4)
        e_li    %r6, 16
        e_stw   %r6, 8(%r4)
        e_li    %r6, -16
        e_stw   %r6, 12(%r4)
        e_stw   %r7, 16(%r4)
        e_lis   %r6, 0x0001
        e_or2i  %r6, 0x0004
        e_stw   %r6, 20(%r4)
        e_li    %r6, -16
        e_stw   %r6, 24(%r4)
        e_lis   %r6, 0x0001
        e_stw   %r6, 28(%r4)
        msync
        e_li    %r3, 0
loop:
        e_li    %r6, 1
        e_sth   %r6, 30(%r4)
        msync
wait:
        e_lhz   %r6, 30(%r4)
        e_andi. %r6, %r6, 0x80
        e_beq   wait
        e_addi  %r3, %r3, 1
        e_stw   %r3, 0(%r8)
        e_stw   %r3, 0(%r5)
        msync
        e_b     loop

        .space  0x200 - (. - _start)
src:    .long   0x11111111, 0x22222222, 0x33333333, 0x44444444
        .space  0x300 - (. - _start)
dst:    .long   0, 0, 0, 0
        .space  0x400 - (. - _start)
count:  .long   0, 0
