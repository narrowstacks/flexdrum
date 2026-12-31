/* SPDX-License-Identifier: GPL-2.0-or-later */
#include "sc_pico_scsi.h"

#include <stddef.h>
#include <string.h>

#if defined(PICO_ON_DEVICE) && PICO_ON_DEVICE == 1
#include "pico/platform/sections.h"
#include "sc_pico_scsi_gpio.h"
#define RUN_FROM_RAM(function_name) __not_in_flash_func(function_name)
#define RUN_FROM_RAM_NEVER_INLINED(function_name) \
  __no_inline_not_in_flash_func(function_name)
#define read_asserted_lines() sc_pico_scsi_gpio_read_asserted_lines()
#define drive_control(lines) sc_pico_scsi_gpio_drive_control(lines)
#define delay_ns(delay) sc_pico_scsi_gpio_wait_ns(delay)
#else
#define RUN_FROM_RAM(function_name) function_name
#define RUN_FROM_RAM_NEVER_INLINED(function_name) function_name
#define read_asserted_lines() bus_ops->read_asserted_lines(bus_ops->context)
#define drive_control(lines) bus_ops->drive_control(bus_ops->context, lines)
#define delay_ns(delay) bus_ops->delay_ns(bus_ops->context, delay)
#endif

#define BUS_SETTLE_DELAY_NS 400u
#define BUS_CLEAR_DELAY_NS 800u
#define DESKEW_DELAY_NS 45u
#define REQUEST_GLITCH_FILTER_NS 60u
#define DATA_SETUP_BEFORE_ACK_WITH_MARGIN_NS 500u
#define IDS_SETUP_BEFORE_SEL_WITH_MARGIN_NS 500u
#define QUIET_AFTER_THE_LAST_COMMAND_BEFORE_SELECTING_US 100u
#define SELECTION_TIMEOUT_US 250000u
#define SELECTION_ABORT_TIME_US 200u

#define RECOVERY_LIMIT_US 10000000u
#define LONGEST_DATA_IN_SANCHO_ASKS UINT16_MAX
#define DRAIN_ROOM_FOR_STATUS_AND_MESSAGES 16u
#define IDLE_INTERVAL_US 1000u
#define NS_PER_US 1000u
#define READS_PER_CLOCK_CHECK 16u
#define READS_BEFORE_THE_SLOW_WAIT 64u
#define AUTOSENSE_TIMEOUT_MS 3000u
#define EXTENDED_MESSAGE_BYTES_WHEN_LENGTH_IS_ZERO 256u

_Static_assert(SC_PICO_SCSI_MAX_TIMEOUT_MS <= UINT32_MAX / 1000u,
               "the longest timeout fits the 32-bit microsecond clock");
_Static_assert(SC_PICO_SCSI_DEFAULT_TIMEOUT_MS <= SC_PICO_SCSI_MAX_TIMEOUT_MS,
               "the default timeout fits the 32-bit microsecond clock");
_Static_assert(SC_PICO_SCSI_LINE_DATA == 0xffu, "DB0-DB7 are the low byte");
_Static_assert(SC_PICO_SCSI_AUTOSENSE_BYTES <= 0xffu,
               "the autosense length fits its byte");

#define PHASE_WEIGHT_MSG 4u
#define PHASE_WEIGHT_CD 2u
#define PHASE_WEIGHT_IO 1u

#define REQUEST_SENSE 0x03
#define SET_WINDOW 0x24
#define WRITE_BUFFER 0x3b
#define TEN_BYTE_CDB_LENGTH 10
#define DATA_OUT_COUNT_BE24_FIRST_BYTE 6
#define REQUEST_SENSE_CDB_LENGTH 6
#define REQUEST_SENSE_ALLOCATION_BYTE 4

#define STATUS_CODE_MASK 0x3e
#define STATUS_GOOD 0x00
#define STATUS_CHECK_CONDITION 0x02

#define MESSAGE_COMMAND_COMPLETE 0x00
#define MESSAGE_EXTENDED 0x01
#define MESSAGE_SAVE_DATA_POINTER 0x02
#define MESSAGE_RESTORE_POINTERS 0x03
#define MESSAGE_NO_OPERATION 0x08
#define MESSAGE_TWO_BYTE_FIRST 0x20
#define MESSAGE_TWO_BYTE_LAST 0x2f

