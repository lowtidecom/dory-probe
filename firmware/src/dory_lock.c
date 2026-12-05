/* SPDX-License-Identifier: Apache-2.0
 *
 * Dory's lock (dulse-design docs/148 §148.4, steps L1 and L2): the level and the part's dangerous list, kept in
 * the last sector of the probe's flash, the hooks the filter (dory_lock_filter.h) is called from, the LOCK op, and
 * raising a level with the BOOTSEL button.
 *
 * LOCK op 0x0B on Dory's interface (frames as dory_engine.c's):
 *   0x0B 0x00              status  -> 0x0B 0x00 level, has_list, n_ranges, mem_ap_mask, jtag_raw_ok, raise_state
 *                                     (0 none, 1 waiting for the button, 2 granted, 3 timed out, 4 flash write
 *                                     failed), raise_level, kept (1: in flash, 0: this build keeps it in RAM),
 *                                     refusals u32, last_reason u8, last_request u8, last_addr u32, dpidr u32,
 *                                     name[16]
 *   0x0B 0x01 level, blob  set     -> 0x0B 0x01 status (0 set, 1 needs the button, 2 bad blob, 3 level not built,
 *                                     4 busy)
 *                                     a lowering, or anything from full; the blob is dory_lock_filter.h's
 *   0x0B 0x02 level, blob  raise   -> 0x0B 0x02 status (0 waiting for the button: the LED blinks for 10 s, then
 *                                     status's raise_state says how it went; 3 level not built, 4 busy)
 *   0x0B 0x03              show    -> 0x0B 0x03 level, blob
 * Levels built: debug (2) and full (3). inspect and pintest are refused as not built (the owner, 2026-11-30).
 */

#include <string.h>

#include "FreeRTOS.h"
#include "task.h"
#include "semphr.h"

#include "hardware/flash.h"
#include "hardware/sync.h"
#include "pico/platform.h"

#include "dory_lock.h"
#include "dory_button.h"
#include "dory_engine.h"
#include "probe_config.h"

volatile int8_t dory_led = -1;

static struct lock_cfg cfg;
static struct lock_track trk;
static uint32_t refusals, last_addr;
static uint8_t last_reason, last_request;
static volatile uint8_t raise_state, raise_level;
static struct lock_cfg pending;
static volatile uint8_t job; /* 0 none, 1 set (write flash), 2 raise */
static TaskHandle_t lock_h;

#define LOCK_OFFSET (PICO_FLASH_SIZE_BYTES - FLASH_SECTOR_SIZE)

#ifdef DORY_LOCK_RAM_ONLY
#define KEPT 0
#else
#define KEPT 1
#endif

static void note(uint8_t reason, uint8_t request, uint32_t addr)
{
    refusals++;
    last_reason = reason;
    last_request = request;
    last_addr = addr;
}

void dory_lock_init(void)
{
    memset(&cfg, 0, sizeof cfg);
    cfg.level = LOCK_FULL; /* a fresh probe is at full (docs/148 Q3) */
    lock_track_init(&trk);
#if KEPT
    const struct lock_rec *r = (const struct lock_rec *)(XIP_BASE + LOCK_OFFSET);
    if (r->magic == LOCK_MAGIC && r->version == 1 && r->check == lock_check_word(r) && r->cfg.level <= LOCK_FULL &&
        r->cfg.n_ranges <= LOCK_RANGES)
        cfg = r->cfg;
#endif
    lock_track_wrap(&trk, &cfg);
}

/* before, after and jtag_index run on every SWD/JTAG transfer, so they are in RAM with the transfer (DORY-NEXT.md,
 * "Code in flash, hot paths in RAM") */
uint8_t __not_in_flash_func(dory_lock_before)(uint32_t request, uint32_t data)
{
    uint32_t addr = 0;
    enum lock_reason r = lock_access(&cfg, &trk, request, data, &addr);
    if (r) note((uint8_t)r, (uint8_t)request, addr);
    return (uint8_t)r;
}

void __not_in_flash_func(dory_lock_after)(uint32_t request, uint32_t data, uint8_t ack) { lock_after(&trk, request, data, ack); }

void __not_in_flash_func(dory_lock_jtag_index)(uint32_t index)
{
    if (index != trk.jtag_index) {
        /* another TAP: what was followed was the other DP's */
        trk.jtag_index = index;
        trk.tar_ok = trk.csw_ok = 0;
        trk.select = 0xFF000000u;
    }
}

uint8_t dory_lock_command(const uint8_t *request)
{
    enum lock_reason r = lock_command(&cfg, &trk, request);
    if (r) note((uint8_t)r, request[0], 0);
    return (uint8_t)r;
}

/* The pins wired to the target's debug port (board_pico_config.h), whatever PINMAP says now */
static const uint32_t debug_pins = (1u << 1) | (1u << 2) | (1u << 3) | (1u << 6) | (1u << 7);

bool dory_lock_pins_ok(uint32_t mask)
{
    if (!lock_filters(&cfg) || !(mask & debug_pins)) return true;
    note(LR_PIN_OP, 0, mask);
    return false;
}

bool dory_lock_pinmap_ok(void)
{
    if (!lock_filters(&cfg)) return true;
    note(LR_PINMAP, 0, 0);
    return false;
}

bool dory_lock_bsprog_ok(void)
{
    if (!lock_filters(&cfg) || cfg.jtag_raw_ok) return true;
    note(LR_BSPROG, 0, 0);
    return false;
}

