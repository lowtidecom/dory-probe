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

/*
 * Dory: the bridge is per port. Port 0 is the debugprobe port (PROBE_UART_*,
 * with autobaud, the LEDs and the optional flow-control and DTR pins). Port 1,
 * when the board defines PROBE_UART1_*, is a second plain bridge on the other
 * hardware UART, on its own CDC interface and its own task. Each port's state
 * lives in a cdc_port_t so the two never share a buffer or a break timer.
 */

#include <pico/stdlib.h>
#include "FreeRTOS.h"
#include "task.h"
#include "tusb.h"
#include "autobaud.h"

#include "probe_config.h"
#include "cdc_uart.h"

TaskHandle_t uart_taskhandle[CDC_UART_PORTS];

typedef struct {
    uart_inst_t *uart;
    uint tx_pin;
    uint rx_pin;
    uint32_t default_baud;
    TickType_t last_wake;
    TickType_t interval;
    volatile TickType_t break_expiry;
    volatile bool timed_break;
    int was_connected;
    uint cdc_tx_oe;
    /* Max 1 FIFO worth of data */
    uint8_t tx_buf[32];
    uint8_t rx_buf[32];
} cdc_port_t;

static cdc_port_t ports[CDC_UART_PORTS] = {
    { .uart = PROBE_UART_INTERFACE, .tx_pin = PROBE_UART_TX, .rx_pin = PROBE_UART_RX,
      .default_baud = PROBE_UART_BAUDRATE, .interval = 100 },
#if CDC_UART_PORTS > 1
    { .uart = PROBE_UART1_INTERFACE, .tx_pin = PROBE_UART1_TX, .rx_pin = PROBE_UART1_RX,
      .default_baud = PROBE_UART1_BAUDRATE, .interval = 100 },
#endif
};

/* The LEDs follow port 0 only. */
// Actually s^-1 so 25ms
#define DEBOUNCE_MS 40
static uint debounce_ticks = 5;

#ifdef PROBE_UART_TX_LED
static volatile uint tx_led_debounce;
#endif

#ifdef PROBE_UART_RX_LED
static uint rx_led_debounce;
#endif

static BaudInfo_t baud_info;

void cdc_uart_init(void) {
    for (uint i = 0; i < CDC_UART_PORTS; i++) {
        cdc_port_t *p = &ports[i];
        gpio_set_function(p->tx_pin, GPIO_FUNC_UART);
        gpio_set_function(p->rx_pin, GPIO_FUNC_UART);
        gpio_set_pulls(p->tx_pin, 1, 0);
        gpio_set_pulls(p->rx_pin, 1, 0);
        uart_init(p->uart, p->default_baud);
    }

#ifdef PROBE_UART_TX_LED
    tx_led_debounce = 0;
    gpio_init(PROBE_UART_TX_LED);
    gpio_set_dir(PROBE_UART_TX_LED, GPIO_OUT);
#endif
#ifdef PROBE_UART_RX_LED
    rx_led_debounce = 0;
    gpio_init(PROBE_UART_RX_LED);
    gpio_set_dir(PROBE_UART_RX_LED, GPIO_OUT);
#endif

#ifdef PROBE_UART_HWFC
    /* HWFC implies that hardware flow control is implemented and the
     * UART operates in "full-duplex" mode (See USB CDC PSTN120 6.3.12).
     * Default to pulling in the active direction, so an unconnected CTS
     * behaves the same as if CTS were not enabled. */
    gpio_set_pulls(PROBE_UART_CTS, 0, 1);
    gpio_set_function(PROBE_UART_RTS, GPIO_FUNC_UART);
    gpio_set_function(PROBE_UART_CTS, GPIO_FUNC_UART);
    uart_set_hw_flow(PROBE_UART_INTERFACE, true, true);
#else
#ifdef PROBE_UART_RTS
    gpio_init(PROBE_UART_RTS);
    gpio_set_dir(PROBE_UART_RTS, GPIO_OUT);
    gpio_put(PROBE_UART_RTS, 1);
#endif
#endif

#ifdef PROBE_UART_DTR
    gpio_init(PROBE_UART_DTR);
    gpio_set_dir(PROBE_UART_DTR, GPIO_OUT);
    gpio_put(PROBE_UART_DTR, 1);
#endif
}

