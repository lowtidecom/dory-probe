/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 */

/*
 * Dory: how many bytes a CMSIS-DAP request needs, read from the request itself, so a command whose parse would
 * run past the packet it came in is refused instead of run (G6787: a 104-byte DAP_Transfer in a 64-byte packet was
 * run off the end of its buffer, its 67-byte answer overran the response slot, the second USB packet ran as a
 * command of its own, and the probe's CMSIS-DAP side stopped answering until a reflash). Pure C, no probe headers,
 * so firmware/test/dap_len_test.c runs it on the host.
 *
 * dap_request_len returns the bytes the request at req needs, or 0 when it can't tell from the first `have` bytes
 * (too short even for the count fields). Commands not listed take at most 6 bytes and are left to DAP.c.
 */

#ifndef DAP_LEN_H_
#define DAP_LEN_H_

#include <stdbool.h>
#include <stdint.h>

static uint32_t dap_request_len(const uint8_t *req, uint32_t have);

static uint32_t dap_len_transfer(const uint8_t *r, uint32_t have)
{
    /* 0x05 idx count, then per access: the request byte, and 4 bytes for a write or a read with a match value */
    if (have < 3) return 0;
    uint32_t n = r[2], at = 3;
    for (uint32_t k = 0; k < n; k++) {
        if (at >= have) return at + 1;          /* past the end already: at least this much is needed */
        uint8_t q = r[at++];
        if (!(q & 0x02) || (q & 0x10)) at += 4; /* write (MATCH_MASK too), or read with MATCH_VALUE */
    }
    return at;
}

static uint32_t dap_request_len(const uint8_t *r, uint32_t have)
{
    if (have < 1) return 0;
    switch (r[0]) {
    case 0x05: /* DAP_Transfer */
        return dap_len_transfer(r, have);
    case 0x06: /* DAP_TransferBlock: idx, count u16, request, data if a write */
        if (have < 5) return 5;
        return 5 + ((r[4] & 0x02) ? 0 : 4u * (uint32_t)(r[2] | (r[3] << 8)));
    case 0x12: { /* DAP_SWJ_Sequence: bit count (0 = 256), the bits */
        if (have < 2) return 2;
        uint32_t bits = r[1] ? r[1] : 256;
        return 2 + (bits + 7) / 8;
    }
    case 0x14: { /* DAP_JTAG_Sequence: count, per sequence info + TDI bytes */
        if (have < 2) return 2;
        uint32_t at = 2;
        for (uint32_t k = 0; k < r[1]; k++) {
            if (at >= have) return at + 1;
            uint32_t tck = r[at] & 0x3F;
            at += 1 + ((tck ? tck : 64) + 7) / 8;
        }
        return at;
    }
    case 0x1D: { /* DAP_SWD_Sequence: count, per sequence info + data when it is output */
        if (have < 2) return 2;
        uint32_t at = 2;
        for (uint32_t k = 0; k < r[1]; k++) {
            if (at >= have) return at + 1;
            uint32_t info = r[at], bits = info & 0x3F;
            at += 1 + ((info & 0x80) ? 0 : ((bits ? bits : 64) + 7) / 8);
        }
        return at;
    }
    case 0x7E: case 0x7F: { /* DAP_QueueCommands, DAP_ExecuteCommands: count, then the commands */
        if (have < 2) return 2;
        uint32_t at = 2;
        for (uint32_t k = 0; k < r[1]; k++) {
            if (at >= have) return at + 1;
            uint32_t n = dap_request_len(r + at, have - at);
            if (n == 0) return 0; /* a command this doesn't size: can't tell, so nothing is refused */
            at += n;
        }
        return at;
    }
    default:
        return 0;
    }
}

/* What the DAP thread does with one USB packet of `have` bytes (the endpoint's packets are `packet` bytes):
 * run it, refuse it (answer DAP_ERROR), or drop it unanswered as the rest of a refused request. *drop_rest carries
 * from packet to packet: a refused request in a full packet goes on in the next one, until a short (or empty)
 * packet ends the transfer. */
enum dap_packet { DAP_PACKET_RUN, DAP_PACKET_REFUSE, DAP_PACKET_DROP };

static enum dap_packet dap_packet_check(bool *drop_rest, const uint8_t *req, uint32_t have, uint32_t packet)
{
    if (*drop_rest) {
        *drop_rest = have == packet;
        return DAP_PACKET_DROP;
    }
    if (dap_request_len(req, have) > have) {
        *drop_rest = have == packet;
        return DAP_PACKET_REFUSE;
    }
    return DAP_PACKET_RUN;
}

#endif /* DAP_LEN_H_ */
