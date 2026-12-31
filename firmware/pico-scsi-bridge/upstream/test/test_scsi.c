/* SPDX-License-Identifier: GPL-2.0-or-later */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "sc_pico_scsi.h"
#include "test/ftest.h"

#define SIMULATED_NS_PER_READ 1000u
#define PICO_NS_PER_READ 7u
#define RINGING_NS_SHORTER_THAN_THE_FILTER 50u
#define READ10_LINE_BYTES 3996u
#define TARGET_ID 3
#define NO_TARGET (-1)
#define TARGET_SELECTION_RESPONSE_NS 3000u
#define TARGET_PHASE_SETTLE_NS 400u
#define RINGING_GAP_NS 5000u
#define RINGING_JUNK_LINES 0x1a5u
#define SCSI_DESKEW_DELAY_NS 45u
#define TWO_DESKEW_DELAYS_NS (2 * SCSI_DESKEW_DELAY_NS)
#define DATA_SETUP_BEFORE_ACK_WITH_MARGIN_NS 500u
#define IDS_SETUP_BEFORE_SEL_WITH_MARGIN_NS 500u
#define QUIET_AFTER_BUS_FREE_BEFORE_SEL_NS 100000u
#define BUS_FREE_LONG_BEFORE_THE_FIRST_COMMAND_NS 1000000000ull
#define CLOCK_START_US_BEFORE_WRAP 500000u
#define NS_PER_US 1000u
#define NS_PER_MS 1000000u
#define NS_PER_S 1000000000ull
#define PARTS_MAX 12
#define SCRIPTS_MAX 3
#define PHASE_LINES \
  (SC_PICO_SCSI_LINE_MSG | SC_PICO_SCSI_LINE_CD | SC_PICO_SCSI_LINE_IO)
#define DESKTOP_BOARD_READABLE_TARGET_LINES \
  (SC_PICO_SCSI_LINE_BSY |                  \
   SC_PICO_SCSI_LINE_REQ |                  \
   SC_PICO_SCSI_LINE_MSG |                  \
   SC_PICO_SCSI_LINE_CD |                   \
   SC_PICO_SCSI_LINE_IO)

typedef enum {
  FAKE_DATA_OUT = 0,
  FAKE_DATA_IN = 1,
  FAKE_COMMAND = 2,
  FAKE_STATUS = 3,
  FAKE_RESERVED_OUT = 4,
  FAKE_RESERVED_IN = 5,
  FAKE_MESSAGE_OUT = 6,
  FAKE_MESSAGE_IN = 7
} fake_phase;

typedef struct target_part {
  fake_phase phase;
  uint32_t length;
  const uint8_t* sent_bytes_or_null_for_pattern;
  uint8_t* received_bytes_or_null;
  bool has_stall;
  uint32_t stall_before_byte;
  uint64_t stall_ns;
  bool has_bad_parity;
  uint32_t bad_parity_at;
  bool holds_request_forever;
  uint32_t hold_request_after_byte;
} target_part;

typedef struct target_script {
  target_part parts[PARTS_MAX];
  uint32_t part_count;
  bool keeps_busy_at_end;
  bool rings_request_after_every_ack;
  uint32_t rings_request_for_ns_after_every_ack;
} target_script;

typedef enum {
  TARGET_WAIT_SELECTION,
  TARGET_SELECTED_WAIT_SEL_RELEASE,
  TARGET_NEXT_BYTE,
  TARGET_WAIT_ACK,
  TARGET_WAIT_ACK_RELEASE,
  TARGET_STUCK_FOREVER
} target_state;

typedef struct fake_bus {
  uint64_t now_ns;
  bool initiator_drives_data;
  uint32_t initiator_data;
  uint64_t initiator_data_since_ns;
  uint32_t initiator_control;
  uint32_t target_lines;
  uint64_t target_bsy_since_ns;
  uint64_t bus_free_since_ns;
  bool target_drives_data;
  uint32_t target_data;
  int32_t target_id;
  target_script scripts[SCRIPTS_MAX];
  uint32_t script_count;
  uint32_t script_index;
  target_state state;
  uint32_t part_index;
  uint32_t byte_index;
  uint64_t target_idle_until_ns;
  bool has_stalled_in_part;
  uint32_t ringing_reads_left;
  uint64_t ringing_until_ns;
  uint32_t ns_per_read;
  bool is_selection_seen;
  uint64_t selection_seen_ns;
  uint32_t selections;
  uint32_t sel_assertions;
  uint32_t idle_calls;
  uint32_t violations;
  char first_violation_text[160];
} fake_bus;

static fake_bus g_bus;
static sc_pico_scsi_bus_ops g_ops;

static void note_violation(fake_bus* bus, const char* what) {
  if(bus->violations == 0) {
    snprintf(bus->first_violation_text, sizeof bus->first_violation_text,
             "%s (at %llu ns)", what, (unsigned long long)bus->now_ns);
  }
  bus->violations++;
}

static uint8_t pattern_byte(uint32_t index) {
  return (uint8_t)(index * 7u + 1u);
}

static bool has_odd_parity(uint32_t lines) {
  uint32_t ones = 0;
  for(uint32_t bit = 0; bit < 9; bit++) ones += (lines >> bit) & 1u;
  return ones % 2 == 1;
}

static uint32_t with_parity(uint8_t byte, bool is_wrong) {
  uint32_t lines = byte;
  if(has_odd_parity(lines) == false) lines |= SC_PICO_SCSI_LINE_PARITY;
  if(is_wrong) lines ^= SC_PICO_SCSI_LINE_PARITY;
  return lines;
}

static uint32_t lines_of_phase(fake_phase phase) {
  uint32_t lines = 0;
  if((phase & 4) != 0) lines |= SC_PICO_SCSI_LINE_MSG;
  if((phase & 2) != 0) lines |= SC_PICO_SCSI_LINE_CD;
  if((phase & 1) != 0) lines |= SC_PICO_SCSI_LINE_IO;
  return lines;
}

static bool is_in_phase(fake_phase phase) { return (phase & 1) != 0; }

static bool step_selection(fake_bus* bus) {
  if(bus->target_id == NO_TARGET || bus->script_index >= bus->script_count) {
    return false;
  }
  bool is_mine = (bus->initiator_control & SC_PICO_SCSI_LINE_SEL) != 0 &&
                 bus->initiator_drives_data &&
                 (bus->initiator_data & (1u << bus->target_id)) != 0;
  if(is_mine == false) {
    bus->is_selection_seen = false;
    return false;
  }
  if(bus->is_selection_seen == false) {
    bus->is_selection_seen = true;
    bus->selection_seen_ns = bus->now_ns;
    return false;
  }
  if(bus->now_ns - bus->selection_seen_ns < TARGET_SELECTION_RESPONSE_NS) {
    return false;
  }
  if((bus->initiator_data & (1u << 7)) == 0) {
    note_violation(bus, "selection without the initiator's ID");
  }
  if(has_odd_parity(bus->initiator_data) == false) {
    note_violation(bus, "selection IDs with bad parity");
  }
  bus->target_lines = SC_PICO_SCSI_LINE_BSY;
  bus->target_bsy_since_ns = bus->now_ns;
  bus->state = TARGET_SELECTED_WAIT_SEL_RELEASE;
  bus->selections++;
  return true;
}

static void go_bus_free(fake_bus* bus) {
  bus->bus_free_since_ns = bus->now_ns;
  bus->target_lines = 0;
  bus->target_drives_data = false;
  bus->state = TARGET_WAIT_SELECTION;
  bus->is_selection_seen = false;
  bus->script_index++;
}

