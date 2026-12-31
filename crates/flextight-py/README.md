# flextight (Python)

Drive Hasselblad/Imacon Flextight film scanners from Python. Scans come back as linear 16-bit
RGB numpy arrays. The package wraps `flextight::api`, the stable entry point of Flexdrum's
MIT-licensed scanner driver, so it makes the same scans as Flexdrum's app and `flexctl`.

Status: an alpha. These bindings have so far run only against the driver's simulators, so do not
rely on them with a real scanner until they have been tested on one. The driver itself has scanned
with a real Flextight 848 and Flextight Photo; it runs the other models only in simulators. The
bindings cannot yet send a Photo, Precision or Progression the firmware that it needs each time it
is turned on.

## Install

Wheels are abi3 (CPython 3.9 or newer, one wheel per platform) for macOS universal2, Linux
x86_64 and aarch64 (manylinux), and Windows x64. From a checkout:

```sh
pip install maturin
maturin build --release -m crates/flextight-py/Cargo.toml   # or: maturin develop
```

The scanner also needs its FlexColor firmware files (`OSCode.BIN`, `P3Main.bit`, `P3CCD.bit`),
which this project cannot ship; see `Session.load_firmware`.

## Use

```python
import threading
import flextight

devices = flextight.list_devices()          # include_sim=True adds the simulators
with flextight.Session.open(devices[0].id) as s:
    caps = s.capabilities                    # frames with their dpis, max_area_mm, films
    holder = s.detect_holder()               # reads the holder's code strip once
    frame = holder.frame
    cancel = threading.Event()
    scan = s.scan(
        frame=frame.name,
        window=(0.1, 0.1, 0.9, 0.9),        # normalized (left, top, right, bottom)
        dpi=frame.dpis[1],
        film="negative",
        progress=lambda fraction, phase: print(f"{phase} {fraction:.0%}"),
        cancel=cancel,                       # set() it from another thread to stop
    )
    rgb = scan.rgb                           # (height, width, 3) uint16
```

`Session.open_sim()` opens a simulated 848, which is how the tests run without hardware. It reads
the same `FLEXDRUM_SIM_*` variables as `flexctl` except `FLEXDRUM_SIM_IMAGE`: the package cannot
read scan files, so the simulator scans its test chart.

## A scanner on another machine

A Flextight attached to another computer is scanned through Flexdrum's scanner host, `flexctl
serve`, running there (`--lan` to accept other machines and announce itself on the network,
`--pair` to show a pairing code). `Session.connect` returns the same `Session` as
`Session.open`: the same calls, results, progress, cancel and exceptions, so a program treats
both alike.

```python
import flextight

hosts = flextight.list_hosts(timeout=2.0)   # mDNS: HostInfo(name, address, port, pairing)
h = hosts[0]
# Once, while the host shows its code (flexctl serve --lan --pair); keep the secret.
secret = flextight.pair(h.address, "1234 5678", port=h.port)

with flextight.Session.connect(h.address, secret, port=h.port) as s:
    print(s.host, s.capabilities.model)
    scan = s.scan(frame="60x60", window=(0.1, 0.1, 0.9, 0.9), dpi=1600)
```

The secret can also be read from the host's console or its secret file. The scan travels
encrypted and authenticated by the secret; the pixels are the same as a local scan's. The host
serves one client at a time (`TransientScanError` while it serves another), loads the scanner's
firmware itself (`firmware_state` and `load_firmware` raise `FirmwareError` on a remote
session), and a lost network connection raises `ScannerDisconnected`: connect again.

## The data

`ScanResult.rgb` is C-contiguous `(height, width, 3)` uint16, handed over from Rust without a
copy. It is:

- **Linear** in the light through the film, and **device RGB**: no ICC profile is applied, and
  none is returned.
- **14-bit, shifted to 16**: the scanner's samples `<< 2`, so values run 0 to
  `flextight.FULL_SCALE` (65532) in steps of 4.
- **Calibrated to `white_level`**: open light (no film) lands at
  `scan.white_level * FULL_SCALE` and clips above it. Negatives default to
  `NEGATIVE_WHITE_LEVEL` (0.9), so a clear film base stays below full scale and can be measured
  for inversion. Positives default to `FLEXCOLOR_WHITE_LEVEL` (about 1.06), as FlexColor scans
  them, which clips the clearest film. Pass `white_level=` to choose.

`scan.dpi` is the resolution delivered, which can differ from the one asked for: a frame
scans at the lowest of its `FrameInfo.dpis` that reaches the request (`zoom=True` goes higher).
`scan.info` is a dict of everything the driver recorded (plan, exposure, calibration reuse,
serial, firmware).

## Threads, progress and cancel

Every call that talks to the scanner releases the GIL, so a UI keeps running. `progress` is
called as `progress(fraction, phase)` with the GIL held; the fraction is 0 to 1 within each
phase (`PHASE_READING_HOLDER`, `PHASE_CALIBRATING`, `PHASE_SCANNING`, `PHASE_DONE`), and
scanning reports at most once per percent. `cancel` is any object with `is_set()`, such as a
`threading.Event`; it is polled about every 50 ms. An exception raised by either one stops the
scan and is raised from `scan()`.

A session may be shared between threads: calls on it run one at a time, and `close()` waits
for a running call. A callback that calls back into its own session raises instead of
deadlocking.

## Errors

Every error derives from `FlextightError`, which carries `is_retryable`, `connection_lost`,
`needs_power_cycle` and `sense_code` (the scanner's code, when it reported one).
The class is the driver's classification of the error (`flextight::Error::kind`): a cancel
first, then a retryable error, then a lost connection, then the rest.

| Exception | Meaning |
|---|---|
| `TransientScanError` | Retryable: repeat the same call on the same session. |
| `ScanCanceled` | The cancel flag was set, or the scan was stopped at the scanner. The session scans again. |
| `ScannerDisconnected` | The session is unusable. Open the scanner again once it is back (power cycle first when `needs_power_cycle`). |
| `InvalidRequest` | The arguments cannot be scanned (window outside the frame, unknown frame or film, empty drum). |
| `FirmwareError` | The firmware folder is missing files or could not be loaded. |
| `HostRefused` | A scanner host refused: wrong secret or pairing code, another protocol version, or not a scanner host. |
| `FlextightError` | Anything else; fails this call only. |

A scan that fails after rows arrived (a lost cable, a cancel) keeps them: the error's `partial`
is a `ScanResult` of the rows received (`partial.height` of `partial.planned_rows`
planned), else `None`. Keeping or dropping them is up to you. Through a scanner host, rows come
back only when the host lost its scanner; a remote cancel or a lost network connection has none.

## A NegPy backend

[NegPy](https://github.com/marcinz606/NegPy)'s `ScannerBackend` maps onto this module almost
one to one. A sketch of the parts that touch `flextight`:

```python
import flextight
from negpy.infrastructure.scanners.base import (
    ScannerCapabilities, ScannerDevice, ScannerUnavailable, TransientScanError,
)
from negpy.infrastructure.scanners.params import ScanMode
from negpy.infrastructure.scanners.result import ScanResult

