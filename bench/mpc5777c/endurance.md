# MPC5777C-DEVB: 1000-cycle endurance of halt/go and gdbserver attach, pre-registered 2026-12-06

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of it ran. N, third list, item 3: do the PINDRIVE fix (G7399, NCF 9 from the `--tap-enable`
re-drive, dory 2b756e6) and the D_DI fix hold up over thousands of Dory processes, not just the 450 of ncf9.md?

`en1.sh DORY OUT KIND`, one kind per hold of the board lock, every command a separate `dory` process with
`--probe 1C3EB85637B5D9F5 --tap-enable GP8 --khz 5000` (so the TAP enable is driven and let go each time, which is
where NCF 9 came from):

| Kind | Image | A cycle |
|---|---|---|
| c0 | the stock image (`e200 reset`) | `e200 halt`, `e200 go` |
| c1 | `dual-loop.bin` (both cores counting, X0 0x4001_0200, X1 0x4001_0208) | `e200 halt --cpu 1`, `e200 go --cpu 1` |
| both | `dual-loop.bin` | `e200 halt --both`, `e200 go --both` |
| gdb | `dual-loop.bin` | `e200 gdbserver --port 3341` and `gdb-multiarch -batch` with `set endian big`, `target remote`, `info threads`, `detach` |

1000 cycles each, logged every 100 (and before the first): `status --both`, the FCCU's NCF_S0-S3 after OP10, STAT
after OP3, IRQ_STAT, ERM SR0 (0xFFF6_0010) and the word after it, and X0/X1 read twice 0.3 s apart. Every command's
exit code and times go in `cycles.tsv`, a failed one's output is kept.

| # | Check | Prediction | Control |
|---|---|---|---|
| E1 | exit codes | 0 for all 2000 commands of c0, c1 and both, and for all 1000 gdbserver + gdb pairs; gdb lists 2 threads every time | none |
| E2 | NCF_S0 at every batch | the same as batch 0, and never bit 9 (0x200, NCF 9). ncf9.md was 0 in 450 after the fix, so 0 in about 7000 processes here is the claim | ncf9.md's pre-fix rate, about 1 process in 120: about 60 expected here if the fix weren't there |
| E3 | NCF_S1 | c0: 0x800 (NCF 43, the EIN pin) throughout. c1, both, gdb: 0x800 at batch 0, 0xC00 from batch 100 on (NCF 42 latched by the first Core1 halt, G7398: expected, and no reaction armed) | c0 against c1 |
| E4 | ERM SR0 | 0 at every batch | none |
| E5 | the cores after each batch | `status --both` running; with dual-loop, X0 and X1 both moved in the 0.3 s (the image survived 100 halt/go pairs) | none |
| E6 | FCCU state | IRQ_STAT 0 and STAT & 7 = 0 at every batch: NCF 42 has no reaction at the reset configuration | lockstep-guard.md run 3 (armed: IRQ_STAT 2) |

Every kind ends with `e200 reset` and a `status`: the stock image, flash untouched.

## Added during run 1 (c0 and part of c1 done), before run 2: where the NCF 9 comes from (E7)

c0 (the stock image) logged NCF_S0 0x200 (NCF 9) at batch 100 and every batch after; batch 0 was 0. c1 the same
from batch 200. The Dory is on 2b756e6 (the PINDRIVE build, ncf9-r9's info.json). So E2 has failed already, and
ncf9.md's "0 in 450" covered a core left halted the whole time, not halt/go in turn. E3 for c0 was also wrong: the
stock image holds Core1 in reset (OSR 0x241 RESET in `status --both`), so NCF 42 is set from boot, as H's README says.

Run 2 (`en2.sh`, the stock image): 300 cycles of `halt`, NCF read, `go`, NCF read, with NCF 9 cleared (NCFK key, w1c)
whenever it reads set, then 300 `status` with the same read after each. The reads and clears are Nexus commands with
the core running, the kind ncf9.md runs 1-3 found clean.

| # | Check | Prediction | Control |
|---|---|---|---|
| E7 | which command an NCF 9 follows | my guess: after `go` only, because `go` is the one process that starts with JCOMP held high over a halted core and ends with it dropped, so the TAP goes from Dory's drive to reset with the core coming out of debug. About 2-3 events in 300 cycles (c0's rate, at least one in 100) | the 300 `status` commands: none |