static bool step_next_byte(fake_bus* bus) {
  const target_script* script = &bus->scripts[bus->script_index];
  if(bus->part_index == script->part_count) {
    if(script->keeps_busy_at_end) {
      bus->state = TARGET_STUCK_FOREVER;
      return true;
    }
    go_bus_free(bus);
    return true;
  }
  const target_part* part = &script->parts[bus->part_index];
  if(part->has_stall &&
     bus->byte_index == part->stall_before_byte &&
     bus->has_stalled_in_part == false) {
    bus->has_stalled_in_part = true;
    bus->target_idle_until_ns = bus->now_ns + part->stall_ns;
    return true;
  }
  if(bus->now_ns < bus->target_idle_until_ns) return false;
  uint32_t phase_lines = lines_of_phase(part->phase);
  if((bus->target_lines & PHASE_LINES) != phase_lines) {
    bus->target_lines = (bus->target_lines & ~PHASE_LINES) | phase_lines;
    bus->target_idle_until_ns = bus->now_ns + TARGET_PHASE_SETTLE_NS;
    return true;
  }
  if(is_in_phase(part->phase)) {
    uint8_t byte = pattern_byte(bus->byte_index);
    if(part->sent_bytes_or_null_for_pattern != NULL) {
      byte = part->sent_bytes_or_null_for_pattern[bus->byte_index];
    }
    bool is_wrong =
      part->has_bad_parity && bus->byte_index == part->bad_parity_at;
    bus->target_data = with_parity(byte, is_wrong);
    bus->target_drives_data = true;
  }
  bus->target_lines |= SC_PICO_SCSI_LINE_REQ;
  bus->state = TARGET_WAIT_ACK;
  return true;
}

static bool step_ack(fake_bus* bus) {
  if((bus->initiator_control & SC_PICO_SCSI_LINE_ACK) == 0) return false;
  const target_part* part =
    &bus->scripts[bus->script_index].parts[bus->part_index];
  if(is_in_phase(part->phase) == false) {
    if(bus->initiator_drives_data == false) {
      note_violation(bus, "ACK in an out-phase without data");
    } else {
      if(has_odd_parity(bus->initiator_data) == false) {
        note_violation(bus, "initiator byte with bad parity");
      }
      if(part->received_bytes_or_null != NULL) {
        part->received_bytes_or_null[bus->byte_index] =
          (uint8_t)bus->initiator_data;
      }
    }
  }
  if(part->holds_request_forever &&
     bus->byte_index == part->hold_request_after_byte) {
    bus->state = TARGET_STUCK_FOREVER;
    return true;
  }
  bus->target_lines &= ~SC_PICO_SCSI_LINE_REQ;
  bus->state = TARGET_WAIT_ACK_RELEASE;
  return true;
}

static bool step_ack_release(fake_bus* bus) {
  if((bus->initiator_control & SC_PICO_SCSI_LINE_ACK) != 0) return false;
  const target_part* part =
    &bus->scripts[bus->script_index].parts[bus->part_index];
  bus->target_drives_data = false;
  if(bus->scripts[bus->script_index].rings_request_after_every_ack) {
    bus->ringing_reads_left = 1;
    bus->target_idle_until_ns = bus->now_ns + RINGING_GAP_NS;
  }
  uint32_t ringing_ns =
    bus->scripts[bus->script_index].rings_request_for_ns_after_every_ack;
  if(ringing_ns > 0) {
    bus->ringing_until_ns = bus->now_ns + ringing_ns;
    bus->target_idle_until_ns = bus->now_ns + RINGING_GAP_NS;
  }
  bus->byte_index++;
  if(bus->byte_index == part->length) {
    bus->part_index++;
    bus->byte_index = 0;
    bus->has_stalled_in_part = false;
  }
  bus->state = TARGET_NEXT_BYTE;
  return true;
}

static bool step_target_has_changed(fake_bus* bus) {
  switch(bus->state) {
    case TARGET_WAIT_SELECTION:
      return step_selection(bus);
    case TARGET_SELECTED_WAIT_SEL_RELEASE:
      if((bus->initiator_control & SC_PICO_SCSI_LINE_SEL) != 0) return false;
      bus->part_index = 0;
      bus->byte_index = 0;
      bus->has_stalled_in_part = false;
      bus->target_idle_until_ns = bus->now_ns;
      bus->state = TARGET_NEXT_BYTE;
      return true;
    case TARGET_NEXT_BYTE:
      return step_next_byte(bus);
    case TARGET_WAIT_ACK:
      return step_ack(bus);
    case TARGET_WAIT_ACK_RELEASE:
      return step_ack_release(bus);
    case TARGET_STUCK_FOREVER:
      return false;
  }
  return false;
}

static void let_target_react_and_check_rules(fake_bus* bus) {
  for(uint32_t step = 0; step < 32 && step_target_has_changed(bus); step++) {
  }
  if(bus->initiator_drives_data && bus->target_drives_data) {
    note_violation(bus, "data bus contention");
  }
  bool is_io = (bus->target_lines & SC_PICO_SCSI_LINE_IO) != 0;
  if(bus->initiator_drives_data && is_io) {
    note_violation(bus, "initiator drives data while I/O is asserted");
  }
}

static uint32_t fake_read_asserted_lines(void* context) {
  fake_bus* bus = context;
  bus->now_ns += bus->ns_per_read;
  let_target_react_and_check_rules(bus);
  uint32_t data = 0;
  if(bus->initiator_drives_data) data |= bus->initiator_data;
  if(bus->target_drives_data) data |= bus->target_data;
  uint32_t lines =
    data | (bus->target_lines & DESKTOP_BOARD_READABLE_TARGET_LINES);
  if(bus->ringing_reads_left > 0) {
    bus->ringing_reads_left--;
    lines |= SC_PICO_SCSI_LINE_REQ | RINGING_JUNK_LINES;
  }
  if(bus->now_ns < bus->ringing_until_ns)
    lines |= SC_PICO_SCSI_LINE_REQ | RINGING_JUNK_LINES;
  return lines;
}

static void fake_drive_data(void* context, uint32_t data_lines) {
  fake_bus* bus = context;
  if(bus->initiator_drives_data == false || bus->initiator_data != data_lines) {
    bus->initiator_data_since_ns = bus->now_ns;
  }
  bus->initiator_drives_data = true;
  bus->initiator_data = data_lines;
  let_target_react_and_check_rules(bus);
}

static void fake_release_data(void* context) {
  fake_bus* bus = context;
  bus->initiator_drives_data = false;
  let_target_react_and_check_rules(bus);
}

static void check_sel_rising(fake_bus* bus) {
  bus->sel_assertions++;
  if((bus->target_lines & SC_PICO_SCSI_LINE_BSY) != 0) {
    note_violation(bus, "SEL while BSY is asserted");
  }
  if(bus->initiator_drives_data == false) {
    note_violation(bus, "SEL without IDs on the data bus");
  } else if(bus->now_ns - bus->initiator_data_since_ns <
            IDS_SETUP_BEFORE_SEL_WITH_MARGIN_NS) {
    note_violation(bus, "SEL less than 500 ns after the IDs");
  }
  if(bus->now_ns - bus->bus_free_since_ns <
     QUIET_AFTER_BUS_FREE_BEFORE_SEL_NS) {
    note_violation(bus, "SEL less than 100 us after the last bus free");
  }
}

static void check_sel_falling(fake_bus* bus) {
  bool is_bsy = (bus->target_lines & SC_PICO_SCSI_LINE_BSY) != 0;
  if(is_bsy && bus->now_ns - bus->target_bsy_since_ns < TWO_DESKEW_DELAYS_NS) {
    note_violation(bus, "SEL released less than two deskew delays after BSY");
  }
}

