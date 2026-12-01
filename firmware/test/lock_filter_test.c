/*
 * Host test for src/dory_lock_filter.h (docs/148 step L1): the address tracking and what `debug` refuses with the
 * F429's hand-written dangerous list.
 *     cc -O1 -Wall -Wextra -o lock_filter_test firmware/test/lock_filter_test.c && ./lock_filter_test
 * Mutants run by hand on a copy of the header (each fails it): TAR not moved by DRW accesses, the 1 KB check gone,
 * runs of one bit allowed in DAP_SWJ_Sequence, a FAULT not clearing TAR.
 */
#include <stdio.h>
#include <stdlib.h>
#include "../src/dory_lock_filter.h"

static int fails;
#define CHECK(c, ...) do { if (!(c)) { fails++; printf("FAIL %s:%d: ", __FILE__, __LINE__); printf(__VA_ARGS__); printf("\n"); } } while (0)

/* request bytes as DAP_Transfer: APnDP bit 0, RnW bit 1, A[3:2] bits 3:2 */
#define DPW(a) (0x0u | ((a) & 0xC))
#define APW(a) (0x1u | ((a) & 0xC))
#define APR(a) (0x3u | ((a) & 0xC))

static struct lock_cfg f429(uint8_t level)
{
    struct lock_cfg c;
    memset(&c, 0, sizeof c);
    c.level = level;
    c.has_list = 1;
    c.mem_ap_mask = 1;
    c.jtag_ir_n = 2;
    c.jtag_ir[0] = 4;
    c.jtag_ir[1] = 5;
    c.wrap_log2 = 12; /* the Cortex-M4's AHB-AP */
    c.dpidr = 0x2BA01477;
    strcpy(c.name, "stm32f42x");
    uint32_t r[][2] = { { 0x40023C08, 4 }, { 0x40023C14, 4 }, { 0x40023C18, 4 }, { 0x1FFF7800, 0x210 },
                        { 0x1FFFC000, 16 }, { 0x1FFEC000, 16 } };
    c.n_ranges = 6;
    for (int i = 0; i < 6; i++) { c.r[i].base = r[i][0]; c.r[i].size = r[i][1]; }
    return c;
}

/* one access through the filter; the tracking moves on as the wire would, unless refused */
static enum lock_reason acc(const struct lock_cfg *c, struct lock_track *t, uint32_t req, uint32_t data, uint8_t ack)
{
    uint32_t addr = 0;
    enum lock_reason r = lock_access(c, t, req, data, &addr);
    if (r == LR_NONE) lock_after(t, req, data, ack);
    return r;
}

