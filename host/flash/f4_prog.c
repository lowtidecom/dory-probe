/* SPDX-License-Identifier: Apache-2.0
 *
 * STM32F4 flash word programming, run from the target's SRAM by `dory flash` (host/src/flash_f4.rs). Hand-written
 * for the bench (dulse-design docs/142 §142.4); the generated algorithms of docs/141 §141.6 replace it.
 *
 * prog(dst, src, n): program n 32-bit words from src (RAM) to dst (flash), skipping words that are 0xFFFFFFFF
 * (already so after an erase). Returns FLASH_SR's error bits (0 when all went well). Called with LR pointing at a
 * BKPT, so the core halts when it returns. Registers: RM0090 rev 22 §3.9 (FLASH_SR 0x40023C0C, FLASH_CR
 * 0x40023C10: PG bit 0, PSIZE bits 9:8 = 0b10 for x32 at 2.7-3.6 V, BSY in SR bit 16).
 */
#include <stdint.h>

#define FLASH_SR (*(volatile uint32_t *)0x40023C0C)
#define FLASH_CR (*(volatile uint32_t *)0x40023C10)
#define SR_BSY (1u << 16)
#define SR_ERR 0xF2u /* PGSERR PGPERR PGAERR WRPERR OPERR */

__attribute__((used, section(".text.prog"))) uint32_t prog(volatile uint32_t *dst, const uint32_t *src, uint32_t n)
{
    FLASH_SR = SR_ERR | 1u; /* clear old errors and EOP */
    FLASH_CR = (2u << 8) | 1u;
    for (uint32_t i = 0; i < n; i++) {
        uint32_t w = src[i];
        if (w == 0xFFFFFFFFu) continue;
        dst[i] = w;
        while (FLASH_SR & SR_BSY) { }
        if (FLASH_SR & SR_ERR) break;
    }
    FLASH_CR = 0;
    return FLASH_SR & SR_ERR;
}

__attribute__((used, naked, section(".text.stop"))) void stop(void)
{
    __asm volatile("bkpt #0");
}
