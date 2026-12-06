# MPC5777C-DEVB: the eDMA's Nexus (NXDM) watchpoint over JTAG alone, bench checks (pre-registered 2026-12-05)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of these ran. Same board, wiring and flags as `nexus-two-core.md` (`--khz 5000`). Run by
`nexus-bus.sh`, scored by `nexus-bus-score.py`.

The question (overnight list, Nexus item 3): do the NXDM/NXSI watchpoints latch anywhere JTAG can read? The tool is
`e200 nexus bus-watch ADDR --client nxdm|nxdm-b|sipi [--read|--write]` (new, `host/src/e200_client.rs`): JTAGC IR
0b10011 (eDMA_A), 0b10111 (eDMA_B) or 0b10101 (SIPI), the client's 4-bit IR NEXUS-ENABLE (0b0000), then BWA1 = ADDR,
BWC1 = enabled/kind/compare-with-BWA1/data, WT DTS 0b101 (data trace starts on watchpoint #1). DTC stays 0, so no
data trace message is asked for. It reads every register it knows (DC1, DC2, WT, DTC, DTSA1, DTEA1, BWC1, BWA1) before,
right after arming and every 10 ms for 2 s, and calls it a hit when any differs from what was written. It disarms
(WT, BWC1, DC1 0) before giving the TAP back.

The program: `edma-loop.s` (1032 bytes at 0x4001_0000): Core0 sets up eDMA_A TCD0 (0xFFF4_5000; eDMA_A found at
0xFFF4_4000 on the board, a row up from where the RM prints it) to copy 16 bytes SRC 0x4001_0200 -> DST 0x4001_0300,
then START, wait for DONE, COUNT (0x4001_0400) + 1, SRC[0] = COUNT, forever. So the eDMA reads SRC and writes DST, the
core never touches DST, and the core's own stores go to COUNT and SRC.

| # | Check | Prediction, and why | Control that must differ |
|---|---|---|---|
| B0 | the DMA runs: COUNT and DST read twice 1 s apart over Nexus, eDMA_A ES (0xFFF4_4004) | COUNT up by >= 10,000 in the second; DST[0] within 2 below COUNT at each read; ES 0 | none (B1-B3 mean nothing without it) |
| B1 | `bus-watch 0x40010300 --client nxdm --write` | a hit: my guess is DC1's data trace bit (TM 0b010) sets, as the core's Nexus latched its data trace enable in DC1 (`e200 nexus watch`). Not confident: the RM's note says WT enables trace only if TM isn't already set, which reads as if WT's start is kept somewhere else. Nothing moving is the other answer, and then the NXDM watchpoint isn't readable over JTAG | the same `--write` at 0x40010380 (never accessed); `--read` at DST (the eDMA only writes it); `--write` at COUNT (the core's stores, not the eDMA's); `--client nxdm-b` and `--client sipi` at DST (their masters idle): all nothing in 2 s |
| B2 | `bus-watch 0x40010200 --client nxdm --read` | a hit, the same register as B1 (if B1 hit) | the same with the core halted (`e200 halt`, so no START): nothing; then `e200 go` |
| B3 | COUNT twice 1 s apart after all the watches | still moving (an armed data trace with no port didn't stall the eDMA) | none |

Readings, nothing predicted: each client's IR capture and its registers before arming (reset values, or what the stock
image or an earlier command left); `bus-watch --client nxdm` with no `--read|--write` at 0x400011B4 on the stock
image (the SADDR its TCD0 held when read earlier tonight).

3 boots (`reset --halt`, `run-ram edma-loop.bin --at 0x40010000 --swt-off`), then the stock-image reading. The board
goes back to its stock image after, the flash untouched.
