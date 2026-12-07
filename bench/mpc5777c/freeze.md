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

## FZ1 results (~/dory-n27 4fbb04b, runs/fz1, 3 boots, the same each time, every command rc 0)

| Timer | FRZ 1 | FRZ 0 |
|---|---|---|
| PIT CVAL0 | didn't move at all, running or halted (stays 0xFFFF_FFFF) | 7.92 M/s running, 7.90-7.93 M/s halted: ratio 0.99-1.00 |
| STM CNT | didn't move at all (stays 0) | 7.90-7.92 M/s both: ratio 1.00 |
| SWT_A CO | 0 throughout: my mistake, CO only reads while WEN is 0 (T6 read it after turning the SWT off) | the same |
| eMIOS_0 CNT0 | 0 throughout, both variants: a failed set-up (the writes read back as written; I don't know why it doesn't count) | the same |
| eTPU_A TCR1 | 15.5 k/s both (system clock /2 /256 = 7.9 MHz, the IRC/2 bus), ratio 1.00 | ratio 0.99 |

Not what I predicted. With FRZ 1, PIT and STM are frozen the whole time, with Core0 running too, and with FRZ 0
they never stop. So Core0's halt isn't what makes the difference here: something holds the freeze on from the
start of the session. My guess is Core1, which nexus-loop leaves held in reset (in a debug-ish state since the
OnCE set it up?). eTPU TCR1 keeps counting through a Core0 halt, as predicted, and FZ1 didn't touch FRZ for it.

## FZ2, pre-registered before it ran

`fz2.sh` + `fz2.py` (this commit), 3 boots of each: PIT, STM, SWT_A with FRZ 1 then 0. SWT_A measured properly:
on for a window (0.5 s running, 1.0 s halted), off, then CO (ticks = 0xFFFF_FFFF - CO).

| # | Set-up | FRZ 1 prediction | FRZ 0 prediction |
|---|---|---|---|
| FZ2-A | nexus-loop (Core1 in reset), halt Core0 | as FZ1: PIT/STM frozen running and halted; SWT_A frozen too | all count, ratio 0.8-1.2 |
| FZ2-B | dual-loop (Core1 running), halt Core0 | count while both run (rate > 0), stop when Core0 halts (ratio < 0.02) | count, ratio 0.8-1.2 |
| FZ2-C | dual-loop, halt Core1 only (`halt --cpu 1`, sets NCF 42, nothing armed) | count while both run, stop when Core1 halts | count |

