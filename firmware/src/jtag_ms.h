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

/* The firmware (jtag_pio.c) defines MS_FN to force these inline into its RAM function: left out of line they ran
 * from flash through the XIP cache, 55 us a PC FIFO pass for the parse and the packing (diagnostic build, G8478) */
#ifndef MS_FN
#define MS_FN static inline
#endif

/* bits a command may hold here (the engine's commands are well under this) */
#define MS_MAX_BITS 4096u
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
MS_FN bool ms_parse(const uint8_t *req, ms_cmd *c)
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

MS_FN ms_feed ms_feed_of(const ms_cmd *c, uint32_t w, uint32_t ti, uint32_t di)
{
    return (ms_feed){c, 0, 0, 32 / w, w, ti, di};
}

MS_FN uint32_t ms_next_word(ms_feed *f)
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

/* The TX words one at a time, a TDI byte at a time where W <= 4 (a spread table puts its 8 bits at stride W, and TMS
 * is one mask a sequence), else a bit at a time through ms_next_word. The firmware calls ms_pack_word as the TX FIFO
 * drains, so the packing overlaps the stream (PL11b packed them all first: ~40 us of a 160 us command at 6 MHz,
 * PL11c; PL11a packed a bit at a time as it drained, ~66 CPU cycles a TCK, slower than the PIO at 6 MHz) */
typedef struct {
    ms_feed f;          /* W > 4 */
    uint64_t acc;
    uint32_t nacc, i, k, wb, tmsrep;
    const uint32_t *spread;
} ms_packer;

MS_FN void ms_packer_init(ms_packer *p, const ms_cmd *c, uint32_t w, uint32_t ti, uint32_t di)
{
    static uint32_t spread[256], spread_key = 0xFFFFFFFFu, tmsrep;
    p->f = ms_feed_of(c, w, ti, di);
    p->acc = 0;
    p->nacc = p->i = p->k = 0;
    p->wb = p->f.per * w; /* the bits of a word that are TCKs: 32, or 30 when W is 3 */
    p->spread = spread;
    if (w > 4) return;
    const uint32_t key = w << 8 | ti << 4 | di;
    if (spread_key != key) {
        tmsrep = 0;
        for (uint32_t b = 0; b < 8; b++) tmsrep |= 1u << (b * w + ti);
        for (uint32_t v = 0; v < 256; v++) {
            uint32_t x = 0;
            for (uint32_t b = 0; b < 8; b++) x |= ((v >> b) & 1u) << (b * w + di);
            spread[v] = x;
        }
        spread_key = key;
    }
    p->tmsrep = tmsrep;
}

/* The next word; past the last it gives 0s */
MS_FN uint32_t ms_pack_word(ms_packer *p)
{
    if (p->f.w > 4) return ms_next_word(&p->f);
    const ms_cmd *c = p->f.c;
    const uint32_t w = p->f.w;
    while (p->nacc < p->wb && p->i < c->ns) {
        const ms_seq *s = &c->s[p->i];
        const uint32_t m = s->n - p->k < 8 ? s->n - p->k : 8;
        uint32_t v = p->spread[s->tdi[p->k >> 3] & ((1u << m) - 1)] | (s->tms ? p->tmsrep : 0);
        if (m < 8) v &= (1u << (m * w)) - 1;
        p->acc |= (uint64_t)v << p->nacc;
        p->nacc += m * w;
        p->k += 8;
        if (p->k >= s->n) {
            p->k = 0;
            p->i++;
        }
    }
    const uint32_t v = p->wb == 32 ? (uint32_t)p->acc : (uint32_t)p->acc & ((1u << p->wb) - 1);
    if (p->nacc >= p->wb) {
        p->acc >>= p->wb;
        p->nacc -= p->wb;
    } else {
        p->acc = 0;
        p->nacc = 0;
    }
    return v;
}

/* All the TX words at once (the host test; the firmware packs as it streams). Returns the words written to `out` */
MS_FN uint32_t ms_pack(const ms_cmd *c, uint32_t w, uint32_t ti, uint32_t di, uint32_t *out)
{
    ms_packer p;
    ms_packer_init(&p, c, w, ti, di);
    const uint32_t words = (c->bits + p.f.per - 1) / p.f.per;
    for (uint32_t k = 0; k < words; k++) out[k] = ms_pack_word(&p);
    return words;
}

/* The last TDI and TMS the command leaves on the pins */
MS_FN void ms_last(const ms_cmd *c, bool *tdi, bool *tms)
{
    const ms_seq *s = &c->s[c->ns - 1];
    *tdi = (s->tdi[(s->n - 1) >> 3] >> ((s->n - 1) & 7)) & 1u;
    *tms = s->tms;
}

/* The response's TDO bytes from the TDO stream (bit j of the command at tdo[j / 32] bit j % 32), as
 * JTAG_Sequence fills them: each captured sequence's bits from bit 0 of its first byte, the rest of the last byte 0 */
MS_FN void ms_response(const ms_cmd *c, const uint32_t *tdo, uint8_t *resp)
{
    /* tdo needs a word after its last (read as 0) for the 8-bit window */
    uint32_t j = 0;
    for (uint32_t i = 0; i < c->ns; i++) {
        const ms_seq *s = &c->s[i];
        if (s->tdo) {
            for (uint32_t k = 0; k < s->n; k += 8) {
                const uint32_t at = j + k;
                const uint64_t win = tdo[at >> 5] | (uint64_t)tdo[(at >> 5) + 1] << 32;
                uint32_t v = (uint32_t)(win >> (at & 31)) & 0xFFu;
                if (s->n - k < 8) v &= (1u << (s->n - k)) - 1;
                *resp++ = (uint8_t)v;
            }
        }
        j += s->n;
    }
}

#endif
