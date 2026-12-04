/*
 * The MIT License (MIT)
 *
 * Copyright (c) 2021 Raspberry Pi (Trading) Ltd.
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in
 * all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
 * THE SOFTWARE.
 *
 */

#include <pico/stdlib.h>
#include <stdio.h>
#include <string.h>

#include <hardware/clocks.h>
#include <hardware/gpio.h>
#include <hardware/structs/iobank0.h>
#include <hardware/structs/padsbank0.h>

#include "probe_config.h"
#include "probe.h"
#include "tusb.h"

#define DIV_ROUND_UP(m, n)	(((m) + (n) - 1) / (n))

// Only want to set / clear one gpio per event so go up in powers of 2
enum _dbg_pins {
    DBG_PIN_WRITE = 1,
    DBG_PIN_WRITE_WAIT = 2,
    DBG_PIN_READ = 4,
    DBG_PIN_PKT = 8,
};

CU_REGISTER_DEBUG_PINS(probe_timing)

// Uncomment to enable debug
//CU_SELECT_DEBUG_PINS(probe_timing)

#define PROBE_BUF_SIZE 8192
struct _probe {
    // PIO offset
    uint offset;
    uint initted;
};

static struct _probe probe;

/* Dory (G6796): every wait on the SWD state machine is bounded. A state machine that stops taking commands (TX
 * FIFO full) or giving data (RX FIFO empty) for longer than any command could take is snapshotted into
 * probe_diag.last, reset to its command loop with both FIFOs empty, and the wait goes on: a read that lost its
 * command gives all ones, as a line nobody drives. Before this, such a stall left the DAP task spinning in the
 * SDK's blocking put with dap_wire held, and only a reboot got the probe back. probe_kick (set by the USB
 * task, main.c's vendor request) ends a wait at once the same way. */
struct probe_diag probe_diag;
volatile bool probe_kick;
uint32_t probe_trail[8];
uint32_t probe_trail_n;
static uint32_t stall_us = 20000;

bool probe_initted(void) { return probe.initted != 0; }

void probe_snapshot(uint32_t *w)
{
    pio_sm_hw_t *sm = &pio0->sm[PROBE_SM];
    w[0] = pio0->fstat;
    w[1] = pio0->fdebug;
    w[2] = sm->addr;
    w[3] = sm->instr;
    w[4] = sm->execctrl;
    w[5] = sm->pinctrl;
    w[6] = pio0->dbg_padoe;
    w[7] = pio0->dbg_padout;
    w[8] = (io_bank0_hw->io[PROBE_PIN_SWCLK].ctrl & 0xffff) | (io_bank0_hw->io[PROBE_PIN_SWDIO].ctrl << 16);
    w[9] = (pads_bank0_hw->io[PROBE_PIN_SWCLK] & 0xffff) | (pads_bank0_hw->io[PROBE_PIN_SWDIO] << 16);
    w[10] = pio0->input_sync_bypass;
    w[11] = probe_trail[(probe_trail_n - 1) & 7];
    w[12] = pio0->ctrl;
    w[13] = sm->clkdiv;
    w[14] = probe.initted | (probe.offset << 8);
    w[15] = time_us_32();
}

/* The state machine back at get_next_cmd with both FIFOs empty (the pins keep their directions; the next command
 * sets SWDIO's) */
void probe_sm_reset(void)
{
    pio_sm_set_enabled(pio0, PROBE_SM, false);
    pio_sm_clear_fifos(pio0, PROBE_SM);
    pio_sm_restart(pio0, PROBE_SM);
    pio_sm_clkdiv_restart(pio0, PROBE_SM);
    pio_sm_exec(pio0, PROBE_SM, pio_encode_jmp(probe.offset + probe_offset_get_next_cmd));
    pio_sm_set_enabled(pio0, PROBE_SM, true);
}

