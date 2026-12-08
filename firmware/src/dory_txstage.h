/*
 * A script's RECORD frames, gathered by the job before they go to TinyUSB (G9404, DORY-NEXT pacing). Only the job
 * task touches it, so no lock: the job hands the lot to TinyUSB in one write under tx_lock when the next frame
 * won't fit, at DONE, before a wait, or once the oldest frame is 1 ms old. Per record that's a copy (~1 us) where
 * it was the tx_lock take and TinyUSB's FIFO write (~18 us of ~21, PL30, G8861). The bytes on the wire are the
 * same frames in the same order.
 * Header only, so firmware/test/txstage_test.c can check it on the host.
 */
#ifndef DORY_TXSTAGE_H
#define DORY_TXSTAGE_H
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#ifndef TXSTAGE_SIZE
#define TXSTAGE_SIZE 2048
#endif
#define TXSTAGE_AGE_US 1000

struct txstage {
    uint8_t b[TXSTAGE_SIZE];
    uint32_t n;     /* bytes held */
    uint32_t since; /* time_us_32() when the first of them went in */
};

/* room for a frame of hn + bn bytes (and its two length bytes) */
static inline bool txstage_fits(const struct txstage *s, uint32_t hn, uint32_t bn)
{
    return s->n + 2 + hn + bn <= sizeof s->b;
}

/* one frame as send_frame writes it: length (LE16, header and body), header, body. The caller checks it fits. */
static inline void txstage_put(struct txstage *s, uint32_t now, const uint8_t *hdr, uint32_t hn, const uint8_t *body,
                               uint32_t bn)
{
    if (!s->n) s->since = now;
    uint8_t *p = s->b + s->n;
    p[0] = (uint8_t)(hn + bn);
    p[1] = (uint8_t)((hn + bn) >> 8);
    memcpy(p + 2, hdr, hn);
    if (bn) memcpy(p + 2 + hn, body, bn);
    s->n += 2 + hn + bn;
}

/* anything to hand over: now (force) or once the oldest frame is TXSTAGE_AGE_US old (wraps with time_us_32) */
static inline bool txstage_due(const struct txstage *s, uint32_t now, bool force)
{
    return s->n && (force || now - s->since >= TXSTAGE_AGE_US);
}

#endif
