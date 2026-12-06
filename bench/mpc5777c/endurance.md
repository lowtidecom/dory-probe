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
