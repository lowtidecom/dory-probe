/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 */

/*
 * Dory: one DAP_JTAG_Sequence command as one PIO stream, TMS and TDI shifted together (G8477's list, item 2).
 * G8472 measured ~2.8 us a sequence: with TMS on SIO, every run of equal TMS is its own trip through the PIO
 * (the count in, the last push out, TMS changed, the next count). Here TMS is an OUT pin too: the OUT group spans
 * TMS..TDI (or TDI..TMS), W pins, and each TCK takes W bits from the TX FIFO, so the whole command is one count
 * and the FIFOs never stop. The pins between TMS and TDI are written by OUT but only reach a pad whose function
 * is PIO1, and Dory's (GP4/5 on the Pico 2 map) are the UART's.
 *
 * Pure C: the parse, the TX words and the response, so firmware/test/jtag_ms_test.c can check it against the
 * one-sequence-at-a-time semantics on the host.
 */

#ifndef JTAG_MS_H_
#define JTAG_MS_H_

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

/* bits a command may hold here (the engine's commands are well under this) */
#define MS_MAX_BITS 8192u
#define MS_MAX_SEQS 255u

typedef struct {
    uint8_t n;          /* TCKs, 1-64 */
    bool tms, tdo;
    const uint8_t *tdi; /* ceil(n / 8) bytes, LSB first */
} ms_seq;

typedef struct {
    ms_seq s[MS_MAX_SEQS];
    uint32_t ns, bits, req_bytes, resp_bytes;
} ms_cmd;

/* The command's body (after the ID byte: the count, then each sequence's info and TDI bytes). False if it holds
 * more than MS_MAX_BITS. req_bytes counts the count byte too, resp_bytes the TDO bytes (not the status byte). */
static inline bool ms_parse(const uint8_t *req, ms_cmd *c)
{
    c->ns = *req++;
    c->bits = 0;
    c->req_bytes = 1;
    c->resp_bytes = 0;
    for (uint32_t i = 0; i < c->ns; i++) {
        const uint8_t info = *req++;
        uint32_t n = info & 0x3Fu;
        if (n == 0) n = 64;
        const uint32_t b = (n + 7) / 8;
        c->s[i] = (ms_seq){(uint8_t)n, (info & 0x40u) != 0, (info & 0x80u) != 0, req};
        req += b;
        c->req_bytes += 1 + b;
        if (c->s[i].tdo) c->resp_bytes += b;
        c->bits += n;
    }
    return c->bits >= 1 && c->bits <= MS_MAX_BITS;
}

/* The TX words: `per` TCKs a word, each W = `w` bits wide, TMS at bit `ti` of it and TDI at bit `di` */
typedef struct {
    const ms_cmd *c;
    uint32_t i, k;      /* the sequence, the bit in it */
    uint32_t per, w, ti, di;
} ms_feed;

static inline ms_feed ms_feed_of(const ms_cmd *c, uint32_t w, uint32_t ti, uint32_t di)
{
    return (ms_feed){c, 0, 0, 32 / w, w, ti, di};
}

static inline uint32_t ms_next_word(ms_feed *f)
{
    uint32_t v = 0;
    for (uint32_t b = 0; b < f->per && f->i < f->c->ns; b++) {
        const ms_seq *s = &f->c->s[f->i];
        const uint32_t tdi = (s->tdi[f->k >> 3] >> (f->k & 7)) & 1u;
        v |= ((uint32_t)s->tms << f->ti | tdi << f->di) << (b * f->w);
        if (++f->k == s->n) {
            f->k = 0;
            f->i++;
        }
    }
    return v;
}

/* The last TDI and TMS the command leaves on the pins */
static inline void ms_last(const ms_cmd *c, bool *tdi, bool *tms)
{
    const ms_seq *s = &c->s[c->ns - 1];
    *tdi = (s->tdi[(s->n - 1) >> 3] >> ((s->n - 1) & 7)) & 1u;
    *tms = s->tms;
}

/* The response's TDO bytes from the TDO stream (bit j of the command at tdo[j / 32] bit j % 32), as
 * JTAG_Sequence fills them: each captured sequence's bits from bit 0 of its first byte, the rest of the last byte 0 */
static inline void ms_response(const ms_cmd *c, const uint32_t *tdo, uint8_t *resp)
{
    uint32_t j = 0;
    for (uint32_t i = 0; i < c->ns; i++) {
        const ms_seq *s = &c->s[i];
        if (s->tdo) {
            const uint32_t b = (s->n + 7u) / 8u;
            memset(resp, 0, b);
            for (uint32_t k = 0; k < s->n; k++)
                if ((tdo[(j + k) >> 5] >> ((j + k) & 31)) & 1u) resp[k >> 3] |= (uint8_t)(1u << (k & 7));
            resp += b;
        }
        j += s->n;
    }
}

#endif
