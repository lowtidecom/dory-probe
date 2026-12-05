/* SPDX-License-Identifier: Apache-2.0
 *
 * Dory as a logic analyser (dulse-design docs/153): one PIO state machine on pio2 (the RP2350's third PIO, which
 * nothing else in Dory uses) runs `in pins, N` once a sample, autopush at 32 bits, and a DMA channel moves the
 * words into RAM. Neither the CPU nor the engine is in the sample path, so a busy-waiting script can't make a
 * sample late. Only reads pins: a pin keeps whatever function it has (UART RX, SWDIO, ...), as a PIO reads every
 * GPIO's input whatever drives it. A pin with its pad still isolated (the RP2350's reset state, a free pin) gets
 * its input turned on and the isolation off, and nothing else: no pull, no function, no output.
 *
 * Ops on Dory's interface (dory_engine.c's framing):
 *   0x13 LAARM base u8, count u8 (1, 2, 4, 8, 16 or 32 pins from base), div_int u16, div_frac u8 (clk_sys / div is
 *        the sample rate), words u32, trig u8 (0 now, 1 pin low, 2 pin high, 3 when the next script starts, 4 at
 *        the engine's LASTART op), trig_pin u8, pre u32 (words kept from before a pin trigger: the buffer is a
 *        ring until the trigger, then `words - pre` more are taken; 0 for none)
 *        -> 0x13 status u8 (0 armed, 1 not on this chip, 2 bad arguments, 3 pio2 is taken - the FI trigger
 *           holds it, src/dory_trig.c), max_words u32
 *   0x14 LASTAT -> 0x14 state u8 (0 idle, 1 armed, 2 running, 3 done, 4 stopping), words u32 (taken so far, or in
 *        the capture once done), t_start_us u32 (the probe's clock when sampling started; 0 for a pin trigger),
 *        clk_sys u32, flags u8 (1: the FIFO overflowed, samples were lost; 2: a ring capture went round at least
 *        once), first u32 (the word the capture starts at, in the buffer: a ring capture's oldest), trig u32 (a
 *        ring capture's trigger, in words from its start; ~0 if none), base u8, count u8, div u32 (clk_sys / rate,
 *        16.8 fixed point), trig u8, trig_pin u8: the last LAARM's
 *   0x15 LAREAD off u32 (words), n u16 (words, at most 1024) -> 0x15 off u32, then the words
 *   0x16 LASTOP -> 0x16 (the state machine and DMA stopped; what was taken stays readable)
 *   0x17 LAMARKS -> 0x17 n u8, then n x (tag u8, words u32 (taken when the mark ran), t_us u32)
 * Engine ops (dory_engine.c): 0x10 LASTART starts a capture armed with trig 4, 0x11 LAMARK tag u8 notes the time
 * and the capture's word count in a side log of 64.
 * Sample k of a capture is bits [k*count, k*count + count) of the buffer, read from `first` (round the end for a
 * ring) as a little-endian bit stream, the lowest of those bits being pin `base`.
 */
#include <string.h>
#include "pico/stdlib.h"
#include "hardware/pio.h"
#include "hardware/dma.h"
#include "hardware/clocks.h"
#include "hardware/timer.h"
#include "hardware/irq.h"
#include "dory_la.h"
#include "dory_trig.h"

/* 288 KB. The image used to be copied whole to RAM, and at 64 K words the FI trigger's code put .heap past the
 * end of RAM, so this went to 63 K. Since 2026-12-04 code runs from flash and only the hot paths are in RAM
 * (DORY-NEXT.md, "Code in flash, hot paths in RAM"), which freed 41 KB once the FreeRTOS kernel went back in
 * (reads were 20% slower without it). 72 K words leaves 7.5 KB spare on a Pico 2, so the next hot function
 * fits without taking from here. New code that isn't hot belongs in flash and costs this nothing. The spare
 * moves in 4 KB steps, as autobaud.c's 4 KB-aligned DMA buffer is the first thing in .bss. */
