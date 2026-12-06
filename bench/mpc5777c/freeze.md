# MPC5777C-DEVB: which timers count while Core0 is halted (pre-registered 2026-12-06)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of this ran. N's sixth list, item 4. The table goes to M (operating modes), not into the model.

What dulse's model says now (m77-model 5c41abe9, hw/docs/mpc5777c/ledger): STM.CR.FRZ and PIT.MCR.FRZ "stopped when
the device enters debug mode"; eMIOS freezes a channel with MCR.FRZ AND the channel's FREN; DECFILTER's FRZ needs
FREN too; the eTPU has no FRZ (its halt is its own debugger's, which the walk can't see); SWT_A's reset CR has FRZ
set. Nowhere does it say what 'debug mode' is on a two-core part: is Core0's halt alone enough? That's what this
measures, with Core1 held in reset.

`fz1.sh` + `fz1.py`, dory ~/dory-n27 (this commit), `--khz 6000`, 3 boots. Each boot: `reset --halt`, `run-ram
nexus-loop.bin --swt-off` (Core0 only, in a loop; Core1 stays in reset). Then for each timer, FRZ 1 then FRZ 0:
set it up over Nexus with Core0 running, read the counter twice 0.3 s apart (the running rate), `e200 halt`, read
it twice 1.0 s apart (the halted rate), `e200 go`, read once more, turn the timer off. Ratio = halted rate / running
rate, by the host's clock at each read (each read is a whole dory process, so about +-0.1 s on the times).

| Timer | Set-up | FRZ 1: prediction | FRZ 0: prediction |
|---|---|---|---|
| PIT CVAL0 | MCR FRZ, LDVAL0 0xFFFF_FFFF, TCTRL0 TEN | ratio < 0.02 (frozen) | ratio 0.8-1.2 |
| STM CNT | CR TEN (+ FRZ), CPS 0 | < 0.02 | 0.8-1.2 |
| SWT_A CO | TO 0xFFFF_FFFF, CR 0xFF00_004B (ITR, CSL, FRZ, WEN) or 0x49 | < 0.02 | 0.8-1.2 |
| eMIOS_0 CNT0 | MCR GPREN, GPRE 255 (+ FRZ); ch0 MC up, internal clock, BSL 3, /4 (+ FREN) | < 0.02 | 0.8-1.2 |
| eTPU_A TCR1 | TBCR_ENG1 TCR1CTL 2, TCR1P 255; MCR GTBE. No FRZ, so both runs the same | 0.8-1.2 (I think the eTPU doesn't stop for a core's halt) | 0.8-1.2 |

My guess for the open question: Core0's halt alone freezes them (the FRZ request comes from the halted core's
debug output). If FRZ 1 gives ratio ~1 for all four, it doesn't, and that's the finding.

A set-up that doesn't count while running (rate 0) is a failed set-up, not a result: I'll say so, not score it.
The eMIOS and eTPU bit positions are from memory of the eMIOS200/eTPU2 layout (the SVD lacks eMIOS MCR and eTPU
MCR fields), so those two are the likeliest to fail that way.

DECFILTER isn't in the table: it has no free-running counter to watch (FINTCNT/CINTCNT move with input samples), so
this probe can't say whether it freezes. Left for a probe that feeds it.

Every boot ends with each timer off, and the last with `e200 reset` to the stock image, OSR 0x201. SWT_A: ITR is
set and TO is 268 s at 16 MHz, so it can't fire in the ~2 s it's on.
