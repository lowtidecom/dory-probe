# guide-check

doc docs/mpc5777c.md, plan guide-check.plan, 87 examples

| guide line | example | result | file |
|---|---|---|---|
| 72 | `e200 doctor` | values (rc 0) | 002-run.txt |
| 89 | `e200 status` | same (rc 0) | 003-run.txt |
| 91 | `e200 id` | drift (rc 0) | 004-run.txt |
| 104 | `e200 clocks` | values (rc 0) | 005-run.txt |
| 114 | `e200 pins 193,445,EMIOS14` | same (rc 0) | 006-run.txt |
| 127 | `e200 peek 0x00800000 4` | same (rc 0) | 007-run.txt |
| 133 | `e200 nexus read 0x40000000 16` | same (rc 0) | 008-run.txt |
| 145 | `e200 nexus reg 9` | values (rc 0) | 009-run.txt |
| 157 | `e200 safety` | same (rc 0) | 010-run.txt |
| 174 | `e200 safety --ncf-table fccu_ncf-64a9b99f.toml` | same (rc 0) | 011-run.txt |
| 190 | `e200 safety --watch --seconds 3` | same (rc 0) | 012-run.txt |
| 207 | `e200 safety inject 0 --reaction alarm` | drift (rc 0) | 038-run.txt |
| 213 | `e200 safety inject 0` | same (rc 0) | 039-run.txt |
| 238 | `e200 halt` | values (rc 0) | 024-run.txt |
| 240 | `e200 regs` | values (rc 0) | 025-run.txt |
| 248 | `e200 spr srr1` | same (rc 0) | 026-run.txt |
| 250 | `e200 faults` | values (rc 0) | 027-run.txt |
| 264 | `e200 step 3` | values (rc 0) | 028-run.txt |
| 274 | `e200 once 0x02` | same (rc 0) | 029-run.txt |
| 276 | `e200 exec 0x1BFFD000` | values (rc 0) | 030-run.txt |
| 283 | `e200 break 0x0081ab2e` | same (rc 0) | 031-run.txt |
| 286 | `e200 breaks` | same (rc 0) | 032-run.txt |
| 288 | `e200 go` | same (rc 0) | 033-run.txt |
| 290 | `e200 wait --seconds 2` | same (rc 0) | 034-run.txt |
| 292 | `e200 clear` | same (rc 0) | 035-run.txt |
| 294 | `e200 go` | same (rc 0) | 036-run.txt |
| 305 | `e200 watchpoint 0x40040000 --write` | same (rc 0) | 071-run.txt |
| 308 | `e200 wait --seconds 2` | same (rc 0) | 072-run.txt |
| 315 | `e200 set-spr sprg0 0x12345678` | same (rc 0) | 048-run.txt |
| 317 | `e200 spr sprg0` | same (rc 0) | 049-run.txt |
| 319 | `e200 set-pc 0x40000000` | same (rc 0) | 050-run.txt |
| 327 | `e200 sample 0x40040004 0x40040008 --count 4 --seconds 1` | values (rc 0) | 069-run.txt |
| 337 | `e200 capture 0x40040000 --count 4 --seconds 5` | values (rc 0) | 070-run.txt |
| 356 | `e200 count --insns --seconds 1` | values (rc 0) | 013-run.txt |
| 361 | `e200 count --irqs --seconds 1` | values (rc 0) | 014-run.txt |
| 365 | `e200 pmc --events cycles,insns,loads,stores --seconds 1` | values (rc 0) | 015-run.txt |
| 379 | `e200 pcfifo` | same (rc 0) | 016-run.txt |
| 383 | `e200 profile --samples 2000 --gap-ms 0` | drift (rc 0) | 017-run.txt |
| 395 | `e200 top --samples 100` | values (rc 0) | 018-run.txt |
| 410 | `e200 dis --count 8` | same (rc 0) | 019-run.txt |
| 426 | `e200 nexus watch 0x40040004 --write --seconds 2` | same (rc 0) | 068-run.txt |
| 436 | `e200 nexus bus-watch 0x400019b4 --write --seconds 2` | values (rc 3) | 020-run.txt |
| 453 | `e200 edma` | same (rc 0) | 021-run.txt |
| 470 | `e200 coverage --elf bench/mpc5777c/cov/devb-stock2.elf --walk bench/mpc5777c/cov/stock2-walk.json --seconds 5` | drift (rc 0) | 022-run.txt |
| 495 | `e200 reset --halt` | same (rc 0) | 040-run.txt |
| 499 | `e200 reset` | same (rc 0) | 041-run.txt |
| 508 | `e200 poke 0x4007f000 0x11223344 0x55667788 0xcafef00d` | same (rc 0) | 043-run.txt |
| 512 | `e200 peek 0x4007f000 3` | same (rc 0) | 044-run.txt |
| 516 | `e200 nexus write 0x4007f000 0x01020304 0x05060708` | same (rc 0) | 045-run.txt |
| 519 | `e200 load devb_dual_long.bin --at 0x40000000` | values (rc 0) | 046-run.txt |
| 521 | `e200 read 0x40000000 32` | same (rc 0) | 047-run.txt |
| 533 | `e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off` | values (rc 0) | 062-run.txt |
| 543 | `e200 stub --image stub_devb_img.json rsr sysdiv stm:1000` | values (rc 0) | 052-run.txt |
| 556 | `e200 trace devb_dual_long.bin --at 0x40000000 --steps 8 --out trace.json` | values (rc 0) | 075-run.txt |
| 566 | `e200 status --both` | same (rc 0) | 063-run.txt |
| 569 | `e200 safety --clear-ncf 42` | same (rc 0) | 064-run.txt |
| 574 | `e200 profile --cpu 1 --samples 500` | values (rc 0) | 065-run.txt |
| 580 | `e200 nexus read 0x40040000 16 --cpu 1` | values (rc 0) | 066-run.txt |
| 586 | `e200 top --samples 100` | values (rc 0) | 067-run.txt |
| 610 | `flash verify large-0x800000-0x823000.bin 0x00800000` | drift (rc 0) | 053-run.txt |
| 613 | `flash plan devb_crc-c1.bin 0x00840000` | drift (rc 0) | 054-run.txt |
| 618 | `flash devb_crc-c1.bin 0x00840000 --reset-after` | drift (rc 0) | 055-run.txt |
| 626 | `flash erase 0x00840000 --reset-after` | drift (rc 0) | 056-run.txt |
| 639 | `flash crc 4096 --at 0x00800000 --file large-0x800000-0x823000.bin --reset-after` | same (rc 1) | 057-run.txt |
| 649 | `e200 reset --halt` | same (rc 0) | 058-run.txt |
| 651 | `e200 ecc-inject 0x00840100 --first 55555555_55555555 --second AAAAAAAA_AAAAAAAA` | same (rc 0) | 059-run.txt |
| 679 | `e200 etpu id` | same (rc 0) | 078-run.txt |
| 684 | `e200 etpu status --engine c` | same (rc 0) | 079-run.txt |
| 697 | `e200 etpu profile --engine c --samples 5000 --names set2_names.h` | drift (rc 0) | 080-run.txt |
| 712 | `e200 etpu profile --engine c --samples 100` | same (rc 1) | 023-run.txt |
| 720 | `e200 etpu halt --engine c` | values (rc 0) | 081-run.txt |
| 726 | `e200 etpu go --engine c` | same (rc 0) | 082-run.txt |
| 738 | `e200 etpu break 0x804 --wait 1` | same (rc 3) | 093-run.txt |
| 745 | `e200 etpu break --clear` | same (rc 0) | 094-run.txt |
| 748 | `e200 etpu break 0x800 --wait 1` | same (rc 0) | 095-run.txt |
| 755 | `e200 etpu step 3` | same (rc 0) | 096-run.txt |
| 770 | `e200 etpu go --to 0x800 --wait 1` | drift (rc 0) | 101-run.txt |
| 777 | `e200 etpu go --to 0x804 --wait 1` | drift (rc 3) | 103-run.txt |
| 792 | `e200 etpu go --data 0xffe08180 --engine c --wait 2` | same (rc 0) | 083-run.txt |
| 799 | `e200 etpu go --data 0x18c --engine c --wait 2` | drift (rc 3) | 085-run.txt |
| 812 | `e200 etpu regs` | same (rc 0) | 098-run.txt |
| 826 | `e200 etpu regs --cpba 0x40` | values (rc 1) | 097-run.txt |
| 840 | `e200 etpu force 0xf7c0407f --engine c` | drift (rc 0) | 087-run.txt |
| 853 | `e200 etpu cbi on --engine c` | same (rc 0) | 089-run.txt |
| 859 | `e200 etpu cbi off --engine c` | same (rc 0) | 090-run.txt |
| 952 | `e200 status` | skipped: Sick Core: needs a core left on a slow clock, which the guide says wasn't redone |  |
| 955 | `e200 reset --halt` | skipped: Sick Core, as above |  |

