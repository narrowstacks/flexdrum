//! Python bindings for [`flextight::api`], the driver's stable entry point, and for scanning
//! through a scanner host with [`flextight_remote`]: the `flextight` module. Built with maturin
//! (see `pyproject.toml`); the types are described in `flextight.pyi` and the README.
//!
//! Every call that talks to a scanner runs with the GIL released. Progress callbacks and the
//! cancel object are called with it held again, so a host's UI thread keeps running during a
//! scan.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use flextight::api::{self, Film, Observer, ScanSpec, Window};
use flextight::sim::{SimConfig, SimSpeed};
use flextight::{Error, ErrorKind};
use flextight_remote::discovery::Browser;
use flextight_remote::pairing::{self, PairingCode};
use flextight_remote::{Error as RemoteError, RemoteSession, Secret};
use numpy::ndarray::Array3;
use numpy::{IntoPyArray, PyArray3};
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;

create_exception!(
    flextight,
    FlextightError,
    PyException,
    "Base of every error this module raises."
);
create_exception!(
    flextight,
    TransientScanError,
    FlextightError,
    "A transient failure: the same call on the same session may well succeed."
);
create_exception!(
    flextight,
    ScanCanceled,
    FlextightError,
    "The cancel object was set, or the scan was stopped at the scanner. The session can scan again."
);
create_exception!(
    flextight,
    ScannerDisconnected,
    FlextightError,
    "The session is unusable: open the scanner again once it is back (after a power cycle when needs_power_cycle)."
);
create_exception!(
    flextight,
    InvalidRequest,
    FlextightError,
    "The request cannot be scanned as given; the message says what to change."
);
create_exception!(
    flextight,
    FirmwareError,
    FlextightError,
    "The firmware files could not be read or loaded."
);
create_exception!(
    flextight,
    HostRefused,
    FlextightError,
    "The scanner host refused: a wrong secret or pairing code, another protocol version, or not a scanner host."
);

/// A session's error, local or through a scanner host, as the matching Python exception with
/// its classification as attributes.
fn session_err(py: Python<'_>, e: flextight_remote::Error) -> PyErr {
    use flextight_remote::Error as R;
    let msg = e.to_string();
    let (retryable, lost) = (e.is_retryable(), e.connection_lost());
    let err = match e {
        R::Scanner(e) => return py_err(py, e),
        R::Busy(_) => TransientScanError::new_err(msg),
        R::Connection(_) => ScannerDisconnected::new_err(msg),
        R::Refused(_) => HostRefused::new_err(msg),
        R::Host(_) => FlextightError::new_err(msg),
    };
    let value = err.value(py);
    let _ = value.setattr("is_retryable", retryable);
    let _ = value.setattr("connection_lost", lost);
    err
}

/// The driver's error as the matching Python exception, with its classification as attributes.
fn py_err(py: Python<'_>, e: Error) -> PyErr {
    let msg = e.to_string();
    let err = match e.kind() {
        ErrorKind::Canceled => ScanCanceled::new_err(msg),
        ErrorKind::Transient => TransientScanError::new_err(msg),
        ErrorKind::ConnectionLost => ScannerDisconnected::new_err(msg),
        ErrorKind::InvalidRequest => InvalidRequest::new_err(msg),
        ErrorKind::Firmware => FirmwareError::new_err(msg),
        _ => FlextightError::new_err(msg),
    };
    let value = err.value(py);
    let code = match e {
        Error::Scanner { code } => Some(code),
        _ => None,
    };
    for (name, v) in [
        ("is_retryable", e.is_retryable()),
        ("connection_lost", e.connection_lost()),
        ("needs_power_cycle", e.needs_power_cycle()),
    ] {
        // Setting an attribute on a fresh exception instance cannot fail.
        let _ = value.setattr(name, v);
    }
    let _ = value.setattr("sense_code", code);
    err
}

/// A firmware folder that cannot be read is a firmware error, not a bare I/O one.
fn firmware_io(e: Error, dir: &std::path::Path) -> Error {
    match e {
        Error::Io(io) => Error::Firmware(format!("{}: {io}", dir.display())),
        e => e,
    }
}

