/* SPDX-License-Identifier: Apache-2.0
 *
 * The JTAG clock measured by the target (DORY-NEXT "the JTAG clock really is at or below what was asked", with no
 * scope): the STM32F429 runs from SRAM at 168 MHz and times TDI. PA15 (JTDI) is switched from AF0 to AF1, TIM2_CH1,
 * an input capture on the rising edge with the /8 prescaler, so each capture is 8 rising edges of TDI later than the
 * last. The host clocks JTAG_Sequence bursts in Run-Test/Idle with TDI 0101..., one rising edge every 2 TCK: a
 * capture every 16 TCK, timed by TIM2 at 84 MHz (12 ns).
 *
 * While PA15 is TIM2's the TAP reads TDI as its pull-up gives it, all ones: every instruction shifted is BYPASS, so
 * nothing the host sends does anything on the target. PA15 goes back to AF0 when the window ends.
 *
 * The clock: HSE in bypass (the NUCLEO's ST-LINK gives 8 MHz on MCO) when it comes ready, otherwise HSI (16 MHz,
 * factory trimmed to 1 % at 25 C, RM0090 §6.2.2); PLL to 168 MHz, APB1 at 42 MHz, so TIM2 counts at 84 MHz.
 *
 * Host protocol (variables at fixed addresses, see tckmeter.syms): status 1 starting, 2 ready; the host writes the
 * window in TIM2 ticks to `arm`; status 3 while capturing (the host clocks then); 4 done, `n` captures in `buf`,
 * `overcap` captures lost.
 */
#include <stdint.h>

#define R(a) (*(volatile uint32_t *)(a))
#define RCC_CR 0x40023800u
#define RCC_PLLCFGR 0x40023804u
#define RCC_CFGR 0x40023808u
#define RCC_AHB1ENR 0x40023830u
#define RCC_APB1ENR 0x40023840u
#define FLASH_ACR 0x40023C00u
#define GPIOA_AFRH 0x40020024u
#define TIM2 0x40000000u
#define TIM2_CR1 (TIM2 + 0x00)
#define TIM2_SR (TIM2 + 0x10)
#define TIM2_EGR (TIM2 + 0x14)
#define TIM2_CCMR1 (TIM2 + 0x18)
#define TIM2_CCER (TIM2 + 0x20)
#define TIM2_CNT (TIM2 + 0x24)
#define TIM2_PSC (TIM2 + 0x28)
#define TIM2_ARR (TIM2 + 0x2C)
#define TIM2_CCR1 (TIM2 + 0x34)

#define NBUF 6144u

__attribute__((section(".data"))) volatile uint32_t status = 0, arm = 0, n = 0, overcap = 0, src_hz = 0, timclk = 0;
__attribute__((section(".data"))) volatile uint32_t buf[NBUF] = {0};

void reset(void)
{
    status = 1;
    n = overcap = arm = 0;
    /* HSE in bypass: the ST-LINK's 8 MHz MCO */
    R(RCC_CR) |= (1u << 18) | (1u << 16);
    uint32_t i = 0;
    while (!(R(RCC_CR) & (1u << 17)) && i < 200000u) i++;
    uint32_t pllcfg;
    if (R(RCC_CR) & (1u << 17)) {
        src_hz = 8000000u;
        pllcfg = 8u | (336u << 6) | (0u << 16) | (1u << 22) | (7u << 24); /* 8/8*336/2 = 168 */
    } else {
        R(RCC_CR) &= ~((1u << 16) | (1u << 18));
        src_hz = 16000000u;
        pllcfg = 16u | (336u << 6) | (0u << 16) | (7u << 24); /* 16/16*336/2 = 168 */
    }
    R(FLASH_ACR) = 5u | (1u << 8) | (1u << 9) | (1u << 10);
    R(RCC_PLLCFGR) = pllcfg;
    R(RCC_CR) |= 1u << 24;
    while (!(R(RCC_CR) & (1u << 25))) { }
    R(RCC_CFGR) = (5u << 10) | (4u << 13) | 2u; /* APB1 /4, APB2 /2, SW = PLL */
    while (((R(RCC_CFGR) >> 2) & 3u) != 2u) { }
    timclk = 84000000u;
    R(RCC_AHB1ENR) |= 1u;
    R(RCC_APB1ENR) |= 1u;
    R(TIM2_PSC) = 0;
    R(TIM2_ARR) = 0xFFFFFFFFu;
    R(TIM2_EGR) = 1;
    R(TIM2_CCMR1) = 1u | (3u << 2); /* CC1S = TI1, IC1PSC = /8, no filter */
    R(TIM2_CCER) = 1u;              /* CC1E, rising edge */
    R(TIM2_CR1) = 1u;
    status = 2;
    while (!arm) { }
    uint32_t afrh = R(GPIOA_AFRH);
    R(GPIOA_AFRH) = (afrh & ~(0xFu << 28)) | (1u << 28);
    (void)R(TIM2_CCR1);
    R(TIM2_SR) = 0;
    status = 3;
    uint32_t start = R(TIM2_CNT), window = arm;
    while (n < NBUF && R(TIM2_CNT) - start < window) {
        uint32_t sr = R(TIM2_SR);
        if (sr & 2u) {
            buf[n] = R(TIM2_CCR1);
            n = n + 1;
            if (sr & (1u << 9)) {
                overcap = overcap + 1;
                R(TIM2_SR) = ~(1u << 9);
            }
        }
    }
    R(GPIOA_AFRH) = afrh;
    status = 4;
    for (;;) { }
}

void hardfault(void)
{
    for (;;) { }
}

extern uint32_t _estack;
__attribute__((section(".vectors"), used)) const void *vectors[4] = { &_estack, reset, 0, hardfault };
