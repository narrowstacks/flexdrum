/* SPDX-License-Identifier: GPL-2.0-or-later */
/* The bridge and the bus code on a computer, with a simulated SCSI device at the bus lines.
 * A second thread plays the core that drives the bus. The test (test_bridge.py) plays USB:
 *   on stdin   'D' length bytes   an OUT packet      'R' 0   the reset request
 *              'G' 0              lets a held READ go on     'U' 0   a USB bus reset
 *   on stdout  the bytes of the IN endpoint
 *
 * The device has ID 5 and answers INQUIRY, REQUEST SENSE, WRITE BUFFER (keeps the data),
 * READ BUFFER (gives it back) and READ (a pattern). Byte 1 of a READ picks a fault. */
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "bridge.h"

#define TARGET_ID 5
#define NS_PER_READ 20u

enum {
  READ_HOLDS_MIDWAY = 1,
  READ_HAS_BAD_PARITY = 2,
  READ_IS_SHORT = 3,
  READ_HANGS = 4,
  READ_SENDS_TOO_MUCH = 5,
  READ_REWINDS = 6
};

typedef enum { COMMAND = 2, DATA_IN = 1, DATA_OUT = 0, STATUS = 3, MESSAGE = 7 } phase;

/* --- the device, moved on by each look at the bus lines --- */

static struct {
  uint64_t now_ns;
  bool host_drives;
  uint32_t host_data;
  uint32_t host_control;

  enum { FREE, SELECTED, OFFER, ACKED } state;
  uint32_t lines;
  phase phase;
  uint32_t index;
  uint32_t length;
  uint8_t cdb[16];
  uint8_t fault;
  uint8_t status;
  bool has_rewound;
  uint8_t sense_key;
  uint8_t stored[BRIDGE_MAX_DATA_BYTES];
  uint8_t reply[BRIDGE_MAX_DATA_BYTES + 1];
} device;

static uint32_t is_held = 1;

static uint32_t with_parity(uint8_t byte) {
  uint32_t ones = (uint32_t)__builtin_popcount(byte);
  return byte | (ones % 2 == 0 ? SC_PICO_SCSI_LINE_PARITY : 0);
}

static void enter(phase next, uint32_t length) {
  device.phase = next;
  device.index = 0;
  device.length = length;
}

static uint32_t be24(const uint8_t* bytes) {
  return ((uint32_t)bytes[0] << 16) | ((uint32_t)bytes[1] << 8) | bytes[2];
}

static void start_reply(const void* bytes, uint32_t length, uint32_t asked) {
  if(length > asked) length = asked;
  memcpy(device.reply, bytes, length);
  enter(DATA_IN, length);
}

static void run_cdb(void) {
  const uint8_t* cdb = device.cdb;
  device.status = 0;
  device.fault = 0;
  device.has_rewound = false;
  switch(cdb[0]) {
    case 0x12: {
      uint8_t data[96] = {6, 0, 2, 2, 91};
      memcpy(data + 8, "IMACON  FlexTight Simul M333", 28);
      start_reply(data, sizeof data, cdb[4]);
      return;
    }
    case 0x03: {
      uint8_t data[18] = {0x70, 0, device.sense_key, 0, 0, 0, 0, 10};
      data[12] = device.sense_key != 0 ? 0x20 : 0;
      device.sense_key = 0;
      start_reply(data, sizeof data, cdb[4]);
      return;
    }
    case 0x3B:
      enter(DATA_OUT, be24(cdb + 6));
      return;
    case 0x3C:
      start_reply(device.stored, sizeof device.stored, be24(cdb + 6));
      return;
    case 0x28: {
      uint32_t asked = be24(cdb + 6);
      device.fault = cdb[1];
      for(uint32_t i = 0; i <= asked; i++)
        device.reply[i] = (uint8_t)(i * 7 + (i >> 8));
      uint32_t length = asked;
      if(device.fault == READ_IS_SHORT) length = asked / 3;
      if(device.fault == READ_SENDS_TOO_MUCH) length = asked + 1;
      enter(DATA_IN, length);
      return;
    }
    default:
      device.status = 2;
      device.sense_key = 5;
      enter(STATUS, 1);
  }
}

