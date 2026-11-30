/* TRK-MPC560xB board stub for `dory e200 stub` (dulse-design docs/144 §144.6 on the MPC5606BK).
 *
 * Loaded in SRAM at 0x40010000 and called with the core otherwise halted after a reset into debug. Each export
 * is EABI: arguments in r3.., result in r3, LR the image's stop (a se_illegal that IAC1 halts on).
 *
 *   init()        SWT off, every peripheral clocked in every mode (ME_RUN_PC0), DRUN re-entered. Returns ME_PS1
 *                 (bit 0 ADC_0) with ME_PS2's SIUL bit in bit 31.
 *   leds(mask)    LED1-4 on PE4-PE7, active low (the cathode on the pin): bit i set lights LED i+1. Returns GPDI.
 *   keys()        S1-S4 on PE0-PE3 as inputs (IBE, no pull): their four levels in bits 0-3.
 *   adc(ch)       one conversion of ADC_0 precision channel ch (0: the pot on PB4, 1: the light sensor on PB5),
 *                 returns CDR[ch] (VALID bit 19, the 10-bit result in bits 9:0), or 0xFFFFFFFF on a timeout.
 *   adcp(ch, pcr, v)  PCR[pcr] = v, then one conversion of precision channel ch: CDR[ch] as adc() returns it
 *                 (PB4-PB7 are channels 0-3 on PCR 20-23, PD0-PD11 channels 4-15 on PCR 48-59, RM Table 4-1).
 *   padr(pcr, v)  PCR[pcr] = v, about 1 ms, then the PCR read back in bits 31:16 and GPDI[pcr] in bit 0.
 *
 * Register names and fields from CodeWarrior's MPC5606B.h (not in this repository: Freescale copyright).
 */
#include "MPC5606B.h"

unsigned int init(void)
{
    unsigned int n = 0;
    SWT.SR.R = 0x0000C520u;
    SWT.SR.R = 0x0000D928u;
    SWT.CR.R = SWT.CR.R & ~0x11u;    /* WEN and SLK off, the rest as it was */
    ME.RUNPC[0].R = 0x000000FEu;     /* peripherals run in every mode but RESET; PCTLn selects RUN_PC0 at reset */
    ME.MCTL.R = 0x30005AF0u;         /* DRUN to DRUN, key */
    ME.MCTL.R = 0x3000A50Fu;         /* inverted key */
    while (ME.GS.B.S_MTRANS && ++n < 100000u) {
    }
    return (ME.PS1.R & 0x3u) | ((ME.PS2.R & 0x10u) << 27);
}

unsigned int leds(unsigned int mask)
{
    unsigned int i;
    for (i = 0; i < 4u; i++) {
        SIU.GPDO[68 + i].R = (mask >> i & 1u) ? 0u : 1u;
        SIU.PCR[68 + i].R = 0x0300u;  /* OBE, IBE: GPIO out, read back */
    }
    return SIU.PGPDI[2].R;
}

unsigned int keys(void)
{
    unsigned int i, v = 0;
    for (i = 0; i < 4u; i++) {
        SIU.PCR[64 + i].R = 0x0100u;  /* IBE: input, no pull (RP1 holds it) */
    }
    for (i = 0; i < 4u; i++) {
        v |= (SIU.GPDI[64 + i].R & 1u) << i;
    }
    return v;
}

unsigned int adc(unsigned int ch)
{
    unsigned int n = 0;
    SIU.PCR[20 + ch].R = 0x2000u;     /* APC: PB4 / PB5 to the ADC */
    ADC_0.MCR.R = 0x00000000u;        /* power up, one-shot, ADCLKSEL 0 */
    while ((ADC_0.MSR.R & 0x7u) == 0x1u && ++n < 100000u) {
    }
    ADC_0.NCMR0.R = 1u << ch;
    ADC_0.ISR.R = 0x1Fu;
    ADC_0.MCR.R = 0x01000000u;        /* NSTART */
    n = 0;
    while (!(ADC_0.ISR.R & 0x1u)) {   /* ECH: the chain done */
        if (++n > 100000u) {
            return 0xFFFFFFFFu;
        }
    }
    ADC_0.ISR.R = 0x1Fu;
    return ADC_0.CDR[ch].R;
}

unsigned int adcp(unsigned int ch, unsigned int pcr, unsigned int v)
{
    unsigned int n = 0;
    SIU.PCR[pcr].R = (unsigned short)v;
    ADC_0.MCR.R = 0x00000000u;
    while ((ADC_0.MSR.R & 0x7u) == 0x1u && ++n < 100000u) {
    }
    ADC_0.NCMR0.R = 1u << ch;
    ADC_0.ISR.R = 0x1Fu;
    ADC_0.MCR.R = 0x01000000u;
    n = 0;
    while (!(ADC_0.ISR.R & 0x1u)) {
        if (++n > 100000u) {
            return 0xFFFFFFFFu;
        }
    }
    ADC_0.ISR.R = 0x1Fu;
    return ADC_0.CDR[ch].R;
}

unsigned int padr(unsigned int pcr, unsigned int v)
{
    unsigned int n, g = 0;
    SIU.PCR[pcr].R = (unsigned short)v;
    for (n = 0; n < 4000u; n++) {    /* about 1 ms of GPDI reads at the 16 MHz IRC; the last one counts */
        g = SIU.GPDI[pcr].R & 1u;
    }
    return ((unsigned int)SIU.PCR[pcr].R << 16) | g;
}
