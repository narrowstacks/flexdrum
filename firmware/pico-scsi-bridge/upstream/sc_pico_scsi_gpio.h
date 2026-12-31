/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef SC_PICO_SCSI_GPIO_H
#define SC_PICO_SCSI_GPIO_H

#include <stdint.h>

#include "hardware/structs/sio.h"
#include "hardware/timer.h"
#include "pico/platform.h"
#include "sc_pico_scsi.h"

#define PIN_DBP 8
#define DATA_PINS 0x1ffu
#define PIN_DATA_DRIVES_CABLE_WHEN_HIGH 9
#define PIN_CD 18
#define PIN_REQ 19
#define PIN_BSY 20
#define PIN_SEL 21
#define PIN_IO 22
#define PIN_ACK 26
#define PIN_INITIATOR_MODE_WHEN_HIGH 27
#define PIN_MSG 28

#define READ_PINS    \
  (DATA_PINS |       \
   (1u << PIN_CD) |  \
   (1u << PIN_REQ) | \
   (1u << PIN_BSY) | \
   (1u << PIN_IO) |  \
   (1u << PIN_MSG))
#define CONTROL_PINS ((1u << PIN_SEL) | (1u << PIN_ACK))
#define SC_PICO_SCSI_GPIO_NS_PER_US 1000u
#define SC_PICO_SCSI_GPIO_CYCLES_PER_US (SYS_CLK_HZ / 1000000u)
#define LONGEST_CYCLE_COUNTED_DELAY_NS 1000000u

__force_inline static uint32_t sc_pico_scsi_gpio_read_asserted_lines(void) {
  return ~sio_hw->gpio_in & READ_PINS;
}

__force_inline static void sc_pico_scsi_gpio_drive_control(
  uint32_t control_lines) {
  sio_hw->gpio_clr = control_lines & CONTROL_PINS;
  sio_hw->gpio_set = ~control_lines & CONTROL_PINS;
}

__force_inline static void sc_pico_scsi_gpio_wait_ns(uint32_t delay_ns) {
  if(delay_ns >= LONGEST_CYCLE_COUNTED_DELAY_NS) {
    busy_wait_us_32(delay_ns / SC_PICO_SCSI_GPIO_NS_PER_US + 1);
    return;
  }
  busy_wait_at_least_cycles((delay_ns * SC_PICO_SCSI_GPIO_CYCLES_PER_US +
                             SC_PICO_SCSI_GPIO_NS_PER_US -
                             1) /
                            SC_PICO_SCSI_GPIO_NS_PER_US);
}

#endif