counts: 13 drift, 48 same, 2 skipped, 24 values

### line 72: `e200 doctor` (values)

```
- 8. fast-path  ok    engine reads match: 42755 B/s against 6772 B/s one word at a time
+ 8. fast-path  ok    engine reads match: 42219 B/s against 6726 B/s one word at a time
```

### line 91: `e200 id` (drift)

```
--- guide
+++ board
@@ -2,3 +2,3 @@
 OnCE JTAG ID #, OSR # [MCLK]
-SIU MIDR# # MIDR# #: MPC#?#, reserved package code, # KB flash, major mask # minor mask #
+SIUL MIDR# # MIDR# #: MPC#?#, reserved package code, # KB flash, major mask # minor mask #
 PFLASH PFCR# #
```

### line 104: `e200 clocks` (values)

```
- crystal: measured 39.99 MHz, agrees with the 40.00 MHz taken
+ crystal: measured 39.98 MHz, agrees with the 40.00 MHz taken
```

### line 145: `e200 nexus reg 9` (values)

```
- Nexus register 0x09: 0xffe00290 (OSR 0x201 [MCLK])
+ Nexus register 0x09: 0x40000000 (OSR 0x201 [MCLK])
```

### line 207: `e200 safety inject 0 --reaction alarm` (drift)

