/* SPDX-License-Identifier: Apache-2.0 */
/* Dory's own USB interface and its script engine (src/dory_engine.c, dulse-design docs/142). */
#ifndef DORY_ENGINE_H
#define DORY_ENGINE_H

#include "FreeRTOS.h"
#include "semphr.h"

/* INFO's ops byte: the level a host must know to drive this firmware right. Bump it (and host src/link.rs OPS)
 * with any change to an op's number or layout (interface ops or script ops), or to anything else a host has to
 * allow for. A host refuses a level above its own, and below its OPS_MIN; hosts before 2 refuse any but their own.
 * 1: as at 5f98696 (LA 0x13-0x17, TRIG 0x18, script TRIGARM/TRIGWAIT/TRIGPIN 0x12-0x14).
 * 2: the same ops, but a DAP_JTAG_Sequence command runs as one PIO stream (jtag_ms.h, G8478), so an IR capture
 *    comes ~2 us after the last Update-DR rather than ~10: a host's batched OnCE writes have to pace themselves
 *    (G8760, host 1c5e97c), and hosts before that fail on a write rather than refuse (G8766). */
#define DORY_OPS 2

/* Held around every DAP_ExecuteCommand, from CMSIS-DAP or from a script */
extern SemaphoreHandle_t dap_wire;

void dory_engine_init(void);  /* before the scheduler */
void dory_engine_start(void); /* its tasks, once */

#endif
