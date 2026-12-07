/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * Host test for src/jtag_ms.h: random DAP_JTAG_Sequence commands, packed into the TX words the PIO takes, then
 * the words decoded as the PIO would (W bits a TCK, TMS at bit ti and TDI at bit di) and checked against the
 * sequences bit by bit; and the response built from a TDO stream checked against JTAG_Sequence's own layout.
 * Several pin layouts, TMS below TDI and above.
 *
 *     cc -O1 -Wall -Wextra -o jtag_ms_test firmware/test/jtag_ms_test.c && ./jtag_ms_test
 */

#include <stdio.h>
#include <stdlib.h>

#include "../src/jtag_ms.h"

static uint32_t rng = 12345;
static uint32_t rnd(void)
{
    rng = rng * 1103515245u + 12345u;
    return rng >> 8;
}

static int fails;
#define CHECK(c, ...) do { if (!(c)) { fails++; printf("FAIL %s:%d ", __FILE__, __LINE__); printf(__VA_ARGS__); printf("\n"); } } while (0)

/* the TDO the model target gives at TCK j */
static bool tdo_at(uint32_t j) { return ((j * 2654435761u) >> 13) & 1u; }

static void one(uint32_t w, uint32_t ti, uint32_t di)
{
    static uint8_t req[4096];
    static ms_cmd c;
    static uint32_t tdo[MS_MAX_BITS / 32 + 1];
    static uint8_t resp[4096], want[4096];
    for (int round = 0; round < 300; round++) {
        /* a command: 1-60 sequences of 1-64 TCKs, some captured */
        uint32_t ns = 1 + rnd() % 60, at = 0;
        req[at++] = (uint8_t)ns;
        for (uint32_t i = 0; i < ns; i++) {
            uint32_t n = 1 + rnd() % 64;
            req[at++] = (uint8_t)((n % 64) | (rnd() & 1 ? 0x40 : 0) | (rnd() % 3 == 0 ? 0x80 : 0));
            for (uint32_t b = 0; b < (n + 7) / 8; b++) req[at++] = (uint8_t)rnd();
        }
        CHECK(ms_parse(req, &c), "parse");
        CHECK(c.req_bytes == at, "req_bytes %u, want %u", c.req_bytes, at);

        /* the PIO's view of the TX words */
        ms_feed f = ms_feed_of(&c, w, ti, di);
        uint32_t words = (c.bits + f.per - 1) / f.per, j = 0, si = 0, sk = 0;
        for (uint32_t k = 0; k < words; k++) {
            uint32_t v = ms_next_word(&f);
            for (uint32_t b = 0; b < f.per && j < c.bits; b++, j++) {
                uint32_t field = (v >> (b * w)) & (w == 32 ? 0xFFFFFFFFu : (1u << w) - 1);
                bool tms = (field >> ti) & 1, tdi = (field >> di) & 1;
                const ms_seq *s = &c.s[si];
                CHECK(tms == s->tms, "w %u bit %u: tms", w, j);
                CHECK(tdi == (((s->tdi[sk >> 3] >> (sk & 7)) & 1) != 0), "w %u bit %u: tdi", w, j);
                CHECK((field & ~((1u << ti) | (1u << di))) == 0, "w %u bit %u: stray bits %x", w, j, field);
                if (++sk == s->n) { sk = 0; si++; }
            }
        }
        CHECK(j == c.bits && f.i == c.ns, "w %u: %u of %u bits", w, j, c.bits);

        /* ms_pack (a byte at a time for W <= 4) gives the same words */
        static uint32_t packed[MS_MAX_BITS + 1];
        ms_feed g = ms_feed_of(&c, w, ti, di);
        uint32_t np = ms_pack(&c, w, ti, di, packed);
        CHECK(np == words, "w %u: ms_pack wrote %u words, want %u", w, np, words);
        for (uint32_t k = 0; k < words && k < np; k++) {
            uint32_t v = ms_next_word(&g);
            CHECK(packed[k] == v, "w %u word %u: %08x, want %08x", w, k, packed[k], v);
        }

        /* the response: the model TDO stream, against JTAG_Sequence's layout */
        /* stale words past the end, as the firmware's buffer has from earlier commands */
        for (uint32_t b = 0; b < sizeof tdo / 4; b++) tdo[b] = rnd();
        for (uint32_t b = 0; b < (c.bits + 31) / 32; b++) tdo[b] = 0;
        for (uint32_t b = 0; b < c.bits; b++) if (tdo_at(b)) tdo[b >> 5] |= 1u << (b & 31);
        ms_response(&c, tdo, resp);
        uint32_t r = 0, base = 0;
        for (uint32_t i = 0; i < c.ns; i++) {
            if (c.s[i].tdo) {
                uint32_t nb = (c.s[i].n + 7) / 8;
                memset(want + r, 0, nb);
                for (uint32_t k = 0; k < c.s[i].n; k++) if (tdo_at(base + k)) want[r + k / 8] |= (uint8_t)(1u << (k % 8));
                r += nb;
            }
            base += c.s[i].n;
        }
        CHECK(r == c.resp_bytes, "resp_bytes %u, want %u", c.resp_bytes, r);
        CHECK(memcmp(resp, want, r) == 0, "w %u: response differs", w);

        bool ltdi, ltms;
        ms_last(&c, &ltdi, &ltms);
        const ms_seq *s = &c.s[c.ns - 1];
        CHECK(ltms == s->tms && ltdi == (((s->tdi[(s->n - 1) / 8] >> ((s->n - 1) % 8)) & 1) != 0), "last levels");
    }
}

int main(void)
{
    one(4, 0, 3);   /* the Pico 2 map: TMS GP3, TDI GP6 */
    one(4, 3, 0);   /* TDI below TMS */
    one(2, 0, 1);
    one(3, 2, 0);   /* 10 TCKs a word, two bits of it unused */
    one(9, 0, 8);
    one(32, 31, 0); /* one TCK a word */
    /* a command too long for one stream is refused, and the caller falls back */
    static uint8_t big[1 + 255 * 9];
    static ms_cmd c;
    big[0] = 255;
    for (int i = 0; i < 255; i++) big[1 + 9 * i] = 0;  /* 64 TCKs each: 16320 */
    CHECK(!ms_parse(big, &c), "a 16320-bit command parsed");
    if (fails) {
        printf("%d failed\n", fails);
        return 1;
    }
    printf("jtag_ms: all passed\n");
    return 0;
}
