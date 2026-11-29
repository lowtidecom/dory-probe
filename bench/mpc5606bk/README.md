# MPC5606BK (TRK-MPC560xB) test images for `dory e200`

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited
for that real-life touch and typos.*

Both assembled with CodeWarrior MCU 10.5's `mwasmeppc -proc zen -big -vle` and the bytes read out of the object
file. Position-independent; load them in SRAM (0x4000_0000-0x4001_3FFF).

`stub_add_load.json` (`dory e200 stub --image stub_add_load.json add:40:2 load32:0xC3F8801C`):

| Address | Bytes | Instruction |
|---|---|---|
| 0x4001_0000 `add` | 04 43 | se_add r3,r4 |
| 0x4001_0002 | 00 04 | se_blr |
| 0x4001_0004 `load32` | 50 63 00 00 | e_lwz r3,0(r3) |
| 0x4001_0008 | 00 04 | se_blr |
| 0x4001_000A | 44 00 | se_nop |
| 0x4001_000C stop | 00 00 | se_illegal (IAC1 halts before it runs) |

Read 2026-11-29: add:40:2 -> 42, add:0xffffffff:3 -> 2, load32:0xC3F8801C -> 0x18C780ED (PFCR0).

`count.bin` (`dory e200 run-ram count.bin --at 40010100 --swt-off`), a counter stored at 0x4001_0200:

```
    e_lis   r4, 0x4001        # 70 88 e0 01
    e_li    r3, 0             # 70 60 00 00
loop:
    e_addi  r3, r3, 1         # 18 63 80 01
    e_stw   r3, 0x200(r4)     # 54 64 02 00
    e_b     loop              # 79 ff ff f8
```

Read 2026-11-29 after a reset into debug: 0x216076 then 0x42C2CE a second apart (about 2.2 M loops a second on
the 16 MHz FIRC). Without `--swt-off` it stopped near 0x44C5 and the part was back in the BAM: RGM_DES F_SWT.