static void stalled(uint32_t where)
{
    probe_snapshot(probe_diag.last);
    for (int i = 0; i < 8; i++) probe_diag.trail[i] = probe_trail[(probe_trail_n + i) & 7];
    probe_diag.last_where = where | (probe_kick ? 0x100u : 0u);
    if (probe_kick) probe_diag.kicks++;
    else probe_diag.stalls++;
    probe_kick = false;
    /* a state machine that isn't set up (its program removed) is left alone: the wait is just given up */
    if (probe.initted) probe_sm_reset();
}

/* Waits for the FIFO flag `mask` in fstat to clear; false if the state machine was reset meanwhile */
static bool wait_fstat(uint32_t mask, uint32_t where)
{
    if (!(pio0->fstat & mask)) return true;
    uint32_t t0 = time_us_32();
    while (pio0->fstat & mask) {
        if (probe_kick || time_us_32() - t0 > stall_us) {
            stalled(where);
            return false;
        }
    }
    return true;
}

static inline void put(uint32_t w)
{
    if (!wait_fstat(1u << (PIO_FSTAT_TXFULL_LSB + PROBE_SM), 1) && !probe.initted) return;
    pio0->txf[PROBE_SM] = w;
}

static inline uint32_t get(void)
{
    if (!wait_fstat(1u << (PIO_FSTAT_RXEMPTY_LSB + PROBE_SM), 2)) return 0xffffffffu;
    return pio0->rxf[PROBE_SM];
}

void probe_set_swclk_freq(uint freq_khz) {
        uint clk_sys_freq_khz = clock_get_hz(clk_sys) / 1000;
        probe_info("Set swclk freq %dKHz sysclk %dkHz\n", freq_khz, clk_sys_freq_khz);
        // Round up (otherwise fast swclks get faster)
        uint32_t divider = (((clk_sys_freq_khz + freq_khz - 1)/ freq_khz) + 3) / 4;
        if (divider == 0)
            divider = 1;
        if (divider > 65535)
            divider = 65535;

        pio_sm_set_clkdiv_int_frac(pio0, PROBE_SM, divider, 0);
        /* the longest command is 256 bits of 4 PIO cycles; up to three can be ahead of a wait (the TX FIFO's four
         * words), so 4 x that, and 5 ms for the DAP task being preempted */
        stall_us = 5000u + (uint32_t)(((uint64_t)4u * 256u * 4u * divider * 1000000u) / clock_get_hz(clk_sys));
}

void probe_assert_reset(bool state)
{
#if defined(PROBE_PIN_RESET)
    /* Change the direction to out to drive pin to 0 or to in to emulate open drain */
    gpio_set_dir(PROBE_PIN_RESET, state == 0 ? GPIO_OUT : GPIO_IN);
#endif
}

int probe_reset_level(void)
{
#if defined(PROBE_PIN_RESET)
    return gpio_get(PROBE_PIN_RESET);
#else
    return 0;
#endif
}

typedef enum probe_pio_command {
    CMD_WRITE = 0,
    CMD_SKIP,
    CMD_TURNAROUND,
    CMD_READ
} probe_pio_command_t;

static inline uint32_t fmt_probe_command(uint bit_count, bool out_en, probe_pio_command_t cmd) {
    uint cmd_addr =
        cmd == CMD_WRITE      ? probe.offset + probe_offset_write_cmd :
        cmd == CMD_SKIP       ? probe.offset + probe_offset_get_next_cmd :
        cmd == CMD_TURNAROUND ? probe.offset + probe_offset_turnaround_cmd :
                                probe.offset + probe_offset_read_cmd;
    return ((bit_count - 1) & 0xff) | ((uint)out_en << 8) | (cmd_addr << 9);
}

/* Dory (G6796): with the port off (DAP_Disconnect, or never connected) the state machine is disabled and its
 * program removed, and CMSIS-DAP still lets a host send DAP_SWJ_Sequence or DAP_SWD_Sequence then: those used to
 * fill the TX FIFO of the stopped state machine and spin there for good. Now the wire calls do nothing while the
 * engine is off, as the pins are high-impedance anyway; a read gives all ones, an undriven line. */
