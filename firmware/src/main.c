/*
 * The MIT License (MIT)
 *
 * Copyright (c) 2021 Raspberry Pi (Trading) Ltd.
 * Copyright (c) 2021 Peter Lawrence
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

#include "FreeRTOS.h"
#include "task.h"

#include <pico/stdlib.h>
#include <stdio.h>
#include <string.h>

#if PICO_SDK_VERSION_MAJOR >= 2
#include "bsp/board_api.h"
#else
#include "bsp/board.h"
#endif
#include "tusb.h"

#include "probe_config.h"
#include "probe.h"
#include "cdc_uart.h"
#include "autobaud.h"
#include "get_serial.h"
#include "tusb_edpt_handler.h"
#include "dory_engine.h"
#include "dory_button.h"
#include "dory_lock.h"
#include "DAP.h"
#include "hardware/structs/usb.h"

// UART1 for debugprobe to target device (CDC port 0).
// Dory: UART0 is the second target port (CDC port 1) when the board config
// defines PROBE_UART1_*; the probe's own debug printf then has no UART.

static uint8_t TxDataBuffer[CFG_TUD_HID_EP_BUFSIZE];
static uint8_t RxDataBuffer[CFG_TUD_HID_EP_BUFSIZE];

#define THREADED 1

#define UART_TASK_PRIO (tskIDLE_PRIORITY + 3)
#define TUD_TASK_PRIO  (tskIDLE_PRIORITY + 2)
#define DAP_TASK_PRIO  (tskIDLE_PRIORITY + 1)

#define AUTOBAUD_TASK_PRIO  (tskIDLE_PRIORITY + 1)

TaskHandle_t dap_taskhandle, tud_taskhandle, mon_taskhandle;

static int was_configured;

void dev_mon(void *ptr)
{
    uint32_t sof[3];
    int i = 0;
    TickType_t wake;
    wake = xTaskGetTickCount();
    do {
        /* ~5 SOF events per tick */
        xTaskDelayUntil(&wake, 100);
        if (tud_connected() && !tud_suspended()) {
            sof[i++] = usb_hw->sof_rd & USB_SOF_RD_BITS;
            i = i % 3;
        } else {
            for (i = 0; i < 3; i++)
                sof[i] = 0;
        }
        if ((sof[0] | sof[1] | sof[2]) != 0) {
            if ((sof[0] == sof[1]) && (sof[1] == sof[2])) {
                probe_info("Watchdog timeout! Resetting USBD\n");
                /* uh oh, signal disconnect (implicitly resets the controller) */
                tud_deinit(0);
                /* Make sure the port got the message */
                xTaskDelayUntil(&wake, 1);
                tud_init(0);
            }
        }
    } while (1);
}

void tud_event_hook_cb(uint8_t rhport, uint32_t eventid, bool in_isr)
{
  (void) rhport;
  (void) eventid;
  BaseType_t blah;
  if (in_isr) {
    xTaskNotifyFromISR(tud_taskhandle, 0, 0, &blah);
  } else {
    xTaskNotify(tud_taskhandle, 0, 0);
  }
}

void tud_unmount_cb(void);

void usb_thread(void *ptr)
{
  uint32_t cmd;
#ifdef PROBE_USB_CONNECTED_LED
    gpio_init(PROBE_USB_CONNECTED_LED);
    gpio_set_dir(PROBE_USB_CONNECTED_LED, GPIO_OUT);
#endif
    TickType_t wake;
    wake = xTaskGetTickCount();
    do {
        tud_task();
#ifdef PROBE_USB_CONNECTED_LED
        if (dory_led >= 0)
            gpio_put(PROBE_USB_CONNECTED_LED, dory_led); /* the lock's raise prompt */
        else if (!gpio_get(PROBE_USB_CONNECTED_LED) && tud_ready())
            gpio_put(PROBE_USB_CONNECTED_LED, 1);
        else
            gpio_put(PROBE_USB_CONNECTED_LED, 0);
#endif
        // implied bus-reset detection
        if (!tud_connected() && was_configured)
            tud_unmount_cb();

        // If suspended or disconnected, unconditional delay for 1ms (20 ticks)
        if (tud_suspended() || !tud_connected())
            xTaskDelayUntil(&wake, 20);
        // Go to sleep if nothing to do
        else if (!tud_task_event_ready())
          xTaskNotifyWait(0, 0xFFFFFFFFu, &cmd, 1);

    } while (1);
}

// Workaround API change in 0.13
#if (TUSB_VERSION_MAJOR == 0) && (TUSB_VERSION_MINOR <= 12)
#define tud_vendor_flush(x) ((void)0)
#endif

