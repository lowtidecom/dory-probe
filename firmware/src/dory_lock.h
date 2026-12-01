/* SPDX-License-Identifier: Apache-2.0 */
#ifndef DORY_LOCK_H_
#define DORY_LOCK_H_

#include <stdbool.h>
#include <stdint.h>
#include "dory_lock_filter.h"

/* The lock (dory_lock.c, docs/148 §148.4). The filter itself is dory_lock_filter.h. */
void dory_lock_init(void);  /* before the scheduler: the level from the probe's flash */
void dory_lock_start(void); /* its task */

/* Around every wire access: lock_access before (non-zero: refused, the access isn't sent, FAULT is answered) and
 * lock_after with its ACK. Called with dap_wire held. */
uint8_t dory_lock_before(uint32_t request, uint32_t data);
void dory_lock_after(uint32_t request, uint32_t data, uint8_t ack);
void dory_lock_jtag_index(uint32_t index);

/* A CMSIS-DAP command before it runs (DAP.c): non-zero to refuse it */
uint8_t dory_lock_command(const uint8_t *request);

/* Dory's own ops and the reset interface: true to allow */
bool dory_lock_pins_ok(uint32_t mask);
bool dory_lock_pinmap_ok(void);
bool dory_lock_bsprog_ok(void);
bool dory_lock_bootsel_ok(void);

/* The LOCK op (0x0B) on Dory's interface: fills out[], returns its length */
uint32_t dory_lock_op(const uint8_t *f, uint32_t n, uint8_t *out, uint32_t room);

/* The LED, for the raise prompt: -1 the USB task's own use, else 0/1 */
extern volatile int8_t dory_led;

#endif
