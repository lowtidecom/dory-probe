# guide-check

doc docs/mpc5777c.md, plan guide-check.plan, 87 examples

| guide line | example | result | file |
|---|---|---|---|
| 84 | `e200 doctor` | values (rc 0) | 002-run.txt |
| 101 | `e200 status` | same (rc 0) | 003-run.txt |
| 103 | `e200 id` | same (rc 0) | 004-run.txt |
| 116 | `e200 clocks` | values (rc 0) | 005-run.txt |
| 126 | `e200 pins 193,445,EMIOS14` | same (rc 0) | 006-run.txt |
| 139 | `e200 peek 0x00800000 4` | same (rc 0) | 007-run.txt |
| 145 | `e200 nexus read 0x40000000 16` | same (rc 0) | 008-run.txt |
| 157 | `e200 nexus reg 9` | values (rc 0) | 009-run.txt |
| 169 | `e200 safety` | same (rc 0) | 010-run.txt |
| 186 | `e200 safety --ncf-table fccu_ncf-64a9b99f.toml` | same (rc 0) | 011-run.txt |
| 202 | `e200 safety --watch --seconds 3` | same (rc 0) | 012-run.txt |
| 219 | `e200 safety inject 0 --reaction alarm` | values (rc 0) | 038-run.txt |
| 225 | `e200 safety inject 0` | values (rc 0) | 039-run.txt |
| 250 | `e200 halt` | same (rc 0) | 024-run.txt |
| 252 | `e200 regs` | values (rc 0) | 025-run.txt |
| 260 | `e200 spr srr1` | same (rc 0) | 026-run.txt |
| 262 | `e200 faults` | values (rc 0) | 027-run.txt |
| 276 | `e200 step 3` | values (rc 0) | 028-run.txt |
| 286 | `e200 once 0x02` | same (rc 0) | 029-run.txt |
| 288 | `e200 exec 0x1BFFD000` | same (rc 0) | 030-run.txt |
| 295 | `e200 break 0x0081ab2e` | same (rc 0) | 031-run.txt |
| 298 | `e200 breaks` | same (rc 0) | 032-run.txt |
| 300 | `e200 go` | same (rc 0) | 033-run.txt |
| 302 | `e200 wait --seconds 2` | same (rc 0) | 034-run.txt |
| 304 | `e200 clear` | same (rc 0) | 035-run.txt |
| 306 | `e200 go` | same (rc 0) | 036-run.txt |
| 317 | `e200 watchpoint 0x40040000 --write` | same (rc 0) | 071-run.txt |
| 320 | `e200 wait --seconds 2` | same (rc 0) | 072-run.txt |
| 327 | `e200 set-spr sprg0 0x12345678` | same (rc 0) | 048-run.txt |
| 329 | `e200 spr sprg0` | same (rc 0) | 049-run.txt |
| 331 | `e200 set-pc 0x40000000` | same (rc 0) | 050-run.txt |
| 339 | `e200 sample 0x40040004 0x40040008 --count 4 --seconds 1` | values (rc 0) | 069-run.txt |
| 349 | `e200 capture 0x40040000 --count 4 --seconds 5` | values (rc 0) | 070-run.txt |
| 368 | `e200 count --insns --seconds 1` | values (rc 0) | 013-run.txt |
| 373 | `e200 count --irqs --seconds 1` | values (rc 0) | 014-run.txt |
| 377 | `e200 pmc --events cycles,insns,loads,stores --seconds 1` | values (rc 0) | 015-run.txt |
| 391 | `e200 pcfifo` | values (rc 0) | 016-run.txt |
| 395 | `e200 profile --samples 2000 --gap-ms 0` | values (rc 0) | 017-run.txt |
| 407 | `e200 top --samples 100` | values (rc 0) | 018-run.txt |
| 422 | `e200 dis --count 8` | same (rc 0) | 019-run.txt |
| 438 | `e200 nexus watch 0x40040004 --write --seconds 2` | same (rc 0) | 068-run.txt |
| 448 | `e200 nexus bus-watch 0x400019b4 --write --seconds 2` | values (rc 3) | 020-run.txt |
| 465 | `e200 edma` | same (rc 0) | 021-run.txt |
| 482 | `e200 coverage --elf bench/mpc5777c/cov/devb-stock2.elf --walk bench/mpc5777c/cov/stock2-walk.json --seconds 5` | values (rc 0) | 022-run.txt |
| 507 | `e200 reset --halt` | same (rc 0) | 040-run.txt |
| 511 | `e200 reset` | same (rc 0) | 041-run.txt |
| 520 | `e200 poke 0x4007f000 0x11223344 0x55667788 0xcafef00d` | same (rc 0) | 043-run.txt |
| 524 | `e200 peek 0x4007f000 3` | same (rc 0) | 044-run.txt |
| 528 | `e200 nexus write 0x4007f000 0x01020304 0x05060708` | same (rc 0) | 045-run.txt |
| 531 | `e200 load devb_dual_long.bin --at 0x40000000` | values (rc 0) | 046-run.txt |
| 533 | `e200 read 0x40000000 32` | same (rc 0) | 047-run.txt |
| 545 | `e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off` | values (rc 0) | 062-run.txt |
| 555 | `e200 stub --image stub_devb_img.json rsr sysdiv stm:1000` | values (rc 0) | 052-run.txt |
| 568 | `e200 trace devb_dual_long.bin --at 0x40000000 --steps 8 --out trace.json` | values (rc 0) | 075-run.txt |
| 578 | `e200 status --both` | same (rc 0) | 063-run.txt |
| 581 | `e200 safety --clear-ncf 42` | same (rc 0) | 064-run.txt |
| 586 | `e200 profile --cpu 1 --samples 500` | values (rc 0) | 065-run.txt |
| 592 | `e200 nexus read 0x40040000 16 --cpu 1` | values (rc 0) | 066-run.txt |
| 598 | `e200 top --samples 100` | values (rc 0) | 067-run.txt |
| 622 | `flash verify large-0x800000-0x823000.bin 0x00800000` | same (rc 0) | 053-run.txt |
| 625 | `flash plan devb_crc-c1.bin 0x00840000` | same (rc 0) | 054-run.txt |
| 630 | `flash devb_crc-c1.bin 0x00840000 --reset-after` | values (rc 0) | 055-run.txt |
| 638 | `flash erase 0x00840000 --reset-after` | values (rc 0) | 056-run.txt |
| 651 | `flash crc 4096 --at 0x00800000 --file large-0x800000-0x823000.bin --reset-after` | same (rc 1) | 057-run.txt |
| 661 | `e200 reset --halt` | same (rc 0) | 058-run.txt |
| 663 | `e200 ecc-inject 0x00840100 --first 55555555_55555555 --second AAAAAAAA_AAAAAAAA` | same (rc 0) | 059-run.txt |
| 691 | `e200 etpu id` | same (rc 0) | 078-run.txt |
| 696 | `e200 etpu status --engine c` | same (rc 0) | 079-run.txt |
| 709 | `e200 etpu profile --engine c --samples 5000 --names set2_names.h` | drift (rc 0) | 080-run.txt |
| 724 | `e200 etpu profile --engine c --samples 100` | same (rc 1) | 023-run.txt |
| 732 | `e200 etpu halt --engine c` | values (rc 0) | 081-run.txt |
| 738 | `e200 etpu go --engine c` | same (rc 0) | 082-run.txt |
| 750 | `e200 etpu break 0x804 --wait 1` | same (rc 3) | 093-run.txt |
| 757 | `e200 etpu break --clear` | same (rc 0) | 094-run.txt |
| 760 | `e200 etpu break 0x800 --wait 1` | same (rc 0) | 095-run.txt |
| 767 | `e200 etpu step 3` | same (rc 0) | 096-run.txt |
| 782 | `e200 etpu go --to 0x800 --wait 1` | same (rc 0) | 101-run.txt |
| 789 | `e200 etpu go --to 0x804 --wait 1` | same (rc 3) | 103-run.txt |
| 804 | `e200 etpu go --data 0xffe08180 --engine c --wait 2` | same (rc 0) | 083-run.txt |
| 811 | `e200 etpu go --data 0x18c --engine c --wait 2` | same (rc 3) | 085-run.txt |
| 829 | `e200 etpu regs` | same (rc 0) | 098-run.txt |
| 843 | `e200 etpu regs --cpba 0x40` | values (rc 1) | 097-run.txt |
| 857 | `e200 etpu force 0xf7c0407f --engine c` | same (rc 0) | 087-run.txt |
| 872 | `e200 etpu cbi on --engine c` | same (rc 0) | 089-run.txt |
| 878 | `e200 etpu cbi off --engine c` | same (rc 0) | 090-run.txt |
| 971 | `e200 status` | skipped: Sick Core: needs a core left on a slow clock, which the guide says wasn't redone |  |
| 974 | `e200 reset --halt` | skipped: Sick Core, as above |  |

