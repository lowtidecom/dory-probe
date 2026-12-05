/* SPDX-License-Identifier: Apache-2.0 */
/* Dory's own USB interface and its script engine (src/dory_engine.c, dulse-design docs/142). */
#ifndef DORY_ENGINE_H
#define DORY_ENGINE_H

#include "FreeRTOS.h"
#include "semphr.h"

/* INFO's ops byte: the op table's version. The host (src/link.rs OPS) refuses any other, so bump both together
 * with any change to an op's number or layout (interface ops or script ops). 1: as at 5f98696 (LA 0x13-0x17, TRIG 0x18,
 * script TRIGARM/TRIGWAIT/TRIGPIN 0x12-0x14). */
#define DORY_OPS 1

/* Held around every DAP_ExecuteCommand, from CMSIS-DAP or from a script */
extern SemaphoreHandle_t dap_wire;

void dory_engine_init(void);  /* before the scheduler */
void dory_engine_start(void); /* its tasks, once */

#endif