int main(void) {
    // Declare pins in binary information
    bi_decl_config();

    board_init();
    usb_serial_init();
    cdc_uart_init();
    tusb_init();
#if CDC_UART_PORTS == 1
    stdio_uart_init();
#endif

    DAP_Setup();
    dory_engine_init();
    dory_lock_init();

    probe_info("Welcome to debugprobe!\n");

    if (THREADED) {
        xTaskCreate(usb_thread, "TUD", configMINIMAL_STACK_SIZE, NULL, TUD_TASK_PRIO, &tud_taskhandle);
#if (configNUMBER_OF_CORES > 1)
        vTaskCoreAffinitySet(tud_taskhandle, (1 << 0));
#endif
#if PICO_RP2040
        xTaskCreate(dev_mon, "WDOG", configMINIMAL_STACK_SIZE, NULL, TUD_TASK_PRIO, &mon_taskhandle);
#if (configNUMBER_OF_CORES > 1)
        vTaskCoreAffinitySet(mon_taskhandle, (1 << 0));
#endif
#endif
        dory_engine_start();
        dory_button_start();
        dory_lock_start();
        vTaskStartScheduler();
    }

    while (!THREADED) {
        tud_task();
        cdc_task();

#if (PROBE_DEBUG_PROTOCOL == PROTO_DAP_V2)
        if (tud_vendor_available()) {
            uint32_t resp_len;
            tud_vendor_read(RxDataBuffer, sizeof(RxDataBuffer));
            resp_len = DAP_ProcessCommand(RxDataBuffer, TxDataBuffer);
            tud_vendor_write(TxDataBuffer, resp_len);
        }
#endif
    }

    return 0;
}

uint16_t tud_hid_get_report_cb(uint8_t itf, uint8_t report_id, hid_report_type_t report_type, uint8_t* buffer, uint16_t reqlen)
{
  // TODO not Implemented
  (void) itf;
  (void) report_id;
  (void) report_type;
  (void) buffer;
  (void) reqlen;

  return 0;
}

void tud_hid_set_report_cb(uint8_t itf, uint8_t report_id, hid_report_type_t report_type, uint8_t const* RxDataBuffer, uint16_t bufsize)
{
  uint32_t response_size = TU_MIN(CFG_TUD_HID_EP_BUFSIZE, bufsize);

  // This doesn't use multiple report and report ID
  (void) itf;
  (void) report_id;
  (void) report_type;

  DAP_ProcessCommand(RxDataBuffer, TxDataBuffer);

  tud_hid_report(0, TxDataBuffer, response_size);
}

#if (PROBE_DEBUG_PROTOCOL == PROTO_DAP_V2)
extern uint8_t const desc_ms_os_20[];

/* Dory (G6796): the SWD engine's state, and a way to unstick it, answered by this (the USB) task, so they work
 * while the DAP task is stuck in a wire call. Vendor request 0x44 to the device, IN:
 *   wValue 0: read; wValue 1: reset the SWD state machine first (at once when nothing holds the wire, else the
 *   holder's wait ends at its next check, src/probe.c); wValue 2: start wIndex reads of the BOOTSEL button, 1 ms
 *   apart (L0, src/dory_button.c), and read
 * Answer (u32 little-endian words): 'D','G', version 1 (u16); stalls; kicks; last_where; 16 words of the state
 * now; 16 at the last stall (or unstick); the 8 wire calls before it (probe.h); the wire held (1/0); wire calls
 * dropped because the engine was off; the button's reads, presses, reads skipped (core 1 not parked), longest
 * interrupts-off time in us, last state (0 unknown, 1 up, 2 down), reads still running (version 2) */
#define DORY_REQ_PROBE 0x44
static uint32_t dory_probe_answer[4 + 16 + 16 + 8 + 2 + 6];

static bool dory_probe_request(uint8_t rhport, tusb_control_request_t const *request)
{
  if (request->bmRequestType_bit.direction != TUSB_DIR_IN) return false;
  if (request->wValue == 1) {
    if (xSemaphoreTake(dap_wire, 0) == pdTRUE) {
      if (probe_initted()) {
        probe_snapshot(probe_diag.last);
        for (int i = 0; i < 8; i++) probe_diag.trail[i] = probe_trail[(probe_trail_n + i) & 7];
        probe_diag.last_where = 0x200;
        probe_diag.kicks++;
        probe_sm_reset();
      }
      xSemaphoreGive(dap_wire);
    } else {
      probe_kick = true;
    }
  } else if (request->wValue == 2) {
    dory_button_test(request->wIndex);
  } else if (request->wValue != 0) {
    return false;
  }
  uint32_t *w = dory_probe_answer;
  w[0] = 'D' | ('G' << 8) | (2u << 16);
  w[1] = probe_diag.stalls;
  w[2] = probe_diag.kicks;
  w[3] = probe_diag.last_where;
  probe_snapshot(w + 4);
  memcpy(w + 20, probe_diag.last, sizeof probe_diag.last);
  memcpy(w + 36, probe_diag.trail, sizeof probe_diag.trail);
  w[44] = xSemaphoreGetMutexHolder(dap_wire) != NULL;
  w[45] = probe_diag.off_calls;
  w[46] = dory_button.reads;
  w[47] = dory_button.pressed;
  w[48] = dory_button.unparked;
  w[49] = dory_button.max_us;
  w[50] = dory_button.last;
  w[51] = dory_button.busy;
  uint16_t len = sizeof dory_probe_answer;
  return tud_control_xfer(rhport, request, w, len < request->wLength ? len : request->wLength);
}

