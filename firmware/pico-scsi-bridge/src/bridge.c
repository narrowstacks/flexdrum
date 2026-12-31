/* SPDX-License-Identifier: GPL-2.0-or-later */
#include "bridge.h"

#include <string.h>

/* Data goes to the computer while the scanner still sends it. A piece is a whole number of
 * packets with its chunk header, so only the last one is short. */
#define PIECE_MAX_DATA_BYTES (64u * BRIDGE_PACKET_BYTES - sizeof(bridge_chunk))
#define PIECE_MIN_DATA_BYTES (8u * BRIDGE_PACKET_BYTES - sizeof(bridge_chunk))

static uint8_t* data_of(bridge* b) { return b->buffer + sizeof(bridge_chunk); }

static void expect_header(bridge* b) {
  b->state = BRIDGE_HEADER;
  b->received = 0;
}

void bridge_init(bridge* b, const char* version,
                 void (*start_command)(struct bridge* bridge)) {
  memset(b, 0, sizeof *b);
  b->version = version;
  b->start_command = start_command;
  expect_header(b);
}

void bridge_run_command(bridge* b) {
  b->result = sc_pico_scsi_run(&b->command);
  __atomic_store_n(&b->is_done, 1u, __ATOMIC_RELEASE);
}

static bool is_done(const bridge* b) {
  return __atomic_load_n(&b->is_done, __ATOMIC_ACQUIRE) != 0;
}

static bridge_chunk make_chunk(const bridge* b, uint8_t kind, size_t length) {
  return (bridge_chunk){
    .kind = kind, .length = (uint16_t)length, .tag = b->request.tag};
}

static void answer_status(bridge* b, const sc_pico_scsi_result* result,
                          uint8_t outcome) {
  bridge_status* status = &b->answer.status;
  memset(status, 0, sizeof *status);
  status->chunk = make_chunk(b, BRIDGE_CHUNK_STATUS,
                             sizeof *status - sizeof status->chunk);
  status->outcome = outcome;
  status->scsi_status = result->status;
  status->last_message = result->last_message;
  status->sense_length = result->sense_length;
  status->transferred_bytes = result->transferred_bytes;
  status->elapsed_us = result->elapsed_us;
  status->lines_at_end = result->asserted_lines_at_the_end;
  status->drain_check = (uint8_t)result->drain_before_selection.check;
  status->drain_status = result->drain_before_selection.status;
  status->drain_phases = result->drain_before_selection.phases_seen;
  memcpy(status->sense, result->sense, sizeof status->sense);
  b->state = BRIDGE_ANSWERING;
}

static void refuse(bridge* b, uint8_t outcome, bool breaks) {
  static const sc_pico_scsi_result nothing_ran = {
    .status = SC_PICO_SCSI_NO_BYTE, .last_message = SC_PICO_SCSI_NO_BYTE};
  b->breaks_after_answer = breaks;
  answer_status(b, &nothing_ran, outcome);
}

static void answer_info(bridge* b) {
  bridge_info* info = &b->answer.info;
  memset(info, 0, sizeof *info);
  info->chunk =
    make_chunk(b, BRIDGE_CHUNK_INFO, sizeof *info - sizeof info->chunk);
  info->protocol = BRIDGE_PROTOCOL;
  info->max_data_bytes = BRIDGE_MAX_DATA_BYTES;
  info->max_timeout_ms = SC_PICO_SCSI_MAX_TIMEOUT_MS;
  strncpy(info->version, b->version, sizeof info->version - 1);
  b->state = BRIDGE_ANSWERING;
}

static void run(bridge* b) {
  const bridge_request* request = &b->request;
  sc_pico_scsi_command* command = &b->command;
  memset(command, 0, sizeof *command);
  command->target_id = request->target_id;
  command->cdb_length = request->cdb_length;
  memcpy(command->cdb, request->cdb, sizeof command->cdb);
  command->direction = (sc_pico_scsi_direction)request->direction;
  if(request->direction == SC_PICO_SCSI_DATA_IN) {
    command->data_in = data_of(b);
    command->data_in_progress_or_null = &b->data_in_progress;
  }
  if(request->direction == SC_PICO_SCSI_DATA_OUT)
    command->data_out = data_of(b);
  command->data_length = request->data_length;
  command->check_parity = (request->flags & BRIDGE_FLAG_CHECK_PARITY) != 0;
  command->autosense = true;
  command->timeout_ms = request->timeout_ms;
  b->sent = 0;
  b->data_in_progress = 0;
  b->is_done = 0;
  b->state = BRIDGE_RUNNING;
  b->start_command(b);
}

static bool is_request_sane(const bridge_request* request) {
  if(request->cdb_length == 0 ||
     request->cdb_length > SC_PICO_SCSI_CDB_MAX_BYTES ||
     request->target_id >= SC_PICO_SCSI_OWN_ID ||
     request->timeout_ms > SC_PICO_SCSI_MAX_TIMEOUT_MS ||
     request->data_length > BRIDGE_MAX_DATA_BYTES ||
     request->direction > SC_PICO_SCSI_DATA_OUT)
    return false;
  bool has_data = request->data_length > 0;
  return has_data == (request->direction != SC_PICO_SCSI_DATA_NONE);
}

