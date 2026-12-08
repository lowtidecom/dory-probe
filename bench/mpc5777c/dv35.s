# DV35 (N, thirty-fifth list): which instruction a DAC hit halts on, against DBSR's low bits (G8868).
# Run from SRAM on Core0 with `dory e200 run-ram dv35.bin --at 0x40010000 --swt-off` after `e200 reset --halt`.
# Core1 is never started. Core0 adds 1 to r3 a pass and stores it four times, each store followed by a
# different kind of code, so a watch on one address halts after a known store:
#   SA (X0 0x40010200): eight e_addi (straight line)
#   SB (X1 0x40010208): two loads, then e_addi
#   SC (X2 0x40010210): a store to an unwatched word, then e_addi
#   SD (X3 0x40010218): an e_b to the next instruction, then e_addi
# Scratch for SB/SC: 0x40010220-0x4001022f. Addresses are in dv35.lst. MSR[EE] 0.
        .section .text
        .globl _start
_start:
        e_lis   %r4, 0x4001
        e_or2i  %r4, 0x0200
        e_li    %r3, 0
loop:
        e_addi  %r3, %r3, 1
sa:     e_stw   %r3, 0(%r4)
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
sb:     e_stw   %r3, 8(%r4)
        e_lwz   %r21, 0x20(%r4)
        e_lwz   %r22, 0x24(%r4)
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
sc:     e_stw   %r3, 16(%r4)
        e_stw   %r3, 0x28(%r4)
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
sd:     e_stw   %r3, 24(%r4)
        e_b     sd1
sd1:    e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_addi  %r20, %r20, 1
        e_b     loop

        .space  0x200 - (. - _start)
        .long   0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
