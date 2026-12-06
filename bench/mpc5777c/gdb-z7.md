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