counts: 1 drift, 55 same, 2 skipped, 29 values

### line 84: `e200 doctor` (values)

```
- 6. pc ok 0x0081ab2e, Large the core was running (halted for this, resumed after)
+ 6. pc ok 0x0081ab38, Large the core was running (halted for this, resumed after)
- 8. fast-path ok engine reads match: 42755 B/s against 6772 B/s one word at a time
+ 8. fast-path ok engine reads match: 42437 B/s against 6744 B/s one word at a time
```

### line 116: `e200 clocks` (values)

```
- measured (STM over 1.00 s, 2 core clocks a count): 49.98 MHz
+ measured (STM over 1.00 s, 2 core clocks a count): 49.99 MHz
```

### line 157: `e200 nexus reg 9` (values)

```
- Nexus register 0x09: 0xffe00290 (OSR 0x201 [MCLK])
+ Nexus register 0x09: 0x40000000 (OSR 0x201 [MCLK])
```

### line 219: `e200 safety inject 0 --reaction alarm` (values)

```
- NCF 0 faked (the alarm reaction for the run): Fault (STAT 0x2b), ALRM_STAT (0x2), its status bit set
+ NCF 0 faked (the alarm reaction for the run): Fault (STAT 0x3b), ALRM_STAT (0x2), its status bit set
- the alarm ran out into Fault before Dory's clear (NCF_TO 7900 IRC cycles, ~0.49 ms; the fake-to-clear batch took 7854 us)
+ the alarm ran out into Fault before Dory's clear (NCF_TO 7900 IRC cycles, ~0.49 ms; the fake-to-clear batch took 7806 us)
```

