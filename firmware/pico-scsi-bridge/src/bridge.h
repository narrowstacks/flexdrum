/* SPDX-License-Identifier: GPL-2.0-or-later */
/* The bridge's own logic: it turns the bytes that the computer sends into SCSI commands, and
 * the answers into bytes. It knows nothing about USB or the Pico, so it also builds on a
 * computer for the tests. PROTOCOL.md describes the bytes. */
#ifndef BRIDGE_H
#define BRIDGE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "sc_pico_scsi.h"

#define BRIDGE_PROTOCOL 1u
#define BRIDGE_MAGIC 0x31425346u /* "FSB1" */
#define BRIDGE_MAX_DATA_BYTES (128u * 1024u)
#define BRIDGE_PACKET_BYTES 64u
#define BRIDGE_VERSION_BYTES 24u

enum { BRIDGE_OP_COMMAND = 1, BRIDGE_OP_INFO = 2 };
enum { BRIDGE_FLAG_CHECK_PARITY = 1 };
enum { BRIDGE_CHUNK_DATA = 1, BRIDGE_CHUNK_STATUS = 2, BRIDGE_CHUNK_INFO = 3 };
/* Outcomes 0 to 6 are sc_pico_scsi_outcome. */
enum { BRIDGE_OUTCOME_BAD_HEADER = 0x80 };

/* Everything on the wire is little-endian, as the RP2350 is. */
typedef struct bridge_request {
  uint32_t magic;
  uint32_t tag;
  uint32_t data_length;
  uint32_t timeout_ms;
  uint8_t op;
  uint8_t target_id;
  uint8_t direction;
  uint8_t cdb_length;
  uint8_t flags;
  uint8_t reserved[3];
  uint8_t cdb[SC_PICO_SCSI_CDB_MAX_BYTES];
} bridge_request;
_Static_assert(sizeof(bridge_request) == 40, "the request header's size");

typedef struct bridge_chunk {
  uint8_t kind;
  uint8_t reserved;
  uint16_t length;
  uint32_t tag;
} bridge_chunk;
_Static_assert(sizeof(bridge_chunk) == 8, "the chunk header's size");

typedef struct bridge_status {
  bridge_chunk chunk;
  uint8_t outcome;
  uint8_t scsi_status;
  uint8_t last_message;
  uint8_t sense_length;
  uint32_t transferred_bytes;
  uint32_t elapsed_us;
  uint32_t lines_at_end;
  uint8_t drain_check;
  uint8_t drain_status;
  uint8_t drain_phases;
  uint8_t reserved;
  uint8_t sense[SC_PICO_SCSI_AUTOSENSE_BYTES];
} bridge_status;
_Static_assert(sizeof(bridge_status) < BRIDGE_PACKET_BYTES,
               "a status is one short packet, which ends the computer's read");

typedef struct bridge_info {
  bridge_chunk chunk;
  uint32_t protocol;
  uint32_t max_data_bytes;
  uint32_t max_timeout_ms;
  char version[BRIDGE_VERSION_BYTES];
} bridge_info;
_Static_assert(sizeof(bridge_info) < BRIDGE_PACKET_BYTES, "one short packet");

typedef enum {
  BRIDGE_HEADER,
  BRIDGE_DATA_OUT,
  BRIDGE_RUNNING,
  BRIDGE_ANSWERING,
  BRIDGE_ABANDONED, /* reset while a command ran: waits for the bus */
  BRIDGE_BROKEN     /* lost its place in the bytes: waits for a reset */
} bridge_state;

typedef struct bridge {
  bridge_state state;
  bridge_request request;
  uint32_t received;
  uint32_t sent;
  uint32_t sending; /* data bytes in the piece that is on its way */
  bool is_piece_out;
  bool is_stale_piece_out;
  bool breaks_after_answer;
  union {
    bridge_status status;
    bridge_info info;
  } answer;

  /* Shared with the core that drives the bus. */
  sc_pico_scsi_command command;
  sc_pico_scsi_result result;
  uint32_t data_in_progress;
  uint32_t is_done;

  void (*start_command)(struct bridge* bridge);
  const char* version;
  /* The room before the data takes a chunk header. */
  _Alignas(8) uint8_t buffer[sizeof(bridge_chunk) + BRIDGE_MAX_DATA_BYTES];
} bridge;

/* `start_command` must get bridge_run_command called on the other core. */
void bridge_init(bridge* bridge, const char* version,
                 void (*start_command)(struct bridge* bridge));

/* On the core that drives the bus: runs the command and says when it is done. */
void bridge_run_command(bridge* bridge);

/* The rest runs on the USB core. */
bool bridge_wants_input(const bridge* bridge);
void bridge_take_input(bridge* bridge, const uint8_t* bytes, uint32_t length);

/* The next piece to send, or 0 bytes. It stays valid until bridge_piece_sent. */
uint32_t bridge_next_piece(bridge* bridge, const uint8_t** piece);
void bridge_piece_sent(bridge* bridge);

/* Forgets the request that is under way. A SCSI command that runs is not stopped: the bridge
 * waits for its end before it takes the next request, and drops its answer. */
void bridge_reset(bridge* bridge);
/* The same after a USB bus reset, where a piece on its way is gone too. */
void bridge_disconnected(bridge* bridge);

#endif