static uint32_t cdb_length(void) {
  return device.index > 0 && device.cdb[0] >= 0x20 ? 10 : 6;
}

static bool is_waiting(void) {
  if(device.phase != DATA_IN || device.index != device.length / 2) return false;
  if(device.fault == READ_HANGS) return true;
  return device.fault == READ_HOLDS_MIDWAY &&
         __atomic_load_n(&is_held, __ATOMIC_ACQUIRE) != 0;
}

static uint32_t offered_byte(void) {
  if(device.phase == STATUS) return with_parity(device.status);
  if(device.phase == MESSAGE)
    return with_parity(device.fault == READ_REWINDS && device.has_rewound == false
                         ? 0x03 /* restore pointers */
                         : 0x00 /* command complete */);
  uint32_t lines = with_parity(device.reply[device.index]);
  if(device.fault == READ_HAS_BAD_PARITY && device.index == device.length / 2)
    lines ^= SC_PICO_SCSI_LINE_PARITY;
  return lines;
}

static uint32_t phase_lines(void) {
  uint32_t lines = SC_PICO_SCSI_LINE_BSY;
  if((device.phase & 4) != 0) lines |= SC_PICO_SCSI_LINE_MSG;
  if((device.phase & 2) != 0) lines |= SC_PICO_SCSI_LINE_CD;
  if((device.phase & 1) != 0) lines |= SC_PICO_SCSI_LINE_IO | offered_byte();
  return lines;
}

static void after_byte(void) {
  device.index++;
  device.state = OFFER;
  if(device.phase == COMMAND) {
    if(device.index == cdb_length()) run_cdb();
    if(device.phase != COMMAND && device.phase != STATUS && device.length == 0)
      enter(STATUS, 1);
    return;
  }
  bool rewinds = device.fault == READ_REWINDS && device.has_rewound == false;
  if(rewinds && device.phase == DATA_IN && device.index == device.length / 2) {
    enter(MESSAGE, 1);
    return;
  }
  if(device.index < device.length) return;
  if(rewinds && device.phase == MESSAGE) {
    device.has_rewound = true;
    enter(DATA_IN, be24(device.cdb + 6));
  } else if(device.phase == DATA_IN || device.phase == DATA_OUT) {
    enter(STATUS, 1);
  } else if(device.phase == STATUS) {
    enter(MESSAGE, 1);
  } else {
    device.state = FREE;
  }
}

static void take_byte(void) {
  uint8_t byte = (uint8_t)device.host_data;
  if((device.phase & 1) != 0) return;
  if(device.host_drives == false || with_parity(byte) != device.host_data) abort();
  if(device.phase == COMMAND) device.cdb[device.index] = byte;
  if(device.phase == DATA_OUT) device.stored[device.index] = byte;
}

static void move_on(void) {
  bool sel = (device.host_control & SC_PICO_SCSI_LINE_SEL) != 0;
  bool ack = (device.host_control & SC_PICO_SCSI_LINE_ACK) != 0;
  switch(device.state) {
    case FREE:
      device.lines = 0;
      if(sel && device.host_drives && (device.host_data >> TARGET_ID & 1) != 0) {
        device.state = SELECTED;
        device.lines = SC_PICO_SCSI_LINE_BSY;
      }
      break;
    case SELECTED:
      if(sel) break;
      enter(COMMAND, 0);
      device.state = OFFER;
      break;
    case OFFER:
      device.lines = phase_lines();
      if(is_waiting()) break;
      device.lines |= SC_PICO_SCSI_LINE_REQ;
      if(ack == false) break;
      take_byte();
      device.lines &= ~SC_PICO_SCSI_LINE_REQ;
      device.state = ACKED;
      break;
    case ACKED:
      if(ack == false) after_byte();
      break;
  }
}