### line 225: `e200 safety inject 0` (values)

```
- NCF 0 faked (no reaction): Normal (STAT 0x20), no alarm interrupt (0x0), its status bit set
+ NCF 0 faked (no reaction): Normal (STAT 0x10), no alarm interrupt (0x0), its status bit set
```

### line 252: `e200 regs` (values)

```
- r0 0x0081ab0e r1 0x40002ff0 r2 0x008254c0 r3 0xfff48130
- r4 0x00000010 r5 0x00000001 r6 0x00000589 r7 0x00000000
- r28 0x0081d528 r29 0x000000c8 r30 0x00000130 r31 0x40001ee7
+ r0 0x0081ab0e r1 0x40002ff0 r2 0x008254c0 r3 0xfff48130
+ r4 0x00000010 r5 0x00000001 r6 0x000054d6 r7 0x00000000
+ r8 0x00000002 r9 0x00000000 r10 0x00000000 r11 0x00000000
+ r12 0x28200000 r13 0x40008f38 r14 0x00000000 r15 0x00000000
+ r16 0x00000000 r17 0x0081d614 r18 0x400011b4 r19 0x00000000
+ r20 0x40000dd0 r21 0x00000000 r22 0x00821d70 r23 0x40001f18
+ r24 0x00000000 r25 0x00000000 r26 0x00000000 r27 0x00821d7c
+ r28 0x0081d528 r29 0x000000c8 r30 0x00000130 r31 0x40001ee7
- srr0 0x0081ab2e srr1 0x00009000 esr 0x00000000 pvr 0x816a0000 svr 0x00000000
+ srr0 0x0081ab42 srr1 0x00009000 esr 0x00000000 pvr 0x816a0000 svr 0x00000000
```

### line 262: `e200 faults` (values)

```
- srr0 0x0081ab2e srr1 0x00009000 csrr0 0x00000000 csrr1 0x00000000
+ srr0 0x0081ab42 srr1 0x00009000 csrr0 0x00000000 csrr1 0x00000000
```

### line 276: `e200 step 3` (values)

