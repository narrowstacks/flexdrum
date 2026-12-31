/* SPDX-License-Identifier: GPL-2.0-or-later */
/* The USB side: one vendor interface with a bulk endpoint each way. It has its own small class
 * driver, because TinyUSB's vendor class sends at most one packet per turn of the main loop. */
#include "usb.h"

#include <pico/unique_id.h>
#include <string.h>

#include "device/usbd_pvt.h"
#include "tusb.h"

/* 1209:0001 is a pid.codes number for private tests. A release needs a number of its own. */
#define USB_VENDOR_ID 0x1209
#define USB_PRODUCT_ID 0x0001

#define ENDPOINT_OUT 0x01
#define ENDPOINT_IN 0x81
#define REQUEST_RESET 1
#define REQUEST_MICROSOFT 2
#define MICROSOFT_DESCRIPTOR_INDEX 7

static bridge* the_bridge;
static bool is_open;
static uint8_t packet[BRIDGE_PACKET_BYTES];

/* --- class driver --- */

static void driver_init(void) {}

static bool driver_deinit(void) { return true; }

static void driver_reset(uint8_t rhport) {
  (void)rhport;
  is_open = false;
  bridge_disconnected(the_bridge);
}

static uint16_t driver_open(uint8_t rhport,
                            const tusb_desc_interface_t* interface,
                            uint16_t max_length) {
  const uint16_t length =
    sizeof(tusb_desc_interface_t) + 2 * sizeof(tusb_desc_endpoint_t);
  TU_VERIFY(interface->bInterfaceClass == TUSB_CLASS_VENDOR_SPECIFIC, 0);
  TU_VERIFY(max_length >= length, 0);
  uint8_t out = 0;
  uint8_t in = 0;
  TU_ASSERT(usbd_open_edpt_pair(rhport, tu_desc_next(interface), 2,
                                TUSB_XFER_BULK, &out, &in),
            0);
  is_open = true;
  return length;
}

static bool driver_control(uint8_t rhport, uint8_t stage,
                           const tusb_control_request_t* request) {
  (void)rhport;
  (void)stage;
  (void)request;
  return false;
}

static bool driver_transferred(uint8_t rhport, uint8_t endpoint,
                               xfer_result_t result, uint32_t bytes) {
  (void)rhport;
  if(endpoint == ENDPOINT_IN)
    bridge_piece_sent(the_bridge);
  else if(result == XFER_RESULT_SUCCESS)
    bridge_take_input(the_bridge, packet, bytes);
  return true;
}

const usbd_class_driver_t* usbd_app_driver_get_cb(uint8_t* driver_count) {
  static const usbd_class_driver_t driver = {
    .name = "SCSI bridge",
    .init = driver_init,
    .deinit = driver_deinit,
    .reset = driver_reset,
    .open = driver_open,
    .control_xfer_cb = driver_control,
    .xfer_cb = driver_transferred,
    .sof = NULL,
  };
  *driver_count = 1;
  return &driver;
}

void usb_start(bridge* bridge) {
  the_bridge = bridge;
  tusb_init();
}

void usb_poll(void) {
  tud_task();
  if(is_open == false) return;
  if(bridge_wants_input(the_bridge) &&
     usbd_edpt_busy(0, ENDPOINT_OUT) == false)
    usbd_edpt_xfer(0, ENDPOINT_OUT, packet, sizeof packet);
  if(usbd_edpt_busy(0, ENDPOINT_IN)) return;
  const uint8_t* piece = NULL;
  uint32_t length = bridge_next_piece(the_bridge, &piece);
  if(length > 0)
    usbd_edpt_xfer(0, ENDPOINT_IN, (uint8_t*)(uintptr_t)piece,
                   (uint16_t)length);
}

/* --- descriptors --- */

enum {
  STRING_LANGUAGE,
  STRING_MANUFACTURER,
  STRING_PRODUCT,
  STRING_SERIAL
};

const uint8_t* tud_descriptor_device_cb(void) {
  static const tusb_desc_device_t device = {
    .bLength = sizeof(tusb_desc_device_t),
    .bDescriptorType = TUSB_DESC_DEVICE,
    .bcdUSB = 0x0210,
    .bDeviceClass = 0,
    .bDeviceSubClass = 0,
    .bDeviceProtocol = 0,
    .bMaxPacketSize0 = CFG_TUD_ENDPOINT0_SIZE,
    .idVendor = USB_VENDOR_ID,
    .idProduct = USB_PRODUCT_ID,
    .bcdDevice = 0x0100,
    .iManufacturer = STRING_MANUFACTURER,
    .iProduct = STRING_PRODUCT,
    .iSerialNumber = STRING_SERIAL,
    .bNumConfigurations = 1,
  };
  return (const uint8_t*)&device;
}

const uint8_t* tud_descriptor_configuration_cb(uint8_t index) {
  (void)index;
  static const uint8_t configuration[] = {
    TUD_CONFIG_DESCRIPTOR(1, 1, 0, TUD_CONFIG_DESC_LEN + TUD_VENDOR_DESC_LEN, 0,
                          250),
    TUD_VENDOR_DESCRIPTOR(0, STRING_PRODUCT, ENDPOINT_OUT, ENDPOINT_IN,
                          BRIDGE_PACKET_BYTES),
  };
  return configuration;
}

