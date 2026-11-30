/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 */

/*
 * Dory: JTAG shifts on pio1 (src/jtag_seq.pio), dulse-design docs/142 N1. TCK and TDI are handed to the PIO for
 * the shift and back to SIO after, at the levels the PIO left (TCK high), so DAP_Transfer's bit-banged JTAG path
 * finds them as it expects. TMS stays on SIO and only changes while the PIO waits for its next count, after the
 * last rising edge of the bits before.
 *
 * The clock: clock_delay (CPU cycles a half period, DAP.c) gives TCK = clk_sys / (4 div), with
 * div = ceil((clock_delay + 1) / 2): a 20 MHz request is 18.75 MHz on a 150 MHz Pico 2, 10 MHz is 9.375.
 */

#include "jtag_gpio.h"

#if PROBE_JTAG

#include "hardware/pio.h"
#include "jtag_seq.pio.h"

#define JPIO pio1
static int sm = -1;
static uint offset;
/* Inside one DAP_JTAG_Sequence command (dory_jtag_batch_begin/end): the PIO keeps TCK and TDI from one
 * sequence to the next, so each sequence costs its shift and nothing else. Session E (2026-11-30) measured
 * about 7.7 us of probe time a sequence with the set-up and hand-back around every one (G6772). */
static bool batch;
static bool batch_tdi;

static void begin(uint32_t half)
{
    if (sm < 0) {
        sm = pio_claim_unused_sm(JPIO, true);
        offset = pio_add_program(JPIO, &jtag_seq_program);
    }
    const uint tck = PROBE_PIN_SWCLK, tdi = PROBE_PIN_TDI, tdo = PROBE_PIN_TDO;
    jtag_seq_program_init(JPIO, sm, offset, tck, tdi, tdo);
    /* DAP.c: half = CPU/2 / f - 1 cycles, so f = CPU / (2 (half + 1)); 4 PIO cycles a bit: div = ceil((half + 1) / 2) */
    uint32_t div = (half + 2) / 2;
    if (div < 1) div = 1;
    pio_sm_set_clkdiv_int_frac(JPIO, sm, div > 65535 ? 65535 : div, 0);
    /* at the fast dividers, TDO through the 2-cycle input synchroniser is the TDO of 13 ns before the rising
     * edge, too soon after the falling edge for the target's new bit (at div 2 the chain read one bit late,
     * 0x974008EF for 0x4BA00477); bypassed, the sample is the pin as TCK rises (as SWDIO's at 37.5 MHz, INSYNC) */
    if (div <= 4) hw_set_bits(&JPIO->input_sync_bypass, 1u << tdo);
    else hw_clear_bits(&JPIO->input_sync_bypass, 1u << tdo);
    /* the PIO's own copies of the pins start where SIO has them: TCK high, TDI as it is */
    pio_sm_set_pins_with_mask(JPIO, sm, (1u << tck) | (gpio_get(tdi) ? 1u << tdi : 0), (1u << tck) | (1u << tdi));
    pio_sm_set_pindirs_with_mask(JPIO, sm, (1u << tck) | (1u << tdi), (1u << tck) | (1u << tdi));
    gpio_set_function(tck, GPIO_FUNC_PIO1);
    gpio_set_function(tdi, GPIO_FUNC_PIO1);
    pio_sm_set_enabled(JPIO, sm, true);
}

/* back to SIO at the PIO's last levels: TCK high, TDI the last bit shifted */
static void end(bool last_tdi)
{
    if (last_tdi) sio_hw->gpio_set = 1u << PROBE_PIN_TDI;
    else sio_hw->gpio_clr = 1u << PROBE_PIN_TDI;
    sio_hw->gpio_set = 1u << PROBE_PIN_SWCLK;
    gpio_set_function(PROBE_PIN_SWCLK, GPIO_FUNC_SIO);
    gpio_set_function(PROBE_PIN_TDI, GPIO_FUNC_SIO);
    pio_sm_set_enabled(JPIO, sm, false);
}

/* n >= 1 bits with TMS held, TDI from words LSB first (NULL: zeros); tdo (NULL: nothing kept) gets ceil(n / 32)
 * words, the last one's bits from bit 0. Returns after the last rising edge. The FIFOs are 4 deep, so words go in
 * and come out as there is room. */
static void shift(uint32_t n, bool tms, const uint32_t *tdi, uint32_t *tdo)
{
    if (tms) sio_hw->gpio_set = 1u << PROBE_PIN_SWDIO;
    else sio_hw->gpio_clr = 1u << PROBE_PIN_SWDIO;
    pio_sm_put_blocking(JPIO, sm, n - 1);
    /* in: every full word, then the rest from the final push (an empty one when n is a multiple of 32) */
    const uint32_t words = (n + 31) / 32, pushes = n / 32 + 1;
    uint32_t put = 0, got = 0;
    while (got < pushes) {
        if (put < words && !pio_sm_is_tx_fifo_full(JPIO, sm)) {
            pio_sm_put(JPIO, sm, tdi ? tdi[put] : 0);
            put++;
        }
        if (!pio_sm_is_rx_fifo_empty(JPIO, sm)) {
            uint32_t v = pio_sm_get(JPIO, sm);
            if (tdo && got < words) tdo[got] = v;
            got++;
        }
    }
    /* the partial word's bits are at the top of it */
    if (tdo && n % 32) tdo[n / 32] >>= 32 - n % 32;
}

