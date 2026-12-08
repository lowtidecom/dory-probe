# MPC5606B C90LC flash routine, run from SRAM by host/src/flash_mpc56.rs: prog (the double-word program loop), sum,
# crc, and init, erase and uninit (the unlock, a sector erase and the relock: docs/147 §147.6's entry points).
# Assembled with CodeWarrior MCU 10.5 (Windows):
#   mwasmeppc -proc zen -big -vle mpc56_prog.s -o mpc56_prog.o
#   python mpc56_extract.py mpc56_prog.o ../../parts/flash/mpc56.json
# Position-independent: every branch is relative (mpc56_extract.py refuses an object with relocations).
#
# In:  r3 = the flash module's register block (CFLASH 0xC3F88000 or DFLASH 0xC3F8C000; MCR at +0)
#      r4 = destination, 8-byte aligned, inside the array the host has checked
#      r5 = source in SRAM, 8-byte aligned
#      r6 = double words
# Out: r3 = double words not programmed (0: all of them), r4 = where it stopped.
# A double word that is 0xFFFFFFFF_FFFFFFFF is left out: erased flash already holds it.
# The sequence is RM rev 2 section 30.6.2 steps 1-9 for each double word (PGM, interlock write, second
# word, EHV, wait DONE, PEG, EHV off, PGM off). The routine reads nothing from flash, so it can run while
# the array is busy (no read-while-write on this part, section 30.6.1).

    .section .text_vle, text_vle
    .globl  prog
prog:
    e_li    r7, 0x10            # MCR: PGM
    e_li    r8, 0x11            # MCR: PGM | EHV
    e_li    r12, 0
next:
    e_cmp16i r6, 0
    e_beq   done
    e_lwz   r9, 0(r5)
    e_lwz   r10, 4(r5)
    nand.   r11, r9, r10        # 0 when both words are all ones
    e_beq   skip
    e_stw   r7, 0(r3)           # select the operation
    e_stw   r9, 0(r4)           # interlock write: latches the address
    e_stw   r10, 4(r4)
    e_stw   r8, 0(r3)           # start
wait:
    e_lwz   r11, 0(r3)
    e_andi. r0, r11, 0x400      # DONE
    e_beq   wait
    e_andi. r0, r11, 0x200      # PEG
    e_stw   r7, 0(r3)           # EHV off
    e_stw   r12, 0(r3)          # PGM off
    e_beq   done                # PEG 0: the double word failed
skip:
    e_addi  r4, r4, 8
    e_addi  r5, r5, 8
    e_addi  r6, r6, -1
    e_b     next
done:
    se_mr   r3, r6
    se_blr
    .globl  stop
stop:
    se_illegal
    se_nop

# sum: r3 = address (word aligned), r4 = words. Returns r3 = c, where c = rotl(c, 1) ^ word over the words
# from c = 0: the host checks a buffer it loaded over JTAG before programming it (a bit lost on the wire
# isn't seen by the OSR checks; bench 2026-11-29 at 12 MHz TCK). Returns to LR like prog.
    .globl  sum
sum:
    e_li    r5, 0
sloop:
    e_cmp16i r4, 0
    e_beq   sdone
    e_lwz   r6, 0(r3)
    e_rlwinm r5, r5, 1, 0, 31
    xor     r5, r5, r6
    e_addi  r3, r3, 4
    e_addi  r4, r4, -1
    e_b     sloop
sdone:
    se_mr   r3, r5
    se_blr

# crc: r3 = address, r4 = bytes. Returns r3 = the CRC-32 (reflected, polynomial 0xEDB88320, initial and
# final XOR all ones: flashplan.rs crc32) of the bytes in address order. Bitwise, no table: about 70 core
# cycles a byte (bench: see flash_mpc56.rs). Lets the host plan and verify without reading the flash back.
    .globl  crc
crc:
    e_li    r5, -1
    e_lis   r7, 0xEDB8
    e_or2i  r7, 0x8320
cbyte:
    e_cmp16i r4, 0
    e_beq   cdone
    e_lbz   r6, 0(r3)
    xor     r5, r5, r6
    e_li    r8, 8
cbit:
    e_andi. r0, r5, 1
    e_rlwinm r5, r5, 31, 1, 31
    e_beq   cnox
    xor     r5, r5, r7
cnox:
    e_addi  r8, r8, -1
    e_cmp16i r8, 0
    e_bne   cbit
    e_addi  r3, r3, 1
    e_addi  r4, r4, -1
    e_b     cbyte
cdone:
    nor     r3, r5, r5
    se_blr

# The rest of the FLM-style entry points (dulse-design docs/147 §147.6: Init, EraseSector, ProgramPage, UnInit, with
# the EABI's registers). The e200 convention is ours, not ARM's: the host passes what a part file knows (the
# module's registers, a sector's lock bits) as arguments, and the routine holds the C90LC's sequence and keys.

