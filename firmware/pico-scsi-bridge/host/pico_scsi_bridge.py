#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Talks to the Pico SCSI bridge (PROTOCOL.md), as a library and as a command.

  pip install pyusb          (it also needs libusb: https://github.com/pyusb/pyusb)
  pico_scsi_bridge.py info
  pico_scsi_bridge.py find               asks each SCSI ID what it is
  pico_scsi_bridge.py inquiry 5
"""

import argparse
import struct
import sys
from dataclasses import dataclass

MAGIC = 0x31425346
PROTOCOL = 1
OP_COMMAND, OP_INFO = 1, 2
NONE, IN, OUT = 0, 1, 2
CHECK_PARITY = 1
DATA, STATUS, INFO = 1, 2, 3
OUTCOMES = {
    0: "ok",
    1: "no device answered",
    2: "timed out",
    3: "parity error",
    4: "the device moved more data than asked",
    5: "bus protocol error",
    6: "bad request",
    0x80: "bad header",
}
REQUEST = struct.Struct("<IIIIBBBBB3x16s")
CHUNK = struct.Struct("<BxHI")
STATUS_BODY = struct.Struct("<BBBBIIIBBBx32s")
INFO_BODY = struct.Struct("<III24s")


class BridgeError(Exception):
    """The bytes from the bridge make no sense. Reset it before the next request."""


@dataclass
class Result:
    outcome: int
    status: int
    last_message: int
    sense: bytes
    data: bytes
    transferred: int
    elapsed_us: int
    lines_at_end: int
    drain_check: int

    @property
    def ok(self):
        return self.outcome == 0 and self.status & 0x3E == 0

    def __str__(self):
        text = OUTCOMES.get(self.outcome, f"outcome {self.outcome}")
        if self.outcome != 1:
            text += f", status {self.status:02x}"
        return text + (f", sense {self.sense.hex(' ')}" if self.sense else "")


class Bridge:
    """`link` has write(bytes, timeout_s), read(timeout_s) -> bytes, b"" when nothing came in
    time, and reset()."""

    def __init__(self, link):
        self.link = link
        self.tag = 0
        self.buffer = b""
        self.reset()
        self.info = self._read_info()
        if self.info["protocol"] != PROTOCOL:
            raise BridgeError(f"the bridge speaks protocol {self.info['protocol']}")

    def reset(self):
        self.link.reset()
        while self.link.read(0.1):
            pass
        self.buffer = b""

    def _request(self, op, target=0, direction=NONE, cdb=b"", length=0, timeout_ms=0, flags=0):
        self.tag = self.tag % 0xFFFFFFFF + 1
        return REQUEST.pack(MAGIC, self.tag, length, timeout_ms, op, target, direction,
                            len(cdb), flags, cdb)

    def _take(self, count, timeout_s):
        while len(self.buffer) < count:
            more = self.link.read(timeout_s)
            if not more:
                raise BridgeError("no answer from the bridge")
            self.buffer += more
        taken, self.buffer = self.buffer[:count], self.buffer[count:]
        return taken

    def _chunk(self, timeout_s):
        kind, length, tag = CHUNK.unpack(self._take(CHUNK.size, timeout_s))
        if tag != self.tag:
            raise BridgeError(f"an answer to request {tag}, not {self.tag}")
        return kind, self._take(length, timeout_s)

    def _read_info(self):
        self.link.write(self._request(OP_INFO), 2)
        kind, body = self._chunk(2)
        if kind != INFO:
            raise BridgeError(f"chunk {kind}, not info")
        protocol, max_data, max_timeout, version = INFO_BODY.unpack(body)
        return {"protocol": protocol, "max_data": max_data, "max_timeout_ms": max_timeout,
                "version": version.rstrip(b"\0").decode()}

    def run(self, target, cdb, read=0, write=b"", timeout_s=30.0, check_parity=True):
        """Runs one command. The result says whether it worked; an exception means the bridge
        itself failed."""
        if read and write:
            raise ValueError("a SCSI command moves data one way")
        direction = IN if read else OUT if write else NONE
        self.link.write(self._request(OP_COMMAND, target, direction, cdb, read or len(write),
                                      int(timeout_s * 1000), CHECK_PARITY if check_parity else 0),
                        5)
        if write:
            self.link.write(write, 5)
        # The most the bridge takes: the command, its recovery, and REQUEST SENSE (PROTOCOL.md).
        patience = 2 * timeout_s + 30
        data = b""
        while True:
            kind, body = self._chunk(patience)
            if kind == DATA:
                data += body
                continue
            if kind != STATUS:
                raise BridgeError(f"chunk {kind} in an answer")
            (outcome, status, message, sense_length, transferred, elapsed, lines, drain, _, _,
             sense) = STATUS_BODY.unpack(body)
            if direction == IN and len(data) != transferred and outcome != 5:
                raise BridgeError(f"{len(data)} bytes came, not {transferred}")
            return Result(outcome, status, message, sense[:sense_length], data, transferred,
                          elapsed, lines, drain)


class UsbLink:
    VENDOR, PRODUCT, NAME = 0x1209, 0x0001, "Pico SCSI bridge"

    def __init__(self):
        import usb.core
        import usb.util

        self.usb = usb
        # The number is one that any private test may use, so the name decides.
        found = [d for d in usb.core.find(find_all=True, idVendor=self.VENDOR,
                                          idProduct=self.PRODUCT) if d.product == self.NAME]
        if not found:
            raise SystemExit("No Pico SCSI bridge found on USB.")
        self.device = found[0]
        usb.util.claim_interface(self.device, 0)

    def write(self, data, timeout_s):
        self.device.write(0x01, data, int(timeout_s * 1000))

    def read(self, timeout_s):
        try:
            return bytes(self.device.read(0x81, 16384, int(timeout_s * 1000)))
        except self.usb.core.USBTimeoutError:
            return b""

    def reset(self):
        self.device.ctrl_transfer(0x41, 1, 0, 0)


def inquiry(bridge, target):
    return bridge.run(target, bytes([0x12, 0, 0, 0, 96, 0]), read=96, timeout_s=3)


def describe(result):
    if not result.ok:
        return str(result)
    text = result.data[8:36].decode("latin-1")
    return f"type {result.data[0] & 0x1F}: {text[:8]!r} {text[8:24]!r} {text[24:28]!r}"


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("info", help="the bridge's version and limits")
    commands.add_parser("find", help="ask each SCSI ID what it is")
    one = commands.add_parser("inquiry", help="ask one SCSI ID what it is")
    one.add_argument("id", type=int, choices=range(7))
    arguments = parser.parse_args()

    bridge = Bridge(UsbLink())
    if arguments.command == "info":
        for name, value in bridge.info.items():
            print(f"{name}: {value}")
        return 0
    targets = range(7) if arguments.command == "find" else [arguments.id]
    found = False
    for target in targets:
        result = inquiry(bridge, target)
        found = found or result.ok
        print(f"ID {target}: {describe(result)}")
    return 0 if found else 1


if __name__ == "__main__":
    sys.exit(main())
