/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 */

/*
 * Dory's lock (dulse-design docs/148 §148.4, step L1): what the firmware refuses below the level `full`. Pure C, no
 * probe headers, so firmware/test/lock_filter_test.c runs the same code on the host.
 *
 * Built so far: the level `debug` with a part's dangerous list. `inspect` and `pintest` are not built (the owner,
 * 2026-11-30: limited use; `debug` first). A part with no list has nothing extra refused (docs/148 Q11).
 *
 * Every wire access (SWD_Transfer, JTAG_Transfer: so CMSIS-DAP, the engine and RTT alike) goes through
 * lock_access before the wire and lock_after once its ACK is back. lock_after follows DP SELECT and each MEM-AP's
 * CSW and TAR (by its auto-increment), so a write to DRW or a banked data register has a known address, checked
 * against the list. Refused below full when a list is loaded:
 *   - a memory write that overlaps a listed range;
 *   - a DRW or BDn write with the address not known (TAR never written, a FAULT since, packed transfers, an
 *     auto-increment run across the AP's wrap boundary, a transfer size above a word). The wrap is the list's
 *     (the Cortex-M3/M4 AHB-AP wraps at 4 KB, and pyOCD counts on it), else the 1 KB ADIv5 guarantees;
 *   - a write to an AP the list doesn't name as a MEM-AP, or to a MEM-AP register other than CSW, TAR, DRW, BD0-3;
 *   - a DP write to address 0x4 with DPBANKSEL not 0 (DLCR sets the turnaround: see below).
 * And per command (lock_command):
 *   - DAP_SWD_Sequence (raw SWD);
 *   - DAP_SWJ_Sequence unless every run of equal bits is 2 or longer, or part of a known switching sequence (no
 *     SWD write request can be built that way: each has an isolated bit, see lock_swj);
 *   - DAP_SWJ_Pins driving anything but nRESET;
 *   - DAP_SWD_Configure with a turnaround other than 1, DAP_JTAG_Configure not matching the list's chain (either
 *     would shift where the target reads a request's data from where the filter thinks it is);
 *   - DAP_JTAG_Sequence when the list says raw JTAG is refused (a part with an Arm JTAG-DP: raw scans reach its
 *     APACC around the filter).
 */

#ifndef DORY_LOCK_FILTER_H_
#define DORY_LOCK_FILTER_H_

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

enum lock_level { LOCK_INSPECT = 0, LOCK_PINTEST = 1, LOCK_DEBUG = 2, LOCK_FULL = 3 };

enum lock_reason {
    LR_NONE = 0,
    LR_LISTED = 1,         /* a write to a listed register or range */
    LR_TAR_UNKNOWN = 2,    /* a memory write whose address the probe can't know */
    LR_PACKED = 3,         /* packed transfers (CSW AddrInc 2) */
    LR_NOT_MEM_AP = 4,     /* a write to an AP the list doesn't name */
    LR_AP_REG = 5,         /* a MEM-AP register other than CSW, TAR, DRW, BD0-3 */
    LR_DP_REG = 6,         /* DP 0x4 with DPBANKSEL not 0 (DLCR and the rest) */
    LR_SWD_SEQUENCE = 7,
    LR_SWJ_PATTERN = 8,
    LR_SWJ_PINS = 9,
    LR_SWD_CONFIGURE = 10,
    LR_JTAG_CONFIGURE = 11,
    LR_JTAG_SEQUENCE = 12,
    LR_BOOTSEL = 13,       /* the software reset to BOOTSEL */
    LR_PIN_OP = 14,        /* a Dory pin op (PADS, PINDRIVE) on a debug pin */
    LR_PINMAP = 15,
    LR_BSPROG = 16,        /* the engine's boundary-scan program: raw DR scans */
    LR_SIZE = 17,          /* a transfer size above a word */
};

#define LOCK_RANGES 24