bool tud_vendor_control_xfer_cb(uint8_t rhport, uint8_t stage, tusb_control_request_t const * request)
{
  // nothing to with DATA & ACK stage
  if (stage != CONTROL_STAGE_SETUP) return true;

  switch (request->bmRequestType_bit.type)
  {
    case TUSB_REQ_TYPE_VENDOR:
      switch (request->bRequest)
      {
        case 1:
          if ( request->wIndex == 7 )
          {
            // Get Microsoft OS 2.0 compatible descriptor
            uint16_t total_len;
            memcpy(&total_len, desc_ms_os_20+8, 2);

            return tud_control_xfer(rhport, request, (void*) desc_ms_os_20, total_len);
          }else
          {
            return false;
          }

        case DORY_REQ_PROBE:
          return dory_probe_request(rhport, request);

        default: break;
      }
    break;
    default: break;
  }

  // stall unknown request
  return false;
}
#endif

void tud_suspend_cb(bool remote_wakeup_en)
{
  probe_info("Suspended\n");
  /* Were we actually configured? If not, threads don't exist */
  if (was_configured) {
    for (int i = 0; i < CDC_UART_PORTS; i++)
      vTaskSuspend(uart_taskhandle[i]);
	  vTaskSuspend(dap_taskhandle);
    if (autobaud_running)
      autobaud_wait_stop();
    vTaskSuspend(autobaud_taskhandle);
  }
  /* slow down clk_sys for power saving ? */
}

void tud_resume_cb(void)
{
  probe_info("Resumed\n");
  if (was_configured) {
    for (int i = 0; i < CDC_UART_PORTS; i++)
      vTaskResume(uart_taskhandle[i]);
    vTaskResume(dap_taskhandle);
    vTaskResume(autobaud_taskhandle);
  }
}

void tud_unmount_cb(void)
{
  probe_info("Disconnected/reset\n");
  for (int i = 0; i < CDC_UART_PORTS; i++)
    vTaskSuspend(uart_taskhandle[i]);
  vTaskSuspend(dap_taskhandle);
  for (int i = 0; i < CDC_UART_PORTS; i++)
    vTaskDelete(uart_taskhandle[i]);
  vTaskDelete(dap_taskhandle);
  if (autobaud_running)
    autobaud_wait_stop();
  vTaskSuspend(autobaud_taskhandle);
  vTaskDelete(autobaud_taskhandle);
  was_configured = 0;
}

void tud_mount_cb(void)
{
  probe_info("Connected, Configured: %d\n", !!was_configured);
  if (!was_configured) {
    /* UART needs to preempt USB as if we don't, characters get lost */
    xTaskCreate(cdc_thread, "UART0", configMINIMAL_STACK_SIZE, (void *)0, UART_TASK_PRIO, &uart_taskhandle[0]);
#if CDC_UART_PORTS > 1
    xTaskCreate(cdc_thread, "UART1", configMINIMAL_STACK_SIZE, (void *)1, UART_TASK_PRIO, &uart_taskhandle[1]);
#endif
    /* Lowest priority thread is debug - need to shuffle buffers before we can toggle swd... */
    xTaskCreate(dap_thread, "DAP", configMINIMAL_STACK_SIZE, NULL, DAP_TASK_PRIO, &dap_taskhandle);
    /* Autobaud detection using PIO as a frequency counter */
    xTaskCreate(autobaud_thread, "ABR", configMINIMAL_STACK_SIZE, NULL, AUTOBAUD_TASK_PRIO, &autobaud_taskhandle);
#if(configNUMBER_OF_CORES > 1)
    vTaskCoreAffinitySet(autobaud_taskhandle, (1 << 1));
    vTaskCoreAffinitySet(dap_taskhandle, (1 << 1));
    for (int i = 0; i < CDC_UART_PORTS; i++)
      vTaskCoreAffinitySet(uart_taskhandle[i], (1 << 0));
#endif
    was_configured = 1;
  }
}

void vApplicationTickHook (void)
{
};

void vApplicationStackOverflowHook(TaskHandle_t Task, char *pcTaskName)
{
  panic("stack overflow (not the helpful kind) for %s\n", *pcTaskName);
}

void vApplicationMallocFailedHook(void)
{
  panic("Malloc Failed\n");
};
