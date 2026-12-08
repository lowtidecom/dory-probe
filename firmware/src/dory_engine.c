/* SPDX-License-Identifier: Apache-2.0
 *
 * Dory's own interface (dulse-design docs/142 §142.2, Q4): a vendor-class USB interface (class 0xFF,
 * subclass 0x44, protocol 0x01) beside the standard CMSIS-DAP one, and a small script engine behind it.
 *
 * A script's basic step is a CMSIS-DAP command run here on the probe (DAP_ExecuteCommand), so the engine
 * reaches every wire the DAP code does with no USB round trip per command. Around that: loops, delays,
 * waits on a value, "emit only if changed", histograms, timestamps. Scatter reads, change-only reads,
 * live watch, capture-and-continue, PC sampling and fault capture are all scripts the host builds.
 *
 * Framing, both ways: u16 length (little-endian) then that many payload bytes. Host to probe:
 *   0x00 INFO                                         -> 0x00 ver u8, max_script u16, slots u8, rbuf u16, chip_id u32, clk_sys_hz u32,
 *                                                        ops u8, then the build's commit (PROBE_VERSION, no NUL)
 *        ops is DORY_OPS (dory_engine.h): the level a host must know, which a host refuses when it's above its own
 *        (firmware before it has no byte 15, which the host reads as 0). Bump it with any change to an op's number
 *        or layout, or anything else a host has to allow for.
 *   0x01 RUN script...                                -> 0x01 status u8 (0 started, 1 busy, 2 bad script)
 *   0x02 STOP                                         -> 0x02
 *   0x03 PADS mask u32, pull u8 (0 none 1 up 2 down), settle_us u16
 *                                                     -> 0x03 levels u32 (GPIO 0-31 inputs)
 *   0x04 PADCFG pin u8, drive u8 (0-3: 2/4/8/12 mA), slew_fast u8, schmitt u8   -> 0x04
 *   0x05 PINDRIVE pin u8, mode u8 (0 input, 1 low, 2 high)                       -> 0x05, mode before u8 (as mode)
 *   0x06 PINMAP swclk u8, swdio u8, tdi u8, tdo u8 (0xFF: keep)   -> 0x06 status (0 set, 1 a port is connected)
 *        the debug pins for the next connect; refused while SWD or JTAG is connected
 *   0x07 INSYNC pin u8, bypass u8: the PIO's 2-cycle input synchroniser on that pin off (1) or on (0). Off,
 *        the PIO samples the pin as it is now, not two clk_sys cycles ago: a later sample point, which is
 *        what a fast SWCLK on a slow target needs (docs/142 3.3 step 5)                -> 0x07
 *   0x0B LOCK: the lock's level, set, raise, show (src/dory_lock.c)
 *   0x0C TAP mask u8, baud0 u32, baud1 u32: the UART tap (docs/148 U1, Q6) on for the ports in mask, off for the
 *        rest; a baud that isn't 0 sets that port (8N1)                                -> 0x0C
 *   0x0D UARTTX port u8, bytes: send on the target's UART, as many as its FIFO takes now (up to 32); n says how
 *        many, the host sends the rest again (a terminal on the COM port can send too; the two interleave)
 *                                                                                     -> 0x0D n u16
 *   0x0E RSTCAP mask u8, low_ms u16: the tap on for mask, then nRESET low for low_ms and released, so the first
 *        byte the target sends after its reset is in the tap                         -> 0x0E ts_us u32 (released)
 *   0x0F TAPLOOP port u8, on u8: the UART's own loopback (TX to RX inside the RP2350), a self-test of the tap
 *        with nothing wired                                                           -> 0x0F
 *   0x13-0x17 LAARM, LASTAT, LAREAD, LASTOP, LAMARKS: the logic analyser, src/dory_la.c's header
 *   0x18 TRIG mode u8 (0: after nRESET's release), low_ms u16, delay_cyc u32, width_cyc u32, flags u8 (bit 0:
 *        active low): one shot of the FI trigger on GP14 (src/dory_trig.c, src/trig.pio) - nRESET held low,
 *        released, and the pin asserted delay_cyc clk_sys cycles later for width_cyc of them, both edges from
 *        PIO machines started on the same clock. The campaign loop is the host's.
 *                      -> 0x18 status u8 (0 fired, 1 no PIO room, 2 refused by the lock, 3 the pulse never
 *                         finished, 4 unknown mode, 5 a logic-analyser capture holds pio2), ts_us u32 (the
 *                         release), elapsed_us u32, clk_sys_hz u32
 * Probe to host, while the tap is on (any time, not only while a script runs; request() skips them):
 *   0x12 TAP port u8, ts_us u32, drops u32, data: bytes the target sent. ts_us: when the probe took the first of
 *        them from the UART's FIFO, which it empties every half FIFO's time (16 bytes; 1.4 ms at 115200), so a
 *        byte can be up to that much older; drops: bytes lost so far on that port because the tap's buffer
 *        was full (USB not keeping up)
 * Below full with a part's list, PADS and PINDRIVE on the debug pins answer op | 0x80 and do nothing, PINMAP
 * answers status 2, and a script's BSPROG ends it with DONE reason 4 (src/dory_lock.c).
 * Probe to host, while a script runs:
 *   0x10 RECORD ts_us u32, slot u8, len u16, data      (an emitted response or histogram)
 *   0x11 DONE reason u8 (0 end, 1 stopped, 2 bad op, 3 wait timeout, 4 refused by the lock), iterations u32, us u32,
 *        then dap_us u32, emit_us u32, daps u32, emits u32: where the script's time went (G8472) - in
 *        DAP_ExecuteCommand, and in framing records and handing them to USB (which waits when USB is behind).
 *        Hosts that read only the first ten bytes ignore them, so DORY_OPS stays as it was
 *
 * Script ops (pc moves forward; LOOP/END nest up to 4 deep):
 *   0x01 DAP     slot u8, len u16, bytes   run; R = response; emit R as `slot` unless slot = 0xFF
 *   0x02 DAPCHG  slot u8, len u16, bytes   run; emit R only when it differs from slot's last one
 *   0x03 LOOP    count u32 (0 = until STOP or BREAKIF)
 *   0x04 END
 *   0x05 DELAY   us u32
 *   0x06 WAITDAP len u16, bytes, off u16, mask u32, val u32, timeout_us u32
 *                run until (R[off..off+4] & mask) == val; on timeout the script ends (DONE 3)
 *   0x07 HIST    off u16, base u32, shift u8, buckets u16: count ((w - base) >> shift) for every word w of R
 *                from byte off to its end (one DAP_Transfer of many PC-sample reads is many samples);
 *                anything outside lands in the last bucket
 *   0x08 HISTOUT slot u8: emit the histogram (u32 counts) and clear it
 *   0x09 BREAKIF off u16, mask u32, val u32: leave the innermost loop when (R word & mask) == val
 *   0x0A EMIT    slot u8: emit R
 *   0x0B SKIPIF  off u16, mask u32, val u32, n u16: skip the next n ops at this loop level when true
 *   0x0C DAPIDX  slot u8, len u16, at u16, inc u32, bytes: as DAP, with inc x (the innermost loop's pass,
 *                from 0) added to the u32 at byte `at` of the command (a TAR stepping 1 KB a pass, say); the
 *                script itself is not changed, so an outer loop runs it the same way each time
 *   0x0E UNTIL   us u32: leave the innermost loop once `us` have passed since the script started
 *   0x0F BSPROG  slot u8, len u16, program: a boundary-scan vector program (host bscan/spi.rs Program::encode,
 *                format 1: chain DR length, steps, start image, per step the bits to flip and the TDO bit to
 *                keep), one DR scan a step, each on one PIO set-up (src/jtag_pio.c), the TAP left in Idle.
 *                Emits [count u16, the kept bits packed LSB first] as `slot`. The chain must already be in the
 *                instruction the program expects (EXTEST, set up by the host).
 *   0x0D DAPR    slot u8, len u16, at u16, roff u16, add u32, bytes: as DAP, with the u32 at byte `at` of the
 *                command replaced by (R word at roff) + add, R being the last response: follow a pointer just
 *                read (the stacked frame at a halted core's SP, say)
 *   0x10 LASTART  a logic-analyser capture armed for it (LAARM trig 4) starts sampling (src/dory_la.c)
 *   0x11 LAMARK   tag u8: the time and the capture's word count go in its side log (LAMARKS)
 *   0x12 TRIGARM at u32, until u32, flags u8 (bit 0: active low, bit 1: `until` is clk_sys cycles and not an
 *                edge): the FI trigger armed on SWCLK's (or TCK's) rising edges, with the wire drained first,
 *                so edge 1 is the first bit of the next DAP op's transaction (src/dory_trig.c, src/trig.pio).
 *                A live arm is dropped first, and the script's end disarms. Refused by the lock: DONE 4
 *   0x13 TRIGWAIT slot u8, timeout_us u32: wait for the shot, emit [state u8, waited_us u32, measured_cyc u32]
 *                as `slot` (state 0 finished, 1 asserted and not released, 2 never asserted - the count was
 *                past the transaction, or the watched edge never came - 3 not armed), and disarm.
 *                measured_cyc is TRIGPIN --measure's count and 0 otherwise
 *   0x14 TRIGPIN delay u32, width u32, flags u8 (bit 0: active low, bit 1: arm on the line going low, bit 2:
 *                count the wait for the edge): T2, the trigger pin asserted `delay` clk_sys cycles after an
 *                edge on GP15, for `width` of them. Nothing on this path is Dory's own doing, so the shot can
 *                sit anywhere in the target's run. Waited for by TRIGWAIT. Refused by the lock: DONE 4
 *                TRIGARM/TRIGPIN and a logic-analyser capture both want pio2, so one refuses while the other
 *                holds it (status 1, or DONE 2 from a script)
 *
 * Every DAP command, here or from CMSIS-DAP on interface 0, runs under dap_wire (one at a time).
 *
 * RTT (docs/142 §142.5, Q5): while a terminal holds the "Dory data" CDC port open (DTR), a task connects over
 * SWD by itself if nothing has, finds SEGGER RTT's control block ("SEGGER RTT" in its first 16 bytes) in target
 * RAM, and copies up-buffer 0 to the port, polling every millisecond. Only the target-to-host direction so far.
 * Its MEM-AP accesses set SELECT and CSW each time, so another debugger on the CMSIS-DAP interface at the same
 * time may find them changed under it.
 *   0x08 RTTCFG start u32, len u32: where to search (default 0x20000000, 192 KB)       -> 0x08
 *   0x0A TCKCACHE op u8 (0 get, 1 set, 2 clear), record...  -> 0x0A len u8, record (get), or 0x0A (set, clear)
 *        an opaque record of up to 64 bytes the host keeps here, in RAM: unplugging the probe forgets it
 *        (`--khz auto`'s chosen clock and the target ID it was found for, host tck.rs). INFO's ver is 2 from here.
 *   0x09 SWO baud u32: the data port carries SWO instead of RTT (UART mode, on the TDO pin, received by
 *        pio1), ITM stimulus port 0's bytes decoded on the probe; baud 0 goes back to RTT  -> 0x09
 *        (the target's ITM, TPIU and trace pin are the host's to set up: `dory swo`)
 */