typedef enum {
  PHASE_DATA_OUT = 0,
  PHASE_DATA_IN = 1,
  PHASE_COMMAND = 2,
  PHASE_STATUS = 3,
  PHASE_RESERVED_OUT = 4,
  PHASE_RESERVED_IN = 5,
  PHASE_MESSAGE_OUT = 6,
  PHASE_MESSAGE_IN = 7
} bus_phase;

_Static_assert(PHASE_MESSAGE_IN ==
                 PHASE_WEIGHT_MSG + PHASE_WEIGHT_CD + PHASE_WEIGHT_IO,
               "bus_phase numbers every phase get_phase makes");

typedef enum {
  MESSAGE_KIND_COMMAND_COMPLETE,
  MESSAGE_KIND_EXTENDED,
  MESSAGE_KIND_TWO_BYTE,
  MESSAGE_KIND_SAVE_DATA_POINTER,
  MESSAGE_KIND_RESTORE_POINTERS,
  MESSAGE_KIND_IGNORED
} message_kind;

typedef enum { WAIT_REQUEST, WAIT_BUS_FREE, WAIT_EXPIRED } wait_outcome;

typedef struct command_progress {
  const sc_pico_scsi_command* command;
  sc_pico_scsi_drain* drain;
  sc_pico_scsi_result result;
  uint32_t deadline_start_us;
  uint32_t deadline_length_us;
  uint32_t last_idle_call_us;
  uint32_t next_cdb_index;
  uint32_t next_data_index;
  uint32_t data_out_end_after_zero_padding;
  uint32_t saved_data_index;
  uint32_t message_bytes_to_skip;
  bool is_extended_length_next;
  bool has_status;
  bool has_command_complete;
  bool has_parity_error;
  bool has_overrun;
  bool has_protocol_error;
  bool is_recovering;
} command_progress;

static const sc_pico_scsi_bus_ops* bus_ops = NULL;
static bool has_a_command_ended = false;
static uint32_t last_command_ended_us = 0;

static inline void drive_data(uint32_t data_lines) {
  bus_ops->drive_data(bus_ops->context, data_lines);
}

static inline void release_data(void) {
  bus_ops->release_data(bus_ops->context);
}

static inline uint32_t now_us(void) {
  return bus_ops->now_us(bus_ops->context);
}

static inline uint32_t read_again_after_the_glitch_filter_if_requested(
  uint32_t seen) {
  if((seen & SC_PICO_SCSI_LINE_REQ) == 0) return seen;
  delay_ns(REQUEST_GLITCH_FILTER_NS);
  return read_asserted_lines();
}

static inline uint32_t parity_fold_of(uint32_t bits) {
  bits &= SC_PICO_SCSI_LINE_DATA | SC_PICO_SCSI_LINE_PARITY;
  bits ^= bits >> 8;
  bits ^= bits >> 4;
  bits ^= bits >> 2;
  return bits ^ (bits >> 1);
}

static inline uint32_t with_odd_parity(uint8_t byte) {
  if((parity_fold_of(byte) & 1u) != 0) return byte;
  return byte | SC_PICO_SCSI_LINE_PARITY;
}

static inline bool is_parity_good(uint32_t lines) {
  return (parity_fold_of(lines) & 1u) != 0;
}

static inline uint8_t data_byte_of(uint32_t lines) {
  return (uint8_t)(lines & SC_PICO_SCSI_LINE_DATA);
}

static inline bus_phase get_phase(uint32_t lines) {
  uint32_t number = 0;
  if((lines & SC_PICO_SCSI_LINE_MSG) != 0) number += PHASE_WEIGHT_MSG;
  if((lines & SC_PICO_SCSI_LINE_CD) != 0) number += PHASE_WEIGHT_CD;
  if((lines & SC_PICO_SCSI_LINE_IO) != 0) number += PHASE_WEIGHT_IO;
  return (bus_phase)number;
}

static void start_deadline(command_progress* progress, uint32_t length_us) {
  progress->deadline_start_us = now_us();
  progress->deadline_length_us = length_us;
  progress->last_idle_call_us = progress->deadline_start_us;
}

static bool RUN_FROM_RAM(has_deadline_passed_calling_idle_when_due)(
  command_progress* progress) {
  uint32_t now = now_us();
  if(bus_ops->idle_that_never_touches_the_bus != NULL &&
     now - progress->last_idle_call_us >= IDLE_INTERVAL_US) {
    progress->last_idle_call_us = now;
    bus_ops->idle_that_never_touches_the_bus(bus_ops->context);
  }
  return now - progress->deadline_start_us >= progress->deadline_length_us;
}

