"""Drive Hasselblad/Imacon Flextight film scanners: linear 16-bit RGB as numpy arrays."""

from os import PathLike
from types import TracebackType
from typing import Any, Callable, Literal, Optional, Protocol, Sequence, Tuple, Union, final

import numpy as np
import numpy.typing as npt

__version__: str

#: The id of the simulated Flextight 848.
SIM_ID: str
#: The port a scanner host listens on unless told otherwise.
DEFAULT_PORT: int
#: The top 16-bit sample value: the scanner's 14-bit full scale (16383) shifted left by 2.
FULL_SCALE: int
#: Default white level for negatives: open light at 90 % of FULL_SCALE, so a clear base does
#: not clip.
NEGATIVE_WHITE_LEVEL: float
#: FlexColor's white level, the default for positives: open light at about 106 % of FULL_SCALE,
#: so the clearest film clips.
FLEXCOLOR_WHITE_LEVEL: float

PHASE_READING_HOLDER: str
PHASE_CALIBRATING: str
PHASE_SCANNING: str
PHASE_DONE: str
PHASE_DOWNLOADING_FIRMWARE: str

_Film = Literal["negative", "positive", "bw_negative", "bw_positive"]
#: Called as progress(fraction, phase); the fraction is 0..1 within the phase.
_Progress = Callable[[float, str], Any]

class _CancelFlag(Protocol):
    """Anything with is_set(), such as threading.Event."""

    def is_set(self) -> bool: ...

class FlextightError(Exception):
    """Base of every error this module raises."""

    #: The same call on the same session may well succeed.
    is_retryable: bool
    #: The session is unusable; open the scanner again.
    connection_lost: bool
    #: Turn the scanner off and on before opening it again.
    needs_power_cycle: bool
    #: The scanner's sense code (key << 8 | ASC), for errors the scanner reported.
    sense_code: Optional[int]
    #: Set only by Session.scan: the rows the scan read before it failed (its height is their
    #: count, its planned_rows the rows planned), or None. A remote scan hands rows back
    #: only when the host lost its scanner, not after a cancel or a network cut.
    partial: Optional[ScanResult]

class TransientScanError(FlextightError):
    """Retryable: the scanner was busy, or a sense error whose remedy is to scan again."""

class ScanCanceled(FlextightError):
    """The cancel flag was set, or the scan was stopped at the scanner. Not a failure."""

class ScannerDisconnected(FlextightError):
    """The connection is gone (unplugged, not responding, needs a power cycle), or for a
    session through a scanner host, the host could not be reached or the connection to it
    was lost. Open or connect again."""

class InvalidRequest(FlextightError):
    """The request cannot be scanned as given; the message says what to change."""

class FirmwareError(FlextightError):
    """The firmware files could not be read or loaded (or the session is through a scanner
    host, which loads its scanner's firmware itself)."""

class HostRefused(FlextightError):
    """The scanner host refused: a wrong secret or pairing code, another protocol version, or
    not a scanner host. The message says what to change."""

@final
class FrameInfo:
    """A frame (a holder's aperture). Width is across the drum, height along it."""

    #: Pass as Session.scan(frame=...). Matched ignoring case.
    name: str
    #: "35 mm", "Medium format", "Large format", "Slides", "Reflective" or "Other".
    group: str
    width_mm: float
    height_mm: float
    #: Scanned in reflected light.
    reflective: bool
    #: Resolutions a scan of this frame delivers without zoom, highest (native) first.
    dpis: list[float]

@final
class Capabilities:
    model: str
    frames: list[FrameInfo]
    #: Largest transmissive scan area, (width, height) in mm.
    max_area_mm: Tuple[float, float]
    #: Highest resolution with zoom=True.
    max_zoom_dpi: float
    films: list[_Film]
    #: A quick low-resolution pass over the whole frame (scan(preview=True)) is supported.
    prescan: bool

@final
class DeviceInfo:
    #: Pass to Session.open. Opaque.
    id: str
    vendor: str
    product: str
    model: str
    is_sim: bool
    #: The driver can scan with this model (only the 848 so far).
    supported: bool
    #: None for a model the driver cannot scan with.
    capabilities: Optional[Capabilities]

@final
class HolderDetection:
    kind: Literal["empty", "unreadable", "code"]
    #: The holder's code when kind == "code".
    code: Optional[int]
    #: The standard frame the code names; None for an empty drum, an unreadable strip or a
    #: code this driver does not know.
    frame: Optional[FrameInfo]

@final
class FirmwareState:
    scanner_os: Optional[int]
    file_os: Optional[int]
    scanner_main_fpga: int
    scanner_ccd_fpga: int
    main_fpga_needed: bool
    ccd_fpga_needed: bool
    #: A newer OS code: download it with flexctl (it reboots the scanner).
    os_needed: bool
    up_to_date: bool

@final
class ScanResult:
    """A finished scan.

    rgb is (height, width, 3) uint16, C-contiguous, linear in the light through the film,
    device RGB (no ICC profile). Values are the scanner's 14-bit samples shifted left by 2:
    0..FULL_SCALE (65532), multiples of 4. Open light (no film) lands at
    white_level * FULL_SCALE and clips above it.
    """

    rgb: npt.NDArray[np.uint16]
    width: int
    height: int
    #: Delivered resolution, which can differ from the one asked for.
    dpi: float
    model: str
    film: _Film
    #: The frame scanned.
    frame: str
    #: Where open light landed, as a fraction of FULL_SCALE.
    white_level: float
    #: Everything the driver recorded: plan, exposure, calibration reuse, serial, firmware.
    info: dict[str, Any]
    #: For a partial scan (an error's partial), the rows the whole scan would have had; None
    #: for a finished scan.
    planned_rows: Optional[int]

