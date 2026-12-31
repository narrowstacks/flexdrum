/* SPDX-License-Identifier: GPL-2.0-or-later */
/* USB on core 0, the SCSI bus on core 1, so that USB interrupts never delay a bus handshake. */
#include <pico/binary_info.h>
#include <pico/multicore.h>

#include "bridge.h"
#include "sc_pico_scsi.h"
#include "usb.h"

bi_decl(bi_program_version_string(BRIDGE_VERSION));

static bridge the_bridge;

static void run_commands_on_core_1(void) {
  for(;;) {
    multicore_fifo_pop_blocking();
    bridge_run_command(&the_bridge);
  }
}

static void start_command(bridge* bridge) {
  (void)bridge;
  multicore_fifo_push_blocking(1);
}

int main(void) {
  sc_pico_scsi_init(sc_pico_scsi_bus_open(NULL));
  bridge_init(&the_bridge, BRIDGE_VERSION, start_command);
  multicore_launch_core1(run_commands_on_core_1);
  usb_start(&the_bridge);
  for(;;) usb_poll();
}
