# Take control in the package view (W8 addition)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Session d152-pkg, 2026-12-03, from the owner's "Yes, add the Take control toggle". On top of dory-probe master
6cb1eb0. Bench logs in `bench/pkg-2026-12-03/f407/`.

## What it does

The F429 problem: a plain `pkg get` reads ports whose clocks the firmware left off, so their registers read 0 and the
pad says 'its port's clock may be off'. Two ways round it now:

- `dory pkg get --setup`: halt, save, turn the part file's setup on (the port clocks), read every pad, then put it all
  back and resume. It writes RCC, so `--setup` makes it pintest (plain `pkg get` stays inspect). Boundary scan refuses
  `--setup`, as it needs no clocks.
- `pkg take` / `pkg release` and a Take control toggle in the package view. Take halts the core and turns the clocks on,
  and the session keeps that between requests. In the hold, `pkg get` reads every pad's real state and each `pkg set`
  (a pad click) changes that pin inside the same hold, so nothing gets put back between clicks. Release (or Stop, or
  Disconnect) puts every register and the clocks back, and resumes the core if it was running. The toggle is greyed
  for boundary scan with the reason.

I picked the session keeping the backend's saved registers (docs/152 Q2: a session keeps the halt) over one
long-running `pkg hold` request. A session runs one request at a time, so a long request would block Live's reads and
every other view until it ended, and each pin change would need a side channel into it. With the state in the
session's bench, a click is an ordinary `pkg set`, Live is an ordinary `pkg get`, and the usual refusal() checks,
`--allow` and greyed roles all apply unchanged.

While a hold is on, the session refuses what would break it from under it: `go`, `reset`, `flash`, `run-ram`,
`stub`, `pins`, `check`, `doctor`, `bs ...`, `bus ...`, `pkg cross` and anything `--via bs` (refused_by_policy, hint
"pkg release first"). `halt`, reads, `why` and so on still work.

## When the page goes away

- Release, Stop or Disconnect: put back. Disconnect waits for the release before it closes (a new
  `session.beforeClose()` in session.js, and main.js awaits `session.close()`; both are d152-gui's files, these are the
  only edits).
- WebSocket (native `dory serve --ws`), tab closed or killed, or the connection drops: the session ends on the
  native side and puts everything back as it drops. Same for `dory serve` when its stdin closes.
- WebUSB (the dory in wasm), tab closed or killed: nothing can put it back. **NOTE:** the core stays halted with the
  port clocks on until the next connect, or a reset. The page keeps the hold's record (the put-back writes) in browser
  storage, and the next connect on this probe shows "A pin hold left by an earlier page" with Put back (which sends the
  record as a file and runs `pkg release --left`) and Forget it (after a reset). The in-control line under the toggle
  says this while you're in control, and says the other thing over a WebSocket.
- Native `dory serve` killed outright: the record is also in the temp folder (`dory-hold-SERIAL.json`). The next
  session's facts carry `left_hold` (the page shows the same banner), and `dory pkg release` from any process puts it
  back.

The wasm can't release from the session's Drop the way the native one does, as `dory_close` isn't an export that can
wait on WebUSB (it would trap), hence the page doing it.

## Checks

Fake bench (f4): session tests for the take, two sets in one hold, the refusals, release, the session's end putting
it back, and put-back from a record after a dead process. Goldens: `pkg get --setup` (the same pads read 'unknown'
without it), `--setup` refused over boundary scan, `pkg take` refused outside a session, `pkg release` with nothing
held. On the page (the fake over wasm): Take control, PA9 high went orange with no pad unknown, a reload stood in for a
killed tab and gave the banner, Put back cleared it, Disconnect while in control released first, the toggle greyed on
boundary scan. No console errors.

F407 custom board (Dory D862B9E03D302176), `take_control.log`, through `dory serve`:

| | Pads unknown (clock off) | Core |
|---|---|---|
| `pkg get` | 34 of 82 | running |
| after `pkg take` | 0 of 82 | halted |
| `pkg set PD7=low PE2=up`, then `PD7=high` | 0 (PE2 still pulled up after the second set) | halted |
| `go` | refused | halted |
| `pkg release` | | running |

Then a session killed while holding PD7 low: `dory why` from a fresh process said halted, the next session's facts had
`left_hold`, and `dory pkg release` (a fresh process, from the temp file) put the 25 registers back and resumed it.
`get_setup.log` has `pkg get --setup` on the command line: PE2 and PC13 read 'input, no pull' with it and 'clock may be
off' straight after without it, so the clocks went back off. The blink ran on after each (PD7 is its LED, which is why
PD7 differs between those two reads).

The F429 wasn't used: the coordinator's page server holds it.
