# gdbserver for the MPC5777C's z7 cores

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

Session N's second list, item 4: `dory e200 gdbserver`, which DORY-NEXT had as not done. Code in
`host/src/gdb_rsp.rs` (the protocol, tested against a mock) and `host/src/e200_cli.rs` (`GdbCores`, the cores).

How it works:
- One gdb connection on 127.0.0.1:PORT, all-stop. Threads are cores: thread 1 is Core0, thread 2 is Core1. A stop on
  one core halts the other, and `c` resumes both on one Update-DR through ACCESS_AUX_PAR (`go_both`, RM §58.3.3).
- Registers are gdb's power.core set only (r0-r31, pc, msr, cr, lr, ctr, xer), sent as target.xml with
  architecture powerpc:common. gdb 17 on the bench lists powerpc:vle but won't take it as a target architecture,
  so VLE disassembly is down to `set disassembler-options vle` (the run says whether that works).
- The pc is the CPUSCR's with PCOFST 0, which is the next instruction (as e200_trace.rs found). A pc gdb writes is
  kept by `GdbCores`, since the jump image holding it carries a no-op at pc - 4.
- Breakpoints, Z0 and Z1 both, are IACs on every core: the code is usually in flash.
- A core sitting on one of its own IACs at a resume is stepped past it alone first. That's ERR009856's case (both SWTs
  start), so it's a known cost, and gdb removing its breakpoints at each stop should make it rare. `s` steps one core
  alone too, for the same reason.
- Memory goes through the halted path (stuffed loads and stores, the D_DI fix in). A write that isn't whole words is
  read, merged and written, so it fails on SRAM that was never written (ECC), as a plain read would.
- `detach` clears this session's breakpoints and resumes both cores; `kill` or a dropped connection clears them and
  leaves the cores halted.

On the fake z7 (`tests/cli.rs` e200_gdbserver_on_the_fake_z7): both threads, g/p/P, M/m with a part word, Z0, a step
of Core1 on its `e_b .`, monitor status, detach.

## Run G1 (pre-registered): `gdb1.sh` + `gdb1.gdb`

`dual-loop.bin` as in `nexus-two-core.md`: Core0 loops at LOOP0 (0x4001_005C `e_addi r3,r3,1`, 0x4001_0060
`e_stw r3,0(r4)`, 0x4001_0064 `e_b`), adding 1 to X0 at 0x4001_0200; Core1 at LOOP1 (0x4001_01AA, 0x4001_01AE
`e_stw r3,8(r4)`, 0x4001_01B2 `e_b`), adding to X1 at 0x4001_0208. Three boots, each: reset --halt, run-ram, X read,
the gdbserver and `gdb-multiarch -batch -x gdb1.gdb` (on bench-d9), then X read twice after the detach.

