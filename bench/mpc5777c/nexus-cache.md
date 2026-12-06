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
