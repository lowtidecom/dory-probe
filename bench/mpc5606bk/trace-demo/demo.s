	.section .text,"axv"
	.globl _start
_start:
	e_lis    r4,0x4000
	e_or2i   r4,0x6000        # r4 = 0x40006000, the fill window
	e_stw    r31,16(r4)       # the program's r31 into memory: must match gpr[31] at step 0
	se_li    r3,5
	e_li     r5,0x1234
	se_add   r5,r3            # 0x1239
	e_mulli  r6,r5,3          # 0x36ab
	se_sub   r6,r3            # 0x36a6
	e_stw    r6,0(r4)         # the store the negative control watches
	se_li    r7,4             # loop counter
	se_li    r24,0
loop:
	se_add   r24,r7           # 4+3+2+1 = 10
	e_addi   r25,r24,1
	se_mtctr r7
	e_addic. r7,r7,-1
	e_bne    loop
	e_stw    r24,4(r4)
	e_cmp16i r24,10
	se_mfctr r26
	e_rlwinm r27,r6,8,0,23
	se_b     .
