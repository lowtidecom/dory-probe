/*
 * Host test for src/dory_txstage.h (G9404): the RECORD stage lays frames out as send_frame does (length LE16,
 * header, body), in order, says when the next one won't fit, and comes due at 1 ms or when forced, across a
 * time_us_32 wrap.
 *     cc -O1 -Wall -Wextra -o txstage_test firmware/test/txstage_test.c && ./txstage_test
 * Mutants run by hand on a copy of the header (each fails it): the length's high byte dropped, fits off by the two
 * length bytes, since set on every put, due at > 1000 rather than >= 1000, due when empty and forced.
 */
#include <stdio.h>
#include <stdlib.h>
#define TXSTAGE_SIZE 400
#include "../src/dory_txstage.h"

static int fails;
#define CHECK(c, ...) do { if (!(c)) { fails++; printf("FAIL %s:%d: ", __FILE__, __LINE__); printf(__VA_ARGS__); printf("\n"); } } while (0)

int main(void)
{
    static struct txstage s;
    memset(&s, 0xEE, sizeof s);
    s.n = 0;

    /* empty: never due, forced or not */
    CHECK(!txstage_due(&s, 0, true), "empty and forced is due");
    CHECK(!txstage_due(&s, 5000, false), "empty is due");

    /* a RECORD as emit makes it: 8 bytes of header, 3 of body */
    uint8_t h[8] = { 0x10, 1, 2, 3, 4, 7, 3, 0 }, body[3] = { 0xA0, 0xA1, 0xA2 };
    CHECK(txstage_fits(&s, 8, 3), "13 bytes don't fit an empty stage");
    txstage_put(&s, 0xFFFFFE00u, h, 8, body, 3);
    uint8_t want[13] = { 11, 0, 0x10, 1, 2, 3, 4, 7, 3, 0, 0xA0, 0xA1, 0xA2 };
    CHECK(s.n == 13, "n %u after one frame", (unsigned)s.n);
    CHECK(memcmp(s.b, want, 13) == 0, "the first frame's bytes");

    /* a header-only frame after it, in order; since stays at the first frame's time */
    uint8_t h2[2] = { 0x55, 0x66 };
    txstage_put(&s, 0xFFFFFF00u, h2, 2, NULL, 0);
    uint8_t want2[4] = { 2, 0, 0x55, 0x66 };
    CHECK(s.n == 17 && memcmp(s.b + 13, want2, 4) == 0, "the second frame after the first");
    CHECK(s.since == 0xFFFFFE00u, "since moved to %#x", (unsigned)s.since);

    /* due 1000 us after the first frame, not before, across the wrap; forced is due at once */
    CHECK(!txstage_due(&s, 0xFFFFFE00u + 999, false), "due at 999 us");
    CHECK(txstage_due(&s, 0xFFFFFE00u + 1000, false), "not due at 1000 us (time %#x)", (unsigned)(0xFFFFFE00u + 1000));
    CHECK(txstage_due(&s, 0xFFFFFE00u + 1, true), "forced and not due");

    /* a long frame: its length's high byte (8 + 300 = 0x0134) */
    static uint8_t big[300];
    for (int i = 0; i < 300; i++) big[i] = (uint8_t)i;
    CHECK(txstage_fits(&s, 8, 300), "310 bytes don't fit with 17 held");
    txstage_put(&s, 7, h, 8, big, 300);
    CHECK(s.n == 327, "n %u after the long frame", (unsigned)s.n);
    CHECK(s.b[17] == 0x34 && s.b[18] == 0x01, "the long frame's length %02x %02x", s.b[17], s.b[18]);
    CHECK(s.b[19] == 0x10 && s.b[27] == 0 && s.b[326] == (uint8_t)299, "the long frame's bytes");

    /* fits: 327 held of 400 leaves 73, so 71 of header and body, 72 isn't */
    CHECK(txstage_fits(&s, 8, 63), "71 + 2 don't fit with 327 held");
    CHECK(!txstage_fits(&s, 8, 64), "72 + 2 fit with 327 held");
    txstage_put(&s, 8, h, 8, big, 63);
    CHECK(s.n == 400, "n %u when full", (unsigned)s.n);
    CHECK(!txstage_fits(&s, 0, 0), "an empty frame fits a full stage");

    /* emptied (as stage_push does), the next frame starts the clock again */
    s.n = 0;
    txstage_put(&s, 12345, h2, 2, NULL, 0);
    CHECK(s.since == 12345 && s.n == 4, "since %u n %u after emptying", (unsigned)s.since, (unsigned)s.n);

    if (fails) { printf("%d failed\n", fails); return 1; }
    printf("txstage: all passed\n");
    return 0;
}