fn invalid(msg: impl Into<String>) -> PyErr {
    InvalidRequest::new_err(msg.into())
}

/// An f32 as the float it prints as, so 211.45 reads 211.45 in Python, not 211.4499969.
fn float(x: f32) -> f64 {
    x.to_string().parse().unwrap_or(f64::from(x))
}

fn film_name(f: Film) -> &'static str {
    match f {
        Film::Negative => "negative",
        Film::Positive => "positive",
        Film::BwNegative => "bw_negative",
        Film::BwPositive => "bw_positive",
    }
}

fn parse_film(s: &str) -> PyResult<Film> {
    Film::ALL
        .into_iter()
        .find(|&f| film_name(f) == s)
        .ok_or_else(|| {
            invalid(format!(
                "unknown film {s:?}; expected negative, positive, bw_negative or bw_positive"
            ))
        })
}

/// How often a scan asks the cancel object: each ask takes the GIL, which a busy UI thread may
/// hold for a few ms.
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// The driver's [`Observer`] over a Python progress callback and cancel object. A callback or
/// `is_set` that raises cancels the scan, and the exception is raised from the call.
struct PyObserver {
    progress: Option<Py<PyAny>>,
    cancel: Option<Py<PyAny>>,
    last_poll: Cell<Option<Instant>>,
    canceled: Cell<bool>,
    error: RefCell<Option<PyErr>>,
}

impl PyObserver {
    fn new(progress: Option<Py<PyAny>>, cancel: Option<Py<PyAny>>) -> PyObserver {
        PyObserver {
            progress,
            cancel,
            last_poll: Cell::new(None),
            canceled: Cell::new(false),
            error: RefCell::new(None),
        }
    }

    /// The driver's result, or the callback's exception when one was raised.
    fn finish<T>(self, py: Python<'_>, r: Result<T, RemoteError>) -> PyResult<T> {
        if let Some(e) = self.error.into_inner() {
            return Err(e);
        }
        r.map_err(|e| session_err(py, e))
    }
}

impl Observer for PyObserver {
    fn progress(&mut self, fraction: f32, message: &str) {
        let Some(cb) = &self.progress else { return };
        if self.error.get_mut().is_some() {
            return;
        }
        let r = Python::attach(|py| cb.call1(py, (float(fraction), message)).map(drop));
        if let Err(e) = r {
            *self.error.get_mut() = Some(e);
        }
    }

    fn canceled(&self) -> bool {
        if self.canceled.get() || self.error.borrow().is_some() {
            return true;
        }
        let Some(cancel) = &self.cancel else {
            return false;
        };
        let now = Instant::now();
        if self
            .last_poll
            .get()
            .is_some_and(|t| now.duration_since(t) < CANCEL_POLL)
        {
            return false;
        }
        self.last_poll.set(Some(now));
        let set = Python::attach(|py| {
            cancel
                .call_method0(py, "is_set")
                .and_then(|v| v.bind(py).is_truthy())
        });
        match set {
            Ok(set) => {
                self.canceled.set(set);
                set
            }
            Err(e) => {
                *self.error.borrow_mut() = Some(e);
                true
            }
        }
    }
}

/// A frame (a holder's aperture) the model can scan. Lengths in mm: width across the drum,
/// height along it.
#[pyclass(module = "flextight", frozen, get_all)]
#[derive(Clone)]
struct FrameInfo {
    name: String,
    group: String,
    width_mm: f64,
    height_mm: f64,
    reflective: bool,
    dpis: Vec<f64>,
}

impl From<&api::FrameInfo> for FrameInfo {
    fn from(f: &api::FrameInfo) -> FrameInfo {
        FrameInfo {
            name: f.name.clone(),
            group: f.group.clone(),
            width_mm: float(f.width_mm),
            height_mm: float(f.height_mm),
            reflective: f.reflective,
            dpis: f.dpis.iter().copied().map(float).collect(),
        }
    }
}

#[pymethods]
impl FrameInfo {
    fn __repr__(&self) -> String {
        format!(
            "FrameInfo(name={:?}, {} x {} mm, dpis={:?})",
            self.name, self.width_mm, self.height_mm, self.dpis
        )
    }
}