static bool RUN_FROM_RAM(is_bus_free)(void) {
  const uint32_t busy_lines = SC_PICO_SCSI_LINE_BSY | SC_PICO_SCSI_LINE_SEL;
  if((read_asserted_lines() & busy_lines) != 0) return false;
  delay_ns(BUS_SETTLE_DELAY_NS);
  return (read_asserted_lines() & busy_lines) == 0;
}

static bool wait_for_bus_free(command_progress* progress) {
  for(;;) {
    if(is_bus_free()) {
      delay_ns(BUS_CLEAR_DELAY_NS);
      return true;
    }
    if(has_deadline_passed_calling_idle_when_due(progress)) return false;
  }
}

static wait_outcome RUN_FROM_RAM(wait_for_request)(command_progress* progress,
                                                   uint32_t* request_lines) {
  for(;;) {
    for(uint32_t read = 0; read < READS_PER_CLOCK_CHECK; read++) {
      uint32_t seen =
        read_again_after_the_glitch_filter_if_requested(read_asserted_lines());
      if((seen & SC_PICO_SCSI_LINE_REQ) != 0) {
        *request_lines = seen;
        return WAIT_REQUEST;
      }
      if((seen & SC_PICO_SCSI_LINE_BSY) == 0 && is_bus_free())
        return WAIT_BUS_FREE;
    }
    if(has_deadline_passed_calling_idle_when_due(progress)) return WAIT_EXPIRED;
  }
}

static bool RUN_FROM_RAM(wait_for_request_release)(command_progress* progress) {
  for(;;) {
    for(uint32_t read = 0; read < READS_PER_CLOCK_CHECK; read++) {
      if((read_asserted_lines() & SC_PICO_SCSI_LINE_REQ) == 0) return true;
    }
    if(has_deadline_passed_calling_idle_when_due(progress)) return false;
  }
}

static bool RUN_FROM_RAM(receive_byte)(command_progress* progress,
                                       uint32_t request_lines) {
  sc_pico_scsi_drain* drain = progress->drain;
  if(drain != NULL && drain->bytes < SC_PICO_SCSI_DRAIN_KEPT_BYTES)
    drain->first_bytes[drain->bytes] = data_byte_of(request_lines);
  if(drain != NULL) drain->bytes++;
  if(progress->command->check_parity &&
     is_parity_good(request_lines) == false) {
    progress->has_parity_error = true;
  }
  drive_control(SC_PICO_SCSI_LINE_ACK);
  bool is_taken = wait_for_request_release(progress);
  drive_control(0);
  return is_taken;
}

static bool RUN_FROM_RAM(send_byte)(command_progress* progress, uint8_t byte) {
  drive_data(with_odd_parity(byte));
  delay_ns(DATA_SETUP_BEFORE_ACK_WITH_MARGIN_NS);
  drive_control(SC_PICO_SCSI_LINE_ACK);
  bool is_taken = wait_for_request_release(progress);
  release_data();
  drive_control(0);
  return is_taken;
}

static void RUN_FROM_RAM(note_protocol_error)(command_progress* progress) {
  if(progress->is_recovering == false) progress->has_protocol_error = true;
}

/* Added for the bridge: see UPSTREAM.md. */
#define PROGRESS_STEP_BYTES 64u
static inline void tell_data_in_progress(const sc_pico_scsi_command* command,
                                         uint32_t bytes) {
  if(command->data_in_progress_or_null != NULL)
    __atomic_store_n(command->data_in_progress_or_null, bytes,
                     __ATOMIC_RELEASE);
}