static void check_ack_rising(fake_bus* bus) {
  if((bus->target_lines & SC_PICO_SCSI_LINE_REQ) == 0) {
    note_violation(bus, "ACK without REQ");
  }
  bool is_out = (bus->target_lines & SC_PICO_SCSI_LINE_IO) == 0;
  bool is_set_up =
    bus->initiator_drives_data && bus->now_ns - bus->initiator_data_since_ns >=
                                    DATA_SETUP_BEFORE_ACK_WITH_MARGIN_NS;
  if(is_out && is_set_up == false) {
    note_violation(bus, "ACK less than 500 ns after the data");
  }
}

static void fake_drive_control(void* context, uint32_t control_lines) {
  fake_bus* bus = context;
  uint32_t rising = control_lines & ~bus->initiator_control;
  uint32_t falling = bus->initiator_control & ~control_lines;
  if((rising & SC_PICO_SCSI_LINE_SEL) != 0) check_sel_rising(bus);
  if((falling & SC_PICO_SCSI_LINE_SEL) != 0) check_sel_falling(bus);
  if((rising & SC_PICO_SCSI_LINE_ACK) != 0) check_ack_rising(bus);
  bus->initiator_control = control_lines;
  let_target_react_and_check_rules(bus);
}

static uint32_t fake_now_us(void* context) {
  fake_bus* bus = context;
  return (uint32_t)(bus->now_ns / NS_PER_US);
}

static void fake_delay_ns(void* context, uint32_t delay_ns) {
  fake_bus* bus = context;
  bus->now_ns += delay_ns;
  let_target_react_and_check_rules(bus);
}

static void fake_idle(void* context) {
  fake_bus* bus = context;
  bus->idle_calls++;
}

static uint64_t ns_just_before_the_clock_wrap(void) {
  return (uint64_t)(UINT32_MAX - CLOCK_START_US_BEFORE_WRAP) * NS_PER_US;
}

static void start_bus(void) {
  memset(&g_bus, 0, sizeof g_bus);
  g_bus.target_id = TARGET_ID;
  g_bus.ns_per_read = SIMULATED_NS_PER_READ;
  g_bus.now_ns = ns_just_before_the_clock_wrap();
  g_bus.bus_free_since_ns =
    g_bus.now_ns - BUS_FREE_LONG_BEFORE_THE_FIRST_COMMAND_NS;
  memset(&g_ops, 0, sizeof g_ops);
  g_ops.context = &g_bus;
  g_ops.read_asserted_lines = fake_read_asserted_lines;
  g_ops.drive_data = fake_drive_data;
  g_ops.release_data = fake_release_data;
  g_ops.drive_control = fake_drive_control;
  g_ops.now_us = fake_now_us;
  g_ops.delay_ns = fake_delay_ns;
  g_ops.idle_that_never_touches_the_bus = fake_idle;
  sc_pico_scsi_init(&g_ops);
}

static target_script* new_script(void) {
  CHECK(g_bus.script_count < SCRIPTS_MAX);
  target_script* script = &g_bus.scripts[g_bus.script_count];
  g_bus.script_count++;
  return script;
}

static target_part* add_part(target_script* script, fake_phase phase,
                             uint32_t length) {
  CHECK(script->part_count < PARTS_MAX);
  target_part* part = &script->parts[script->part_count];
  script->part_count++;
  memset(part, 0, sizeof *part);
  part->phase = phase;
  part->length = length;
  return part;
}

static void add_in(target_script* script, fake_phase phase,
                   const uint8_t* bytes, uint32_t length) {
  add_part(script, phase, length)->sent_bytes_or_null_for_pattern = bytes;
}

static void add_out(target_script* script, fake_phase phase, uint8_t* received,
                    uint32_t length) {
  add_part(script, phase, length)->received_bytes_or_null = received;
}

static const uint8_t STATUS_GOOD[1] = {0x00};
static const uint8_t STATUS_CHECK[1] = {0x02};
static const uint8_t COMMAND_COMPLETE[1] = {0x00};

static void add_status_and_complete(target_script* script,
                                    const uint8_t* status) {
  add_in(script, FAKE_STATUS, status, 1);
  add_in(script, FAKE_MESSAGE_IN, COMMAND_COMPLETE, 1);
}

static sc_pico_scsi_command make_command(const uint8_t* cdb,
                                         uint8_t cdb_length) {
  sc_pico_scsi_command command;
  memset(&command, 0, sizeof command);
  command.target_id = TARGET_ID;
  command.cdb_length = cdb_length;
  memcpy(command.cdb, cdb, cdb_length);
  command.direction = SC_PICO_SCSI_DATA_NONE;
  command.check_parity = true;
  command.timeout_ms = 1000;
  return command;
}

static sc_pico_scsi_command make_data_in_command(const uint8_t* cdb,
                                                 uint8_t cdb_length,
                                                 uint8_t* buffer,
                                                 uint32_t buffer_length) {
  sc_pico_scsi_command command = make_command(cdb, cdb_length);
  command.direction = SC_PICO_SCSI_DATA_IN;
  command.data_in = buffer;
  command.data_length = buffer_length;
  return command;
}

static bool is_bus_clean(void) {
  if(g_bus.violations != 0) {
    fprintf(stderr, "bus rule broken: %s\n", g_bus.first_violation_text);
  }
  return g_bus.violations == 0 &&
         g_bus.initiator_control == 0 &&
         g_bus.initiator_drives_data == false;
}

static sc_pico_scsi_result run_and_check_the_bus_is_free(
  sc_pico_scsi_command* command) {
  sc_pico_scsi_result result = sc_pico_scsi_run(command);
  CHECK(is_bus_clean());
  CHECK(sc_pico_scsi_is_bus_idle());
  return result;
}

static const uint8_t INQUIRY_CDB[6] = {0x12, 0, 0, 0, 96, 0};
static const uint8_t TEST_UNIT_READY_CDB[6] = {0, 0, 0, 0, 0, 0};
static const uint8_t WRITE_BUFFER_CDB[10] = {0x3b, 0x02, 0,    0, 0,
                                             0,    0,    0x10, 0, 0};
static const uint8_t SENSE_INVALID_FIELD[18] = {
  0x70, 0, 0x05, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0x24, 0, 0, 0, 0, 0};

static void test_run_before_any_init_is_a_bad_request(void) {
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);
  CHECK(result.outcome == SC_PICO_SCSI_BAD_REQUEST);
  CHECK(sc_pico_scsi_is_bus_idle() == false);
}

static void test_inquiry(void) {
  start_bus();
  uint8_t answer[36];
  memcpy(answer, "\x06\x00\x02\x02\x1f\x00\x00\x00Imacon  Flextight", 25);
  for(uint32_t i = 25; i < sizeof answer; i++) answer[i] = (uint8_t)i;
  uint8_t cdb_got[6] = {0};
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, cdb_got, 6);
  add_in(script, FAKE_DATA_IN, answer, sizeof answer);
  add_status_and_complete(script, STATUS_GOOD);

  uint8_t buffer[36];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  command.cdb[4] = sizeof buffer;
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.status == 0x00);
  CHECK(result.last_message == 0x00);
  CHECK(result.transferred_bytes == sizeof answer);
  CHECK(memcmp(buffer, answer, sizeof answer) == 0);
  CHECK(memcmp(cdb_got, command.cdb, 6) == 0);
  CHECK(result.sense_length == 0);
  CHECK(result.elapsed_us > 0 && result.elapsed_us < 1000);
  CHECK(g_bus.selections == 1);
  CHECK(is_bus_clean());
  CHECK(sc_pico_scsi_is_bus_idle());
}