```
- pc 0x0081ab46 ir 0x7a16ffe8 msr 0x00009000 ctl 0x00000002 wbbr 0x00000000 0x28200000
- pc 0x0081ab2e ir 0x50ed8030 msr 0x00009000 ctl 0x00000002 wbbr 0x00000000 0x28200000
- pc 0x0081ab32 ir 0x7a12000e msr 0x00009000 ctl 0x00000002 wbbr 0x0000063f 0x28200000
+ pc 0x0081ab46 ir 0x7a16ffe8 msr 0x00009000 ctl 0x00000002 wbbr 0x00000000 0x28200000
+ pc 0x0081ab2e ir 0x50ed8030 msr 0x00009000 ctl 0x00000002 wbbr 0x00000000 0x28200000
+ pc 0x0081ab32 ir 0x7a12000e msr 0x00009000 ctl 0x00000002 wbbr 0x00005585 0x28200000
```

### line 339: `e200 sample 0x40040004 0x40040008 --count 4 --seconds 1` (values)

```
- 0.006 s 0x00007fcc 0x00008076
- 0.266 s 0x0000b031 0x0000b299
- 0.527 s 0x0000e0a5 0x0000e3d2
- 0.787 s 0x00011119 0x00011446
+ 0.006 s 0x000285d1 0x000285cf
+ 0.266 s 0x0002b63b 0x0002b770
+ 0.527 s 0x0002e6b5 0x0002e8b9
+ 0.788 s 0x00031737 0x0003193b
```

### line 349: `e200 capture 0x40040000 --count 4 --seconds 5` (values)

```
- 0.003 s hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x000100bb
- 0.009 s hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x000100bd
- 0.014 s hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x000100bf
- 0.019 s hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x000100c1
+ 0.004 s hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x0006da4d
+ 0.009 s hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x0006da4f
+ 0.013 s hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x0006da51
+ 0.017 s hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x0006da53
```

### line 368: `e200 count --insns --seconds 1` (values)

```
- 0.251 s 2373981 (read with the core running)
- 0.503 s 4752068 (read with the core running)
- 0.754 s 7129862 (read with the core running)
+ 0.251 s 2375418 (read with the core running)
+ 0.503 s 4755529 (read with the core running)
+ 0.754 s 7135700 (read with the core running)
- 9470635 events in 1.004 s (9437554 a second), the core halted only to set up and to read the end
+ 9473321 events in 1.004 s (9438654 a second), the core halted only to set up and to read the end
```

### line 373: `e200 count --irqs --seconds 1` (values)

```
- 0.251 s 252 (read with the core running)
+ 0.251 s 252 (read with the core running)
+ 0.503 s 503 (read with the core running)
+ 0.754 s 754 (read with the core running)
- 1001 events in 1.004 s (997 a second), the core halted only to set up and to read the end
+ 1001 events in 1.003 s (998 a second), the core halted only to set up and to read the end
```

### line 377: `e200 pmc --events cycles,insns,loads,stores --seconds 1` (values)

```
- 50021404 cycles (49858076 a second)
+ 50046401 cycles (49899880 a second)
- 9469203 insns (9438285 a second)
+ 9473961 insns (9446224 a second)
- 2365895 loads (2358170 a second)
+ 2367084 loads (2360154 a second)
- 8376 stores (8349 a second)
+ 8376 stores (8351 a second)
```

### line 391: `e200 pcfifo` (values)

```
- 0x0081ab2e Large
+ 0x0081ab2e Large
+ 0x0081ab2e Large
+ 0x0081ab2e Large
+ 0x0081ab2e Large
+ 0x0081ab2e Large
+ 0x0081ab2e Large
+ 0x0081ab2e Large
+ 0x0081ab2e Large
```

### line 395: `e200 profile --samples 2000 --gap-ms 0` (values)

```
- 2000 PC FIFO reads in 0.50 s, looped on the probe, the core never halted; 1995 the same as the read before
+ 2000 PC FIFO reads in 0.50 s, looped on the probe, the core never halted; 1978 the same as the read before
- 0x0081ab2e 1998 99.9% Large
- 0x00813396 1 0.1% Large
- 0x0081a2d2 1 0.1% Large
+ 0x0081ab2e 1991 99.5% Large
+ 0x00811ab0 6 0.3% Large
+ 0x00813364 1 0.1% Large
+ 0x0081a28e 1 0.1% Large
+ 0x0081ab42 1 0.1% Large
```

