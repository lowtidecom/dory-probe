/* SPDX-License-Identifier: Apache-2.0 */
#ifndef DORY_LA_H_
#define DORY_LA_H_
#include <stdint.h>
/* The logic analyser (dory_la.c, docs/153): ops 0x13-0x17. Fills out[] (at most 6 bytes), points *body at what
 * follows (the capture buffer, or its own); returns out's length, 0 for a short request. */
uint32_t dory_la_op(const uint8_t *f, uint32_t n, uint8_t *out, const uint8_t **body, uint32_t *bn);
/* The engine calls this as a script starts: a capture armed with trig 3 starts sampling */
void dory_la_script_started(void);
/* The engine's LASTART op (0x10): a capture armed with trig 4 starts sampling */
void dory_la_start_op(void);
/* The engine's LAMARK op (0x11): the time and the capture's word count, in the side log */
void dory_la_mark(uint8_t tag);
#endif