static void test_back_to_back_commands_leave_100_us_of_quiet_before_sel(void) {
  start_bus();
  for(uint32_t index = 0; index < 2; index++) {
    target_script* script = new_script();
    add_out(script, FAKE_COMMAND, NULL, 6);
    add_status_and_complete(script, STATUS_GOOD);
  }
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  CHECK(run_and_check_the_bus_is_free(&command).outcome == SC_PICO_SCSI_OK);
  CHECK(run_and_check_the_bus_is_free(&command).outcome == SC_PICO_SCSI_OK);
  CHECK(g_bus.selections == 2);
}

static void test_selection_keeps_two_deskew_delays_around_sel(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(g_bus.selections == 1);
}

static void test_data_out_of_a_4_kib_microcode_chunk(void) {
  start_bus();
  static uint8_t chunk[4096];
  static uint8_t got[4096];
  for(uint32_t i = 0; i < sizeof chunk; i++) chunk[i] = (uint8_t)(i ^ 0x5a);
  memset(got, 0, sizeof got);
  uint8_t cdb_got[10] = {0};
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, cdb_got, 10);
  add_out(script, FAKE_DATA_OUT, got, sizeof got);
  add_status_and_complete(script, STATUS_GOOD);

  sc_pico_scsi_command command = make_command(WRITE_BUFFER_CDB, 10);
  command.direction = SC_PICO_SCSI_DATA_OUT;
  command.data_out = chunk;
  command.data_length = sizeof chunk;
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.status == 0x00);
  CHECK(result.transferred_bytes == sizeof chunk);
  CHECK(memcmp(got, chunk, sizeof chunk) == 0);
  CHECK(memcmp(cdb_got, WRITE_BUFFER_CDB, 10) == 0);
  CHECK(is_bus_clean());
  CHECK(sc_pico_scsi_is_bus_idle());
}

static void test_short_data_in_is_good_and_keeps_status_out_of_the_buffer(
  void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_DATA_IN, NULL, 36);
  add_status_and_complete(script, STATUS_GOOD);

  uint8_t buffer[96];
  memset(buffer, 0xee, sizeof buffer);
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.status == 0x00);
  CHECK(result.transferred_bytes == 36);
  for(uint32_t i = 0; i < 36; i++) CHECK(buffer[i] == pattern_byte(i));
  for(uint32_t i = 36; i < sizeof buffer; i++) CHECK(buffer[i] == 0xee);
  CHECK(is_bus_clean());
}

static void add_failing_then_sensing_scripts(const uint8_t* failing_status,
                                             const uint8_t* sensing_status,
                                             uint8_t* sense_cdb_got) {
  target_script* failing = new_script();
  add_out(failing, FAKE_COMMAND, NULL, 6);
  add_status_and_complete(failing, failing_status);
  target_script* sensing = new_script();
  add_out(sensing, FAKE_COMMAND, sense_cdb_got, 6);
  add_in(sensing, FAKE_DATA_IN, SENSE_INVALID_FIELD,
         sizeof SENSE_INVALID_FIELD);
  add_status_and_complete(sensing, sensing_status);
}

static void test_check_condition_autosense(void) {
  static const uint8_t request_sense_cdb[6] = {0x03, 0, 0, 0, 32, 0};
  for(uint32_t round = 0; round < 2; round++) {
    bool is_autosense = round == 0;
    start_bus();
    uint8_t cdb_got[6] = {0};
    add_failing_then_sensing_scripts(STATUS_CHECK, STATUS_GOOD, cdb_got);

    sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
    command.autosense = is_autosense;
    sc_pico_scsi_result result = sc_pico_scsi_run(&command);

    CHECK(result.outcome == SC_PICO_SCSI_OK);
    CHECK(result.status == 0x02);
    CHECK(result.last_message == 0x00);
    CHECK(is_bus_clean());
    if(is_autosense) {
      CHECK(g_bus.selections == 2);
      CHECK(memcmp(cdb_got, request_sense_cdb, 6) == 0);
      CHECK(result.sense_length == sizeof SENSE_INVALID_FIELD);
      CHECK(memcmp(result.sense, SENSE_INVALID_FIELD,
                   sizeof SENSE_INVALID_FIELD) == 0);
    } else {
      CHECK(g_bus.selections == 1);
      CHECK(result.sense_length == 0);
    }
  }
}

static void test_autosense_is_not_counted_in_elapsed(void) {
  uint32_t elapsed_us[2] = {0, 0};
  for(uint32_t round = 0; round < 2; round++) {
    start_bus();
    add_failing_then_sensing_scripts(STATUS_CHECK, STATUS_GOOD, NULL);
    sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
    command.autosense = round == 0;
    elapsed_us[round] = sc_pico_scsi_run(&command).elapsed_us;
  }
  CHECK(elapsed_us[0] == elapsed_us[1]);
}

static void test_failed_autosense_leaves_no_sense(void) {
  start_bus();
  add_failing_then_sensing_scripts(STATUS_CHECK, STATUS_CHECK, NULL);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  command.autosense = true;
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.status == 0x02);
  CHECK(g_bus.selections == 2);
  CHECK(result.sense_length == 0);
  for(uint32_t i = 0; i < sizeof result.sense; i++) {
    CHECK(result.sense[i] == 0);
  }
  CHECK(is_bus_clean());
}

static void test_reserved_status_bits_are_ignored(void) {
  static const uint8_t check_with_reserved_bits[1] = {0xc3};
  start_bus();
  add_failing_then_sensing_scripts(check_with_reserved_bits, STATUS_GOOD, NULL);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  command.autosense = true;
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.status == 0xc3);
  CHECK(g_bus.selections == 2);
  CHECK(result.sense_length == sizeof SENSE_INVALID_FIELD);
  CHECK(is_bus_clean());
}

static void test_timed_out_check_condition_gets_no_autosense(void) {
  start_bus();
  target_script* failing = new_script();
  add_out(failing, FAKE_COMMAND, NULL, 6);
  target_part* status = add_part(failing, FAKE_STATUS, 1);
  status->sent_bytes_or_null_for_pattern = STATUS_CHECK;
  status->has_stall = true;
  status->stall_ns = 2 * NS_PER_S;
  add_in(failing, FAKE_MESSAGE_IN, COMMAND_COMPLETE, 1);
  target_script* sensing = new_script();
  add_out(sensing, FAKE_COMMAND, NULL, 6);
  add_in(sensing, FAKE_DATA_IN, SENSE_INVALID_FIELD,
         sizeof SENSE_INVALID_FIELD);
  add_status_and_complete(sensing, STATUS_GOOD);

  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  command.autosense = true;
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);
  CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
  CHECK(result.status == 0x02);
  CHECK(g_bus.selections == 1);
  CHECK(result.sense_length == 0);
  CHECK(is_bus_clean());
}

static void test_selection_times_out_after_250_ms_and_the_abort_time(void) {
  start_bus();
  g_bus.target_id = NO_TARGET;
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);
  CHECK(result.outcome == SC_PICO_SCSI_NO_SELECT);
  CHECK(result.status == SC_PICO_SCSI_NO_BYTE);
  CHECK(result.last_message == SC_PICO_SCSI_NO_BYTE);
  uint32_t selection_timeout_and_abort_us = 250000 + 200;
  CHECK(result.elapsed_us >= selection_timeout_and_abort_us &&
        result.elapsed_us < selection_timeout_and_abort_us + 100);
  CHECK(g_bus.sel_assertions == 1);
  CHECK(is_bus_clean());
  CHECK(sc_pico_scsi_is_bus_idle());
}