static void memory_writes(void)
{
    struct lock_cfg c = f429(LOCK_DEBUG);
    struct lock_track t;
    lock_track_init(&t);
    lock_track_wrap(&t, &c);
    uint32_t addr = 0;
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_TAR_UNKNOWN, "DRW write before TAR");
    CHECK(acc(&c, &t, DPW(0x8), 0, 1) == LR_NONE, "SELECT");
    CHECK(acc(&c, &t, APW(0x0), 0x23000012, 1) == LR_NONE, "CSW word, single increment");
    CHECK(acc(&c, &t, APW(0x4), 0x40023C14, 1) == LR_NONE, "TAR at OPTCR");
    CHECK(lock_access(&c, &t, APW(0xC), 0x0FFFAAED, &addr) == LR_LISTED && addr == 0x40023C14, "OPTCR write refused (%08x)", addr);
    CHECK(acc(&c, &t, APR(0xC), 0, 1) == LR_NONE, "OPTCR read allowed");
    /* FLASH_CR, then its auto-increment lands on OPTCR */
    CHECK(acc(&c, &t, APW(0x4), 0x40023C10, 1) == LR_NONE, "TAR at FLASH_CR");
    CHECK(acc(&c, &t, APW(0xC), 0x80000000, 1) == LR_NONE, "FLASH_CR write allowed");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_LISTED && addr == 0x40023C14, "the increment reaches OPTCR (%08x)", addr);
    /* reads move TAR too */
    CHECK(acc(&c, &t, APW(0x4), 0x40023C0C, 1) == LR_NONE, "TAR at FLASH_SR");
    CHECK(acc(&c, &t, APR(0xC), 0, 1) == LR_NONE, "SR read");
    CHECK(acc(&c, &t, APR(0xC), 0, 1) == LR_NONE, "CR read");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_LISTED, "after two reads TAR is at OPTCR");
    /* banked: BD1 of the 16 bytes at 0x40023C10 is OPTCR */
    CHECK(acc(&c, &t, APW(0x4), 0x40023C10, 1) == LR_NONE, "TAR");
    CHECK(acc(&c, &t, DPW(0x8), 0x10, 1) == LR_NONE, "SELECT bank 1");
    CHECK(lock_access(&c, &t, APW(0x0), 0, &addr) == LR_NONE, "BD0 (FLASH_CR) allowed");
    CHECK(lock_access(&c, &t, APW(0x4), 0, &addr) == LR_LISTED && addr == 0x40023C14, "BD1 (OPTCR) refused");
    CHECK(acc(&c, &t, DPW(0x8), 0, 1) == LR_NONE, "SELECT bank 0");
    /* OTP */
    CHECK(acc(&c, &t, APW(0x4), 0x1FFF7A0C, 1) == LR_NONE, "TAR in the OTP lock block");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_LISTED, "OTP write refused");
    CHECK(acc(&c, &t, APW(0x4), 0x1FFF7A10, 1) == LR_NONE, "TAR just past OTP");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_NONE, "past OTP allowed");
    /* a byte write next to a listed word */
    CHECK(acc(&c, &t, APW(0x0), 0x23000010, 1) == LR_NONE, "CSW byte");
    CHECK(acc(&c, &t, APW(0x4), 0x40023C13, 1) == LR_NONE, "TAR one below OPTCR");
    CHECK(acc(&c, &t, APW(0xC), 0, 1) == LR_NONE, "byte at 0x40023C13 allowed");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_LISTED, "next byte is OPTCR");
    /* RAM is fine */
    CHECK(acc(&c, &t, APW(0x0), 0x23000012, 1) == LR_NONE, "CSW word");
    CHECK(acc(&c, &t, APW(0x4), 0x20000000, 1) == LR_NONE, "TAR RAM");
    for (int i = 0; i < 255; i++) CHECK(acc(&c, &t, APW(0xC), i, 1) == LR_NONE, "RAM write %d", i);
    /* across 1 KB: fine on this AP (4 KB wrap, as pyOCD's flash loader writes it) */
    CHECK(acc(&c, &t, APW(0xC), 0, 1) == LR_NONE, "word 256");
    CHECK(acc(&c, &t, APW(0xC), 0, 1) == LR_NONE, "word 257, past 1 KB");
    /* across 4 KB: unknown */
    CHECK(acc(&c, &t, APW(0x4), 0x20000FFC, 1) == LR_NONE, "TAR at the last word of 4 KB");
    CHECK(acc(&c, &t, APW(0xC), 0, 1) == LR_NONE, "last word");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_TAR_UNKNOWN, "past 4 KB: unknown");
    /* with no wrap in the list, 1 KB */
    {
        struct lock_cfg c1 = c;
        c1.wrap_log2 = 0;
        struct lock_track t1;
        lock_track_init(&t1);
        lock_track_wrap(&t1, &c1);
        acc(&c1, &t1, DPW(0x8), 0, 1);
        acc(&c1, &t1, APW(0x0), 0x23000012, 1);
        acc(&c1, &t1, APW(0x4), 0x200003FC, 1);
        CHECK(acc(&c1, &t1, APW(0xC), 0, 1) == LR_NONE, "1 KB wrap: last word");
        CHECK(lock_access(&c1, &t1, APW(0xC), 0, &addr) == LR_TAR_UNKNOWN, "1 KB wrap: past it, unknown");
    }
    /* a FAULT leaves TAR unknown */
    CHECK(acc(&c, &t, APW(0x4), 0x20000000, 1) == LR_NONE, "TAR");
    CHECK(acc(&c, &t, APW(0xC), 0, 4) == LR_NONE, "a write that faults");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_TAR_UNKNOWN, "after a FAULT: unknown");
    /* a WAIT changes nothing */
    CHECK(acc(&c, &t, APW(0x4), 0x20000000, 1) == LR_NONE, "TAR");
    CHECK(acc(&c, &t, APW(0xC), 0, 2) == LR_NONE, "WAIT");
    CHECK(acc(&c, &t, APW(0xC), 0, 1) == LR_NONE, "retried");
    CHECK(t.tar[0] == 0x20000004, "one increment for a WAIT and its retry (%08x)", t.tar[0]);
    /* packed, oversize, no increment */
    CHECK(acc(&c, &t, APW(0x0), 0x23000021, 1) == LR_NONE, "CSW packed half");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_PACKED, "packed refused");
    CHECK(acc(&c, &t, APW(0x0), 0x23000003, 1) == LR_NONE, "CSW size 3");
    CHECK(lock_access(&c, &t, APW(0xC), 0, &addr) == LR_SIZE, "size 3 refused");
    CHECK(acc(&c, &t, APW(0x0), 0x23000002, 1) == LR_NONE, "CSW word, no increment");
    CHECK(acc(&c, &t, APW(0x4), 0x40023C10, 1) == LR_NONE, "TAR CR");
    for (int i = 0; i < 4; i++) CHECK(acc(&c, &t, APW(0xC), 0, 1) == LR_NONE, "CR again %d", i);
    /* other APs, other registers, the DP's banked 0x4 */
    CHECK(acc(&c, &t, DPW(0x8), 0x01000000, 1) == LR_NONE, "SELECT AP1");
    CHECK(lock_access(&c, &t, APW(0x4), 0, &addr) == LR_NOT_MEM_AP, "AP1 write refused (a CTRL-AP's ERASEALL)");
    CHECK(lock_access(&c, &t, APR(0x4), 0, &addr) == LR_NONE, "AP1 read allowed");
    CHECK(acc(&c, &t, DPW(0x8), 0, 1) == LR_NONE, "SELECT AP0");
    CHECK(lock_access(&c, &t, APW(0x8), 0, &addr) == LR_AP_REG, "AP0 0x08 refused");
    CHECK(acc(&c, &t, DPW(0x8), 0xF0, 1) == LR_NONE, "SELECT AP0 bank F");
    CHECK(lock_access(&c, &t, APW(0x4), 0, &addr) == LR_AP_REG, "AP0 0xF4 refused");
    CHECK(acc(&c, &t, DPW(0x8), 0x1, 1) == LR_NONE, "SELECT DPBANKSEL 1");
    CHECK(lock_access(&c, &t, DPW(0x4), 0, &addr) == LR_DP_REG, "DLCR refused");
    CHECK(acc(&c, &t, DPW(0x8), 0x0, 1) == LR_NONE, "SELECT DPBANKSEL 0");
    CHECK(lock_access(&c, &t, DPW(0x4), 0x50000000, &addr) == LR_NONE, "CTRL/STAT allowed");
    /* a SELECT write that didn't come back OK: AP writes refused until SELECT is written again */
    CHECK(acc(&c, &t, DPW(0x8), 0, 7) == LR_NONE, "SELECT with no ACK");
    CHECK(lock_access(&c, &t, APW(0x4), 0, &addr) == LR_NOT_MEM_AP, "AP write after a lost SELECT");
    /* at full, and with no list, nothing is refused */
    struct lock_cfg full = f429(LOCK_FULL);
    struct lock_track t2;
    lock_track_init(&t2);
    acc(&full, &t2, APW(0x0), 0x23000012, 1);
    acc(&full, &t2, APW(0x4), 0x40023C14, 1);
    CHECK(lock_access(&full, &t2, APW(0xC), 0, &addr) == LR_NONE, "full: OPTCR write allowed");
    struct lock_cfg none = f429(LOCK_DEBUG);
    none.has_list = 0;
    CHECK(lock_access(&none, &t2, APW(0xC), 0, &addr) == LR_NONE, "no list: allowed");
}

