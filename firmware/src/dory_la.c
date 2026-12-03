/* SPDX-License-Identifier: Apache-2.0
 *
 * Dory as a logic analyser, the docs/153 spike: one PIO state machine on pio2 (the RP2350's third PIO, which
 * nothing else in Dory uses) runs `in pins, N` once a sample, autopush at 32 bits, and a DMA channel moves the
 * words into RAM. Neither the CPU nor the engine is in the sample path, so a busy-waiting script can't make a
 * sample late. Only reads pins: a pin keeps whatever function it has (UART RX, SWDIO, ...), as a PIO reads every
 * GPIO's input whatever drives it.
 *
 * Ops on Dory's interface (dory_engine.c's framing):
 *   0x13 LAARM base u8, count u8 (1, 2, 4, 8, 16 or 32 pins from base), div_int u16, div_frac u8 (clk_sys / div is
 *        the sample rate), words u32, trig u8 (0 now, 1 pin low, 2 pin high, 3 when the next script starts),
 *        trig_pin u8   -> 0x13 status u8 (0 armed, 1 not on this chip, 2 bad arguments), max_words u32
 *   0x14 LASTAT  -> 0x14 state u8 (0 idle, 1 armed, 2 running, 3 done), words u32 (done so far), t_start_us u32
 *        (the probe's clock when sampling started; 0 for a pin trigger, which the probe doesn't see), clk_sys u32
 *   0x15 LAREAD off u32 (words), n u16 (words, at most 1024) -> 0x15 off u32, then the words
 *   0x16 LASTOP  -> 0x16 (the state machine and DMA stopped; what was taken stays readable)
 * Sample k of a capture is bits [k*count, k*count + count) of the buffer read as a little-endian bit stream, the
 * lowest of those bits being pin `base`.
 */
#include <string.h>
#include "pico/stdlib.h"
#include "hardware/pio.h"
#include "hardware/dma.h"
#include "hardware/clocks.h"
#include "dory_la.h"

#define LA_WORDS (48 * 1024) /* 192 KB */

#if PICO_RP2350
static uint32_t la_buf[LA_WORDS];
static int la_sm = -1, la_dma = -1;
static uint la_off;
static volatile uint8_t la_state;    /* 0 idle, 1 armed, 2 running, 3 done */
static volatile uint32_t la_words, la_t0;
static uint16_t la_prog[2];
static struct pio_program la_program = {.instructions = la_prog, .length = 2, .origin = -1};

static inline uint32_t rd32(const uint8_t *p) { return p[0] | (p[1] << 8) | (p[2] << 16) | ((uint32_t)p[3] << 24); }
static inline void wr32(uint8_t *p, uint32_t v) { p[0] = v; p[1] = v >> 8; p[2] = v >> 16; p[3] = v >> 24; }

static void la_halt(void)
{
    if (la_sm >= 0) {
        pio_sm_set_enabled(pio2, la_sm, false);
        pio_remove_program(pio2, &la_program, la_off);
        pio_sm_unclaim(pio2, la_sm);
        la_sm = -1;
    }
    if (la_dma >= 0) {
        dma_channel_abort(la_dma);
        la_words = la_words - dma_channel_hw_addr(la_dma)->transfer_count;
        dma_channel_unclaim(la_dma);
        la_dma = -1;
    }
}

static void la_go(void)
{
    la_t0 = time_us_32();
    pio_sm_set_enabled(pio2, la_sm, true);
    la_state = 2;
}

void dory_la_script_started(void)
{
    if (la_state == 1 && la_sm >= 0 && !(pio2->ctrl & (1u << la_sm)) && la_t0 == 1) la_go();
}