/* What a level is set with, and what the probe keeps in its flash */
struct lock_cfg {
    uint8_t level;
    uint8_t has_list;    /* 0: no dangerous list, nothing extra refused (Q11) */
    uint8_t mem_ap_mask; /* APs 0-7 that are MEM-APs */
    uint8_t jtag_raw_ok; /* raw DAP_JTAG_Sequence allowed below full */
    uint8_t jtag_ir_n;   /* the chain DAP_JTAG_Configure must match (0: any) */
    uint8_t jtag_ir[6];
    uint8_t wrap_log2;   /* the MEM-AP's auto-increment wrap, log2 bytes (0: 10, the 1 KB ADIv5 guarantees) */
    uint32_t dpidr;      /* the target the list was stored for */
    char name[16];       /* the part, for `lock show` */
    uint32_t n_ranges;
    struct { uint32_t base, size; } r[LOCK_RANGES];
};

/* What the filter has followed of the target's DP and APs */
struct lock_track {
    uint32_t select;
    uint8_t csw_ok, tar_ok; /* per AP 0-7 */
    uint32_t csw[8], tar[8];
    uint32_t jtag_index;
    uint32_t wrap; /* the auto-increment wrap the list gives (lock_track_wrap), 0x400 if none */
    /* DAP_SWJ_Sequence across commands: the last bit sent, its run's length, whether a switching sequence just
     * ended */
    uint8_t swj_last, swj_run, swj_seq;
};

static inline void lock_track_init(struct lock_track *t)
{
    memset(t, 0, sizeof *t);
    /* SELECT is 0 after the target's power-on, and every write to it since has come through here: assumed 0 at
     * the probe's start (a different debugger on the same target in between isn't covered) */
    t->select = 0;
    t->swj_last = 1;
    t->swj_run = 2;
    t->wrap = 0x400;
}

/* The wrap to follow TAR by, from the level's list (called when a level is set) */
static inline void lock_track_wrap(struct lock_track *t, const struct lock_cfg *c)
{
    uint32_t w = c->has_list && c->wrap_log2 >= 10 && c->wrap_log2 <= 16 ? c->wrap_log2 : 10;
    if ((1u << w) != t->wrap) {
        t->wrap = 1u << w;
        t->tar_ok = 0; /* followed under the other wrap: start again from the next TAR write */
    }
}

static inline bool lock_filters(const struct lock_cfg *c) { return c->level < LOCK_FULL && c->has_list; }

static inline bool lock_overlaps(const struct lock_cfg *c, uint32_t addr, uint32_t n)
{
    for (uint32_t i = 0; i < c->n_ranges && i < LOCK_RANGES; i++) {
        uint64_t b = c->r[i].base, e = b + c->r[i].size, a = addr, ae = a + n;
        if (a < e && ae > b) return true;
    }
    return false;
}

/* request: A[3:2] RnW APnDP as in DAP_Transfer (bits 3:0). data: the value a write sends. Returns a reason to
 * refuse (nothing goes on the wire), or LR_NONE. *addr: the memory address of a refused memory write. */
static inline enum lock_reason lock_access(const struct lock_cfg *c, const struct lock_track *t, uint32_t request,
                                           uint32_t data, uint32_t *addr)
{
    (void)data;
    if (!lock_filters(c)) return LR_NONE;
    const bool ap = request & 1, rnw = request & 2;
    const uint32_t a = request & 0xC;
    if (rnw) return LR_NONE;
    if (!ap) {
        if (a == 0x4 && (t->select & 0xF)) return LR_DP_REG;
        return LR_NONE; /* ABORT, CTRL/STAT, SELECT (followed), TARGETSEL */
    }
    const uint32_t apsel = t->select >> 24, reg = (t->select & 0xF0) | a;
    if (apsel >= 8 || !(c->mem_ap_mask & (1u << apsel))) return LR_NOT_MEM_AP;
    const uint8_t bit = (uint8_t)(1u << apsel);
    if (reg == 0x00 || reg == 0x04) return LR_NONE;
    if (reg != 0x0C && (reg < 0x10 || reg > 0x1C)) return LR_AP_REG;
    if (!(t->tar_ok & bit) || !(t->csw_ok & bit)) return LR_TAR_UNKNOWN;
    const uint32_t csw = t->csw[apsel], size = csw & 7, inc = (csw >> 4) & 3;
    if (size > 2) return LR_SIZE;
    if (inc >= 2) return LR_PACKED;
    const uint32_t at = reg == 0x0C ? t->tar[apsel] : ((t->tar[apsel] & ~0xFu) | (reg & 0xC));
    if (lock_overlaps(c, at, 1u << size)) {
        *addr = at;
        return LR_LISTED;
    }
    return LR_NONE;
}