/// What a model can do.
#[pyclass(module = "flextight", frozen, get_all)]
#[derive(Clone)]
struct Capabilities {
    model: String,
    frames: Vec<FrameInfo>,
    max_area_mm: (f64, f64),
    max_zoom_dpi: f64,
    films: Vec<&'static str>,
    prescan: bool,
}

impl From<&api::Capabilities> for Capabilities {
    fn from(c: &api::Capabilities) -> Capabilities {
        Capabilities {
            model: c.model.clone(),
            frames: c.frames.iter().map(FrameInfo::from).collect(),
            max_area_mm: (float(c.max_area_mm.0), float(c.max_area_mm.1)),
            max_zoom_dpi: float(c.max_zoom_dpi),
            films: c.films.iter().copied().map(film_name).collect(),
            prescan: c.prescan,
        }
    }
}

#[pymethods]
impl Capabilities {
    fn __repr__(&self) -> String {
        format!(
            "Capabilities(model={:?}, {} frames, max_area_mm={:?})",
            self.model,
            self.frames.len(),
            self.max_area_mm
        )
    }
}

/// A Flextight that `list_devices` found. Nothing is held open.
#[pyclass(module = "flextight", frozen, get_all)]
#[derive(Clone)]
struct DeviceInfo {
    id: String,
    vendor: String,
    product: String,
    model: String,
    is_sim: bool,
    supported: bool,
    capabilities: Option<Capabilities>,
}

impl From<&api::DeviceInfo> for DeviceInfo {
    fn from(d: &api::DeviceInfo) -> DeviceInfo {
        DeviceInfo {
            id: d.id.clone(),
            vendor: d.vendor.clone(),
            product: d.product.clone(),
            model: d.model.clone(),
            is_sim: d.is_sim,
            supported: d.supported,
            capabilities: d.capabilities().as_ref().map(Capabilities::from),
        }
    }
}

#[pymethods]
impl DeviceInfo {
    fn __repr__(&self) -> String {
        format!(
            "DeviceInfo(id={:?}, model={:?}, supported={})",
            self.id,
            self.model,
            if self.supported { "True" } else { "False" }
        )
    }
}

/// What reading the holder's code strip found.
#[pyclass(module = "flextight", frozen, get_all)]
struct HolderDetection {
    /// "empty", "unreadable" or "code".
    kind: &'static str,
    code: Option<u16>,
    frame: Option<FrameInfo>,
}

/// The scanner's firmware against the files in a firmware folder.
#[pyclass(module = "flextight", frozen, get_all)]
struct FirmwareState {
    scanner_os: Option<u16>,
    file_os: Option<u16>,
    scanner_main_fpga: u8,
    scanner_ccd_fpga: u8,
    main_fpga_needed: bool,
    ccd_fpga_needed: bool,
    os_needed: bool,
    up_to_date: bool,
}

impl From<api::FirmwareState> for FirmwareState {
    fn from(s: api::FirmwareState) -> FirmwareState {
        FirmwareState {
            up_to_date: s.up_to_date(),
            scanner_os: s.scanner_os,
            file_os: s.file_os,
            scanner_main_fpga: s.scanner_main_fpga,
            scanner_ccd_fpga: s.scanner_ccd_fpga,
            main_fpga_needed: s.main_fpga_needed,
            ccd_fpga_needed: s.ccd_fpga_needed,
            os_needed: s.os_needed,
        }
    }
}

/// A finished scan. `rgb` is height x width x 3 uint16, linear, device RGB: the scanner's
/// 14-bit values shifted left by 2, so 0..=65532, with open light at `white_level` of 65532.
#[pyclass(module = "flextight", frozen, get_all)]
struct ScanResult {
    rgb: Py<PyArray3<u16>>,
    width: u32,
    height: u32,
    dpi: f64,
    model: String,
    film: &'static str,
    frame: String,
    white_level: f64,
    /// Everything the driver recorded (plan, exposure, calibration, serial, firmware), as a dict.
    info: Py<PyAny>,
    /// For a partial scan (an error's `partial`), the rows the whole scan would have had; None
    /// for a finished scan.
    planned_rows: Option<u32>,
}