@final
class HostInfo:
    """A scanner host (flexctl serve --lan) found on the local network."""

    #: The name the host gave (flexctl serve --name, else the computer's name).
    name: str
    #: Its IP address; pass it with port to Session.connect or pair.
    address: str
    port: int
    #: It is in pairing mode now (flexctl serve --lan --pair).
    pairing: bool
    #: It speaks this module's network protocol.
    compatible: bool

def list_hosts(timeout: float = 2.0) -> list[HostInfo]:
    """Scanner hosts on the local network, listening for timeout seconds (mDNS).

    Releases the GIL while it listens.
    """

def pair(address: str, code: str, *, port: Optional[int] = None) -> str:
    """Pairs with the scanner host at address by the 8-digit code its console shows.

    Returns the host's secret for Session.connect; keep it. Raises HostRefused for a wrong
    code or a host that is not pairing.
    """

def list_devices(include_sim: bool = False) -> list[DeviceInfo]:
    """Every Flextight connected, plus a simulator of each supported model when include_sim (the 848's first).

    Raises FlextightError only when nothing was found and a transport could not be searched.
    """

@final
class Session:
    """An open connection to one scanner, held for as many scans as the host wants.

    The scanner is on this machine (Session.open) or on a scanner host (Session.connect); both
    have the same calls, results and exceptions. Calibration is reused between scans. Use as a
    context manager, or call close(). Methods that talk to the scanner release the GIL.
    """

    #: The device id this session was opened with (the address, for Session.connect).
    id: str
    #: The scanner host's address for a session through one; None for a local scanner.
    host: Optional[str]
    device: DeviceInfo
    capabilities: Capabilities
    #: "" when the scanner would not report one.
    serial: str
    #: e.g. "R185".
    firmware_revision: str
    closed: bool

    @staticmethod
    def open(id: str) -> Session:
        """Connects to the scanner list_devices reported as id (ScannerDisconnected if gone)."""

    @staticmethod
    def connect(address: str, secret: str, *, port: Optional[int] = None) -> Session:
        """Connects to the scanner on the scanner host at address (host or host:port, port
        DEFAULT_PORT unless given), with the host's secret (dashes and case do not matter).

        Raises HostRefused for a wrong secret, ScannerDisconnected when the host cannot be
        reached, TransientScanError when it serves another client. Firmware is the host's job:
        firmware_state and load_firmware raise FirmwareError on such a session.
        """

    @staticmethod
    def open_sim(
        *,
        speed: float = 0.0,
        empty_drum: bool = False,
        sense_errors: Optional[Sequence[Tuple[Optional[int], int]]] = None,
        unplug_after_reads: Optional[int] = None,
    ) -> Session:
        """A simulated Flextight 848. Test aid: the keyword arguments are unstable.

        speed: 0 is instant, 1 realistic. sense_errors: (SCSI opcode or None, sense code)
        pairs the scanner answers with, one per matching command after connecting.

        FLEXDRUM_SIM_STRIP, FLEXDRUM_SIM_HOLDER and FLEXDRUM_SIM_FOCUS_TILT apply as in
        flexctl. FLEXDRUM_SIM_IMAGE does not: this package cannot read scan files, so the
        simulator scans its test chart.
        """

    def close(self) -> None:
        """Closes the connection. Later calls raise FlextightError; closing again does nothing."""

    def __enter__(self) -> Session: ...
    def __exit__(
        self,
        ty: Optional[type[BaseException]],
        value: Optional[BaseException],
        tb: Optional[TracebackType],
    ) -> bool: ...
    def detect_holder(
        self, progress: Optional[_Progress] = None, cancel: Optional[_CancelFlag] = None
    ) -> HolderDetection:
        """Reads the code strip of the holder. Moves the drum; takes a few seconds."""

    def firmware_state(self, dir: Union[str, PathLike[str]]) -> FirmwareState:
        """Compares the scanner's firmware against OSCode.BIN, P3Main.bit, P3CCD.bit in dir."""

    def load_firmware(
        self, dir: Union[str, PathLike[str]], progress: Optional[_Progress] = None
    ) -> FirmwareState:
        """Loads the FPGA bitstreams from dir when the scanner's are older; the state after."""

    def scan(
        self,
        *,
        frame: Optional[str] = None,
        window: Optional[Tuple[float, float, float, float]] = None,
        window_mm: Optional[Tuple[float, float, float, float]] = None,
        dpi: Optional[float] = None,
        film: _Film = "negative",
        white_level: Optional[float] = None,
        zoom: bool = False,
        preview: bool = False,
        progress: Optional[_Progress] = None,
        cancel: Optional[_CancelFlag] = None,
    ) -> ScanResult:
        """Scans part of a frame into linear 16-bit RGB.

        frame: a FrameInfo.name; None reads the holder's code strip first.
        window: (left, top, right, bottom) as fractions 0..1 of the frame.
        window_mm: (left, top, width, height) in mm from the frame's top-left corner.
        dpi: the lowest of the frame's dpis that reaches it is delivered; None is native.
        white_level: where open light lands, as a fraction of FULL_SCALE; None is
            NEGATIVE_WHITE_LEVEL for negatives, FLEXCOLOR_WHITE_LEVEL for positives.
        zoom: zoom the optics to the window for more than the native resolution.
        preview: a quick low-resolution pass over the whole frame (window and dpi ignored).
        progress: called with the GIL held, at most once per percent while scanning.
        cancel: polled every 50 ms or so; when set, the scan stops with ScanCanceled.

        A scan that fails after rows arrived raises with them in the error's partial.
        """
