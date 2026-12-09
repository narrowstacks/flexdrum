"""Sessions through a scanner host: `flexctl serve --sim` on localhost.

The host is the workspace's own flexctl (cargo build -p flexctl), found in the cargo target
folder or named by the FLEXCTL environment variable; the tests skip without one.
"""

import os
import re
import socket
import subprocess
import threading
import time
from pathlib import Path

import numpy as np
import pytest

import flextight

WINDOW_MM = (20.0, 20.0, 10.0, 8.0)
ROOT = Path(__file__).resolve().parents[3]


def flexctl():
    named = os.environ.get("FLEXCTL")
    if named:
        return named
    targets = [os.environ.get("CARGO_TARGET_DIR"), ROOT / "target"]
    for t in filter(None, targets):
        for profile in ("debug", "release"):
            exe = Path(t) / profile / ("flexctl.exe" if os.name == "nt" else "flexctl")
            if exe.exists():
                return str(exe)
    pytest.skip("no flexctl build: cargo build -p flexctl, or set FLEXCTL")


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Host:
    """A flexctl serve --sim process; its stderr lines are collected as they come."""

    def __init__(self, tmp_path, speed, pair=False):
        self.port = free_port()
        self.secret_file = tmp_path / f"secret-{self.port}"
        args = [flexctl(), "serve", "--sim", "--port", str(self.port)]
        args += ["--secret-file", str(self.secret_file)]
        if pair:
            args.append("--pair")
        env = dict(os.environ, FLEXDRUM_SIM_SPEED=str(speed))
        self.proc = subprocess.Popen(args, stderr=subprocess.PIPE, text=True, env=env)
        self.lines = []
        threading.Thread(target=self._read, daemon=True).start()
        self.wait_for("serves the simulator")

    def _read(self):
        for line in self.proc.stderr:
            self.lines.append(line)

    def wait_for(self, text, timeout=20.0):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for line in self.lines:
                if text in line:
                    return line
            assert self.proc.poll() is None, "".join(self.lines)
            time.sleep(0.02)
        raise AssertionError(f"the host never said {text!r}: {''.join(self.lines)}")

    @property
    def address(self):
        return f"127.0.0.1:{self.port}"

    @property
    def secret(self):
        return self.secret_file.read_text().strip()

    def stop(self):
        self.proc.terminate()
        self.proc.wait(10)


@pytest.fixture
def host(tmp_path):
    h = Host(tmp_path, speed=0)
    yield h
    h.stop()


@pytest.fixture
def remote(host):
    with flextight.Session.connect(host.address, host.secret) as s:
        yield s


def lowest_dpi(session):
    return next(f for f in session.capabilities.frames if f.name == "60x60").dpis[-1]


def test_a_remote_session_looks_like_a_local_one(remote, host):
    with flextight.Session.open_sim() as local:
        assert remote.host == host.address and local.host is None
        assert remote.device.is_sim and remote.device.model == "Flextight 848"
        assert remote.capabilities.model == local.capabilities.model
        assert [f.name for f in remote.capabilities.frames] == [
            f.name for f in local.capabilities.frames
        ]
        assert remote.serial == local.serial
        assert remote.firmware_revision == local.firmware_revision

        got, want = remote.detect_holder(), local.detect_holder()
        assert (got.kind, got.code, got.frame.name) == (want.kind, want.code, want.frame.name)


def test_a_remote_scan_matches_a_local_one(remote):
    with flextight.Session.open_sim() as local:
        args = dict(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(local), film="positive")
        calls = []
        a = remote.scan(progress=lambda f, p: calls.append((f, p)), **args)
        b = local.scan(**args)
    assert (a.width, a.height, a.dpi, a.frame, a.film) == (b.width, b.height, b.dpi, b.frame, b.film)
    assert a.white_level == b.white_level == flextight.FLEXCOLOR_WHITE_LEVEL
    assert a.rgb.dtype == np.uint16 and a.rgb.shape == (a.height, a.width, 3)
    assert np.array_equal(a.rgb, b.rgb), "the same pixels"
    assert a.info["plan"] == b.info["plan"]
    scanning = [f for f, p in calls if p == flextight.PHASE_SCANNING]
    assert scanning and scanning[-1] == 1.0


