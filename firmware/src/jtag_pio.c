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
#define MS_FN static inline __attribute__((always_inline))
#include "jtag_ms.h"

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

/* ---- a whole DAP_JTAG_Sequence command, TMS on the PIO (src/jtag_ms.h) */

static int ms_w = -1;            /* the W the loaded copy has, -1: none */
static uint ms_offset;
static uint16_t ms_insn[8];
static pio_program_t ms_prog;
static ms_cmd ms_c;
static uint32_t ms_tdo[MS_MAX_BITS / 32 + 1];
#define MS_TX_WORDS 512u
static uint32_t ms_tx[MS_TX_WORDS];

/* jtag_seq with its `out pins, 1` made `out pins, w`: the same cycle, W pins a TCK */
static bool ms_load(uint32_t w)
{
    if (ms_w == (int)w) return true;
    if (ms_w >= 0) {
        pio_remove_program(JPIO, &ms_prog, ms_offset);
        ms_w = -1;
    }
    if (jtag_seq_program.length > 8) return false;
    memcpy(ms_insn, jtag_seq_program.instructions, jtag_seq_program.length * sizeof(uint16_t));
    /* instruction 2 is the OUT to PINS (OUT: 011, destination 000 in bits 7:5, the bit count in 4:0) */
    const uint16_t o = ms_insn[2];
    if ((o >> 13) != 3 || ((o >> 5) & 7) != 0) return false;
    ms_insn[2] = (uint16_t)((o & ~0x1Fu) | (w & 0x1Fu));
    ms_prog = jtag_seq_program;
    ms_prog.instructions = ms_insn;
    if (!pio_can_add_program(JPIO, &ms_prog)) return false;
    ms_offset = pio_add_program(JPIO, &ms_prog);
    ms_w = (int)w;
    return true;
}

uint32_t __not_in_flash_func(dory_jtag_sequences)(const uint8_t *request, uint8_t *response, uint32_t half)
{
    const uint tck = PROBE_PIN_SWCLK, tms = PROBE_PIN_SWDIO, tdi = PROBE_PIN_TDI, tdo = PROBE_PIN_TDO;
    if (batch || tms == tdi) return 0;
    const uint base = tms < tdi ? tms : tdi, w = (tms < tdi ? tdi - tms : tms - tdi) + 1;
    if (w > 32 || (tck >= base && tck < base + w)) return 0;
    if (!ms_parse(request, &ms_c)) return 0;
    if ((ms_c.bits + 32 / w - 1) / (32 / w) > MS_TX_WORDS) return 0;
    if (sm < 0) {
        sm = pio_claim_unused_sm(JPIO, true);
        offset = pio_add_program(JPIO, &jtag_seq_program);
    }
    if (!ms_load(w)) return 0;

    /* the TX words first, a TDI byte at a time (PL11: built a bit at a time as the FIFO drained, the CPU was the
     * limit at 6 MHz) */
    const uint32_t words = ms_pack(&ms_c, w, tms - base, tdi - base, ms_tx);
    const uint32_t per = 32 / w;

    /* jtag_seq_program_init, with the OUT group TMS..TDI and the pull threshold a whole number of TCKs */
    pio_sm_config c = jtag_seq_program_get_default_config(ms_offset);
    sm_config_set_sideset_pins(&c, tck);
    sm_config_set_out_pins(&c, base, w);
    sm_config_set_in_pins(&c, tdo);
    sm_config_set_out_shift(&c, true, true, per * w);
    sm_config_set_in_shift(&c, true, true, 32);
    pio_sm_init(JPIO, sm, ms_offset, &c);
    uint32_t div = (half + 2) / 2;
    if (div < 1) div = 1;
    pio_sm_set_clkdiv_int_frac(JPIO, sm, div > 65535 ? 65535 : div, 0);
    if (div <= 4) hw_set_bits(&JPIO->input_sync_bypass, 1u << tdo);
    else hw_clear_bits(&JPIO->input_sync_bypass, 1u << tdo);
    const uint32_t mask = (1u << tck) | (1u << tdi) | (1u << tms);
    pio_sm_set_pins_with_mask(JPIO, sm, (1u << tck) | (gpio_get(tdi) ? 1u << tdi : 0) | (gpio_get(tms) ? 1u << tms : 0), mask);
    pio_sm_set_pindirs_with_mask(JPIO, sm, mask, mask);
    gpio_set_function(tck, GPIO_FUNC_PIO1);
    gpio_set_function(tdi, GPIO_FUNC_PIO1);
    gpio_set_function(tms, GPIO_FUNC_PIO1);
    pio_sm_set_enabled(JPIO, sm, true);

    const uint32_t n = ms_c.bits, tdo_words = (n + 31) / 32, pushes = n / 32 + 1;
    pio_sm_put_blocking(JPIO, sm, n - 1);
    uint32_t put = 0, got = 0;
    while (got < pushes) {
        if (put < words && !pio_sm_is_tx_fifo_full(JPIO, sm)) {
            pio_sm_put(JPIO, sm, ms_tx[put]);
            put++;
        }
        if (!pio_sm_is_rx_fifo_empty(JPIO, sm)) {
            uint32_t v = pio_sm_get(JPIO, sm);
            if (got < tdo_words) ms_tdo[got] = v;
            got++;
        }
    }
    if (n % 32) ms_tdo[n / 32] >>= 32 - n % 32;

    /* back to SIO at the levels the stream left */
    bool last_tdi, last_tms;
    ms_last(&ms_c, &last_tdi, &last_tms);
    if (last_tdi) sio_hw->gpio_set = 1u << tdi;
    else sio_hw->gpio_clr = 1u << tdi;
    if (last_tms) sio_hw->gpio_set = 1u << tms;
    else sio_hw->gpio_clr = 1u << tms;
    sio_hw->gpio_set = 1u << tck;
    gpio_set_function(tck, GPIO_FUNC_SIO);
    gpio_set_function(tdi, GPIO_FUNC_SIO);
    gpio_set_function(tms, GPIO_FUNC_SIO);
    pio_sm_set_enabled(JPIO, sm, false);
    js_tdi = last_tdi;

    ms_response(&ms_c, ms_tdo, response);
    return (ms_c.req_bytes << 16) | (1u + ms_c.resp_bytes);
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