#include <string.h>
#include "FreeRTOS.h"
#include "task.h"
#include "semphr.h"
#include "tusb.h"
#include "pico/stdlib.h"
#include "hardware/gpio.h"
#include "hardware/structs/padsbank0.h"
#include "hardware/structs/sysinfo.h"
#include "hardware/sync.h"
#include "hardware/clocks.h"
#include "hardware/pio.h"
#include "DAP.h"

#include "probe_config.h"
#include "dory_engine.h"
#include "dory_txstage.h"
#include "dory_lock.h"
#include "dory_la.h"
#include "cdc_uart.h"
#include "jtag_gpio.h"
#include "dory_trig.h"
#include "probe/version.h"
#include "swo_rx.pio.h"

#define FRAME_MAX   20484
#define SCRIPT_MAX  20480
#define RBUF        1040
#define SLOTS       8
#define HIST_MAX    1024
#define DEPTH       4

SemaphoreHandle_t dap_wire;
volatile uint8_t dory_pin_swclk = PROBE_PIN_SWCLK_DEFAULT, dory_pin_swdio = PROBE_PIN_SWDIO_DEFAULT,
                 dory_pin_tdi = PROBE_PIN_TDI_DEFAULT, dory_pin_tdo = PROBE_PIN_TDO_DEFAULT;
static SemaphoreHandle_t tx_lock; /* one frame at a time: replies (rx task) and records (job) */

static uint8_t rx[FRAME_MAX];
static uint32_t rx_have;
static uint8_t script[SCRIPT_MAX];
static uint32_t script_len;
static volatile bool running, stop_req;
static TaskHandle_t job_task;

static uint8_t req[RBUF], R[RBUF];
static uint16_t R_len;
static uint8_t slot_buf[SLOTS][RBUF];
static uint16_t slot_len[SLOTS];
static uint32_t hist[HIST_MAX];
static uint16_t hist_n;
static uint32_t rtt_start = 0x20000000, rtt_len = 0x30000; /* where RTT is searched for */
static uint8_t tck_cache[64];  /* op 0x0A: the host's record, zero length at power-up */
static uint8_t tck_cache_len;
static volatile uint32_t swo_baud, swo_baud_set;            /* 0: the data port carries RTT */

static inline uint16_t rd16(const uint8_t *p) { return (uint16_t)(p[0] | (p[1] << 8)); }
static inline uint32_t rd32(const uint8_t *p) { return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24); }
static inline void wr16(uint8_t *p, uint16_t v) { p[0] = v; p[1] = v >> 8; }
static inline void wr32(uint8_t *p, uint32_t v) { p[0] = v; p[1] = v >> 8; p[2] = v >> 16; p[3] = v >> 24; }

/* Write all of buf, waiting for room; gives up if USB goes away */
static void __not_in_flash_func(tx_all)(const uint8_t *buf, uint32_t n)
{
    while (n) {
        if (!tud_vendor_mounted()) return;
        uint32_t k = tud_vendor_write(buf, n);
        if (k == 0) {
            tud_vendor_write_flush();
            vTaskDelay(1);
            continue;
        }
        buf += k;
        n -= k;
    }
}

/* A frame goes into TinyUSB's FIFO in one write and is flushed at once. A script's RECORDs don't come through here:
 * the job gathers them in jstage and hands them over a millisecond's worth at a time (dory_txstage.h, G9404).
 * Flushing every record cost ~50 us each (G8472), the lock and FIFO write per record ~18 us (G8861). */