#ifndef DORY_G6796_NO_GUARD
#define ENGINE_ON_OR(ret) do { if (!probe.initted) { probe_diag.off_calls++; return ret; } } while (0)
#else
#define ENGINE_ON_OR(ret) do { } while (0)
#endif

void probe_write_bits(uint bit_count, uint32_t data_byte) {
    ENGINE_ON_OR();
    DEBUG_PINS_SET(probe_timing, DBG_PIN_WRITE);
    put(fmt_probe_command(bit_count, true, CMD_WRITE));
    put(data_byte);
    probe_dump("Write %d bits 0x%x\n", bit_count, data_byte);
    // Return immediately so we can cue up the next command whilst this one runs
    DEBUG_PINS_CLR(probe_timing, DBG_PIN_WRITE);
}

void probe_hiz_clocks(uint bit_count) {
    ENGINE_ON_OR();
    put(fmt_probe_command(bit_count, false, CMD_TURNAROUND));
    put(0);
}

uint32_t probe_read_bits(uint bit_count) {
    ENGINE_ON_OR(0xffffffffu >> (32 - (bit_count < 32 ? bit_count : 32)));
    DEBUG_PINS_SET(probe_timing, DBG_PIN_READ);
    put(fmt_probe_command(bit_count, false, CMD_READ));
    uint32_t data = get();
    uint32_t data_shifted = data;
    if (bit_count < 32) {
        data_shifted = data >> (32 - bit_count);
    }

    probe_dump("Read %d bits 0x%x (shifted 0x%x)\n", bit_count, data, data_shifted);
    DEBUG_PINS_CLR(probe_timing, DBG_PIN_READ);
    return data_shifted;
}

static void probe_wait_idle() {
    pio0->fdebug = 1u << (PIO_FDEBUG_TXSTALL_LSB + PROBE_SM);
    uint32_t t0 = time_us_32();
    while (!(pio0->fdebug & (1u << (PIO_FDEBUG_TXSTALL_LSB + PROBE_SM)))) {
        if (probe_kick || time_us_32() - t0 > stall_us) {
            stalled(3);
            return;
        }
    }
}

/* Dory: the FI trigger's arm counts SWCLK edges, so it needs the wire quiet first (TXSTALL means the machine
 * has run everything queued and is waiting on the next command). Nothing is pushed, so no clocks come of it. */
void probe_drain(void) {
    if (!probe.initted) return;
    probe_wait_idle();
}

void probe_read_mode(void) {
    ENGINE_ON_OR();
    put(fmt_probe_command(0, false, CMD_SKIP));
    probe_wait_idle();
}

void probe_write_mode(void) {
    ENGINE_ON_OR();
    put(fmt_probe_command(0, true, CMD_SKIP));
    probe_wait_idle();
}

void probe_init() {
    if (!probe.initted) {
        probe_gpio_init();
        uint offset = pio_add_program(pio0, &probe_program);
        probe.offset = offset;

        pio_sm_config sm_config = probe_program_get_default_config(offset);
        probe_sm_init(&sm_config);
        pio_sm_init(pio0, PROBE_SM, offset, &sm_config);

        // Set up divisor
        probe_set_swclk_freq(1000);

        // Jump SM to command dispatch routine, and enable it
        pio_sm_exec(pio0, PROBE_SM, offset + probe_offset_get_next_cmd);
        pio_sm_set_enabled(pio0, PROBE_SM, 1);
        probe.initted = 1;
    }
}

void probe_deinit(void)
{
  if (probe.initted) {
    probe_read_mode();
    pio_sm_set_enabled(pio0, PROBE_SM, 0);
    pio_remove_program(pio0, &probe_program, probe.offset);

    probe_assert_reset(1);	// de-assert nRESET
    probe_gpio_deinit();
    probe.initted = 0;
  }
}