| # | Prediction |
|---|---|
| connect, info threads | two threads (Core0, Core1) |
| thread 1 | pc in 0x4001_005C-0x4001_0064; r6 0xC3F9_09B0 (SIU_RSTVEC1, from Core0's start) |
| thread 2 | pc in 0x4001_01AA-0x4001_01B2; r6 not 0xC3F9_09B0 (Core1 never set it). X0 and X1 nonzero |
| x/3i with vle | no prediction: either `e_addi`/`e_stw`/`e_b` or Book E nonsense, which says whether the option works |
| stepi x2 (thread 1) | the pc moves each time and stays in LOOP0 |
| break *0x4001_0060, continue | stops on thread 1 at 0x4001_0060 |
| $r3 = 0x1000, stepi | X0 reads 0x1000 (the e_stw stored the register gdb wrote); pc 0x4001_0064 |
| break *0x4001_01AE, continue | stops on thread 2 at 0x4001_01AE (Core0 runs on in its loop until then) |
| detach | both run: X0 and X1 move between the two reads after |
| gdb's exit | 0, and the gdbserver's 0 |

Control: the fake run above for the protocol. On the board, the pc ranges differ by core, which is what says the
threads aren't the same core twice.

### Run G1 results (2026-12-06, `nexus-runs/gdb-g1`): FAILED on the gdb side, two bugs

Three boots, all alike: gdb connected, saw both threads, and then printed a pc of 0x5C00_0140 (boot 3 0x6000_0140),
which is 0x4001_005C (0x4001_0060) byte-swapped: LOOP0, read little-endian. gdb-multiarch with no file and
powerpc:common defaults to little-endian, and target.xml can't say otherwise, so the script needs `set endian big`.
Then gdb read memory at the swapped pc, the load was refused (unmapped), and the gdbserver lost its JTAG engine on
that error (`on_core` hands the engine back only on success), so every later packet failed, including `detach`.
Both cores stayed halted after (X0 and X1 the same in the two reads after each boot). `set disassembler-options vle`
was refused too, but that was before `target remote`, when the architecture was still i386.

Fixed: `GdbCores::on` attaches, runs, parks and releases itself, so the engine comes back after any error, and
gdb1.gdb sets the endianness and moves the disassembler option after the connect.

## Run G2 (pre-registered): `gdb2.sh`, the same checks with the fixes

Same as G1 (gdb1.gdb, now with `set endian big`), three boots, the same predictions as G1's table. Added: a refused
memory read no longer ends the session, so if gdb reads an unmapped address the run goes on (the server log shows
the E reply).

### Run G2 results (2026-12-06, `nexus-runs/gdb-g2`): PASS

Every rc 0 (gdb, gdbserver, the reads), three boots, no error reply in any server log. Same values each boot:

| # | Got | Prediction |
|---|---|---|
| info threads | Thread 1 (Core0) at 0x4001_005C, Thread 2 (Core1) at 0x4001_01AA | held |
| thread 1 | pc 0x4001_005C, r6 0xC3F9_09B0 | held |
| thread 2 | pc 0x4001_01AA, r6 0x4E20; X0, X1 nonzero | held |
| x/3i with vle | `stxvp`, `clrrwi`, `.long`: Book E decoding, so the option doesn't take on powerpc:common | (no prediction) |
| stepi x2 | 0x4001_0060, then 0x4001_0064 | held |
| break 0x4001_0060, continue | Thread 1 hit, pc 0x4001_0060 | held |
| $r3 = 0x1000, stepi | X0 0x0000_1000, pc 0x4001_0064 | held |
| break 0x4001_01AE, continue | Thread 2 hit, pc 0x4001_01AE (Core0 back at 0x4001_005C) | held |
| detach, X twice | X0 and X1 both moving (e.g. boot 1: 0x56F66 --> 0xAAB50, 0xD13D4 --> 0x124FF4) | held |

So the gdbserver does what item 4 asked on the z7: registers, memory, breakpoints, step, both cores as threads,
halted and resumed together. Use it with:

```
dory e200 gdbserver --port 3333 --probe ... --tap-enable GP8 --khz 5000
gdb-multiarch -ex 'set endian big' -ex 'target remote :3333'
```

Not done: watchpoints (Z2-Z4: the DACs are there in e200_debug.rs), VLE disassembly (gdb 17 won't take powerpc:vle
as the target architecture; an ELF with the VLE flag might do it), `monitor reset`, vCont, non-stop.

## Run GD3 (pre-registered, fourteenth list item 1): gdb on the stock image

The two-thread view (N11) was checked on dual-loop.bin, where both cores run. On the stock image Core1 is held in
reset (nothing starts it), so the README's claim to check is 'just Core0'. `gd3.sh` + `gd3.gdb`, 3 boots, each:
`e200 reset`, 5 s, `status` and `pcfifo`, then gdb-multiarch on `e200 gdbserver` (Dory 5777w = a8485bb):

| # | Step | Prediction |
|---|---|---|
| 1 | `info threads` | one thread, Core0, in the stock loop (pc 0x0081_xxxx); no thread 2 |
| 2 | pc, r1, msr, lr, r0/r3/cr/ctr/xer | pc in 0x0081_xxxx, r1 in SRAM (0x4000_0000-0x4007_FFFF), msr with EE set (the image takes PIT interrupts) |
| 3 | `info mem`, `x/2wx 0x800000` | the C55 blocks as flash regions (README); the RCHW word 0x005A_0000 or 0x015A_0000 (a reading) |
| 4 | 0x4007_FF00: write 0x5A5A_1234, read back, put the old word back | reads back 0x5A5A_1234, then the old word |
| 5 | `hbreak *0x0081aa2c` (the loop's wait), continue twice | 'Breakpoint 1' twice, pc 0x0081_AA2C |
| 6 | two `stepi` | the pc moves on from 0x0081_AA2C each time (masked step, Q12) |
| 7 | `thread 2`, `rwatch` | `thread 2`: refused (no such thread). `rwatch`: Z3 isn't implemented, so gdb refuses it, either straight away or on the next resume (the stepi after) |
| 8 | `monitor status`, `dis`, `safety`, `edma a`, `etpu status a` | the CLI's output for each (README); safety as SF2 (NCF_S1 0xC00) |
| 9 | `monitor reset halt`, flush, pc | pc 0xFFFF_FFFC (README) |
| 10 | detach, then `status`, `pcfifo` | the stock image boots again from the reset: OSR 0x201, PC FIFO targets in 0x0081_xxxx |
| 11 | `gdbserver --cpu 1` | refused or an empty session: Core1 is held in reset, so nothing to serve (no prediction on which) |

Out of the run: `monitor flash` (G4 by the run's own rule: no flash writes in this list) and Core1 halts (never
without `--allow-ncf42`, and Core1 doesn't run on stock). The README's sentence 'it halts both cores when gdb
connects' is out of date since N11 (Core1 is read-only now, `--allow-ncf42` halts both); I'll fix that whatever GD3
shows.

### Run GD3 results (2026-12-06, `nexus-runs/gd3`, Dory 5777w a8485bb)

gdb rc 0 and server rc 0 on all 3 boots; every CLI command rc 0 (23 of 23). The three gdb transcripts are the same
apart from where Core0 was caught in the idle loop (0x0081_AB42 or 0x0081_AB2E) and CR.

| # | Got | Prediction |
|---|---|---|
| 1 | one thread, 'Thread 1 (Core0)' at 0x0081_AB2E/AB42; server JSON `cores: 1` | held |
| 2 | pc in the loop, r1 0x4000_2FF0, msr 0x9000 (EE, ME), lr 0x0081_AB0E, ctr 0x0081_456E | held |
| 3 | `info mem`: the C55 blocks as flash regions (four 64 KB at 0, 32 x 256 KB from 0x80_0000), the rest rw; RCHW 0x015A_0000, entry 0x0080_0400 | held |
| 4 | 0x4007_FF00: 0 --> 0x5A5A_1234 --> 0 | held |
| 5 | `hbreak` (Z1) at 0x0081_AA2C: 'Breakpoint 1' twice, pc 0x0081_AA2C | held |
| 6 | stepi: 0x0081_AA30, then 0x0081_AA32 | held |
| 7 | `thread 2`: 'Unknown thread 2.'. `rwatch`: gdb takes the command, then the server answers Z3 with an empty reply (not supported) and gdb says 'Could not insert hardware watchpoint 2 ... You may have requested too many hardware breakpoints/watchpoints', aborting the stepi | held (on the resume) |
| 8 | `monitor status`, `dis`, `safety` (as SF2), `edma a` (EMLM, ch0/ch3 as before), `etpu status a` (DID 0x4822_401D, running, DS STP) | held |
| 9 | `monitor reset halt`: pc 0xFFFF_FFFC | held |
| 10 | after detach: OSR 0x201, PC FIFO all 0x0081_AB2E | held |
| 11 | `gdbserver --cpu 1`: the server refuses before it listens ('Core1 is held in reset (OSR 0x241 [MCLK RESET]): nothing running to look at', rc 1), so gdb only sees 'Connection timed out' | (a reading) |

So on the stock image the gdbserver is a one-core server, as the README says; the two-thread view needs Core1
running (N11 on dual-loop). What doesn't work: watchpoints, Z2-Z4 are unanswered, and gdb's own message for that
blames 'too many' breakpoints, which is misleading. And `--cpu 1` on stock leaves gdb to time out where the server
already said why. Docs fixed: the README said the server 'halts both cores when gdb connects', true only of
`--allow-ncf42` since N11.

## Run GW1 (pre-registered, fifteenth list): gdb watchpoints on the stock image

G8064 built (dory 5f5af32): Z2/Z3/Z4 go to Core0's DAC1-2 (`e200_debug::set_watch`, the same arming
as `e200 capture`), two at once, one word each; a stop on one is reported as `watch:`/`rwatch:`/`awatch:` with the
address, read from EDBSR0's DAC bits (or, if that's empty, the one DAC set). The fake test runs a load/store loop in
SRAM and gets all three kinds.

The word: NX1's capture showed the stock image's interrupt entry at 0x0081_1AB0 doing `e_stwu r1,-80(r1)` then
`e_stmvsrrw` at r1+12, with r1 0x4000_2FF0 in the idle loop. So 0x4000_2FAC is the saved SRR0 (where the interrupt
came in: one of the idle loop's few pcs, so its value changes now and then) and 0x4000_2FB0 the saved SRR1.

`gw1.sh` + `gw1.gdb`, 3 boots, each: `e200 reset`, 5 s, the CLI's DAC counts in 1 s (`count --dac`: 0x4000_2FAC write
and read, 0x4000_2FB0 write and read, 0x4000_2FA0 write), then gdb-multiarch on `e200 gdbserver`: for each of `watch`,
`rwatch`, `awatch` on 0x4000_2FAC, 20 continues, counting stops, the pc at each and the word; delete; then `monitor
status` and detach. After: `e200 clear`, status (a `go` if halted), pcfifo, safety.

| # | Prediction |
|---|---|
| counts | 0x4000_2FAC write and read about 1,050 a second each (NX1: about 5,250 stores a second in the frame, five per entry), FA0 write the same. 0x4000_2FB0: I don't know whether a DAC sees the second word of an `e_stmvsrrw`/`e_lmvsrrw`; my guess is yes (each word is its own access on the bus), so about 1,050 |
| `rwatch` | 20 stops in a few seconds, each 'Hardware read watchpoint', pc just after the ISR's `e_lmvsrrw` (0x0081_1Bxx, a reading) |
| `awatch` | 20 stops, 'access (read/write)', pcs from both the entry (just after 0x0081_1AB4) and the exit |
| `watch` | fewer stops a second than the other two: gdb only reports a write that changes the value, so equal SRR0s pass silently (gdb resumes by itself). 20 inside the 180 s limit if the idle loop's pcs alternate, which I expect |
| after | detach leaves no DAC set (`clear` finds 0), OSR 0x201, PC FIFO in the idle loop, FCCU NORMAL, NCF_S1 0xC00 |

gdb's `have_nonsteppable_watchpoint` on PowerPC means it steps one instruction after each hit with the watchpoints
out, so each stop costs a step too; fine here.

### Run GW1 results (2026-12-06, `nexus-runs/gw1`, dory 5f5af32 in ~/dory-n42)

As predicted, 3 boots of 3: gdb rc 0, server rc 0, every CLI command rc 0 (17 of 17).

| | Boot 1 | Boot 2 | Boot 3 |
|---|---|---|---|
| CLI counts in 1 s: 0x4000_2FAC write / read | 1002 / 1001 | 1002 / 1002 | 1001 / 1001 |
| 0x4000_2FB0 (second word of the multiple) write / read | 1002 / 1002 | 1002 / 1002 | 1002 / 1002 |
| 0x4000_2FA0 write | 1007 | 1007 | 1006 |
| `watch`: gdb stops / DAC hits (server `T05watch`) / time | 20 / 27 / 2.93 s | 20 / 28 / 3.02 s | 20 / 28 / 3.06 s |
| `rwatch`: stops / time | 20 / 2.33 s | 20 / 2.28 s | 20 / 2.32 s |
| `awatch`: stops / time | 20 / 2.25 s | 20 / 2.18 s | 20 / 2.25 s |

- Where each stops: `watch` at 0x0081_1AB8 (just after the entry's `e_stmvsrrw`), `rwatch` at 0x0081_1AF2 (just
  after the exit's load), `awatch` 10 at each. The server's stop replies say the right kind every time (60 of 60
  `awatch:`/`rwatch:`, `watch:` for the rest) and gdb printed its 'Hardware ... watchpoint' line and value for each of
  the 60 stops.
- `watch` took 27-28 DAC hits to give gdb 20 changes: the other 7-8 stored the same SRR0 again and gdb resumed on its
  own, as it should. The words seen were the idle loop's pcs (0x0081_AB2E, AB36, AB38, AB3C, AB42, AB46).
- `rwatch` and `awatch` saw the same word all 20 times on a boot: after each stop the next interrupt is already pending,
  so it comes in at the same pc every time. That's a halt-per-hit side effect, not the watchpoint's.
- gdb removes, steps and puts back the watchpoint around every stop (`have_nonsteppable_watchpoint`): 67-68 Z, z and s
  packets each a boot. About 110-150 ms a stop, all of it USB round trips.
- A DAC does see the second word of `e_stmvsrrw`/`e_lmvsrrw` (0x4000_2FB0 counts the same as 0x4000_2FAC), so a watch
  on any word of a load/store multiple works.
- After detach: `clear` found 0 watchpoints left (detach clears them), OSR 0x201, PC FIFO 0x0081_AB2E, FCCU NORMAL
  with NCF_S1 0xC00, as SF2. No `go` was needed.

G8064 closed: gdb watch, rwatch and awatch work on Core0, two at once, from a real gdb on the stock image.

## Run GD4 (pre-registered, sixteenth list item 1): `--cpu 1` on stock tells gdb why

GD3 found `gdbserver --cpu 1` on the stock image refusing before it listened, so gdb only got a connect time-out.
Now (dory 6f9d541, 5995095) it listens anyway for `--wait-s` (10 s), answers gdb's qSupported with `E.<reason>` and
'?' with W00, then fails with the reason. Tried against gdb 17 on the bench with a stub first: an error reply to '?'
is taken as a stop and gdb goes on and hangs, which is why '?' gets W00 instead.

`gd4.sh`, 3 boots: `e200 reset`, 3 s, `gdbserver --cpu 1 --log`, gdb-multiarch `target remote`, then `status`.
Prediction: gdb prints 'Remote failure reply: Core1 is held in reset (OSR 0x241 [MCLK RESET]) ...' and 'The target
is not running', and ends within a second or two; the server ends rc 1 with the same reason; OSR 0x201 after (Core1
was never touched beyond the OSR read, Core0 never halted).

### Run GD4 results (2026-12-06, `nexus-runs/gd4`, ~/dory-n43 = 5995095)

As predicted, 3 boots of 3. gdb printed 'warning: Remote failure reply: Core1 is held in reset (OSR 0x241 [MCLK
RESET]): nothing running to look at' and 'The target is not running (try extended-remote?)' and went on to its next
command, 0.33-0.37 s from start to end, rc 0. The server ended rc 1 with the same reason in its JSON. OSR 0x201
after each.

