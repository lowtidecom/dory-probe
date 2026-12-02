# Outbox: dory pins find (branch dory-pins-find, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-12-01. You asked "can you build that? I have a SWD target specifically I want to try against", so this is
`dory pins find`, which finds SWD (then JTAG) on any Pico pins, JTAGulator style. From master 0ee4312, merged to master,
NOT pushed. Host only, so no firmware change and nothing reflashed. The F429 Dory still has `e5-final` at level `full`.

## What it does

`dory pins find --pins LIST [--khz N] [--swd-only] [--json] --probe SERIAL`, level full, an entry in
`host/src/commands.rs` (so the README row, `--json` and the MCP level come from the table). The search is
`host/src/pins_find.rs`, the command `host/src/find_cli.rs`.

1. The `dory pads` survey on the listed pins first (pulled up, released, read, then down). It warns if nothing holds any
   of them, since that's usually an unpowered target or no GND.
2. SWD on every ordered pair (SWCLK, SWDIO): PINMAP, line reset + JTAG-to-SWD + line reset, read DPIDR. If that
   gets no answer, the same again after a dormant wake (selection alert + SWD activation code), for an SWJ-DPv2 that
   was left dormant. A hit needs ACK OK, good parity (the probe checks that), and a DPIDR that looks like one (bit 0
   set, designer not 0 or 0x7FF, version 1-3). Then it's read again, and once at a tenth of the clock, and only counts
   as `confirmed` if all three agree. Every hit gets reported, not just the first.
3. JTAG on every ordered triple (TCK, TMS, TDO). I didn't copy doctor's 4-pin permutation search, because reading an
   IDCODE doesn't need TDI at all (Test-Logic-Reset loads IDCODE or BYPASS into DR). So it's n(n-1)(n-2) tries
   instead of n(n-1)(n-2)(n-3), with some other listed pin standing in as TDI. A hit is bit 0 set, a JEP106 code
   that isn't 0x7F, and the same 32 bits read twice. Then TDI: each remaining pin is tried with the chain in BYPASS
   and a 64-bit pattern sent through, which has to come out one bit late per TAP. Wrong TDI pins never pass, since
   the target's own TDI pull-up means ones go in.
4. Refused by name, from `pins_find::DORY_OWN`: GP1 (Dory's nRESET), GP4/5 and GP12/13 (the two UARTs), GP25 (the
   LED), and GP23/24/29 (not on the header). GP26 is allowed, as nothing in the firmware uses it for VTref (no ADC
   code at all).
5. Each try finishes with DAP_Disconnect, which puts the debug pins back to inputs with no pulls. At the end the
   listed pins get PADS with no pull, and Dory's map is back to 2,3,6,7, even if the search errored part way.
6. The wire-error step-down (dap.rs) is off for the search, since no-ACK is the normal result on most pairs.

Small changes beside it:

- `doctor::pinmap` now says "refused by the probe's lock: it needs level full" for status 2. It used to say "a
  debug port is connected", which sent me looking at the wrong thing.
- The `f4` fake bench is wrapped in `fake_bench::Wired`, so the target answers only on its own wiring (2,3,6,7, as
  the real F429 is). Wrong SWD pins read no ACK, wrong TCK/TMS/TDO read all ones, and a wrong TDI feeds ones in. The
  fake Dory's PINMAP sets it (a thread-local, so tests don't see each other's). The existing golden files are all
  unchanged, so none of the old commands noticed.
