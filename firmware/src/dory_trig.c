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
#include "hardware/structs/pads_bank0.h"
#include "FreeRTOS.h"
#include "task.h"

#include "probe_config.h"
#include "probe.h"
#include "dory_lock.h"
#include "dory_la.h"
#include "dory_trig.h"
#include "trig.pio.h"

#if NUM_PIOS > 2
#define TRIG_PIO pio2   /* a Pico 2: empty, nothing to collide with */
#else
#define TRIG_PIO pio1   /* a Pico: beside SWO and the JTAG shifts */
#endif

/* The trigger pin back to a plain low output, whatever polarity it was asserted with, and the watched pin's
 * input invert off (a falling-edge arm turns it on) */
static void restore_trig_pin(void)
{
    gpio_set_inover(PROBE_PIN_TRIGIN, GPIO_OVERRIDE_NORMAL);
    gpio_set_outover(PROBE_PIN_TRIG, GPIO_OVERRIDE_NORMAL);
    gpio_set_function(PROBE_PIN_TRIG, GPIO_FUNC_SIO);
    gpio_put(PROBE_PIN_TRIG, 0);
    gpio_set_dir(PROBE_PIN_TRIG, GPIO_OUT);
}

/* nRESET back to plain IO and released, the trigger pin back to its idle level */
static void restore_pins(void)
{
    gpio_set_function(PROBE_PIN_RESET, GPIO_FUNC_SIO);
    gpio_pull_up(PROBE_PIN_RESET);
    gpio_set_dir(PROBE_PIN_RESET, GPIO_IN);
    restore_trig_pin();
}

