# DEVB JTAG bring-up scratch (2026-12-04)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that
real-life touch and typos.*

Three Python scripts from the first night on the MPC5777C-DEVB, found untracked in bench-d9's git clone
`~/dory-mpc5777c` (at 2f7c1a9) at the 2026-12-10 pause and copied here as they were. They talk to the Dory
(1C3EB85637B5D9F5) straight over USB with pyusb, no `dory` in between, which is how JCOMP and the raw TAP got
checked before `--tap-enable` existed (f9acc12).

- `jcomp.py in|low|high`: Dory vendor command 0x05 on GP8, the pin wired to JCOMP.
- `rawjtag.py [kHz]`: CMSIS-DAP pins and JTAG_Sequence by hand: drives and reads back TCK/TMS/TDI, shifts 64 ones and
  64 zeros through DR after TLR, and captures IR.
- `rawjtag2.py`: the IDCODE and IR capture at 10 and 100 kHz, then with nRESET held low and after it's released.

Three firmware builds sat beside them. They aren't committed, as each is a build of a commit on main
(`scripts/build-firmware.sh`); the sha256 is for checking a rebuild, which may differ by toolchain:

| File | Commit | sha256 |
|---|---|---|
| dory_on_pico2.new-6667f57.uf2 | 6667f57 | 5bb73c23f06cea9b9c9fc774578fa75a458cd204ee92bd8447c83ee8c0826832 |
| dory_on_pico2.master-f9acc12.uf2 | f9acc12 | e20be6d165d22fade669dd86761b26783891aefd55c82492ab9a9dff94614d0e |
| dory_on_pico2.m77-d1b633e.uf2 | d1b633e | 2e6681f21a328e8f9e681e822c45f827ef3244173f6961c752bceac37443c273 |
