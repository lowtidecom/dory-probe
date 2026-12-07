# gdb `load` into code flash (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

N's third list, item 4: vFlashErase/vFlashWrite/vFlashDone in `dory e200 gdbserver`, through the C55 engine
(`flash_c55::flash`), so `load` in gdb programs code flash. The server sends gdb a memory map (user blocks as
flash, blocksize = block size); erase and write only collect, and vFlashDone merges the runs, fills the gaps
with 0xFF, and hands the lot to the same planner `dory flash` uses (erase only what changes, program, read back).

The ELF is C's devb_blink built with `[layout] load = "flash"` (dulse m77-core c57bd96e): one LOAD segment,
0x1340 bytes at 0x0080_0000, RCHW 0x015A_0000 then the entry 0x0080_0008. Sign of life: STEPS at 0x4000_0000
counts up a few times a second. Its MPU table stops Dory's clock check, so after it has run every command takes
`--khz 6000` (C's note, results/mpc5777c-mpu-2026-12). The stock image goes back from
`dulse-bench results/mpc5777c-flash-2026-12/backup/large-0x800000-0x823000.bin`, as that README says.

## Run F1, pre-registered before it ran

`gf1.sh` with `gf1.gdb`, 3 boots, each starting and ending on the stock image (so each `load` erases the stock
image's sectors first, and each restore erases the blink's):

1. `e200 reset`, `status`, `nexus read 0x40000000 16` (control: stock running, SRAM holds its data)
2. `e200 gdbserver`; gdb: `set endian big`, `set remotetimeout 120`, `target remote`, `load devb_blink.elf`,
   `x/2wx 0x800000`, `detach`
3. `flash verify devb_blink.bin 0x00800000` (`--khz 6000` from here on)
4. `e200 reset`, then `nexus read 0x40000000 4` twice a second apart, `status`
5. `flash stock-large.bin 0x00800000 --reset-after`, `flash verify` the same, `status`

| # | Check | Prediction | Control |
|---|---|---|---|
| F1a | gdb `load` | "Loading section .rodata/.text", "Transfer rate", no error; gdb rc 0, server rc 0; the server JSON's flash report says the sectors erased and programmed | the memory map: if gdb doesn't get one, `load` writes with M packets and the flash refuses them (a write error) |
| F1b | `x/2wx 0x800000` in gdb | 0x015a0000 0x00800008 | step 1's stock RCHW word is 0x015A_0000 too, but the second word is 0x0080_0400 |
| F1c | `flash verify` blink | match | none |
| F1d | the blink runs from its RCHW | STEPS at 0x4000_0000 changes between the two reads (counts up); PC in 0x0080_0008..0x0080_1348 | step 1's SRAM word: 0x0081_1800 (stock data), and the stock's PC in its idle loop 0x0081_AB2E-46 |
| F1e | restore | `flash verify` stock matches; PC back in the idle loop 0x0081_AB2E-46 | none |

If a restore fails, stop and say so: the board must not be left without its image.

### Run F1 results (2026-12-06, `nexus-runs/gf-r1`): FAIL, before any flash write

gdb died 0.6 s in, all 3 boots: "Remote communication error. Target disconnected". The server had quit with
"halting at the start: core 1 after the parallel halt: no debug mode after 500ms (OSR 0x241 [MCLK RESET])". On
the stock image Core1 is held in reset, and the gdbserver halts both cores of an MPC5777C when gdb connects, so it
never served at all. Nothing was written: `flash verify` of the blink said 4852 bytes differ, the restore's plan
said "same" (no erase, no program), and the stock image ran (OSR 0x201, SRAM 0x0081_1800) after every boot.

Fix (next commit): the gdbserver reads Core1's OSR first; held in reset, it serves Core0 alone as thread 1 and
says so (`"core1": "held in reset"`). The flash map doesn't depend on it. Test
`e200_gdbserver_with_core1_in_reset` on the new fake `e200z7-c1reset` runs vFlash through that path.

## Run F2, pre-registered before it ran

F1 again with the fixed build (`gf1.sh` unchanged), and the same predictions table, plus: the server JSON says
`"cores": 1` and `"core1": "held in reset"`, and gdb sees one thread.

### Run F2 results (2026-12-06, `nexus-runs/gf-r2`, dory-probe 19f39c9): FAIL, two causes, board fine

The server served Core0 alone (`"cores": 1`, `"core1": "held in reset"`, rc 0), and `load` went through the
flash path: memory map read, `vFlashErase:00800000,00040000`, one `vFlashWrite` from 0x800008, `vFlashDone` OK,
"load size 4920" in about 5.6 s. Then:

1. `flash verify` against the .bin: 8 bytes differ, exactly the RCHW and entry at 0x0080_0000. The ELF's LOAD
   segment starts at 0x0080_0000 and holds them, but no section covers them (`.rodata` is PROGBITS size 0 at
   0x0080_0008, `.text` starts at 0x0080_0008), and gdb loads by section. So the blink had no RCHW and didn't boot
   (x1 = x2 = 0x0081_1800, stale SRAM). That one's dulsec's (told C).
2. gdb's pc write after `load` got E01: gdb sent `P40=00800008`. target.xml puts pc at regnum 64 (powerpc:common's
   place, after f0-f31), so on the wire pc..xer are 64-69, but `p`/`P` indexed the g packet's slots (pc = 32).
   My own test wrote `P20`, which only proved the server agreed with itself. Fixed: `slot()` maps 0-31 and 64-69,
   anything else is E01; tests now use p40/P40/P41.