bool dory_lock_bootsel_ok(void)
{
    if (cfg.level == LOCK_FULL) return true;
    note(LR_BOOTSEL, 0, 0);
    return false;
}

/* --- keeping it, and raising it --- */

#if KEPT
static struct lock_rec rec_buf __attribute__((aligned(4)));
static uint8_t page[FLASH_PAGE_SIZE * 2] __attribute__((aligned(4)));

static void __no_inline_not_in_flash_func(write_rec)(void *arg)
{
    (void)arg;
    flash_range_erase(LOCK_OFFSET, FLASH_SECTOR_SIZE);
    flash_range_program(LOCK_OFFSET, page, sizeof page);
}
#endif

static bool keep(const struct lock_cfg *c)
{
#if KEPT
    memset(&rec_buf, 0, sizeof rec_buf);
    rec_buf.magic = LOCK_MAGIC;
    rec_buf.version = 1;
    rec_buf.cfg = *c;
    rec_buf.check = lock_check_word(&rec_buf);
    memset(page, 0xFF, sizeof page);
    memcpy(page, &rec_buf, sizeof rec_buf);
    if (!dory_park_run(write_rec, NULL)) return false;
    const struct lock_rec *r = (const struct lock_rec *)(XIP_BASE + LOCK_OFFSET);
    return memcmp(r, &rec_buf, sizeof rec_buf) == 0;
#else
    (void)c;
    return true;
#endif
}

/* The new level in force: with the wire held, so no transfer is halfway through a change */
static void apply(const struct lock_cfg *c)
{
    xSemaphoreTake(dap_wire, portMAX_DELAY);
    cfg = *c;
    lock_track_wrap(&trk, &cfg);
    xSemaphoreGive(dap_wire);
}

static void lock_task(void *arg)
{
    (void)arg;
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        if (job == 1) {
            if (keep(&pending)) apply(&pending);
            else raise_state = 4;
        } else if (job == 2) {
            raise_state = 1;
            bool pressed = false;
            TickType_t t0 = xTaskGetTickCount();
            /* about three blinks a second for 10 s; the button read every 50 ms */
            while (xTaskGetTickCount() - t0 < pdMS_TO_TICKS(10000)) {
                uint32_t ms = (uint32_t)((xTaskGetTickCount() - t0) * 1000u / configTICK_RATE_HZ);
                dory_led = (int8_t)((ms / 167u) & 1u);
                if (dory_button_read() == 1) {
                    pressed = true;
                    break;
                }
                vTaskDelay(pdMS_TO_TICKS(50));
            }
            dory_led = -1;
            if (!pressed) raise_state = 3;
            else if (keep(&pending)) {
                apply(&pending);
                raise_state = 2;
            } else raise_state = 4;
        }
        job = 0;
    }
}

void dory_lock_start(void)
{
    xTaskCreate(lock_task, "LOCK", 512, NULL, tskIDLE_PRIORITY + 2, &lock_h);
#if (configNUMBER_OF_CORES > 1)
    vTaskCoreAffinitySet(lock_h, (1 << 0)); /* the button and the flash write park core 1 */
#endif
}

static void wr32(uint8_t *p, uint32_t v)
{
    for (int i = 0; i < 4; i++) p[i] = (uint8_t)(v >> (8 * i));
}

uint32_t dory_lock_op(const uint8_t *f, uint32_t n, uint8_t *out, uint32_t room)
{
    out[0] = 0x0B;
    if (n < 2 || room < 64) return 1;
    out[1] = f[1];
    switch (f[1]) {
    case 0x00:
        out[2] = cfg.level;
        out[3] = cfg.has_list;
        out[4] = (uint8_t)cfg.n_ranges;
        out[5] = cfg.mem_ap_mask;
        out[6] = cfg.jtag_raw_ok;
        out[7] = raise_state;
        out[8] = raise_level;
        out[9] = KEPT;
        wr32(out + 10, refusals);
        out[14] = last_reason;
        out[15] = last_request;
        wr32(out + 16, last_addr);
        wr32(out + 20, cfg.dpidr);
        memcpy(out + 24, cfg.name, 16);
        return 40;
    case 0x01:
    case 0x02: {
        if (n < 3) return 2;
        if (job) {
            out[2] = 4;
            return 3;
        }
        if (f[2] != LOCK_DEBUG && f[2] != LOCK_FULL) {
            out[2] = 3;
            return 3;
        }
        struct lock_cfg next;
        if (f[2] == LOCK_FULL) {
            memset(&next, 0, sizeof next);
            next.level = LOCK_FULL;
            if (n > 3 && !lock_parse(&next, LOCK_FULL, f + 3, n - 3)) {
                out[2] = 2;
                return 3;
            }
        } else if (!lock_parse(&next, f[2], f + 3, n - 3)) {
            out[2] = 2;
            return 3;
        }
        pending = next;
        if (f[1] == 0x01) {
            if (lock_needs_button(&cfg, &next)) {
                out[2] = 1;
                return 3;
            }
            job = 1;
        } else {
            raise_level = f[2];
            raise_state = 1;
            job = 2;
        }
        xTaskNotifyGive(lock_h);
        out[2] = 0;
        return 3;
    }
    case 0x03:
        if (room < 3 + 32 + 8 * LOCK_RANGES) return 2;
        out[2] = cfg.level;
        return 3 + lock_encode(&cfg, out + 3);
    default:
        return 2;
    }
}
