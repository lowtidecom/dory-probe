/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 */

/*
 * Dory: ARM's JTAG_IR, JTAG_Transfer, JTAG_ReadIDCode and JTAG_WriteAbort (CMSIS_DAP JTAG_DP.c), scan for scan
 * and TCK for TCK, as runs of one shift primitive: JS_SHIFT(n, tms, tdi, tdo), 1-32 TCKs with TMS held, TDI from
 * *tdi LSB first, TDO into *tdo (NULL: not kept). The firmware's primitive is the PIO shift (jtag_pio.c); the
 * host test (firmware/test/jtag_scan_test.c) gives a model TAP chain. TDI is held where ARM's code holds it:
 * js_tdi is the level it was left at.
 *
 * ACK: JTAG shifts ACK[0] first. ARM's code builds its ack as (first << 1) | second | (third << 2), so the JTAG
 * OK/FAULT pattern 0b010 comes out as DAP_TRANSFER_OK (1) and WAIT 0b001 as DAP_TRANSFER_WAIT (2); this does
 * the same.
 */

#ifndef JTAG_SCAN_H_
#define JTAG_SCAN_H_

#include <stdbool.h>
#include <stdint.h>

#define JS_TRANSFER_RnW 0x02u
#define JS_TRANSFER_OK  0x01u

static bool js_tdi = true;

/* n TCKs with TMS held and TDI at one level */
static void js_run(uint32_t n, bool tms, bool tdi)
{
    while (n) {
        uint32_t k = n > 32 ? 32 : n, w = tdi ? 0xFFFFFFFFu : 0;
        JS_SHIFT(k, tms, &w, NULL);
        n -= k;
    }
    js_tdi = tdi;
}

/* 1-32 TCKs with TMS held, TDI from `tdi` LSB first; TDO back the same way */
static uint32_t js_bits(uint32_t n, bool tms, uint32_t tdi)
{
    uint32_t w = tdi, r = 0;
    JS_SHIFT(n, tms, &w, &r);
    js_tdi = (tdi >> (n - 1)) & 1;
    return n == 32 ? r : r & ((1u << n) - 1);
}

/* JTAG_IR: Run-Test/Idle to Run-Test/Idle, TDI high after */
static void js_ir(uint32_t ir, uint32_t before, uint32_t len, uint32_t after)
{
    js_run(2, true, js_tdi);                 /* Select-DR, Select-IR */
    js_run(2, false, js_tdi);                /* Capture-IR, Shift-IR */
    js_run(before, false, true);             /* bypass before (TDI 1) */
    if (after) {
        js_bits(len, false, ir);             /* the IR bits */
        js_run(after - 1, false, true);      /* bypass after */
        js_run(1, true, true);               /* bypass and Exit1-IR */
    } else {
        if (len > 1) js_bits(len - 1, false, ir);
        js_bits(1, true, ir >> (len - 1));   /* the last IR bit and Exit1-IR */
    }
    js_run(1, true, js_tdi);                 /* Update-IR */
    js_run(1, false, js_tdi);                /* Idle */
    js_tdi = true;
}

/* JTAG_Transfer up to and including the Run-Test/Idle TCK (the caller takes the timestamp and runs the idle
 * cycles, as ARM's code does after it); returns the ack */
static uint8_t js_transfer(uint32_t request, uint32_t *data, uint32_t index, uint32_t count)
{
    js_run(1, true, js_tdi);                 /* Select-DR */
    js_run(2, false, js_tdi);                /* Capture-DR, Shift-DR */
    js_run(index, false, js_tdi);            /* bypass before */
    const uint32_t r = js_bits(3, false, (request >> 1) & 7);   /* RnW, A2, A3 in; ACK out */
    const uint32_t ack = ((r & 1) << 1) | ((r >> 1) & 1) | (r & 4);
    if (ack != JS_TRANSFER_OK) {
        js_run(1, true, js_tdi);             /* Exit1-DR */
    } else {
        const uint32_t after = count - index - 1;
        if (request & JS_TRANSFER_RnW) {
            /* ARM's read doesn't drive TDI: it stays at A3 */
            const uint32_t fill = (request >> 3) & 1 ? 0xFFFFFFFFu : 0;
            uint32_t v;
            if (after) {
                v = js_bits(32, false, fill);
                js_run(after - 1, false, fill & 1);
                js_run(1, true, fill & 1);
            } else {
                v = js_bits(31, false, fill);
                v |= js_bits(1, true, fill) << 31;
            }
            if (data) *data = v;
        } else {
            const uint32_t v = *data;
            if (after) {
                js_bits(32, false, v);
                js_run(after - 1, false, v >> 31);
                js_run(1, true, v >> 31);
            } else {
                js_bits(31, false, v);
                js_bits(1, true, v >> 31);
            }
        }
    }
    js_run(1, true, js_tdi);                 /* Update-DR */
    js_run(1, false, js_tdi);                /* Idle */
    js_tdi = true;
    return (uint8_t)ack;
}

/* JTAG_ReadIDCode: the selected device's DR (IDCODE loaded), 32 bits, no bypass after */
static uint32_t js_read_idcode(uint32_t index)
{
    js_run(1, true, js_tdi);
    js_run(2, false, js_tdi);
    js_run(index, false, js_tdi);
    const uint32_t fill = js_tdi ? 0xFFFFFFFFu : 0;
    uint32_t v = js_bits(31, false, fill);
    v |= js_bits(1, true, fill) << 31;       /* D31 and Exit1-DR */
    js_run(1, true, js_tdi);                 /* Update-DR */
    js_run(1, false, js_tdi);                /* Idle */
    return v;
}

/* JTAG_WriteAbort: RnW 0, A 0, the data, Update; TDI high after */
static void js_write_abort(uint32_t data, uint32_t index, uint32_t count)
{
    js_run(1, true, js_tdi);
    js_run(2, false, js_tdi);
    js_run(index, false, js_tdi);
    js_bits(3, false, 0);
    const uint32_t after = count - index - 1;
    if (after) {
        js_bits(32, false, data);
        js_run(after - 1, false, data >> 31);
        js_run(1, true, data >> 31);
    } else {
        js_bits(31, false, data);
        js_bits(1, true, data >> 31);
    }
    js_run(1, true, js_tdi);                 /* Update-DR */
    js_run(1, false, js_tdi);                /* Idle */
    js_tdi = true;
}

#endif /* JTAG_SCAN_H_ */