Restore each boot: the plan erased Large 0 and programmed 71752 bytes in 7.2 s, verify same, OSR 0x201.

## Run F3, pre-registered before it ran

F2 with the p/P fix and `devb_blink-rchw.elf` (in this folder): C's ELF with one change, `.rodata`'s section header
moved to cover the RCHW (addr 0x0080_0000, offset 0x54, size 8; the bytes there are 015A0000 00800008, the
same as the .bin's first 8). `gf3.sh`/`gf3.gdb`, otherwise F1's steps and table, plus: gdb prints "Loading section
.rodata, size 0x8 lma 0x800000" and its pc write gets OK (no "Could not write register"), gdb rc 0; `flash verify`
of the .bin matches; the blink runs from its RCHW (STEPS moving, PC inside 0x0080_0008..0x0080_1348).

### Run F3 results (2026-12-06, `nexus-runs/gf-r3`, dory-probe cc4fc93 build): PASS

All rc 0, three boots, the same each time:

| # | Got | Prediction |
|---|---|---|
| F1a | "Loading section .rodata, size 0x8 lma 0x800000", ".text, size 0x1338 lma 0x800008", "load size 4928", 890-904 bytes/s (5.6-5.7 s for the whole gdb run, erase and program included); pc write accepted; gdb rc 0; server `"cores": 1`, `"core1": "held in reset"`; packets: one vFlashErase (0x800000, 0x40000), two vFlashWrite, vFlashDone | held. The server JSON had no flash report: added after the run (`flashed`, the same lines `monitor flash` gives), tested on the fake only |
| F1b | `x/2wx 0x800000`: 0x015a0000 0x00800008 | held |
| F1c | `flash verify` blink: same | held |
| F1d | STEPS 3 then 5 a second apart (stock control: 0x0081_1800), OSR 0x201 running | held for STEPS; the PC range wasn't read (status running gives OSR only) |
| F1e | restore: Large 0 erased, 71752 bytes programmed, 7.2 s; verify same; OSR 0x201 | held |

So `load` in gdb programs code flash through the C55 engine. It needed C's ELF with a section over the RCHW
(dulsec leaves it in the segment only; told C), and C's own ELF as built still loses the RCHW. The board is on
its stock image.

## Run F4, pre-registered before it ran: C's own rebuilt ELF

C fixed dulsec: every VLE image's ELF gets a `.dulse.head` section (PROGBITS, A) over the words before the first
section, here 0x0080_0000/8 (m77-core, the commit after c57bd96e). `out2/devb_blink.elf`, sha256 a232c83c...7489,
unpatched; its .bin is byte-identical to before (9113f05c...c5c5). `gf4.sh`/`gf4.gdb`, F3's steps and predictions,
with gdb printing "Loading section .dulse.head, size 0x8 lma 0x800000" where F3 printed .rodata.

m77-etpu, meanwhile: P140 (step halts) passed on the G7706 build, all 14 lines (G7707, dulse-bench 64eb8a6c4).

### Run F4 results (2026-12-06, `nexus-runs/gf-r4`): PASS

Every rc 0, three boots: "Loading section .dulse.head, size 0x8 lma 0x800000", then .text, "load size 4928";
`x/2wx` 0x015a0000 0x00800008; `flash verify` same; STEPS 3 then 5; stock restored, verify same, OSR 0x201. So
gdb `load` of a Dulse ELF as dulsec now builds it programs code flash and the image boots from it.

## Run FS1: a Dulse image into a spare block, stock left running (seventeenth list, pre-registered 2026-12-06)

The coordinator asked for `dory flash` end to end with a Dulse-built image in a spare code-flash block: plan,
program, verify, read back, erase, and the stock image untouched and running at the end.

The image: m77-core's devb_crc c1 (`C:/dwt/m77-core-scratch/crc/out/devb_crc.bin`, sha256 77281888...97fe6b2f1, 4928
bytes, the image of dulse-bench results/mpc5777c-loopback-2026-12 C1). It's linked for SRAM at 0x4000_0000 (it runs
with `run-ram`), so here it is bytes in flash and isn't run; running a Dulse image from flash is F1-F3 above, and
that would mean taking the stock image off.