If B and C both freeze on the halt, any core's halt is enough. If A freezes while running and B doesn't, Core1 in
reset holds the freeze (and so a debugger's stock-image session, with Core1 in reset, never sees FRZ timers run).
T6 in nexus-two-core.md already saw both SWTs count with FRZ set while dual-loop ran, which is why I lean this way.

## FZ2 results (runs/fz2, 3 boots of A, B and C, the same every boot, all rc 0, stock image at the end)

| Set-up | FRZ 1 (PIT, STM, SWT_A) | FRZ 0 |
|---|---|---|
| A nexus-loop, halt Core0 | 0 counts, running and halted | PIT 7.9 M/s, STM 7.9 M/s, SWT_A 15.9 M/s; ratio 0.99-1.01 |
| B dual-loop, halt Core0 | 0 counts, running and halted | the same, ratio 0.99-1.00 |
| C dual-loop, halt Core1 | 0 counts, running and halted | the same, ratio 0.99-1.02 |

FZ2-A holds, B and C fail: with Core1 running and nothing halted, FRZ 1 timers still don't count. So it isn't
Core1 in reset either. FRZ 1 means stopped for the whole session here, and FRZ 0 means never stopped.

But T6 (nexus-two-core.md, 2026-12-05) saw both SWTs count at 0x4B (FRZ set) with dual-loop running, and stop at a
`halt --both`. Same image, same CR. The difference I can see is the Dory build: T6 ran on 13a27e9 and there are 36
host commits since. If one of them leaves the device in debug-freeze, Dory is changing the target's timers.

## FZ3, pre-registered before it ran

`fz3.sh` (this commit): dual-loop, both cores running, no halt anywhere. SWT_A on for 1 s (FRZ 1 or 0), off, CO;
STM on (FRZ 1 or 0), CNT read twice 0.5 s apart. Each on T6's build (13a27e9, ~/dory-n28-t6) and today's
(~/dory-n27), a fresh boot for each, 3 boots.

| # | Prediction | Control |
|---|---|---|
| FZ3a | old build, FRZ 1: SWT_A ~16 M ticks (as T6), STM moving | old build FRZ 0 |
| FZ3b | new build, FRZ 1: 0 ticks, STM still (as FZ2) | new build FRZ 0: counting |
| FZ3c | both cores OSR 0x201 at each end (nothing halted) | - |

If FZ3a and b hold, something in Dory since 13a27e9 holds the freeze, and I go find which commit. If the old build
is frozen too, T6's count came from something else in its sequence (its SWT_B write, or the unlock), and I'll say so.

## FZ3 results (runs/fz3, 3 boots, the same each time, all rc 0)

| Build | FRZ 1, both cores running, no halt | FRZ 0 |
|---|---|---|
| 13a27e9 (T6's) | SWT_A 18.7-18.9 M ticks in the window, STM moving (5.5 M in 0.5 s) | the same |
| today's (n27) | SWT_A 0, STM 0 | SWT_A 18.6-18.8 M, STM moving |

FZ3a and b hold. Both cores at OSR 0x201 at every end (FZ3c holds), so nothing was halted. A Dory change since
13a27e9 holds the MCU's debug freeze on for the whole session: any FRZ-1 timer on the target stops as soon as
today's Dory touches it, with the cores running. Which commit: FZ4, a bisect on the board with `fzbis.sh`
(SWT_A FRZ 1 ticks > 0 is good), over the 36 host commits 13a27e9..73085a1.

## FZ4 results: the bisect (runs/fz4-*.txt, one boot a step)

| Step | Commit | SWT_A FRZ 1 ticks |
|---|---|---|
| 17 | 5c1e1e0 | 18.7 M (good) |
| 26 | 72a2c04 | 0 (bad) |
| 21 | 4092b1c | 18.8 M |
| 23 | c182526 | 18.9 M |
| 24 | 9eec03f | 18.8 M |
| 25 | b9e7fe0 | 18.8 M |

First bad: 72a2c04, "G7399: keep the tap-enable pin driven by default". So it's JCOMP. Since then the probe keeps
JCOMP up after each command (to stop NCF 9 from JCOMP's rises), and with JCOMP up the MPC5777C holds its debug
freeze: every module with FRZ set stops counting, with both cores running, and it stays that way between Dory
processes (fzbis sleeps 1 s between two separate processes). SWT_A's reset CR has FRZ set, so on a board Dory has
touched, the watchdog doesn't count. Old builds released JCOMP at the end of each command, so they only froze the
target during a command.

## FZ5, pre-registered before it ran

The question item 4 asked, with JCOMP out of the way: FZ2 again on today's build with `--tap-release` on every
command (`FZ_EXTRA=--tap-release fz2.sh`), A, B and C, 3 boots each.

| # | Set-up | FRZ 1 prediction | FRZ 0 prediction |
|---|---|---|---|
| FZ5-A | nexus-loop, halt Core0 | counts while running (> 7 M/s PIT/STM), stops at the halt (ratio < 0.02; T6 saw this for the SWTs) | ratio 0.8-1.2 |
| FZ5-B | dual-loop, halt Core0 | the same | ratio 0.8-1.2 |
| FZ5-C | dual-loop, halt Core1 only | stops too (my guess: either core's debug mode asserts the freeze) | ratio 0.8-1.2 |

NCF 9 will set now and then with the pin released (G7399, 5 in 1400); nothing is armed for it on these images.

## FZ5 results (runs/fz5, `--tap-release` on every command, 3 boots of A, B, C, the same each boot, all rc 0)

| Set-up | FRZ 1: running / halted | FRZ 0: ratio |
|---|---|---|
| A nexus-loop, halt Core0 | PIT 7.8-8.0 M/s, STM 7.8-7.9 M/s, SWT_A 15.8-15.9 M/s / all 0 | 0.99-1.01 |
| B dual-loop, halt Core0 | the same / all 0 | 0.99-1.02 |
| C dual-loop, halt Core1 | the same / still counting, ratio 0.85-0.87 | 0.99-1.02 |

FZ5-A and B hold. FZ5-C fails: halting Core1 doesn't freeze anything. The ratio of 0.85 is my own reads: each
`nexus read` raises JCOMP for its ~0.15 s, so the timer misses that while the command runs. (7.97 M counted in a
window where 9.37 M were due, about 0.17 s lost to the two reads.)

## What it comes to

On this 3N45H, with Core1 in lockstep:

| Module | Debug freeze on? | Measured |
|---|---|---|
| PIT (MCR.FRZ 1) | Core0 in debug, or JCOMP up | stops, 3/3; FRZ 0 never stops |
| STM (CR.FRZ 1) | the same | the same |
| SWT_A (CR.FRZ 1, its reset value) | the same | the same |
| eTPU_A TCR1 (no FRZ bit) | never | counts through a Core0 halt with JCOMP up (FZ1, ratio 1.00) |
| eTPU A and B, TCR1 and TCR2, and the threads (E's P168, G7746) | never at reset settings | 15,440 /s at eTPU clk/512 before and through a Core0 halt with JCOMP up, both engines, threads at the same rate, 3/3 |
| eMIOS_0 (MCR.FRZ + FREN) | not measured | my set-up never counted (writes read back, CNT0 stayed 0) |
| DECFILTER | not measured | no free-running counter to watch |

A halt of Core1 alone doesn't freeze PIT, STM or SWT_A. JCOMP up does, with both cores running. What dulse's
model says ('stopped when the device enters debug mode') is right, if 'debug mode' means Core0 halted or the JTAG
port enabled. The model doesn't say what debug mode is on this part, and the walk can't see either one.

And for Dory: since 72a2c04, `--tap-enable` keeps JCOMP up after each command, so a board Dory has touched stays
frozen (its watchdog included) until `--tap-release`, a power cycle or the probe letting go. That trades NCF 9 for
a frozen target. It's the coordinator's and the owner's call which matters more; README now says so.

E's P168 (m77-etpu, dulse-bench 2e170f863, G7746) agrees and goes further: both engines' TCR1, TCR2 and threads
run on through a Core0 halt. RM 37.15.11.2 says an engine halts on the device's debug request when NDEDI DC CBI = 1
(reset 1), and PIT/STM/SWT_A show that request is up. One thing I have that bears on it: gd1's `etpu status` on the
stock image read DC 0x0000_0000 on engines A and C, so CBI read 0 there. That's after the stock image ran, not out
of reset, so it doesn't settle E's "CBI isn't 1 out of reset" either way. A `e200 etpu status` straight after
`reset --halt` would.

### FZ6, pre-registered: NDEDI DC out of reset

`reset --halt`, `etpu status` (A) and `etpu status --engine c`, then `reset`, 3 boots. Prediction: DC shows CBI
set (the RM's reset value), and I'm wrong about that if it reads 0x0000_0000 as on the stock image. Control: gd1's
stock reading (DC 0).

FZ6 result: wrong. DC 0x0000_0000 (and DS 0) on A and C right after `reset --halt`, 3/3, the same as the stock
image. So CBI reads 0 out of reset here, not the RM's 1, which fits E's P168: the eTPU doesn't take the device's
debug request because CBI is off. One doubt: I haven't shown DC reads CBI back at all (a write of CBI 1 and a read
would), so "reads 0" might be "doesn't read". The board went back to stock, OSR 0x201.

### FZ7, pre-registered: eTPU with CBI on (for E, G7746)

`fz7.sh`, new `e200 etpu cbi on|off` (writes DC CBI, reads DC back), E's P168 image (`p168.vle.bin`, copied from
dulse-bench results/mpc5777c-etpu-2026-12/probe/out, run as run.py's --from-vector does: Core0 ends halted at
`done`, both engines loop on ch0, TBCR 0x803F_80FF). JCOMP kept up throughout (the default). 3 boots. Each step reads
A/B ch0 prm2 (round counts, SDM 0x308/0x348) and TB1R A/B twice 2 s apart:

| # | State | Prediction | Control |
|---|---|---|---|
| K0 | Core0 halted, CBI off | everything moves (P168) | this is the control |
| K1 | `etpu cbi on` A and B, DC read back | DC shows CBI (0x0000_4000); the engines stop (prm2 still); TB1R I don't know (ndedi_stop_tcr) | K0 |
| K2 | `go` Core0, CBI on, JCOMP still up | still stopped: JCOMP up is the debug request too (FZ3) | K0 |
| K3 | `halt` Core0 again | stopped | - |
| K4 | `etpu cbi off` A and B | the engines run again by themselves (my guess: CBI's halt ends with the request it follows) | K1 |

If K1's DC doesn't read CBI back, the write didn't take and the rest says nothing.

FZ7 results (~/dory-n29 720be33, runs/fz7, 3 boots, the same each time, every command rc 0, stock at the end):

| # | Result |
|---|---|
| K0 | moves: A and B ~1.20 M rounds, TB1R ~42 k in each 2 s window (with the reads, ~2.7 s: 15.5 k/s as P168) |
| K1 | DC 0x0000_0000 --> 0x0000_4000 on A and B, read back with CBI set. The engines DIDN'T stop: same rounds and TB1R |
| K2 | Core0 running (OSR 0x201), CBI on, JCOMP up: still running, same rates |
| K3 | Core0 halted again: still running |
| K4 | CBI off: running, DS 0 on both |

K1-K3 fail. CBI takes (it reads back) but doesn't halt the engines on a Core0 halt or with JCOMP up, the two
things that freeze PIT/STM/SWT_A. So the eTPU listens to some other request, or CBI only acts with DC DBE set too
(not tried: DBE is the debug enable a breakpoint halt needs, and with DBE on a stray breakpoint could halt it).
That's the next probe if it matters.

### FZ8, pre-registered: CBI and DBE together

`fz8.sh` is FZ7 with `etpu cbi on --dbe` (DC CBI + DBE, read back) and `off --dbe`. Same image, 3 boots, the same
K0-K4. Prediction: I don't know. The one guess I'd make is that DBE is what arms any of the eTPU's debug halts, so
the engines stop at K1 (Core0 halted, JCOMP up) and stay stopped at K2. Control: K0, and FZ7's K1 (CBI alone: ran).
If DC doesn't read back 0x0000_6000, the write didn't take. No breakpoint is set (BWC1-3 at reset), so DBE alone
shouldn't halt anything.

FZ8 results (~/dory-n29 26d82f5, runs/fz8, 3 boots, the same each time, all rc 0, stock at the end):

| # | Result |
|---|---|
| K0 | moves (~1.20 M rounds, TB1R ~42 k a window) |
| K1 | DC 0x0000_6000 (CBI DBE) read back on A and B; both engines' rounds stop dead (0 in 2 s). TB1R keeps going (~42 k) |
| K2 | Core0 running, JCOMP up: still stopped, TB1R moving |
| K3 | Core0 halted again: still stopped |
| K4 | CBI + DBE off: both run again by themselves (~1.19-1.20 M), DS 0 |

So CBI needs DBE: with both, the engines halt their threads, and the TCRs run on (ndedi_stop_tcr not asserted,
presumably). What I can't split here: whether the halt comes from the debug request (JCOMP is up the whole time,
and that's a request by FZ3) or from CBI + DBE on their own. K2 doesn't help, as JCOMP stays up. Releasing JCOMP
with CBI + DBE on would, but a JCOMP fall may reset the NDEDI (the halt 'lasts while the TAP enable does').

### FZ9, pre-registered: let JCOMP go with CBI and DBE on

FZ8 left one thing open: whether the eTPU halt with CBI + DBE lasts past a JCOMP fall, or whether the fall resets the
NDEDI and lets the engines go by themselves. `fz9.sh` is FZ8 up to K2 (CBI + DBE on, Core0 running, JCOMP up), then:

- K3: `e200 status --tap-release` (Core0 left running, JCOMP let go at its end), 3 s with JCOMP low, then JCOMP back
  up with `etpu status` on A and B (DC, DS) and a prm2 read. The prm2 change across the drop says whether the engines
  ran while JCOMP was low (they do ~600 k rounds a second, so ~1.8 M+ if they ran the whole 3 s).
- K4: a normal look with JCOMP up again: are they running now?
- K5: `etpu cbi off --dbe` and a look, which should run them in any case (FZ8 K4).

Prediction: the NDEDI is a JTAG client, and the RM says a JCOMP fall resets the TAP and its clients, so DC reads
0x0000_0000 at K3, the engines ran during the drop (prm2 up by over 1 M) and are still running at K4. If DC reads
0x6000 at K3 and prm2 barely moved, the halt outlives the drop. Anything in between (DC 0 but prm2 didn't move, or
the reverse) I'd write down as is. Control: K2 (JCOMP up, Core0 running: stopped, FZ8). 3 boots, `reset` to stock at
the end. Nothing here writes anything but DC, which FZ8 already did.

FZ9 results (~/dory-n29, nexus-runs/fz9, 3 boots, the same each time, all rc 0, stock at the end, OSR 0x201):

| # | Result |
|---|---|
| K1/K2 | as FZ8: DC 0x0000_6000 read back, both engines stopped (0 rounds), with Core0 halted and running |
| K3 | after JCOMP low ~3 s: DC 0x0000_0000 and DS 0 on both, both 'running'. prm2 moved 1.56 M (A) and 1.64 M (B) across the drop |
| K4 | JCOMP up again: running, ~1.19 M a window |
| K5 | `cbi off --dbe` finds DC already 0 (0 --> 0); still running |

So the prediction holds: a JCOMP fall resets the NDEDI, CBI and DBE with it, and the engines go back to work on
their own. Nothing has to raise JCOMP again for that. The one loose bit: 1.56 M rounds is about 2.6 s at 600 k/s, a
little short of the 3 s sleep plus the command times, so I can't place the restart closer than 'during the low time,
within ~0.5 s of the fall'. The SWD-side lesson stands: a CBI halt only lasts while the probe holds JCOMP.

### FZ10, pre-registered: TCR2 under CBI and DBE

E asked whether TB2R (0xC3FC0028 for A, 0x48 for B) stops with the engines. TCR2 has its own clocking (TCR2CTL, the
angle logic), so it might not behave like TCR1. `fz10.sh` is FZ8's K0, K1 and K4 with TB2R read twice, 2 s apart, as
well. Prediction: same as TB1R, so it keeps counting at K1. Control: K0 has to show TB2R moving. If P168 leaves TCR2
stopped (no TCR2CTL clock), K0 shows 0 and this run can't answer the question. 3 boots, `reset` to stock at the end.

FZ10 results (~/dory-n29, nexus-runs/fz10, 3 boots, the same each time, all rc 0, stock at the end, OSR 0x201):

| # | Result |
|---|---|
| K0 | prm2 ~1.35 M a window, TB1R and TB2R both ~47.5 k on A and B (the control holds: TCR2 counts) |
| K1 | DC 0x6000 on both; prm2 0; TB1R ~47.4-48.0 k, TB2R ~47.3-47.9 k: both still counting |
| K2 | all running again |

So neither TCR stops under CBI + DBE. TB2R runs at the same rate as TB1R here, so P168 likely clocks TCR2 the same
way, and I can't say anything about an angle-mode TCR2. Windows are ~47 k instead of FZ8's ~42 k because each look
does six reads instead of four.

### FZ11, pre-registered: CBI and DBE without the debug request (DORY-NEXT item 10)

FZ8 couldn't tell whether CBI + DBE halts the engines by itself or only with the MCU's debug request, as JCOMP was up
after a halt the whole time. TR1 (G8468) since found the request latches at a core halt and lasts while JCOMP is up,
and `go --tap-release` ends it. `fz11.sh`: P168 loaded (a halt), `go --tap-release`, then with JCOMP up again and no
halt: K0 CBI off; K1 CBI + DBE on A and B; K2 `e200 halt`; K3 `e200 go`; K4 `status --tap-release`, 3 s low, a look.
Prediction: K0 and K1 run, K2 and K3 stopped, K4 runs with DC 0. If K1 stops, CBI + DBE halts by itself.

FZ11 results (dory 31119de, nexus-runs/fz11-n23, 3 boots, the same each time, all rc 0, stock at the end, OSR 0x201):

| # | Result |
|---|---|
| K0 | A and B ~1.12 M rounds a look, DC 0 |
| K1 | DC 0x6000 (CBI DBE); still ~1.11-1.12 M: CBI + DBE alone stops nothing |
| K2 | Core0 halted (OSR 0x209): both 0 |
| K3 | Core0 running, JCOMP kept: both 0, DC 0x6000 |
| K4 | after the fall: DC 0, ~1.12 M again |

TB1R ~39 k a look throughout. FCCU Normal and NCF 9 clear after every boot. So the eTPU halt is the debug request
gated by CBI + DBE: it starts at a core halt and lasts as long as the request does (JCOMP up), which is TR1's latch
again. How soon after the halt the threads stop can't be put closer than a look over JTAG (ms, thousands of rounds).