uint8_t dory_trig_shot(struct dory_trig_shot *s)
{
    PIO pio = TRIG_PIO;
    if (s->delay_cyc < 1) s->delay_cyc = 1;
    if (s->width_cyc < 1) s->width_cyc = 1;
    if (dory_la_holds_pio()) return 5;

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

/* ---- the command trigger: edges of SWCLK (or TCK), not clk_sys cycles.
 *
 * Why edges and not a delay the CPU times (Q4): probe.c returns from a write as soon as the command is in the
 * SWD machine's TX FIFO, and that FIFO holds four words, so by the time the CPU is back from a DAP call the bits
 * may not have gone out and three more commands can be queued ahead of them. The CPU does not know where on the
 * wire it is, which is worse than its jitter. A machine counting the clock the target samples on does, and it
 * does not care who generated the edge - which matters for JTAG, where TCK idles high and jtag_pio.c bit-bangs
 * TMS on SIO between PIO batches, so the spacing is not uniform at all.
 */

static struct {
    bool live;
    uint sm;
    uint offset;
    const pio_program_t *prog;
    bool measure;
} cmd;

bool dory_trig_holds_pio(void) { return cmd.live; }

uint8_t dory_trig_arm(const struct dory_trig_arm *a)
{
    PIO pio = TRIG_PIO;
    if (cmd.live) dory_trig_disarm();
    if (a->at == 0) return 4;
    if (dory_la_holds_pio()) return 5;
    /* the lock owns the pins; the wire itself is gated where the DAP command runs */
    if (!dory_lock_pins_ok(1u << PROBE_PIN_TRIG)) return 2;

    const pio_program_t *prog = a->width_mode ? &trig_cmd_w_program : &trig_cmd_program;
    if (!pio_can_add_program(pio, prog)) return 1;
    int sm = pio_claim_unused_sm(pio, false);
    if (sm < 0) return 1;
    uint off = pio_add_program(pio, prog);
    cmd.live = true;
    cmd.sm = (uint)sm;
    cmd.offset = off;
    cmd.prog = prog;
    cmd.measure = false;

    /* SWCLK is an output of the SWD machine in another block; reading it needs the pad's input on (and on the
     * RP2350, its isolation latch cleared, as the engine's SWO receive does) */
    uint clk = PROBE_PIN_SWCLK;
    gpio_set_input_enabled(clk, true);
#if PICO_RP2350
    hw_clear_bits(&pads_bank0_hw->io[clk], PADS_BANK0_GPIO0_ISO_BITS);
#endif
    trig_cmd_sm_init(pio, cmd.sm, off, clk, PROBE_PIN_TRIG, a->width_mode);

    /* as T1: the polarity lives in the pad, so the program is the same either way */
    gpio_set_outover(PROBE_PIN_TRIG, a->active_low ? GPIO_OVERRIDE_INVERT : GPIO_OVERRIDE_NORMAL);
    pio_sm_exec(pio, cmd.sm, pio_encode_set(pio_pins, 0));
    pio_sm_exec(pio, cmd.sm, pio_encode_set(pio_pindirs, 1));
    pio_gpio_init(pio, PROBE_PIN_TRIG);

    /* the two counts: the program pulls them itself, so the FIFO is all this takes */
    pio_sm_put(pio, cmd.sm, a->at - 1);
    if (a->width_mode) pio_sm_put(pio, cmd.sm, a->until ? a->until - 1 : 0);
    else pio_sm_put(pio, cmd.sm, a->until > a->at ? a->until - a->at : 0);
    pio_interrupt_clear(pio, 0);
    pio_interrupt_clear(pio, 1);

    /* the wire quiet before the first counted edge, or the count starts in the middle of somebody's bits */
    probe_drain();
    pio_sm_set_enabled(pio, cmd.sm, true);
    return 0;
}

/* ---- T2: an edge on the trigger-in pin, not a clock Dory drives.
 *
 * The same machine and the same two flags as the command trigger, so dory_trig_state, dory_trig_wait and
 * dory_trig_disarm do not care which of the four programs is loaded. What is different is where the edge comes
 * from: nothing on this path is Dory's own doing, so the shot can sit anywhere in the target's run rather than
 * in the boot window T1 is stuck with.
 */
uint8_t dory_trig_pin_arm(const struct dory_trig_pin *p)
{
    PIO pio = TRIG_PIO;
    if (cmd.live) dory_trig_disarm();
    if (dory_la_holds_pio()) return 5;
    uint32_t delay_cyc = p->delay_cyc < 1 ? 1 : p->delay_cyc;
    uint32_t width_cyc = p->width_cyc < 1 ? 1 : p->width_cyc;
    /* both pins are the lock's business, the watched one included: it is wired to the target */
    if (!dory_lock_pins_ok((1u << PROBE_PIN_TRIG) | (1u << PROBE_PIN_TRIGIN))) return 2;

    const pio_program_t *prog = p->measure ? &trig_pin_m_program : &trig_pin_program;
    if (!pio_can_add_program(pio, prog)) return 1;
    int sm = pio_claim_unused_sm(pio, false);
    if (sm < 0) return 1;
    uint off = pio_add_program(pio, prog);
    cmd.live = true;
    cmd.sm = (uint)sm;
    cmd.offset = off;
    cmd.prog = prog;
    cmd.measure = p->measure;

    /* the watched pin: an input with its pad input on, and on the RP2350 its isolation latch cleared. A
     * falling-edge arm is the pad's input invert, so the program waits low-then-high either way. */
    gpio_set_function(PROBE_PIN_TRIGIN, GPIO_FUNC_SIO);
    gpio_set_dir(PROBE_PIN_TRIGIN, GPIO_IN);
    gpio_set_input_enabled(PROBE_PIN_TRIGIN, true);
    gpio_set_inover(PROBE_PIN_TRIGIN, p->falling ? GPIO_OVERRIDE_INVERT : GPIO_OVERRIDE_NORMAL);
#if PICO_RP2350
    hw_clear_bits(&pads_bank0_hw->io[PROBE_PIN_TRIGIN], PADS_BANK0_GPIO0_ISO_BITS);
#endif
    trig_pin_sm_init(pio, cmd.sm, off, PROBE_PIN_TRIGIN, PROBE_PIN_TRIG, p->measure);

    gpio_set_outover(PROBE_PIN_TRIG, p->active_low ? GPIO_OVERRIDE_INVERT : GPIO_OVERRIDE_NORMAL);
    pio_sm_exec(pio, cmd.sm, pio_encode_set(pio_pins, 0));
    pio_sm_exec(pio, cmd.sm, pio_encode_set(pio_pindirs, 1));
    pio_gpio_init(pio, PROBE_PIN_TRIG);

    /* the counts, pulled by the program itself. trig_pin_m pulls the width after the edge, so both words sit
     * in the FIFO from here either way and no pull can block in the timing path. */
    pio_sm_put(pio, cmd.sm, delay_cyc - 1);
    pio_sm_put(pio, cmd.sm, width_cyc - 1);
    pio_interrupt_clear(pio, 0);
    pio_interrupt_clear(pio, 1);
    pio_sm_set_enabled(pio, cmd.sm, true);
    return 0;
}

/* Three clk_sys cycles a pass of trig_pin_m's polling loop, both halves padded to that (src/trig.pio) */
#define TRIG_PIN_POLL_CYC 3u

uint32_t dory_trig_measured(void)
{
    if (!cmd.live || !cmd.measure) return 0;
    PIO pio = TRIG_PIO;
    if (pio_sm_is_rx_fifo_empty(pio, cmd.sm)) return 0;
    uint32_t y = pio_sm_get(pio, cmd.sm);
    uint64_t cyc = (uint64_t)(0xFFFFFFFFu - y) * TRIG_PIN_POLL_CYC;
    return cyc > 0xFFFFFFFFu ? 0xFFFFFFFFu : (uint32_t)cyc;
}

uint8_t dory_trig_state(void)
{
    if (!cmd.live) return 3;
    PIO pio = TRIG_PIO;
    if (pio_interrupt_get(pio, 0)) return 0;
    if (pio_interrupt_get(pio, 1)) return 1;
    return 2;
}

uint8_t dory_trig_wait(uint32_t timeout_us, uint32_t *waited_us)
{
    uint64_t t0 = time_us_64();
    uint8_t st = dory_trig_state();
    while (st != 0 && st != 3) {
        if (time_us_64() - t0 > timeout_us) break;
        if (time_us_64() - t0 > 2000) vTaskDelay(1);
        st = dory_trig_state();
    }
    if (waited_us) *waited_us = (uint32_t)(time_us_64() - t0);
    return st;
}

void dory_trig_disarm(void)
{
    if (!cmd.live) return;
    PIO pio = TRIG_PIO;
    pio_sm_set_enabled(pio, cmd.sm, false);
    restore_trig_pin();
    pio_interrupt_clear(pio, 0);
    pio_interrupt_clear(pio, 1);
    pio_remove_program(pio, cmd.prog, cmd.offset);
    pio_sm_unclaim(pio, cmd.sm);
    cmd.live = false;
}