static uint8_t txb[2 + 16 + RBUF];

static void __not_in_flash_func(send_frame)(const uint8_t *hdr, uint32_t hn, const uint8_t *body, uint32_t bn)
{
    xSemaphoreTake(tx_lock, portMAX_DELAY);
    if (2 + hn + bn <= sizeof txb) {
        wr16(txb, (uint16_t)(hn + bn));
        memcpy(txb + 2, hdr, hn);
        if (bn) memcpy(txb + 2 + hn, body, bn);
        tx_all(txb, 2 + hn + bn);
    } else {
        uint8_t len[2];
        wr16(len, (uint16_t)(hn + bn));
        tx_all(len, 2);
        tx_all(hdr, hn);
        if (bn) tx_all(body, bn);
    }
    tud_vendor_write_flush();
    xSemaphoreGive(tx_lock);
}

/* --- the UART tap (docs/148 U1): cdc_uart.c hands every byte it takes from a UART to dory_tap_put --- */

#define TAP_ENTRIES 128
struct tap_entry { uint32_t ts; uint8_t port, len; uint8_t d[32]; };
static struct tap_entry tap_ring[TAP_ENTRIES];
static volatile uint32_t tap_head, tap_tail;
static volatile uint8_t tap_mask;
static volatile uint32_t tap_drops[2];
static TaskHandle_t tap_h;

bool dory_tap_on(uint8_t port) { return (tap_mask >> port) & 1; }

void dory_tap_put(uint8_t port, const uint8_t *d, uint32_t n)
{
    if (!(tap_mask & (1u << port)) || !n) return;
    uint32_t ts = time_us_32();
    taskENTER_CRITICAL();
    while (n) {
        uint32_t k = n > 32 ? 32 : n;
        if (tap_head - tap_tail >= TAP_ENTRIES) {
            tap_drops[port & 1] += n;
            break;
        }
        struct tap_entry *e = &tap_ring[tap_head % TAP_ENTRIES];
        e->ts = ts;
        e->port = port;
        e->len = (uint8_t)k;
        memcpy(e->d, d, k);
        tap_head++;
        d += k;
        n -= k;
    }
    taskEXIT_CRITICAL();
    if (tap_h) xTaskNotifyGive(tap_h);
}

static void tap_task(void *arg)
{
    (void)arg;
    static uint8_t body[16 * 32];
    for (;;) {
        ulTaskNotifyTake(pdTRUE, pdMS_TO_TICKS(5));
        while (tap_tail != tap_head) {
            /* one record per run of entries from the same port, up to 512 bytes */
            uint8_t h[10];
            uint32_t n = 0;
            struct tap_entry *e = &tap_ring[tap_tail % TAP_ENTRIES];
            const uint8_t port = e->port;
            h[0] = 0x12;
            h[1] = port;
            wr32(h + 2, e->ts);
            while (tap_tail != tap_head && n + 32 <= sizeof body) {
                e = &tap_ring[tap_tail % TAP_ENTRIES];
                if (e->port != port) break;
                memcpy(body + n, e->d, e->len);
                n += e->len;
                taskENTER_CRITICAL();
                tap_tail++;
                taskEXIT_CRITICAL();
            }
            wr32(h + 6, tap_drops[port & 1]);
            if (tud_vendor_mounted()) send_frame(h, 10, body, n);
        }
    }
}

/* The script loop (job) and what it calls per op are in RAM, marked __not_in_flash_func: a script waits on the
 * wire between ops. INFO, part handling and the rest of handle() run from flash (DORY-NEXT.md, "Code in flash,
 * hot paths in RAM"). */
/* the running script's time split (G8472), reset at its start and sent in DONE */
static uint32_t st_dap_us, st_emit_us, st_daps, st_emits;

/* the job's RECORDs, waiting to go to TinyUSB; only the job task touches it */
static struct txstage jstage;
_Static_assert(2 + 8 + RBUF <= TXSTAGE_SIZE, "a RECORD of RBUF bytes must fit the stage");

/* hand the stage to TinyUSB in one write and flush; its time counts as the records' (DONE's split) */
static void __not_in_flash_func(stage_push)(void)
{
    if (!jstage.n) return;
    uint32_t t = time_us_32();
    xSemaphoreTake(tx_lock, portMAX_DELAY);
    tx_all(jstage.b, jstage.n);
    if (tud_vendor_mounted()) tud_vendor_write_flush();
    xSemaphoreGive(tx_lock);
    jstage.n = 0;
    st_emit_us += time_us_32() - t;
}

/* hand over staged RECORDs: now, or only once the oldest is 1 ms old */
static void __not_in_flash_func(tx_flush_if)(bool now)
{
    if (txstage_due(&jstage, time_us_32(), now)) stage_push();
}

static void __not_in_flash_func(emit)(uint8_t slot, const uint8_t *data, uint16_t n)
{
    uint32_t t = time_us_32();
    uint8_t h[8];
    h[0] = 0x10;
    wr32(h + 1, t);
    h[5] = slot;
    wr16(h + 6, n);
    if (!txstage_fits(&jstage, 8, n)) stage_push();
    txstage_put(&jstage, t, h, 8, data, n);
    st_emit_us += time_us_32() - t;
    st_emits++;
}

static uint16_t __not_in_flash_func(dap_run)(const uint8_t *cmd, uint16_t n)
{
    if (n > RBUF) n = RBUF;
    memset(req, 0, 4);
    memcpy(req, cmd, n);
    xSemaphoreTake(dap_wire, portMAX_DELAY);
    uint32_t t = time_us_32();
    uint32_t r = DAP_ExecuteCommand(req, R);
    st_dap_us += time_us_32() - t;
    st_daps++;
    xSemaphoreGive(dap_wire);
    R_len = (uint16_t)(r & 0xFFFF);
    if (R_len > RBUF) R_len = RBUF;
    return R_len;
}

static uint32_t __not_in_flash_func(R_word)(uint16_t off)
{
    if ((uint32_t)off + 4 > R_len) return 0;
    return rd32(R + off);
}

/* Length of the op at p (0 when malformed or past the end) */
static uint32_t __not_in_flash_func(op_len)(const uint8_t *p, uint32_t left)
{
    if (left < 1) return 0;
    uint32_t n;
    switch (p[0]) {
    case 0x01: case 0x02: if (left < 4) return 0; n = 4 + rd16(p + 2); break;
    case 0x03: n = 5; break;
    case 0x04: n = 1; break;
    case 0x05: n = 5; break;
    case 0x06: if (left < 3) return 0; n = 3 + rd16(p + 1) + 2 + 4 + 4 + 4; break;
    case 0x07: n = 1 + 2 + 4 + 1 + 2; break;
    case 0x08: case 0x0A: n = 2; break;
    case 0x09: n = 1 + 2 + 4 + 4; break;
    case 0x0B: n = 1 + 2 + 4 + 4 + 2; break;
    case 0x0C: if (left < 10) return 0; n = 10 + rd16(p + 2); break;
    case 0x0D: if (left < 12) return 0; n = 12 + rd16(p + 2); break;
    case 0x0E: n = 5; break;
    case 0x0F: if (left < 4) return 0; n = 4 + rd16(p + 2); break;
    case 0x10: n = 1; break;
    case 0x11: n = 2; break;
    case 0x12: n = 1 + 4 + 4 + 1; break;
    case 0x13: n = 1 + 1 + 4; break;
    case 0x14: n = 1 + 4 + 4 + 1; break;
    default: return 0;
    }
    return n <= left ? n : 0;
}

