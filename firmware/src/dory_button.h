/* SPDX-License-Identifier: Apache-2.0 */
#ifndef DORY_BUTTON_H_
#define DORY_BUTTON_H_

#include <stdint.h>

/* BOOTSEL read at run time (dory_button.c); counters for the vendor request in main.c */
struct dory_button {
    uint32_t reads, pressed, unparked, max_us;
    uint32_t last; /* 0 unknown, 1 up, 2 down */
    uint32_t busy;
};
extern struct dory_button dory_button;

void dory_button_start(void);    /* its tasks, before the scheduler */
int dory_button_read(void);      /* from a task: 1 pressed, 0 not, -1 couldn't read */
void dory_button_test(uint32_t n); /* n reads, 1 ms apart, in the button task */
#include <stdbool.h>
bool dory_park_run(void (*fn)(void *), void *arg); /* from a core 0 task: fn (in RAM) with core 1 parked */

#endif