## Run 1 results (2026-12-06, `nexus-runs/en-r1`, dory-probe 2cf1f85 build, Dory fw 2b756e6)

7000 processes: 1000 halt/go pairs each of Core0 (stock image), Core1 and `--both` (dual-loop), and 1000 gdbserver
attach/detach pairs (dual-loop).

| # | Got | Prediction |
|---|---|---|
| E1 | 0 fails in 2000 / 2000 / 2000 / 1000; gdb listed 2 threads in all 1000 | held |
| E2 | NCF_S0 0x200 (NCF 9) from batch 100 (c0), 200 (c1, both) and 800 (gdb), set at every batch after | FAILED: the PINDRIVE fix doesn't hold under halt/go in turn |
| E3 | c0 0xC00 from batch 0 (Core1 held in reset on the stock image: NCF 42 set from boot). c1, both, gdb: 0x800 at batch 0, 0xC00 from batch 100 | c0 wrong (see the section above), the rest held |
| E4 | ERM SR0 and SR1 0 at every batch | held |
| E5 | `status --both` ok every batch; dual-loop X0/X1 moved in the 0.3 s at every batch (e.g. both, batch 1000: 0x0724905C --> 0x072848BA) | held |
| E6 | IRQ_STAT 0, STAT & 7 = 0 at every batch (STAT 0x10 or 0x20, the upper bits) | held |

So the halt/go and gdb paths are solid over a few thousand cycles, and the D_DI fix holds (no ERM, no lost
state), but NCF 9 isn't gone. Run 2 (E7) looks for which command sets it.

## Run 2 results (2026-12-06, `nexus-runs/en-r2`, dory-probe fc6d52f build, Dory fw 2b756e6): E7 FAILED

Every command rc 0. NCF 9 read set (and cleared) 39 times in 900 lines: after 11 of 300 `halt`s, 6 of 300 `go`s,
and 22 of 300 `status`es, the control I expected to be clean. Spread through the run, no clumping
(g36, h52, h64, ... s300).

So NCF 9 doesn't follow halt/go. It follows Dory processes in general, with the core running. Each line's read
also covers the previous line's own NCF processes (OP10, the read, and the key + clear when set), so there are
about 3 Dory processes per line: roughly 2700 processes and 39 events, about 1 in 70. That's close to ncf9.md's
pre-fix rate (about 1 in 120), so on this evidence the PINDRIVE build (2b756e6) didn't change much, and ncf9.md's
"0 in 450" after the fix was the core left halted the whole time. My reading, unconfirmed: SPURIOUS_DEBUG comes
from the TAP's connect or release at process start/end (JCOMP up, the first TLR or IR scan, JCOMP down) hitting
a running core, not from any debug command. Next would be the same 300 lines with one long-lived process
(`dory serve` or a script of Nexus reads), to tell connect/release from the commands themselves.

## Run 3, pre-registered before it ran: one process (E8)

Run 2's 900 lines again, same commands, same NCF read and clear after each, but all inside one `dory serve
--probe 1C3EB85637B5D9F5 --core e200` process (`en3.py`, each request with `--tap-enable GP8 --khz 5000`), so
the probe connects once and releases once.

| # | Check | Prediction | Control |
|---|---|---|---|
| E8 | NCF 9 events in the 900 lines | if connect/release is the cause: 0, or 1-2 at the very start; if it's the commands: about run 2's 39, spread the same way (halt, go and status alike) | run 2: 39 |

If the session doesn't hold JCOMP between requests (its hello's `pins_held` says), this doesn't separate the two,
and I'll say so.

## Run 3 results (2026-12-06, `nexus-runs/en-r3`, dory-probe cc4fc93 build): E8, 0 events

2704 requests in one `dory serve` process, 0 fails, **0 NCF 9 events** in the 900 lines, against run 2's 39 for the
same commands as separate processes. So NCF 9 comes from something each process does at its start or end, not from
halt, go or status. The session's hello has `pins_held` null, so I can't say from this whether it's JCOMP (raised
and dropped per process) or the probe's USB/DAP connect and release itself; either way it's per-process
connect/release, and a session (`dory serve`, gdbserver, the page) doesn't raise it. Next for G7399: per-process
`dory` with `--tap-enable` held across processes (if the firmware can leave GP8 up), against the same with it dropped.