```
--- guide
+++ board
@@ -3,3 +3,3 @@
 configuration put back as found (NCF_E, NCF_TOE, IRQ_ALARM_EN, NCFS_CFG, NCF_TO)
+the alarm ran out into Fault before Dory's clear (NCF_TO # IRC cycles, ~# ms; the fake-to-clear batch took # us)
 (FCCU_TRANS_LOCK was written with its unlock key, #, to get into CONFIG; it resets locked and stays unlocked until the next reset)
-the alarm ran out into Fault before Dory's clear (NCF_TO # IRC cycles, ~# ms; the fake-to-clear batch took # us)
```

### line 238: `e200 halt` (values)

```
- pc 0x0081ab42  ir 0x1827a800  msr 0x00009000  ctl 0x00000002  wbbr 0x00000000 0x28200000
+ pc 0x0081ab2e  ir 0x50ed8030  msr 0x00009000  ctl 0x00000002  wbbr 0x00000000 0x28200000
```

### line 240: `e200 regs` (values)

```
- pc 0x0081ab42  ir 0x1827a800  msr 0x00009000  ctl 0x00000002  wbbr 0x00000000 0x28200000
+ pc 0x0081ab2e  ir 0x50ed8030  msr 0x00009000  ctl 0x00000002  wbbr 0x00000000 0x28200000
- r4  0x00000010  r5  0x00000001  r6  0x00000589  r7  0x00000000
+ r4  0x00000010  r5  0x00000001  r6  0x000054d6  r7  0x00000000
- cr 0x44200000  lr 0x0081ab0e  ctr 0x0081456e  xer 0x20000000
+ cr 0x42200000  lr 0x0081ab0e  ctr 0x0081456e  xer 0x20000000
```

### line 250: `e200 faults` (values)

```
- pc 0x0081ab42 (somewhere unmapped), msr 0x00009000
+ pc 0x0081ab2e (somewhere unmapped), msr 0x00009000
```

### line 264: `e200 step 3` (values)

```
- pc 0x0081ab46  ir 0x7a16ffe8  msr 0x00009000  ctl 0x00000002  wbbr 0x00000000 0x28200000
+ pc 0x0081ab32  ir 0x7a12000e  msr 0x00009000  ctl 0x00000002  wbbr 0x00005569 0x28200000
- pc 0x0081ab2e  ir 0x50ed8030  msr 0x00009000  ctl 0x00000002  wbbr 0x00000000 0x28200000
+ pc 0x0081ab36  ir 0x06670000  msr 0x00009000  ctl 0x00000002  wbbr 0x00005569 0x28200000
- pc 0x0081ab32  ir 0x7a12000e  msr 0x00009000  ctl 0x00000002  wbbr 0x0000063f 0x28200000
+ pc 0x0081ab38  ir 0x7c9d3840  msr 0x00009000  ctl 0x00000002  wbbr 0x00000093 0x28200000
```

