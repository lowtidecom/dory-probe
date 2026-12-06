# Both cores counting, for the two-core checks (dory e200 halt|go|step --both, Core1's count/pcfifo/profile).
# Run from SRAM on Core0 with `dory e200 run-ram dual-loop.bin --at 0x40010000 --swt-off` after `e200 reset --halt`.
# Core0 turns its timebase on, starts Core1 at c1 through SIU_RSTVEC1 (as session H's P42/P44), waits for Core1's
# count to move, clears NCF 42 (which is set until Core1 runs, H P41-P42), then adds 1 to X0 forever.
# Core1 maps SRAM and both bridges itself (H's P44 map: TLB1 entries 0, 3, 4), turns its timebase on and adds 1 to
# X1 forever. X0 = 0x40010200, X1 = 0x40010208 (separate doublewords: SRAM ECC is per doubleword).
# Core0's loop: LOOP0 0x4001003C..; Core1's: LOOP1 (see dual-loop.lst). MSR[EE] 0 on both.
        .section .text
        .globl _start
_start:
        mfspr   %r3, 1008
        e_or2i  %r3, 0x4000
        mtspr   1008, %r3
        e_lis   %r4, 0x4001
        e_or2i  %r4, 0x0200
        e_lis   %r5, 0x4001
        e_or2i  %r5, 0x0101
        e_lis   %r6, 0xC3F9
        e_or2i  %r6, 0x09B0
        msync
        e_stw   %r5, 0(%r6)
        msync
wait1:
        e_lwz   %r7, 8(%r4)
        e_cmp16i %r7, 0
        e_beq   wait1
        e_lis   %r8, 0xAB34
        e_or2i  %r8, 0x98FE
        e_lis   %r9, 0xC3F8
        e_li    %r10, 0x400
        e_stw   %r8, 0x90(%r9)
        e_stw   %r10, 0x84(%r9)
        msync
        e_li    %r3, 0
loop0:
        e_addi  %r3, %r3, 1
        e_stw   %r3, 0(%r4)
        e_b     loop0

        .space  0x100 - (. - _start)
c1:
        e_lis   %r3, 0x1000
        mtspr   624, %r3
        e_lis   %r3, 0xC000
        e_or2i  %r3, 0x0480
        mtspr   625, %r3
        e_lis   %r3, 0x4000
        e_or2i  %r3, 0x0028
        mtspr   626, %r3
        e_lis   %r3, 0x4000
        e_or2i  %r3, 0x003F
        mtspr   627, %r3
        tlbwe
        e_lis   %r3, 0x1003
        mtspr   624, %r3
        e_lis   %r3, 0xC000
        e_or2i  %r3, 0x0580
        mtspr   625, %r3
        e_lis   %r3, 0xFFE0
        e_or2i  %r3, 0x000A
        mtspr   626, %r3
        e_lis   %r3, 0xFFE0
        e_or2i  %r3, 0x003F
        mtspr   627, %r3
        tlbwe
        e_lis   %r3, 0x1004
        mtspr   624, %r3
        e_lis   %r3, 0xC000
        e_or2i  %r3, 0x0580
        mtspr   625, %r3
        e_lis   %r3, 0xC3E0
        e_or2i  %r3, 0x000A
        mtspr   626, %r3
        e_lis   %r3, 0xC3E0
        e_or2i  %r3, 0x003F
        mtspr   627, %r3
        tlbwe
        se_isync
        mfspr   %r3, 1008
        e_or2i  %r3, 0x4000
        mtspr   1008, %r3
        e_lis   %r4, 0x4001
        e_or2i  %r4, 0x0200
        e_li    %r3, 0
loop1:
        e_addi  %r3, %r3, 1
        e_stw   %r3, 8(%r4)
        e_b     loop1

        .space  0x200 - (. - _start)
        .long   0, 0, 0, 0, 0, 0, 0, 0
