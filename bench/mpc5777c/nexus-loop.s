# A loop for the JTAG-only Nexus checks (dory e200 pcfifo, profile, count, nexus watch), run from SRAM with
# `dory e200 run-ram nexus-loop.bin --at 0x40010000`. Each pass: the counter at 0x40010100 goes up by one
# (one store), f loads the word at 0x40010104 (one load), six instructions, three branch targets
# (f at 0x4001001C, the return at 0x40010018, loop at 0x4001000C).
        .section .text
        .globl _start
_start:
        e_lis   %r4, 0x4001
        e_or2i  %r4, 0x0100
        e_li    %r3, 0
loop:
        e_addi  %r3, %r3, 1
        e_stw   %r3, 0(%r4)
        e_bl    f
        e_b     loop
f:
        e_lwz   %r5, 4(%r4)
        se_blr
        se_nop
        .space  0x100 - (. - _start)
        .long   0, 0, 0, 0
