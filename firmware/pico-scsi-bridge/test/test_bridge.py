# SPDX-License-Identifier: GPL-2.0-or-later
"""The bridge, its bus code and the Python client against a simulated SCSI device."""

import os
import select
import subprocess
import sys
from pathlib import Path

import pytest

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE.parent / "host"))
import pico_scsi_bridge as host  # noqa: E402

ID = 5


class SimulatedLink:
    def __init__(self):
        self.process = subprocess.Popen([os.environ.get("BRIDGE_SIM", HERE / "bridge_sim")],
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)

    def send(self, kind, body=b""):
        self.process.stdin.write(kind + bytes([len(body)]) + body)

    def write(self, data, timeout_s):
        for at in range(0, len(data), 64):
            self.send(b"D", data[at:at + 64])

    def read(self, timeout_s):
        ready, _, _ = select.select([self.process.stdout], [], [], timeout_s)
        return os.read(self.process.stdout.fileno(), 16384) if ready else b""

    def reset(self):
        self.send(b"R")


@pytest.fixture
def bridge():
    link = SimulatedLink()
    yield host.Bridge(link)
    assert link.process.poll() is None, "the simulator crashed"
    link.process.kill()
    link.process.wait()


def read10(length, fault=0):
    return bytes([0x28, fault, 0, 0, 0, 0]) + length.to_bytes(3, "big") + b"\0"


def write_buffer(length):
    return bytes([0x3B, 1, 0, 0, 0, 0]) + length.to_bytes(3, "big") + b"\0"


def read_buffer(length):
    return bytes([0x3C, 1, 0, 0, 0, 0]) + length.to_bytes(3, "big") + b"\0"


def pattern(length):
    return bytes((i * 7 + (i >> 8)) & 0xFF for i in range(length))


def works(bridge):
    result = host.inquiry(bridge, ID)
    return result.ok and result.data[8:14] == b"IMACON" and len(result.data) == 96


def test_info(bridge):
    assert bridge.info == {"protocol": 1, "max_data": 128 * 1024, "max_timeout_ms": 3600000,
                           "version": "test"}


def test_inquiry_and_an_empty_id(bridge):
    assert works(bridge)
    assert host.inquiry(bridge, 2).outcome == 1
    assert works(bridge)


@pytest.mark.parametrize("length", [1, 55, 56, 57, 503, 504, 505, 4087, 4088, 4089, 11988,
                                    48000, 128 * 1024])
def test_read_lengths(bridge, length):
    result = bridge.run(ID, read10(length), read=length)
    assert result.ok and result.data == pattern(length)
    assert works(bridge)


@pytest.mark.parametrize("length", [1, 24, 64, 4096, 128 * 1024])
def test_write_and_read_back(bridge, length):
    data = os.urandom(length)
    assert bridge.run(ID, write_buffer(length), write=data).ok
    assert bridge.run(ID, read_buffer(length), read=length).data == data


def test_check_condition_brings_its_sense(bridge):
    result = bridge.run(ID, b"\xC0" + bytes(9))
    assert (result.outcome, result.status) == (0, 2)
    assert result.sense[2] == 5 and result.sense[12] == 0x20
    assert works(bridge)


def test_data_goes_on_to_the_computer_while_the_device_still_sends(bridge):
    length = 48000
    bridge.link.write(bridge._request(host.OP_COMMAND, ID, host.IN, read10(length, 1), length,
                                      3600000), 1)
    data = b""
    while len(data) < length // 2 - 600:
        kind, body = bridge._chunk(5)
        assert kind == host.DATA
        data += body
    bridge.link.send(b"G")
    while (chunk := bridge._chunk(5))[0] == host.DATA:
        data += chunk[1]
    assert chunk[0] == host.STATUS and data == pattern(length)


@pytest.mark.parametrize("fault, outcome, moved", [(2, 3, 9000), (3, 0, 3000), (5, 4, 9000)])
def test_faults_of_the_device(bridge, fault, outcome, moved):
    result = bridge.run(ID, read10(9000, fault), read=9000)
    assert (result.outcome, result.transferred, len(result.data)) == (outcome, moved, moved)
    assert works(bridge)


def test_parity_can_go_unchecked(bridge):
    result = bridge.run(ID, read10(9000, 2), read=9000, check_parity=False)
    assert result.ok and result.data == pattern(9000)


def test_a_device_that_takes_data_back_is_an_error(bridge):
    assert bridge.run(ID, read10(9000, 6), read=9000).outcome == 5
    assert works(bridge)


def test_timeout_reports_a_held_bus(bridge):
    result = bridge.run(ID, read10(9000, 4), read=9000, timeout_s=0.05)
    assert result.outcome == 2 and result.lines_at_end & 1 << 20


@pytest.mark.parametrize("change", [{"target": 7}, {"cdb": b""}, {"length": 128 * 1024 + 1},
                                    {"timeout_ms": 3600001}, {"length": 0}])
def test_bad_requests_are_refused(bridge, change):
    request = {"target": ID, "direction": host.IN, "cdb": read10(64), "length": 64, **change}
    bridge.link.write(bridge._request(host.OP_COMMAND, **request), 1)
    kind, body = bridge._chunk(2)
    assert kind == host.STATUS and body[0] == 6
    assert works(bridge)


def test_garbage_needs_a_reset(bridge):
    bridge.link.write(b"x" * 1000, 1)
    assert bridge._take(host.CHUNK.size + host.STATUS_BODY.size, 2)[host.CHUNK.size] == 0x80
    bridge.link.write(bridge._request(host.OP_INFO), 1)
    assert bridge.link.read(0.2) == b""
    bridge.reset()
    assert works(bridge)


@pytest.mark.parametrize("signal", [b"R", b"U"])
def test_reset_during_a_command(bridge, signal):
    length = 48000
    bridge.link.write(bridge._request(host.OP_COMMAND, ID, host.IN, read10(length, 1), length,
                                      3600000), 1)
    assert bridge.link.read(2)
    bridge.link.send(signal)
    while bridge.link.read(0.1):
        pass
    bridge.buffer = b""
    # The next request waits for the bus, and gets its own answer.
    bridge.link.write(bridge._request(host.OP_INFO), 1)
    assert bridge.link.read(0.2) == b""
    bridge.link.send(b"G")
    assert bridge._chunk(5)[0] == host.INFO
    assert works(bridge)


def test_reset_in_the_middle_of_a_write(bridge):
    bridge.link.write(bridge._request(host.OP_COMMAND, ID, host.OUT, write_buffer(4096), 4096, 0),
                      1)
    bridge.link.write(b"y" * 1000, 1)
    bridge.reset()
    assert works(bridge)