### line 276: `e200 exec 0x1BFFD000` (values)

```
- 0x1bffd000 (VLE) ran: WBBRlow 0x40001ee7, pc 0x0081ab36, ctl 0x00000002 (OSR 0x209 [MCLK DEBUG])
+ 0x1bffd000 (VLE) ran: WBBRlow 0x40001ee7, pc 0x0081ab3c, ctl 0x00000002 (OSR 0x209 [MCLK DEBUG])
```

### line 327: `e200 sample 0x40040004 0x40040008 --count 4 --seconds 1` (values)

```
- 0.006 s  0x00007fcc  0x00008076
+ 0.006 s  0x00028e33  0x00028e31
- 0.266 s  0x0000b031  0x0000b299
+ 0.266 s  0x0002bea3  0x0002bfcd
- 0.527 s  0x0000e0a5  0x0000e3d2
+ 0.525 s  0x0002ef1b  0x0002f0fa
- 0.787 s  0x00011119  0x00011446
+ 0.786 s  0x00031f8f  0x000322ab
```

### line 337: `e200 capture 0x40040000 --count 4 --seconds 5` (values)

```
- 0.003 s  hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x000100bb
+ 0.004 s  hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x0006ed0a
- 0.009 s  hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x000100bd
+ 0.009 s  hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x0006ed0c
- 0.014 s  hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x000100bf
+ 0.014 s  hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x0006ed0e
- 0.019 s  hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x000100c1
+ 0.019 s  hit: pc=0x4000037e lr=0x40000270 [0x40040000] = 0x0006ed10
```

### line 356: `e200 count --insns --seconds 1` (values)

```
- 0.251 s       2373981  (read with the core running)
+ 0.251 s       2375171  (read with the core running)
- 0.503 s       4752068  (read with the core running)
+ 0.503 s       4754277  (read with the core running)
- 0.754 s       7129862  (read with the core running)
+ 0.754 s       7133778  (read with the core running)
- 9470635 events in 1.004 s (9437554 a second), the core halted only to set up and to read the end
+ 9472999 events in 1.004 s (9436713 a second), the core halted only to set up and to read the end
```

### line 361: `e200 count --irqs --seconds 1` (values)

```
- 1001 events in 1.004 s (997 a second), the core halted only to set up and to read the end
+ 1002 events in 1.003 s (999 a second), the core halted only to set up and to read the end
```

### line 365: `e200 pmc --events cycles,insns,loads,stores --seconds 1` (values)

```
- 50021404  cycles (49858076 a second)
+ 50036578  cycles (49841476 a second)
- 9469203  insns (9438285 a second)
+ 9472093  insns (9435160 a second)
- 2365895  loads (2358170 a second)
+ 2366618  loads (2357390 a second)
- 8376  stores (8349 a second)
+ 8376  stores (8343 a second)
- in 1.003 s, the core halted only to set up and to read the end; the registers put back
+ in 1.004 s, the core halted only to set up and to read the end; the registers put back
```

### line 383: `e200 profile --samples 2000 --gap-ms 0` (drift)

```
extra lines on the board:
+   0x0081a914      5    0.2%  Large
+   0x0081ab42      1    0.1%  Large
```

### line 395: `e200 top --samples 100` (values)

```
- 100 samples in 0.28 s, looped on the probe (2825 us a pass), nothing halted for them
+ 100 samples in 0.28 s, looped on the probe (2811 us a pass), nothing halted for them
```

### line 436: `e200 nexus bus-watch 0x400019b4 --write --seconds 2` (values)

```
- nothing moved in 2 s (146 polls)
+ nothing moved in 2 s (151 polls)
```

### line 470: `e200 coverage --elf bench/mpc5777c/cov/devb-stock2.elf --walk bench/mpc5777c/cov/stock2-walk.json --seconds 5` (drift)

```
--- guide
+++ board
@@ -5,5 +5,115 @@
 # #
-...
+# #
+# #
+# IVOR#_#c#
+# IVOR#_#ee
+# IVOR#_#a#c
+# IVOR#_#a#
+# IVOR#_#af#
+# IVOR#_#b#
+# IVOR#_#b#c
+# IVOR#_#b#a
+# IVOR#_#bd#
+# IVOR#_#c#
+# IVOR#_#c#
+# IVOR#_#c#e
+# IVOR#_#c#
+# IVOR#_#cd#
+# IVOR#_#d#
+# IVOR#_#d#a
+# IVOR#_#d#
+# IVOR#_#dae
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
+# #
 ran, but the walk says it can't be reached (#):
-# #: Core# # reads, Core# #
 # #: Core# # reads, Core# #
@@ -12,2 +122,4 @@
 # _start: Core# #, Core# #
-...
+# IVOR#_#ab#: Core# #, Core# #
+# #: Core# #, Core# #
+# #: Core# #, Core# #
```

