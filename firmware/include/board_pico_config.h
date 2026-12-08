/*
 * The MIT License (MIT)
 *
 * Copyright (c) 2023 Raspberry Pi (Trading) Ltd.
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

#ifndef BOARD_PICO_CONFIG_H_
#define BOARD_PICO_CONFIG_H_

#define PROBE_IO_RAW
#define PROBE_CDC_UART

// PIO config
#define PROBE_SM 0
#define PROBE_PIN_OFFSET 2
// Dory: the debug pins can move at run time (dory_engine.c PINMAP, docs/142 3.2: finding swapped wires),
// so the code reads them from variables; the defaults are the pins the board is wired for, and the binary
// info (probe_config.c) shows those.
#define PROBE_PIN_SWCLK_DEFAULT 2
#define PROBE_PIN_SWDIO_DEFAULT 3
#define PROBE_PIN_TDI_DEFAULT 6
#define PROBE_PIN_TDO_DEFAULT 7
#ifndef __ASSEMBLER__
#include <stdint.h>
extern volatile uint8_t dory_pin_swclk, dory_pin_swdio, dory_pin_tdi, dory_pin_tdo;
#endif
#define PROBE_PIN_SWCLK (dory_pin_swclk)
#define PROBE_PIN_SWDIO (dory_pin_swdio)
// JTAG (on GPIO, src/jtag_gpio.h). TCK and TMS are SWCLK and SWDIO.
#define PROBE_PIN_TDI (dory_pin_tdi)
#define PROBE_PIN_TDO (dory_pin_tdo)
// Target reset config
#define PROBE_PIN_RESET 1

// Dory: the FI trigger (DORY-NEXT.md, Q1 decided 2026-12-03). GP14 is physical pin 19 with a GND on pin 18
// beside it, which is the return a coax pigtail wants; GP15 is the trigger in, for a later mode. Neither is
// used by anything else, and GP14 is channel A of PWM slice 7 if the PIO pair ever has to give way.
#define PROBE_PIN_TRIG 14
#define PROBE_PIN_TRIGIN 15

// UART config
#define PROBE_UART_TX 4
#define PROBE_UART_RX 5
#define PROBE_UART_INTERFACE uart1
#define PROBE_UART_BAUDRATE 115200

// Dory: the second target UART, CDC port 1 (dulse-design docs/141 §141.3).
// UART0 on GP12/GP13: GP0/GP1 are out, GP1 being the target reset.
#define PROBE_UART1_TX 12
#define PROBE_UART1_RX 13
#define PROBE_UART1_INTERFACE uart0
#define PROBE_UART1_BAUDRATE 115200

#define PROBE_USB_CONNECTED_LED 25

#if defined(RASPBERRYPI_PICO2)
#define PROBE_PRODUCT_STRING "Dory on Pico 2 (CMSIS-DAP)"
#else
#define PROBE_PRODUCT_STRING "Dory on Pico (CMSIS-DAP)"
#endif

#endif
