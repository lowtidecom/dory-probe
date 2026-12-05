# Op table check and the Dory reflash

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Session d152-pkg, 2026-12-04, from the coordinator. The FI session moved the trigger ops on master (5f98696), and a
Dory left on older firmware answered the new numbers with nonsense instead of an error. On master d245dbb and
e82e1ce. Logs in `bench/pkg-2026-12-04/f429-reflash/`.

## The check

INFO (op 0x00) now ends with an ops byte, `DORY_OPS` in `firmware/src/dory_engine.h`, and then the commit the
firmware was built from (PROBE_VERSION, no NUL). The host has the same number as `link::OPS`, both at 1 for now.
The first time any command opens Dory's interface, `dory` reads INFO and refuses a Dory on another op table. The
error kind is `firmware_mismatch` (new in the list), with "reflash this Dory with firmware from the same commit".
Firmware from before the byte reads as op table 0, so all of it gets refused. `dory info` and a session's open (the
lock status and the tap, which already put up with failures) skip the check, so you can still look at a stale
Dory, and `dory bootsel` doesn't use the interface at all, so `reflash.ps1` still works on one. `reflash.ps1` now
prints the `dory info` firmware line once the Dory is back.

**NOTE:** bump `DORY_OPS` and `OPS` together for any change to an op's number or layout, interface or script
ops. Nothing checks that you did. I couldn't see a cheap way to get that without a shared header, and the host
doesn't build from C.

On the F429 with the new `dory` and the old firmware: `info` said "a build from before the ops byte, op table 0"
and `peek` was refused before anything went out. After the reflash: "firmware: d245dbb, op table 1".

## PROBE_VERSION

It came out empty for two reasons. `get-version.sh` ran git in the build directory, which isn't in any repository
(and `&>/dev/null` under sh backgrounds the `command -v` test, so that check always passed). Also, in a worktree
made on Windows, the `.git` file says `gitdir: C:/...`, which WSL's git can't follow. Now git runs on the firmware
source tree (adding `-dirty` if the firmware sources have changes not committed). If that fails, HEAD is read from
the gitdir by hand, with `C:/` read as `/mnt/c/`, through `commondir`, loose refs or `packed-refs`. `DORY_VERSION`
in the environment overrides both. The hand-read path can't tell dirty, so a build from changes not committed
shows as the commit.

## Which Dory runs what

| Dory | where | firmware |
|------|-------|----------|
| D63AAE3CF3F431C4 | NUCLEO-F429ZI, this PC | d245dbb, op table 1, reflashed today |
| D862B9E03D302176 | uaEFI f2 (F407 module) on bench-33 | last known d153-build (4ec331b's), NOT reflashed |
| 1C3EB85637B5D9F5 | MPC5777C-DEVB, bench-d9 | f9acc12, the MPC session's |
| 34FB66857DDFD38C | the FI session's | 5f98696, the FI session's |

Images: `out/dory_on_pico2.master-d245dbb.uf2` sha256 723d4e92cb4f8d518cfae50a30184b70f428e1c05e792df98a6328eb52717333,
`out/dory_on_pico.master-d245dbb.uf2` sha256 c5595453df9c57bceb54c3d032647cf31e912371035fe57afe49eb0d3255ddf2.

F429 after: `doctor` clean (18.75 MHz), `la capture` answers, and W10's routine on USART3/PD8 at 115200 and 9600.
Those numbers are the routine's own (BRR, 9920 and 118320 cycles), as nothing on this PC listens to PD8.

The F407's Dory wasn't on this PC's USB (it moved to the uaEFI f2 on bench-33), so it has no doctor, la or W10
run. Until it gets d245dbb's image, this `dory` refuses it, as it should. The other two sessions' Dorys get the
same refusal until they're on d245dbb or later.