static uint8_t la_arm(const uint8_t *f, uint32_t n)
{
    if (n < 12) return 2;
    uint8_t base = f[1], count = f[2], trig = f[10], tpin = f[11];
    uint16_t div_int = (uint16_t)(f[3] | (f[4] << 8));
    uint8_t div_frac = f[5];
    uint32_t words = rd32(f + 6);
    if (!(count == 1 || count == 2 || count == 4 || count == 8 || count == 16 || count == 32)) return 2;
    if (base + count > 32 || words == 0 || words > LA_WORDS || div_int == 0 || trig > 3 || (trig && trig < 3 && tpin >= 30))
        return 2;
    la_halt();
    la_state = 0;
    la_prog[0] = (trig == 1 || trig == 2) ? pio_encode_wait_gpio(trig == 2, tpin) : pio_encode_nop();
    la_prog[1] = pio_encode_in(pio_pins, count & 31); /* 32 is encoded as 0 */
    if (!pio_can_add_program(pio2, &la_program)) return 2;
    la_off = pio_add_program(pio2, &la_program);
    la_sm = pio_claim_unused_sm(pio2, false);
    la_dma = dma_claim_unused_channel(false);
    if (la_sm < 0 || la_dma < 0) { la_halt(); return 2; }

    pio_sm_config c = pio_get_default_sm_config();
    sm_config_set_in_pins(&c, base);
    sm_config_set_in_shift(&c, true, true, 32); /* shift right: the first sample ends up in the low bits */
    sm_config_set_fifo_join(&c, PIO_FIFO_JOIN_RX);
    sm_config_set_clkdiv_int_frac8(&c, div_int, div_frac);
    sm_config_set_wrap(&c, la_off + 1, la_off + 1);
    pio_sm_init(pio2, la_sm, la_off, &c);

    dma_channel_config d = dma_channel_get_default_config(la_dma);
    channel_config_set_transfer_data_size(&d, DMA_SIZE_32);
    channel_config_set_read_increment(&d, false);
    channel_config_set_write_increment(&d, true);
    channel_config_set_dreq(&d, pio_get_dreq(pio2, la_sm, false));
    memset(la_buf, 0, words * 4);
    la_words = words;
    dma_channel_configure(la_dma, &d, la_buf, &pio2->rxf[la_sm], words, true);

    la_state = 1;
    la_t0 = 0;
    if (trig == 3) la_t0 = 1; /* marker: waiting for a script */
    else if (trig == 0) la_go();
    else { pio_sm_set_enabled(pio2, la_sm, true); la_state = 2; } /* the PIO waits on the pin itself */
    return 0;
}

static uint32_t la_done(void)
{
    if (la_dma < 0) return la_words;
    uint32_t left = dma_channel_hw_addr(la_dma)->transfer_count;
    if (left == 0 && la_state == 2) {
        la_halt();
        la_state = 3;
        return la_words;
    }
    return la_words - left;
}

uint32_t dory_la_op(const uint8_t *f, uint32_t n, uint8_t *out, const uint8_t **body, uint32_t *bn)
{
    *bn = 0;
    switch (f[0]) {
    case 0x13:
        out[0] = 0x13;
        out[1] = la_arm(f, n);
        wr32(out + 2, LA_WORDS);
        return 6;
    case 0x14: {
        uint32_t w = la_done();
        out[0] = 0x14;
        out[1] = la_state;
        wr32(out + 2, w);
        wr32(out + 6, la_t0 == 1 ? 0 : la_t0);
        wr32(out + 10, clock_get_hz(clk_sys));
        return 14;
    }
    case 0x15: {
        if (n < 7) return 0;
        uint32_t off = rd32(f + 1), k = (uint32_t)(f[5] | (f[6] << 8));
        if (k > 1024) k = 1024;
        if (off > LA_WORDS) off = LA_WORDS;
        if (off + k > LA_WORDS) k = LA_WORDS - off;
        out[0] = 0x15;
        wr32(out + 1, off);
        *body = (const uint8_t *)(la_buf + off);
        *bn = k * 4;
        return 5;
    }
    case 0x16:
        if (la_state == 2 || la_state == 1) { la_halt(); la_state = 3; }
        out[0] = 0x16;
        return 1;
    }
    return 0;
}
#else
void dory_la_script_started(void) {}
uint32_t dory_la_op(const uint8_t *f, uint32_t n, uint8_t *out, const uint8_t **body, uint32_t *bn)
{
    (void)n;
    *bn = 0;
    out[0] = f[0];
    if (f[0] == 0x13) { out[1] = 1; out[2] = out[3] = out[4] = out[5] = 0; return 6; }
    if (f[0] == 0x14) { memset(out + 1, 0, 13); return 14; }
    if (f[0] == 0x15) { memset(out + 1, 0, 4); return 5; }
    return 1;
}
#endif