### line 519: `e200 load devb_dual_long.bin --at 0x40000000` (values)

```
- 4864 bytes at 0x40000000: written in 0.55 s (8804 B/s), read back in 0.11 s (43696 B/s), same
+ 4864 bytes at 0x40000000: written in 0.56 s (8719 B/s), read back in 0.11 s (43693 B/s), same
```

### line 533: `e200 run-ram devb_dual_long.bin --at 0x40000000 --swt-off` (values)

```
- 4864 bytes at 0x40000000, read back (0.64 s)
+ 4864 bytes at 0x40000000, read back (0.66 s)
```

### line 543: `e200 stub --image stub_devb_img.json rsr sysdiv stm:1000` (values)

```
- MPC5777C on MPC5777C-DEVB: 428 bytes at 0x40010000 (938 ms)
+ MPC5777C on MPC5777C-DEVB: 428 bytes at 0x40010000 (949 ms)
- rsr -> 0x40008080 (1073774720) in 8 ms
+ rsr -> 0x40008080 (1073774720) in 9 ms
- sysdiv -> 0x00000010 (16) in 7 ms
+ sysdiv -> 0x00000010 (16) in 8 ms
- stm:1000 -> 0x0000ea91 (60049) in 15 ms
+ stm:1000 -> 0x0000ea91 (60049) in 16 ms
```

### line 556: `e200 trace devb_dual_long.bin --at 0x40000000 --steps 8 --out trace.json` (values)

```
- 8 steps recorded to trace.json: 8 steps (13.1 ms a step)
+ 8 steps recorded to trace.json: 8 steps (13.0 ms a step)
```

### line 574: `e200 profile --cpu 1 --samples 500` (values)

```
- 0x40000496    310   62.0%  SRAM
+ 0x40000496    303   60.6%  SRAM
- 0x40000460    162   32.4%  SRAM
+ 0x40000460    164   32.8%  SRAM
- 0x40000484     28    5.6%  SRAM
+ 0x40000484     33    6.6%  SRAM
```

### line 580: `e200 nexus read 0x40040000 16 --cpu 1` (values)

```
- 0x40040000: 0x0003d554
+ 0x40040000: 0x0003ccbb
- 0x40040004: 0x0001eac2
+ 0x40040004: 0x0001e676
- 0x40040008: 0x0001eacf
+ 0x40040008: 0x0001e684
```

### line 586: `e200 top --samples 100` (values)

```
- 100 samples in 0.28 s, looped on the probe (2819 us a pass), nothing halted for them
+ 100 samples in 0.28 s, looped on the probe (2827 us a pass), nothing halted for them
- 0x40000324     27   27.0%  SRAM
+ 0x40000348     22   22.0%  SRAM
- 0x40000348     16   16.0%  SRAM
+ 0x40000324     21   21.0%  SRAM
- IDLER 0x00816a2a --> 0x0091d515
+ IDLER 0x00df3477 --> 0x00ef9e70
```

### line 610: `flash verify large-0x800000-0x823000.bin 0x00800000` (drift)

```
--- guide
+++ board
@@ -1,2 +1,2 @@
+# bytes at # are the file's (# s, over Nexus)
 part mpc#c (IDCODE #)
-# bytes at # are the file's (# s, over Nexus)
```

### line 613: `flash plan devb_crc-c1.bin 0x00840000` (drift)

```
--- guide
+++ board
@@ -1,2 +1 @@
-part mpc#c (IDCODE #)
 mpc#c: # bytes at #
@@ -4 +3,2 @@
 nothing written; to write it: dory flash devb_crc-c#.bin #
+part mpc#c (IDCODE #)
```

### line 618: `flash devb_crc-c1.bin 0x00840000 --reset-after` (drift)

```
--- guide
+++ board
@@ -1,2 +1 @@
-part mpc#c (IDCODE #)
 core halted at reset, SWT off (SWT_CR #)
@@ -7 +6,2 @@
 reset, running (OSR # [])
+part mpc#c (IDCODE #)
```

