/* SPDX-License-Identifier: Apache-2.0
 *
 * STM32F4 flash routine in ARM's FLM form (dulse-design docs/147 §147.6): Init, UnInit, EraseSector,
 * ProgramPage, and the FlashDevice table in DevDscr. Loaded into SRAM and called by `dory flash` (host/src/flash.rs)
 * the way pyOCD and probe-rs call a vendor FLM: arguments in r0-r2, r9 the static base, LR at a BKPT.
 * Built by host/flash/build.sh into parts/flash/stm32f4.flm. Used by parts/stm32f42x.toml and stm32f40x.toml.
 *
 * Registers: RM0090 rev 22 §3.9 (FLASH_KEYR 0x40023C04, FLASH_SR 0x40023C0C, FLASH_CR 0x40023C10). Sectors:
 * §3.3 Tables 5 and 6. Bank 1 is 4 x 16 KB, 64 KB, 7 x 128 KB from 0x08000000, SNB 0-11; on a 2 MB part bank 2
 * is the same again from 0x08100000 and FLASH_CR.SNB numbers it 0b10000-0b11011 (16-27), not 12-23. A 1 MB
 * F42x with DB1M set numbers its sectors differently: not handled (the host only offers what the part file has).
 * x32 programming (PSIZE 0b10) needs 2.7-3.6 V. Nothing here touches FLASH_OPTCR.
 *
 * No globals and no static data, so the code runs from wherever it is loaded.
 */
#include <stdint.h>

#define FLASH_KEYR (*(volatile uint32_t *)0x40023C04)
#define FLASH_SR (*(volatile uint32_t *)0x40023C0C)
#define FLASH_CR (*(volatile uint32_t *)0x40023C10)
#define SR_BSY (1u << 16)
#define SR_ERR 0xF2u /* PGSERR PGPERR PGAERR WRPERR OPERR */
#define CR_PG (1u << 0)
#define CR_SER (1u << 1)
#define CR_STRT (1u << 16)
#define CR_LOCK (1u << 31)
#define PSIZE_X32 (2u << 8)

/* Returns 0, or 1 when FLASH_CR stays locked after the keys (a second key sequence after a wrong one locks it
 * until reset) */
__attribute__((used)) int Init(uint32_t adr, uint32_t clk, uint32_t fnc)
{
    (void)adr;
    (void)clk;
    (void)fnc;
    while (FLASH_SR & SR_BSY) { }
    if (FLASH_CR & CR_LOCK) {
        FLASH_KEYR = 0x45670123u;
        FLASH_KEYR = 0xCDEF89ABu;
    }
    if (FLASH_CR & CR_LOCK)
        return 1;
    FLASH_SR = SR_ERR | 1u; /* old errors and EOP, write 1 to clear */
    return 0;
}

__attribute__((used)) int UnInit(uint32_t fnc)
{
    (void)fnc;
    FLASH_CR = CR_LOCK;
    return 0;
}

/* FLASH_CR.SNB for an address (RM0090 Table 6), or 0xFF outside the 2 MB */
static uint32_t snb(uint32_t adr)
{
    uint32_t off = adr - 0x08000000u, bank = 0;
    if (off >= 0x200000u)
        return 0xFF;
    if (off >= 0x100000u) {
        bank = 16;
        off -= 0x100000u;
    }
    if (off < 0x10000u)
        return bank + (off >> 14);
    if (off < 0x20000u)
        return bank + 4;
    return bank + 4 + (off >> 17);
}

/* Returns FLASH_SR's error bits, or 0x100 for an address that isn't a sector */
__attribute__((used)) int EraseSector(uint32_t adr)
{
    uint32_t n = snb(adr);
    if (n == 0xFF)
        return 0x100;
    while (FLASH_SR & SR_BSY) { }
    FLASH_SR = SR_ERR | 1u;
    FLASH_CR = PSIZE_X32 | CR_SER | (n << 3);
    FLASH_CR = PSIZE_X32 | CR_SER | (n << 3) | CR_STRT;
    while (FLASH_SR & SR_BSY) { }
    FLASH_CR = 0;
    return FLASH_SR & SR_ERR;
}

/* sz bytes from buf (word aligned, sz a multiple of 4) to adr. Words that are all ones are left out: erased flash
 * holds them already. Returns FLASH_SR's error bits (0: all programmed). */
__attribute__((used)) int ProgramPage(uint32_t adr, uint32_t sz, const uint32_t *buf)
{
    volatile uint32_t *dst = (volatile uint32_t *)adr;
    uint32_t n = (sz + 3) / 4, err = 0;
    while (FLASH_SR & SR_BSY) { }
    FLASH_SR = SR_ERR | 1u;
    FLASH_CR = PSIZE_X32 | CR_PG;
    for (uint32_t i = 0; i < n; i++) {
        uint32_t w = buf[i];
        if (w == 0xFFFFFFFFu)
            continue;
        dst[i] = w;
        while (FLASH_SR & SR_BSY) { }
        err = FLASH_SR & SR_ERR;
        if (err)
            break;
    }
    FLASH_CR = 0;
    return err;
}

/* ARM's FlashOS.h FlashDevice, Vers 0x0101 */
struct FlashSectors {
    uint32_t szSector;
    uint32_t AddrSector;
};

struct FlashDevice {
    uint16_t Vers;
    char DevName[128];
    uint16_t DevType;
    uint32_t DevAdr;
    uint32_t szDev;
    uint32_t szPage;
    uint32_t Res;
    uint8_t valEmpty;
    uint32_t toProg;
    uint32_t toErase;
    struct FlashSectors sectors[7];
};

/* ProgramPage takes any size: 16 KB is the host's buffer, as flash-f4 had. toErase: DS8626/DS9405 give 2-4 s for
 * a 128 KB sector at x32; 6 s with margin. */
__attribute__((used, section("DevDscr"))) const struct FlashDevice FlashDevice = {
    0x0101,
    "STM32F4 (F40x/F41x 1 MB, F42x/F43x 2 MB), dory-probe",
    1,
    0x08000000u,
    0x00200000u,
    0x4000u,
    0,
    0xFF,
    1000,
    6000,
    {
        {0x4000u, 0x000000u},
        {0x10000u, 0x010000u},
        {0x20000u, 0x020000u},
        {0x4000u, 0x100000u},
        {0x10000u, 0x110000u},
        {0x20000u, 0x120000u},
        {0xFFFFFFFFu, 0xFFFFFFFFu},
    },
};