### line 407: `e200 top --samples 100` (values)

```
- 100 samples in 0.28 s, looped on the probe (2825 us a pass), nothing halted for them
+ 100 samples in 0.28 s, looped on the probe (2824 us a pass), nothing halted for them
```

### line 448: `e200 nexus bus-watch 0x400019b4 --write --seconds 2` (values)

```
- nothing moved in 2 s (146 polls)
+ nothing moved in 2 s (151 polls)
```

### line 482: `e200 coverage --elf bench/mpc5777c/cov/devb-stock2.elf --walk bench/mpc5777c/cov/stock2-walk.json --seconds 5` (values)

```
- 5.0 s: Core0 908 reads (0 halted, 0 in reset), Core1 0 reads (0 halted, 908 in reset); nothing halted for them
+ 5.0 s: Core0 928 reads (0 halted, 0 in reset), Core1 0 reads (0 halted, 928 in reset); nothing halted for them
- 0x00811800 f_00811800
+ 0x00811800 f_00811800
+ 0x00811910 f_00811910
+ 0x00811980 f_00811980
+ 0x008119c0 IVOR0_008119c0
+ 0x008119ee IVOR1_008119ee
+ 0x00811a3c IVOR2_00811a3c
+ 0x00811a76 IVOR3_00811a76
+ 0x00811af8 IVOR5_00811af8
+ 0x00811b32 IVOR6_00811b32
+ 0x00811b6c IVOR7_00811b6c
+ 0x00811b9a IVOR8_00811b9a
+ 0x00811bd4 IVOR10_00811bd4
+ 0x00811c02 IVOR11_00811c02
+ 0x00811c30 IVOR12_00811c30
+ 0x00811c5e IVOR13_00811c5e
+ 0x00811c98 IVOR14_00811c98
+ 0x00811cd2 IVOR15_00811cd2
+ 0x00811d00 IVOR32_00811d00
+ 0x00811d3a IVOR33_00811d3a
+ 0x00811d74 IVOR34_00811d74
+ 0x00811dae IVOR35_00811dae
+ 0x00811e2c f_00811e2c
+ 0x00812c5c f_00812c5c
+ 0x00813170 f_00813170
+ 0x008131b8 f_008131b8
+ 0x00813238 f_00813238
+ 0x00813798 f_00813798
+ 0x008141f4 f_008141f4
+ 0x008145b0 f_008145b0
+ 0x008145fc f_008145fc
+ 0x00814784 f_00814784
+ 0x00814798 f_00814798
+ 0x008147e8 f_008147e8
+ 0x0081491c f_0081491c
+ 0x00814dc0 f_00814dc0
+ 0x00814fa0 f_00814fa0
+ 0x00815018 f_00815018
+ 0x008150b4 f_008150b4
+ 0x00815260 f_00815260
+ 0x008153a0 f_008153a0
+ 0x008153dc f_008153dc
+ 0x008153f4 f_008153f4
+ 0x00815428 f_00815428
+ 0x00815464 f_00815464
+ 0x00815490 f_00815490
+ 0x008154a0 f_008154a0
+ 0x008154b4 f_008154b4
+ 0x008154e8 f_008154e8
+ 0x00815524 f_00815524
+ 0x00815540 f_00815540
+ 0x00815560 f_00815560
+ 0x00815594 f_00815594
+ 0x008155ec f_008155ec
+ 0x00815620 f_00815620
+ 0x00815654 f_00815654
+ 0x00815694 f_00815694
+ 0x008156b0 f_008156b0
+ 0x008156cc f_008156cc
+ 0x008156ec f_008156ec
+ 0x00815708 f_00815708
+ 0x00815724 f_00815724
+ 0x0081575c f_0081575c
+ 0x008157a8 f_008157a8
+ 0x008157e0 f_008157e0
+ 0x00815818 f_00815818
+ 0x00815850 f_00815850
+ 0x008158d0 f_008158d0
+ 0x00816464 f_00816464
+ 0x008164c8 f_008164c8
+ 0x0081652c f_0081652c
+ 0x00816548 f_00816548
+ 0x00816608 f_00816608
+ 0x00816714 f_00816714
+ 0x00816824 f_00816824
+ 0x00816924 f_00816924
+ 0x00816a60 f_00816a60
+ 0x00816ba0 f_00816ba0
+ 0x00816cdc f_00816cdc
+ 0x00816dc4 f_00816dc4
+ 0x00816e30 f_00816e30
+ 0x00816e60 f_00816e60
+ 0x00816f00 f_00816f00
+ 0x008173d0 f_008173d0
+ 0x00817698 f_00817698
+ 0x00817e04 f_00817e04
+ 0x00817f08 f_00817f08
+ 0x0081840c f_0081840c
+ 0x00819340 f_00819340
+ 0x008193f0 f_008193f0
+ 0x00819b3c f_00819b3c
+ 0x00819cd4 f_00819cd4
+ 0x00819d04 f_00819d04
+ 0x00819d84 f_00819d84
+ 0x00819ecc f_00819ecc
+ 0x0081a152 f_0081a152
+ 0x0081a1d6 f_0081a1d6
+ 0x0081a280 f_0081a280
+ 0x0081a2e4 f_0081a2e4
+ 0x0081a324 f_0081a324
+ 0x0081a364 f_0081a364
+ 0x0081a38c f_0081a38c
+ 0x0081a39c f_0081a39c
+ 0x0081a3d4 f_0081a3d4
+ 0x0081a518 f_0081a518
+ 0x0081a67c f_0081a67c
+ 0x0081a934 f_0081a934
+ 0x0081aa24 f_0081aa24
+ 0x0081abcc f_0081abcc
+ 0x0081ad5c f_0081ad5c
+ 0x0081b16a f_0081b16a
+ 0x0081c996 f_0081c996
- 0x008132ec f_008132ec: Core0 4 reads, Core1 0
- 0x0081a8c8 f_0081a8c8: Core0 4 reads, Core1 0
- 0x0081aa2c f_0081aa2c: Core0 908 reads, Core1 0
+ 0x008132ec f_008132ec: Core0 1 reads, Core1 0
+ 0x0081a8c8 f_0081a8c8: Core0 10 reads, Core1 0
+ 0x0081aa2c f_0081aa2c: Core0 928 reads, Core1 0
- 0x00800400 _start: Core0 4, Core1 0
+ 0x00800400 _start: Core0 9, Core1 0
```