static void test_stall_past_the_timeout_clocks_dummies_until_bus_free(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  target_part* data = add_part(script, FAKE_DATA_IN, 1000);
  data->has_stall = true;
  data->stall_before_byte = 500;
  data->stall_ns = 2 * NS_PER_S;
  add_status_and_complete(script, STATUS_GOOD);
  target_script* next = new_script();
  add_out(next, FAKE_COMMAND, NULL, 6);
  add_status_and_complete(next, STATUS_GOOD);

  static uint8_t buffer[1000];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);

  CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
  CHECK(result.transferred_bytes == 500);
  bool is_status_from_the_recovery_kept = result.status == 0x00;
  CHECK(is_status_from_the_recovery_kept);
  CHECK(result.elapsed_us >= 2000000 && result.elapsed_us < 2100000);
  uint32_t idle_calls_at_one_per_ms_of_waiting = 1900;
  CHECK(g_bus.idle_calls >= idle_calls_at_one_per_ms_of_waiting);
  CHECK(is_bus_clean());
  CHECK(sc_pico_scsi_is_bus_idle());

  sc_pico_scsi_command again = make_command(TEST_UNIT_READY_CDB, 6);
  result = sc_pico_scsi_run(&again);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(g_bus.selections == 2);
  CHECK(is_bus_clean());
}

static target_part* add_data_in_stalled_forever(target_script* script,
                                                uint32_t length,
                                                uint32_t stall_before_byte) {
  target_part* data = add_part(script, FAKE_DATA_IN, length);
  data->has_stall = true;
  data->stall_before_byte = stall_before_byte;
  data->stall_ns = 60 * NS_PER_S;
  return data;
}

static void test_stall_forever_gives_up_after_10_s_of_recovery(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_data_in_stalled_forever(script, 100, 50);
  add_status_and_complete(script, STATUS_GOOD);

  uint8_t buffer[100];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);

  CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
  CHECK(result.transferred_bytes == 50);
  CHECK(result.status == SC_PICO_SCSI_NO_BYTE);
  uint32_t timeout_and_recovery_us = 1000000 + 10000000;
  CHECK(result.elapsed_us >= timeout_and_recovery_us &&
        result.elapsed_us < timeout_and_recovery_us + 100000);
  CHECK(is_bus_clean());
  CHECK(sc_pico_scsi_is_bus_idle() == false);

  sc_pico_scsi_command next = make_command(TEST_UNIT_READY_CDB, 6);
  next.timeout_ms = 100;
  uint64_t before_ns = g_bus.now_ns;
  result = sc_pico_scsi_run(&next);
  CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
  CHECK(g_bus.sel_assertions == 1);
  CHECK(g_bus.now_ns - before_ns >= 100 * (uint64_t)NS_PER_MS);
  CHECK(g_bus.now_ns - before_ns < 101 * (uint64_t)NS_PER_MS);
  CHECK(is_bus_clean());
}

static void test_timeout_of_zero_means_30_s(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_data_in_stalled_forever(script, 100, 50);
  add_status_and_complete(script, STATUS_GOOD);

  uint8_t buffer[100];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  command.timeout_ms = 0;
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);

  CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
  uint32_t default_timeout_and_recovery_us = 30000000 + 10000000;
  CHECK(result.elapsed_us >= default_timeout_and_recovery_us &&
        result.elapsed_us < default_timeout_and_recovery_us + 100000);
  CHECK(is_bus_clean());
}

static void test_request_held_forever_times_out_the_handshake(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  target_part* data = add_part(script, FAKE_DATA_IN, 36);
  data->holds_request_forever = true;
  data->hold_request_after_byte = 10;
  add_status_and_complete(script, STATUS_GOOD);

  uint8_t buffer[36];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);

  CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
  CHECK(result.transferred_bytes == 10);
  CHECK(result.elapsed_us >= 11000000 && result.elapsed_us < 11100000);
  CHECK(result.asserted_lines_at_the_end ==
        (SC_PICO_SCSI_LINE_BSY |
         SC_PICO_SCSI_LINE_REQ |
         SC_PICO_SCSI_LINE_IO |
         (pattern_byte(10) & SC_PICO_SCSI_LINE_DATA) |
         (with_parity(pattern_byte(10), false) & SC_PICO_SCSI_LINE_PARITY)));
  CHECK(is_bus_clean());
  CHECK(sc_pico_scsi_is_bus_idle() == false);
}

static void test_ringing_request_is_never_taken_for_a_byte(void) {
  start_bus();
  uint8_t cdb_got[6] = {0};
  target_script* script = new_script();
  script->rings_request_after_every_ack = true;
  add_out(script, FAKE_COMMAND, cdb_got, 6);
  add_in(script, FAKE_DATA_IN, NULL, 64);
  add_status_and_complete(script, STATUS_GOOD);

  uint8_t buffer[64];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = sc_pico_scsi_run(&command);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.transferred_bytes == sizeof buffer);
  for(uint32_t i = 0; i < sizeof buffer; i++) {
    CHECK(buffer[i] == pattern_byte(i));
  }
  CHECK(memcmp(cdb_got, INQUIRY_CDB, 6) == 0);
  CHECK(is_bus_clean());
}

static const uint8_t READ10_LINE_CDB[10] = {0x28, 0, 0,    0,    0x28,
                                            0,    0, 0x0f, 0x9c, 0};

static void test_a_line_read_at_pico_speed_keeps_every_bus_rule(void) {
  start_bus();
  g_bus.ns_per_read = PICO_NS_PER_READ;
  uint8_t cdb_got[10] = {0};
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, cdb_got, 10);
  target_part* data = add_part(script, FAKE_DATA_IN, READ10_LINE_BYTES);
  data->has_stall = true;
  data->stall_before_byte = 2248;
  data->stall_ns = 20000;
  add_status_and_complete(script, STATUS_GOOD);

  static uint8_t line[READ10_LINE_BYTES];
  sc_pico_scsi_command command =
    make_data_in_command(READ10_LINE_CDB, 10, line, sizeof line);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.transferred_bytes == READ10_LINE_BYTES);
  for(uint32_t i = 0; i < READ10_LINE_BYTES; i++)
    CHECK(line[i] == pattern_byte(i));
  CHECK(memcmp(cdb_got, READ10_LINE_CDB, 10) == 0);
}

static void test_a_request_glitch_at_pico_speed_is_never_taken_for_a_byte(
  void) {
  start_bus();
  g_bus.ns_per_read = PICO_NS_PER_READ;
  uint8_t cdb_got[10] = {0};
  target_script* script = new_script();
  script->rings_request_for_ns_after_every_ack =
    RINGING_NS_SHORTER_THAN_THE_FILTER;
  add_out(script, FAKE_COMMAND, cdb_got, 10);
  add_in(script, FAKE_DATA_IN, NULL, 64);
  add_status_and_complete(script, STATUS_GOOD);

  uint8_t buffer[64];
  sc_pico_scsi_command command =
    make_data_in_command(READ10_LINE_CDB, 10, buffer, sizeof buffer);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.transferred_bytes == sizeof buffer);
  for(uint32_t i = 0; i < sizeof buffer; i++)
    CHECK(buffer[i] == pattern_byte(i));
  CHECK(memcmp(cdb_got, READ10_LINE_CDB, 10) == 0);
}

static sc_pico_scsi_result run_with_one_bad_parity_byte(bool is_in_status,
                                                        bool check_parity) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  target_part* data = add_part(script, FAKE_DATA_IN, 64);
  target_part* status = add_part(script, FAKE_STATUS, 1);
  status->sent_bytes_or_null_for_pattern = STATUS_GOOD;
  add_in(script, FAKE_MESSAGE_IN, COMMAND_COMPLETE, 1);
  target_part* bad = is_in_status ? status : data;
  bad->has_bad_parity = true;
  bad->bad_parity_at = is_in_status ? 0 : 10;

  uint8_t buffer[64];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  command.check_parity = check_parity;
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.status == 0x00);
  CHECK(result.transferred_bytes == 64);
  return result;
}

