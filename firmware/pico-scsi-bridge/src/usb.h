/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef USB_H
#define USB_H

#include "bridge.h"

void usb_start(bridge* bridge);
void usb_poll(void);

#endif
