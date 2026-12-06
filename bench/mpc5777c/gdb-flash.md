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