static bool cdc_port_task(uint8_t itf)
{
    cdc_port_t *p = &ports[itf];
    uint rx_len = 0;
    bool keep_alive = false;
    bool leds = (itf == 0);
    (void)leds;

    // Consume uart fifo regardless even if not connected
    while(uart_is_readable(p->uart) && (rx_len < sizeof(p->rx_buf))) {
        p->rx_buf[rx_len++] = uart_getc(p->uart);
    }
    /* Dory: the same bytes to the UART tap on Dory's interface (docs/148 U1), whether or not the COM port is open */
    dory_tap_put(itf, p->rx_buf, rx_len);

    if (tud_cdc_n_connected(itf)) {
        p->was_connected = 1;
        int written = 0;
        /* Implicit overflow if we don't write all the bytes to the host.
         * Also throw away bytes if we can't write... */
        if (rx_len) {
#ifdef PROBE_UART_RX_LED
          if (leds) {
            gpio_put(PROBE_UART_RX_LED, 1);
            rx_led_debounce = debounce_ticks;
          }
#endif
          written = MIN(tud_cdc_n_write_available(itf), rx_len);
          if (rx_len > written)
              p->cdc_tx_oe++;

          if (written > 0) {
            tud_cdc_n_write(itf, p->rx_buf, written);
            tud_cdc_n_write_flush(itf);
          }
        } else {
#ifdef PROBE_UART_RX_LED
          if (leds) {
            if (rx_led_debounce)
              rx_led_debounce--;
            else
              gpio_put(PROBE_UART_RX_LED, 0);
          }
#endif
        }

      /* Reading from a firehose and writing to a FIFO. */
      size_t watermark = MIN(tud_cdc_n_available(itf), sizeof(p->tx_buf));
      if (watermark > 0) {
        size_t tx_len;
#ifdef PROBE_UART_TX_LED
        if (leds) {
          gpio_put(PROBE_UART_TX_LED, 1);
          tx_led_debounce = debounce_ticks;
        }
#endif
        /* Batch up to half a FIFO of data - don't clog up on RX */
        watermark = MIN(watermark, 16);
        tx_len = tud_cdc_n_read(itf, p->tx_buf, watermark);
        uart_write_blocking(p->uart, p->tx_buf, tx_len);
      } else {
#ifdef PROBE_UART_TX_LED
        if (leds) {
          if (tx_led_debounce)
            tx_led_debounce--;
          else
            gpio_put(PROBE_UART_TX_LED, 0);
        }
#endif
      }
      /* Pending break handling */
      if (p->timed_break) {
        if (((int)p->break_expiry - (int)xTaskGetTickCount()) < 0) {
          p->timed_break = false;
          uart_set_break(p->uart, false);
#ifdef PROBE_UART_TX_LED
          if (leds)
            tx_led_debounce = 0;
#endif
        } else {
          keep_alive = true;
        }
      }
    } else if (p->was_connected) {
      tud_cdc_n_write_clear(itf);
      uart_set_break(p->uart, false);
      p->timed_break = false;
      p->was_connected = 0;
#ifdef PROBE_UART_TX_LED
      if (leds)
        tx_led_debounce = 0;
#endif
      p->cdc_tx_oe = 0;
    }
    return keep_alive;
}

/* The single-loop (THREADED == 0) path in main.c polls every port. */
bool cdc_task(void)
{
    bool keep_alive = false;
    for (uint8_t i = 0; i < CDC_UART_PORTS; i++)
        keep_alive |= cdc_port_task(i);
    return keep_alive;
}