#[pymethods]
impl ScanResult {
    fn __repr__(&self) -> String {
        format!(
            "ScanResult({} x {} at {} dpi, film={:?}, frame={:?})",
            self.width, self.height, self.dpi, self.film, self.frame
        )
    }
}

impl ScanResult {
    /// A partial scan's rows, with the rows it planned.
    fn partial(py: Python<'_>, p: api::PartialScan) -> PyResult<ScanResult> {
        Ok(ScanResult {
            planned_rows: Some(p.planned_rows),
            ..ScanResult::new(py, p.scan)?
        })
    }

    fn new(py: Python<'_>, s: api::LinearScan) -> PyResult<ScanResult> {
        let (w, h) = (s.width as usize, s.height as usize);
        let info = serde_json::to_string(&s.info)
            .map_err(|e| FlextightError::new_err(format!("scan info: {e}")))?;
        let info = py.import("json")?.call_method1("loads", (info,))?;
        // The driver's buffer becomes the array's: no copy.
        let rgb = Array3::from_shape_vec((h, w, 3), s.data)
            .map_err(|e| FlextightError::new_err(format!("scan buffer: {e}")))?
            .into_pyarray(py);
        Ok(ScanResult {
            rgb: rgb.unbind(),
            width: s.width,
            height: s.height,
            dpi: float(s.dpi),
            model: s.model,
            film: film_name(s.film),
            frame: s.frame,
            white_level: float(s.white_level),
            info: info.unbind(),
            planned_rows: None,
        })
    }
}

fn relock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a session talks to: a scanner on this machine, or one on a scanner host.
enum Backend {
    Local(api::Session),
    Remote(RemoteSession),
}

impl Backend {
    fn detect_holder(
        &mut self,
        obs: &mut dyn Observer,
    ) -> Result<api::HolderDetection, RemoteError> {
        match self {
            Backend::Local(s) => Ok(s.detect_holder(obs)?),
            Backend::Remote(s) => s.detect_holder(obs),
        }
    }

    fn scan(
        &mut self,
        spec: &ScanSpec,
        obs: &mut dyn Observer,
    ) -> Result<api::LinearScan, flextight_remote::ScanError> {
        match self {
            Backend::Local(s) => s.scan(spec, obs).map_err(|e| e.map(Into::into)),
            Backend::Remote(s) => s.scan(spec, obs),
        }
    }

    /// The local session, for what only it does (firmware, which a scanner host loads itself).
    fn local(&mut self) -> Result<&mut api::Session, Error> {
        match self {
            Backend::Local(s) => Ok(s),
            Backend::Remote(_) => Err(Error::Firmware(
                "the scanner host loads its scanner's firmware; use flexctl on the host".into(),
            )),
        }
    }
}

/// A session held for one call; clears [`Session::busy`] when dropped.
struct Entered<'a> {
    session: MutexGuard<'a, Option<Backend>>,
    busy: &'a Mutex<Option<ThreadId>>,
}

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        *relock(self.busy) = None;
    }
}

/// Every Flextight connected, plus a simulator of each supported model when `include_sim`.
#[pyfunction]
#[pyo3(signature = (include_sim = false))]
fn list_devices(py: Python<'_>, include_sim: bool) -> PyResult<Vec<DeviceInfo>> {
    let found = py
        .detach(|| api::list_devices(include_sim))
        .map_err(|e| py_err(py, e))?;
    Ok(found.iter().map(DeviceInfo::from).collect())
}

/// An open connection to one scanner, on this machine or on a scanner host, held for as many
/// scans as the host program wants.
#[pyclass(module = "flextight", frozen)]
struct Session {
    /// None once closed. Locked only with the GIL released: a scan holds it while it calls
    /// back into Python.
    inner: Mutex<Option<Backend>>,
    /// The thread inside a call, so a callback that calls back into the session fails instead
    /// of deadlocking.
    busy: Mutex<Option<ThreadId>>,
    closed: AtomicBool,
    #[pyo3(get)]
    device: Py<DeviceInfo>,
    #[pyo3(get)]
    capabilities: Py<Capabilities>,
    #[pyo3(get)]
    serial: String,
    #[pyo3(get)]
    firmware_revision: String,
    /// The scanner host's address for a session through one; None for a local scanner.
    #[pyo3(get)]
    host: Option<String>,
}

