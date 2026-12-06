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