static void cdc_uart_set_baudrate(uint8_t itf, uint32_t baudrate) {
  cdc_port_t *p = &ports[itf];
  /* Set the tick thread interval to the amount of time it takes to
   * fill up half a FIFO. Millis is too coarse for integer divide.
   */
  uint32_t micros = (1000 * 1000 * 16 * 10) / MAX(baudrate, 1);
  p->interval = MAX(1, micros / ((1000 * 1000) / configTICK_RATE_HZ));
  if (itf == 0)
    debounce_ticks = MAX(1, configTICK_RATE_HZ / (p->interval * DEBOUNCE_MS));
  probe_info("Port %u: new baud rate %ld micros %ld interval %lu\n",
              itf, baudrate, micros, p->interval);
  uart_deinit(p->uart);
  tud_cdc_n_write_clear(itf);
  tud_cdc_n_read_flush(itf);

  uart_init(p->uart, baudrate);
}

/* Dory (docs/148 U1): the tap's baud, sends and loopback, from Dory's interface (dory_engine.c) */
void cdc_uart_baud(uint8_t itf, uint32_t baud)
{
  if (itf >= CDC_UART_PORTS) return;
  cdc_uart_set_baudrate(itf, baud);
  uart_set_format(ports[itf].uart, 8, 1, UART_PARITY_NONE);
}

uint32_t cdc_uart_send(uint8_t itf, const uint8_t *d, uint32_t n)
{
  if (itf >= CDC_UART_PORTS) return 0;
  /* only what the FIFO takes now: Dory's receive task mustn't wait on the line */
  uint32_t k = 0;
  while (k < n && uart_is_writable(ports[itf].uart))
    uart_putc_raw(ports[itf].uart, d[k++]);
  return k;
}

/* The tap went on or off: a port it reads keeps its polling task running with no terminal on the COM port */
void cdc_uart_tap_changed(uint8_t mask)
{
  for (uint8_t i = 0; i < CDC_UART_PORTS; i++) {
    if (!uart_taskhandle[i]) continue;
    if (mask & (1u << i)) vTaskResume(uart_taskhandle[i]);
    else if (!tud_cdc_n_connected(i)) vTaskSuspend(uart_taskhandle[i]);
  }
}

void cdc_uart_loopback(uint8_t itf, bool on)
{
  if (itf >= CDC_UART_PORTS) return;
  if (on) hw_set_bits(&uart_get_hw(ports[itf].uart)->cr, UART_UARTCR_LBE_BITS);
  else hw_clear_bits(&uart_get_hw(ports[itf].uart)->cr, UART_UARTCR_LBE_BITS);
}

/* ptr is the port number, cast: (void *)0 or (void *)1. */
void cdc_thread(void *ptr)
{
  uint8_t itf = (uint8_t)(uintptr_t)ptr;
  cdc_port_t *p = &ports[itf];
  BaseType_t delayed;
  p->last_wake = xTaskGetTickCount();
  bool keep_alive;
  /* Threaded with a polling interval that scales according to linerate */
  while (1) {
    keep_alive = cdc_port_task(itf);
    if (!keep_alive) {
      delayed = xTaskDelayUntil(&p->last_wake, p->interval);
      if (delayed == pdFALSE)
        p->last_wake = xTaskGetTickCount();
      /* Autobaud watches port 0's RX pin only. */
      if (itf == 0 && autobaud_running) {
        // Receive baud information from autobaud thread
        if (xQueueReceive(baudQueue, &baud_info, 0) == pdTRUE) {
          cdc_uart_set_baudrate(0, baud_info.baud);
          // Assume 8N1
          uart_set_format(p->uart, 8, 1, UART_PARITY_NONE);
        }
      }
    }
  }
}