impl Session {
    fn wrap(py: Python<'_>, s: api::Session) -> PyResult<Session> {
        Ok(Session {
            device: Py::new(py, DeviceInfo::from(s.device()))?,
            capabilities: Py::new(py, Capabilities::from(&s.capabilities()))?,
            serial: s.serial().to_owned(),
            firmware_revision: s.firmware_revision(),
            host: None,
            inner: Mutex::new(Some(Backend::Local(s))),
            busy: Mutex::new(None),
            closed: AtomicBool::new(false),
        })
    }

    /// A session through a scanner host. Its device is the host's scanner, its id the
    /// address connected to.
    fn wrap_remote(py: Python<'_>, s: RemoteSession) -> PyResult<Session> {
        let caps = Capabilities::from(s.capabilities());
        let name = s.scanner_name();
        let (vendor, product) = name.split_once(' ').unwrap_or(("", name));
        let device = DeviceInfo {
            id: s.address().to_owned(),
            vendor: vendor.to_owned(),
            product: product.to_owned(),
            model: caps.model.clone(),
            is_sim: s.simulated(),
            supported: true,
            capabilities: Some(caps.clone()),
        };
        Ok(Session {
            device: Py::new(py, device)?,
            capabilities: Py::new(py, caps)?,
            serial: s.serial().to_owned(),
            firmware_revision: s.firmware_revision().to_owned(),
            host: Some(s.address().to_owned()),
            inner: Mutex::new(Some(Backend::Remote(s))),
            busy: Mutex::new(None),
            closed: AtomicBool::new(false),
        })
    }

    /// Waits for the session (call with the GIL released). Fails on a call from inside a
    /// callback of a call already running on this thread.
    fn enter(&self) -> PyResult<Entered<'_>> {
        let me = std::thread::current().id();
        if *relock(&self.busy) == Some(me) {
            return Err(FlextightError::new_err(
                "the session is already in a call on this thread (from a progress or cancel callback?)",
            ));
        }
        let session = relock(&self.inner);
        *relock(&self.busy) = Some(me);
        Ok(Entered {
            session,
            busy: &self.busy,
        })
    }

    /// Runs `f` on the open session with the GIL released, reporting to `obs`.
    fn with<T: Send>(
        &self,
        py: Python<'_>,
        mut obs: PyObserver,
        f: impl FnOnce(&mut Backend, &mut PyObserver) -> Result<T, RemoteError> + Send,
    ) -> PyResult<T> {
        let r = py.detach(|| {
            let mut entered = self.enter()?;
            Ok::<_, PyErr>(entered.session.as_mut().map(|s| f(s, &mut obs)))
        })?;
        match r {
            Some(r) => obs.finish(py, r),
            None => Err(FlextightError::new_err("the session is closed")),
        }
    }
}

#[pymethods]
impl Session {
    /// Connects to the scanner `list_devices` reported as `id`.
    #[staticmethod]
    fn open(py: Python<'_>, id: &str) -> PyResult<Session> {
        let s = py
            .detach(|| api::Session::open(id))
            .map_err(|e| py_err(py, e))?;
        Session::wrap(py, s)
    }