static void test_bad_data_parity_without_the_check_is_ok(void) {
  CHECK(run_with_one_bad_parity_byte(false, false).outcome == SC_PICO_SCSI_OK);
}

static void test_bad_data_parity_with_the_check_is_a_parity_error(void) {
  CHECK(run_with_one_bad_parity_byte(false, true).outcome ==
        SC_PICO_SCSI_PARITY);
}

static void test_bad_status_parity_is_a_parity_error(void) {
  CHECK(run_with_one_bad_parity_byte(true, true).outcome ==
        SC_PICO_SCSI_PARITY);
}

static void test_message_out_is_answered_with_no_operation(void) {
  start_bus();
  uint8_t message_got[1] = {0};
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_out(script, FAKE_MESSAGE_OUT, message_got, 1);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_PHASE);
  CHECK(message_got[0] == 0x08);
  CHECK(result.status == 0x00);
}

static void test_reserved_phase_is_a_phase_error(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_RESERVED_IN, NULL, 2);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_PHASE);
}

static void test_bus_free_without_status_is_a_phase_error(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_PHASE);
  CHECK(result.status == SC_PICO_SCSI_NO_BYTE);
  CHECK(result.last_message == SC_PICO_SCSI_NO_BYTE);
}

static void test_bus_free_without_command_complete_is_a_phase_error(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_STATUS, STATUS_GOOD, 1);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_PHASE);
  CHECK(result.status == 0x00);
}

static void test_second_status_is_a_phase_error(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_STATUS, STATUS_GOOD, 1);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_PHASE);
}

static void test_a_longer_cdb_than_given_is_filled_with_zeros(void) {
  start_bus();
  uint8_t cdb_got[10];
  memset(cdb_got, 0xee, sizeof cdb_got);
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, cdb_got, 10);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_PHASE);
  for(uint32_t i = 6; i < 10; i++) CHECK(cdb_got[i] == 0);
}

static sc_pico_scsi_command make_write_command(const uint8_t* chunk,
                                               uint32_t chunk_length) {
  sc_pico_scsi_command writing = make_command(WRITE_BUFFER_CDB, 10);
  writing.direction = SC_PICO_SCSI_DATA_OUT;
  writing.data_out = chunk;
  writing.data_length = chunk_length;
  return writing;
}

static void test_data_in_on_a_data_out_command_is_dropped_as_overrun(void) {
  start_bus();
  static uint8_t chunk[256];
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 10);
  add_in(script, FAKE_DATA_IN, NULL, 16);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command writing = make_write_command(chunk, sizeof chunk);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&writing);
  CHECK(result.outcome == SC_PICO_SCSI_OVERRUN);
  CHECK(result.transferred_bytes == 0);
  CHECK(result.status == 0x00);
}

static void test_data_out_beyond_the_cdbs_count_is_zeros_and_an_overrun(void) {
  start_bus();
  static uint8_t chunk[256];
  static uint8_t got[256 + 16];
  memset(got, 0xee, sizeof got);
  for(uint32_t i = 0; i < sizeof chunk; i++) chunk[i] = (uint8_t)(i + 1);
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 10);
  add_out(script, FAKE_DATA_OUT, got, sizeof got);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command writing = make_write_command(chunk, sizeof chunk);
  writing.cdb[6] = 0;
  writing.cdb[7] = (uint8_t)(sizeof chunk >> 8);
  writing.cdb[8] = (uint8_t)(sizeof chunk & 0xff);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&writing);
  CHECK(result.outcome == SC_PICO_SCSI_OVERRUN);
  CHECK(result.transferred_bytes == sizeof chunk);
  CHECK(memcmp(got, chunk, sizeof chunk) == 0);
  for(uint32_t i = sizeof chunk; i < sizeof got; i++) CHECK(got[i] == 0);
}

static const uint8_t FLEXCOLOR_SET_WINDOW_CDB[10] = {0x24, 0, 0,    0, 0,
                                                     0,    0, 0x54, 0, 0};
#define SET_WINDOW_DESCRIPTOR_BYTES 84
#define SET_WINDOW_BYTES_THE_CDB_ASKS_FOR 0x5400

static void test_set_window_zero_padding_up_to_the_cdbs_count_ends_normally(
  void) {
  start_bus();
  static uint8_t descriptor[SET_WINDOW_DESCRIPTOR_BYTES];
  static uint8_t got[SET_WINDOW_BYTES_THE_CDB_ASKS_FOR];
  memset(got, 0xee, sizeof got);
  for(uint32_t i = 0; i < sizeof descriptor; i++)
    descriptor[i] = (uint8_t)(i + 1);
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 10);
  add_out(script, FAKE_DATA_OUT, got, sizeof got);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command window = make_command(FLEXCOLOR_SET_WINDOW_CDB, 10);
  window.direction = SC_PICO_SCSI_DATA_OUT;
  window.data_out = descriptor;
  window.data_length = sizeof descriptor;
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&window);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.transferred_bytes == sizeof descriptor);
  CHECK(memcmp(got, descriptor, sizeof descriptor) == 0);
  uint32_t padding_bytes_not_zero = 0;
  for(uint32_t i = sizeof descriptor; i < sizeof got; i++)
    if(got[i] != 0) padding_bytes_not_zero++;
  CHECK(padding_bytes_not_zero == 0);
}

static void test_data_in_beyond_the_buffer_is_dropped_as_overrun(void) {
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_DATA_IN, NULL, 64);
  add_status_and_complete(script, STATUS_GOOD);
  uint8_t buffer[32];
  sc_pico_scsi_command reading =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&reading);
  CHECK(result.outcome == SC_PICO_SCSI_OVERRUN);
  CHECK(result.transferred_bytes == sizeof buffer);
  for(uint32_t i = 0; i < sizeof buffer; i++)
    CHECK(buffer[i] == pattern_byte(i));
}

static void test_extended_and_two_byte_messages_are_skipped_whole(void) {
  static const uint8_t save_data_pointer[1] = {0x02};
  static const uint8_t sdtr_no_operation_two_byte_and_reject[9] = {
    0x01, 0x03, 0x01, 0x03, 0x00, 0x08, 0x23, 0x03, 0x07};
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_MESSAGE_IN, save_data_pointer, 1);
  add_in(script, FAKE_DATA_IN, NULL, 36);
  add_in(script, FAKE_MESSAGE_IN, sdtr_no_operation_two_byte_and_reject,
         sizeof sdtr_no_operation_two_byte_and_reject);
  add_status_and_complete(script, STATUS_GOOD);
  uint8_t buffer[96];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.transferred_bytes == 36);
  CHECK(result.last_message == 0x00);
}

static void test_a_message_cut_off_by_a_phase_change_is_over(void) {
  static const uint8_t extended_cut_after_one_of_three[3] = {0x01, 0x03, 0x01};
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_MESSAGE_IN, extended_cut_after_one_of_three,
         sizeof extended_cut_after_one_of_three);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command command = make_command(TEST_UNIT_READY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
}

static const uint8_t RESTORE_POINTERS[1] = {0x03};

static void test_restore_pointers_resends_data_from_the_saved_pointer(void) {
  static uint8_t second[16];
  for(uint32_t i = 0; i < sizeof second; i++) second[i] = (uint8_t)(0xa0 + i);
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_DATA_IN, NULL, 16);
  add_in(script, FAKE_MESSAGE_IN, RESTORE_POINTERS, 1);
  add_in(script, FAKE_DATA_IN, second, sizeof second);
  add_status_and_complete(script, STATUS_GOOD);
  uint8_t buffer[96];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.transferred_bytes == 16);
  CHECK(memcmp(buffer, second, sizeof second) == 0);
}