#define LA_WORDS (72 * 1024)
#define LA_MARKS 64

#if PICO_RP2350
#include "hardware/structs/pads_bank0.h"

static uint32_t la_buf[LA_WORDS];
static int la_sm = -1, la_tsm = -1, la_dma = -1, la_ctl = -1, la_stp = -1, la_alarm = -1;
static uint la_off, la_toff;
static volatile uint8_t la_state;    /* 0 idle, 1 armed, 2 running, 3 done, 4 stopping (a ring after its trigger) */
static volatile uint8_t la_trig, la_stall;
static volatile uint32_t la_words, la_t0, la_first, la_tword, la_passes, la_pre;
static uint32_t la_bufaddr, la_rate_div256, la_smbit;
static uint8_t la_base, la_count, la_tpin;
static uint16_t la_prog[2], la_tprog[3];
static struct pio_program la_program = {.instructions = la_prog, .length = 2, .origin = -1};
static struct pio_program la_tprogram = {.instructions = la_tprog, .length = 3, .origin = -1};
static uint8_t la_out[8 + LA_MARKS * 9];
static struct { uint8_t tag; uint32_t words, us; } la_marks[LA_MARKS];
static volatile uint32_t la_nmarks;

static inline uint32_t rd32(const uint8_t *p) { return p[0] | (p[1] << 8) | (p[2] << 16) | ((uint32_t)p[3] << 24); }
static inline void wr32(uint8_t *p, uint32_t v) { p[0] = v; p[1] = v >> 8; p[2] = v >> 16; p[3] = v >> 24; }

static bool stalled(void)
{
    return la_sm >= 0 && (pio2->fdebug & (1u << (PIO_FDEBUG_RXSTALL_LSB + la_sm)));
}

/* Where the data channel writes next, in words from the buffer's start */
static uint32_t write_pos(void)
{
    return (dma_channel_hw_addr(la_dma)->write_addr - la_bufaddr) / 4;
}

/* Words taken so far: a ring's passes times its length plus where it is */
static uint32_t taken(void)
{
    if (la_dma < 0) return la_words;
    if (la_ctl >= 0) return la_passes * la_words + write_pos() % la_words;
    return la_words - dma_channel_hw_addr(la_dma)->transfer_count;
}

static void drop_handler(uint num)
{
    irq_set_enabled(num, false);
    irq_handler_t h = irq_get_exclusive_handler(num);
    if (h) irq_remove_handler(num, h);
}

bool dory_la_holds_pio(void) { return la_sm >= 0; }