def test_a_remote_scan_without_a_frame_reads_the_holder(remote):
    scan = remote.scan(preview=True)
    assert scan.frame == "60x60 / 60x45" and scan.rgb.size > 0


def test_bad_requests_raise_invalid_request_before_reaching_the_host(remote):
    with pytest.raises(flextight.InvalidRequest):
        remote.scan(frame="60x60", window_mm=(60.0, 0.0, 10.0, 10.0))
    remote.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(remote))


def test_canceling_a_remote_scan(tmp_path):
    host = Host(tmp_path, speed=1.0)
    try:
        with flextight.Session.connect(host.address, host.secret) as s:
            cancel = threading.Event()

            def progress(_fraction, phase):
                if phase == flextight.PHASE_SCANNING:
                    cancel.set()

            t = time.monotonic()
            with pytest.raises(flextight.ScanCanceled) as e:
                s.scan(
                    frame="60x60",
                    window_mm=WINDOW_MM,
                    dpi=lowest_dpi(s),
                    progress=progress,
                    cancel=cancel,
                )
            assert not e.value.is_retryable and not e.value.connection_lost
            assert time.monotonic() - t < 30
            # The session scans again.
            s.scan(frame="60x60", window_mm=(20.0, 20.0, 2.0, 2.0), dpi=lowest_dpi(s))
    finally:
        host.stop()


def test_a_wrong_secret_is_refused_clearly(host):
    with pytest.raises(flextight.HostRefused, match="refused the secret") as e:
        flextight.Session.connect(host.address, "WRONG-SECRT-FOR22-THE33-HOST4")
    assert not e.value.is_retryable and not e.value.connection_lost
    with pytest.raises(flextight.InvalidRequest, match="secret"):
        flextight.Session.connect(host.address, "short")


def test_no_host_is_a_lost_connection():
    with pytest.raises(flextight.ScannerDisconnected) as e:
        flextight.Session.connect("127.0.0.1", "TEST1-SECRT-FOR22-THE33-HOST4", port=free_port())
    assert e.value.connection_lost


def test_firmware_is_the_hosts_job(remote, tmp_path):
    with pytest.raises(flextight.FirmwareError, match="host"):
        remote.firmware_state(tmp_path)


def test_closing_lets_the_host_serve_the_next_client(host):
    for _ in range(2):
        s = flextight.Session.connect(host.address, host.secret)
        s.close()
        assert s.closed
        with pytest.raises(flextight.FlextightError, match="closed"):
            s.detect_holder()


def test_pairing_by_code_gives_the_secret(tmp_path):
    host = Host(tmp_path, speed=0, pair=True)
    try:
        line = host.wait_for("Pairing code:")
        code = re.search(r"Pairing code: (\d{4} \d{4})", line).group(1)
        with pytest.raises(flextight.InvalidRequest):
            flextight.pair("127.0.0.1", "12", port=host.port)
        secret = flextight.pair("127.0.0.1", code, port=host.port)
        assert secret.replace("-", "") == host.secret.replace("-", "")
        with flextight.Session.connect("127.0.0.1", secret, port=host.port) as s:
            assert s.capabilities.model == "Flextight 848"
        # One code pairs once.
        with pytest.raises(flextight.HostRefused, match="not in pairing mode"):
            flextight.pair("127.0.0.1", code, port=host.port)
    finally:
        host.stop()


def test_list_hosts_returns_host_infos():
    hosts = flextight.list_hosts(timeout=0.2)
    assert isinstance(hosts, list)
    assert all(isinstance(h, flextight.HostInfo) and h.port > 0 for h in hosts)
    with pytest.raises(flextight.InvalidRequest):
        flextight.list_hosts(timeout=-1)
