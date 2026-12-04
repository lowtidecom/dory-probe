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

/* 0 fired, 1 no PIO room (two state machines and both programs in one block), 3 the pulse never finished,
 * 5 a logic-analyser capture holds pio2 */
uint8_t dory_trig_shot(struct dory_trig_shot *s);

/* The command trigger (Q4-Q6, decided 2026-12-04): the trigger pin asserted on the `at`th rising edge of
 * SWCLK (or TCK) after the arm, and released on edge `until` or after a count of clk_sys cycles. Armed with the
 * wire quiet, so edge 1 is the first bit of the next transaction Dory sends. */
struct dory_trig_arm {
    uint32_t at;        /* the edge the pin is asserted on; 1 is the first, and 0 is not a shot */
    uint32_t until;     /* edge mode: release on this edge (not past `at`: the shortest pulse the machine can
                         * make). width mode: the pulse in clk_sys cycles. */
    bool width_mode;
    bool active_low;
};

/* 0 armed, 1 no PIO room, 2 refused by the lock, 4 a count that is not a shot, 5 a capture holds pio2 */
uint8_t dory_trig_arm(const struct dory_trig_arm *a);

/* T2: the trigger pin asserted a count of clk_sys cycles after an edge on the trigger-in pin (GP15), so the
 * shot can be placed against something the target's own firmware signals. Rising or falling is the pad's
 * input invert, so there is one program for both. */
struct dory_trig_pin {
    uint32_t delay_cyc;  /* the watched edge to the assert, in clk_sys cycles (1 or more) */
    uint32_t width_cyc;  /* the pulse, in clk_sys cycles (1 or more) */
    bool falling;        /* arm on the line going low instead of high */
    bool active_low;     /* the trigger pin idles high and is pulled low for the pulse */
    bool measure;        /* count the wait for the edge as well: dory_trig_measured */
};

/* 0 armed, 1 no PIO room, 2 refused by the lock */
uint8_t dory_trig_pin_arm(const struct dory_trig_pin *p);

/* With `measure`: the arm to the watched edge, in clk_sys cycles, 3 cycles of resolution. 0 when there is no
 * count to read (not armed, not measuring, or the edge has not come). Not the edge-to-assert jitter, which is
 * fixed by the program and wants a scope. Read it before the disarm. */
uint32_t dory_trig_measured(void);
/* 0 the shot finished, 1 asserted but not released, 2 armed and not asserted, 3 not armed */
uint8_t dory_trig_state(void);
/* Poll for the shot until it finishes or `timeout_us` passes; the state, and the wait in `waited_us` */
uint8_t dory_trig_wait(uint32_t timeout_us, uint32_t *waited_us);
/* The machine stopped, its program out of the block, the trigger pin back to a plain low output */
void dory_trig_disarm(void);

/* True while a trigger holds its pio2 machine and program. A capture refuses to arm then (dory_la.c): the two
 * interfere in the block rather than sharing it. */
bool dory_trig_holds_pio(void);

#endif