static void test_restore_pointers_resends_the_cdb_from_its_start(void) {
  uint8_t first_got[3] = {0};
  uint8_t second_got[6] = {0};
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, first_got, sizeof first_got);
  add_in(script, FAKE_MESSAGE_IN, RESTORE_POINTERS, 1);
  add_out(script, FAKE_COMMAND, second_got, sizeof second_got);
  add_status_and_complete(script, STATUS_GOOD);
  sc_pico_scsi_command command = make_command(INQUIRY_CDB, 6);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(memcmp(first_got, INQUIRY_CDB, sizeof first_got) == 0);
  CHECK(memcmp(second_got, INQUIRY_CDB, sizeof second_got) == 0);
}

static void test_disconnect_without_identify_is_a_phase_error(void) {
  static const uint8_t disconnect[1] = {0x04};
  start_bus();
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_MESSAGE_IN, disconnect, 1);
  uint8_t buffer[96];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  sc_pico_scsi_result result = run_and_check_the_bus_is_free(&command);
  CHECK(result.outcome == SC_PICO_SCSI_PHASE);
  CHECK(result.last_message == 0x04);
  CHECK(result.status == SC_PICO_SCSI_NO_BYTE);
}

static void orphan_the_first_script_at(uint32_t part_index,
                                       uint32_t byte_index) {
  g_bus.target_lines = SC_PICO_SCSI_LINE_BSY;
  g_bus.target_bsy_since_ns = g_bus.now_ns;
  g_bus.part_index = part_index;
  g_bus.byte_index = byte_index;
  g_bus.target_idle_until_ns = g_bus.now_ns;
  g_bus.state = TARGET_NEXT_BYTE;
}

static uint32_t phase_bits(fake_phase first, fake_phase second,
                           fake_phase third) {
  return (1u << first) | (1u << second) | (1u << third);
}

static void add_inquiry_script(void) {
  target_script* script = new_script();
  add_out(script, FAKE_COMMAND, NULL, 6);
  add_in(script, FAKE_DATA_IN, NULL, 36);
  add_status_and_complete(script, STATUS_GOOD);
}

static sc_pico_scsi_result run_inquiry_of_36(uint32_t timeout_ms) {
  static uint8_t buffer[36];
  sc_pico_scsi_command command =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);
  command.cdb[4] = sizeof buffer;
  command.timeout_ms = timeout_ms;
  return sc_pico_scsi_run(&command);
}

static void test_an_orphaned_data_in_is_drained_before_the_selection(void) {
  start_bus();
  target_script* orphan = new_script();
  add_in(orphan, FAKE_DATA_IN, NULL, 96);
  add_status_and_complete(orphan, STATUS_GOOD);
  add_inquiry_script();
  orphan_the_first_script_at(0, 40);

  sc_pico_scsi_result result = run_inquiry_of_36(1000);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.transferred_bytes == 36);
  const sc_pico_scsi_drain* drain = &result.drain_before_selection;
  CHECK(drain->check == SC_PICO_SCSI_BUS_DRAINED);
  CHECK(drain->bytes == 56 + 2);
  CHECK(drain->status == 0x00);
  CHECK(drain->phases_seen ==
        phase_bits(FAKE_DATA_IN, FAKE_STATUS, FAKE_MESSAGE_IN));
  for(uint32_t index = 0; index < SC_PICO_SCSI_DRAIN_KEPT_BYTES; index++)
    CHECK(drain->first_bytes[index] == pattern_byte(40 + index));
  CHECK(g_bus.selections == 1);
  CHECK(g_bus.sel_assertions == 1);
  CHECK(is_bus_clean());
  CHECK(sc_pico_scsi_is_bus_idle());
}

static void test_an_orphaned_status_and_message_are_drained(void) {
  start_bus();
  target_script* orphan = new_script();
  add_status_and_complete(orphan, STATUS_CHECK);
  add_inquiry_script();
  orphan_the_first_script_at(0, 0);

  sc_pico_scsi_result result = run_inquiry_of_36(1000);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  const sc_pico_scsi_drain* drain = &result.drain_before_selection;
  CHECK(drain->check == SC_PICO_SCSI_BUS_DRAINED);
  CHECK(drain->bytes == 2);
  CHECK(drain->status == 0x02);
  CHECK(drain->phases_seen ==
        phase_bits(FAKE_STATUS, FAKE_MESSAGE_IN, FAKE_MESSAGE_IN));
  CHECK(result.sense_length == 0);
  CHECK(is_bus_clean());
}

static void test_an_orphaned_message_in_is_drained(void) {
  start_bus();
  target_script* orphan = new_script();
  add_status_and_complete(orphan, STATUS_GOOD);
  add_inquiry_script();
  orphan_the_first_script_at(1, 0);

  sc_pico_scsi_result result = run_inquiry_of_36(1000);

  CHECK(result.outcome == SC_PICO_SCSI_OK);
  const sc_pico_scsi_drain* drain = &result.drain_before_selection;
  CHECK(drain->check == SC_PICO_SCSI_BUS_DRAINED);
  CHECK(drain->bytes == 1);
  CHECK(drain->status == SC_PICO_SCSI_NO_BYTE);
  CHECK(is_bus_clean());
}

static void test_a_free_bus_needs_no_drain(void) {
  start_bus();
  add_inquiry_script();
  sc_pico_scsi_result result = run_inquiry_of_36(1000);
  CHECK(result.outcome == SC_PICO_SCSI_OK);
  CHECK(result.drain_before_selection.check == SC_PICO_SCSI_BUS_WAS_FREE);
  CHECK(result.drain_before_selection.bytes == 0);
  CHECK(is_bus_clean());
}

static void test_a_bus_waiting_for_our_bytes_gets_none(void) {
  static const fake_phase OUT_PHASES[] = {FAKE_DATA_OUT, FAKE_COMMAND,
                                          FAKE_MESSAGE_OUT};
  for(uint32_t index = 0; index < 3; index++) {
    start_bus();
    uint8_t received[64];
    memset(received, 0xee, sizeof received);
    target_script* orphan = new_script();
    add_out(orphan, OUT_PHASES[index], received, sizeof received);
    add_status_and_complete(orphan, STATUS_GOOD);
    add_inquiry_script();
    orphan_the_first_script_at(0, 30);

    uint64_t before_ns = g_bus.now_ns;
    sc_pico_scsi_result result = run_inquiry_of_36(5000);

    CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
    const sc_pico_scsi_drain* drain = &result.drain_before_selection;
    CHECK(drain->check == SC_PICO_SCSI_BUS_WAITS_FOR_DATA_FROM_US);
    CHECK(drain->bytes == 0);
    CHECK(drain->phases_seen == 1u << OUT_PHASES[index]);
    CHECK((result.asserted_lines_at_the_end & SC_PICO_SCSI_LINE_REQ) != 0);
    for(uint32_t at = 0; at < sizeof received; at++)
      CHECK(received[at] == 0xee);
    CHECK(g_bus.state == TARGET_WAIT_ACK);
    CHECK(g_bus.sel_assertions == 0);
    CHECK(g_bus.now_ns - before_ns < (uint64_t)NS_PER_MS);
    CHECK(is_bus_clean());
  }
}