### line 531: `e200 load devb_dual_long.bin --at 0x40000000` (values)

```
- 4864 bytes at 0x40000000: written in 0.55 s (8804 B/s), read back in 0.11 s (43696 B/s), same
+ 4864 bytes at 0x40000000: written in 0.55 s (8798 B/s), read back in 0.11 s (43698 B/s), same
```

### line 545: `e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off` (values)

```
- 4864 bytes at 0x40000000, read back (0.64 s)
+ 4864 bytes at 0x40000000, read back (0.65 s)
```

### line 555: `e200 stub --image stub_devb_img.json rsr sysdiv stm:1000` (values)

```
- MPC5777C on MPC5777C-DEVB: 428 bytes at 0x40010000 (938 ms)
+ MPC5777C on MPC5777C-DEVB: 428 bytes at 0x40010000 (939 ms)
- sysdiv -> 0x00000010 (16) in 7 ms
+ sysdiv -> 0x00000010 (16) in 8 ms
- stm:1000 -> 0x0000ea91 (60049) in 15 ms
+ stm:1000 -> 0x0000ea91 (60049) in 16 ms
```

### line 568: `e200 trace devb_dual_long.bin --at 0x40000000 --steps 8 --out trace.json` (values)

```
- 8 steps recorded to trace.json: 8 steps (13.1 ms a step)
+ 8 steps recorded to trace.json: 8 steps (13.3 ms a step)
```

### line 586: `e200 profile --cpu 1 --samples 500` (values)

```
- 500 PC FIFO reads in 1.13 s, looped on the probe, the core never halted; 7 the same as the read before
+ 500 PC FIFO reads in 1.13 s, looped on the probe, the core never halted; 6 the same as the read before
- 0x40000496 310 62.0% SRAM
- 0x40000460 162 32.4% SRAM
- 0x40000484 28 5.6% SRAM
+ 0x40000496 309 61.8% SRAM
+ 0x40000460 155 31.0% SRAM
+ 0x40000484 36 7.2% SRAM
```