static bool script_ok(void)
{
    uint32_t pc = 0;
    int depth = 0;
    while (pc < script_len) {
        uint32_t n = op_len(script + pc, script_len - pc);
        if (!n) return false;
        if (script[pc] == 0x01 || script[pc] == 0x02) {
            if (script[pc + 1] != 0xFF && script[pc + 1] >= SLOTS) return false;
            /* DAPCHG compares against its slot's last response: it needs a slot (engine_model.rs found this) */
            if (script[pc] == 0x02 && script[pc + 1] == 0xFF) return false;
            if (rd16(script + pc + 2) > RBUF) return false;
        }
        if (script[pc] == 0x06 && rd16(script + pc + 1) > RBUF) return false;
        if (script[pc] == 0x0F && script[pc + 1] != 0xFF && script[pc + 1] >= SLOTS) return false;
        if (script[pc] == 0x13 && script[pc + 1] != 0xFF && script[pc + 1] >= SLOTS) return false;
        if (script[pc] == 0x12 && rd32(script + pc + 1) == 0) return false; /* edge 0 is not a shot */
        if (script[pc] == 0x0D) {
            if (script[pc + 1] != 0xFF && script[pc + 1] >= SLOTS) return false;
            if (rd16(script + pc + 2) > RBUF || (uint32_t)rd16(script + pc + 4) + 4 > rd16(script + pc + 2)) return false;
        }
        if (script[pc] == 0x0C) {
            if (script[pc + 1] != 0xFF && script[pc + 1] >= SLOTS) return false;
            if (rd16(script + pc + 2) > RBUF || (uint32_t)rd16(script + pc + 4) + 4 > rd16(script + pc + 2)) return false;
        }
        if ((script[pc] == 0x08 || script[pc] == 0x0A) && script[pc + 1] >= SLOTS && script[pc + 1] != 0xFF) return false;
        if (script[pc] == 0x07 && (rd16(script + pc + 8) == 0 || rd16(script + pc + 8) > HIST_MAX)) return false;
        if (script[pc] == 0x03 && ++depth > DEPTH) return false;
        if (script[pc] == 0x04 && --depth < 0) return false;
        pc += n;
    }
    return depth == 0;
}

/* pc of the op after the END matching the LOOP body that starts at `from` */
static uint32_t __not_in_flash_func(skip_to_end)(uint32_t from)
{
    int depth = 0;
    uint32_t pc = from;
    while (pc < script_len) {
        uint8_t op = script[pc];
        pc += op_len(script + pc, script_len - pc);
        if (op == 0x03) depth++;
        if (op == 0x04) {
            if (depth == 0) return pc;
            depth--;
        }
    }
    return script_len;
}

/* The op after the next n ops at this level (a LOOP counts as one, with its body) */
static uint32_t __not_in_flash_func(skip_ops)(uint32_t pc, uint16_t n)
{
    while (n-- && pc < script_len) {
        uint8_t op = script[pc];
        pc += op_len(script + pc, script_len - pc);
        if (op == 0x03) pc = skip_to_end(pc);
        if (op == 0x04) return pc - 1; /* never leave the level */
    }
    return pc;
}


/* ---------------------------------------------------------------- boundary-scan programs */

#define BS_BITS 2048
/* words, for the PIO; the bit helpers see them as bytes (little-endian, the same bit order) */
static uint32_t bs_img_w[BS_BITS / 32];
#define bs_img ((uint8_t *)bs_img_w)

static inline bool bit_get(const uint8_t *b, uint32_t i) { return (b[i >> 3] >> (i & 7)) & 1; }
static inline void bit_flip(uint8_t *b, uint32_t i) { b[i >> 3] ^= (uint8_t)(1u << (i & 7)); }

/* One DR scan of `len` bits from bs_img, from Run-Test/Idle back to it; the TDO bits into tdo (packed, word aligned).
 * One PIO set-up for the whole scan (src/jtag_pio.c). false when JTAG isn't connected. */
static bool __not_in_flash_func(bs_scan)(uint32_t len, uint32_t *tdo)
{
#if PROBE_JTAG
    if (!jtag_gpio_active) return false;
    xSemaphoreTake(dap_wire, portMAX_DELAY);
    dory_jtag_dr_scan(len, bs_img_w, tdo, DAP_Data.fast_clock ? 0U : DAP_Data.clock_delay);
    xSemaphoreGive(dap_wire);
    return true;
#else
    (void)len; (void)tdo;
    return false;
#endif
}

/* Run a format-1 program; the kept bits into out (count u16, then the bits). false when malformed */
static bool __not_in_flash_func(bs_program)(const uint8_t *p, uint32_t n, uint8_t *out, uint16_t *out_len)
{
    static uint32_t tdo_w[BS_BITS / 32];
    const uint8_t *tdo = (const uint8_t *)tdo_w;
    if (n < 7 || p[0] != 1) return false;
    uint32_t len = rd16(p + 1), steps = rd32(p + 3);
    if (len == 0 || len > BS_BITS) return false;
    uint32_t pos = 7, kept = 0, img_bytes = (len + 7) / 8;
    if (pos + img_bytes > n) return false;
    memcpy(bs_img, p + pos, img_bytes);
    pos += img_bytes;
    memset(out, 0, 2 + (RBUF - 2));
    for (uint32_t s = 0; s < steps; s++) {
        if (pos >= n) return false;
        uint8_t h = p[pos++];
        uint32_t flips = (h == 0x7F) ? 126 : (h & 0x7F);
        if (pos + 2 * flips > n) return false;
        for (uint32_t f = 0; f < flips; f++) {
            uint32_t b = rd16(p + pos);
            pos += 2;
            if (b >= len) return false;
            bit_flip(bs_img, b);
        }
        if (h == 0x7F) continue;                 /* more flips for the same scan follow */
        if (!bs_scan(len, tdo_w)) return false;
        if (h & 0x80) {
            if (pos + 2 > n) return false;
            uint32_t c = rd16(p + pos);
            pos += 2;
            if (c >= len || kept >= (RBUF - 2) * 8) return false;
            if (bit_get(tdo, c)) out[2 + (kept >> 3)] |= (uint8_t)(1u << (kept & 7));
            kept++;
        }
    }
    wr16(out, (uint16_t)kept);
    *out_len = (uint16_t)(2 + (kept + 7) / 8);
    return true;
}

