/*
 * The MIT License (MIT)
 *
 * Copyright (c) 2021 Raspberry Pi (Trading) Ltd.
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in
 * all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
 * THE SOFTWARE.
 *
 */

#ifndef PROBE_H_
#define PROBE_H_

#if defined(PROBE_IO_RAW) || defined(PROBE_IO_SWDI)
#include "probe.pio.h"
#endif

#if defined(PROBE_IO_OEN)
#include "probe_oen.pio.h"
#endif

void probe_set_swclk_freq(uint freq_khz);

// Bit counts in the range 1..256
void probe_write_bits(uint bit_count, uint32_t data_byte);
uint32_t probe_read_bits(uint bit_count);
void probe_hiz_clocks(uint bit_count);

void probe_read_mode(void);
void probe_write_mode(void);

/* Dory (G6796): the SWD state machine's stalls, kept for the USB task's vendor request (main.c) */
struct probe_diag {
    uint32_t stalls;      /* waits that ran out: the state machine was reset */
    uint32_t kicks;       /* waits ended by probe_kick (the host's unstick request) */
    uint32_t last_where;  /* 1 TX full, 2 RX empty, 3 waiting for idle; 0x100: a kick */
    uint32_t last[16];    /* probe_snapshot() at the last one */
    uint32_t trail[8];    /* the last eight wire calls before it, oldest first (probe_trace) */
    uint32_t off_calls;   /* wire calls made with the engine off (dropped, G6796) */
};
extern struct probe_diag probe_diag;
extern volatile bool probe_kick;
/* The last eight wire calls: (function << 8) | its first byte | (data << 16); function 1 SWJ_Sequence (count),
 * 2 SWD_Sequence (info), 3 SWD_Transfer (request, ACK in bits 31:24 once it's back) */
extern uint32_t probe_trail[8];
extern uint32_t probe_trail_n;
/* A new wire call also drops a kick that came while nothing was stuck (it was meant for a wait, not a later one) */
static inline void probe_trace(uint32_t v) { probe_trail[probe_trail_n++ & 7] = v; probe_kick = false; }
static inline void probe_trace_ack(uint8_t ack) { probe_trail[(probe_trail_n - 1) & 7] |= (uint32_t)ack << 24; }
void probe_snapshot(uint32_t *w);
void probe_sm_reset(void);
bool probe_initted(void);

/* Wait until the SWD state machine has run everything queued and stalled on the next command, so the wire is
 * quiet: what the FI trigger arms against (src/dory_trig.c) */
void probe_drain(void);

void probe_init(void);
void probe_deinit(void);
void probe_assert_reset(bool state);
int probe_reset_level(void);

#endif
