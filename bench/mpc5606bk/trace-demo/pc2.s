	.section .text,"axv"
	.globl _start
_start:
	se_li r3,5
	e_li r4,0x1234
	se_li r5,7
	se_b .
