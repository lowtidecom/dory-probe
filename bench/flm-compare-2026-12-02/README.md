# ST's FLM vs ours

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

This is docs/141 §141.6, and G7200 in dulse-bench GAPS.md. The question was whether ST's own flash routine does the same job as `parts/flash/stm32f4.flm` when `dory flash` drives both. The FLMs came from Keil.STM32F4xx_DFP 3.1.1, downloaded from keil.com on 2026-12-02 with the owner's OK and kept in `C:\dev\dulselang\ref_docs\keil-stm32f4xx-dfp-3.1.1` (not committed). The pack's sha256 is `345231106fe697df24bbe9133aeeec1b0383d7891c4adf4f47bbb8b478e9f2f0`.

| board | Dory | ST's FLM | its sha256 |
|---|---|---|---|
| NUCLEO-F429ZI | D63AAE3CF3F431C4 | STM32F4xx_2048.FLM | 5b1004228a16b105... |
| owner's F407VGT6 | D862B9E03D302176 | STM32F4xx_1024.FLM | d4633bb9fe961e95... |

None of the `_OPT` FLMs were pulled out of the pack, let alone run.

## First, it didn't load

dory refused every Keil FLM with "no DevDsc section". Keil calls the section holding the `FlashDevice` table `DevDscr`. I'd built ours with `DevDsc`, so our own tests passed against our own mistake (G7206). dory now finds the table by its `FlashDevice` symbol, whatever the section is called, and ours is renamed to `DevDscr` to match. That rename changes our routine's sha256, so the plan hashes in four goldens changed too (re-blessed, nothing else moved). There's a test that renames the section, and it fails if you put the by-name lookup back.

The fake bench can parse and plan with ST's file, but it can't run it: the fake only knows our routine's code. So the running part is board-only.

## What was run

`bench_stflm.sh f429|f407` runs the whole thing under the board's lock (`set -C`, aborts if held) with `--probe` on every call:

1. A full flash backup, read twice and compared.
2. For each routine (ours, then ST's via `--routine`) and each region:
   * erase
   * program a random image onto blank
   * the same image again (should skip)
   * a different image (erase+program)
   * verify
   * read back
   * an all-0xFF image (erase-only)
   * read back, which should be blank
3. Put the whole backup back with our routine, read it all again and compare.

The regions:

* F429: sectors 2-3 (2 x 16 KB), sector 11 (128 KB), and sector 12 in bank 2 (16 KB).
* F407: sector 4 (64 KB) and sector 11 (128 KB). Its blink in sector 0 was left alone, and verified before and after.

Every step exited 0 on both boards (55 runs on the F429, 41 on the F407). Every read-back was equal, and every blank was blank. Both restores came back equal:

* F429: `82e09031...`, the same as this morning's backup.
* F407: `5c874110...`, with the blink verified at the end.

Both boards were reset and left running.

## Times

Times are from dory's JSON report, in seconds. Full tables are in `f429/table.md` and `f407/table.md`, with every run's JSON under `json/`.

| board | region | ours erase | ST erase | ours program | ST program |
|---|---|---|---|---|---|
| F429 | 2 x 16 KB | 0.41 | 0.69 | 0.25 | 0.56 |
| F429 | 128 KB | 0.92 | 1.85 | 0.73 | 2.20 |
| F429 | 16 KB, bank 2 | 0.21 | 0.36 | 0.17 | 0.29 |
| F407 | 64 KB | 0.54 | 1.01 | 0.40 | 1.08 |
| F407 | 128 KB | 1.01 | 1.96 | 0.71 | 2.15 |

Verify is the same for both (it's dory's read, not the routine's), and so are the skips.

## Why ST's is slower

I disassembled `EraseSector` and `ProgramPage` from the 2048 FLM to check.

* Erase: ST's `EraseSector` writes CR with SER and the SNB but leaves PSIZE at 0, so it erases x8. That's allowed at any VDD, and RM0090 has it take about twice as long, which is what we see. Ours erases x32, which is only allowed at 2.7-3.6 V. The NUCLEO and the owner's board are both at 3.3 V, but nothing in the part file says so (G7208).
* Program: ST's `ProgramPage` is x32 (CR = 0x201), the same as ours. But its `FlashDevice` says 1 KB pages where ours says 16 KB, so dory calls it 16 times as often, and each call is a debug round trip. That's my guess for the 2-3x. I didn't separate it out from the watchdog kicks below.
* Watchdog: every busy wait in ST's routine writes 0xAAAA to IWDG_KR, and its `Init` has the 0x5555/0xFFF reload setup in its literal pool. Ours never feeds the IWDG. On a part whose watchdog runs from reset (WDG_SW = 0), a 128 KB erase of ours would probably be cut by a watchdog reset. DBG_IWDG_STOP doesn't help, as the core is running the routine (G7207). I didn't read either board's option bytes to see how they're set.

Docs/141 also asked what each routine does when `Init` gets the wrong clock. I didn't run that.