static void __not_in_flash_func(job)(void *arg)
{
    (void)arg;
    for (;;) {
        ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
        dory_la_script_started(); /* docs/153: a capture armed on the next script starts here */
        uint32_t t0 = time_us_32(), iterations = 0, pc = 0;
        st_dap_us = st_emit_us = st_daps = st_emits = 0;
        uint32_t loop_pc[DEPTH], loop_left[DEPTH], loop_i[DEPTH];
        int sp = 0;
        uint8_t reason = 0;
        memset(slot_len, 0xFF, sizeof slot_len); /* 0xFFFF: nothing yet, so the first DAPCHG emits */
        while (pc < script_len) {
            tx_flush_if(false);
            if (stop_req) { reason = 1; break; }
            const uint8_t *p = script + pc;
            uint32_t n = op_len(p, script_len - pc);
            uint32_t next = pc + n;
            switch (p[0]) {
            case 0x01: case 0x02: {
                uint8_t slot = p[1];
                dap_run(p + 4, rd16(p + 2));
                if (p[0] == 0x01) {
                    if (slot != 0xFF) emit(slot, R, R_len);
                } else if (slot_len[slot] != R_len || memcmp(slot_buf[slot], R, R_len) != 0) {
                    memcpy(slot_buf[slot], R, R_len);
                    slot_len[slot] = R_len;
                    emit(slot, R, R_len);
                }
                break;
            }
            case 0x03:
                loop_pc[sp] = next;
                loop_left[sp] = rd32(p + 1);
                loop_i[sp] = 0;
                sp++;
                break;
            case 0x04:
                iterations++;
                if (loop_left[sp - 1] == 0 || --loop_left[sp - 1] > 0) {
                    next = loop_pc[sp - 1];
                    loop_i[sp - 1]++;
                } else sp--;
                if ((iterations & 0xFF) == 0) taskYIELD();
                break;
            case 0x05: {
                /* Sleep all but the last ms or so in ticks (50 us each), then busy-wait to the deadline. It slept
                 * us / 1000 whole ms before, so a 2.5 ms wait was 2 ms (docs/153's capture of a 1200 baud UART). */
                uint32_t us = rd32(p + 1), end = time_us_32() + us;
                tx_flush_if(true);
                if (us >= 2000) vTaskDelay((us - 1000) / (1000000 / configTICK_RATE_HZ));
                while ((int32_t)(time_us_32() - end) < 0) tight_loop_contents();
                break;
            }
            case 0x06: {
                uint16_t cl = rd16(p + 1);
                const uint8_t *q = p + 3 + cl;
                uint16_t off = rd16(q);
                uint32_t mask = rd32(q + 2), val = rd32(q + 6), tmo = rd32(q + 10), w0 = time_us_32();
                for (;;) {
                    tx_flush_if(false);
                    dap_run(p + 3, cl);
                    if ((R_word(off) & mask) == val) break;
                    if (stop_req) { reason = 1; next = script_len; break; }
                    if (time_us_32() - w0 > tmo) { reason = 3; next = script_len; break; }
                }
                break;
            }
            case 0x07: {
                uint32_t base = rd32(p + 3);
                uint8_t shift = p[7];
                uint16_t buckets = rd16(p + 8);
                hist_n = buckets;
                for (uint32_t off = rd16(p + 1); off + 4 <= R_len; off += 4) {
                    uint32_t b = (rd32(R + off) - base) >> shift;
                    if (b >= (uint32_t)buckets - 1) b = buckets - 1;
                    hist[b]++;
                }
                break;
            }
            case 0x08:
                emit(p[1], (const uint8_t *)hist, hist_n * 4);
                memset(hist, 0, sizeof hist);
                break;
            case 0x09:
                if ((R_word(rd16(p + 1)) & rd32(p + 3)) == rd32(p + 7) && sp > 0) {
                    next = skip_to_end(loop_pc[sp - 1]);
                    sp--;
                }
                break;
            case 0x0A:
                emit(p[1], R, R_len);
                break;
            case 0x0C: {
                static uint8_t cmd[RBUF];
                const uint8_t *q = script + pc;
                uint16_t cl = rd16(q + 2), at = rd16(q + 4);
                memcpy(cmd, q + 10, cl);
                wr32(cmd + at, rd32(cmd + at) + rd32(q + 6) * (sp > 0 ? loop_i[sp - 1] : 0));
                dap_run(cmd, cl);
                if (q[1] != 0xFF) emit(q[1], R, R_len);
                break;
            }
            case 0x0D: {
                static uint8_t cmd[RBUF];
                const uint8_t *q = script + pc;
                uint16_t cl = rd16(q + 2), at = rd16(q + 4), roff = rd16(q + 6);
                memcpy(cmd, q + 12, cl);
                wr32(cmd + at, R_word(roff) + rd32(q + 8));
                dap_run(cmd, cl);
                if (q[1] != 0xFF) emit(q[1], R, R_len);
                break;
            }
            case 0x0E:
                if (time_us_32() - t0 > rd32(p + 1) && sp > 0) {
                    next = skip_to_end(loop_pc[sp - 1]);
                    sp--;
                }
                break;
            case 0x0F: {
                static uint8_t bsout[RBUF];
                uint16_t ol = 0;
                if (!dory_lock_bsprog_ok()) { reason = 4; next = script_len; break; } /* raw DR scans: the lock */
                if (!bs_program(p + 4, rd16(p + 2), bsout, &ol)) { reason = 2; next = script_len; break; }
                memcpy(R, bsout, ol);
                R_len = ol;
                if (p[1] != 0xFF) emit(p[1], R, R_len);
                break;
            }
            case 0x0B:
                if ((R_word(rd16(p + 1)) & rd32(p + 3)) == rd32(p + 7)) next = skip_ops(next, rd16(p + 11));
                break;
            case 0x10: /* LASTART: a capture armed for it starts sampling (docs/153, dory_la.c) */
                dory_la_start_op();
                break;
            case 0x11: /* LAMARK tag: the time and the capture's word count, in its side log */
                dory_la_mark(p[1]);
                break;
            case 0x12: {
                struct dory_trig_arm a = {
                    .at = rd32(p + 1), .until = rd32(p + 5),
                    .active_low = (p[9] & 1) != 0, .width_mode = (p[9] & 2) != 0,
                };
                uint8_t st = dory_trig_arm(&a);
                if (st) { reason = st == 2 ? 4 : 2; next = script_len; }
                break;
            }
            case 0x13: {
                uint32_t waited = 0;
                uint8_t rec[9];
                tx_flush_if(true);
                rec[0] = dory_trig_wait(rd32(p + 2), &waited);
                wr32(rec + 1, waited);
                wr32(rec + 5, dory_trig_measured()); /* before the disarm: it reads the machine's RX FIFO */
                dory_trig_disarm();
                if (p[1] != 0xFF) emit(p[1], rec, sizeof rec);
                break;
            }
            case 0x14: {
                struct dory_trig_pin tp = {
                    .delay_cyc = rd32(p + 1), .width_cyc = rd32(p + 5),
                    .active_low = (p[9] & 1) != 0, .falling = (p[9] & 2) != 0, .measure = (p[9] & 4) != 0,
                };
                uint8_t st = dory_trig_pin_arm(&tp);
                if (st) { reason = st == 2 ? 4 : 2; next = script_len; }
                break;
            }
            default:
                reason = 2;
                next = script_len;
            }
            pc = next;
        }
        dory_trig_disarm(); /* a script that stopped between the arm and the wait leaves no machine running */
        stage_push();       /* every RECORD before DONE, and its time in DONE's split */
        uint8_t d[26];
        d[0] = 0x11;
        d[1] = reason;
        wr32(d + 2, iterations);
        wr32(d + 6, time_us_32() - t0);
        wr32(d + 10, st_dap_us);
        wr32(d + 14, st_emit_us);
        wr32(d + 18, st_daps);
        wr32(d + 22, st_emits);
        send_frame(d, 26, NULL, 0);
        running = false;
    }
}

/* Pin levels with a pull applied (docs/142 §142.3 step 1). RP2350 erratum E9: with the input buffer on, a
 * pad's pull-down can't hold an undriven pin low (it settles near 2.2 V and reads 1). So the pull settles with
 * the input buffer off, and the input goes on just for the read. */