# init: unlock the sectors about to be written, after leaving the module idle.
# In:  r3 = the module's register block, r4 = the LML/SLL bits to clear (low and mid sectors, TSLK for the shadow
#      sector or TestFlash), r5 = the HBL bits to clear (0 for none, and always 0 on DFlash: it has no HBL)
# Out: r3 = 0; 1 when an operation is still running (DONE low, nothing touched); 2 when a lock stayed set
# Idle (RM rev 2 §30.6): a leftover EHV is dropped with PGM/ERS kept, then PGM/ERS dropped, then EER/RWE cleared
# (write 1 to clear). A lock register takes a write only after its password has set its enable bit (LME, bit 31),
# which then stays set until reset; the other bits are written back as read, less the ones being cleared.
    .globl  init
init:
    e_lwz   r6, 0(r3)           # MCR
    e_andi. r0, r6, 0x400       # DONE
    e_beq   ibusy
    e_andi. r0, r6, 1           # EHV left on
    e_beq   i1
    e_andi. r7, r6, 0x14
    e_stw   r7, 0(r3)
i1:
    e_andi. r0, r6, 0x14        # PGM or ERS left on
    e_beq   i2
    e_li    r7, 0
    e_stw   r7, 0(r3)
i2:
    e_andi. r7, r6, 0xC000      # EER, RWE
    e_beq   i3
    e_stw   r7, 0(r3)
i3:
    e_lis   r9, 0x7FFF          # r9 = ~LME
    e_or2i  r9, 0xFFFF
    e_cmp16i r4, 0
    e_beq   ihbl
    nor     r8, r4, r4
    and     r8, r8, r9          # r8 = ~bits & ~LME
    e_lis   r7, 0xA1A1          # LML's password
    e_or2i  r7, 0x1111
    e_stw   r7, 4(r3)
    e_lwz   r7, 4(r3)
    and     r7, r7, r8
    e_stw   r7, 4(r3)
    e_lis   r7, 0xC3C3          # SLL's password
    e_or2i  r7, 0x3333
    e_stw   r7, 12(r3)
    e_lwz   r7, 12(r3)
    and     r7, r7, r8
    e_stw   r7, 12(r3)
ihbl:
    e_cmp16i r5, 0
    e_beq   icheck
    nor     r8, r5, r5
    and     r8, r8, r9
    e_lis   r7, 0xB2B2          # HBL's password
    e_or2i  r7, 0x2222
    e_stw   r7, 8(r3)
    e_lwz   r7, 8(r3)
    and     r7, r7, r8
    e_stw   r7, 8(r3)
icheck:
    e_lwz   r7, 4(r3)
    e_lwz   r8, 12(r3)
    or      r7, r7, r8
    and.    r7, r7, r4          # LML | SLL: none of the bits left
    e_bne   ilocked
    e_cmp16i r5, 0
    e_beq   iok
    e_lwz   r7, 8(r3)
    and.    r7, r7, r5
    e_bne   ilocked
iok:
    e_li    r3, 0
    se_blr
ibusy:
    e_li    r3, 1
    se_blr
ilocked:
    e_li    r3, 2
    se_blr

# erase: one sector (RM rev 2 §30.6.3): ERS, the sector selected in LMS (and HBS), the interlock write at its first
# word, EHV, wait for DONE, EHV off, ERS off, the selects cleared. The sector must be unlocked (init).
# In:  r3 = the module's register block, r4 = the sector's first address, r5 = its LMS bits, r6 = its HBS bits,
#      r7 = 1 when the module has HBS (CFlash), 0 when not (DFlash)
# Out: r3 = MCR at DONE: the host checks PEG (bit 9) and PEAS (bit 11)
    .globl  erase
erase:
    e_li    r8, 4               # ERS
    e_stw   r8, 0(r3)
    e_stw   r5, 16(r3)          # LMS
    e_cmp16i r7, 0
    e_beq   e1
    e_stw   r6, 20(r3)          # HBS
e1:
    e_li    r8, -1
    e_stw   r8, 0(r4)           # the interlock write
    e_li    r8, 5               # ERS | EHV
    e_stw   r8, 0(r3)
ewait:
    e_lwz   r6, 0(r3)           # r6: HBS is written, the register is free
    e_andi. r0, r6, 0x400       # DONE
    e_beq   ewait
    e_li    r8, 4
    e_stw   r8, 0(r3)           # EHV off
    e_li    r8, 0
    e_stw   r8, 0(r3)           # ERS off
    e_stw   r8, 16(r3)
    e_cmp16i r7, 0
    e_beq   e2
    e_stw   r8, 20(r3)
e2:
    se_mr   r3, r6
    se_blr

# uninit: the lock registers back as they were before init (the enable bits stay set until reset, so no password)
# In:  r3 = the module's register block, r4 = LML before, r5 = SLL before, r6 = HBL before, r7 = 1 when the module
#      has HBL (CFlash)
# Out: r3 = 0
    .globl  uninit
uninit:
    e_lis   r9, 0x7FFF
    e_or2i  r9, 0xFFFF
    and     r4, r4, r9
    e_stw   r4, 4(r3)
    and     r5, r5, r9
    e_stw   r5, 12(r3)
    e_cmp16i r7, 0
    e_beq   u1
    and     r6, r6, r9
    e_stw   r6, 8(r3)
u1:
    e_li    r3, 0
    se_blr
