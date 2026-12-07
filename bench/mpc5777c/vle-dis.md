# VLE disassembly by objdump: `dory e200 dis` and `monitor dis` (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

N's fourth list, item 5. gdb 17 won't take powerpc:vle as its architecture (gdb-z7.md G2), so `x/i` gives Book E
nonsense on VLE code. binutils does decode VLE, but only in a section with the VLE flag (SHF_PPC_VLE,
0x1000_0000): `objdump -b binary -m powerpc:vle -M vle` on raw bytes still gives Book E (checked with 2.38 on WSL,
on ncf9-mon.bin: `andi.` where it should be `e_lis`). So `dory e200 dis` reads the bytes over Nexus (the core keeps
running), writes a tiny ELF whose .text has the VLE flag, runs `powerpc-*-objdump -d` on it and parses the lines.
With no ADDR it takes the pc if the core is halted, else the newest PC FIFO target (nothing halted). The gdbserver
has the same as `monitor dis [0|1|ADDR]`.

objdump: `--objdump`, then DORY_OBJDUMP, then powerpc-linux-gnu-objdump (and -eabivle, -elf, -eabi) on PATH, then
WSL's on Windows. bench-d9 had none, so binutils-powerpc-linux-gnu 2.46 is unpacked in user space there (`apt
download` + `dpkg -x` into ~/.local/ppc-binutils, a wrapper at ~/.local/bin/powerpc-linux-gnu-objdump setting
LD_LIBRARY_PATH; standing guideline G2).

## Run D1, pre-registered before it ran

`dis1.sh`, 3 boots of the stock image (`e200 reset`, sleep 1):

| # | Check | Prediction | Control |
|---|---|---|---|
| D1a | `e200 dis --count 8` running | from the newest PC FIFO target, 0x0081_AB2E in nearly every boot (the idle loop, top.md T1); VLE mnemonics (`e_`/`se_` forms), and a branch back into 0x0081_AB2E-46 within the 8 | `--booke` on the same address: Book E text that isn't the same |
| D1b | `e200 dis 0x800400 --count 4` (the stock entry, README of mpc5777c-flash-2026-12) | `wrteei 0` first (0x7C000146, as that README says) | none |
| D1c | `e200 halt`, `e200 dis --count 4`, `e200 go` | from "the pc (halted)", inside the idle loop | D1a |
| D1d | gdbserver, `monitor dis` from gdb | the same idle-loop lines, `=>` on the pc | D1c |
| D1e | the core after | running (OSR 0x201) | none |

## Run D1 results

All 27 steps rc 0, 3 boots (nexus-runs/dis1-r1 on bench-d9, ~/dory-n18).

| # | Result |
|---|---|
| D1a | passes 3/3: 0x0081_AB2E from the PC FIFO each boot, `e_lwz r7,-32720(r13)`, and the 8th line is `e_beq cr1,0x81ab2e`, back to the start. `--booke` on the same bytes gives `rlwimi r13,r7,16,0,24`, `rldimi`, a `.long`: not the same, as it shouldn't be |
| D1b | passes 3/3: `wrteei 0`, `e_li r3,0`, `mttcr r3`, `e_li r3,513` |
| D1c | 2 of 3 inside the idle loop (0x81AB2E, 0x81AB42). Boot 2 halted at 0x0081_1AC6 (`se_lwz r3,0(r3)` then `e_stmvsprw`, which looks like an interrupt prologue), so the prediction was too tight rather than the tool wrong: the halt landed in whatever ran. `dis` started from the halted pc each time |
| D1d | passes 3/3: `monitor dis` printed 12 VLE lines with `=>` on the pc gdb reported (0x81AB46, 0x81AB2E, 0x81AB42) |
| D1e | passes 3/3: OSR 0x201 after |

So VLE around the pc works through objdump from both the CLI and gdb's `monitor`. gdb's own `x/i` and stepping
display stay Book E until gdb takes powerpc:vle (or someone teaches it the section flag on a remote target with no
file), so for now `monitor dis` is the way to look.