static void pads(const uint8_t *p, uint8_t *out)
{
    uint32_t mask = rd32(p), levels;
    uint8_t pull = p[4];
    uint16_t settle = rd16(p + 5);
    for (uint pin = 0; pin < 30; pin++) {
        if (!(mask & (1u << pin))) continue;
        gpio_set_input_enabled(pin, false);
#if PICO_RP2350
        hw_clear_bits(&pads_bank0_hw->io[pin], PADS_BANK0_GPIO0_ISO_BITS);
#endif
        gpio_set_pulls(pin, pull == 1, pull == 2);
    }
    busy_wait_us_32(settle);
    uint32_t save = save_and_disable_interrupts();
    for (uint pin = 0; pin < 30; pin++)
        if (mask & (1u << pin)) gpio_set_input_enabled(pin, true);
    busy_wait_at_least_cycles(30);
    levels = gpio_get_all();
    restore_interrupts(save);
    out[0] = 0x03;
    wr32(out + 1, levels);
}

static void handle(const uint8_t *f, uint32_t n)
{
    uint8_t out[20];
    if (n < 1) return;
    switch (f[0]) {
    case 0x00:
        out[0] = 0x00;
        out[1] = 2;  /* 2: op 0x0A */
        wr16(out + 2, SCRIPT_MAX);
        out[4] = SLOTS;
        wr16(out + 5, RBUF);
        wr32(out + 7, sysinfo_hw->chip_id); /* revision in bits 31:28 */
        wr32(out + 11, clock_get_hz(clk_sys)); /* SWCLK is clk_sys / (4 n), probe.c */
        out[15] = DORY_OPS;
        send_frame(out, 16, (const uint8_t *)PROBE_VERSION, sizeof(PROBE_VERSION) - 1);
        break;
    case 0x01:
        out[0] = 0x01;
        if (running) { out[1] = 1; send_frame(out, 2, NULL, 0); break; }
        if (n - 1 > SCRIPT_MAX) { out[1] = 2; send_frame(out, 2, NULL, 0); break; }
        memcpy(script, f + 1, n - 1);
        script_len = n - 1;
        if (!script_ok()) { out[1] = 2; send_frame(out, 2, NULL, 0); break; }
        out[1] = 0;
        send_frame(out, 2, NULL, 0);
        stop_req = false;
        running = true;
        xTaskNotifyGive(job_task);
        break;
    case 0x02:
        stop_req = true;
        out[0] = 0x02;
        send_frame(out, 1, NULL, 0);
        break;
    case 0x03:
        if (n < 8) return;
        if (!dory_lock_pins_ok(rd32(f + 1))) { out[0] = 0x83; send_frame(out, 1, NULL, 0); break; }
        pads(f + 1, out);
        send_frame(out, 5, NULL, 0);
        break;
    case 0x04:
        if (n < 5 || f[1] >= 30) return;
        gpio_set_drive_strength(f[1], (enum gpio_drive_strength)(f[2] & 3));
        gpio_set_slew_rate(f[1], f[3] ? GPIO_SLEW_RATE_FAST : GPIO_SLEW_RATE_SLOW);
        gpio_set_input_hysteresis_enabled(f[1], f[4] != 0);
        out[0] = 0x04;
        send_frame(out, 1, NULL, 0);
        break;
    case 0x06: {
        if (n < 5) return;
        out[0] = 0x06;
        xSemaphoreTake(dap_wire, portMAX_DELAY);
        if (DAP_Data.debug_port != DAP_PORT_DISABLED) {
            out[1] = 1;
        } else if (!dory_lock_pinmap_ok()) {
            out[1] = 2; /* refused by the lock */
        } else {
            if (f[1] < 30) dory_pin_swclk = f[1];
            if (f[2] < 30) dory_pin_swdio = f[2];
            if (f[3] < 30) dory_pin_tdi = f[3];
            if (f[4] < 30) dory_pin_tdo = f[4];
            out[1] = 0;
        }
        xSemaphoreGive(dap_wire);
        send_frame(out, 2, NULL, 0);
        break;
    }
    case 0x07:
        if (n < 3 || f[1] >= 30) return;
        if (f[2]) hw_set_bits(&pio0->input_sync_bypass, 1u << f[1]);
        else hw_clear_bits(&pio0->input_sync_bypass, 1u << f[1]);
        out[0] = 0x07;
        send_frame(out, 1, NULL, 0);
        break;
    case 0x0B: {
        static uint8_t lo[4 + 32 + 8 * LOCK_RANGES];
        uint32_t k = dory_lock_op(f, n, lo, sizeof lo);
        send_frame(lo, k, NULL, 0);
        break;
    }
    case 0x0C:
        if (n < 10) return;
        if (rd32(f + 2)) cdc_uart_baud(0, rd32(f + 2));
        if (n >= 14 && rd32(f + 6) && CDC_UART_PORTS > 1) cdc_uart_baud(1, rd32(f + 6));
        tap_mask = f[1] & ((1u << CDC_UART_PORTS) - 1);
        cdc_uart_tap_changed(tap_mask);
        out[0] = 0x0C;
        send_frame(out, 1, NULL, 0);
        break;
    case 0x0D: {
        if (n < 2 || f[1] >= CDC_UART_PORTS) return;
        uint32_t k = cdc_uart_send(f[1], f + 2, n - 2);
        out[0] = 0x0D;
        wr16(out + 1, (uint16_t)k);
        send_frame(out, 3, NULL, 0);
        break;
    }
    case 0x0E: {
        if (n < 4) return;
        tap_mask = f[1] & ((1u << CDC_UART_PORTS) - 1);
        cdc_uart_tap_changed(tap_mask);
        uint32_t ms = rd16(f + 2);
        xSemaphoreTake(dap_wire, portMAX_DELAY);
        gpio_set_function(PROBE_PIN_RESET, GPIO_FUNC_SIO);
        gpio_pull_up(PROBE_PIN_RESET);
        gpio_put(PROBE_PIN_RESET, 0);
        gpio_set_dir(PROBE_PIN_RESET, GPIO_OUT);
        vTaskDelay(pdMS_TO_TICKS(ms ? ms : 1));
        gpio_set_dir(PROBE_PIN_RESET, GPIO_IN); /* open drain: released, the pull-up and the target's take it */
        uint32_t ts = time_us_32();
        xSemaphoreGive(dap_wire);
        out[0] = 0x0E;
        wr32(out + 1, ts);
        send_frame(out, 5, NULL, 0);
        break;
    }
    case 0x0F:
        if (n < 3 || f[1] >= CDC_UART_PORTS) return;
        cdc_uart_loopback(f[1], f[2] != 0);
        out[0] = 0x0F;
        send_frame(out, 1, NULL, 0);
        break;
    case 0x18: {
        if (n < 13) return;
        out[0] = 0x18;
        wr32(out + 2, 0);
        wr32(out + 6, 0);
        wr32(out + 10, clock_get_hz(clk_sys));
        /* it drives nRESET, which the lock counts as a debug pin */
        if (!dory_lock_pins_ok((1u << PROBE_PIN_RESET) | (1u << PROBE_PIN_TRIG))) {
            out[1] = 2;
            send_frame(out, 14, NULL, 0);
            break;
        }
        if (f[1] != 0) {
            out[1] = 4;
            send_frame(out, 14, NULL, 0);
            break;
        }
        struct dory_trig_shot s = {
            .low_ms = rd16(f + 2),
            .delay_cyc = rd32(f + 4),
            .width_cyc = rd32(f + 8),
            .active_low = (f[12] & 1) != 0,
        };
        xSemaphoreTake(dap_wire, portMAX_DELAY);
        out[1] = dory_trig_shot(&s);
        xSemaphoreGive(dap_wire);
        wr32(out + 2, s.ts_us);
        wr32(out + 6, s.elapsed_us);
        send_frame(out, 14, NULL, 0);
        break;
    }
    case 0x09:
        if (n < 5) return;
        swo_baud = rd32(f + 1);
        out[0] = 0x09;
        send_frame(out, 1, NULL, 0);
        break;
    case 0x0A:
        if (n < 2) return;
        out[0] = 0x0A;
        if (f[1] == 0) {
            out[1] = tck_cache_len;
            send_frame(out, 2, tck_cache, tck_cache_len);
            break;
        }
        if (f[1] == 1) {
            uint32_t k = n - 2 > sizeof tck_cache ? sizeof tck_cache : n - 2;
            memcpy(tck_cache, f + 2, k);
            tck_cache_len = (uint8_t)k;
        } else {
            tck_cache_len = 0;
        }
        send_frame(out, 1, NULL, 0);
        break;
    case 0x08:
        if (n < 9) return;
        rtt_start = rd32(f + 1);
        rtt_len = rd32(f + 5);
        out[0] = 0x08;
        send_frame(out, 1, NULL, 0);
        break;
    case 0x13: case 0x14: case 0x15: case 0x16: case 0x17: { /* the logic analyser, dory_la.c (inspect: reads pins) */
        const uint8_t *body;
        uint32_t bn, k = dory_la_op(f, n, out, &body, &bn);
        if (k) send_frame(out, k, bn ? body : NULL, bn);
        break;
    }
    case 0x05:
        if (n < 3 || f[1] >= 30) return;
        if (!dory_lock_pins_ok(1u << f[1])) { out[0] = 0x85; send_frame(out, 1, NULL, 0); break; }
        /* G7399: gpio_init() makes the pin an input (and its output low) first, so driving a pin that was already
         * driven floated it for a moment. Every new `dory` process drives --tap-enable again, and with an
         * MPC5777C's JCOMP held high over a halted core the board's pull-down sometimes won that moment: the JTAGC
         * went through reset and the FCCU flagged NCF 9 (spurious debug), about 1 process in 120. So a drive now
         * sets the level, then the direction, then hands the pin to SIO, never an input in between. */
        /* the mode before, so the host can tell a first rise (an MPC5777C's debug freeze starting) from a re-drive */
        uint8_t before = (gpio_get_function(f[1]) == GPIO_FUNC_SIO && gpio_is_dir_out(f[1])) ? (gpio_get_out_level(f[1]) ? 2 : 1) : 0;
        if (f[2] == 0) {
            gpio_init(f[1]);
            gpio_set_dir(f[1], GPIO_IN);
        } else {
            gpio_put(f[1], f[2] == 2);
            gpio_set_dir(f[1], GPIO_OUT);
            gpio_set_function(f[1], GPIO_FUNC_SIO);
        }
#if PICO_RP2350
        hw_clear_bits(&pads_bank0_hw->io[f[1]], PADS_BANK0_GPIO0_ISO_BITS);
#endif
        out[0] = 0x05;
        out[1] = before;
        send_frame(out, 2, NULL, 0);
        break;
    }
}