## Run GW2: range watchpoints (seventeenth list, pre-registered 2026-12-06)

A gdb watch wider than a word, or one that crosses a word boundary, now goes to both DACs as one range (DBCR2 DAC12M
0b10: DAC1 <= address < DAC2), reported at its low end. Only one such watch at a time, and nothing else watched beside
it. The compare is on each access's own address, so an access that starts below the range doesn't hit, even if it
runs into it. That's how `capture --end` already works; the fake test has a word range, a crossing word, and the
refusals.

`gw2.sh` + `gw2.gdb`, 3 boots, each: `e200 reset`, 5 s, then gdb on `e200 gdbserver`, 20 continues for each of:

| # | gdb command | Prediction |
|---|---|---|
| R1 | `watch *(char(*)[8])0x40002fac` (saved SRR0 + SRR1) | one `Z2,40002fac,8`; `monitor status` shows the range; 20 stops, every stop reply `watch:40002fac`, pc 0x0081_1AB8 as GW1. About as many DAC hits as GW1's 27-28 (SRR1 doesn't change, so gdb still skips equal values) |
| R2 | `rwatch *(char(*)[8])0x40002fae` (crosses into the SRR1 word) | `Z3,40002fae,8`; 20 stops, `rwatch:40002fae`, pc 0x0081_1AF2. The load of 0x2FAC starts below the range and doesn't hit, so every hit is the multiple's second word (0x2FB0) |
| R3 | `awatch *(char(*)[16])0x40002fa0` (back chain to SRR1) | `Z4,40002fa0,10`; 20 stops `awatch:40002fa0`. pcs: I'd guess 0x0081_1AB4 (after the `e_stwu`) for most, since that's the first access each entry and the halts keep an interrupt pending |
| R4 | `rwatch *(unsigned int *)0x40002fac` after the ranges | `Z3,40002fac,4`; 20 stops `rwatch:40002fac` as GW1: a single watch works again once a range is cleared (DBCR2 back to exact compares) |
| after | | detach leaves no DAC set (`clear` finds 0), OSR 0x201, FCCU NORMAL |

