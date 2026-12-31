/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef SC_PICO_SCSI_H
#define SC_PICO_SCSI_H

#include <stdbool.h>
#include <stdint.h>

#define SC_PICO_SCSI_OWN_ID 7
#define SC_PICO_SCSI_CDB_MAX_BYTES 16
#define SC_PICO_SCSI_AUTOSENSE_BYTES 32
#define SC_PICO_SCSI_DEFAULT_TIMEOUT_MS 30000u
#define SC_PICO_SCSI_MAX_TIMEOUT_MS 3600000u
#define SC_PICO_SCSI_NO_BYTE 0xff
#define SC_PICO_SCSI_DRAIN_KEPT_BYTES 8

#define SC_PICO_SCSI_LINE_DATA 0x000000ffu
#define SC_PICO_SCSI_LINE_PARITY (1u << 8)
#define SC_PICO_SCSI_LINE_CD (1u << 18)
#define SC_PICO_SCSI_LINE_REQ (1u << 19)
#define SC_PICO_SCSI_LINE_BSY (1u << 20)
#define SC_PICO_SCSI_LINE_SEL (1u << 21)
#define SC_PICO_SCSI_LINE_IO (1u << 22)
#define SC_PICO_SCSI_LINE_ACK (1u << 26)
#define SC_PICO_SCSI_LINE_MSG (1u << 28)
#define SC_PICO_SCSI_LINE_ATN (1u << 29)
#define SC_PICO_SCSI_LINE_RST (1u << 30)

typedef struct sc_pico_scsi_bus_ops {
  void* context;
  uint32_t (*read_asserted_lines)(void* context);
  void (*drive_data)(void* context, uint32_t asserted_data_and_parity_lines);
  void (*release_data)(void* context);
  void (*drive_control)(void* context, uint32_t asserted_control_lines);
  uint32_t (*now_us)(void* context);
  void (*delay_ns)(void* context, uint32_t delay_ns);
  void (*idle_that_never_touches_the_bus)(void* context);
} sc_pico_scsi_bus_ops;

typedef enum {
  SC_PICO_SCSI_DATA_NONE = 0,
  SC_PICO_SCSI_DATA_IN = 1,
  SC_PICO_SCSI_DATA_OUT = 2
} sc_pico_scsi_direction;

typedef enum {
  SC_PICO_SCSI_OK = 0,
  SC_PICO_SCSI_NO_SELECT = 1,
  SC_PICO_SCSI_TIMEOUT = 2,
  SC_PICO_SCSI_PARITY = 3,
  SC_PICO_SCSI_OVERRUN = 4,
  SC_PICO_SCSI_PHASE = 5,
  SC_PICO_SCSI_BAD_REQUEST = 6
} sc_pico_scsi_outcome;

typedef enum {
  SC_PICO_SCSI_BUS_WAS_FREE = 0,
  SC_PICO_SCSI_BUS_DRAINED = 1,
  SC_PICO_SCSI_BUS_WAITS_FOR_DATA_FROM_US = 2,
  SC_PICO_SCSI_BUS_STAYS_BUSY = 3
} sc_pico_scsi_bus_check;

typedef struct sc_pico_scsi_drain {
  sc_pico_scsi_bus_check check;
  uint8_t status;
  uint8_t phases_seen;
  uint8_t first_bytes[SC_PICO_SCSI_DRAIN_KEPT_BYTES];
  uint32_t bytes;
  uint32_t asserted_lines_at_the_end;
} sc_pico_scsi_drain;

typedef struct sc_pico_scsi_command {
  uint8_t target_id;
  uint8_t cdb_length;
  uint8_t cdb[SC_PICO_SCSI_CDB_MAX_BYTES];
  sc_pico_scsi_direction direction;
  uint8_t* data_in;
  const uint8_t* data_out;
  uint32_t data_length;
  bool check_parity;
  bool autosense;
  uint32_t timeout_ms;
  /* Added for the bridge: see UPSTREAM.md. */
  uint32_t* data_in_progress_or_null;
} sc_pico_scsi_command;

typedef struct sc_pico_scsi_result {
  sc_pico_scsi_outcome outcome;
  uint8_t status;
  uint8_t last_message;
  uint8_t sense_length;
  uint8_t sense[SC_PICO_SCSI_AUTOSENSE_BYTES];
  uint32_t transferred_bytes;
  uint32_t elapsed_us;
  uint32_t asserted_lines_at_the_end;
  sc_pico_scsi_drain drain_before_selection;
} sc_pico_scsi_result;

void sc_pico_scsi_init(const sc_pico_scsi_bus_ops* bus_ops);

bool sc_pico_scsi_is_bus_idle(void);

sc_pico_scsi_result sc_pico_scsi_run(const sc_pico_scsi_command* command);

sc_pico_scsi_drain sc_pico_scsi_drain_an_orphaned_transfer(void);

const sc_pico_scsi_bus_ops* sc_pico_scsi_bus_open(void (*idle)(void* context));

#endif