FILMS = {"negative": "negative", "mono": "bw_negative", "positive": "positive",
         "kodachrome": "positive"}

def caps_for(c: flextight.Capabilities) -> ScannerCapabilities:
    transmissive = [f for f in c.frames if not f.reflective]
    return ScannerCapabilities(
        ir_channel=False,
        supported_dpi=tuple(sorted({int(d) for f in transmissive for d in f.dpis})),
        supported_depths=(16,),
        sources=(ScanMode.NEGATIVE, ScanMode.POSITIVE),
        max_area_mm=c.max_area_mm,
        prescan=c.prescan,
        film_types=tuple(FILMS),
    )

class FlextightBackend:
    def __init__(self):
        self._sessions: dict[str, flextight.Session] = {}

    def list_devices(self):
        return [ScannerDevice(d.id, d.vendor, d.model, caps_for(d.capabilities))
                for d in flextight.list_devices() if d.supported]

    def scan(self, device_id, params, progress, cancel):
        s = self._sessions.get(device_id) or self._sessions.setdefault(
            device_id, flextight.Session.open(device_id))
        try:
            r = s.scan(window=params.window, dpi=params.dpi, film=FILMS[params.film_type],
                       progress=progress, cancel=cancel)
        except flextight.TransientScanError as e:
            raise TransientScanError(str(e)) from e
        except flextight.ScannerDisconnected:
            self._sessions.pop(device_id).close()
            raise
        return ScanResult(rgb=r.rgb, ir=None, dpi=round(r.dpi), device_model=r.model)
```

The rest of an adapter is sessions (`open_session` returning a wrapper whose `eject()` returns
False: the Flextight protocol has no eject command), naming the frame from `detect_holder()`
once per holder, and translating messages.

A networked scanner fits the same backend: list the hosts next to the local devices, keep the
paired secrets in NegPy's settings, and open a `Session.connect` where the local one opens
`Session.open`. Everything after that is unchanged.

```python
import flextight

class FlextightBackend:
    def __init__(self, secrets: dict[str, str]):   # host name -> secret from pair()
        self._secrets = secrets
        self._hosts: dict[str, flextight.HostInfo] = {}
        self._sessions: dict[str, flextight.Session] = {}

    def list_devices(self):
        local = [ScannerDevice(d.id, d.vendor, d.model, caps_for(d.capabilities))
                 for d in flextight.list_devices() if d.supported]
        self._hosts = {f"host:{h.name}": h for h in flextight.list_hosts(timeout=1.0)
                       if h.compatible and h.name in self._secrets}
        remote = [ScannerDevice(id, "Flexdrum host", h.name, None)
                  for id, h in self._hosts.items()]
        return local + remote

    def _open(self, device_id: str) -> flextight.Session:
        h = self._hosts.get(device_id)
        if h is None:
            return flextight.Session.open(device_id)
        return flextight.Session.connect(h.address, self._secrets[h.name], port=h.port)

    def scan(self, device_id, params, progress, cancel):
        s = self._sessions.get(device_id) or self._sessions.setdefault(
            device_id, self._open(device_id))
        ...                                          # as above
```

The remote device's capabilities are known once connected (`s.capabilities`); a pairing dialog
calls `flextight.pair(h.address, code, port=h.port)` for a host whose `pairing` is true.

## License

MIT, like the `flextight`, `flextight-transport` and `flextight-remote` crates it wraps.