/* After the access (followed at every level, so a level lowered mid-session starts from what is true). ack: the
 * ACK bits; 2 (WAIT) means it didn't happen. */
static inline void lock_after(struct lock_track *t, uint32_t request, uint32_t data, uint8_t ack)
{
    const bool ap = request & 1, rnw = request & 2;
    const uint32_t a = request & 0xC;
    if ((ack & 7) == 2) return;
    const bool ok = ack == 1;
    if (!ap) {
        if (!rnw && a == 0x8) {
            if (ok) {
                t->select = data;
            } else {
                /* a SELECT write that may or may not have landed: nothing about the APs is known */
                t->select = 0xFF000000u; /* AP 255: no MEM-AP, so AP writes are refused until SELECT is written */
                t->tar_ok = t->csw_ok = 0;
            }
        }
        return;
    }
    const uint32_t apsel = t->select >> 24, reg = (t->select & 0xF0) | a;
    if (apsel >= 8) return;
    const uint8_t bit = (uint8_t)(1u << apsel);
    if (!ok) {
        if (reg == 0x00) t->csw_ok &= (uint8_t)~bit;
        if (reg == 0x00 || reg == 0x04 || reg == 0x0C) t->tar_ok &= (uint8_t)~bit;
        return;
    }
    if (!rnw && reg == 0x00) {
        t->csw[apsel] = data;
        t->csw_ok |= bit;
    }
    if (!rnw && reg == 0x04) {
        t->tar[apsel] = data;
        t->tar_ok |= bit;
    }
    if (reg == 0x0C && (t->tar_ok & bit)) {
        if (!(t->csw_ok & bit)) {
            t->tar_ok &= (uint8_t)~bit;
            return;
        }
        const uint32_t csw = t->csw[apsel], size = csw & 7, inc = (csw >> 4) & 3;
        if (inc == 0) return;
        if (inc != 1 || size > 2) {
            t->tar_ok &= (uint8_t)~bit;
            return;
        }
        const uint32_t old = t->tar[apsel], nw = old + (1u << size);
        t->tar[apsel] = nw;
        if ((old ^ nw) & ~(t->wrap - 1u)) t->tar_ok &= (uint8_t)~bit; /* past the AP's wrap */
    }
}

/* Switching sequences (ADIv5.2 B5.2, ADIv6 dormant), bits LSB first */
struct lock_seq { uint8_t bits; uint8_t b[16]; };
static const struct lock_seq lock_seqs[] = {
    { 16, { 0x9E, 0xE7 } },                         /* JTAG to SWD */
    { 16, { 0x3C, 0xE7 } },                         /* SWD to JTAG */
    { 16, { 0xBC, 0xE3 } },                         /* SWD to dormant */
    { 31, { 0xBA, 0xBB, 0xBB, 0x33 } },             /* JTAG to dormant */
    { 128, { 0x92, 0xF3, 0x09, 0x62, 0x95, 0x2D, 0x85, 0x86,
             0xE9, 0xAF, 0xDD, 0xE3, 0xA2, 0x0E, 0xBC, 0x19 } }, /* selection alert */
    { 8, { 0x1A } },                                /* activation code: SWD */
    { 8, { 0x0A } },                                /* activation code: JTAG */
};

static inline int lock_bit(const uint8_t *d, uint32_t i) { return (d[i >> 3] >> (i & 7)) & 1; }

/* DAP_SWJ_Sequence of `count` bits. An SWD write request always has an isolated bit (RnW 0 between APnDP 1 and
 * A2 1 for an AP register at 0x4 or 0xC; the stop bit 0 between parity 1 and park 1 otherwise), so a stream whose
 * runs are all 2 or longer can't hold one. The switching sequences have isolated bits of their own, so one is
 * taken whole only where the hosts send them: after a run of 4 or more equal bits, or right after another one
 * (else the 8-bit activation code could cover a request's parity and stop bits: the host test found that).
 * The runs carry across commands (the wire doesn't know where one command ends). On a refusal *t is unchanged. */
