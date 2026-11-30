# TRK-MPC560xB pin connections (trk-schematic-pins.csv)

*🤖WARNING🤖: This file LLM generated and may read oddly. Will eventually be human-edited for that real-life touch and typos.*

`trk-schematic-pins.csv` lists, for every GPIO pad of the MPC5606BK in LQFP144 on the TRK-MPC560xB, what the board connects it to. It is meant for a boundary-scan or pin-test tool that has to know which pins it can pull, drive briefly, or must never drive. Read from documents only. No board was touched and no jumper position was checked.

## Sources

- Board schematic `TRK-MPC5606B_SCH.pdf` (P&E, Rev. D, 9 sheets). Sheets rendered with pymupdf at 5x and read by eye, with net labels taken from `get_text("words")`. Sheet 9 renders landscape at rotation 90 and needed no remapping.
- Pin numbers come from the MPC5606BK data sheet Rev. 5 Table 2 (LQFP144 column, parsed by word coordinates). They were checked against RM Table 4-1 (all 149 PCRs agree) and against the pin numbers printed on U1 on schematic sheet 2 (all 121 agree).
- MPC5604B LQFP144 BSDL (NXP), used for the `bsdl_pad_pin` column and the input-only cell types. Nothing from it is copied here.
- `C:\dwt\mpc-a-model\hw\boards\trk-mpc560xb.toml`, used as a cross-check. It agrees on everything read here, plus these extras: the J38 order (PH3 CS, PH2 SCLK, PH1 MOSI, PH0 MISO); the J7/J8 1-2 position going to the OSJTAG UART (PORT_TXD/PORT_RXD), not only the MAX3232; the DIP switch's 10k sitting behind the switch; and the J19/J20 issue below.

## Layout

There are 121 PCR rows, which is every PCR the data sheet bonds in LQFP144. There are 2 BSDL-only rows (PAD_27 and PAD_60), and 3 extra non-PCR rows (EXTAL, XTAL, RESET) so the osc and reset pins are covered. Header P1-P8 = ports A-H, and the header pin is bit+1. P8 pin 10 is TCK (PH9), pin 11 is TMS (PH10) and pin 12 is GND. Every non-free pin also appears on its port header, and the `connects_to` column says so.

"Drawn" jumper positions are the shunt drawn in the schematic symbol. They are not confirmed on the board.

## Never drive (another chip's output, or a supply/strap/JTAG pin)

- sbc_out:
  - PA1: SBC INT
  - PC11: CAN RXD
  - PD15: MUX-OUT
  - PH0: SBC MISO, if J38 is fitted
  - PC7: LIN RXD-L, only with J14 at 2-3
- osjtag:
  - PB3: driven by U12 2Y (the OSJTAG UART) through J8 1-2, and also by the SBC RXD-L through J14 1-2. As drawn, both drive the net at once.
  - PB2: all of its loads are inputs, but one of them is U10, which is unpowered while the OSJTAG is off.
- jtag: PC0, PC1, PH9, PH10
- boot: PA8 (ABS) and PA9 (FAB), each with a 4.7k strap. A brief drive is fine, but don't hold it across a reset.
- osc: EXTAL, XTAL
- other: RESET; MCU pins 81 and 82 (see below)

## Doubts

- **Pins 81/82.** The MPC5604B BSDL has PAD_27 (PB11) at pin 81 and PAD_60 (PD12) at pin 82. On the MPC5606BK these pins are VSS_HV_ADC1 and VDD_HV_ADC1. The board routes them through J19/J20: 2-3 goes to VSSA/VDDA (needed for the 5606BK), and 1-2 goes to header P2-12 and P4-13 (the 5604B use). The symbols draw 1-2. A tool using the 5604B BSDL must never drive these two cells, and someone should look at where J19/J20 actually sit.
- PH9/PH10 have no PAD_121/122 in the BSDL. It uses dedicated TCK/TMS ports on the same pins, 127 and 120. PC0/PC1 are PAD_32/33 but have no boundary cells (TDI/TDO).
- Input-only pads (data sheet GPIO direction I, BSDL BC_3 input) can't be driven anyway: PB4-PB9 and PD0-PD11.
- J38 SPI_EN: the schematic doesn't mark it DNP, but the board file says it isn't fitted. Unconfirmed.
- U8's A2 input (JM34_PTG2_OUT) has no pull resistor drawn, so whether U12 2Y drives PB3 while the OSJTAG is unpowered can't be told from the schematic. U10 (on PB2, PC1 and RESET) is powered from P5V_ENABLED, so with the OSJTAG off the MCU would drive into an unpowered part.
- MIC6315 output type (open drain or push-pull) not checked; treat RESET as driven.
- Pressing a key shorts its PE0-PE3 pin straight to the J24 rail, and the 0.1uF across each key slows edges to about 1 ms.
