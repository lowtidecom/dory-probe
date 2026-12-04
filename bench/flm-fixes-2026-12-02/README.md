# G7207/G7208 fixes on the bench

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

This is the same run as `../flm-compare-2026-12-02` (see its README for the steps), redone after the watchdog and supply fixes. There's one more row per board: ours at `--vdd 2000`, which picks `stm32f4-x8.flm`. Both boards are at 3.3 V, so x8 is in spec there; that row only checks that the x8 routine works on silicon. `bench_fixes.sh f429|f407` is the script, and `table.md` in each folder has every step's times.

Every step exited 0 (79 runs on the F429, 57 on the F407). All read-backs were equal and all blanks blank.

* F429: put back to `82e09031...`.
* F407: put back to `5c874110...`, blink verified before and after, and reset.

Erase and program of one 128 KB sector, in seconds:

| board | ours x32 erase | ours x8 erase | ST erase | ours x32 program | ours x8 program | ST program |
|---|---|---|---|---|---|---|
| F429 | 0.92 | 1.97 | 1.97 | 0.75 | 2.55 | 2.18 |
| F407 | 1.01 | 1.96 | 1.96 | 0.75 | 2.43 | 2.14 |

Ours at x8 erases exactly as fast as ST's, which settles that the 2x erase gap was PSIZE. Our x32 times are the same as before the fix, so feeding the watchdog in the busy waits costs nothing you can see. The x8 program is slower than ST's (byte writes vs ST's words), which is the price of being in spec below 2.7 V.

DBG_IWDG_STOP (`[flash] setup`) was set and put back on every F407 command. The F429 already had it set from some earlier session (DBGMCU_APB1_FZ reads 0x06E019FF, and these only clear on power-on), so dory had nothing to change there.

Neither board has the IWDG running, so the watchdog half of the fix is tested on the fake only (`host/src/flash.rs`, the two `*_watchdog_*` tests).