static void js_shift(uint32_t n, bool tms, const uint32_t *tdi, uint32_t *tdo)
{
    uint32_t r[2] = {0, 0};
    shift(n, tms, tdi, tdo ? r : NULL);
    if (tdo) *tdo = r[0];
}
#define JS_SHIFT js_shift
#include "jtag_scan.h"

void dory_jtag_batch_begin(uint32_t half)
{
    begin(half);
    batch = true;
    batch_tdi = gpio_get(PROBE_PIN_TDI);
}

void dory_jtag_batch_end(void)
{
    if (!batch) return;
    batch = false;
    end(batch_tdi);
}

void dory_jtag_sequence_fast(uint32_t n, bool tms, const uint8_t *tdi, uint8_t *tdo, uint32_t half)
{
    uint32_t w[2] = {0, 0}, r[2] = {0, 0};
    for (uint32_t i = 0; i < (n + 7) / 8; i++) w[i / 4] |= (uint32_t)tdi[i] << (8 * (i % 4));
    const bool last = (tdi[(n - 1) >> 3] >> ((n - 1) & 7)) & 1;
    if (batch) {
        shift(n, tms, w, r);
        batch_tdi = last;
        js_tdi = last;
    } else {
        begin(half);
        shift(n, tms, w, r);
        end(last);
    }
    if (tdo)
        for (uint32_t i = 0; i < (n + 7) / 8; i++) tdo[i] = (uint8_t)(r[i / 4] >> (8 * (i % 4)));
}

void dory_jtag_dr_scan(uint32_t len, const uint32_t *tdi, uint32_t *tdo, uint32_t half)
{
    static const uint32_t zero = 0;
    const uint32_t last = len - 1;
    const uint32_t last_tdi = (tdi[last / 32] >> (last % 32)) & 1;
    uint32_t t = 0;
    begin(half);
    shift(1, true, &zero, NULL);                 /* Select-DR */
    shift(2, false, &zero, NULL);                /* Capture, Shift */
    if (last) shift(last, false, tdi, tdo);      /* all but the last bit */
    shift(1, true, &last_tdi, &t);               /* the last bit, to Exit1 */
    if (last % 32 == 0) tdo[last / 32] = 0;
    tdo[last / 32] |= (t & 1) << (last % 32);
    shift(1, true, &zero, NULL);                 /* Update */
    shift(1, false, &zero, NULL);                /* Run-Test/Idle */
    end(false);
}

/* ---- DAP_Transfer over JTAG on the PIO (the F429 session's G6809: the bit-banged JTAG_DP.c path ran 2.3-3.4x
 * slower than SWD). The scans are in jtag_scan.h, written against one shift primitive so the host test
 * (firmware/test/jtag_scan_test.c) runs them against a model TAP chain. Inside a batch (DAP.c opens one around
 * DAP_Transfer, DAP_TransferBlock, DAP_JTAG_IDCode and DAP_JTAG_WriteAbort) the PIO stays set up; outside one,
 * each call opens and closes its own. */


static bool take(uint32_t half)
{
    if (batch) return false;
    dory_jtag_batch_begin(half);
    js_tdi = batch_tdi;
    return true;
}

static void give(bool own)
{
    batch_tdi = js_tdi;
    if (own) dory_jtag_batch_end();
}

void dory_jtag_ir(uint32_t ir, uint32_t before, uint32_t len, uint32_t after, uint32_t half)
{
    const bool own = take(half);
    js_ir(ir, before, len, after);
    give(own);
}

uint8_t dory_jtag_transfer(uint32_t request, uint32_t *data, uint32_t index, uint32_t count, uint32_t half)
{
    const bool own = take(half);
    const uint8_t ack = js_transfer(request, data, index, count);
    give(own);
    return ack;
}

void dory_jtag_idle(uint32_t n, uint32_t half)
{
    if (!n) return;
    const bool own = take(half);
    js_run(n, false, true);
    give(own);
}

uint32_t dory_jtag_read_idcode(uint32_t index, uint32_t half)
{
    const bool own = take(half);
    const uint32_t v = js_read_idcode(index);
    give(own);
    return v;
}

void dory_jtag_write_abort(uint32_t data, uint32_t index, uint32_t count, uint32_t half)
{
    const bool own = take(half);
    js_write_abort(data, index, count);
    give(own);
}

#endif /* PROBE_JTAG */