/* Tells Windows to use its own WinUSB driver, so that nobody has to install one. */
#define PAIR(c) (c), 0
#define PROPERTY_LENGTH 0x84
#define MICROSOFT_LENGTH (0x0A + 0x14 + PROPERTY_LENGTH)
static const uint8_t microsoft_descriptor[] = {
  U16_TO_U8S_LE(0x000A), U16_TO_U8S_LE(MS_OS_20_SET_HEADER_DESCRIPTOR),
  U32_TO_U8S_LE(0x06030000), U16_TO_U8S_LE(MICROSOFT_LENGTH),
  /* The compatible ID */
  U16_TO_U8S_LE(0x0014), U16_TO_U8S_LE(MS_OS_20_FEATURE_COMPATBLE_ID),
  'W', 'I', 'N', 'U', 'S', 'B', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
  /* DeviceInterfaceGUIDs, a list of one: {8B1B3F0E-52C7-4B0C-9C36-7D0E6A5F41D2} */
  U16_TO_U8S_LE(PROPERTY_LENGTH), U16_TO_U8S_LE(MS_OS_20_FEATURE_REG_PROPERTY),
  U16_TO_U8S_LE(0x0007), U16_TO_U8S_LE(0x002A),
  PAIR('D'), PAIR('e'), PAIR('v'), PAIR('i'), PAIR('c'), PAIR('e'), PAIR('I'),
  PAIR('n'), PAIR('t'), PAIR('e'), PAIR('r'), PAIR('f'), PAIR('a'), PAIR('c'),
  PAIR('e'), PAIR('G'), PAIR('U'), PAIR('I'), PAIR('D'), PAIR('s'), PAIR(0),
  U16_TO_U8S_LE(0x0050),
  PAIR('{'), PAIR('8'), PAIR('B'), PAIR('1'), PAIR('B'), PAIR('3'), PAIR('F'),
  PAIR('0'), PAIR('E'), PAIR('-'), PAIR('5'), PAIR('2'), PAIR('C'), PAIR('7'),
  PAIR('-'), PAIR('4'), PAIR('B'), PAIR('0'), PAIR('C'), PAIR('-'), PAIR('9'),
  PAIR('C'), PAIR('3'), PAIR('6'), PAIR('-'), PAIR('7'), PAIR('D'), PAIR('0'),
  PAIR('E'), PAIR('6'), PAIR('A'), PAIR('5'), PAIR('F'), PAIR('4'), PAIR('1'),
  PAIR('D'), PAIR('2'), PAIR('}'), PAIR(0), PAIR(0),
};
_Static_assert(sizeof microsoft_descriptor == MICROSOFT_LENGTH,
               "the lengths inside the descriptor");

const uint8_t* tud_descriptor_bos_cb(void) {
  static const uint8_t bos[] = {
    TUD_BOS_DESCRIPTOR(TUD_BOS_DESC_LEN + TUD_BOS_MICROSOFT_OS_DESC_LEN, 1),
    TUD_BOS_MS_OS_20_DESCRIPTOR(MICROSOFT_LENGTH, REQUEST_MICROSOFT),
  };
  return bos;
}

bool tud_vendor_control_xfer_cb(uint8_t rhport, uint8_t stage,
                                const tusb_control_request_t* request) {
  if(stage != CONTROL_STAGE_SETUP) return true;
  if(request->bRequest == REQUEST_MICROSOFT &&
     request->wIndex == MICROSOFT_DESCRIPTOR_INDEX)
    return tud_control_xfer(rhport, request,
                            (void*)(uintptr_t)microsoft_descriptor,
                            sizeof microsoft_descriptor);
  if(request->bRequest == REQUEST_RESET &&
     request->bmRequestType_bit.direction == TUSB_DIR_OUT &&
     request->wLength == 0) {
    bridge_reset(the_bridge);
    return tud_control_status(rhport, request);
  }
  return false;
}

const uint16_t* tud_descriptor_string_cb(uint8_t index, uint16_t language) {
  (void)language;
  static uint16_t descriptor[33];
  char serial[2 * PICO_UNIQUE_BOARD_ID_SIZE_BYTES + 1];
  const char* text = NULL;
  uint32_t count = 0;
  switch(index) {
    case STRING_LANGUAGE:
      descriptor[1] = 0x0409;
      count = 1;
      break;
    case STRING_MANUFACTURER:
      text = "Flexdrum";
      break;
    case STRING_PRODUCT:
      text = "Pico SCSI bridge";
      break;
    case STRING_SERIAL:
      pico_get_unique_board_id_string(serial, sizeof serial);
      text = serial;
      break;
    default:
      return NULL;
  }
  for(; text != NULL && text[count] != '\0' && count < 32; count++)
    descriptor[1 + count] = (uint8_t)text[count];
  descriptor[0] = (uint16_t)((TUSB_DESC_STRING << 8) | (2 * count + 2));
  return descriptor;
}
