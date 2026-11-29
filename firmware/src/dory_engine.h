/* SPDX-License-Identifier: Apache-2.0 */
/* Dory's own USB interface and its script engine (src/dory_engine.c, dulse-design docs/142). */
#ifndef DORY_ENGINE_H
#define DORY_ENGINE_H

#include "FreeRTOS.h"
#include "semphr.h"

/* Held around every DAP_ExecuteCommand, from CMSIS-DAP or from a script */
extern SemaphoreHandle_t dap_wire;

void dory_engine_init(void);  /* before the scheduler */
void dory_engine_start(void); /* its tasks, once */

#endif