If gdb splits the 8- or 16-byte watches into words itself, I'd see `Z2,...,4` packets instead, R1 would work on
two single DACs, and R3 (four words) would get a refusal at its third word and 'Could not insert'. I don't expect
that (remote targets get the whole length unless `remote hardware-watchpoint-length-limit` is set).

### Run GW2 results (2026-12-06, `nexus-runs/gw2`, dory 1c4091f in ~/dory-n44)

As predicted, 3 boots of 3, except one pc I hadn't thought of in R2. gdb rc 0, server rc 0, every CLI command rc 0
(14 of 14).

| | Boot 1 | Boot 2 | Boot 3 |
|---|---|---|---|
| R1 `watch` 8 bytes at 0x2FAC: stops / DAC hits / time | 20 / 28 / 3.28 s | 20 / 26 / 2.85 s | 20 / 31 / 3.27 s |
| R2 `rwatch` 8 bytes at 0x2FAE: stops / time | 20 / 2.33 s | 20 / 2.51 s | 20 / 2.23 s |
| R3 `awatch` 16 bytes at 0x2FA0: stops / time | 20 / 2.21 s | 20 / 2.22 s | 20 / 2.30 s |
| R4 `rwatch` one word at 0x2FAC, after: stops / time | 20 / 2.12 s | 20 / 2.27 s | 20 / 2.14 s |