    /// Connects to a simulated Flextight 848. Test aid; the keyword arguments are unstable.
    #[staticmethod]
    #[pyo3(signature = (*, speed = 0.0, empty_drum = false, sense_errors = None, unplug_after_reads = None))]
    fn open_sim(
        py: Python<'_>,
        speed: f32,
        empty_drum: bool,
        sense_errors: Option<Vec<(Option<u8>, u16)>>,
        unplug_after_reads: Option<u32>,
    ) -> PyResult<Session> {
        // No scan file loader here: FLEXDRUM_SIM_IMAGE leaves the test chart (documented).
        let mut config = SimConfig {
            speed: SimSpeed::new(speed),
            ..SimConfig::from_env(SimSpeed::INSTANT, None)
        };
        if empty_drum {
            config.holder = None;
        }
        let faults = config.faults.clone();
        let s = py
            .detach(|| api::Session::open_sim(config))
            .map_err(|e| py_err(py, e))?;
        // Played from the first command after connecting.
        for (op, code) in sense_errors.unwrap_or_default() {
            faults.sense(op, &[code]);
        }
        if let Some(n) = unplug_after_reads {
            faults.unplug_after(n);
        }
        Session::wrap(py, s)
    }

    /// Connects to the scanner on the scanner host at `address` (`flexctl serve` on the
    /// machine the scanner is attached to) with the host's secret, as `pair` or the host's
    /// console gave it.
    #[staticmethod]
    #[pyo3(signature = (address, secret, *, port = None))]
    fn connect(
        py: Python<'_>,
        address: &str,
        secret: &str,
        port: Option<u16>,
    ) -> PyResult<Session> {
        let secret = Secret::parse(secret).ok_or_else(|| {
            invalid(format!(
                "not a scanner host secret: it has at least {} letters and digits",
                flextight_remote::MIN_SECRET
            ))
        })?;
        let address = host_port(address, port);
        let s = py
            .detach(|| RemoteSession::connect(&address, &secret))
            .map_err(|e| session_err(py, e))?;
        Session::wrap_remote(py, s)
    }

    /// The device id this session was opened with.
    #[getter]
    fn id(&self) -> String {
        self.device.get().id.clone()
    }

    #[getter]
    fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// Closes the connection, after a call running on another thread ends. Further calls
    /// raise FlextightError; closing again does nothing.
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| {
            drop(self.enter()?.session.take());
            self.closed.store(true, Ordering::Relaxed);
            Ok(())
        })
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    fn __exit__(
        &self,
        py: Python<'_>,
        _ty: Option<Py<PyAny>>,
        _value: Option<Py<PyAny>>,
        _tb: Option<Py<PyAny>>,
    ) -> PyResult<bool> {
        self.close(py)?;
        Ok(false)
    }

    /// Reads the code strip of the holder in the scanner. Moves the drum; takes a few seconds.
    #[pyo3(signature = (progress = None, cancel = None))]
    fn detect_holder(
        &self,
        py: Python<'_>,
        progress: Option<Py<PyAny>>,
        cancel: Option<Py<PyAny>>,
    ) -> PyResult<HolderDetection> {
        let found = self.with(py, PyObserver::new(progress, cancel), |s, obs| {
            s.detect_holder(obs)
        })?;
        let (kind, code) = match found.detection {
            api::Detection::Empty => ("empty", None),
            api::Detection::Unreadable => ("unreadable", None),
            api::Detection::Code(c) => ("code", Some(c)),
        };
        Ok(HolderDetection {
            kind,
            code,
            frame: found.frame.as_ref().map(FrameInfo::from),
        })
    }

    /// Compares the scanner's firmware against the files in `dir`.
    fn firmware_state(&self, py: Python<'_>, dir: PathBuf) -> PyResult<FirmwareState> {
        let state = self.with(py, PyObserver::new(None, None), |s, _| {
            Ok(s.local()?
                .firmware_state(&dir)
                .map_err(|e| firmware_io(e, &dir))?)
        })?;
        Ok(state.into())
    }

    /// Loads the FPGA bitstreams from `dir` when the scanner's are older; returns the state after.
    #[pyo3(signature = (dir, progress = None))]
    fn load_firmware(
        &self,
        py: Python<'_>,
        dir: PathBuf,
        progress: Option<Py<PyAny>>,
    ) -> PyResult<FirmwareState> {
        let state = self.with(py, PyObserver::new(progress, None), |s, obs| {
            Ok(s.local()?
                .load_firmware(&dir, obs)
                .map_err(|e| firmware_io(e, &dir))?)
        })?;
        Ok(state.into())
    }

    /// Scans and returns linear 16-bit RGB. See the README for the arguments.
    #[pyo3(signature = (
        *,
        frame = None,
        window = None,
        window_mm = None,
        dpi = None,
        film = "negative",
        white_level = None,
        zoom = false,
        preview = false,
        progress = None,
        cancel = None,
    ))]
    #[allow(clippy::too_many_arguments)] // Python keyword arguments
    fn scan(
        &self,
        py: Python<'_>,
        frame: Option<String>,
        window: Option<(f32, f32, f32, f32)>,
        window_mm: Option<(f32, f32, f32, f32)>,
        dpi: Option<f32>,
        film: &str,
        white_level: Option<f32>,
        zoom: bool,
        preview: bool,
        progress: Option<Py<PyAny>>,
        cancel: Option<Py<PyAny>>,
    ) -> PyResult<ScanResult> {
        let window = match (window, window_mm) {
            (Some(_), Some(_)) => return Err(invalid("give window or window_mm, not both")),
            (Some((left, top, right, bottom)), None) => Window::Normalized {
                left,
                top,
                right,
                bottom,
            },
            (None, Some((left, top, width, height))) => Window::Mm {
                left,
                top,
                width,
                height,
            },
            (None, None) => Window::Whole,
        };
        let spec = ScanSpec {
            frame,
            window,
            dpi,
            film: parse_film(film)?,
            white_level,
            zoom,
            preview,
            autofocus: false,
        };
        // The scan's own failure stays inside `with`, so its rows come back with it.
        let scanned = self.with(py, PyObserver::new(progress, cancel), |s, obs| {
            Ok(s.scan(&spec, obs))
        })?;
        match scanned {
            Ok(scan) => ScanResult::new(py, scan),
            Err(e) => {
                let partial = e.partial.map(|p| ScanResult::partial(py, *p)).transpose()?;
                let err = session_err(py, e.error);
                err.value(py).setattr("partial", partial)?;
                Err(err)
            }
        }
    }

    fn __repr__(&self) -> String {
        let d = self.device.get();
        match &self.host {
            Some(h) => format!("Session(host={h:?}, model={:?})", d.model),
            None => format!("Session(id={:?}, model={:?})", d.id, d.model),
        }
    }
}