### line 592: `e200 nexus read 0x40040000 16 --cpu 1` (values)

```
- 0x40040000: 0x0003d554
- 0x40040004: 0x0001eac2
- 0x40040008: 0x0001eacf
- 0x4004000c: 0x00000000
+ 0x40040000: 0x0003bb77
+ 0x40040004: 0x0001ddd6
+ 0x40040008: 0x0001dde3
+ 0x4004000c: 0x00000000
```

### line 598: `e200 top --samples 100` (values)

```
- 100 samples in 0.28 s, looped on the probe (2819 us a pass), nothing halted for them
+ 100 samples in 0.28 s, looped on the probe (2829 us a pass), nothing halted for them
- 0x4000035a 57 57.0% SRAM
- 0x40000324 27 27.0% SRAM
- 0x40000348 16 16.0% SRAM
+ 0x4000035a 58 58.0% SRAM
+ 0x40000324 26 26.0% SRAM
+ 0x40000348 16 16.0% SRAM
- 0x40000496 65 65.0% SRAM
- 0x40000460 26 26.0% SRAM
- 0x40000484 9 9.0% SRAM
+ 0x40000496 62 62.0% SRAM
+ 0x40000460 29 29.0% SRAM
+ 0x40000484 9 9.0% SRAM
- IDLER 0x00816a2a --> 0x0091d515
+ IDLER 0x00db5393 --> 0x00ebbcbb
```

### line 630: `flash devb_crc-c1.bin 0x00840000 --reset-after` (values)

```
- read 0.05 s, erase 0.00 s, program 0.14 s (4928 bytes, 39 quad pages), read back 0.05 s (9856 bytes read in all)
+ read 0.05 s, erase 0.00 s, program 0.15 s (4928 bytes, 39 quad pages), read back 0.05 s (9856 bytes read in all)
```

### line 638: `flash erase 0x00840000 --reset-after` (values)

```
- erased Large 1 0x00840000 in 3.12 s, reads blank (MCR 0x00000600)
+ erased Large 1 0x00840000 in 3.06 s, reads blank (MCR 0x00000600)
```

### line 709: `e200 etpu profile --engine c --samples 5000 --names set2_names.h` (drift)

```
--- guide
+++ board
@@ -6,4 +6,4 @@
 # CFS # FUEL # # of samples
+# CFS # CAM # # of samples
 # CFS # KNOCK_WINDOW # # of samples
-# CFS # CAM # # of samples
 waiting (CPSSR): # #, # #
```

### line 732: `e200 etpu halt --engine c` (values)

```
- CFSR 0x10000027: V 0 N 0 C 0 Z 1 MV 0 MN 0 MC 0 MZ 0 TDL1 0 TDL2 0 MRL1 0 MRL2 0 LSR 0 SMLCK 0 FM 0 SRI 0 HSR 0 FLAG0 0 FLAG1 0 MRLE1 0 MRLE2 0 ITDL1 0 ITDL2 0 IMRL1 1 IMRL2 0 PSS 0 PSTI 1 PSTO 1 OBE 1
+ CFSR 0x1000002f: V 0 N 0 C 0 Z 1 MV 0 MN 0 MC 0 MZ 0 TDL1 0 TDL2 0 MRL1 0 MRL2 0 LSR 0 SMLCK 0 FM 0 SRI 0 HSR 0 FLAG0 0 FLAG1 0 MRLE1 0 MRLE2 0 ITDL1 0 ITDL2 0 IMRL1 1 IMRL2 0 PSS 1 PSTI 1 PSTO 1 OBE 1
```

### line 843: `e200 etpu regs --cpba 0x40` (values)

```
- dory e200 etpu regs: the nonce slot at CPBA 0x40 reads 0x00000000, not 0xa5081f: that isn't the halted thread's frame (or the stores didn't land), so its words aren't the registers; P holds the nonce now
+ dory e200 etpu regs: the nonce slot at CPBA 0x40 reads 0x00000000, not 0xa5555b: that isn't the halted thread's frame (or the stores didn't land), so its words aren't the registers; P holds the nonce now
```

