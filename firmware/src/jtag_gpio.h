/*
 * Copyright (c) 2026 Dulse
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * Licensed under the Apache License, Version 2.0 (the License); you may
 * not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 * www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an AS IS BASIS, WITHOUT
 * WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

/*
 * Dory: JTAG on plain GPIO, for ARM's bit-banged JTAG_DP.c (dulse-design docs/141 §141.4, the
 * P1 first step; PIO JTAG replaces it later, the way sw_dp_pio.c replaced SW_DP.c for SWD).
 *
 * TCK and TMS are the SWD pins (PROBE_PIN_SWCLK, PROBE_PIN_SWDIO), as on an ARM 10-pin or 20-pin
 * header. TDI and TDO are PROBE_PIN_TDI and PROBE_PIN_TDO. While JTAG is connected the four pins
 * are SIO GPIO, not PIO; DAP_Connect(SWD) gives SWCLK and SWDIO back to the PIO SWD engine and
 * leaves TDI high-impedance.
 */

#ifndef JTAG_GPIO_H_
#define JTAG_GPIO_H_

#include <stdbool.h>
#include "hardware/gpio.h"
#include "hardware/sync.h"
#include "hardware/structs/sio.h"
#include "probe_config.h"

#if defined(PROBE_PIN_TDI) && defined(PROBE_PIN_TDO)
#define PROBE_JTAG 1
#else
#define PROBE_JTAG 0
#endif

#if PROBE_JTAG

extern volatile bool jtag_gpio_active;

static inline void jtag_gpio_init(void)
{
#if defined(PROBE_PIN_RESET)
    /* Same as the SWD side: pull up, input, to emulate an open-drain reset */
    gpio_pull_up(PROBE_PIN_RESET);
    gpio_init(PROBE_PIN_RESET);
#endif
    /* TCK, TMS, TDI: outputs, high (the CMSIS-DAP PORT_JTAG_SETUP contract) */
    gpio_init(PROBE_PIN_SWCLK);
    gpio_put(PROBE_PIN_SWCLK, 1);
    gpio_set_dir(PROBE_PIN_SWCLK, GPIO_OUT);
    gpio_init(PROBE_PIN_SWDIO);
    gpio_put(PROBE_PIN_SWDIO, 1);
    gpio_set_dir(PROBE_PIN_SWDIO, GPIO_OUT);
    gpio_init(PROBE_PIN_TDI);
    gpio_put(PROBE_PIN_TDI, 1);
    gpio_set_dir(PROBE_PIN_TDI, GPIO_OUT);
    /* TDO: input, pulled up, so an open chain reads all ones (no device) */
    gpio_init(PROBE_PIN_TDO);
    gpio_pull_up(PROBE_PIN_TDO);
    jtag_gpio_active = true;
}

/* JTAG shifts on pio1, src/jtag_pio.c (the clock and the pin hand-over are described there). half is clock_delay,
 * or 0 at the fast clock. */
#define DORY_JTAG_SEQUENCE_FAST 1
#include <stdint.h>

/* JTAG_Sequence: at most 64 bits with TMS held; tdo NULL: nothing kept */
void dory_jtag_sequence_fast(uint32_t n, bool tms, const uint8_t *tdi, uint8_t *tdo, uint32_t half);

/* Around the sequences of one DAP_JTAG_Sequence command (DAP.c): the PIO set up once and the pins handed
 * back to SIO once, at the levels the last sequence left (TCK high, TDI its last bit) */
void dory_jtag_batch_begin(uint32_t half);
void dory_jtag_batch_end(void);

/* A whole DAP_JTAG_Sequence command (request after the ID byte, response after the status byte) as one PIO
 * stream with TMS on the PIO too (src/jtag_ms.h). Returns DAP.c's (request bytes << 16 | response bytes), the
 * count and status bytes included, or 0 when it can't (TCK among the pins between TMS and TDI, the program
 * memory full, a command too long): then DAP.c does it a sequence at a time */
uint32_t dory_jtag_sequences(const uint8_t *request, uint8_t *response, uint32_t half);

/* ARM's JTAG_IR / JTAG_Transfer / JTAG_ReadIDCode / JTAG_WriteAbort (JTAG_DP.c) on the PIO, scan for scan.
 * dory_jtag_transfer stops after the Run-Test/Idle TCK; the idle cycles are dory_jtag_idle. */
void dory_jtag_ir(uint32_t ir, uint32_t before, uint32_t len, uint32_t after, uint32_t half);
uint8_t dory_jtag_transfer(uint32_t request, uint32_t *data, uint32_t index, uint32_t count, uint32_t half);
void dory_jtag_idle(uint32_t n, uint32_t half);
uint32_t dory_jtag_read_idcode(uint32_t index, uint32_t half);
void dory_jtag_write_abort(uint32_t data, uint32_t index, uint32_t count, uint32_t half);

/* One DR scan of len >= 1 bits, Run-Test/Idle to Run-Test/Idle, on one PIO set-up: TDI from tdi, the captured
 * bits into tdo (both packed LSB first, ceil(len / 32) words) */
void dory_jtag_dr_scan(uint32_t len, const uint32_t *tdi, uint32_t *tdo, uint32_t half);

/* DAP interface says all pins have to be High-Z when disabled */
static inline void jtag_gpio_deinit(void)
{
    if (!jtag_gpio_active)
        return;
#if defined(PROBE_PIN_RESET)
    gpio_set_dir(PROBE_PIN_RESET, GPIO_IN);
    gpio_deinit(PROBE_PIN_RESET);
    gpio_disable_pulls(PROBE_PIN_RESET);
#endif
    gpio_deinit(PROBE_PIN_SWCLK);
    gpio_deinit(PROBE_PIN_SWDIO);
    gpio_deinit(PROBE_PIN_TDI);
    gpio_deinit(PROBE_PIN_TDO);
    gpio_disable_pulls(PROBE_PIN_SWCLK);
    gpio_disable_pulls(PROBE_PIN_SWDIO);
    gpio_disable_pulls(PROBE_PIN_TDI);
    gpio_disable_pulls(PROBE_PIN_TDO);
    jtag_gpio_active = false;
}

#endif /* PROBE_JTAG */

#endif /* JTAG_GPIO_H_ */