static bool RUN_FROM_RAM(move_data_in_bytes)(command_progress* progress,
                                             uint32_t lines) {
  const sc_pico_scsi_command* command = progress->command;
  bool is_wanted = command->direction == SC_PICO_SCSI_DATA_IN &&
                   progress->next_data_index < command->data_length &&
                   progress->is_recovering == false;
  if(is_wanted == false) {
    if(progress->is_recovering == false) progress->has_overrun = true;
    return receive_byte(progress, lines);
  }

  uint8_t* data_in = command->data_in;
  const uint32_t end = command->data_length;
  uint32_t next = progress->next_data_index;
  uint32_t parity_folds_negated = 0;
  bool is_request_released = true;
  bool is_next_ready = true;
  while(is_next_ready) {
    drive_control(SC_PICO_SCSI_LINE_ACK);
    data_in[next] = data_byte_of(lines);
    parity_folds_negated |= ~parity_fold_of(lines);
    is_request_released = false;
    for(uint32_t look = 0;
        is_request_released == false && look < READS_BEFORE_THE_SLOW_WAIT;
        look++)
      is_request_released =
        (read_asserted_lines() & SC_PICO_SCSI_LINE_REQ) == 0;
    if(is_request_released == false)
      is_request_released = wait_for_request_release(progress);
    drive_control(0);
    if(is_request_released == false) break;
    next++;
    if(next % PROGRESS_STEP_BYTES == 0) tell_data_in_progress(command, next);
    bool is_requested = false;
    for(uint32_t look = 0; next < end &&
                           is_requested == false &&
                           look < READS_BEFORE_THE_SLOW_WAIT;
        look++) {
      lines =
        read_again_after_the_glitch_filter_if_requested(read_asserted_lines());
      is_requested = (lines & SC_PICO_SCSI_LINE_REQ) != 0;
    }
    is_next_ready = is_requested && get_phase(lines) == PHASE_DATA_IN;
  }
  progress->next_data_index = next;
  tell_data_in_progress(command, next);
  if(command->check_parity && (parity_folds_negated & 1u) != 0)
    progress->has_parity_error = true;
  return is_request_released;
}

static bool RUN_FROM_RAM(move_data_out_byte)(command_progress* progress) {
  const sc_pico_scsi_command* command = progress->command;
  bool is_wanted =
    command->direction == SC_PICO_SCSI_DATA_OUT &&
    progress->next_data_index < progress->data_out_end_after_zero_padding &&
    progress->is_recovering == false;
  uint8_t byte = 0;
  if(is_wanted && progress->next_data_index < command->data_length)
    byte = command->data_out[progress->next_data_index];
  else if(is_wanted == false && progress->is_recovering == false) {
    progress->has_overrun = true;
  }
  bool is_taken = send_byte(progress, byte);
  if(is_taken && is_wanted) progress->next_data_index++;
  return is_taken;
}

static bool RUN_FROM_RAM(move_command_byte)(command_progress* progress) {
  const sc_pico_scsi_command* command = progress->command;
  bool is_wanted = progress->next_cdb_index < command->cdb_length &&
                   progress->is_recovering == false;
  uint8_t byte = 0;
  if(is_wanted)
    byte = command->cdb[progress->next_cdb_index];
  else
    note_protocol_error(progress);
  bool is_taken = send_byte(progress, byte);
  if(is_taken && is_wanted) progress->next_cdb_index++;
  return is_taken;
}

static message_kind RUN_FROM_RAM(classify_message)(uint8_t message) {
  if(message == MESSAGE_COMMAND_COMPLETE) return MESSAGE_KIND_COMMAND_COMPLETE;
  if(message == MESSAGE_EXTENDED) return MESSAGE_KIND_EXTENDED;
  if(message == MESSAGE_SAVE_DATA_POINTER)
    return MESSAGE_KIND_SAVE_DATA_POINTER;
  if(message == MESSAGE_RESTORE_POINTERS) return MESSAGE_KIND_RESTORE_POINTERS;
  if(message >= MESSAGE_TWO_BYTE_FIRST && message <= MESSAGE_TWO_BYTE_LAST)
    return MESSAGE_KIND_TWO_BYTE;
  return MESSAGE_KIND_IGNORED;
}

static void RUN_FROM_RAM(handle_message)(command_progress* progress,
                                         uint8_t message) {
  if(progress->is_extended_length_next) {
    progress->is_extended_length_next = false;
    progress->message_bytes_to_skip = message;
    if(message == 0) {
      progress->message_bytes_to_skip =
        EXTENDED_MESSAGE_BYTES_WHEN_LENGTH_IS_ZERO;
    }
    return;
  }
  if(progress->message_bytes_to_skip > 0) {
    progress->message_bytes_to_skip--;
    return;
  }
  switch(classify_message(message)) {
    case MESSAGE_KIND_COMMAND_COMPLETE:
      progress->has_command_complete = true;
      break;
    case MESSAGE_KIND_EXTENDED:
      progress->is_extended_length_next = true;
      break;
    case MESSAGE_KIND_TWO_BYTE:
      progress->message_bytes_to_skip = 1;
      break;
    case MESSAGE_KIND_SAVE_DATA_POINTER:
      if(progress->is_recovering == false)
        progress->saved_data_index = progress->next_data_index;
      break;
    case MESSAGE_KIND_RESTORE_POINTERS:
      if(progress->is_recovering == false) {
        if(progress->command->data_in_progress_or_null != NULL &&
           progress->saved_data_index != progress->next_data_index)
          note_protocol_error(progress);
        progress->next_data_index = progress->saved_data_index;
        progress->next_cdb_index = 0;
      }
      break;
    case MESSAGE_KIND_IGNORED:
      break;
  }
}

