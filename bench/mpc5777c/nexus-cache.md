# MPC5777C-DEVB: what Nexus RWA sees with the D-cache on, against the core's view (pre-registered 2026-12-05)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Written before any of these ran. Same board, wiring and flags as `nexus-two-core.md` (`--khz 5000`). Run by
`nexus-cache.sh`, scored by `nexus-cache-score.py`. Overnight list, Nexus item 6 (session H's D14 follow-up).

The program: `cache-view.s` (2240 bytes at 0x4001_0000). It maps a 4 KB copyback window over its own image (TLB1
entry 7, EA 0x5001_0000 -> PA 0x4001_0000, W off, unlike H's P35), turns the D-cache on, pulls lines C and F into it
with a load each, then forever adds 1 to r3 and stores it to C (copyback, never flushed), to F (copyback, then
dcbf) and to U (PA 0x4001_0880 through the BAM's cache-inhibited SRAM entry). The image starts C at 0xC0C0_C0C0, F
at 0xF0F0_F0F0, U at 0.

New: `e200 peek --view nexus|bypass|cached|mmu` (z7). nexus is Nexus RWA, on the system bus, without stopping the
core. bypass is dory's usual halted read, a stuffed load with OCR D_DMDIS + D_DI + D_DG (1:1, cache inhibited,
guarded). cached is the same with D_DI and D_DG clear (1:1, cacheable). mmu is a stuffed load through the program's
own TLB (an EA, the program's attributes).

What I expect from the manuals: Nexus RWA is a bus master beside the core, and the e200z7's L1 isn't snooped (H's
P35 relies on that for the eDMA), so a dirty copyback line is invisible to it. CRM §11.7.5: "Cache Inhibited status
is ignored on all cache hits", so even dory's cache-inhibited stuffed load should read the line from the cache.

| # | Check | Prediction, and why | Control that must differ |
|---|---|---|---|
| V1 | `peek 0x40010800 --view nexus` (C's PA) twice, 1 s apart, core running | 0xC0C0_C0C0 both times: the line is dirty in the cache and never written back | U over Nexus (`nexus read 0x40010840 0x48`, U at +0x40) moves between the same two times |
| V2 | F over Nexus in the same two reads | F moves, by within 10% of U's change (dcbf writes it back every pass) | V1 (C, same program, no dcbf): doesn't move |
| V3 | `halt`, `regs` (r3 = the count), then C read 4 ways: `--view bypass`, `--view cached`, `--view mmu` at EA 0x50010800, `--view nexus` | bypass, cached and mmu all within 1 of r3 (the core's view: the cache hit wins, CI or not); nexus still 0xC0C0_C0C0 | nexus is the control: it must differ from the other three |
| V4 | `go`, 0.5 s, C over Nexus and F/U over Nexus | C still 0xC0C0_C0C0 (no peek flushed the line), U moving again | none |

Readings with no prediction: U by `--view bypass` while halted (a CI miss to SRAM: expected within 1 of r3, but U is
stored last in the pass so the halt can land before it); how fast the loop runs (U's change in 1 s).

A risk written down first: a cache-inhibited access hitting a cacheable line is an attribute mismatch the
architecture calls undefined; the CRM above says it's treated as a hit. If a peek takes a machine check instead,
dory reports the stuffed instruction's exception and the run goes on to the next boot.

3 boots (`reset --halt`, `run-ram cache-view.bin --at 0x40010000 --swt-off`). The board goes back to its stock image
after (`e200 reset`; the reset clears L1CSR0), the flash untouched.

## After run 1 (2026-12-05, before run 2): V5-V6, is the line in the cache at all?

Run 1 (`nexus-runs/cache-r1`, 3 pass 9 fail): Nexus RWA read C fresh every time, running and halted, within 1 of r3,
the same as the three stuffed views. F and U as predicted, about 342,000 passes a second. So either Nexus reads the
core's dirty line (the e200z759n3 has a snoop port, CRM §11.21, which the part may or may not wire), or the line was
never dirty in the cache: the D-cache not on, or entry 7 not copyback, or the store not hitting. Run 2 tells these
apart, by `nexus-cache2.sh`, 3 boots, each `reset --halt`, `run-ram`, 0.5 s, `halt`, then:

| # | Check | Prediction | Control |
|---|---|---|---|
| V5 | `exec 0x7FF2FAA6` (mfspr r31, L1CSR0), `regs`; then `exec` e_lis r31,0x1007 / mtspr MAS0 / tlbre / mfspr r31 MAS1, MAS2, MAS3, each read by `regs` | L1CSR0 DCE (bit 0) 1; MAS1 0x8000_0100, MAS2 0x5001_0000 (WIMGE 0), MAS3 0x4001_003F: what the program wrote | none |
| V6 | `nexus write 0x40010800 0x12345678` (C's PA, past the cache), then C by `--view nexus`, `--view cached`, `--view bypass` | if the line is dirty in the cache and Nexus doesn't snoop: nexus 0x1234_5678, cached and bypass the count. If both read 0x1234_5678 and V5 holds, the Nexus write reached the cached line too, so Nexus is coherent both ways | U's PA (0x40010880, cache inhibited): the same write and the same three reads, all 0x1234_5678 |

## After run 2 (2026-12-05, before run 3): DCWM

Run 2 (`nexus-runs/cache-r2`, 9 pass 0 fail): L1CSR0 0x0000_0001 and entry 7 as written; after a Nexus write of
0x1234_5678 to C's PA, Nexus reads the marker while `--view cached` and `--view bypass` still read the count. So C is
in the cache, and a Nexus write doesn't reach it (not coherent that way). Run 1's fresh C is my program's fault:
L1CSR0[DCWM] (bit 11) was 0, and with it 0 "the W page attribute from the MMU is ignored and all writes are treated as
writethrough required". The cache was writethrough, so memory always had the count.

Run 3: `cache-view-cb.s`, the same with L1CSR0 = DCE | DCWM (0x0010_0001), run by `nexus-cache.sh` with that image
(`nexus-cache3.sh` sets BIN), scored by `nexus-cache-score.py`. The V1-V4 predictions as written above now apply
unchanged: Nexus sees C as 0xC0C0_C0C0 running and halted, the three stuffed views see the count, F and U move.

## After run 3 (2026-12-05, before run 4): the program stops after `go`

Run 3 (`nexus-runs/cache-r3`, 9 pass 3 fail): V1, V2, V3 pass in all three boots. With copyback on, Nexus RWA reads
C as 0xC0C0_C0C0 running and halted, and `--view bypass`, `--view cached` and `--view mmu` all read r3 exactly. V4
FAILS: after the peeks and `go` (OSR 0x201, running) U never moves again: it stays at r3. In run 1 (writethrough)
the same sequence left the program running.

Run 4 (`nexus-cache4.sh`, 3 boots) finds which step does it. Each boot: `run-ram`, then for each step `halt`, the step,
`go`, U over Nexus twice 0.3 s apart, then `halt`, `faults`, `pcfifo`, `go` only if U stopped (and then a fresh boot
for the next step). Steps: none, `--view bypass` at C, `--view cached` at C, `--view mmu` at EA C, `--view bypass` at
U, `regs`. My guess: a plain halt/go keeps it running (it did in run 1's boots, and `e200 go` restores the core's
state), and the step that stops it is one of the stuffed loads of C in copyback mode; which one I can't say. If none
alone stops it, the next guess is the sequence, and run 3's order will be tried as one more step.
