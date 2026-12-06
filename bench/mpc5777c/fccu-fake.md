# FCCU fake faults on the stock image (MPC5777C-DEVB)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

N's eighth list, item 2. For each NCF the stock image leaves enabled, a fake fault through FCCU_NCFF (a write of the
NCF's number: not permanent, no CONFIG state), the reaction recorded, and `dory e200 safety` checked against it.
Sessions H/E already faked every NCF 0-63 at the register level from the reset vector (errata README P47/P49: each
latches and clears with one w1c, but 29). This is the same thing on the running stock image with its own enables and
reactions, and the point is whether `safety` says the right thing.

## FF1, pre-registered (ff1.sh)

`reset` to the stock image, `safety` for the enabled set (NCF_E), then for each enabled NCF and NCF 30 (not enabled,
the control), 3 boots each: `reset`, `safety` and FCCU_EINOUT (0xC3F8_00BC, not in `safety`), then
`nexus write 0xC3F800DC N` with the core running, 0.5 s, `safety`, EINOUT and `status`, then the clear (NCFK
0xAB34_98FE, then a w1c of the NCF's bit in NCF_Sx) and `safety` again. Nothing goes near CONFIG.

What I expect, from the reset-state `safety` I've seen with dual-loop (NCF_E0 0x5040: 6 STCU_UF, 12 WDRS_DBRC0,
14 SWTRS0; NCFS_CFG0 0x2200_2000: each of those NCFSC = 2; NCF_TOE 0). If the stock image leaves that alone:
- 6, 12, 14: NCFSC 2 reads as a long functional reset in my decoding of the field (0 none, 1 short, 2 long). So the
  part resets on the fake. After it, I'd expect SIU_RSR to name the FCCU as the reset source, the FCCU's NCF_S to
  still hold the bit (a functional reset shouldn't reset the FCCU, I think), `safety` to name it with that reaction,
  and the stock image running again. If NCF_TOE 0 means the reaction waits on the timeout instead, I'd see ALARM
  first; I'll take what the board does.
- 30 (control): NCF_S0 bit 30 set, state NORMAL, no reset, `safety` names it with 'none (not enabled)'.
- The clear: NCF_S back to only NCF 43 (always set on this board) every time.

A `safety` line that doesn't match the registers it read (a wrong name, the wrong reaction, a reset it doesn't name)
is a finding for C and M. A reset reaction is a functional reset, which I take to be inside G4 (not destructive).
If the board stops answering after one, I stop and say so.

FF1 as run was void: my script built the FCCU addresses with bash arithmetic, which gives decimal, and dory refuses a
bare decimal address ('write 0x... (hex) or 0d... (decimal)'). So no fake and no clear went to the board; each
`safety` read just saw the stock state 36 times. Fixed (printf to hex, and the fake's own output now goes in the
score). FF1b is the same run with the same predictions.

One thing the void run did show: on the stock image after a plain `reset`, NCF_S1 reads 0x0000_0C00, so NCF 42
(LOCKSTEP_MODE) is set as well as 43, on every one of the 13 resets. With dual-loop after `reset --halt` I'd seen
0x800 (gr1, N9). NCF_S isn't cleared by a functional reset, so this may be left over from someone's Core1 halt
today, and it's not a reaction (not enabled). I won't clear it; FF1b reads around it.