static bool RUN_FROM_RAM(move_byte)(command_progress* progress,
                                    uint32_t lines) {
  bus_phase phase = get_phase(lines);
  if(phase != PHASE_MESSAGE_IN) {
    progress->is_extended_length_next = false;
    progress->message_bytes_to_skip = 0;
  }
  switch(phase) {
    case PHASE_DATA_OUT:
      return move_data_out_byte(progress);
    case PHASE_DATA_IN:
      return move_data_in_bytes(progress, lines);
    case PHASE_COMMAND:
      return move_command_byte(progress);
    case PHASE_STATUS:
      if(progress->has_status) note_protocol_error(progress);
      progress->result.status = data_byte_of(lines);
      progress->has_status = true;
      return receive_byte(progress, lines);
    case PHASE_MESSAGE_OUT:
      note_protocol_error(progress);
      return send_byte(progress, MESSAGE_NO_OPERATION);
    case PHASE_MESSAGE_IN:
      progress->result.last_message = data_byte_of(lines);
      if(receive_byte(progress, lines) == false) return false;
      handle_message(progress, progress->result.last_message);
      return true;
    case PHASE_RESERVED_OUT:
      note_protocol_error(progress);
      return send_byte(progress, 0);
    case PHASE_RESERVED_IN:
      note_protocol_error(progress);
      return receive_byte(progress, lines);
  }
  return false;
}

static bool RUN_FROM_RAM(should_stop_after_expiry)(command_progress* progress) {
  release_data();
  drive_control(0);
  if(progress->is_recovering) return true;
  progress->is_recovering = true;
  start_deadline(progress, RECOVERY_LIMIT_US);
  return false;
}

static void RUN_FROM_RAM_NEVER_INLINED(run_phases)(command_progress* progress) {
  bool is_done = false;
  while(is_done == false) {
    uint32_t lines = 0;
    switch(wait_for_request(progress, &lines)) {
      case WAIT_REQUEST:
        if(progress->drain != NULL)
          progress->drain->phases_seen |= (uint8_t)(1u << get_phase(lines));
        if(progress->drain != NULL &&
           ((lines & SC_PICO_SCSI_LINE_IO) == 0 ||
            progress->drain->bytes >=
              LONGEST_DATA_IN_SANCHO_ASKS + DRAIN_ROOM_FOR_STATUS_AND_MESSAGES))
          is_done = true;
        else if(move_byte(progress, lines) == false) {
          is_done = should_stop_after_expiry(progress);
        }
        break;
      case WAIT_BUS_FREE:
        is_done = true;
        break;
      case WAIT_EXPIRED:
        is_done = should_stop_after_expiry(progress);
        break;
    }
  }
}

static bool select_target(uint8_t target_id) {
  uint8_t ids = (uint8_t)((1u << SC_PICO_SCSI_OWN_ID) | (1u << target_id));
  drive_data(with_odd_parity(ids));
  delay_ns(IDS_SETUP_BEFORE_SEL_WITH_MARGIN_NS);
  drive_control(SC_PICO_SCSI_LINE_SEL);

  uint32_t started_us = now_us();
  bool has_answered = false;
  while(has_answered == false && now_us() - started_us < SELECTION_TIMEOUT_US)
    has_answered = (read_asserted_lines() & SC_PICO_SCSI_LINE_BSY) != 0;
  if(has_answered) {
    delay_ns(2 * DESKEW_DELAY_NS);
    drive_control(0);
    release_data();
    return true;
  }

  release_data();
  delay_ns(SELECTION_ABORT_TIME_US * 1000u + 2 * DESKEW_DELAY_NS);
  has_answered = (read_asserted_lines() & SC_PICO_SCSI_LINE_BSY) != 0;
  drive_control(0);
  return has_answered;
}

