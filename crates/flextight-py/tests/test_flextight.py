"""The Python bindings end to end on the simulated Flextight 848."""

import threading
import time

import numpy as np
import pytest

import flextight

# A 10 x 8 mm window inside the simulator's 60x60 frame.
WINDOW_MM = (20.0, 20.0, 10.0, 8.0)


def test_version_matches_the_installed_package():
    from importlib.metadata import version

    assert flextight.__version__ == version("flextight")


@pytest.fixture
def session():
    with flextight.Session.open_sim() as s:
        yield s


def lowest_dpi(session, frame="60x60"):
    info = next(f for f in session.capabilities.frames if f.name.lower().startswith(frame))
    return info.dpis[-1]


def test_list_devices_reports_the_simulator_only_when_asked():
    devices = flextight.list_devices(include_sim=True)
    sim = next(d for d in devices if d.is_sim)
    assert sim.id == flextight.SIM_ID
    assert (sim.vendor, sim.product, sim.model) == ("Imacon", "Flextight 848", "Flextight 848")
    assert sim.supported
    assert sim.capabilities is not None
    try:
        real = flextight.list_devices()
    except flextight.FlextightError:
        return  # no SCSI transport here (a CI runner, say)
    assert not any(d.is_sim for d in real)


def test_capabilities(session):
    caps = session.capabilities
    assert caps.model == "Flextight 848"
    assert caps.prescan
    assert set(caps.films) == {"negative", "positive", "bw_negative", "bw_positive"}
    w, h = caps.max_area_mm
    assert w > 200 and h > 200
    assert caps.max_zoom_dpi > max(f.dpis[0] for f in caps.frames) - 1
    six = next(f for f in caps.frames if f.name == "60x60")
    assert six.dpis[0] == 3200.0 and six.dpis == sorted(six.dpis, reverse=True)
    assert six.width_mm > 0 and six.height_mm > 0 and six.group
    listed = next(d for d in flextight.list_devices(include_sim=True) if d.is_sim)
    assert [f.name for f in listed.capabilities.frames] == [f.name for f in caps.frames]
    assert session.device.id == session.id == flextight.SIM_ID
    assert session.serial and session.firmware_revision


def test_detect_holder(session):
    holder = session.detect_holder()
    assert holder.kind == "code" and holder.code is not None
    assert holder.frame.name == "60x60 / 60x45"


def test_scan_is_linear_uint16_rgb_with_progress(session):
    dpi = lowest_dpi(session)
    calls = []
    scan = session.scan(
        window_mm=WINDOW_MM, dpi=dpi, film="positive", progress=lambda f, p: calls.append((f, p))
    )
    px = lambda mm: round(mm / 25.4 * dpi)  # noqa: E731
    assert (scan.width, scan.height) == (px(10.0), px(8.0))
    assert scan.rgb.shape == (scan.height, scan.width, 3)
    assert scan.rgb.dtype == np.uint16
    assert scan.rgb.flags["C_CONTIGUOUS"]
    assert scan.rgb.max() > 0 and scan.rgb.max() <= flextight.FULL_SCALE
    assert not (scan.rgb % 4).any(), "14-bit values shifted to 16"
    assert (scan.dpi, scan.model, scan.film) == (dpi, "Flextight 848", "positive")
    assert scan.frame == "60x60 / 60x45"
    assert scan.white_level == flextight.FLEXCOLOR_WHITE_LEVEL
    assert scan.info["plan"]["width"] == scan.width

    phases = [p for _, p in calls]
    for p in (
        flextight.PHASE_READING_HOLDER,
        flextight.PHASE_CALIBRATING,
        flextight.PHASE_SCANNING,
        flextight.PHASE_DONE,
    ):
        assert p in phases
    scanning = [f for f, p in calls if p == flextight.PHASE_SCANNING]
    assert scanning == sorted(scanning) and scanning[-1] == 1.0
    assert all(0.0 <= f <= 1.0 for f, _ in calls)