static void test_the_drain_stops_at_the_longest_reply_plus_status_room(void) {
  start_bus();
  target_script* orphan = new_script();
  add_in(orphan, FAKE_DATA_IN, NULL, 70000);
  add_status_and_complete(orphan, STATUS_GOOD);
  orphan_the_first_script_at(0, 0);

  sc_pico_scsi_result result = run_inquiry_of_36(60000);

  CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
  const sc_pico_scsi_drain* drain = &result.drain_before_selection;
  CHECK(drain->check == SC_PICO_SCSI_BUS_STAYS_BUSY);
  CHECK(drain->bytes == UINT16_MAX + 16u);
  CHECK(g_bus.sel_assertions == 0);
  CHECK(is_bus_clean());
}

static void test_the_drain_stops_at_the_commands_timeout(void) {
  start_bus();
  target_script* orphan = new_script();
  add_data_in_stalled_forever(orphan, 100, 50);
  add_status_and_complete(orphan, STATUS_GOOD);
  orphan_the_first_script_at(0, 10);

  uint64_t before_ns = g_bus.now_ns;
  sc_pico_scsi_result result = run_inquiry_of_36(2000);

  CHECK(result.outcome == SC_PICO_SCSI_TIMEOUT);
  const sc_pico_scsi_drain* drain = &result.drain_before_selection;
  CHECK(drain->check == SC_PICO_SCSI_BUS_STAYS_BUSY);
  CHECK(drain->bytes == 40);
  CHECK(g_bus.now_ns - before_ns >= 2000 * (uint64_t)NS_PER_MS);
  CHECK(g_bus.now_ns - before_ns < 2010 * (uint64_t)NS_PER_MS);
  CHECK(g_bus.sel_assertions == 0);
  CHECK(is_bus_clean());
}

static void test_the_boot_check_drains_for_up_to_10_s(void) {
  start_bus();
  sc_pico_scsi_drain drain = sc_pico_scsi_drain_an_orphaned_transfer();
  CHECK(drain.check == SC_PICO_SCSI_BUS_WAS_FREE);
  CHECK(g_bus.initiator_control == 0);

  start_bus();
  target_script* orphan = new_script();
  add_in(orphan, FAKE_DATA_IN, NULL, 96);
  add_status_and_complete(orphan, STATUS_GOOD);
  orphan_the_first_script_at(0, 0);
  drain = sc_pico_scsi_drain_an_orphaned_transfer();
  CHECK(drain.check == SC_PICO_SCSI_BUS_DRAINED);
  CHECK(drain.bytes == 98);
  CHECK(sc_pico_scsi_is_bus_idle());

  start_bus();
  orphan = new_script();
  add_data_in_stalled_forever(orphan, 100, 50);
  orphan_the_first_script_at(0, 0);
  uint64_t before_ns = g_bus.now_ns;
  drain = sc_pico_scsi_drain_an_orphaned_transfer();
  CHECK(drain.check == SC_PICO_SCSI_BUS_STAYS_BUSY);
  CHECK(drain.bytes == 50);
  CHECK(g_bus.now_ns - before_ns >= 10 * NS_PER_S);
  CHECK(g_bus.now_ns - before_ns < 10 * NS_PER_S + 10 * (uint64_t)NS_PER_MS);
  CHECK(is_bus_clean());
}

static void test_bad_requests(void) {
  start_bus();
  uint8_t buffer[8];
  sc_pico_scsi_command good =
    make_data_in_command(INQUIRY_CDB, 6, buffer, sizeof buffer);

  sc_pico_scsi_command bad = good;
  bad.target_id = SC_PICO_SCSI_OWN_ID;
  CHECK(sc_pico_scsi_run(&bad).outcome == SC_PICO_SCSI_BAD_REQUEST);
  bad = good;
  bad.cdb_length = 0;
  CHECK(sc_pico_scsi_run(&bad).outcome == SC_PICO_SCSI_BAD_REQUEST);
  bad = good;
  bad.cdb_length = SC_PICO_SCSI_CDB_MAX_BYTES + 1;
  CHECK(sc_pico_scsi_run(&bad).outcome == SC_PICO_SCSI_BAD_REQUEST);
  bad = good;
  bad.data_in = NULL;
  CHECK(sc_pico_scsi_run(&bad).outcome == SC_PICO_SCSI_BAD_REQUEST);
  bad = good;
  bad.direction = SC_PICO_SCSI_DATA_OUT;
  CHECK(sc_pico_scsi_run(&bad).outcome == SC_PICO_SCSI_BAD_REQUEST);
  bad = good;
  const uint8_t direction_number_off_the_wire = 3;
  bad.direction = (sc_pico_scsi_direction)direction_number_off_the_wire;
  CHECK(sc_pico_scsi_run(&bad).outcome == SC_PICO_SCSI_BAD_REQUEST);
  bad = good;
  bad.timeout_ms = SC_PICO_SCSI_MAX_TIMEOUT_MS + 1;
  CHECK(sc_pico_scsi_run(&bad).outcome == SC_PICO_SCSI_BAD_REQUEST);
  CHECK(g_bus.sel_assertions == 0);
  CHECK(is_bus_clean());
}

int main(void) {
  test_run_before_any_init_is_a_bad_request();
  test_inquiry();
  test_selection_keeps_two_deskew_delays_around_sel();
  test_back_to_back_commands_leave_100_us_of_quiet_before_sel();
  test_data_out_of_a_4_kib_microcode_chunk();
  test_short_data_in_is_good_and_keeps_status_out_of_the_buffer();
  test_check_condition_autosense();
  test_autosense_is_not_counted_in_elapsed();
  test_failed_autosense_leaves_no_sense();
  test_reserved_status_bits_are_ignored();
  test_timed_out_check_condition_gets_no_autosense();
  test_selection_times_out_after_250_ms_and_the_abort_time();
  test_stall_past_the_timeout_clocks_dummies_until_bus_free();
  test_stall_forever_gives_up_after_10_s_of_recovery();
  test_timeout_of_zero_means_30_s();
  test_request_held_forever_times_out_the_handshake();
  test_ringing_request_is_never_taken_for_a_byte();
  test_a_line_read_at_pico_speed_keeps_every_bus_rule();
  test_a_request_glitch_at_pico_speed_is_never_taken_for_a_byte();
  test_bad_data_parity_without_the_check_is_ok();
  test_bad_data_parity_with_the_check_is_a_parity_error();
  test_bad_status_parity_is_a_parity_error();
  test_message_out_is_answered_with_no_operation();
  test_reserved_phase_is_a_phase_error();
  test_bus_free_without_status_is_a_phase_error();
  test_bus_free_without_command_complete_is_a_phase_error();
  test_second_status_is_a_phase_error();
  test_a_longer_cdb_than_given_is_filled_with_zeros();
  test_data_in_on_a_data_out_command_is_dropped_as_overrun();
  test_data_out_beyond_the_cdbs_count_is_zeros_and_an_overrun();
  test_data_in_beyond_the_buffer_is_dropped_as_overrun();
  test_set_window_zero_padding_up_to_the_cdbs_count_ends_normally();
  test_extended_and_two_byte_messages_are_skipped_whole();
  test_a_message_cut_off_by_a_phase_change_is_over();
  test_restore_pointers_resends_data_from_the_saved_pointer();
  test_restore_pointers_resends_the_cdb_from_its_start();
  test_disconnect_without_identify_is_a_phase_error();
  test_bad_requests();
  test_an_orphaned_data_in_is_drained_before_the_selection();
  test_an_orphaned_status_and_message_are_drained();
  test_an_orphaned_message_in_is_drained();
  test_a_free_bus_needs_no_drain();
  test_a_bus_waiting_for_our_bytes_gets_none();
  test_the_drain_stops_at_the_longest_reply_plus_status_room();
  test_the_drain_stops_at_the_commands_timeout();
  test_the_boot_check_drains_for_up_to_10_s();
  return TEST_DONE();
}
