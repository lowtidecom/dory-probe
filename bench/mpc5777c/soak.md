# MPC5777C-DEVB: the stock image soaked for an hour under Nexus (pre-registered 2026-12-05)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of it ran. Overnight list, "Anyone": the stock image under `e200 profile` and Nexus watch for an
hour, with any FCCU or ERM status change logged. Same board, wiring and flags as `nexus-two-core.md` (`--khz 5000`).

60 samples a minute apart, each one `soak-sample.sh` under its own hold of the board lock (about 10 s), so other
sessions get the board between samples. A sample:
- `e200 status` (OSR)
- `e200 profile --samples 200` (the PC FIFO's newest entry, the core never stopped)
- FCCU: `nexus write 0xC3F80000 0xA` (OP10), `nexus read 0xC3F80080 16` (NCF_S0-S3), `nexus read 0xC3F800C0 4` (STAT)
- ERM (0xFFF6_0000, session H's P40/P54): `nexus read 0xFFF60010 4` (SR0), `nexus read 0xFFF60100 32` (EAR/SYN 0-1)
- `e200 nexus watch 0x00800000 --end 0x00FFFFFF --write --seconds 5`: a store into the flash's image range (nothing
  should ever store there; exit 3 is the normal answer)

| # | Check | Prediction | Control |
|---|---|---|---|
| S1 | OSR in every sample | running (0x201) every time, no reset seen | none |
| S2 | the profile's share at the idle loop 0x0081_AB2E | >= 0.95 in every sample (1977-1986 of 2000 earlier tonight) | none |
| S3 | NCF_S0-S3 | the same in every sample as in the first. NCF 9 (G7399, raised by dory itself) and NCF 43 (set at every boot tonight) may be there from the start | the end: `halt --cpu 1`, then the FCCU read: NCF 42 set if Core1 runs under lockstep in the stock image (T3). If Core1 isn't running there, the halt fails and that's a reading, not a fail |
| S4 | ERM SR0, EAR, SYN | SR0 0 in every sample | none (injecting an error is EIM, H's) |
| S5 | the flash-store watch | no hit in any sample | none |

The board goes back to the stock image after the control (`e200 reset`).

## Run 1 (2026-12-05, 60 samples, `nexus-runs/soak-r1`): 3 pass, 2 fail

| # | Result |
|---|---|
| S1 | FAIL as scored, but only because of my own read: OSR 0x201 in all 60 samples, so the image ran the whole hour with no reset seen. The scorer also counts a failed command as "missing", and every sample's `nexus read 0xFFF60100 32` bus-errored at 0xFFF6_0108, so that 32-byte EAR/SYN read was the wrong shape (0x108 isn't there). The ERM EAR/SYN registers weren't read at all |
| S2 | PASS: idle-loop share 0.965-1.000 |
| S3 | FAIL: NCF_S1 0xC00 (42 and 43) in every sample, but NCF_S0 bit 9 (NCF 9, G7399) was set in 7 of 60 (samples 2, 3, 8, 51, 54, 59, 60) and clear again in the next one. So something clears NCF 9 between samples: the stock image, or another session's commands in the gaps (the lock was taken by others between some samples, e.g. 405 s to 678 s). I can't tell which from this run. FCCU STAT flipped between 0x10 and 0x20 with no pattern I can see |
| S4 | PASS: ERM SR0 0 in all 60 |
| S5 | PASS: no store into 0x0080_0000-0x00FF_FFFF in 60 x 5 s |
| S3 control | reading: `halt --cpu 1` failed with Core1's OSR 0x241 (RESET), so the stock image never takes Core1 out of reset. NCF 42 was already set at the first sample and never changed, and the soak didn't start from a reset, so it's latched from earlier work on the board (H's P44, my T3), not from the stock image |

Seen on the way, for the SIPI checks: with the stock image running, SIU_HLT2 reads 0x8000_E333, so the image halts
the FEC (bit 0) and SIPI/LFAST (bit 16) clocks, among others.
