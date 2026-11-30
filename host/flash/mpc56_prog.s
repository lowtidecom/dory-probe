# MPC5606B C90LC double-word program loop, run from SRAM by `dory flash-mpc56` (host/src/flash_mpc56.rs).
# Assembled with CodeWarrior MCU 10.5: mwasmeppc -proc zen -big -vle (the bytes are in flash_mpc56.rs).
# Position-independent: every branch is relative.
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
