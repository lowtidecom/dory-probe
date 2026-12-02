# Session F outbox: streaming in a session (branch dory-f-stream, dory-probe)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

2026-12-01, evening. Session C's Q3 (`2026-12-01-dory-c-mcp.md`), decided "as proposed, as one piece": event lines
in `dory serve`, MCP progress notifications, and the UART tap kept on for the whole session with a host buffer.
Session C wasn't reachable, so it came to me. On branch `dory-f-stream` with master merged in, NOT merged to master
and NOT pushed (the coordinator merges and pushes).

Also on this branch: the W1 Q1 run at `full` (below), in `2026-12-01-dory-w1-page.md`.

## W1 at full

`python web/serve.py --check` on master db1f763, the F429 Dory at `full`, under the lock: 4 of 4 the same, now with
real output. `pads` 8 lines, `doctor` all 38 (pins, SWD, JTAG, the sweep, pad settings, sample point, the default
clock), 3.5 s on the page. Nothing to fix. `out/webusb-w1-20261201-222632.json`.

## What a session does now

- Event lines. A long command sends what it sees as it goes, `{"id": N, "event": {...}}` with its request's id,
  before its answer (which still has all of it). `kind` is `sample` (Cortex-M `watch`, e200 `sample`), `hit`
  (`capture` both ways, e200 `capture`) or `uart` (`uart read`, `reset-capture`: each tap record, its probe
  time and text).
- MCP progress. A `tools/call` with `_meta.progressToken` gets each event as `notifications/progress` on that
  token, `progress` counting up, the event's JSON in `message`. With no token there are none (MCP's rule), and
  the result is as before.
- The tap. A session turns the tap on at the start (ports 0 and 1, 115200) and leaves it on. Every TAP record
  that comes on Dory's interface lands in a host buffer (4 MB, the oldest let go past that, and the read says
  so), whoever is reading at the time: a `TapCatch` link sits under the session's shared one, so a `peek`'s
  `request()` that skips a record doesn't lose it. Between requests the serve and mcp loops take what's waiting
  every 20 ms (stdin on its own thread now). `uart read --since "session start"` gives the lot, `--since "last
  read"` what came since; outside a session `--since` is a usage error. A plain `uart read` still means from now.
  `uart selftest`'s loopback bytes aren't kept (they aren't the target's), and a `uart` command in a session
  no longer turns the tap off at its end.
- The session's first line says the tap is on (and `uart_tap` has the mask and bauds), and that long commands
  send events. On firmware without the tap it says why not.

Code: `cli.rs` (`Ctx::event`, `Bench::hold_tap`, `drain_tap`, `SessionTap`), `uart_tap.rs` (`TapBuffer`,
`TapCatch`), `serve.rs` (events per request, `idle`, `each_line`, `write_line`), `mcp.rs` (progress, the stdin
loop; `mcp::Client` keeps notifications in `notes`), `lock_cli.rs` (the uart commands), `arm_cli.rs` and
`e200_cli.rs` (the events), `e200_debug.rs` (`sample` and `capture` take a callback for each round or hit).
`commands.rs` got `--since` on `uart read`, so the README's table and `commands.json` moved with it.

## Checks

On the fakes (`cargo test`, 261 pass; `scripts/ci-local.sh host wasm` and `webtest` ok, Rust 1.96):

- `a_watch_in_a_session_sends_its_samples_as_events_before_its_answer`: capture and watch, one event per item in
  the answer, every event before it.
- `mcp_sends_progress_for_a_long_tool_when_the_client_asks`: one notification per sample, on the token, progress
  going up; none without a token.
- `the_sessions_uart_buffer_keeps_what_came_between_requests`: the fake's boot banner after a reset, still all
  there two requests later from `--since "session start"`, nothing from `--since "last read"`, a plain read empty.
- `serve::tests::bytes_that_come_between_requests_land_in_the_buffer`: loopback bytes left waiting on the
  interface, nothing in the buffer until `idle()`, then there.
- `the_buffer_keeps_records_by_port_and_lets_the_oldest_go_past_its_cap`, and `--since` outside a session.
- Broken by hand once each: events not handed to the command (both event tests fail); `TapCatch` not keeping
  records (two tests fail); `idle()` not draining (its test fails).

Found on the way: in a session, `reset-capture` re-arms the tap after the reset, and that request read the
banner off the wire (into the buffer) before the command started listening, so the answer came back empty.
`listen` now reads from the session's buffer when there is one, so nothing a request in between skipped is
missed.

On the F429 (D63AAE3CF3F431C4 at `full`, under `C:/h/locks/nucleo-f429.lock`, one `dory serve`), saved in
`out/stream-f429-20261201-224231.json`:

| What | Result |
|---|---|
| `watch` SysTick VAL and DWT CYCCNT, 10 reads a second, 10 s | 100 event lines, first at +0.29 s, last at +10.20 s, answer at +10.30 s; 100 changes in it |
| the session's tap | on, mask 3 at 115200, from the first line on |
| `uart reset-capture` (50 ms), 2 s quiet, `info`, then `uart read --since "session start"` twice | ok, 0 bytes each time, the same both times |

So the 'gotcha': the F429's UART isn't wired to the Dory (session E's Q2 still stands), so on this bench the tap
has nothing to hear. The buffer surviving between requests is shown on the fake and in the unit test with the
probe's own loopback, not with real target bytes. With a wire on, the same run (a `reset-capture` with a short
listen, a quiet pause, then `--since "session start"`) would show it in a minute.

## Not done

- A hardware run of the buffer with real target bytes: needs the UART wire (E's Q2).
- `profile` (Cortex-M) and e200 `profile` don't stream: they answer with a histogram at the end, and there isn't a
  natural event in them.
- Events don't reach the page (W1): it runs commands outside a session.
- The 20 ms idle tick is a guess: a busy 921600 port sends about 1.8 KB in it, and how much the probe's own tap
  buffer holds before it drops wasn't checked against that.

## Questions

None that block anything. One reversible call taken as proposed (G6), owner to confirm: the session's tap is
both ports at 115200, on from the start, said in the session's first line. A `--uart` option on serve/mcp would be
easy if you want it off or at another baud from the start.