static uint32_t read_lines(void* context) {
  (void)context;
  /* A hung device: simulated time runs faster, so the timeouts end soon. */
  bool is_hung = device.fault == READ_HANGS && is_waiting();
  device.now_ns += is_hung ? 100 * NS_PER_READ : NS_PER_READ;
  move_on();
  return device.lines | (device.host_drives ? device.host_data : 0);
}
static void drive_data(void* context, uint32_t lines) {
  (void)context;
  if((device.lines & SC_PICO_SCSI_LINE_IO) != 0) abort();
  device.host_drives = true;
  device.host_data = lines;
}
static void release_data(void* context) {
  (void)context;
  device.host_drives = false;
}
static void drive_control(void* context, uint32_t lines) {
  (void)context;
  device.host_control = lines;
}
static uint32_t now_us(void* context) {
  (void)context;
  return (uint32_t)(device.now_ns / 1000);
}
static void delay_ns(void* context, uint32_t ns) {
  (void)context;
  device.now_ns += ns;
}

/* --- the two cores --- */

static bridge the_bridge;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t started = PTHREAD_COND_INITIALIZER;
static bool has_command = false;

static void start_command(bridge* b) {
  (void)b;
  pthread_mutex_lock(&lock);
  has_command = true;
  pthread_cond_signal(&started);
  pthread_mutex_unlock(&lock);
}

static void* run_commands(void* unused) {
  for(;;) {
    pthread_mutex_lock(&lock);
    while(has_command == false) pthread_cond_wait(&started, &lock);
    has_command = false;
    pthread_mutex_unlock(&lock);
    bridge_run_command(&the_bridge);
  }
  return unused;
}

static void read_all(uint8_t* bytes, size_t length) {
  while(length > 0) {
    ssize_t got = read(STDIN_FILENO, bytes, length);
    if(got <= 0) _exit(0);
    bytes += got;
    length -= (size_t)got;
  }
}

static bool has_input(int wait_ms) {
  struct pollfd in = {.fd = STDIN_FILENO, .events = POLLIN};
  return poll(&in, 1, wait_ms) > 0;
}

int main(void) {
  static const sc_pico_scsi_bus_ops bus = {
    NULL, read_lines, drive_data, release_data, drive_control, now_us, delay_ns, NULL};
  sc_pico_scsi_init(&bus);
  bridge_init(&the_bridge, "test", start_command);
  pthread_t core1;
  pthread_create(&core1, NULL, run_commands, NULL);

  uint8_t held_packet[BRIDGE_PACKET_BYTES];
  uint32_t held_length = 0;
  for(;;) {
    if(held_length > 0 && bridge_wants_input(&the_bridge)) {
      bridge_take_input(&the_bridge, held_packet, held_length);
      held_length = 0;
    }
    const uint8_t* piece = NULL;
    uint32_t length = bridge_next_piece(&the_bridge, &piece);
    if(length > 0) {
      if(write(STDOUT_FILENO, piece, length) != (ssize_t)length) return 1;
      bridge_piece_sent(&the_bridge);
      continue;
    }
    /* A packet that the bridge does not want yet stays on the bus, as with USB. */
    if(has_input(held_length > 0 ? 0 : 1) == false) continue;
    static uint8_t head[2];
    static bool has_head = false;
    if(has_head == false) read_all(head, sizeof head);
    has_head = true;
    if(head[0] == 'D') {
      if(held_length > 0) continue;
      read_all(held_packet, head[1]);
      held_length = head[1];
    }
    if(head[0] == 'R') bridge_reset(&the_bridge);
    if(head[0] == 'U') bridge_disconnected(&the_bridge);
    if(head[0] == 'R' || head[0] == 'U') held_length = 0;
    if(head[0] == 'G') __atomic_store_n(&is_held, 0u, __ATOMIC_RELEASE);
    has_head = false;
  }
}