static bool is_command_valid(const sc_pico_scsi_command* command) {
  if(bus_ops == NULL) return false;
  if(command->target_id >= SC_PICO_SCSI_OWN_ID) return false;
  if(command->cdb_length == 0) return false;
  if(command->cdb_length > SC_PICO_SCSI_CDB_MAX_BYTES) return false;
  if(command->timeout_ms > SC_PICO_SCSI_MAX_TIMEOUT_MS) return false;
  bool has_data = command->data_length > 0;
  switch(command->direction) {
    case SC_PICO_SCSI_DATA_NONE:
      return true;
    case SC_PICO_SCSI_DATA_IN:
      return has_data == false || command->data_in != NULL;
    case SC_PICO_SCSI_DATA_OUT:
      return has_data == false || command->data_out != NULL;
  }
  return false;
}

static uint32_t get_data_out_end_padded_with_zeros_to_the_cdbs_count(
  const sc_pico_scsi_command* command) {
  bool is_counted_in_bytes_6_to_8 =
    command->direction == SC_PICO_SCSI_DATA_OUT &&
    command->cdb_length == TEN_BYTE_CDB_LENGTH &&
    (command->cdb[0] == SET_WINDOW || command->cdb[0] == WRITE_BUFFER);
  if(is_counted_in_bytes_6_to_8 == false) return command->data_length;
  const uint8_t* count = command->cdb + DATA_OUT_COUNT_BE24_FIRST_BYTE;
  uint32_t counted =
    ((uint32_t)count[0] << 16) | ((uint32_t)count[1] << 8) | count[2];
  return counted > command->data_length ? counted : command->data_length;
}

static sc_pico_scsi_outcome decide_outcome(const command_progress* progress) {
  if(progress->is_recovering) return SC_PICO_SCSI_TIMEOUT;
  if(progress->has_parity_error) return SC_PICO_SCSI_PARITY;
  bool is_complete = progress->has_status && progress->has_command_complete;
  if(progress->has_protocol_error || is_complete == false)
    return SC_PICO_SCSI_PHASE;
  if(progress->has_overrun) return SC_PICO_SCSI_OVERRUN;
  return SC_PICO_SCSI_OK;
}

static void start_progress(command_progress* progress,
                           const sc_pico_scsi_command* command) {
  memset(progress, 0, sizeof *progress);
  progress->command = command;
  progress->result.status = SC_PICO_SCSI_NO_BYTE;
  progress->result.last_message = SC_PICO_SCSI_NO_BYTE;
}

static sc_pico_scsi_drain drain_an_orphaned_transfer_for(uint32_t limit_us) {
  sc_pico_scsi_drain drain;
  memset(&drain, 0, sizeof drain);
  if(is_bus_free()) return drain;
  static const sc_pico_scsi_command nothing_asked;
  command_progress progress;
  start_progress(&progress, &nothing_asked);
  progress.drain = &drain;
  progress.is_recovering = true;
  start_deadline(&progress, limit_us);
  run_phases(&progress);
  drain.status = progress.result.status;
  uint32_t lines = read_asserted_lines();
  drain.asserted_lines_at_the_end = lines;
  drain.check = SC_PICO_SCSI_BUS_STAYS_BUSY;
  if((lines & (SC_PICO_SCSI_LINE_REQ | SC_PICO_SCSI_LINE_IO)) ==
     SC_PICO_SCSI_LINE_REQ)
    drain.check = SC_PICO_SCSI_BUS_WAITS_FOR_DATA_FROM_US;
  if(is_bus_free()) drain.check = SC_PICO_SCSI_BUS_DRAINED;
  has_a_command_ended = true;
  last_command_ended_us = now_us();
  return drain;
}

