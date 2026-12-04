/* SPDX-License-Identifier: Apache-2.0
 *
 * The FI trigger's one shot (src/dory_trig.h, src/trig.pio).
 *
 * Why PIO and not the engine's DELAY: the engine runs in a FreeRTOS task with USB interrupts live, so a delay
 * written there carries the scheduler's jitter - hundreds of microseconds at worst, where voltage FI wants the
 * window of a single instruction. Here both edges come from state machines in one PIO block, started on the
 * same cycle by pio_enable_sm_mask_in_sync, so nothing between them is timed by the CPU.
 *
 * Which block: RP2350 has three, and Dory uses pio0 (the SWD probe, and autobaud claims a spare machine there)
 * and pio1 (SWO receive, JTAG shifts), so pio2 is empty on a Pico 2 and the trigger displaces nothing. The
 * RP2040 build has two blocks, so there it takes what is free beside SWD and JTAG and answers 1 when there is
 * no room.
 */

#include "pico/stdlib.h"
#include "hardware/clocks.h"
#include "hardware/gpio.h"
#include "hardware/pio.h"
#include "hardware/pio_instructions.h"
#include "FreeRTOS.h"
#include "task.h"

#include "probe_config.h"
#include "dory_trig.h"
#include "trig.pio.h"

#if NUM_PIOS > 2
#define TRIG_PIO pio2   /* a Pico 2: empty, nothing to collide with */
#else
#define TRIG_PIO pio1   /* a Pico: beside SWO and the JTAG shifts */
#endif

/* nRESET back to plain IO and released, the trigger pin back to its idle level */
static void restore_pins(void)
{
    gpio_set_function(PROBE_PIN_RESET, GPIO_FUNC_SIO);
    gpio_pull_up(PROBE_PIN_RESET);
    gpio_set_dir(PROBE_PIN_RESET, GPIO_IN);
    gpio_set_outover(PROBE_PIN_TRIG, GPIO_OVERRIDE_NORMAL);
    gpio_set_function(PROBE_PIN_TRIG, GPIO_FUNC_SIO);
    gpio_put(PROBE_PIN_TRIG, 0);
    gpio_set_dir(PROBE_PIN_TRIG, GPIO_OUT);
}

uint8_t dory_trig_shot(struct dory_trig_shot *s)
{
    PIO pio = TRIG_PIO;
    if (s->delay_cyc < 1) s->delay_cyc = 1;
    if (s->width_cyc < 1) s->width_cyc = 1;

    if (!pio_can_add_program(pio, &trig_rst_program) || !pio_can_add_program(pio, &trig_pulse_program)) return 1;
    int sm_rst = pio_claim_unused_sm(pio, false);
    if (sm_rst < 0) return 1;
    int sm_pulse = pio_claim_unused_sm(pio, false);
    if (sm_pulse < 0) {
        pio_sm_unclaim(pio, (uint)sm_rst);
        return 1;
    }
    uint off_rst = pio_add_program(pio, &trig_rst_program);
    uint off_pulse = pio_add_program(pio, &trig_pulse_program);
    trig_sm_init(pio, (uint)sm_rst, off_rst, PROBE_PIN_RESET, false);
    trig_sm_init(pio, (uint)sm_pulse, off_pulse, PROBE_PIN_TRIG, true);

    /* the trigger pin: idle level before the shot, and the polarity in the pad so the program is the same
     * either way (active low means it idles high and the pulse pulls it down) */
    gpio_set_outover(PROBE_PIN_TRIG, s->active_low ? GPIO_OVERRIDE_INVERT : GPIO_OVERRIDE_NORMAL);
    pio_sm_exec(pio, (uint)sm_pulse, pio_encode_set(pio_pins, 0));
    pio_sm_exec(pio, (uint)sm_pulse, pio_encode_set(pio_pindirs, 1));
    pio_gpio_init(pio, PROBE_PIN_TRIG);

    /* nRESET low, by the PIO's own output: open drain, so "low" is driven and "released" is output disable */
    gpio_pull_up(PROBE_PIN_RESET);
    pio_sm_exec(pio, (uint)sm_rst, pio_encode_set(pio_pins, 0));
    pio_sm_exec(pio, (uint)sm_rst, pio_encode_set(pio_pindirs, 1));
    pio_gpio_init(pio, PROBE_PIN_RESET);
    vTaskDelay(pdMS_TO_TICKS(s->low_ms ? s->low_ms : 1));

    /* the counts, loaded while both machines are stopped: x+1 cycles of delay loop, y+1 of pulse */
    /* each word: into the FIFO, pulled into the OSR, then out to the register. `out` on its own shifts zeros,
     * autopull being off - which is how the first build asserted the trigger at once, whatever the delay */
    pio_sm_put(pio, (uint)sm_pulse, s->delay_cyc - 1);
    pio_sm_exec(pio, (uint)sm_pulse, pio_encode_pull(false, false));
    pio_sm_exec(pio, (uint)sm_pulse, pio_encode_out(pio_x, 32));
    pio_sm_put(pio, (uint)sm_pulse, s->width_cyc - 1);
    pio_sm_exec(pio, (uint)sm_pulse, pio_encode_pull(false, false));
    pio_sm_exec(pio, (uint)sm_pulse, pio_encode_out(pio_y, 32));
    pio_interrupt_clear(pio, 0);

    uint8_t status = 0;
    uint32_t hz = clock_get_hz(clk_sys);
    /* what the shot should take, and a second on top: a long delay is still one shot, not a hang */
    uint64_t want_us = ((uint64_t)s->delay_cyc + s->width_cyc) * 1000000u / (hz ? hz : 1u) + 1000000u;

    s->ts_us = time_us_32();
    pio_enable_sm_mask_in_sync(pio, (1u << sm_rst) | (1u << sm_pulse));
    uint64_t t0 = time_us_64();
    while (!pio_interrupt_get(pio, 0)) {
        if (time_us_64() - t0 > want_us) {
            status = 3;
            break;
        }
        if (time_us_64() - t0 > 2000) vTaskDelay(1); /* a long delay: give the rest of the probe its CPU back */
    }
    s->elapsed_us = (uint32_t)(time_us_64() - t0);

    pio_set_sm_mask_enabled(pio, (1u << sm_rst) | (1u << sm_pulse), false);
    restore_pins();
    pio_interrupt_clear(pio, 0);
    pio_remove_program(pio, &trig_pulse_program, off_pulse);
    pio_remove_program(pio, &trig_rst_program, off_rst);
    pio_sm_unclaim(pio, (uint)sm_pulse);
    pio_sm_unclaim(pio, (uint)sm_rst);
    return status;
}