/// `address` with `port` added when given (IPv6 in brackets).
fn host_port(address: &str, port: Option<u16>) -> String {
    match port {
        None => address.to_owned(),
        Some(p) if address.contains(':') && !address.starts_with('[') => {
            format!("[{address}]:{p}")
        }
        Some(p) => format!("{address}:{p}"),
    }
}

/// A scanner host found on the local network.
#[pyclass(module = "flextight", frozen, get_all)]
struct HostInfo {
    /// The name the host gave (`flexctl serve --name`, else the computer's name).
    name: String,
    /// Its IP address; pass with `port` to `Session.connect` or `pair`.
    address: String,
    port: u16,
    /// It is in pairing mode now (`flexctl serve --lan --pair`).
    pairing: bool,
    /// It speaks this module's network protocol.
    compatible: bool,
}

#[pymethods]
impl HostInfo {
    fn __repr__(&self) -> String {
        format!(
            "HostInfo(name={:?}, address={:?}, port={})",
            self.name, self.address, self.port
        )
    }
}

/// Scanner hosts on the local network, listening for `timeout` seconds (mDNS).
#[pyfunction]
#[pyo3(signature = (timeout = 2.0))]
fn list_hosts(py: Python<'_>, timeout: f64) -> PyResult<Vec<HostInfo>> {
    if !(timeout.is_finite() && timeout >= 0.0) {
        return Err(invalid(format!("timeout {timeout} is not a duration")));
    }
    let hosts = py
        .detach(|| {
            let browser = Browser::start()?;
            std::thread::sleep(Duration::from_secs_f64(timeout));
            Ok::<_, String>(browser.hosts())
        })
        .map_err(|e| FlextightError::new_err(format!("searching the network: {e}")))?;
    Ok(hosts
        .into_iter()
        .filter_map(|h| {
            let (ip, port) = h.address.rsplit_once(':')?;
            Some(HostInfo {
                compatible: h.compatible(),
                name: h.name,
                address: ip.trim_start_matches('[').trim_end_matches(']').to_owned(),
                port: port.parse().ok()?,
                pairing: h.pairing,
            })
        })
        .collect())
}