def test_negatives_default_to_headroom_and_white_level_overrides(session):
    dpi = lowest_dpi(session)
    neg = session.scan(frame="60x60", window_mm=WINDOW_MM, dpi=dpi)
    assert neg.film == "negative"
    assert neg.white_level == pytest.approx(flextight.NEGATIVE_WHITE_LEVEL)
    flex = session.scan(
        frame="60x60", window_mm=WINDOW_MM, dpi=dpi, white_level=flextight.FLEXCOLOR_WHITE_LEVEL
    )
    assert flex.info["white_target"] == 17406.0


def test_normalized_window_and_preview(session):
    scan = session.scan(frame="60x60", window=(0.25, 0.25, 0.5, 0.5), dpi=lowest_dpi(session))
    assert scan.width > 0 and scan.height > 0
    preview = session.scan(frame="60x60", preview=True)
    assert preview.frame == "60x60" and preview.rgb.size > 0


@pytest.mark.parametrize(
    "kwargs",
    [
        dict(frame="60x60", window=(0.1, 0.1, 0.5, 0.5), window_mm=WINDOW_MM),
        dict(frame="60x60", film="slide"),
        dict(frame="60x60", window_mm=(60.0, 0.0, 10.0, 10.0)),
        dict(frame="70x90"),
        dict(frame="60x60", white_level=0.0),
    ],
)
def test_bad_requests_raise_invalid_request(session, kwargs):
    with pytest.raises(flextight.InvalidRequest) as e:
        session.scan(**kwargs)
    assert not e.value.is_retryable and not e.value.connection_lost
    # The session is still usable.
    session.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(session))


def test_empty_drum_needs_a_frame():
    with flextight.Session.open_sim(empty_drum=True) as s:
        assert s.detect_holder().kind == "empty"
        with pytest.raises(flextight.InvalidRequest, match="no holder"):
            s.scan()


def test_cancel_from_another_thread_releases_the_gil():
    # Realistic speed: a scan takes seconds, long enough to cancel from outside.
    with flextight.Session.open_sim(speed=1.0) as s:
        cancel = threading.Event()
        outcome = {}

        def run():
            try:
                outcome["scan"] = s.scan(frame="60x60", window_mm=WINDOW_MM, cancel=cancel)
            except BaseException as e:  # noqa: BLE001
                outcome["error"] = e

        worker = threading.Thread(target=run)
        worker.start()
        # This thread keeps running Python while the worker scans.
        ticks, deadline = 0, time.monotonic() + 0.5
        while time.monotonic() < deadline:
            ticks += 1
        cancel.set()
        started = time.monotonic()
        worker.join(timeout=30)
        assert not worker.is_alive()
        assert ticks > 10_000, "the scan held the GIL"
        assert isinstance(outcome.get("error"), flextight.ScanCanceled), outcome
        assert time.monotonic() - started < 10
        assert not outcome["error"].is_retryable

    # Canceled before it starts; the session scans again afterwards.
    with flextight.Session.open_sim() as s:
        done = threading.Event()
        done.set()
        with pytest.raises(flextight.ScanCanceled):
            s.scan(frame="60x60", window_mm=WINDOW_MM, cancel=done)
        assert s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s)).rgb.size > 0


def test_a_raising_callback_stops_the_scan_and_propagates(session):
    def boom(fraction, phase):
        raise KeyError("from the callback")

    with pytest.raises(KeyError, match="from the callback"):
        session.scan(frame="60x60", window_mm=WINDOW_MM, progress=boom)
    assert session.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(session)).rgb.size > 0


def test_exception_classes():
    for cls in (
        flextight.TransientScanError,
        flextight.ScanCanceled,
        flextight.ScannerDisconnected,
        flextight.InvalidRequest,
        flextight.FirmwareError,
    ):
        assert issubclass(cls, flextight.FlextightError)
    assert issubclass(flextight.FlextightError, Exception)


# The first SCAN MODE (opcode 0xF0) of a scan is refused with a sense code.
SCAN_MODE = 0xF0