void tud_cdc_line_coding_cb(uint8_t itf, cdc_line_coding_t const* line_coding)
{
  if (itf >= CDC_UART_PORTS)
    return;
  cdc_port_t *p = &ports[itf];
  if (itf == 0) {
    if (line_coding->bit_rate == MAGIC_BAUD) {
      if (!autobaud_running)
        autobaud_start();
      return;
    }
    else if (autobaud_running) {
      autobaud_wait_stop();
    }
  }
  uart_parity_t parity;
  uint data_bits, stop_bits;

  /* Modifying state, so park the thread before changing it. */
  if (tud_cdc_n_connected(itf))
    vTaskSuspend(uart_taskhandle[itf]);

  cdc_uart_set_baudrate(itf, line_coding->bit_rate);

  switch (line_coding->parity) {
  case CDC_LINE_CODING_PARITY_ODD:
    parity = UART_PARITY_ODD;
    break;
  case CDC_LINE_CODING_PARITY_EVEN:
    parity = UART_PARITY_EVEN;
    break;
  default:
    probe_info("invalid parity setting %u\n", line_coding->parity);
    /* fallthrough */
  case CDC_LINE_CODING_PARITY_NONE:
    parity = UART_PARITY_NONE;
    break;
  }

  switch (line_coding->data_bits) {
  case 5:
  case 6:
  case 7:
  case 8:
    data_bits = line_coding->data_bits;
    break;
  default:
    probe_info("invalid data bits setting: %u\n", line_coding->data_bits);
    data_bits = 8;
    break;
  }

  /* The PL011 only supports 1 or 2 stop bits. 1.5 stop bits is translated to 2,
   * which is safer than the alternative. */
  switch (line_coding->stop_bits) {
  case CDC_LINE_CONDING_STOP_BITS_1_5:
  case CDC_LINE_CONDING_STOP_BITS_2:
    stop_bits = 2;
  break;
  default:
    probe_info("invalid stop bits setting: %u\n", line_coding->stop_bits);
    /* fallthrough */
  case CDC_LINE_CONDING_STOP_BITS_1:
    stop_bits = 1;
  break;
  }

  uart_set_format(p->uart, data_bits, stop_bits, parity);
  /* Windows likes to arbitrarily set/get line coding after dtr/rts changes, so
   * don't resume if we shouldn't */
  if(tud_cdc_n_connected(itf))
    vTaskResume(uart_taskhandle[itf]);
}

void tud_cdc_line_state_cb(uint8_t itf, bool dtr, bool rts)
{
  if (itf >= CDC_UART_PORTS)
    return;
  if (itf == 0) {
#ifdef PROBE_UART_RTS
    gpio_put(PROBE_UART_RTS, !rts);
#endif
#ifdef PROBE_UART_DTR
    gpio_put(PROBE_UART_DTR, !dtr);
#endif
  }
  (void)rts;

  /* CDC drivers use linestate as a bodge to activate/deactivate the interface.
   * Resume our UART polling on activate, stop on deactivate (Dory: not while the tap reads this port) */
  if (!dtr && !dory_tap_on(itf)) {
    vTaskSuspend(uart_taskhandle[itf]);
    if (itf == 0) {
#ifdef PROBE_UART_RX_LED
      gpio_put(PROBE_UART_RX_LED, 0);
      rx_led_debounce = 0;
#endif
#ifdef PROBE_UART_TX_LED
      gpio_put(PROBE_UART_TX_LED, 0);
      tx_led_debounce = 0;
#endif
    }
  } else
    vTaskResume(uart_taskhandle[itf]);
}

void tud_cdc_send_break_cb(uint8_t itf, uint16_t wValue) {
  if (itf >= CDC_UART_PORTS)
    return;
  cdc_port_t *p = &ports[itf];
  bool leds = (itf == 0);
  (void)leds;
  switch(wValue) {
    case 0:
    uart_set_break(p->uart, false);
    p->timed_break = false;
#ifdef PROBE_UART_TX_LED
    if (leds)
      tx_led_debounce = 0;
#endif
    break;
    case 0xffff:
    uart_set_break(p->uart, true);
    p->timed_break = false;
#ifdef PROBE_UART_TX_LED
    if (leds) {
      gpio_put(PROBE_UART_TX_LED, 1);
      tx_led_debounce = 1 << 30;
    }
#endif
    break;
    default:
    uart_set_break(p->uart, true);
    p->timed_break = true;
#ifdef PROBE_UART_TX_LED
    if (leds) {
      gpio_put(PROBE_UART_TX_LED, 1);
      tx_led_debounce = 1 << 30;
    }
#endif
    p->break_expiry = xTaskGetTickCount() + (wValue * (configTICK_RATE_HZ / 1000));
    break;
  }
}