static void put_bits(uint8_t *d, uint32_t *n, uint32_t v, uint32_t bits)
{
    for (uint32_t i = 0; i < bits; i++, (*n)++) {
        if ((v >> i) & 1) d[*n >> 3] |= (uint8_t)(1u << (*n & 7));
        else d[*n >> 3] &= (uint8_t)~(1u << (*n & 7));
    }
}

static enum lock_reason swj(const struct lock_cfg *c, struct lock_track *t, const uint8_t *d, uint32_t bits)
{
    uint8_t r[2 + 32] = { 0x12, (uint8_t)bits };
    memcpy(r + 2, d, (bits + 7) / 8);
    return lock_command(c, t, r);
}

static void swj_sequences(void)
{
    struct lock_cfg c = f429(LOCK_DEBUG);
    struct lock_track t;
    lock_track_init(&t);
    uint8_t ones[7] = { 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF }, zero[1] = { 0 };
    uint8_t j2s[2] = { 0x9E, 0xE7 }, act[1] = { 0x1A }, alert[16] = { 0x92, 0xF3, 0x09, 0x62, 0x95, 0x2D, 0x85, 0x86,
                                                                       0xE9, 0xAF, 0xDD, 0xE3, 0xA2, 0x0E, 0xBC, 0x19 };
    /* dory's and pyOCD's: line reset, JTAG to SWD, line reset, idle */
    CHECK(swj(&c, &t, ones, 51) == LR_NONE, "line reset");
    CHECK(swj(&c, &t, j2s, 16) == LR_NONE, "JTAG to SWD");
    CHECK(swj(&c, &t, ones, 51) == LR_NONE, "line reset");
    CHECK(swj(&c, &t, zero, 8) == LR_NONE, "idle");
    /* the dormant wake-up, as pyOCD sends it */
    CHECK(swj(&c, &t, ones, 8) == LR_NONE, "8 ones");
    CHECK(swj(&c, &t, alert, 128) == LR_NONE, "selection alert");
    CHECK(swj(&c, &t, zero, 4) == LR_NONE, "4 zeros");
    CHECK(swj(&c, &t, act, 8) == LR_NONE, "SWD activation");
    CHECK(swj(&c, &t, ones, 51) == LR_NONE, "line reset");
    /* OpenOCD's JTAG-to-SWD as one command: 56 ones, the switch, 56 ones, 8 zeros */
    uint8_t oo[17] = { 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x9E, 0xE7, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00 };
    CHECK(swj(&c, &t, oo, 136) == LR_NONE, "OpenOCD jtag_to_swd");
    uint8_t lr[8] = { 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x03 };
    CHECK(swj(&c, &t, lr, 64) == LR_NONE, "OpenOCD line reset");

    /* every SWD write request but ABORT and TARGETSEL, after any 8 bits, followed by any 8: refused */
    for (uint32_t apndp = 0; apndp < 2; apndp++)
        for (uint32_t a = 0; a < 4; a++) {
            uint32_t par = (apndp + (a & 1) + (a >> 1)) & 1;
            uint32_t req = 1 | apndp << 1 | (a & 1) << 3 | (a >> 1) << 4 | par << 5 | 1u << 7;
            bool harmless = !apndp && (a == 0 || a == 3); /* ABORT, TARGETSEL */
            if (harmless) continue;
            for (uint32_t before = 0; before < 256; before++)
                for (uint32_t after = 0; after < 256; after++) {
                    uint8_t d[4] = { 0 };
                    uint32_t n = 0;
                    put_bits(d, &n, before, 8);
                    put_bits(d, &n, req, 8);
                    put_bits(d, &n, after, 8);
                    struct lock_track t3;
                    lock_track_init(&t3);
                    CHECK(swj(&c, &t3, d, n) == LR_SWJ_PATTERN, "write request APnDP %u A %x before %02x after %02x passed", apndp, a * 4, before, after);
                    /* and after a line reset that ends in a run of 4 zeros (where a switching sequence may start) */
                    uint8_t e[6] = { 0 };
                    n = 0;
                    put_bits(e, &n, 0x0FFFFF, 24);
                    put_bits(e, &n, req, 8);
                    put_bits(e, &n, after | before << 8, 16);
                    lock_track_init(&t3);
                    CHECK(swj(&c, &t3, e, n) == LR_SWJ_PATTERN, "after ones and 4 zeros: APnDP %u A %x tail %02x%02x passed", apndp, a * 4, before, after);
                }
        }
    /* the same one bit per command */
    {
        struct lock_track t4;
        lock_track_init(&t4);
        uint32_t req = 0x8B; /* AP write to TAR: 1,1,0,1,0,0,0,1 */
        int refused = 0;
        for (int i = 0; i < 8 && !refused; i++) {
            uint8_t b[1] = { (uint8_t)((req >> i) & 1) };
            refused = swj(&c, &t4, b, 1) == LR_SWJ_PATTERN;
        }
        CHECK(refused, "a write request one bit per command passed");
    }
    /* a refusal leaves the state as it was */
    {
        struct lock_track t5;
        lock_track_init(&t5);
        uint8_t bad[1] = { 0x8B };
        CHECK(swj(&c, &t5, bad, 8) == LR_SWJ_PATTERN, "TAR write request");
        CHECK(t5.swj_last == 1 && t5.swj_run == 2, "state kept after a refusal");
    }
    struct lock_cfg full = f429(LOCK_FULL);
    uint8_t bad[1] = { 0x8B };
    CHECK(swj(&full, &t, bad, 8) == LR_NONE, "full: raw request allowed");
}

