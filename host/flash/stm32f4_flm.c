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
 * Built twice (build.sh): PSIZE_BITS 2, x32, for VDD 2.7-3.6 V (stm32f4.flm), and PSIZE_BITS 0, x8, for any VDD
 * from 1.8 V (stm32f4-x8.flm, byte writes). RM0090 §3.6.2 Table 13. The part file says which VDD each is for and
 * dory picks (G7208). Nothing here writes FLASH_OPTCR.
 *
 * The IWDG is fed in every busy wait, and Init gives it its longest timeout when it runs from reset (WDG_SW 0), as
 * ST's own FLM does (G7207): the core runs while a routine runs, so DBG_IWDG_STOP doesn't cover a 1-2 s erase.
 * The ART caches are reset (not turned off) after each erase and program, so nothing reads old flash through them
 * (G7209, from ST's FLM, which turns them off).
 *
 * Built for armv6-m (Thumb-1 and BL only) so the fake bench's interpreter (host/src/fake_thumb.rs) runs these
 * same bytes. No globals and no static data, so the code runs from wherever it is loaded.
 */
#include <stdint.h>

#ifndef PSIZE_BITS
#error "build.sh sets PSIZE_BITS: 2 (x32) or 0 (x8)"
#endif

#define FLASH_ACR (*(volatile uint32_t *)0x40023C00)
#define FLASH_KEYR (*(volatile uint32_t *)0x40023C04)
#define FLASH_SR (*(volatile uint32_t *)0x40023C0C)
#define FLASH_CR (*(volatile uint32_t *)0x40023C10)
#define FLASH_OPTCR (*(volatile uint32_t *)0x40023C14)
#define IWDG_KR (*(volatile uint32_t *)0x40003000)
#define IWDG_PR (*(volatile uint32_t *)0x40003004)
#define IWDG_RLR (*(volatile uint32_t *)0x40003008)
#define OPTCR_WDG_SW (1u << 5)
#define ACR_ICEN (1u << 9)
#define ACR_DCEN (1u << 10)
#define ACR_ICRST (1u << 11)
#define ACR_DCRST (1u << 12)
#define SR_BSY (1u << 16)
#define SR_ERR 0xF2u /* PGSERR PGPERR PGAERR WRPERR OPERR */
#define CR_PG (1u << 0)
#define CR_SER (1u << 1)
#define CR_STRT (1u << 16)
#define CR_LOCK (1u << 31)
#define PSIZE ((uint32_t)PSIZE_BITS << 8)

/* KR 0xAAAA reloads the counter; with the IWDG off it does nothing */
static void wait_busy(void)
{
    while (FLASH_SR & SR_BSY)
        IWDG_KR = 0xAAAAu;
}

/* Empty the ART caches that are on (a reset needs the cache off: RM0090 §3.9.1), leaving them on as they were */
static void cache_reset(void)
{
    uint32_t acr = FLASH_ACR, on = acr & (ACR_ICEN | ACR_DCEN);
    if (!on)
        return;
    FLASH_ACR = acr & ~on;
    FLASH_ACR = (acr & ~on) | ((on & ACR_ICEN) ? ACR_ICRST : 0) | ((on & ACR_DCEN) ? ACR_DCRST : 0);
    FLASH_ACR = acr;
}

/* Returns 0, or 1 when FLASH_CR stays locked after the keys (a second key sequence after a wrong one locks it
 * until reset) */
__attribute__((used)) int Init(uint32_t adr, uint32_t clk, uint32_t fnc)
{
    (void)adr;
    (void)clk;
    (void)fnc;
    if (!(FLASH_OPTCR & OPTCR_WDG_SW)) {
        /* the hardware watchdog: longest timeout, /256 and 0xFFF (about 32 s on the 32 kHz LSI) */
        IWDG_KR = 0xAAAAu;
        IWDG_KR = 0x5555u;
        IWDG_PR = 6;
        IWDG_RLR = 0xFFFu;
        IWDG_KR = 0xAAAAu;
    }
    wait_busy();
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
    wait_busy();
    FLASH_SR = SR_ERR | 1u;
    FLASH_CR = PSIZE | CR_SER | (n << 3);
    FLASH_CR = PSIZE | CR_SER | (n << 3) | CR_STRT;
    wait_busy();
    FLASH_CR = 0;
    cache_reset();
    return FLASH_SR & SR_ERR;
}

/* sz bytes from buf (word aligned, sz a multiple of 4) to adr, a word or a byte at a time (PSIZE). Words (bytes
 * at x8) that are all ones are left out: erased flash holds them already. Returns FLASH_SR's error bits (0: all
 * programmed). */
__attribute__((used)) int ProgramPage(uint32_t adr, uint32_t sz, const uint32_t *buf)
{
    uint32_t err = 0;
    wait_busy();
    FLASH_SR = SR_ERR | 1u;
    FLASH_CR = PSIZE | CR_PG;
#if PSIZE_BITS == 2
    volatile uint32_t *dst = (volatile uint32_t *)adr;
    for (uint32_t i = 0; i < (sz + 3) / 4; i++) {
        uint32_t w = buf[i];
        if (w == 0xFFFFFFFFu)
            continue;
        dst[i] = w;
#else
    volatile uint8_t *dst = (volatile uint8_t *)adr;
    const uint8_t *src = (const uint8_t *)buf;
    for (uint32_t i = 0; i < sz; i++) {
        uint8_t w = src[i];
        if (w == 0xFFu)
            continue;
        dst[i] = w;
#endif
        wait_busy();
        err = FLASH_SR & SR_ERR;
        if (err)
            break;
    }
    FLASH_CR = 0;
    cache_reset();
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
#if PSIZE_BITS == 2
    "STM32F4 (F40x/F41x 1 MB, F42x/F43x 2 MB), x32, VDD 2.7-3.6 V, dory-probe",
#else
    "STM32F4 (F40x/F41x 1 MB, F42x/F43x 2 MB), x8, VDD 1.8-3.6 V, dory-probe",
#endif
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