static sc_pico_scsi_result run_command_without_autosense(
  const sc_pico_scsi_command* command) {
  command_progress progress;
  start_progress(&progress, command);
  if(is_command_valid(command) == false) {
    progress.result.outcome = SC_PICO_SCSI_BAD_REQUEST;
    return progress.result;
  }
  progress.data_out_end_after_zero_padding =
    get_data_out_end_padded_with_zeros_to_the_cdbs_count(command);

  uint32_t timeout_ms = command->timeout_ms;
  if(timeout_ms == 0) timeout_ms = SC_PICO_SCSI_DEFAULT_TIMEOUT_MS;
  uint32_t timeout_us = timeout_ms * 1000u;
  start_deadline(&progress, timeout_us);
  progress.result.drain_before_selection =
    drain_an_orphaned_transfer_for(timeout_us);
  uint32_t quiet_us = now_us() - last_command_ended_us;
  if(has_a_command_ended &&
     quiet_us < QUIET_AFTER_THE_LAST_COMMAND_BEFORE_SELECTING_US)
    delay_ns((QUIET_AFTER_THE_LAST_COMMAND_BEFORE_SELECTING_US - quiet_us) *
             NS_PER_US);
  if(progress.result.drain_before_selection.check > SC_PICO_SCSI_BUS_DRAINED ||
     wait_for_bus_free(&progress) == false) {
    progress.result.outcome = SC_PICO_SCSI_TIMEOUT;
    progress.result.asserted_lines_at_the_end = read_asserted_lines();
    return progress.result;
  }

  uint32_t started_us = now_us();
  if(select_target(command->target_id) == false) {
    progress.result.outcome = SC_PICO_SCSI_NO_SELECT;
    progress.result.elapsed_us = now_us() - started_us;
    return progress.result;
  }
  start_deadline(&progress, timeout_us);
  run_phases(&progress);
  progress.result.asserted_lines_at_the_end = read_asserted_lines();
  progress.result.transferred_bytes =
    progress.next_data_index < command->data_length ? progress.next_data_index
                                                    : command->data_length;
  progress.result.elapsed_us = now_us() - started_us;
  progress.result.outcome = decide_outcome(&progress);
  has_a_command_ended = true;
  last_command_ended_us = now_us();
  return progress.result;
}

static void fetch_autosense(const sc_pico_scsi_command* failed,
                            sc_pico_scsi_result* result) {
  sc_pico_scsi_command request_sense;
  memset(&request_sense, 0, sizeof request_sense);
  request_sense.target_id = failed->target_id;
  request_sense.cdb_length = REQUEST_SENSE_CDB_LENGTH;
  request_sense.cdb[0] = REQUEST_SENSE;
  request_sense.cdb[REQUEST_SENSE_ALLOCATION_BYTE] =
    SC_PICO_SCSI_AUTOSENSE_BYTES;
  request_sense.direction = SC_PICO_SCSI_DATA_IN;
  request_sense.data_in = result->sense;
  request_sense.data_length = sizeof result->sense;
  request_sense.check_parity = failed->check_parity;
  request_sense.timeout_ms = AUTOSENSE_TIMEOUT_MS;

  sc_pico_scsi_result asked = run_command_without_autosense(&request_sense);
  bool is_good = asked.outcome == SC_PICO_SCSI_OK &&
                 (asked.status & STATUS_CODE_MASK) == STATUS_GOOD;
  if(is_good == false) {
    memset(result->sense, 0, sizeof result->sense);
    return;
  }
  uint32_t sense_bytes_at_most_asked = asked.transferred_bytes;
  result->sense_length = (uint8_t)sense_bytes_at_most_asked;
}

void sc_pico_scsi_init(const sc_pico_scsi_bus_ops* new_bus_ops) {
  bus_ops = new_bus_ops;
  has_a_command_ended = false;
  if(bus_ops == NULL) return;
  drive_control(0);
  release_data();
}

bool sc_pico_scsi_is_bus_idle(void) {
  if(bus_ops == NULL) return false;
  return is_bus_free();
}

sc_pico_scsi_drain sc_pico_scsi_drain_an_orphaned_transfer(void) {
  if(bus_ops != NULL) return drain_an_orphaned_transfer_for(RECOVERY_LIMIT_US);
  return (sc_pico_scsi_drain){.check = SC_PICO_SCSI_BUS_STAYS_BUSY};
}

sc_pico_scsi_result sc_pico_scsi_run(const sc_pico_scsi_command* command) {
  sc_pico_scsi_result result = run_command_without_autosense(command);
  bool is_check_condition =
    result.outcome != SC_PICO_SCSI_TIMEOUT &&
    result.status != SC_PICO_SCSI_NO_BYTE &&
    (result.status & STATUS_CODE_MASK) == STATUS_CHECK_CONDITION;
  if(command->autosense && is_check_condition)
    fetch_autosense(command, &result);
  return result;
}
