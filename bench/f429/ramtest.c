/* SPDX-License-Identifier: Apache-2.0
 *
 * A test program for Dory's on-probe features (dulse-design docs/142 §142.5), run from the STM32F429's SRAM so
 * nothing is written to flash. It runs on the reset clock (HSI, 16 MHz) and touches no peripheral.
 *
 *   busy_a does three times busy_b's work, so PC sampling should find about 3:1 between them.
 *   counter counts passes; every 16 passes slow goes up by one and state becomes slow * 3, so a watch or a
 *   data watchpoint on state has a value to catch at a known rate.
 *   fault_at: when the host sets it non-zero, the pass where slow reaches it runs an undefined instruction
 *   (UDF #0x42), a UsageFault that escalates to HardFault (UsageFault is not enabled): CFSR.UNDEFINSTR and
 *   HFSR.FORCED set, the stacked PC at the UDF.
 */
#include <stdint.h>

/* in .data, so a RAM load (which copies the image and nothing else) sets them */
__attribute__((section(".data"))) volatile uint32_t counter = 0, slow = 0, state = 0, fault_at = 0;

#define K 2000u

__attribute__((noinline)) void busy_a(void)
{
    for (volatile uint32_t i = 0; i < 3 * K; i++) { }
}

__attribute__((noinline)) void busy_b(void)
{
    for (volatile uint32_t i = 0; i < K; i++) { }
}

__attribute__((noinline)) void fault_here(void)
{
    __asm volatile("udf #0x42");
}

void reset(void)
{
    counter = slow = state = 0;
    for (;;) {
        busy_a();
        busy_b();
        counter++;
        if ((counter & 15) == 0) {
            slow++;
            state = slow * 3;
            if (fault_at && slow == fault_at) fault_here();
        }
    }
}

void hardfault(void)
{
    for (;;) { }
}

extern uint32_t _estack;
__attribute__((section(".vectors"), used)) const void *vectors[4] = { &_estack, reset, 0, hardfault };
