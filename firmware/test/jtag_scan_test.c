/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * Host test for src/jtag_scan.h (the firmware's DAP_Transfer-over-JTAG scans): the same code, with its shift
 * primitive driving a model JTAG chain here instead of the PIO. The chain holds plain TAPs (IDCODE, BYPASS) and
 * an Arm JTAG-DP (IR 4: ABORT 0x8, DPACC 0xA, APACC 0xB, IDCODE 0xE, BYPASS 0xF; 35-bit DPACC with the ACK in
 * the low three bits and a posted read result). Device 0 is the one nearest TDO, as CMSIS-DAP counts them.
 *
 *     cc -O1 -Wall -Wextra -o jtag_scan_test firmware/test/jtag_scan_test.c && ./jtag_scan_test
 */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <stdbool.h>

enum st { TLR, IDLE, SELDR, CAPDR, SHDR, EX1DR, PAUDR, EX2DR, UPDR, SELIR, CAPIR, SHIR, EX1IR, PAUIR, EX2IR, UPIR };

static enum st next(enum st s, bool tms)
{
    static const enum st t[16][2] = {
        [TLR] = {IDLE, TLR}, [IDLE] = {IDLE, SELDR}, [SELDR] = {CAPDR, SELIR}, [CAPDR] = {SHDR, EX1DR},
        [SHDR] = {SHDR, EX1DR}, [EX1DR] = {PAUDR, UPDR}, [PAUDR] = {PAUDR, EX2DR}, [EX2DR] = {SHDR, UPDR},
        [UPDR] = {IDLE, SELDR}, [SELIR] = {CAPIR, TLR}, [CAPIR] = {SHIR, EX1IR}, [SHIR] = {SHIR, EX1IR},
        [EX1IR] = {PAUIR, UPIR}, [PAUIR] = {PAUIR, EX2IR}, [EX2IR] = {SHIR, UPIR}, [UPIR] = {IDLE, SELDR},
    };
    return t[s][tms];
}

typedef struct {
    int ir_len;
    uint32_t idcode, idcode_op, ir;
    bool dp;            /* an Arm JTAG-DP */
    uint64_t sr;        /* the shift register */
    int sr_len;
    /* DP state */
    uint32_t regs[4];   /* DP registers at A[3:2] (0x0, 0x4, 0x8, 0xC): writes land here, reads come from here */
    uint32_t ap[4];
    uint32_t result;    /* the posted read result, shifted out by the next DPACC/APACC scan */
    uint32_t abort;
    int wait;           /* answer WAIT this many more times */
    uint64_t captured;
} tap_t;

#define MAXD 4
static tap_t dev[MAXD];
static int ndev;
static enum st state = TLR;
static long tcks;

static void reset_dev(void)
{
    for (int k = 0; k < ndev; k++) dev[k].ir = dev[k].idcode_op;
}

static void capture_dr(tap_t *d)
{
    uint32_t op = d->ir;
    if (op == d->idcode_op) { d->sr = d->idcode; d->sr_len = 32; return; }
    if (d->dp && (op == 0xA || op == 0xB || op == 0x8)) {
        uint32_t ack = d->wait > 0 ? 0x1 : 0x2;  /* WAIT 0b001, OK/FAULT 0b010 */
        d->sr = ack | ((uint64_t)d->result << 3);
        d->captured = d->sr;
        d->sr_len = 35;
        return;
    }
    d->sr = 0; d->sr_len = 1;                     /* BYPASS */
}

static void update_dr(tap_t *d)
{
    if (!d->dp) return;
    uint32_t op = d->ir;
    if (op != 0xA && op != 0xB && op != 0x8) return;
    if (d->wait > 0) { d->wait--; return; }      /* the WAIT answer: nothing done */
    uint32_t rnw = d->sr & 1, a = (d->sr >> 1) & 3, data = (uint32_t)(d->sr >> 3);
    if (op == 0x8) { d->abort = data; return; }
    uint32_t *bank = op == 0xA ? d->regs : d->ap;
    if (rnw) d->result = bank[a];
    else bank[a] = data;
}

/* one TCK: TDO as TCK rises (what was at the end of the chain), then the edge */
static bool tck(bool tms, bool tdi)
{
    tcks++;
    bool tdo = true;
    if (state == SHDR || state == SHIR) {
        tdo = dev[0].sr & 1;
        for (int k = 0; k < ndev; k++) {
            bool in = k == ndev - 1 ? tdi : (dev[k + 1].sr & 1);
            tap_t *d = &dev[k];
            d->sr = (d->sr >> 1) | ((uint64_t)in << (d->sr_len - 1));
        }
    }
    enum st n = next(state, tms);
    for (int k = 0; k < ndev; k++) {
        tap_t *d = &dev[k];
        if (n == CAPIR) { d->sr = 1; d->sr_len = d->ir_len; }
        if (n == CAPDR) capture_dr(d);
        if (n == UPIR) d->ir = (uint32_t)(d->sr & ((1u << d->ir_len) - 1));
        if (n == UPDR) update_dr(d);
    }
    if (n == TLR) reset_dev();
    state = n;
    return tdo;
}

static void model_shift(uint32_t n, bool tms, const uint32_t *tdi, uint32_t *tdo)
{
    uint32_t r = 0;
    if (n < 1 || n > 32) { printf("FAIL: a shift of %u bits\n", n); exit(1); }
    for (uint32_t k = 0; k < n; k++)
        if (tck(tms, (*tdi >> k) & 1)) r |= 1u << k;
    if (tdo) *tdo = r;
}

#define JS_SHIFT model_shift
#include "../src/jtag_scan.h"

static int fails;
#define CHECK(c, ...) do { if (!(c)) { printf("FAIL %s:%d: ", __FILE__, __LINE__); printf(__VA_ARGS__); printf("\n"); fails++; } } while (0)

static void to_idle(void)
{
    js_run(6, true, true);
    js_run(1, false, true);
}

/* the DP at `index` in a chain of `ndev`: run every scan the firmware runs */
static void exercise(int dpi)
{
    uint32_t before = 0, after = 0;
    for (int k = 0; k < ndev; k++) {
        if (k < dpi) before += dev[k].ir_len;
        if (k > dpi) after += dev[k].ir_len;
    }
    const uint32_t count = ndev, len = 4;
    tap_t *dp = &dev[dpi];
    to_idle();
    CHECK(state == IDLE, "not in Idle after the reset");

    js_ir(0xE, before, len, after);
    CHECK(state == IDLE && dp->ir == 0xE, "IR IDCODE: state %d, ir %#x", state, dp->ir);
    for (int k = 0; k < ndev; k++)
        if (k != dpi) CHECK(dev[k].ir == (1u << dev[k].ir_len) - 1, "device %d not in BYPASS (ir %#x)", k, dev[k].ir);
    uint32_t id = js_read_idcode(dpi);
    CHECK(id == dp->idcode, "IDCODE %#010x, want %#010x", id, dp->idcode);

    /* DPACC: write SELECT (A 0x8), read it twice (posted: the second read has it) */
    js_ir(0xA, before, len, after);
    uint32_t v = 0x12345678, got = 0;
    uint8_t ack = js_transfer(0x08 /* A3, write, DP */, &v, dpi, count);
    CHECK(ack == JS_TRANSFER_OK, "write ack %u", ack);
    CHECK(dp->regs[2] == 0x12345678, "SELECT %#x", dp->regs[2]);
    ack = js_transfer(0x0A /* A3, read */, &got, dpi, count);
    CHECK(ack == JS_TRANSFER_OK, "read ack %u", ack);
    ack = js_transfer(0x0A, &got, dpi, count);
    CHECK(ack == JS_TRANSFER_OK && got == 0x12345678, "read back %#x (ack %u)", got, ack);
    /* a write of a value with bit 31 set and one with 0 (the last bit's TMS) */
    v = 0x80000001;
    js_transfer(0x04 /* A2, write */, &v, dpi, count);
    CHECK(dp->regs[1] == 0x80000001, "CTRL/STAT %#x", dp->regs[1]);
    /* APACC */
    js_ir(0xB, before, len, after);
    v = 0xCAFEF00D;
    js_transfer(0x0D & ~2u /* AP, A3 A2, write */, &v, dpi, count);
    CHECK(dp->ap[3] == 0xCAFEF00D, "AP DRW %#x", dp->ap[3]);
    /* WAIT: the ack, nothing done, TAP back in Idle */
    dp->wait = 1;
    v = 0x11111111;
    ack = js_transfer(0x04, &v, dpi, count);
    CHECK(ack == 2 /* DAP_TRANSFER_WAIT */ && dp->regs[1] == 0x80000001 && state == IDLE, "WAIT: ack %u, state %d", ack, state);
    ack = js_transfer(0x04 | 0, &v, dpi, count);
    CHECK(ack == JS_TRANSFER_OK, "after WAIT ack %u", ack);
    /* ABORT */
    js_ir(0x8, before, len, after);
    js_write_abort(0x1E, dpi, count);
    CHECK(dp->abort == 0x1E, "ABORT %#x", dp->abort);
    CHECK(state == IDLE && js_tdi, "left in Idle with TDI high");

    /* the TCKs of a transfer: as ARM's JTAG_Transfer, 1 + 2 + index + 3 + 32 + bypass after + 2 */
    js_ir(0xA, before, len, after);
    long t0 = tcks;
    js_transfer(0x0A, &got, dpi, count);
    long want = 1 + 2 + dpi + 3 + 32 + (count - dpi - 1) + 2;
    CHECK(tcks - t0 == want, "a transfer took %ld TCKs, ARM's takes %ld", tcks - t0, want);
    t0 = tcks;
    js_ir(0xA, before, len, after);
    CHECK(tcks - t0 == 4 + (long)(before + len + after) + 2, "an IR scan took %ld TCKs", tcks - t0);
}

int main(void)
{
    /* the F429's chain: the DP nearest TDO, the boundary-scan TAP after it */
    ndev = 2;
    dev[0] = (tap_t){.ir_len = 4, .idcode = 0x4BA00477, .idcode_op = 0xE, .dp = true};
    dev[1] = (tap_t){.ir_len = 5, .idcode = 0x06419041, .idcode_op = 0x1};
    exercise(0);
    printf("DP at index 0 of 2: %s\n", fails ? "failures" : "ok");
    /* the other way round, and three devices with the DP in the middle */
    int f0 = fails;
    dev[0] = (tap_t){.ir_len = 5, .idcode = 0x06419041, .idcode_op = 0x1};
    dev[1] = (tap_t){.ir_len = 4, .idcode = 0x4BA00477, .idcode_op = 0xE, .dp = true};
    state = TLR;
    exercise(1);
    printf("DP at index 1 of 2: %s\n", fails > f0 ? "failures" : "ok");
    f0 = fails;
    ndev = 3;
    dev[0] = (tap_t){.ir_len = 5, .idcode = 0x06419041, .idcode_op = 0x1};
    dev[1] = (tap_t){.ir_len = 4, .idcode = 0x4BA00477, .idcode_op = 0xE, .dp = true};
    dev[2] = (tap_t){.ir_len = 3, .idcode = 0x1234567F, .idcode_op = 0x2};
    state = TLR;
    exercise(1);
    printf("DP at index 1 of 3: %s\n", fails > f0 ? "failures" : "ok");
    f0 = fails;
    ndev = 1;
    dev[0] = (tap_t){.ir_len = 4, .idcode = 0x4BA00477, .idcode_op = 0xE, .dp = true};
    state = TLR;
    exercise(0);
    printf("DP alone: %s\n", fails > f0 ? "failures" : "ok");
    printf("%s (%ld TCKs)\n", fails ? "FAILED" : "all passed", tcks);
    return fails != 0;
}