/// Pairs with the scanner host at `address` by the code its console shows; returns the
/// secret to connect with from now on (keep it).
#[pyfunction]
#[pyo3(signature = (address, code, *, port = None))]
fn pair(py: Python<'_>, address: &str, code: &str, port: Option<u16>) -> PyResult<String> {
    let code = PairingCode::parse(code)
        .ok_or_else(|| invalid(format!("a pairing code is {} digits", pairing::CODE_DIGITS)))?;
    let address = host_port(address, port);
    let paired = py
        .detach(|| pairing::pair(&address, &code))
        .map_err(|e| session_err(py, flextight_remote::link_error(e)))?;
    Ok(paired.secret.display())
}

/// The package version as pip spells it: Cargo's "0.1.0-alpha.1" is PyPI's "0.1.0a1", as
/// maturin writes it in the wheel's metadata.
fn pep440(cargo: &str) -> String {
    let Some((release, pre)) = cargo.split_once('-') else {
        return cargo.to_string();
    };
    let (kind, n) = pre.split_once('.').unwrap_or((pre, "0"));
    let tag = match kind {
        "alpha" | "a" => "a",
        "beta" | "b" => "b",
        "rc" => "rc",
        _ => return cargo.to_string(),
    };
    format!("{release}{tag}{n}")
}

#[pymodule]
#[pyo3(name = "flextight")]
fn flextight_py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = m.py();
    m.add("__version__", pep440(env!("CARGO_PKG_VERSION")))?;
    m.add("SIM_ID", api::SIM_ID)?;
    m.add("FULL_SCALE", 65532u16)?;
    m.add("NEGATIVE_WHITE_LEVEL", float(api::NEGATIVE_WHITE_LEVEL))?;
    m.add("FLEXCOLOR_WHITE_LEVEL", float(api::FLEXCOLOR_WHITE_LEVEL))?;
    m.add("PHASE_READING_HOLDER", api::phase::READING_HOLDER)?;
    m.add("PHASE_CALIBRATING", api::phase::CALIBRATING)?;
    m.add("PHASE_SCANNING", api::phase::SCANNING)?;
    m.add("PHASE_DONE", api::phase::DONE)?;
    m.add(
        "PHASE_DOWNLOADING_FIRMWARE",
        api::phase::DOWNLOADING_FIRMWARE,
    )?;
    // Defaults for errors raised before the driver classified them (bad arguments, say).
    let base = py.get_type::<FlextightError>();
    for name in ["is_retryable", "connection_lost", "needs_power_cycle"] {
        base.setattr(name, false)?;
    }
    base.setattr("sense_code", py.None())?;
    base.setattr("partial", py.None())?;
    m.add("FlextightError", base)?;
    m.add("TransientScanError", py.get_type::<TransientScanError>())?;
    m.add("ScanCanceled", py.get_type::<ScanCanceled>())?;
    m.add("ScannerDisconnected", py.get_type::<ScannerDisconnected>())?;
    m.add("InvalidRequest", py.get_type::<InvalidRequest>())?;
    m.add("FirmwareError", py.get_type::<FirmwareError>())?;
    m.add("HostRefused", py.get_type::<HostRefused>())?;
    m.add("DEFAULT_PORT", flextight_remote::DEFAULT_PORT)?;
    m.add_function(wrap_pyfunction!(list_devices, m)?)?;
    m.add_function(wrap_pyfunction!(list_hosts, m)?)?;
    m.add_function(wrap_pyfunction!(pair, m)?)?;
    m.add_class::<HostInfo>()?;
    m.add_class::<Session>()?;
    m.add_class::<DeviceInfo>()?;
    m.add_class::<Capabilities>()?;
    m.add_class::<FrameInfo>()?;
    m.add_class::<HolderDetection>()?;
    m.add_class::<FirmwareState>()?;
    m.add_class::<ScanResult>()?;
    Ok(())
}
