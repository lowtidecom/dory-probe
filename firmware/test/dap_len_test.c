/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * Host test for src/dap_len.h (G6787): requests the probe must run, and the oversize ones it must refuse, with the
 * rest of an oversize transfer dropped unanswered.
 *
 *     cc -O1 -Wall -Wextra -o dap_len_test firmware/test/dap_len_test.c && ./dap_len_test
 */

#include <stdio.h>
#include <string.h>
#include "../src/dap_len.h"

static int fails;
#define CHECK(c, ...) do { if (!(c)) { printf("FAIL %s:%d: ", __FILE__, __LINE__); printf(__VA_ARGS__); printf("\n"); fails++; } } while (0)

static uint8_t buf[1024];
static uint32_t len;

static void start(uint8_t id) { len = 0; buf[len++] = id; }
static void u8(uint8_t v) { buf[len++] = v; }
static void u32(uint32_t v) { for (int k = 0; k < 4; k++) buf[len++] = (uint8_t)(v >> (8 * k)); }

/* one DAP_Transfer of `w` writes then `r` reads, as the host's Dap::transfer builds it */
static void transfer(int w, int r)
{
    start(0x05); u8(0); u8((uint8_t)(w + r));
    for (int k = 0; k < w; k++) { u8(0x05); u32(0x11111111u * (uint32_t)k); }   /* AP write */
    for (int k = 0; k < r; k++) u8(0x0F);                                       /* AP read */
}

static enum dap_packet one(const uint8_t *p, uint32_t n)
{
    bool drop = false;
    return dap_packet_check(&drop, p, n, 64);
}

int main(void)
{
    /* requests that must run, each exactly as long as it needs */
    transfer(1, 1);
    CHECK(dap_request_len(buf, len) == len && one(buf, len) == DAP_PACKET_RUN, "transfer 1w 1r: needs %u of %u", dap_request_len(buf, len), len);
    transfer(12, 1);
    CHECK(len == 64 && dap_request_len(buf, len) == 64 && one(buf, len) == DAP_PACKET_RUN, "a 64-byte transfer: %u", len);
    /* a read with a match value carries 4 bytes, a match-mask write too */
    start(0x05); u8(0); u8(2); u8(0x12 | 0x02); u32(0x1); u8(0x20); u32(0xFF);
    CHECK(dap_request_len(buf, len) == len, "match value and mask: %u of %u", dap_request_len(buf, len), len);
    start(0x06); u8(0); u8(11); u8(0); u8(0x0D);                                  /* block write of 11 */
    for (int k = 0; k < 11; k++) u32((uint32_t)k);
    CHECK(dap_request_len(buf, len) == len && one(buf, len) == DAP_PACKET_RUN, "block write of 11");
    start(0x06); u8(0); u8(255); u8(0); u8(0x0F);                                /* block read of 255 */
    CHECK(dap_request_len(buf, len) == 5 && one(buf, len) == DAP_PACKET_RUN, "block read");
    start(0x14); u8(2); u8(0); for (int k = 0; k < 8; k++) u8(0x55); u8(0x41); u8(0xFF);
    CHECK(dap_request_len(buf, len) == len && one(buf, len) == DAP_PACKET_RUN, "JTAG sequence 64 + 1: %u of %u", dap_request_len(buf, len), len);
    start(0x12); u8(0); for (int k = 0; k < 32; k++) u8(0xFF);
    CHECK(dap_request_len(buf, len) == 34, "SWJ sequence of 256");
    start(0x12); u8(51); for (int k = 0; k < 7; k++) u8(0xFF);
    CHECK(dap_request_len(buf, len) == 9, "SWJ sequence of 51");
    start(0x1D); u8(2); u8(0x08); u8(0xA5); u8(0x80 | 0x20);
    CHECK(dap_request_len(buf, len) == len, "SWD sequence out 8, in 32: %u of %u", dap_request_len(buf, len), len);
    start(0x7F); u8(2); u8(0x05); u8(0); u8(1); u8(0x02); u8(0x05); u8(0); u8(1); u8(0x0F);
    CHECK(dap_request_len(buf, len) == len && one(buf, len) == DAP_PACKET_RUN, "ExecuteCommands of two transfers");
    start(0x7F); u8(2); u8(0x11); u32(1000000); u8(0x05); u8(0); u8(1); u8(0x0F);
    CHECK(one(buf, len) == DAP_PACKET_RUN, "ExecuteCommands with a command not sized: run");
    start(0x00); u8(0xF0);
    CHECK(one(buf, len) == DAP_PACKET_RUN, "DAP_Info");
    start(0x11); u32(4000000);
    CHECK(one(buf, len) == DAP_PACKET_RUN, "SWJ_Clock");

    /* this morning's request: a DP write and 16 (AP write, AP read) pairs, 104 bytes, sent as 64 + 40 */
    start(0x05); u8(0); u8(33); u8(0x08); u32(0);
    for (int k = 0; k < 16; k++) { u8(0x05); u32((uint32_t)k); u8(0x0F); }
    CHECK(len == 104 && dap_request_len(buf, len) == 104, "the 104-byte transfer is %u", len);
    bool drop = false;
    enum dap_packet a = dap_packet_check(&drop, buf, 64, 64);
    enum dap_packet b = dap_packet_check(&drop, buf + 64, 40, 64);
    transfer(1, 1);
    enum dap_packet c = dap_packet_check(&drop, buf, len, 64);
    CHECK(a == DAP_PACKET_REFUSE && b == DAP_PACKET_DROP && c == DAP_PACKET_RUN, "64 + 40 then a good one: %d %d %d", a, b, c);
    /* 128 bytes: two full packets and the empty one that ends the transfer, all one refused request */
    start(0x06); u8(0); u8(31); u8(0); u8(0x0D); for (int k = 0; k < 31; k++) u32((uint32_t)k);
    drop = false;
    a = dap_packet_check(&drop, buf, 64, 64);
    b = dap_packet_check(&drop, buf + 64, 64, 64);
    c = dap_packet_check(&drop, buf + 128, 1, 64);
    transfer(1, 0);
    enum dap_packet d = dap_packet_check(&drop, buf, len, 64);
    CHECK(len > 0 && a == DAP_PACKET_REFUSE && b == DAP_PACKET_DROP && c == DAP_PACKET_DROP && d == DAP_PACKET_RUN, "64 + 64 + 1: %d %d %d %d", a, b, c, d);
    /* a short request whose counts claim more than it holds: refused, and nothing after it dropped */
    transfer(3, 0);
    drop = false;
    a = dap_packet_check(&drop, buf, len - 2, 64);
    CHECK(a == DAP_PACKET_REFUSE && !drop, "a truncated short request");

    printf("%s\n", fails ? "FAILED" : "all passed");
    return fails != 0;
}
