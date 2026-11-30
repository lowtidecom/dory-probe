/* SPDX-License-Identifier: Apache-2.0
 *
 * A test program for Dory's on-probe features (dulse-design docs/142 §142.5), run from the STM32F429's SRAM so
 * nothing is written to flash. It runs on the reset clock (HSI, 16 MHz) and touches no peripheral.
 *
 *   busy_a does three times busy_b's work, so PC sampling should find about 3:1 between them.
 *   counter counts passes; every 16 passes slow goes up by one and state becomes slow * 3, so a watch or a
 *   data watchpoint on state has a value to catch at a known rate.
 *   RTT: a SEGGER RTT control block with one 256-byte up buffer; each time slow changes, "slow=N" goes into it,
 *   for Dory's RTT port. The ID is built at run time: the image runs from RAM, and a literal "SEGGER RTT" in it
 *   would be a second match for the search.
 *   SWO: the same lines go to ITM stimulus port 0 when a debugger has enabled the ITM and the port (`dory swo`).
 *   fault_at: when the host sets it non-zero, the pass where slow reaches it runs an undefined instruction
 *   (UDF #0x42), a UsageFault that escalates to HardFault (UsageFault is not enabled): CFSR.UNDEFINSTR and
 *   HFSR.FORCED set, the stacked PC at the UDF.
 */
#include <stdint.h>

/* in .data, so a RAM load (which copies the image and nothing else) sets them */
__attribute__((section(".data"))) volatile uint32_t counter = 0, slow = 0, state = 0, fault_at = 0;

#define K 2000u

typedef struct {
    const char *name;
    char *buf;
    uint32_t size;
    volatile uint32_t wr, rd;
    uint32_t flags;
} rtt_ring;

typedef struct {
    char id[16];
    int32_t max_up, max_down;
    rtt_ring up[1], down[1];
} rtt_cb;

__attribute__((section(".data"))) rtt_cb _SEGGER_RTT = {0};
__attribute__((section(".data"))) char rtt_up[256] = {0};

static void rtt_init(void)
{
    _SEGGER_RTT.max_up = 1;
    _SEGGER_RTT.max_down = 1;
    _SEGGER_RTT.up[0].buf = rtt_up;
    _SEGGER_RTT.up[0].size = sizeof rtt_up;
    const char a[] = {'S', 'E', 'G', 'G', 'E', 'R'}, b[] = {' ', 'R', 'T', 'T'};
    for (int i = 0; i < 6; i++) _SEGGER_RTT.id[i] = a[i];
    for (int i = 0; i < 4; i++) _SEGGER_RTT.id[6 + i] = b[i];
}

#define ITM_PORT0 (*(volatile uint32_t *)0xE0000000)
#define ITM_TER (*(volatile uint32_t *)0xE0000E00)
#define ITM_TCR (*(volatile uint32_t *)0xE0000E80)

/* only when the debugger turned the ITM and port 0 on, so it never waits on a port nobody reads */
static void itm_putc(char c)
{
    if ((ITM_TCR & 1) && (ITM_TER & 1)) {
        while (ITM_PORT0 == 0) { }
        *(volatile uint8_t *)0xE0000000 = (uint8_t)c;
    }
}

/* drops what doesn't fit, as SEGGER's default mode does */
static void rtt_putc(char c)
{
    itm_putc(c);
    rtt_ring *r = &_SEGGER_RTT.up[0];
    uint32_t next = (r->wr + 1) % r->size;
    if (next == r->rd) return;
    r->buf[r->wr] = c;
    r->wr = next;
}

static void rtt_line(const char *s, uint32_t v)
{
    while (*s) rtt_putc(*s++);
    char d[10];
    int n = 0;
    do { d[n++] = (char)('0' + v % 10); v /= 10; } while (v);
    while (n) rtt_putc(d[--n]);
    rtt_putc('\n');
}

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
#ifdef FLASH_IMAGE
    /* ramtest_flash.ld: nothing loads RAM, so every variable starts as zero here */
    extern uint32_t _sdata, _edata;
    for (volatile uint32_t *p = &_sdata; p < &_edata; p++) *p = 0;
#endif
    counter = slow = state = 0;
    rtt_init();
    for (;;) {
        busy_a();
        busy_b();
        counter++;
        if ((counter & 15) == 0) {
            slow++;
            state = slow * 3;
            rtt_line("slow=", slow);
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