static void commands(void)
{
    struct lock_cfg c = f429(LOCK_DEBUG);
    struct lock_track t;
    lock_track_init(&t);
    uint8_t swdseq[] = { 0x1D, 1, 8, 0x8B };
    CHECK(lock_command(&c, &t, swdseq) == LR_SWD_SEQUENCE, "SWD_Sequence");
    uint8_t pins_rst[] = { 0x10, 0x00, 0x80, 0, 0, 0, 0 }, pins_clk[] = { 0x10, 0x01, 0x01, 0, 0, 0, 0 }, pins_rd[] = { 0x10, 0, 0, 0, 0, 0, 0 };
    CHECK(lock_command(&c, &t, pins_rst) == LR_NONE, "SWJ_Pins nRESET");
    CHECK(lock_command(&c, &t, pins_rd) == LR_NONE, "SWJ_Pins read");
    CHECK(lock_command(&c, &t, pins_clk) == LR_SWJ_PINS, "SWJ_Pins SWCLK");
    uint8_t conf0[] = { 0x13, 0x00 }, conf1[] = { 0x13, 0x01 }, conf4[] = { 0x13, 0x04 };
    CHECK(lock_command(&c, &t, conf0) == LR_NONE && lock_command(&c, &t, conf4) == LR_NONE, "SWD_Configure default, data phase");
    CHECK(lock_command(&c, &t, conf1) == LR_SWD_CONFIGURE, "SWD_Configure turnaround 2");
    uint8_t j45[] = { 0x15, 2, 4, 5 }, j54[] = { 0x15, 2, 5, 4 }, j1[] = { 0x15, 1, 4 };
    CHECK(lock_command(&c, &t, j45) == LR_NONE, "JTAG_Configure [4, 5]");
    CHECK(lock_command(&c, &t, j54) == LR_JTAG_CONFIGURE && lock_command(&c, &t, j1) == LR_JTAG_CONFIGURE, "other chains");
    uint8_t jseq[] = { 0x14, 1, 0x05, 0x1F };
    CHECK(lock_command(&c, &t, jseq) == LR_JTAG_SEQUENCE, "raw JTAG");
    c.jtag_raw_ok = 1;
    CHECK(lock_command(&c, &t, jseq) == LR_NONE, "raw JTAG when the list allows it");
    uint8_t info[] = { 0x00, 0x01 };
    CHECK(lock_command(&c, &t, info) == LR_NONE, "DAP_Info");
}