static void rx_task(void *arg)
{
    (void)arg;
    for (;;) {
        if (!tud_vendor_mounted() || !tud_vendor_available()) {
            vTaskDelay(1);
            continue;
        }
        uint32_t k = tud_vendor_read(rx + rx_have, FRAME_MAX - rx_have);
        rx_have += k;
        while (rx_have >= 2) {
            uint32_t len = rd16(rx);
            if (len + 2 > FRAME_MAX) { rx_have = 0; break; } /* lost sync: drop */
            if (rx_have < len + 2) break;
            handle(rx + 2, len);
            memmove(rx, rx + 2 + len, rx_have - 2 - len);
            rx_have -= 2 + len;
        }
    }
}


/* ---------------------------------------------------------------- RTT */

static uint32_t rtt_cb, rtt_up_buf, rtt_up_size;
static uint8_t rtt_req[64], rtt_resp[RBUF];

/* A DAP command for the RTT task, which has its own buffers (the job may be running a script) */
static uint16_t rtt_dap(const uint8_t *cmd, uint16_t n)
{
    memcpy(rtt_req, cmd, n);
    xSemaphoreTake(dap_wire, portMAX_DELAY);
    uint32_t r = DAP_ExecuteCommand(rtt_req, rtt_resp);
    xSemaphoreGive(dap_wire);
    return (uint16_t)(r & 0xFFFF);
}

/* SWD connect, line reset, DPIDR, sticky errors off, debug power up; true when the target answered */
static bool rtt_connect(void)
{
    static const uint8_t c_connect[] = {0x02, 1};
    static const uint8_t c_clock[] = {0x11, 0x00, 0x09, 0x3D, 0x00}; /* 4 MHz asked: 3.75 */
    static const uint8_t c_ones[] = {0x12, 51, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF};
    static const uint8_t c_switch[] = {0x12, 16, 0x9E, 0xE7};
    static const uint8_t c_idle[] = {0x12, 8, 0x00};
    static const uint8_t c_up[] = {0x05, 0, 3, 0x02, 0x00, 0x1E, 0, 0, 0, 0x04, 0, 0, 0, 0x50};
    if (DAP_Data.debug_port == DAP_PORT_SWD) return true;
    rtt_dap(c_connect, sizeof c_connect);
    rtt_dap(c_clock, sizeof c_clock);
    rtt_dap(c_ones, sizeof c_ones);
    rtt_dap(c_switch, sizeof c_switch);
    rtt_dap(c_ones, sizeof c_ones);
    rtt_dap(c_idle, sizeof c_idle);
    uint16_t n = rtt_dap(c_up, sizeof c_up);
    return n >= 7 && rtt_resp[2] == 1;
}

/* n words from addr (n <= 256, inside one 1 KB block) into rtt_resp + 4; true on an OK transfer */
static bool rtt_read(uint32_t addr, uint16_t n)
{
    uint8_t c[24];
    c[0] = 0x05; c[1] = 0; c[2] = 3;
    c[3] = 0x08; wr32(c + 4, 0);           /* DP SELECT */
    c[8] = 0x01; wr32(c + 9, 0x23000012);  /* CSW: word, increment */
    c[13] = 0x05; wr32(c + 14, addr);      /* TAR */
    if (rtt_dap(c, 18) < 3 || rtt_resp[2] != 1) return false;
    c[0] = 0x06; c[1] = 0; wr16(c + 2, n); c[4] = 0x0F; /* TransferBlock, read DRW */
    uint16_t r = rtt_dap(c, 5);
    return r >= 4 && (rtt_resp[3] & 7) == 1;
}

static bool rtt_write(uint32_t addr, uint32_t v)
{
    uint8_t c[24];
    c[0] = 0x05; c[1] = 0; c[2] = 4;
    c[3] = 0x08; wr32(c + 4, 0);
    c[8] = 0x01; wr32(c + 9, 0x23000002);
    c[13] = 0x05; wr32(c + 14, addr);
    c[18] = 0x0D; wr32(c + 19, v);
    return rtt_dap(c, 23) >= 3 && rtt_resp[2] == 1;
}

