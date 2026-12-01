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

#ifndef CDC_UART_H
#define CDC_UART_H

#include "probe_config.h"

/* Dory: one CDC-ACM port per hardware UART the board config names.
 * Port 0 is PROBE_UART_*, port 1 is PROBE_UART1_* when defined. */
#ifdef PROBE_UART1_INTERFACE
#define CDC_UART_PORTS 2
#else
#define CDC_UART_PORTS 1
#endif

/* ptr is the port number: (void *)0 or (void *)1. */
void cdc_thread(void *ptr);
void cdc_uart_init(void);
bool cdc_task(void);

extern TaskHandle_t uart_taskhandle[CDC_UART_PORTS];

/* Dory (docs/148 U1): the UART tap on Dory's interface (dory_engine.c), and what it asks of the ports */
#include <stdbool.h>
#include <stdint.h>
void dory_tap_put(uint8_t port, const uint8_t *d, uint32_t n);
void cdc_uart_baud(uint8_t itf, uint32_t baud);
uint32_t cdc_uart_send(uint8_t itf, const uint8_t *d, uint32_t n);
void cdc_uart_loopback(uint8_t itf, bool on);
bool dory_tap_on(uint8_t port);
void cdc_uart_tap_changed(uint8_t mask);

#endif