- gdb sent each watch whole (`Z2,40002fac,8`, `Z3,40002fae,8`, `Z4,40002fa0,10`), never split into words, and every
  stop reply named the range's low end with the right kind (`watch:40002fac`, `rwatch:40002fae`, `awatch:40002fa0`).
- R1 stopped at 0x0081_1AB8 every time, as GW1.
- R2 (the miss): 10 stops at 0x0081_1AF2, as predicted, and 10 at 0x0081_1AD8. The instruction before that is
  `e_lmvsprw 20(r1)` at 0x0081_1AD4, the ISR's restore of CR, LR, CTR and XER, which reads 0x2FB4 first. That's inside
  0x2FAE-0x2FB6 and I'd left it out. So the hit is right and my prediction was wrong.
- R3's 20 stops were spread evenly, 4 at each of five pcs, and each is an access inside 0x2FA0-0x2FB0: 0x0081_1AB4
  (after the `e_stwu` back chain), 0x0081_1AB8 (after `e_stmvsrrw`), 0x0081_1ABA (after `se_stw r3,8(r1)`),
  0x0081_1AEE (after `se_lwz r3,8(r1)`) and 0x0081_1AF2 (after `e_lmvsrrw`).
- R4, a single word after three ranges, worked as in GW1: clearing a range puts DBCR2 back to exact compares.
- `monitor status` from inside gdb's Python printed nothing (gdb writes a monitor reply to its console, not to the
  string), so the range's status line wasn't seen on the board. The fake test checks that line.