### line 626: `flash erase 0x00840000 --reset-after` (drift)

```
--- guide
+++ board
@@ -1,2 +1 @@
-part mpc#c (IDCODE #)
 core halted at reset, SWT off (SWT_CR #)
@@ -4 +3,2 @@
 reset, running (OSR # [])
+part mpc#c (IDCODE #)
```

### line 697: `e200 etpu profile --engine c --samples 5000 --names set2_names.h` (drift)

```
--- guide
+++ board
@@ -8,2 +8,2 @@
 ch# CFS # CAM # #% of samples
-waiting (CPSSR): ch# #%, ch# #%, ch# #%, ch# #%, ch# #%
+waiting (CPSSR): ch# #%, ch# #%, ch# #%, ch# #%, ch# #%, ch# #%
```

### line 720: `e200 etpu halt --engine c` (values)

```
- CFSR 0x10000027: V 0 N 0 C 0 Z 1 MV 0 MN 0 MC 0 MZ 0 TDL1 0 TDL2 0 MRL1 0 MRL2 0 LSR 0 SMLCK 0 FM 0 SRI 0 HSR 0 FLAG0 0 FLAG1 0 MRLE1 0 MRLE2 0 ITDL1 0 ITDL2 0 IMRL1 1 IMRL2 0 PSS 0 PSTI 1 PSTO 1 OBE 1
+ CFSR 0x1000002f: V 0 N 0 C 0 Z 1 MV 0 MN 0 MC 0 MZ 0 TDL1 0 TDL2 0 MRL1 0 MRL2 0 LSR 0 SMLCK 0 FM 0 SRI 0 HSR 0 FLAG0 0 FLAG1 0 MRLE1 0 MRLE2 0 ITDL1 0 ITDL2 0 IMRL1 1 IMRL2 0 PSS 1 PSTI 1 PSTO 1 OBE 1
```

### line 770: `e200 etpu go --to 0x800 --wait 1` (drift)

```
--- guide
+++ board
@@ -1,2 +1,2 @@
-halted at microPC # (breakpoint #, cleared)
+halted at microPC #, before microPC # (breakpoint #, cleared)
 eTPU_A (NDEDI ENGINE#): halted
```

### line 777: `e200 etpu go --to 0x804 --wait 1` (drift)

```
--- guide
+++ board
@@ -1,2 +1,2 @@
-no halt at # in # s (breakpoint # cleared, the engine left running)
+no halt for microPC # in # s (breakpoint # cleared, the engine left running)
 eTPU_A (NDEDI ENGINE#): running
@@ -5,2 +5,2 @@
 (microPC and CFSR read # unless halted)
-dory # etpu go: no halt at microPC # in # s
+dory # etpu go: no halt for microPC # in # s
```

### line 799: `e200 etpu go --data 0x18c --engine c --wait 2` (drift)

```
extra lines on the board:
+ eTPU_C (NSEDI ENGINE1): running
+ DC 0x00000000 
+ DS 0x00000000 
+ (microPC and CFSR read 0 unless halted)
+ dory e200 etpu go: no halt for a write to SDM 0x018c in 2 s
```

### line 826: `e200 etpu regs --cpba 0x40` (values)

```
- dory e200 etpu regs: the nonce slot at CPBA 0x40 reads 0x00000000, not 0xa5081f: that isn't the halted thread's frame (or the stores didn't land), so its words aren't the registers; P holds the nonce now
+ dory e200 etpu regs: the nonce slot at CPBA 0x40 reads 0x00000000, not 0xa5de23: that isn't the halted thread's frame (or the stores didn't land), so its words aren't the registers; P holds the nonce now
```

### line 840: `e200 etpu force 0xf7c0407f --engine c` (drift)

```
--- guide
+++ board
@@ -2,5 +2,5 @@
 eTPU_C (NSEDI ENGINE#): halted
-DC # DBE SS
-DS # DBS SSS
+DC # DBE DBR
+DS # DBS
 microPC #
-...
+CFSR #: V # N # C # Z # MV # MN # MC # MZ # TDL# # TDL# # MRL# # MRL# # LSR # SMLCK # FM # SRI # HSR # FLAG# # FLAG# # MRLE# # MRLE# # ITDL# # ITDL# # IMRL# # IMRL# # PSS # PSTI # PSTO # OBE #
```