static void levels(void)
{
    struct lock_cfg full = f429(LOCK_FULL), dbg = f429(LOCK_DEBUG), dbg2 = f429(LOCK_DEBUG), none = f429(LOCK_DEBUG);
    none.has_list = 0;
    dbg2.r[1].base = 0x40023C20;
    CHECK(!lock_needs_button(&full, &dbg), "full to debug: a lowering");
    CHECK(lock_needs_button(&dbg, &full), "debug to full: a raise");
    CHECK(!lock_needs_button(&dbg, &dbg), "the same level and list");
    CHECK(lock_needs_button(&dbg, &dbg2), "a different list at debug");
    CHECK(lock_needs_button(&dbg, &none), "dropping the list at debug");
    uint8_t blob[32 + 8 * LOCK_RANGES];
    uint32_t n = lock_encode(&dbg, blob);
    struct lock_cfg back;
    CHECK(lock_parse(&back, LOCK_DEBUG, blob, n), "parse");
    CHECK(memcmp(&back, &dbg, sizeof back) == 0, "round trip");
    CHECK(!lock_parse(&back, LOCK_DEBUG, blob, n - 1), "short blob");
    blob[31] = LOCK_RANGES + 1;
    CHECK(!lock_parse(&back, LOCK_DEBUG, blob, 32 + 8 * (LOCK_RANGES + 1)), "too many ranges");
}

int main(void)
{
    memory_writes();
    swj_sequences();
    commands();
    levels();
    if (fails) {
        printf("%d failed\n", fails);
        return 1;
    }
    printf("all passed\n");
    return 0;
}