def test_sense_errors_map_by_remedy():
    # An unknown code says to scan again: retryable.
    with flextight.Session.open_sim(sense_errors=[(SCAN_MODE, 0x0999)]) as s:
        with pytest.raises(flextight.TransientScanError) as e:
            s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s))
        assert e.value.is_retryable and e.value.sense_code == 0x0999
        assert not e.value.connection_lost
        assert s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s)).rgb.size > 0
    # A switch error says to check the holder: not retryable, and not a disconnect.
    with flextight.Session.open_sim(sense_errors=[(SCAN_MODE, 0x0931)]) as s:
        with pytest.raises(flextight.FlextightError) as e:
            s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s))
        assert type(e.value) is flextight.FlextightError
        assert e.value.sense_code == 0x0931 and not e.value.is_retryable


@pytest.mark.parametrize(
    ("code", "cls"),
    [
        (0x09F0, flextight.ScanCanceled),  # stopped with the scanner's button
        (0x0999, flextight.TransientScanError),  # unknown: scan again
        (0x0400, flextight.ScannerDisconnected),  # hardware error: power cycle
        (0x0931, flextight.FlextightError),  # switch error: none of the above
    ],
)
def test_each_kind_of_scanner_error_raises_its_class(code, cls):
    # The class is a lookup on the driver's one classification, so it is the exact class.
    with flextight.Session.open_sim(sense_errors=[(SCAN_MODE, code)]) as s:
        with pytest.raises(flextight.FlextightError) as e:
            s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s))
        assert type(e.value) is cls, e.value
        assert e.value.sense_code == code


def test_unplug_maps_to_disconnected():
    with flextight.Session.open_sim(unplug_after_reads=1) as s:
        with pytest.raises(flextight.ScannerDisconnected) as e:
            s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s))
        assert e.value.connection_lost and not e.value.is_retryable
    with pytest.raises(flextight.ScannerDisconnected):
        flextight.Session.open("no-such-scanner")


def test_a_scan_that_loses_its_scanner_hands_back_the_rows_read():
    with flextight.Session.open_sim() as s:
        whole = s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s))
    with flextight.Session.open_sim(unplug_after_reads=2) as s:
        with pytest.raises(flextight.ScannerDisconnected) as e:
            s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s))
    partial = e.value.partial
    assert partial is not None
    assert 0 < partial.height < whole.height
    assert partial.planned_rows == partial.info["plan"]["lines"] == whole.height
    assert whole.planned_rows is None
    assert partial.rgb.shape == (partial.height, whole.width, 3)
    assert (partial.rgb == whole.rgb[: partial.height]).all()


def test_errors_without_rows_have_no_partial(session):
    with pytest.raises(flextight.InvalidRequest) as e:
        session.scan(frame="no-such-frame")
    assert e.value.partial is None
    with flextight.Session.open_sim(unplug_after_reads=0) as s:
        with pytest.raises(flextight.ScannerDisconnected) as e:
            s.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(s))
    assert e.value.partial is None


def test_firmware_folder_without_files_raises_firmware_error(session, tmp_path):
    with pytest.raises(flextight.FirmwareError):
        session.firmware_state(tmp_path)
    with pytest.raises(flextight.FirmwareError):
        session.load_firmware(tmp_path / "missing", progress=lambda f, p: None)


def test_closed_session():
    s = flextight.Session.open_sim()
    assert not s.closed
    s.close()
    s.close()
    assert s.closed
    with pytest.raises(flextight.FlextightError, match="closed"):
        s.scan(frame="60x60")
    # What was read at open stays readable.
    assert s.capabilities.model == "Flextight 848"


def test_a_callback_calling_back_into_the_session_fails_instead_of_deadlocking(session):
    def reenter(fraction, phase):
        session.close()

    with pytest.raises(flextight.FlextightError, match="already in a call"):
        session.scan(frame="60x60", window_mm=WINDOW_MM, progress=reenter)
    assert not session.closed
    assert session.scan(frame="60x60", window_mm=WINDOW_MM, dpi=lowest_dpi(session)).rgb.size > 0
