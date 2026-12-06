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

## After run 4 (2026-12-05, before run 5): a 'cache-inhibited' debugger load allocates the line

Run 4 (`nexus-runs/cache-r4`, readings): halt/go alone, `regs`, and `--view bypass|cached|mmu` at C all leave the
program running. `--view bypass` at U (0x4001_0880) stops U in memory, 3 boots of 3, but the core does NOT stop:
the pc is in the loop and r3 keeps climbing, so the program's own stores to U stop reaching SRAM. My reading: the
debugger's load of U, with OCR D_DMDIS + D_DI (meant 1:1 and cache inhibited), put U's line in the D-cache. After
that the program's cache-inhibited stores to U hit it, and with DCWM 1 a CI store hit goes to the cache only (CRM
§11.8: "written to the cache, as well as to memory if the store is a writethrough store"). Run 3's V4 fail was this
(its sequence peeked U last).

Run 5 (`nexus-cache5.sh`, 3 boots) tests the allocation directly on a line the program never touches, V = PA
0x4001_08A0 (in the image, so ECC is set; the line after U's). Halted: Nexus write V = 0x1111_1111, `peek V --view
bypass`, Nexus write V = 0x2222_2222, `peek V --view bypass` and `--view nexus`.

| # | Check | Prediction | Control |
|---|---|---|---|
| V7 | the second bypass read of V | 0x1111_1111: the first bypass read allocated the line, so the second hits the stale copy, while Nexus reads 0x2222_2222 | the same with D-cache writethrough is not run; the control is U after the stop: `--view bypass` of U reads within a few of r3 while Nexus U stays where it stopped |
| V8 | the same as V7 with `--view nexus` for the first read instead of bypass | 0x2222_2222 from bypass: a Nexus read doesn't allocate | none |

## After run 5 (2026-12-05, before run 6): dory's OCR bits were one off

Run 5 (`nexus-runs/cache-r5`, 6 pass 3 fail): the V7 FAILs are my script's order, not the hardware's: V8's bypass
read of V came first and already pulled V's line in. Read as it ran, 3 boots of 3: the first bypass read of V returned
memory (0x4444_4444), then two Nexus writes moved memory to 0x1111_1111 and 0x2222_2222 and every later bypass read
still returned 0x4444_4444. So dory's halted read allocates a D-cache line. V7's control passed: after a bypass read of
U the program's U stops in memory while `--view bypass` follows r3.

Why: CRM Table 12-25 puts D_DW at bit 19, D_DI at 20, D_DM at 21 and D_DG at 22 (big-endian). dory had D_DI =
0x1000 and D_DG = 0x0400, which are bits 19 and 21, D_DW and D_DM. So every debugger data access on the z7 since
2026-12-04 has been 1:1, cacheable, writethrough and M, never cache inhibited or guarded. Fixed in host/src/e200.rs
(D_DI 0x0800, D_DG 0x0200, with a test on the bit positions). It only bites with the D-cache on, which nothing ran
until tonight's program (whether the stock image turns it on isn't known).

Run 6, the fixed binary: `nexus-cache5.sh` again (scored by `nexus-cache6-score.py`), then `nexus-cache3.sh` again
(scored by `nexus-cache-score.py`).

| # | Check | Prediction | Control |
|---|---|---|---|
| V7' | V's bypass reads after each Nexus write | each returns what Nexus last wrote (0x4444_4444, 0x1111_1111, 0x2222_2222): no allocation | V8: unchanged, Nexus 0x3333_3333 then bypass 0x4444_4444 |
| V9 | U after a bypass read of U and `go` | U over Nexus keeps moving | run 5's stop, with the old bits |
| V1-V4 | run 3's checks again | all pass, V4 included (U moving after the peeks) | V1-V3 as run 3 |

## Run 6 (2026-12-05): the fixed bits, `nexus-runs/cache-r6a` 9/9, `cache-r6b` 12/12

With D_DI and D_DG where the CRM puts them, a bypass read doesn't allocate (V's reads follow each Nexus write), the
program's U keeps reaching memory after a bypass read of it, and run 3's checks all pass, V4 included.

So, item 6's answer: with the D-cache in copyback (L1CSR0 DCE and DCWM), Nexus RWA reads SRAM and never the cache, so
a dirty line is invisible to it, running or halted, and a Nexus write doesn't reach a cached line either. Every
stuffed load (1:1 cache inhibited, 1:1 cacheable, or through the program's TLB) reads the core's view, because the
z7 ignores CI on a hit. A line the core has written back (dcbf) reads the same both ways. With DCWM 0 (its reset value)
the cache is writethrough whatever the page says, and Nexus and the core agree.
