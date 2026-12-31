/* SPDX-License-Identifier: GPL-2.0-or-later */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "hardware/clocks.h"
#include "hardware/gpio.h"
#include "sc_pico_scsi_gpio.h"

_Static_assert(SC_PICO_SCSI_LINE_DATA == 0xffu, "DB0-DB7 on GPIO 0-7");
_Static_assert(SC_PICO_SCSI_LINE_PARITY == 1u << 8, "DBP on GPIO 8");
_Static_assert(SC_PICO_SCSI_LINE_CD == 1u << PIN_CD, "C/D");
_Static_assert(SC_PICO_SCSI_LINE_REQ == 1u << PIN_REQ, "REQ");
_Static_assert(SC_PICO_SCSI_LINE_BSY == 1u << PIN_BSY, "BSY");
_Static_assert(SC_PICO_SCSI_LINE_SEL == 1u << PIN_SEL, "SEL");
_Static_assert(SC_PICO_SCSI_LINE_IO == 1u << PIN_IO, "I/O");
_Static_assert(SC_PICO_SCSI_LINE_ACK == 1u << PIN_ACK, "ACK");
_Static_assert(SC_PICO_SCSI_LINE_MSG == 1u << PIN_MSG, "MSG");

static sc_pico_scsi_bus_ops board_ops;

__force_inline static uint32_t pins_differing_from(uint32_t wanted_levels) {
  return sio_hw->gpio_out ^ wanted_levels;
}

static uint32_t __not_in_flash_func(read_asserted_lines)(void* context) {
  (void)context;
  return sc_pico_scsi_gpio_read_asserted_lines();
}

static void __not_in_flash_func(drive_data)(void* context,
                                            uint32_t data_lines) {
  (void)context;
  uint32_t wanted_levels = ~data_lines & DATA_PINS;
  sio_hw->gpio_togl = pins_differing_from(wanted_levels) & DATA_PINS;
  sio_hw->gpio_oe_set = DATA_PINS;
  sio_hw->gpio_set = 1u << PIN_DATA_DRIVES_CABLE_WHEN_HIGH;
}

static void __not_in_flash_func(release_data)(void* context) {
  (void)context;
  sio_hw->gpio_clr = 1u << PIN_DATA_DRIVES_CABLE_WHEN_HIGH;
  sio_hw->gpio_oe_clr = DATA_PINS;
}

static void __not_in_flash_func(drive_control)(void* context,
                                               uint32_t control_lines) {
  (void)context;
  sc_pico_scsi_gpio_drive_control(control_lines);
}

static uint32_t __not_in_flash_func(read_clock)(void* context) {
  (void)context;
  return time_us_32();
}

static void __not_in_flash_func(wait_ns)(void* context, uint32_t delay_ns) {
  (void)context;
  sc_pico_scsi_gpio_wait_ns(delay_ns);
}

static void open_output_high_without_glitch(uint32_t pin) {
  gpio_init(pin);
  gpio_disable_pulls(pin);
  gpio_put(pin, true);
  gpio_set_dir(pin, GPIO_OUT);
}

static void open_buffer_driven_input(uint32_t pin) {
  gpio_init(pin);
  gpio_disable_pulls(pin);
}

const sc_pico_scsi_bus_ops* sc_pico_scsi_bus_open(void (*idle)(void* context)) {
  hard_assert(clock_get_hz(clk_sys) == SYS_CLK_HZ);

  open_output_high_without_glitch(PIN_INITIATOR_MODE_WHEN_HIGH);
  open_output_high_without_glitch(PIN_SEL);
  open_output_high_without_glitch(PIN_ACK);
  gpio_init(PIN_DATA_DRIVES_CABLE_WHEN_HIGH);
  gpio_put(PIN_DATA_DRIVES_CABLE_WHEN_HIGH, false);
  gpio_set_dir(PIN_DATA_DRIVES_CABLE_WHEN_HIGH, GPIO_OUT);
  for(uint32_t pin = 0; pin <= PIN_DBP; pin++) open_buffer_driven_input(pin);
  open_buffer_driven_input(PIN_CD);
  open_buffer_driven_input(PIN_REQ);
  open_buffer_driven_input(PIN_BSY);
  open_buffer_driven_input(PIN_IO);
  open_buffer_driven_input(PIN_MSG);

  board_ops.context = NULL;
  board_ops.read_asserted_lines = read_asserted_lines;
  board_ops.drive_data = drive_data;
  board_ops.release_data = release_data;
  board_ops.drive_control = drive_control;
  board_ops.now_us = read_clock;
  board_ops.delay_ns = wait_ns;
  board_ops.idle_that_never_touches_the_bus = idle;
  return &board_ops;
}
