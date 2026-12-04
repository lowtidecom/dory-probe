/* SPDX-License-Identifier: Apache-2.0
 *
 * Dory's FI trigger (DORY-NEXT.md "FI trigger", Q1-Q3 decided 2026-12-03): one shot of
 * "release nRESET, then assert a pin N clk_sys cycles later", both edges from PIO state machines started on
 * the same clock, so the delay is exact in probe clocks. The campaign loop is the host's (Q3).
 */
#ifndef DORY_TRIG_H_
#define DORY_TRIG_H_

#include <stdbool.h>
#include <stdint.h>

struct dory_trig_shot {
    uint32_t low_ms;      /* nRESET held low first */
    uint32_t delay_cyc;   /* release to the assert, in clk_sys cycles (1 or more) */
    uint32_t width_cyc;   /* the pulse, in clk_sys cycles (1 or more) */
    bool active_low;      /* the trigger pin idles high and is pulled low for the pulse */
    /* filled in */
    uint32_t ts_us;       /* the probe's clock at the release */
    uint32_t elapsed_us;  /* release to the end of the pulse, by the probe's own clock (a sanity check only:
                           * microsecond resolution, so it cannot see the jitter the delay is built to avoid) */
};

/* 0 fired, 1 no PIO room (two state machines and both programs in one block), 3 the pulse never finished */
uint8_t dory_trig_shot(struct dory_trig_shot *s);

#endif
