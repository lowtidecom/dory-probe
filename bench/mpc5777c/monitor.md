# gdb `monitor` commands (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

N's fifth list, item 2. The gdbserver's `monitor` gets the newer tools: `safety`, `edma [a|b]`,
`etpu status [a|b|c]`, and `reset halt` (same as `reset`). `dis` was there already (vle-dis.md). `reset` now does
the pin reset at the start clock (1 MHz) and puts the session's clock back after, as a core left on SIU_SYSDIV /16
can't keep up with 5-6 MHz (sick.md). After the reset Core1 is in reset again, so a two-core session drops gdb's
thread 2 (or halts Core1 if something started it). Tested on the fakes (83ec02e), including
`e200_gdbserver_monitor_reset_halt_on_a_sick_core`; this run is the board.

## Run GM1, pre-registered before it ran

`gm1.sh` with `gm1.gdb`, dory 83ec02e (~/dory-n24), 3 boots. Each boot: `e200 reset` (stock running), 1 s,
`gdbserver`, gdb runs the script (status, safety, edma, etpu status for A and C, dis, reset halt, the pc, status, a
wrong command, detach). At the end `reset` back to the stock image running, and `status`.

| # | Prediction | Control |
|---|---|---|
| GM1a | the server serves Core0 alone (Core1 held in reset), gdb rc 0, server rc 0 | gdb-flash.md F1 fix |
| GM1b | `monitor safety`: lockstep on, NORMAL, NCF_S1 0xC00 (NCF 42+43), SIU_RSR 0x4000_8080 | safety.md SF1a |
| GM1c | `monitor edma`: eDMA_A ch0 (to eQADC_A CFPR0) and ch3 (from RFPR1); eDMA_B with nothing active | edma.md E1j |
| GM1d | `monitor etpu status` and `etpu status c` both answer with a DID and DC/DS, no error | etpu runs |
| GM1e | `monitor dis` lists 12 VLE lines with `=>` at the pc, inside the idle loop near 0x0081_AB2E (the halt lands wherever the core was) | vle-dis.md D1 |
| GM1f | `monitor reset halt` says "reset into debug"; then `p/x $pc` is 0xfffffffc | sick.md K1, `e200 reset --halt` |
| GM1g | `monitor nope` is an error naming the commands; gdb carries on to detach | none |
| GM1h | the stock image runs at the end (status: running, OSR 0x000) | none |