- After detach: `clear` found 0, OSR 0x201, FCCU NORMAL, all 3 boots.

## Run GC1: the two-thread gdbserver on a Dulse two-core image (nineteenth list, pre-registered 2026-12-07)

N11 (core1-nohalt.md) did this on the hand-built dual loop; this is the same on dulse's examples/devb_dual
(`devb_dual_long.bin`, as CD1: N = 200,000,000, COUNT/STEPS0/STEPS1/DONE at 0x4004_0000-0C, `main`
0x4000_0324-035A, `core1` 0x4000_0440-0FFF), with a Core0 watchpoint while Core1 runs, and NCF 42 read inside
the session with `monitor safety` (through Core0's Nexus, so the session needn't end to look). No Dory change:
`gdbserver` with Core1 running already serves it as read-only thread 2.

Registers: without a halt the e200z7 shows Core1's PC FIFO and OSR and nothing else (GPRs and SPRs go through
the CPU scan register, which only means anything in debug mode), so thread 2 has the pc (newest FIFO entry) and
every other register `<unavailable>`. That's the 'where possible'.

`gc1.sh`, 3 boots, each: reset --halt, run-ram, `safety --clear-ncf 42`, then `gdbserver` and `gc1.gdb`; NCF_S1
and the four counters read twice before and after; reset to stock.