static void la_halt(void)
{
    if (la_alarm >= 0) {
        hardware_alarm_cancel(la_alarm);
        hardware_alarm_set_callback(la_alarm, NULL);
        hardware_alarm_unclaim(la_alarm);
        la_alarm = -1;
    }
    if (la_tsm >= 0) {
        pio_sm_set_enabled(pio2, la_tsm, false);
        pio_set_irq0_source_enabled(pio2, pis_interrupt0, false);
        drop_handler(PIO2_IRQ_0);
        pio_interrupt_clear(pio2, 0);
        pio_remove_program(pio2, &la_tprogram, la_toff);
        pio_sm_unclaim(pio2, la_tsm);
        la_tsm = -1;
    }
    uint32_t left = 0;
    if (la_sm >= 0) {
        if (stalled()) la_stall = 1;
        pio_sm_set_enabled(pio2, la_sm, false);
        /* what the FIFO still holds goes to RAM before the count is read (an abort leaves it unreadable) */
        for (uint32_t t = time_us_32(); la_dma >= 0 && !pio_sm_is_rx_fifo_empty(pio2, la_sm) && time_us_32() - t < 100;)
            tight_loop_contents();
        if (la_dma >= 0 && la_ctl < 0) left = dma_channel_hw_addr(la_dma)->transfer_count;
        pio_remove_program(pio2, &la_program, la_off);
        pio_sm_unclaim(pio2, la_sm);
        la_sm = -1;
    }
    if (la_ctl >= 0) {
        /* the ring: the data channel no longer chains to the one that sends it round, then both stop */
        uint32_t pos = write_pos() % la_words;
        hw_write_masked(&dma_hw->ch[la_dma].al1_ctrl, (uint32_t)la_dma << DMA_CH0_CTRL_TRIG_CHAIN_TO_LSB, DMA_CH0_CTRL_TRIG_CHAIN_TO_BITS);
        dma_channel_set_irq1_enabled(la_dma, false);
        drop_handler(DMA_IRQ_1);
        dma_channel_abort(la_ctl);
        dma_channel_abort(la_dma);
        dma_channel_acknowledge_irq1(la_dma);
        dma_channel_unclaim(la_ctl);
        la_ctl = -1;
        bool round = la_passes > 0;
        /* the capture: the last la_words words, oldest first, if it went round; else what was written */
        if (round) {
            la_first = pos;
            if (la_tword != ~0u) la_tword = (la_tword + la_words - pos) % la_words;
        } else {
            la_first = 0;
            la_words = pos;
        }
        dma_channel_unclaim(la_dma);
        la_dma = -1;
        return;
    }
    if (la_dma >= 0) {
        if (la_stp >= 0) {
            hw_write_masked(&dma_hw->ch[la_dma].al1_ctrl, (uint32_t)la_dma << DMA_CH0_CTRL_TRIG_CHAIN_TO_LSB, DMA_CH0_CTRL_TRIG_CHAIN_TO_BITS);
            dma_channel_abort(la_stp);
            dma_channel_unclaim(la_stp);
            la_stp = -1;
        }
        dma_channel_abort(la_dma);
        la_words = la_words - left;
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
    if (la_state == 1 && la_trig == 3) la_go();
}

void dory_la_start_op(void)
{
    if (la_state == 1 && la_trig == 4) la_go();
}

void dory_la_mark(uint8_t tag)
{
    uint32_t k = la_nmarks;
    if (k >= LA_MARKS) return;
    la_marks[k].tag = tag;
    la_marks[k].us = time_us_32();
    la_marks[k].words = (la_state == 2 || la_state == 4) ? taken() : 0;
    la_nmarks = k + 1;
}

/* the ring went round once more */
static void la_dma_isr(void)
{
    dma_channel_acknowledge_irq1(la_dma);
    la_passes++;
}

/* a ring capture's stop: the state machine stops here, the FIFO drains, and LASTAT finishes it */
static void la_stop_alarm(uint alarm)
{
    (void)alarm;
    if (la_sm >= 0) {
        if (stalled()) la_stall = 1;
        pio_sm_set_enabled(pio2, la_sm, false);
    }
}

/* the trigger state machine saw its level: note where the ring was, and stop `words - pre` words later */
static void la_trig_isr(void)
{
    pio_interrupt_clear(pio2, 0);
    if (la_state != 2 || la_tword != ~0u) return;
    uint32_t pos = write_pos() % la_words + pio_sm_get_rx_fifo_level(pio2, la_sm);
    la_tword = pos % la_words;
    la_state = 4;
    /* a word is 32 / count samples, a sample div / clk_sys s */
    uint32_t post = la_words - la_pre;
    uint64_t us = (uint64_t)post * (32u / la_count) * la_rate_div256 * 1000000u / 256u / clock_get_hz(clk_sys);
    us = us > 20 ? us - 10 : 10; /* a little early rather than late: late overwrites the oldest samples */
    hardware_alarm_set_target(la_alarm, delayed_by_us(get_absolute_time(), us));
}

/* the pads in [base, base+count) still isolated get their input on, nothing else (the Pico 2's own pins left) */
static void inputs_on(uint8_t base, uint8_t count)
{
    for (uint32_t g = base; g < (uint32_t)base + count && g < 30; g++) {
        if (g == 23 || g == 24 || g == 25 || g == 29) continue;
        uint32_t pad = pads_bank0_hw->io[g];
        if (pad & PADS_BANK0_GPIO0_ISO_BITS) {
            hw_clear_bits(&pads_bank0_hw->io[g], PADS_BANK0_GPIO0_PUE_BITS | PADS_BANK0_GPIO0_PDE_BITS);
            hw_set_bits(&pads_bank0_hw->io[g], PADS_BANK0_GPIO0_IE_BITS);
            hw_clear_bits(&pads_bank0_hw->io[g], PADS_BANK0_GPIO0_ISO_BITS);
        }
    }
}

static uint8_t la_arm(const uint8_t *f, uint32_t n)
{
    if (n < 16) return 2;
    uint8_t base = f[1], count = f[2], trig = f[10], tpin = f[11];
    uint16_t div_int = (uint16_t)(f[3] | (f[4] << 8));
    uint8_t div_frac = f[5];
    uint32_t words = rd32(f + 6), pre = rd32(f + 12);
    if (!(count == 1 || count == 2 || count == 4 || count == 8 || count == 16 || count == 32)) return 2;
    if (base + count > 32 || words == 0 || words > LA_WORDS || div_int == 0 || trig > 4) return 2;
    if ((trig == 1 || trig == 2) && tpin >= 30) return 2;
    if (pre && (!(trig == 1 || trig == 2) || pre >= words)) return 2;
    la_halt();
    la_state = 0;
    la_stall = 0;
    la_nmarks = 0;
    la_passes = 0;
    la_first = 0;
    la_tword = ~0u;
    la_pre = pre;
    la_trig = trig;
    la_rate_div256 = (uint32_t)div_int * 256 + div_frac;
    la_base = base;
    la_count = count;
    la_tpin = tpin;
    la_bufaddr = (uint32_t)la_buf;
    inputs_on(base, count);
    if (trig == 1 || trig == 2) inputs_on(tpin, 1);
    /* a pin trigger without pre: the capture state machine waits on the pin itself, so it's exact to a sample */
    la_prog[0] = ((trig == 1 || trig == 2) && !pre) ? pio_encode_wait_gpio(trig == 2, tpin) : pio_encode_nop();
    la_prog[1] = pio_encode_in(pio_pins, count & 31); /* 32 is encoded as 0 */
    /* the trigger's programs live in pio2 as well and there is not room for both: say which it is, rather
     * than calling it bad arguments (the trigger refuses the other way round with its own status 1) */
    if (dory_trig_holds_pio()) return 3; /* the trigger is in pio2: the two interfere, so one at a time */
    if (!pio_can_add_program(pio2, &la_program)) return 3;
    la_off = pio_add_program(pio2, &la_program);
    la_sm = pio_claim_unused_sm(pio2, false);
    la_dma = dma_claim_unused_channel(false);
    if (la_sm < 0) { la_halt(); return 3; }
    if (la_dma < 0) { la_halt(); return 2; }

    pio_sm_config c = pio_get_default_sm_config();
    sm_config_set_in_pins(&c, base);
    sm_config_set_in_shift(&c, true, true, 32); /* shift right: the first sample ends up in the low bits */
    sm_config_set_fifo_join(&c, PIO_FIFO_JOIN_RX);
    sm_config_set_clkdiv_int_frac8(&c, div_int, div_frac);
    sm_config_set_wrap(&c, la_off + 1, la_off + 1);
    pio_sm_init(pio2, la_sm, la_off, &c);
    pio2->fdebug = 1u << (PIO_FDEBUG_RXSTALL_LSB + la_sm);

    memset(la_buf, 0, words * 4);
    la_words = words;
    dma_channel_config d = dma_channel_get_default_config(la_dma);
    channel_config_set_transfer_data_size(&d, DMA_SIZE_32);
    channel_config_set_read_increment(&d, false);
    channel_config_set_write_increment(&d, true);
    channel_config_set_dreq(&d, pio_get_dreq(pio2, la_sm, false));
    if (pre) {
        /* the ring: at the end of each pass a second channel puts the write address back, which starts the next */
        la_ctl = dma_claim_unused_channel(false);
        la_tsm = pio_claim_unused_sm(pio2, false);
        la_alarm = hardware_alarm_claim_unused(false);
        la_tprog[0] = pio_encode_wait_gpio(trig == 2, tpin);
        la_tprog[1] = pio_encode_irq_set(false, 0);
        la_tprog[2] = 0; /* jmp to itself, filled in below */
        bool no_pio_room = la_tsm < 0 || !pio_can_add_program(pio2, &la_tprogram);
        if (la_ctl < 0 || la_tsm < 0 || la_alarm < 0 || !pio_can_add_program(pio2, &la_tprogram)) {
            /* nothing of the ring set up yet: give back what was claimed, then the rest as usual */
            if (la_ctl >= 0) dma_channel_unclaim(la_ctl);
            if (la_tsm >= 0) pio_sm_unclaim(pio2, la_tsm);
            if (la_alarm >= 0) hardware_alarm_unclaim(la_alarm);
            la_ctl = la_tsm = la_alarm = -1;
            la_halt();
            return no_pio_room ? 3 : 2;
        }
        la_toff = pio_add_program(pio2, &la_tprogram);
        pio2->instr_mem[la_toff + 2] = pio_encode_jmp(la_toff + 2);
        pio_sm_config t = pio_get_default_sm_config();
        sm_config_set_clkdiv_int_frac8(&t, div_int, div_frac);
        sm_config_set_wrap(&t, la_toff, la_toff + 2);
        pio_sm_init(pio2, la_tsm, la_toff, &t);
        hardware_alarm_set_callback(la_alarm, la_stop_alarm);
        pio_interrupt_clear(pio2, 0);
        irq_set_exclusive_handler(PIO2_IRQ_0, la_trig_isr);
        pio_set_irq0_source_enabled(pio2, pis_interrupt0, true);
        irq_set_enabled(PIO2_IRQ_0, true);
        irq_set_exclusive_handler(DMA_IRQ_1, la_dma_isr);
        dma_channel_set_irq1_enabled(la_dma, true);
        irq_set_enabled(DMA_IRQ_1, true);

        channel_config_set_chain_to(&d, la_ctl);
        dma_channel_config k = dma_channel_get_default_config(la_ctl);
        channel_config_set_transfer_data_size(&k, DMA_SIZE_32);
        channel_config_set_read_increment(&k, false);
        channel_config_set_write_increment(&k, false);
        dma_channel_configure(la_ctl, &k, &dma_hw->ch[la_dma].al2_write_addr_trig, &la_bufaddr, 1, false);
    }
    if (!pre) {
        /* a straight capture: as the last word lands, a second channel clears the state machine's enable bit, so
         * it doesn't go on sampling into a FIFO nobody empties (which would set RXSTALL: lost samples that weren't) */
        la_stp = dma_claim_unused_channel(false);
        if (la_stp < 0) { la_halt(); return 2; }
        la_smbit = 1u << la_sm;
        dma_channel_config k = dma_channel_get_default_config(la_stp);
        channel_config_set_transfer_data_size(&k, DMA_SIZE_32);
        channel_config_set_read_increment(&k, false);
        channel_config_set_write_increment(&k, false);
        dma_channel_configure(la_stp, &k, hw_clear_alias(&pio2->ctrl), &la_smbit, 1, false);
        channel_config_set_chain_to(&d, la_stp);
    }
    dma_channel_configure(la_dma, &d, la_buf, &pio2->rxf[la_sm], words, true);

    la_state = 1;
    la_t0 = 0;
    if (trig == 0) la_go();
    else if (trig == 1 || trig == 2) {
        if (pre) {
            /* sampling into the ring at once; both state machines start on the same clock */
            pio_enable_sm_mask_in_sync(pio2, (1u << la_sm) | (1u << la_tsm));
            la_t0 = time_us_32();
        } else pio_sm_set_enabled(pio2, la_sm, true); /* the PIO waits on the pin itself */
        la_state = 2;
    }
    return 0;
}

/* The state now, finishing a capture that's done: a straight one when its DMA has finished, a ring when its
 * state machine was stopped and the FIFO has drained */
static void la_poll(void)
{
    if (la_dma < 0) return;
    if (la_ctl < 0) {
        if (la_state == 2 && dma_channel_hw_addr(la_dma)->transfer_count == 0) {
            la_halt();
            la_state = 3;
        }
        return;
    }
    if (la_state == 4 && la_sm >= 0 && !(pio2->ctrl & (1u << la_sm)) && pio_sm_is_rx_fifo_empty(pio2, la_sm)) {
        busy_wait_us_32(2); /* the last word's DMA */
        la_halt();
        la_state = 3;
    }
}

uint32_t dory_la_op(const uint8_t *f, uint32_t n, uint8_t *out, const uint8_t **body, uint32_t *bn)
{
    *bn = 0;
    *body = la_out;
    switch (f[0]) {
    case 0x13:
        out[0] = 0x13;
        out[1] = la_arm(f, n);
        wr32(out + 2, LA_WORDS);
        return 6;
    case 0x14: {
        la_poll();
        out[0] = 0x14;
        la_out[0] = la_state;
        wr32(la_out + 1, la_state == 3 || la_state == 0 ? la_words : taken());
        wr32(la_out + 5, la_t0);
        wr32(la_out + 9, clock_get_hz(clk_sys));
        la_out[13] = (la_stall || stalled() ? 1 : 0) | (la_passes > 0 ? 2 : 0);
        wr32(la_out + 14, la_first);
        wr32(la_out + 18, la_state == 3 ? la_tword : ~0u);
        la_out[22] = la_base;
        la_out[23] = la_count;
        wr32(la_out + 24, la_rate_div256);
        la_out[28] = la_trig;
        la_out[29] = la_tpin;
        *bn = 30;
        return 1;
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
        if (la_state == 1 || la_state == 2 || la_state == 4) { la_halt(); la_state = 3; }
        out[0] = 0x16;
        return 1;
    case 0x17: {
        uint32_t m = la_nmarks;
        out[0] = 0x17;
        la_out[0] = m;
        for (uint32_t i = 0; i < m; i++) {
            la_out[1 + i * 9] = la_marks[i].tag;
            wr32(la_out + 2 + i * 9, la_marks[i].words);
            wr32(la_out + 6 + i * 9, la_marks[i].us);
        }
        *bn = 1 + m * 9;
        return 1;
    }
    }
    return 0;
}
#else
bool dory_la_holds_pio(void) { return false; }
void dory_la_script_started(void) {}
void dory_la_start_op(void) {}
void dory_la_mark(uint8_t tag) { (void)tag; }
uint32_t dory_la_op(const uint8_t *f, uint32_t n, uint8_t *out, const uint8_t **body, uint32_t *bn)
{
    static const uint8_t zero[30];
    (void)n;
    *bn = 0;
    *body = zero;
    out[0] = f[0];
    if (f[0] == 0x13) { out[1] = 1; out[2] = out[3] = out[4] = out[5] = 0; return 6; }
    if (f[0] == 0x14) { *bn = 30; return 1; }
    if (f[0] == 0x15) { memset(out + 1, 0, 4); return 5; }
    if (f[0] == 0x17) { *bn = 1; return 1; }
    return 1;
}
#endif