The block: Large 1, 0x0084_0000-0x0087_FFFF (256 KB), the one ecc.md's X1/X2 used and left erased. It isn't one of
the BAM's five RCHW places (0x0080_0000, 0x0002_0000, 0x0003_0000, 0, 0x0001_0000), and the stock image's RCHW at
0x0080_0000 comes first anyway, so nothing written here can change what boots.

`fs1.sh`, 3 rounds, each: `e200 reset`, `status`, SRAM's first 16 bytes over Nexus (the stock's data), `flash
verify` of the stock image (the backup .bin) at 0x0080_0000, the whole of Large 1 read over Nexus (bytes not 0xFF);
`flash plan`, `flash ... --reset-after`, `flash verify`, `e200 read` of the image's bytes compared with the file,
the 16 bytes after it; `status` and SRAM again; `flash erase 0x00840000 --reset-after`, Large 1 read again, the
stock verified again, `status`, `safety`.

| # | Prediction |
|---|---|
| before | OSR 0x201 running, SRAM 0x0081_1800 repeated, stock verify same, Large 1 all 0xFF (0 bytes not 0xFF) |
| plan | Large 1 only: program, no erase (it's blank), 4928 bytes |
| flash | rc 0, a few seconds; nothing outside Large 1 touched |
| verify, read back | same; the read-back file identical to the .bin; the 16 bytes after it 0xFF |
| after flash | OSR 0x201 running the stock (the reset after), SRAM 0x0081_1800 again |
| erase | rc 0; Large 1 all 0xFF again; stock verify same; OSR 0x201; FCCU NORMAL (NCF 17 sets on the erase and program, as H found, and the reset clears it, I think) |

Three erase cycles on Large 1, on top of X1/X2's.

### Run FS1 results (2026-12-06, `nexus-runs/fs1`, dory 696695d in ~/dory-n44)

As predicted, 3 rounds of 3, except one check of mine that never ran. 39 of 42 commands rc 0. The three rc 2s were
the "16 bytes after the image" read: my script passed its address in decimal, which `nexus read` refuses (fixed in
fs1.sh since, not re-run). So that check is missing.

| | Round 1 | Round 2 | Round 3 |
|---|---|---|---|
| before: OSR, SRAM, stock verify, Large 1 | 0x201, 0x0081_1800 x4, same (143360 bytes, 1.2 s), 0 bytes not 0xFF | same | same |
| plan | program only, Large 1, 616 doublewords | same | same |
| flash | 0.2 s: read 0.05, erase 0, program 0.15 (39 quad pages), read back 0.05; verified | same | same |
| verify / read back | same / identical (sha256 77281888...) | same / identical | same / identical |
| after flash: OSR, SRAM | 0x201, 0x0081_1800 | same | same |
| erase --reset-after | 3.06 s, MCR 0x600 | 3.04 s | 3.12 s |
| Large 1 after / stock verify / OSR | 0 not 0xFF / same / 0x201 | same | same |
| FCCU | NORMAL; NCF 42 and 43 only, as SF2 | same | same |

- The stock image was never touched: its 143,360 bytes verified the same before and after every round, and it ran
  (OSR 0x201, its data in SRAM) after each `flash` and each `erase`, both of which reset into debug first and reset
  running at the end.
- No NCF 17 by the time `safety` read, after the erase. The reset after clears it, I think; nothing here shows
  whether it set, since `safety` only ran at the end.
- The image is a RAM build, so it only went in as bytes. A Dulse image that boots from flash is F1-F3.

## Run FS1b: FS1 again with the "after" read fixed (eighteenth list, pre-registered 2026-12-07)

`fs1.sh` as fixed (the address in hex), same image, same block, 3 rounds. Predictions as FS1, and the check FS1
missed: the 16 bytes after the image (0x0084_1340) read 0xFF in every round, so the program wrote only the image.

### Run FS1b results (2026-12-07, `nexus-runs/fs1b`, dory ea9ef3f in ~/dory-n45)

As predicted, 3 rounds of 3, every command rc 0. The check FS1 missed: the 16 bytes at 0x0084_1340, just after the
image, read 0xFFFF_FFFF x4 in every round, so the program wrote the image's 4928 bytes and nothing past them. The
rest as FS1: plan program-only, read back identical (sha256 77281888...), erase 3.06-3.12 s, Large 1 blank after,
the stock image verified the same and running (OSR 0x201, its data in SRAM) before and after every round, FCCU
NORMAL. Nine erase cycles on Large 1 from FS1 and FS1b together.