| # | Prediction |
|---|---|
| threads | 'Core0' and 'Core1, read-only' |
| NCF 42 | clear at connect, with Core0 halted, after the steps and at the end (`monitor safety` shows NCF 43 only), and after the detach |
| thread 1 pc | in `main` or the SEMA4 code it calls (0x4000_0000-0x4000_043F) |
| thread 2 pc | in `core1` (0x4000_0440-0FFF); r0, r1, lr `<unavailable>` |
| watch STEPS0 (thread 1), continue | stops on thread 1 ('Hardware watchpoint'), pc in `main`, just after the store |
| Core0 halted there | STEPS0 the same in two reads 0.5 s apart, STEPS1 and COUNT moving (the gate is released before STEPS0's store); thread 2's pc still in `core1` |
| stepi x2, thread 1 | the pc moves each time |
| thread 2 stepi, register write, memory write | stepi: gdb's 'Remote failure reply' warning (my try prints NOT REFUSED, as N9/N11); the register write refused with the read-only reply; the memory write 'Cannot access memory' |
| monitor status | core 0 OSR with DEBUG and a pc, core 1 OSR 0x201 read-only |
| detach | gdb rc 0, server rc 0; after: all three counters moving, NCF 42 clear |
| end | stock image, OSR 0x201 |

### Run GC1 results (2026-12-07, `nexus-runs/gc1`, dory e4fe7d3 in ~/dory-n47)

As predicted, 6 boots of 6 (it ran twice: a lockrun I'd stopped on my side wasn't really stopped, took the lock after
PL1 and ran GC1 once, then mine ran it again; the per-step files are the second run's, `score.txt` has both). Every
command rc 0, gdb and server rc 0, stock at the end with OSR 0x201.

| # | Every boot |
|---|---|
| threads | 'Core0' and 'Core1, read-only'; Core0 at 0x4000_0350-03C6 at connect, Core1 at 0x4000_0460, 0484 or 0496 |
| thread 2 registers | r0, r1, lr `<unavailable>`, pc from the FIFO |
| `monitor safety` at connect, halted, end | NCF 43 ERROR_IN alone (NCF_S1 0x800); 42 clear the whole session |
| watch STEPS0, continue | 'Thread 1 hit Hardware watchpoint 1', pc 0x4000_03C2 every boot |
| Core0 halted there, 0.5 s apart | STEPS0 the same, STEPS1 up by about 0x7000 and COUNT by the same (e.g. boot 1: STEPS1 0x312D2 --> 0x383D6, COUNT 0x5E433 --> 0x65432) |
| stepi x2, thread 1 | 0x4000_03C2 --> 03C6 --> 03CA |
| thread 2 stepi / register write / memory write | gdb's 'Remote failure reply' warning and 'Thread 2 stopped' (so NOT REFUSED in my try, as N9 and N11) / the read-only reply / 'Cannot access memory' |
| monitor status | core 0 OSR 0x209 [MCLK DEBUG] pc 0x4000_03CA; core 1 OSR 0x201 read-only, last branch target in `core1` |
| after the detach | NCF_S1 0x800, all three counters moving |

So the two-thread session works the same on a Dulse-built two-core image as on the hand-built loop: Core0 halts,
watches and steps while Core1 keeps counting through the semaphore, and nothing here sets NCF 42. Without a halt,
the pc is all there is of Core1's registers.

