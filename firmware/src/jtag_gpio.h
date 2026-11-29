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

/* JTAG_Sequence on pio1 (src/jtag_seq.pio): TCK and TDI handed to the PIO for the sequence and back to SIO after,
 * at the levels the PIO left (TCK high), so DAP_Transfer's bit-banged JTAG path finds them as it expects. TMS stays
 * on SIO. clock_delay (CPU cycles a half period, DAP.c) sets the PIO clock: TCK = clk_sys / (4 div), with
 * div = ceil((clock_delay + 1) / 2): a 20 MHz request is 18.75 MHz on a 150 MHz Pico 2, 10 MHz is 9.375. tdo NULL: nothing kept. At most 64 bits (CMSIS-DAP's limit for one sequence),
 * so the FIFOs (4 deep) never fill. */
#define DORY_JTAG_SEQUENCE_FAST 1
#include "hardware/pio.h"
#include "jtag_seq.pio.h"

static inline void dory_jtag_sequence_fast(uint32_t n, bool tms, const uint8_t *tdi, uint8_t *tdo, uint32_t half)
{
    static int sm = -1;
    static uint offset;
    const PIO pio = pio1;
    if (sm < 0) {
        sm = pio_claim_unused_sm(pio, true);
        offset = pio_add_program(pio, &jtag_seq_program);
    }
    const uint tck = PROBE_PIN_SWCLK, tdi_pin = PROBE_PIN_TDI, tdo_pin = PROBE_PIN_TDO;
    if (tms) sio_hw->gpio_set = 1u << PROBE_PIN_SWDIO;
    else sio_hw->gpio_clr = 1u << PROBE_PIN_SWDIO;
    jtag_seq_program_init(pio, sm, offset, tck, tdi_pin, tdo_pin);
    /* DAP.c: half = CPU/2 / f - 1 cycles, so f = CPU / (2 (half + 1)); 4 PIO cycles a bit: div = ceil((half + 1) / 2) */
    uint32_t div = (half + 2) / 2;
    if (div < 1) div = 1;
    pio_sm_set_clkdiv_int_frac(pio, sm, div > 65535 ? 65535 : div, 0);
    /* at the fast dividers, TDO through the 2-cycle input synchroniser is the TDO of 13 ns before the rising
     * edge, too soon after the falling edge for the target's new bit (at div 2 the chain read one bit late,
     * 0x974008EF for 0x4BA00477); bypassed, the sample is the pin as TCK rises (as SWDIO's at 37.5 MHz, INSYNC) */
    if (div <= 4) hw_set_bits(&pio->input_sync_bypass, 1u << tdo_pin);
    else hw_clear_bits(&pio->input_sync_bypass, 1u << tdo_pin);
    /* the PIO's own copies of the pins start where SIO has them: TCK high, TDI as it is */
    pio_sm_set_pins_with_mask(pio, sm, (1u << tck) | (gpio_get(tdi_pin) ? 1u << tdi_pin : 0), (1u << tck) | (1u << tdi_pin));
    pio_sm_set_pindirs_with_mask(pio, sm, (1u << tck) | (1u << tdi_pin), (1u << tck) | (1u << tdi_pin));
    gpio_set_function(tck, GPIO_FUNC_PIO1);
    gpio_set_function(tdi_pin, GPIO_FUNC_PIO1);
    pio_sm_set_enabled(pio, sm, true);
    uint32_t w[2] = {0, 0};
    for (uint32_t i = 0; i < (n + 7) / 8; i++) w[i / 4] |= (uint32_t)tdi[i] << (8 * (i % 4));
    pio_sm_put_blocking(pio, sm, n - 1);
    pio_sm_put_blocking(pio, sm, w[0]);
    if (n > 32) pio_sm_put_blocking(pio, sm, w[1]);
    uint32_t r[3] = {0, 0, 0};
    for (uint32_t k = 0; k < n / 32 + 1; k++) r[k] = pio_sm_get_blocking(pio, sm);
    /* the partial word's bits are at the top of it */
    uint32_t rem = n % 32;
    if (rem) r[n / 32] >>= (32 - rem);
    /* back to SIO at the PIO's last levels: TCK high, TDI the last bit */
    bool last_tdi = (tdi[(n - 1) >> 3] >> ((n - 1) & 7)) & 1;
    if (last_tdi) sio_hw->gpio_set = 1u << tdi_pin;
    else sio_hw->gpio_clr = 1u << tdi_pin;
    sio_hw->gpio_set = 1u << tck;
    gpio_set_function(tck, GPIO_FUNC_SIO);
    gpio_set_function(tdi_pin, GPIO_FUNC_SIO);
    pio_sm_set_enabled(pio, sm, false);
    if (tdo)
        for (uint32_t i = 0; i < (n + 7) / 8; i++) tdo[i] = (uint8_t)(r[i / 4] >> (8 * (i % 4)));
}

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