static bool rtt_find(void)
{
    static const char id[] = "SEGGER RTT";
    for (uint32_t a = rtt_start; a < rtt_start + rtt_len; a += 1024) {
        if (!rtt_read(a, 256)) return false;
        for (uint32_t k = 0; k + 16 <= 1024; k += 4)
            if (memcmp(rtt_resp + 4 + k, id, 10) == 0) {
                rtt_cb = a + k;
                /* up buffer 0 at cb + 24: name, pBuffer, size, WrOff, RdOff, flags */
                if (!rtt_read(rtt_cb + 24, 6)) return false;
                rtt_up_buf = rd32(rtt_resp + 4 + 4);
                rtt_up_size = rd32(rtt_resp + 4 + 8);
                return rtt_up_size > 0 && rtt_up_size < 0x100000;
            }
    }
    return false;
}


/* ---------------------------------------------------------------- SWO */

#define SWO_PIO pio1
static int swo_sm = -1;
static uint swo_offset;

static void swo_start(uint32_t baud)
{
    if (swo_sm < 0) {
        swo_sm = pio_claim_unused_sm(SWO_PIO, true);
        swo_offset = pio_add_program(SWO_PIO, &swo_rx_program);
    }
    pio_sm_set_enabled(SWO_PIO, swo_sm, false);
    pio_sm_clear_fifos(SWO_PIO, swo_sm);
    if (baud) {
        /* the PIO reads the pad's input: on, and (RP2350) out of isolation, which nothing has done for this
         * pin in SWD mode */
        gpio_set_input_enabled(dory_pin_tdo, true);
#if PICO_RP2350
        hw_clear_bits(&pads_bank0_hw->io[dory_pin_tdo], PADS_BANK0_GPIO0_ISO_BITS);
#endif
        swo_rx_init(SWO_PIO, swo_sm, swo_offset, dory_pin_tdo, baud);
    }
}

/* ITM packets (Armv7-M D4.2): a source packet's header has bits 1:0 = payload size (1, 2, 4 bytes) and bit 2 =
 * 0 for a software stimulus port, its number in bits 7:3; a header with bits 1:0 = 0 is a protocol packet (sync
 * 0x00, overflow 0x70, timestamps whose following bytes have bit 7 set). Port 0's payload bytes are the text. */
static void swo_poll(void)
{
    static uint8_t left, port_text, in_ts;
    static uint8_t out[64];
    uint32_t n = 0;
    while (!pio_sm_is_rx_fifo_empty(SWO_PIO, swo_sm) && n < sizeof out) {
        uint8_t b = (uint8_t)(pio_sm_get(SWO_PIO, swo_sm) >> 24);
        if (left) {
            if (port_text) out[n++] = b;
            left--;
        } else if (in_ts) {
            in_ts = (b & 0x80) != 0;
        } else if (b & 3) {
            left = (b & 3) == 3 ? 4 : (b & 3);
            port_text = !(b & 4) && (b >> 3) == 0;
        } else if ((b & 0x0F) == 0 && (b & 0x80)) {
            in_ts = 1; /* a timestamp: continuation bytes follow while bit 7 is set */
        }
    }
    if (n && tud_cdc_n_connected(DORY_DATA_CDC)) {
        tud_cdc_n_write(DORY_DATA_CDC, out, n);
        tud_cdc_n_write_flush(DORY_DATA_CDC);
    }
}

static void rtt_task(void *arg)
{
    (void)arg;
    bool found = false;
    static uint8_t chunk[1024];
    for (;;) {
        if (swo_baud != swo_baud_set) {
            swo_baud_set = swo_baud;
            swo_start(swo_baud_set);
        }
        if (swo_baud_set) {
            /* the RX FIFO holds 8 bytes: poll without sleeping, yielding to the other tasks */
            swo_poll();
            taskYIELD();
            continue;
        }
        vTaskDelay(pdMS_TO_TICKS(1));
        if (!tud_cdc_n_connected(DORY_DATA_CDC)) {
            found = false;
            continue;
        }
        if (!found) {
            if (!rtt_connect() || !rtt_find()) {
                vTaskDelay(pdMS_TO_TICKS(500));
                continue;
            }
            found = true;
        }
        /* WrOff, RdOff of up buffer 0 */
        if (!rtt_read(rtt_cb + 24 + 12, 2)) { found = false; continue; }
        uint32_t wr = rd32(rtt_resp + 4), rd = rd32(rtt_resp + 8);
        if (wr >= rtt_up_size || rd >= rtt_up_size) { found = false; continue; }
        while (rd != wr) {
            uint32_t end = wr > rd ? wr : rtt_up_size;
            uint32_t n = end - rd;
            uint32_t room = tud_cdc_n_write_available(DORY_DATA_CDC);
            if (n > room) n = room;
            if (n > sizeof chunk - 8) n = sizeof chunk - 8;
            if (n == 0) break;
            /* the words that cover [rd, rd + n), inside one 1 KB block */
            uint32_t a = rtt_up_buf + rd, a0 = a & ~3u;
            uint32_t to_block = 0x400 - (a0 & 0x3FF);
            if (n > to_block - (a - a0)) n = to_block - (a - a0);
            uint16_t words = (uint16_t)((a - a0 + n + 3) / 4);
            if (!rtt_read(a0, words)) { found = false; break; }
            memcpy(chunk, rtt_resp + 4 + (a - a0), n);
            tud_cdc_n_write(DORY_DATA_CDC, chunk, n);
            rd = (rd + n) % rtt_up_size;
            if (!rtt_write(rtt_cb + 24 + 16, rd)) { found = false; break; }
        }
        tud_cdc_n_write_flush(DORY_DATA_CDC);
    }
}

void dory_engine_init(void)
{
    if (!dap_wire) dap_wire = xSemaphoreCreateMutex();
    if (!tx_lock) tx_lock = xSemaphoreCreateMutex();
}

void dory_engine_start(void)
{
    TaskHandle_t rx_h;
    /* a running script gets core 1 ahead of the tasks that share it (CMSIS-DAP, autobaud, RTT): at their
     * priority it had a round-robin share, and ran a boundary-scan program 1.8x slower than the host did over
     * USB. The receive task is as high, so a STOP still gets in; it sleeps when there is nothing to read. */
    xTaskCreate(rx_task, "DORYRX", 512, NULL, tskIDLE_PRIORITY + 2, &rx_h);
    xTaskCreate(job, "DORYJOB", 512, NULL, tskIDLE_PRIORITY + 2, &job_task);
    TaskHandle_t rtt_h;
    xTaskCreate(rtt_task, "DORYRTT", 512, NULL, tskIDLE_PRIORITY + 1, &rtt_h);
    xTaskCreate(tap_task, "DORYTAP", 512, NULL, tskIDLE_PRIORITY + 2, &tap_h);
#if (configNUMBER_OF_CORES > 1)
    vTaskCoreAffinitySet(rx_h, (1 << 1));
    vTaskCoreAffinitySet(job_task, (1 << 1));
    vTaskCoreAffinitySet(rtt_h, (1 << 1));
    vTaskCoreAffinitySet(tap_h, (1 << 1));
#endif
}