static inline enum lock_reason lock_swj(const struct lock_cfg *c, struct lock_track *t, uint32_t count, const uint8_t *d)
{
    uint8_t last = t->swj_last, run = t->swj_run, seq = t->swj_seq;
    for (uint32_t i = 0; i < count;) {
        bool matched = false;
        for (uint32_t k = 0; k < sizeof lock_seqs / sizeof lock_seqs[0] && (run >= 4 || seq); k++) {
            const struct lock_seq *s = &lock_seqs[k];
            if (i + s->bits > count) continue;
            uint32_t j = 0;
            while (j < s->bits && lock_bit(d, i + j) == lock_bit(s->b, j)) j++;
            if (j == s->bits) {
                /* the sequence's own bits are fine; a run before it must be long enough unless the sequence
                 * continues it */
                if (lock_bit(s->b, 0) != last && run < 2 && lock_filters(c)) return LR_SWJ_PATTERN;
                i += s->bits;
                last = (uint8_t)lock_bit(s->b, s->bits - 1);
                run = 2;
                seq = 1;
                matched = true;
                break;
            }
        }
        if (matched) continue;
        const uint8_t b = (uint8_t)lock_bit(d, i);
        seq = 0;
        if (b == last) {
            if (run < 255) run++;
        } else {
            if (run < 2 && lock_filters(c)) return LR_SWJ_PATTERN;
            last = b;
            run = 1;
        }
        i++;
    }
    t->swj_last = last;
    t->swj_run = run;
    t->swj_seq = seq;
    return LR_NONE;
}

/* The commands refused as a whole (DAP.c's DAP_ProcessCommand, before the command runs). r: the request, its
 * command byte first. */
static inline enum lock_reason lock_command(const struct lock_cfg *c, struct lock_track *t, const uint8_t *r)
{
    switch (r[0]) {
    case 0x1D: /* DAP_SWD_Sequence */
        return lock_filters(c) ? LR_SWD_SEQUENCE : LR_NONE;
    case 0x12: /* DAP_SWJ_Sequence */
        return lock_swj(c, t, r[1] ? r[1] : 256, r + 2);
    case 0x10: /* DAP_SWJ_Pins: value, select, wait */
        return lock_filters(c) && (r[2] & ~0x80u) ? LR_SWJ_PINS : LR_NONE;
    case 0x13: /* DAP_SWD_Configure */
        return lock_filters(c) && (r[1] & 3) ? LR_SWD_CONFIGURE : LR_NONE;
    case 0x15: /* DAP_JTAG_Configure: count, IR lengths */
        if (!lock_filters(c) || !c->jtag_ir_n) return LR_NONE;
        if (r[1] != c->jtag_ir_n) return LR_JTAG_CONFIGURE;
        for (uint32_t i = 0; i < c->jtag_ir_n; i++)
            if (r[2 + i] != c->jtag_ir[i]) return LR_JTAG_CONFIGURE;
        return LR_NONE;
    case 0x14: /* DAP_JTAG_Sequence */
        return lock_filters(c) && !c->jtag_raw_ok ? LR_JTAG_SEQUENCE : LR_NONE;
    default:
        return LR_NONE;
    }
}

/* Bytes a refused command takes from its packet (DAP.c answers it with DAP_ERROR and goes on to the next one in an
 * ExecuteCommands); 0 when it can't be sized from `have` bytes */
static inline uint32_t lock_request_len(const uint8_t *r, uint32_t have)
{
    if (have < 2) return 0;
    switch (r[0]) {
    case 0x10: return 7;
    case 0x13: return 2;
    case 0x15: return 2u + r[1];
    case 0x12: return 2u + ((r[1] ? r[1] : 256u) + 7u) / 8u;
    case 0x14:
    case 0x1D: {
        uint32_t at = 2;
        for (uint32_t k = 0; k < r[1]; k++) {
            if (at >= have) return 0;
            uint32_t info = r[at], bits = info & 0x3F;
            uint32_t bytes = ((bits ? bits : 64) + 7) / 8;
            if (r[0] == 0x1D) at += 1 + ((info & 0x80) ? 0 : bytes);
            else at += 1 + bytes;
        }
        return at;
    }
    default: return 0;
    }
}