- README: the table row, plus "More about" rows for `pins find` (the electrical warning) and `dory lock raise` (only
  press during the raise, from this morning's run).

## Bench (F429 Dory D63AAE3CF3F431C4, NUCLEO-F429ZI wired GP2/3/6/7, nucleo-f429.lock held)

| Run | Result |
|---|---|
| `--pins 2,3,6,7,8,9,10,11` | SWD: SWCLK GP2, SWDIO GP3, DPIDR 0x2ba01477, confirmed. JTAG: TCK GP2, TMS GP3, TDI GP6, TDO GP7, IDCODE 0x4ba00477, 2 TAPs. Nothing else. 56 SWD + 336 JTAG tries in 1.2 s |
| the same, 5 more times (`--json`) | the same hits all 5 times |
| `--pins 8,9,10,11` (the target's pins left out) | nothing, 0.1 s |
| `--pins 2,3,6,8,9` (no TDO listed) | SWD found, JTAG nothing |
| `--pins 2,3,7,8,9` (no TDI listed) | SWD found; JTAG TCK/TMS/TDO found, "TDI is on none of the listed pins" |
| `--swd-only --khz 4000` on all 8 | SWD found, 0.2 s |
| `dory scan` and `dory pads` afterwards | both normal, so the map and pins are back as they were |

The survey said GP2 low, GP3/6/7 high (an STM32 at reset), GP8-11 floating, as expected.

Broken by hand once: `bypass_ok` made to always say yes, with the fake's pins listed so a wrong TDI (GP8) comes
before the right one. `the_f4_bench_through_the_probe_path` fails with it and passes without it.

Tests: 8 unit tests in pins_find.rs (pins refused by name, sane IDs, a pair and not its swap, JTAG with its TDI,
a dead target, and the f4 fake through the real probe path found/unpowered/pins left out), plus 3 golden CLI cases.
`scripts/ci-local.sh host` passes.

## Not run / not done

- Target unpowered on silicon: the NUCLEO runs off its ST-LINK USB and I can't switch it off from here. The fake
  covers it, and the pins-left-out run is the silicon control.
- The reset search. You said optional, later, and it's easy to add as an opt-in `--reset`: pulse each remaining
  pin low through PINDRIVE and watch DHCSR S_RESET_ST. The fake would need S_RESET_ST first.
- Multi-drop SWD (an RP2040's TARGETSEL). A plain line reset gets no answer from one of those, so it would show up as
  nothing found.
- Anything other than 3.3 V I/O. The Pico drives 3.3 V, so a 1.8 V target needs a level shifter.

## Your target

Questions in the usual form:

Q1: which pins to wire for your SWD target?
- Proposed: up to eight of the target's candidate pins on GP2, GP3, GP6, GP7, GP8, GP9, GP10, GP11, each through a
  ~100 R series resistor, plus target GND to a Pico GND, with the target powered on its own. If one of the pins is
  known to be reset, put it on GP1.
- Detail: if the hit lands on GP2/GP3, every other `dory` command works straight away with no rewiring. If it lands
  somewhere else, the output says which two wires to move. Check the target's I/O is 3.3 V first.
- Detail: the target is a 3.3 V STM32F407 on a custom board (from the coordinator), on a fresh third Pico 2 that
  f407-bringup is setting up, so its serial comes from `dory list`. A fresh Dory starts at level `full`. An F407 should
  come back with DPIDR 0x2ba01477 and the chain 0x4ba00477 + 0x06413041. Its PA13/PA14 are SWDIO/SWCLK and PA15/PB3
  are JTDI/JTDO, if the board brings them out.
- Example: `cd C:\dev\dulselang\dulse-dory\host; cargo build --release; target\release\dory.exe list`, then
  `target\release\dory.exe pins find --pins 2,3,6,7,8,9,10,11 --probe SERIAL` (add `--swd-only` to skip JTAG,
  `--json` for the record).

Q2: the reset search next, or leave it?
Decided 2026-12-01 (owner): build it now, as an option (opt-in flag), not the proposed wait. Owner: "do the reset search so it is an option as well".
- Proposed: leave it until your target shows whether it's needed.
- Detail: opt-in only, since it pulls each unknown pin low for a few ms.

## Q2 built: `--reset-search` (2026-12-01 night, branch dory-reset-search)

Opt in, as the owner asked. Without the flag nothing changes (the old goldens are the same). With it, after
the SWD search, each listed pin that isn't SWD's or JTAG's gets pulled low for 5 ms with Dory's PINDRIVE op and let
go (an input again; the pulls come off at the end with the rest). 20 ms later DHCSR is read over the SWD found.
S_RESET_ST (bit 25) says the core was reset since the last read, and reading clears it. A target that stops
answering and comes back within 300 ms counts as reset too; one that doesn't come back stops the search there,
with a warning.

The gotcha I worried about is a target that resets by itself (a watchdog), which would make every pin look like
its reset. So before the first pull there's a control: the same wait with nothing pulled, and if the core reset
anyway the search stops and says so. Each hit then gets a second control and a second pull, and only a pin that
resets it both times is reported as the reset. One that does it once is listed as not counted.

It needs SWD (it watches the core through it), so with only JTAG found it says it's skipped. Dory's own pins are
still refused by name, GP1 included.

Fake: `--fake f4-rst` is the f4 with its NRST on GP9, and the fake probe's PINDRIVE tells it. Unit tests cover the
hit (with the debug pins skipped and pulled twice), no NRST, a self-resetting target (stops before any pull), a
target lost after a pull, a pin that resets once only, and the whole thing through the real probe path (every
pull let go, the pads released at the end). Two mutants (ignore S_RESET_ST, skip the control) each fail a test.
New goldens pins-find-reset and pins-find-reset-none; commands.json and the README table/notes changed.

## On the F429 (Dory D63AAE3CF3F431C4, nucleo-f429.lock)

The Nucleo's NRST is on GP1, which is Dory's own nRESET and so refused, and GP8-GP11 aren't connected. So the
only result possible on this wiring is "none":

```
== 2026-12-01T22:35:12 dory-reset-search db1f763 + uncommitted
$ dory pins find --pins 2,3,6,7,8,9,10,11 --reset-search
pins, each pulled up then down by Dory and released:
  GP2  the target holds it low
  GP3  the target holds it high
  GP6  the target holds it high
  GP7  the target holds it high
  GP8  nothing holds it (unconnected, or the target unpowered)
  GP9  nothing holds it (unconnected, or the target unpowered)
  GP10 nothing holds it (unconnected, or the target unpowered)
  GP11 nothing holds it (unconnected, or the target unpowered)
SWD at 1000 kHz on 56 pairs, then JTAG on 336 TCK/TMS/TDO triples
  SWCLK GP2, SWDIO GP3: DPIDR 0x2ba01477
  TCK GP2, TMS GP3, TDI GP6, TDO GP7: IDCODE 0x4ba00477, 2 TAP(s)
SWD: SWCLK on GP2, SWDIO on GP3 (DPIDR 0x2ba01477)
JTAG: TCK on GP2, TMS on GP3, TDI on GP6, TDO on GP7 (IDCODE 0x4ba00477, 2 TAP(s))
56 SWD and 336 JTAG tries in 1.1 s; the listed pins are inputs with no pulls again, Dory's map 2,3,6,7 back
  reset search: GP8 low for 5 ms
  reset search: GP9 low for 5 ms
  reset search: GP10 low for 5 ms
  reset search: GP11 low for 5 ms
reset search: none of GP8, GP9, GP10, GP11 reset the core
rc 0
== detector check: DHCSR (0xE000EDF0) S_RESET_ST is bit 25 (0x02000000)
peek (clears it): 0xe000edf0: 0x01010001
peek again (no reset): 0xe000edf0: 0x01010001
reset --pin (GP1 NRST) rc 0
peek after: 0xe000edf0: 0x03010001
peek again: 0xe000edf0: 0x01010001
```

The second part checks the detector itself on this silicon, by hand: S_RESET_ST shows up after an NRST pulse
(0x03010001) and is gone on the next read. I haven't seen the whole search find a real reset pin yet. Wiring the
Nucleo's NRST to GP8 as well as GP1 (or trying it on the owner's F407 board) would do that.

DORY-NEXT isn't touched on this branch (master's checkout has someone's uncommitted lines in it); the line for
it: "`dory pins find --reset-search` (opt in): pulls each other listed pin low 5 ms and reads S_RESET_ST; fake
and F429 checked (none on the F429's wiring), not yet seen to find a real reset pin."
