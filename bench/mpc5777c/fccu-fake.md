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

## FF1b results (~/dory-n31, nexus-runs/ff1b, 3 boots each, all rc 0, stock at the end OSR 0x201)

The stock image leaves the reset enables: NCF_E0 6, 12, 14, NCFS_CFG0 0x2200_2000 (each NCFSC 2), NCF_TOE 0.

| NCF | After the fake (0.5 s) | `safety` says | After the clear |
|---|---|---|---|
| 6 STCU_UF | nothing: NCF_S0 0, NORMAL, 3/3 | (nothing set) | - |
| 12 WDRS_DBRC0 | FAULT, STAT 0x0B/0x3B, NCF_S0 0x1000, IRQ_STAT 0, SIU_RSR 0x0008_8080 = FCCURS (the part had reset), the stock image running again (OSR 0x201) | 12 WDRS_DBRC0 "FAULT at once, a reset in FAULT (NCFS_CFG0 field 2)", reset source FCCURS | NORMAL, NCF_S0 0, no second reset |
| 14 SWTRS0 | the same with NCF_S0 0x4000 | 14 SWTRS0, same reaction, FCCURS | the same |
| 30 (control) | NCF_S0 0x4000_0000, NORMAL | 30 EDC_ECC_FLASH_C, "none (not enabled)" | NCF_S0 0, no reset |

EINOUT read 0 throughout. `safety` decoded every one right: the name, the state, the reaction from NCFS_CFG, and
FCCURS as the reset source. One thing wasn't as I predicted: NCF 6's fake does nothing on the running stock image,
3/3, where P49 had every channel 0-46 latch from the reset vector.

**NOTE:** the first version of this table (commit before this one) said SIU_RSR still showed the pin at the 0.5 s
read and that the reset came only after my clear. That was me misreading a score line cut off before the RSR field.
The raw `n12-b1-post.json` says FCCURS. FF2 and FF3 below were run to chase that, and they agree with the raw file.

### FF2, pre-registered (ff2.sh)

To split those: NCF 12 faked and then only read, `safety` every ~0.3 s for 12 reads with no clear, 3 boots. Then
NCF 6 again with NCFF read before and after the write (readback on, so the write is checked), 3 boots.
Prediction: I don't know the delay. If the reset shows up during the polling, the reaction is just slow (and I'll
give the time); if it never does in ~5 s, FAULT holds until something clears it and my clear was the trigger. For
NCF 6 I expect the same nothing; NCFF reading back 6 would show the write landed and the fake was ignored.

FF2 results (nexus-runs/ff2, 3/3 the same, stock at the end): NCF 12 faked with nothing read first. SIU_RSR already
read 0x0008_8080 (FCCURS) at the first read, 0.18 s after the fake, and from there to 6.5 s the FCCU stayed in FAULT
with NCF_S0 0x1000, no clear. A pin `reset` (ERS) then put it back to NORMAL with NCF_S0 0. NCF 6: NCFF read 0
before, `nexus write` read back 0 after writing 6, and nothing latched, 3/3. So the NCFF write is taken but NCF 6's
fake is ignored. (NCFF isn't meant to hold its value, I think, which would make that readback say nothing.)

So the reaction is one functional reset, near-enough at once, and the FCCU stays in FAULT after it (a functional
reset doesn't reset the FCCU), until a pin reset or a clear. That disagrees with FF1b, where the read 0.5 s after the
fake still had the pin as the reset source. The only difference before the fake is that FF1b did a `safety` and an
EINOUT read first.

### FF3, pre-registered (ff3.sh)

FF1b's order (a `safety`, an EINOUT read, the fake, 0.5 s), then RSR, the FCCU state and Core0's PC FIFO every
~0.5 s, eight times, 3 boots. The PC FIFO says where the core is: the stock image's idle loop, or its boot code
(0x0080_04xx), which it would keep showing if FAULT kept resetting the part. Prediction: FCCURS at every read, as in
FF2, and the idle loop. If RSR shows ERS at first and then FCCURS, the reset waits on something; if the FIFO keeps
showing boot code, the part is in a reset loop and I stop and say so.

FF3 results (nexus-runs/ff3, 3/3 the same, stock at the end OSR 0x201): FCCURS and FAULT from the first read
(0.69 s) to the last (7.5 s), NCF_S0 0x1000 throughout, and all eight PC FIFO targets at 0x0081_AB2E (the stock
image's idle loop) at every read, before the fake and after. So there's no reset loop. The part resets once, the
stock image boots and idles, and the FCCU sits in FAULT the whole time.

## What it comes to

| NCF | Enabled on stock | Fake (NCFF) | Reaction seen | `safety` |
|---|---|---|---|---|
| 6 STCU_UF | yes, NCFSC 2 | ignored: nothing latches, 3/3 (FF1b, FF2) | none | nothing to show (right) |
| 12 WDRS_DBRC0 | yes, NCFSC 2 | latches | FAULT; one functional reset, FCCURS, within ~0.5 s; FAULT and NCF_S hold after it; no second reset in 7.5 s; NCFK + w1c gives NORMAL with no reset; a pin reset clears it too | right: name, FAULT, reaction, FCCURS |
| 14 SWTRS0 | yes, NCFSC 2 | latches | the same | right |
| 30 (control) | no | latches | none, stays NORMAL, one w1c clears | right: 'none (not enabled)' |

Nothing here needed CONFIG. Findings:
- G7881: NCF 6 (STCU_UF) can't be faked through NCFF on the running stock image (3/3, twice), where P49 latched every
  channel 0-46 from the reset vector. So an NCFF path test of STCU_UF's reaction doesn't test anything on this part
  in this state. Why isn't settled: either STCU_UF's fake is gated by the STCU's state after boot, or P49's channel 6
  was read differently. To M (model) and C.
- A reset reaction (NCFSC 2) resets the part once and leaves the FCCU in FAULT. The stock image never reads the FCCU,
  so it runs on in FAULT with the fault latched, and nothing else happens. That's worth knowing for anyone reading
  'reset' as 'it recovers': it resets, but the FCCU doesn't recover until software or a pin reset clears it. This is
  RM behaviour as far as I can tell, not a defect. Sent as a note, no G number.
- NCF 42 was set at every reset in these runs (NCF_S1 0xC00), not enabled, so no reaction. That's the stock image's
  normal state (the README's `safety` example says NCF 42 and 43 are always set on it); with dual-loop after
  `reset --halt` it reads clear. A pin reset clears NCF_S (FF2), so this is set fresh each boot, not left over.