/* The stored record: the cfg, a magic and a check word */
#define LOCK_MAGIC 0x4B434C44u /* "DLCK" */
struct lock_rec {
    uint32_t magic, version;
    struct lock_cfg cfg;
    uint32_t check;
};

static inline uint32_t lock_check_word(const struct lock_rec *r)
{
    const uint8_t *p = (const uint8_t *)r;
    uint32_t h = 2166136261u;
    for (uint32_t i = 0; i < offsetof(struct lock_rec, check); i++) h = (h ^ p[i]) * 16777619u;
    return h;
}

/* The set-up blob the host sends with a level (and `lock show` returns): has_list, mem_ap_mask, jtag_raw_ok,
 * jtag_ir_n, jtag_ir[6], wrap_log2, dpidr u32, name[16], n_ranges u8, then n x (base u32, size u32),
 * little-endian. Returns false when it doesn't parse. */
static inline uint32_t lock_rd32(const uint8_t *p) { return p[0] | p[1] << 8 | p[2] << 16 | (uint32_t)p[3] << 24; }

static inline bool lock_parse(struct lock_cfg *c, uint8_t level, const uint8_t *p, uint32_t n)
{
    memset(c, 0, sizeof *c);
    c->level = level;
    if (n < 32) return false;
    c->has_list = p[0];
    c->mem_ap_mask = p[1];
    c->jtag_raw_ok = p[2];
    c->jtag_ir_n = p[3];
    if (c->jtag_ir_n > 6) return false;
    memcpy(c->jtag_ir, p + 4, 6);
    c->wrap_log2 = p[10];
    if (c->wrap_log2 && (c->wrap_log2 < 10 || c->wrap_log2 > 16)) return false;
    c->dpidr = lock_rd32(p + 11);
    memcpy(c->name, p + 15, 16);
    c->name[15] = 0;
    c->n_ranges = p[31];
    if (c->n_ranges > LOCK_RANGES || n != 32 + 8 * c->n_ranges) return false;
    for (uint32_t i = 0; i < c->n_ranges; i++) {
        c->r[i].base = lock_rd32(p + 32 + 8 * i);
        c->r[i].size = lock_rd32(p + 36 + 8 * i);
    }
    return true;
}

static inline uint32_t lock_encode(const struct lock_cfg *c, uint8_t *p)
{
    p[0] = c->has_list;
    p[1] = c->mem_ap_mask;
    p[2] = c->jtag_raw_ok;
    p[3] = c->jtag_ir_n;
    memcpy(p + 4, c->jtag_ir, 6);
    p[10] = c->wrap_log2;
    for (int i = 0; i < 4; i++) p[11 + i] = (uint8_t)(c->dpidr >> (8 * i));
    memcpy(p + 15, c->name, 16);
    p[31] = (uint8_t)c->n_ranges;
    for (uint32_t i = 0; i < c->n_ranges; i++)
        for (int k = 0; k < 4; k++) {
            p[32 + 8 * i + k] = (uint8_t)(c->r[i].base >> (8 * k));
            p[36 + 8 * i + k] = (uint8_t)(c->r[i].size >> (8 * k));
        }
    return 32 + 8 * c->n_ranges;
}

/* Whether going from `cur` to `next` needs somebody at the probe: any raise, and a new list below full */
static inline bool lock_needs_button(const struct lock_cfg *cur, const struct lock_cfg *next)
{
    if (cur->level == LOCK_FULL) return false;
    if (next->level > cur->level) return true;
    if (next->level == cur->level) {
        uint8_t a[32 + 8 * LOCK_RANGES], b[32 + 8 * LOCK_RANGES];
        uint32_t na = lock_encode(cur, a), nb = lock_encode(next, b);
        return na != nb || memcmp(a, b, na) != 0;
    }
    /* lowering to a level below debug while a list is kept: the list goes with it */
    return false;
}

#endif /* DORY_LOCK_FILTER_H_ */
