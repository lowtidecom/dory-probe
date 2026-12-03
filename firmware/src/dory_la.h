/* SPDX-License-Identifier: Apache-2.0 */
#ifndef DORY_LA_H_
#define DORY_LA_H_
#include <stdint.h>
/* The logic-analyser spike (dory_la.c, docs/153): ops 0x13-0x16. Fills out[] (at least 16 bytes), may point
 * *body at the capture buffer; returns out's length, 0 for a short request. */
uint32_t dory_la_op(const uint8_t *f, uint32_t n, uint8_t *out, const uint8_t **body, uint32_t *bn);
/* The engine calls this as a script starts: a capture armed with trig 3 starts sampling */
void dory_la_script_started(void);
#endif