static void take_header(bridge* b) {
  const bridge_request* request = &b->request;
  b->breaks_after_answer = false;
  bool is_ours = request->magic == BRIDGE_MAGIC;
  if(is_ours && request->op == BRIDGE_OP_INFO) {
    answer_info(b);
    return;
  }
  if(is_ours == false || request->op != BRIDGE_OP_COMMAND) {
    refuse(b, BRIDGE_OUTCOME_BAD_HEADER, true);
    return;
  }
  if(is_request_sane(request) == false) {
    /* Data may follow, and its length can't be trusted. */
    bool may_have_data = request->direction != SC_PICO_SCSI_DATA_IN &&
                         request->data_length > 0;
    refuse(b, SC_PICO_SCSI_BAD_REQUEST, may_have_data);
    return;
  }
  b->received = 0;
  if(request->direction == SC_PICO_SCSI_DATA_OUT)
    b->state = BRIDGE_DATA_OUT;
  else
    run(b);
}

bool bridge_wants_input(const bridge* b) {
  /* Bytes for a broken bridge are thrown away, so that the computer's write ends. */
  return b->state == BRIDGE_HEADER ||
         b->state == BRIDGE_DATA_OUT ||
         b->state == BRIDGE_BROKEN;
}

static uint32_t take_up_to(bridge* b, uint8_t* into, uint32_t wanted,
                           const uint8_t* bytes, uint32_t length) {
  uint32_t taken = wanted - b->received;
  if(taken > length) taken = length;
  memcpy(into + b->received, bytes, taken);
  b->received += taken;
  return taken;
}

void bridge_take_input(bridge* b, const uint8_t* bytes, uint32_t length) {
  while(length > 0) {
    uint32_t taken = length;
    if(b->state == BRIDGE_HEADER) {
      taken = take_up_to(b, (uint8_t*)&b->request, sizeof b->request, bytes,
                         length);
      if(b->received == sizeof b->request) take_header(b);
    } else if(b->state == BRIDGE_DATA_OUT) {
      taken = take_up_to(b, data_of(b), b->request.data_length, bytes, length);
      if(b->received == b->request.data_length) run(b);
    } else if(b->state == BRIDGE_ANSWERING) {
      /* More bytes than the request has: the next header can't be found. */
      b->breaks_after_answer = true;
    } else if(b->state == BRIDGE_RUNNING) {
      b->breaks_after_answer = true;
    }
    bytes += taken;
    length -= taken;
  }
}

static uint32_t next_data_piece(bridge* b, bool is_command_done,
                                const uint8_t** piece) {
  uint32_t have =
    is_command_done ? b->result.transferred_bytes
                    : __atomic_load_n(&b->data_in_progress, __ATOMIC_ACQUIRE);
  if(b->request.direction != SC_PICO_SCSI_DATA_IN) have = 0;
  if(have <= b->sent) return 0;
  uint32_t length = have - b->sent;
  if(length > PIECE_MAX_DATA_BYTES) {
    length = PIECE_MAX_DATA_BYTES;
  } else if(is_command_done == false) {
    if(length < PIECE_MIN_DATA_BYTES) return 0;
    uint32_t with_header = length + (uint32_t)sizeof(bridge_chunk);
    length -= with_header % BRIDGE_PACKET_BYTES;
  }
  /* The chunk header overwrites data that has already gone. */
  uint8_t* start = data_of(b) + b->sent - sizeof(bridge_chunk);
  bridge_chunk chunk = make_chunk(b, BRIDGE_CHUNK_DATA, length);
  memcpy(start, &chunk, sizeof chunk);
  b->sending = length;
  *piece = start;
  return (uint32_t)sizeof chunk + length;
}

uint32_t bridge_next_piece(bridge* b, const uint8_t** piece) {
  if(b->state == BRIDGE_ABANDONED && is_done(b)) expect_header(b);
  if(b->is_piece_out) return 0;
  uint32_t length = 0;
  if(b->state == BRIDGE_RUNNING) {
    bool is_command_done = is_done(b);
    length = next_data_piece(b, is_command_done, piece);
    if(length == 0 && is_command_done)
      answer_status(b, &b->result, (uint8_t)b->result.outcome);
  }
  if(b->state == BRIDGE_ANSWERING) {
    b->sending = 0;
    *piece = (const uint8_t*)&b->answer;
    length = (uint32_t)(sizeof(bridge_chunk) + b->answer.status.chunk.length);
  }
  b->is_piece_out = length > 0;
  return length;
}

void bridge_piece_sent(bridge* b) {
  if(b->is_piece_out == false) return;
  b->is_piece_out = false;
  if(b->is_stale_piece_out) {
    b->is_stale_piece_out = false;
    return;
  }
  b->sent += b->sending;
  if(b->state != BRIDGE_ANSWERING) return;
  if(b->breaks_after_answer)
    b->state = BRIDGE_BROKEN;
  else
    expect_header(b);
}

void bridge_reset(bridge* b) {
  b->is_stale_piece_out = b->is_piece_out;
  bool is_running = (b->state == BRIDGE_RUNNING || b->state == BRIDGE_ABANDONED) &&
                    is_done(b) == false;
  if(is_running)
    b->state = BRIDGE_ABANDONED;
  else
    expect_header(b);
}

void bridge_disconnected(bridge* b) {
  bridge_reset(b);
  b->is_piece_out = false;
  b->is_stale_piece_out = false;
}
