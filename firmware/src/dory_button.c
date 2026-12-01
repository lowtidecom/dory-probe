/* SPDX-License-Identifier: Apache-2.0
 *
 * The Pico's BOOTSEL button, read by the running firmware (dulse-design docs/148 §148.4, step L0). The button
 * pulls the flash chip's select line (QSPI_SS) to ground; it is on no GPIO. To read it, the select line's output
 * is turned off for a moment and its level read back: low means pressed. While it is off the flash can't be read,
 * so for that moment neither core may fetch from flash:
 *
 * - the reader (the button task, core 0) runs the read from RAM with its interrupts off;
 * - a parking task pinned to core 1, at the top task priority, turns its interrupts off and spins in RAM until the
 *   read is done. The reader waits for it to be parked first, and gives up (no read) if it isn't within 2 ms.
 *
 * The FreeRTOS RP2350 port has no flash-safety helper (pico_flash's), hence the parking task. pico-examples
 * picoboard/button reads it the same way with one core. Both cores lose about 15 us per read.
 */

#include "FreeRTOS.h"
#include "task.h"

#include "hardware/gpio.h"
#include "hardware/structs/ioqspi.h"
#include "hardware/structs/sio.h"
#include "hardware/structs/timer.h"
#include "hardware/sync.h"
#include "pico/platform.h"

#include "dory_button.h"

struct dory_button dory_button;

static TaskHandle_t park_h, button_h;
static volatile uint32_t park_state; /* 0 idle, 1 asked, 2 parked */
static volatile uint32_t park_release;
static volatile uint32_t reads_asked;

#define CS_INDEX 1 /* QSPI_SS in io_qspi */
#if PICO_RP2040
#define CS_BIT (1u << 1)
#else
#define CS_BIT SIO_GPIO_HI_IN_QSPI_CSN_BITS
#endif
#define SETTLE_CYCLES 1500u /* 10 us at 150 MHz: the board's pull-up against the flash's input */

#if PICO_RP2040
static inline uint32_t now_us(void) { return timer_hw->timerawl; }
#else
static inline uint32_t now_us(void) { return timer0_hw->timerawl; }
#endif

static void __no_inline_not_in_flash_func(park_spin)(void)
{
    uint32_t s = save_and_disable_interrupts();
    park_state = 2;
    while (!park_release)
        __asm volatile("nop");
    park_state = 0;
    restore_interrupts(s);
}

static void park_task(void *arg)
{
    (void)arg;
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        park_spin();
    }
}

/* 1 pressed, 0 not, -1 the other core didn't park (nothing was read). *us: interrupts-off time on this core. */
static int __no_inline_not_in_flash_func(read_cs)(uint32_t *us)
{
    uint32_t s = save_and_disable_interrupts();
    uint32_t t0 = now_us();
    int r = -1;
    while (park_state != 2) {
        if (now_us() - t0 > 2000u) goto out;
    }
    hw_write_masked(&ioqspi_hw->io[CS_INDEX].ctrl, GPIO_OVERRIDE_LOW << IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_LSB,
                    IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_BITS);
    busy_wait_at_least_cycles(SETTLE_CYCLES);
    r = !(sio_hw->gpio_hi_in & CS_BIT);
    hw_write_masked(&ioqspi_hw->io[CS_INDEX].ctrl, GPIO_OVERRIDE_NORMAL << IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_LSB,
                    IO_QSPI_GPIO_QSPI_SS_CTRL_OEOVER_BITS);
out:
    park_release = 1;
    *us = now_us() - t0;
    restore_interrupts(s);
    return r;
}

/* Core 1 parked and this core's interrupts off while fn runs (from RAM: a flash write, dory_lock.c). False if core 1
 * didn't park within 2 ms (fn not run). */
static bool __no_inline_not_in_flash_func(parked_call)(void (*fn)(void *), void *arg)
{
    uint32_t s = save_and_disable_interrupts();
    uint32_t t0 = now_us();
    bool ok = false;
    while (park_state != 2) {
        if (now_us() - t0 > 2000u) goto out;
    }
    fn(arg);
    ok = true;
out:
    park_release = 1;
    restore_interrupts(s);
    return ok;
}

bool dory_park_run(void (*fn)(void *), void *arg)
{
    park_release = 0;
    park_state = 1;
    xTaskNotifyGive(park_h);
    bool ok = parked_call(fn, arg);
    while (park_state == 2)
        ;
    return ok;
}

int dory_button_read(void)
{
    park_release = 0;
    park_state = 1;
    xTaskNotifyGive(park_h);
    uint32_t us;
    int r = read_cs(&us);
    /* the parking task leaves its loop on park_release; wait so the next read doesn't race its exit */
    while (park_state == 2)
        ;
    dory_button.reads++;
    if (r < 0) dory_button.unparked++;
    else if (r) dory_button.pressed++;
    dory_button.last = (uint32_t)(r + 1); /* 0 unknown, 1 up, 2 down */
    if (us > dory_button.max_us) dory_button.max_us = us;
    return r;
}

static void button_task(void *arg)
{
    (void)arg;
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        dory_button.busy = 1;
        while (reads_asked) {
            dory_button_read();
            reads_asked--;
            vTaskDelay(pdMS_TO_TICKS(1));
        }
        dory_button.busy = 0;
    }
}

void dory_button_test(uint32_t n)
{
    reads_asked = n;
    if (button_h) xTaskNotifyGive(button_h);
}

void dory_button_start(void)
{
    xTaskCreate(park_task, "PARK", 256, NULL, configMAX_PRIORITIES - 2, &park_h);
    xTaskCreate(button_task, "BUTTON", 512, NULL, tskIDLE_PRIORITY + 2, &button_h);
#if (configNUMBER_OF_CORES > 1)
    vTaskCoreAffinitySet(park_h, (1 << 1));
    vTaskCoreAffinitySet(button_h, (1 << 0));
#endif
}
