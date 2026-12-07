# cache-view.s with L1CSR0 DCWM set (copyback mode; with it clear, as in cache-view.s, every page is writethrough
# whatever its W bit, CRM L1CSR0[DCWM]). Run 3 of nexus-cache.md. Otherwise the same.
# Run from SRAM on Core0 with `dory e200 run-ram cache-view.bin --at 0x40010000 --swt-off` after `e200 reset --halt`.
# Maps a 4 KB copyback window over this image (TLB1 entry 7, EA 0x5001_0000 -> PA 0x4001_0000, WIMGE 0, RWX;
# session H's P35 way, but W off), turns the D-cache on (L1CSR0 DCINV, wait, DCE), loads C and F once so both lines
# are in the cache (DCWA is off: a store miss wouldn't allocate), then forever: r3 + 1, stored to C (copyback, never
# flushed), to F (copyback, then dcbf: written back every pass) and to U (0x4001_0880 through the BAM's SRAM entry:
# cache inhibited). C 0x5001_0800 (PA 0x4001_0800, 0xC0C0C0C0 in the image), F 0x5001_0840 (PA 0x4001_0840,
# 0xF0F0F0F0), U PA 0x4001_0880 (0). MSR[EE] 0. The code runs from EA 0x4001_0000 (the BAM's cache-inhibited entry).
        .section .text
        .globl _start
_start:
        e_lis   %r3, 0x1007
        mtspr   624, %r3
        e_lis   %r3, 0x8000
        e_or2i  %r3, 0x0100
        mtspr   625, %r3
        e_lis   %r3, 0x5001
        mtspr   626, %r3
        e_lis   %r3, 0x4001
        e_or2i  %r3, 0x003F
        mtspr   627, %r3
        msync
        tlbwe
        se_isync
        e_li    %r4, 2
        msync
        se_isync
        mtspr   1010, %r4
        se_isync
inv:
        mfspr   %r4, 1010
        e_andi. %r4, %r4, 2
        e_bne   inv
        e_lis   %r4, 0x0010
        e_or2i  %r4, 1
        msync
        se_isync
        mtspr   1010, %r4
        se_isync
        e_lis   %r5, 0x5001
        e_or2i  %r5, 0x0800
        e_lis   %r6, 0x5001
        e_or2i  %r6, 0x0840
        e_lis   %r7, 0x4001
        e_or2i  %r7, 0x0880
        e_lwz   %r8, 0(%r5)
        e_lwz   %r8, 0(%r6)
        e_li    %r3, 0
loop:
        e_addi  %r3, %r3, 1
        e_stw   %r3, 0(%r5)
        e_stw   %r3, 0(%r6)
        dcbf    0, %r6
        msync
        e_stw   %r3, 0(%r7)
        e_b     loop

        .space  0x800 - (. - _start)
c:      .long   0xC0C0C0C0, 0xC0C0C0C0
        .space  0x840 - (. - _start)
f:      .long   0xF0F0F0F0, 0xF0F0F0F0
        .space  0x880 - (. - _start)
u:      .long   0, 0
        .space  0x8C0 - (. - _start)
