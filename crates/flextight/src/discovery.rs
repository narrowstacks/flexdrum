//! Finding scanners. A [`ScannerSource`] reports the Flextights it can reach as [`Candidate`]s;
//! [`discover`] asks several sources at once and keeps each source's failure next to the
//! scanners the others found.
//!
//! Sources: [`ScsiSource`] (the OS SCSI targets, identified by INQUIRY), [`SimSource`] (the
//! simulated 848) and [`ReplaySource`] (a session recorded on a real scanner, played back). A
//! network source is planned.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use flextight_transport::{self as transport, DataPhase, DeviceInfo, Prompt, Rescan, ScsiDevice};

use crate::cdb;
use crate::model::{Inquiry, Model, Protocol};
use crate::scanner::Scanner;
use crate::sim::SimConfig;
use crate::trace::{self, Replay};
use crate::{Error, Result};

type Opener = dyn Fn() -> Result<Scanner> + Send + Sync;
type DeviceOpener = dyn Fn() -> Result<Box<dyn ScsiDevice>> + Send + Sync;

/// A scanner a source found. Cheap to clone; nothing is held open until [`Candidate::open`].
#[derive(Clone)]
pub struct Candidate {
    pub model: Model,
    /// Vendor and product as the scanner reports them, e.g. "Imacon Flextight 848".
    pub name: String,
    /// The source's handle for it (the transport's device id for SCSI, "sim" for the simulator).
    pub id: String,
    pub simulated: bool,
    open: Arc<Opener>,
    /// The bare device, for [`Candidate::open_recorded`].
    device: Option<Arc<DeviceOpener>>,
}

impl Candidate {
    pub fn new(
        model: Model,
        name: impl Into<String>,
        id: impl Into<String>,
        simulated: bool,
        open: impl Fn() -> Result<Scanner> + Send + Sync + 'static,
    ) -> Candidate {
        Candidate {
            model,
            name: name.into(),
            id: id.into(),
            simulated,
            open: Arc::new(open),
            device: None,
        }
    }

    /// The model, unless the scanner tells only its family: some do until they have firmware.
    pub fn exact_model(&self) -> Option<Model> {
        let guess =
            self.model.protocol() == Protocol::One && Model::from_name(&self.name).is_none();
        (!guess).then_some(self.model)
    }

    /// A candidate that opens `device`, so its commands can also be recorded.
    pub fn of_device(
        model: Model,
        name: impl Into<String>,
        id: impl Into<String>,
        simulated: bool,
        device: impl Fn() -> Result<Box<dyn ScsiDevice>> + Send + Sync + 'static,
    ) -> Candidate {
        let device: Arc<DeviceOpener> = Arc::new(device);
        let opener = device.clone();
        Candidate {
            device: Some(device),
            ..Candidate::new(model, name, id, simulated, move || Scanner::open(opener()?))
        }
    }

    /// Connects. A model this driver does not support yet fails here, not in discovery.
    pub fn open(&self) -> Result<Scanner> {
        (self.open)()
    }

    /// Connects with every command recorded into `dir` (created if missing): `trace.jsonl` and
    /// `trace.bin`, as a bring-up bundle has them ([`crate::trace`]). Not read-only: scanning
    /// sends commands that set the scanner up. `note` heads the trace.
    pub fn open_recorded(&self, dir: &Path, note: &str) -> Result<Scanner> {
        let device = self.device.as_ref().ok_or_else(|| {
            Error::Unsupported(format!("the commands of {} cannot be recorded", self.name))
        })?;
        record(device()?, dir, note)
    }
}

/// Opens `device` with every command recorded into `dir`.
fn record(device: Box<dyn ScsiDevice>, dir: &Path, note: &str) -> Result<Scanner> {
    let rec = std::fs::create_dir_all(dir)
        .and_then(|()| trace::Recorder::create(device, dir, false))
        .map_err(|e| {
            let what = format!(
                "cannot record the scanner's commands into {}",
                dir.display()
            );
            std::io::Error::new(e.kind(), format!("{what}: {e}"))
        })?;
    rec.note(note);
    Scanner::open(rec.device())
}

impl fmt::Debug for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Candidate")
            .field("model", &self.model)
            .field("name", &self.name)
            .field("id", &self.id)
            .field("simulated", &self.simulated)
            .finish_non_exhaustive()
    }
}

/// Why a source, or one device in it, could not be searched.
#[derive(Debug)]
pub struct SourceError {
    /// The source, plus the device when only one device failed, e.g. "SCSI Imacon Flextight 848".
    pub source: String,
    pub error: Error,
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.source, self.error)
    }
}

/// Somewhere scanners can be found.
pub trait ScannerSource: Send + Sync {
    /// Every scanner found, and an error for anything that could not be searched. A source that
    /// fails as a whole returns just its error.
    fn find(&self) -> Vec<std::result::Result<Candidate, SourceError>>;
}

/// What [`discover`] found.
#[derive(Debug, Default)]
pub struct Discovery {
    pub candidates: Vec<Candidate>,
    pub errors: Vec<SourceError>,
    /// The bus search of [`discover_rescanning`], when nothing was found without it.
    pub rescan: Option<Rescan>,
}

/// Asks each source in turn.
pub fn discover(sources: &[&dyn ScannerSource]) -> Discovery {
    let mut d = Discovery::default();
    for r in sources.iter().flat_map(|s| s.find()) {
        match r {
            Ok(c) => d.candidates.push(c),
            Err(e) => d.errors.push(e),
        }
    }
    d
}

/// The scanners on this computer. When there are none, the OS searches its SCSI buses for one that
/// was turned on after the computer ([`transport::rescan`]), and this looks again. That can take
/// some seconds, so it is for a search that a person waits for, not for frequent polling.
pub fn discover_rescanning(prompt: Prompt) -> Discovery {
    rescan_if_none(|| discover(&[&ScsiSource]), || transport::rescan(prompt))
}

fn rescan_if_none(look: impl Fn() -> Discovery, rescan: impl FnOnce() -> Rescan) -> Discovery {
    let first = look();
    // A scanner that is there but does not open is not a missing one.
    if !(first.candidates.is_empty() && first.errors.is_empty()) {
        return first;
    }
    let did = rescan();
    log::info!("no scanner found, SCSI bus search: {did:?}");
    let found = if did == Rescan::Done { look() } else { first };
    Discovery {
        rescan: Some(did),
        ..found
    }
}

/// The SCSI targets the OS reports, kept when their INQUIRY names a Flextight. Probing sends
/// only INQUIRY.
#[derive(Clone, Copy, Debug, Default)]
pub struct ScsiSource;

impl ScannerSource for ScsiSource {
    fn find(&self) -> Vec<std::result::Result<Candidate, SourceError>> {
        let devices = match transport::enumerate() {
            Ok(d) => d,
            Err(e) => {
                return vec![Err(SourceError {
                    source: "SCSI".into(),
                    error: e.into(),
                })];
            }
        };
        devices
            .into_iter()
            .filter_map(|info| {
                let found = transport::open(&info)
                    .map_err(Error::from)
                    .and_then(|mut dev| probe(dev.as_mut()));
                match found {
                    Ok(Some((model, inquiry))) => Some(Ok(scsi_candidate(info, model, &inquiry))),
                    Ok(None) => None,
                    // Other devices may refuse to open; only a Flextight is worth reporting.
                    Err(error) if looks_like_flextight(&info) => Some(Err(SourceError {
                        source: format!("SCSI {} {}", info.vendor, info.product),
                        error,
                    })),
                    Err(e) => {
                        log::debug!("skipping {} {} {}: {e}", info.id, info.vendor, info.product);
                        None
                    }
                }
            })
            .collect()
    }
}

fn scsi_candidate(info: DeviceInfo, model: Model, inquiry: &Inquiry) -> Candidate {
    let name = format!("{} {}", inquiry.vendor(), inquiry.product());
    let id = info.id.clone();
    Candidate::of_device(model, name, id, false, move || Ok(transport::open(&info)?))
}

/// [`Candidate::open_recorded`] for the SCSI scanner `id`.
pub fn open_recorded(id: &str, dir: &std::path::Path, note: &str) -> Result<Scanner> {
    let info = transport::enumerate()?
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| Error::Disconnected(format!("no Flextight with id {id:?} is connected")))?;
    record(transport::open(&info)?, dir, note)
}

fn looks_like_flextight(info: &DeviceInfo) -> bool {
    info.vendor.starts_with("Imacon") || info.vendor.starts_with("Hasselbl")
}

/// Sends INQUIRY and maps the answer to a model; None for anything that is not a Flextight.
pub fn probe(dev: &mut dyn ScsiDevice) -> Result<Option<(Model, Inquiry)>> {
    let c = cdb::inquiry();
    let mut buf = vec![0u8; 0x60];
    dev.execute(&c.bytes, DataPhase::In(&mut buf), crate::scanner::TIMEOUT)?;
    let inquiry = Inquiry { raw: buf };
    Ok(Model::from_inquiry(&inquiry).map(|m| (m, inquiry)))
}

/// A simulated scanner of [`SimConfig::model`]. Each connection gets a freshly powered-on simulator.
#[derive(Clone, Debug, Default)]
pub struct SimSource {
    pub config: SimConfig,
}

impl SimSource {
    pub fn new(config: SimConfig) -> SimSource {
        SimSource { config }
    }

    /// The simulator of `model` in its default state.
    pub fn of_model(model: Model) -> SimSource {
        SimSource::new(SimConfig {
            model,
            ..SimConfig::default()
        })
    }

    /// The id of the simulated `model`: "sim" for the 848, "sim-" and its key for the others.
    pub fn id(model: Model) -> String {
        match model {
            Model::F848 => "sim".into(),
            m => format!("sim-{}", m.key()),
        }
    }

    /// The model whose simulator has the id `id`.
    pub fn model_of_id(id: &str) -> Option<Model> {
        Model::ALL.into_iter().find(|m| SimSource::id(*m) == id)
    }

    /// The simulator, which is always there.
    pub fn candidate(&self) -> Candidate {
        let config = self.config.clone();
        Candidate::of_device(
            config.model,
            format!("Imacon {}", config.model.product()),
            SimSource::id(config.model),
            true,
            move || config.device(),
        )
    }
}

impl ScannerSource for SimSource {
    fn find(&self) -> Vec<std::result::Result<Candidate, SourceError>> {
        vec![Ok(self.candidate())]
    }
}

/// A recorded SCSI session (`flexctl --record`, or a bring-up bundle: `trace.jsonl` and
/// `trace.bin`, see [`crate::trace`]) played back as a scanner, so tests run the driver against
/// real-hardware answers. Listed as the model its recorded INQUIRY names, marked simulated.
///
/// Each [`Candidate::open`] plays the recording from the start; the driver must send exactly the
/// recorded commands, and the first one that differs fails (see [`ReplaySource::replay`]). The
/// scanner's clock reads the recorded time of the next command and its waits return at once, so
/// timed driver logic decides as it did in the session without sleeping.
#[derive(Clone)]
pub struct ReplaySource {
    dir: PathBuf,
    last: Arc<Mutex<Option<Replay>>>,
}

impl ReplaySource {
    pub fn new(dir: impl Into<PathBuf>) -> ReplaySource {
        ReplaySource {
            dir: dir.into(),
            last: Arc::default(),
        }
    }

    /// The playback the latest open started, to check it served every command
    /// ([`Replay::progress`]) and that nothing differed ([`Replay::mismatch`]).
    pub fn replay(&self) -> Option<Replay> {
        self.last.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The recorded scanner, from the first INQUIRY in the recording.
    pub fn candidate(&self) -> Result<Candidate> {
        let entries = trace::load(&self.dir)?;
        let raw = entries
            .iter()
            .find(|e| e.is_command() && e.opcode() == Some(0x12) && e.error.is_none())
            .and_then(|e| trace::unhex(e.data.as_deref()?))
            .ok_or_else(|| Error::Protocol("the recording has no INQUIRY reply".into()))?;
        let inquiry = Inquiry { raw };
        let model = Model::from_inquiry(&inquiry).ok_or_else(|| {
            Error::Unsupported(format!(
                "{} {} is not a Flextight",
                inquiry.vendor(),
                inquiry.product()
            ))
        })?;
        let name = format!("{} {}", inquiry.vendor(), inquiry.product());
        let (dir, last) = (self.dir.clone(), self.last.clone());
        Ok(Candidate::new(
            model,
            name,
            replay_id(&self.dir),
            true,
            move || {
                let rp = Replay::open(&dir)?;
                *last.lock().unwrap_or_else(|e| e.into_inner()) = Some(rp.clone());
                let mut s = Scanner::open(rp.device())?;
                s.set_clock(rp.clock());
                Ok(s)
            },
        ))
    }
}

/// "replay:" and the recording's folder.
fn replay_id(dir: &Path) -> String {
    format!("replay:{}", dir.display())
}

impl ScannerSource for ReplaySource {
    fn find(&self) -> Vec<std::result::Result<Candidate, SourceError>> {
        vec![self.candidate().map_err(|error| SourceError {
            source: format!("replay {}", self.dir.display()),
            error,
        })]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Sim848;

    /// An in-memory source: its scanners, and an error when it has one.
    struct Fake {
        found: Vec<Candidate>,
        error: Option<&'static str>,
    }

    impl ScannerSource for Fake {
        fn find(&self) -> Vec<std::result::Result<Candidate, SourceError>> {
            let error = self.error.map(|e| SourceError {
                source: "fake".into(),
                error: Error::Protocol(e.into()),
            });
            self.found
                .iter()
                .cloned()
                .map(Ok)
                .chain(error.map(Err))
                .collect()
        }
    }

    #[test]
    fn fake_and_simulator_sources_share_one_interface() {
        let fake = Fake {
            found: vec![Candidate::new(
                Model::F848,
                "Fake 848",
                "fake-0",
                false,
                || Scanner::open(Box::new(Sim848::new(crate::sim::test_chart))),
            )],
            error: Some("driver missing"),
        };
        let sim = SimSource::default();
        let d = discover(&[&fake, &sim]);

        let ids: Vec<_> = d.candidates.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["fake-0", "sim"]);
        assert!(d.candidates[1].simulated && !d.candidates[0].simulated);
        assert_eq!(d.errors.len(), 1);
        assert_eq!(
            d.errors[0].to_string(),
            "fake: bad data from scanner: driver missing"
        );
        for c in &d.candidates {
            let s = c.open().unwrap();
            assert_eq!(s.model, c.model);
        }
    }

    #[test]
    fn the_buses_are_searched_only_when_no_scanner_is_found() {
        use std::cell::Cell;
        let on = Cell::new(false);
        let look = || match on.get() {
            true => discover(&[&SimSource::default()]),
            false => Discovery::default(),
        };
        let d = rescan_if_none(look, || Rescan::NotAllowed);
        assert!(d.candidates.is_empty());
        assert_eq!(d.rescan, Some(Rescan::NotAllowed));
        // The search finds the scanner.
        let d = rescan_if_none(look, || {
            on.set(true);
            Rescan::Done
        });
        assert_eq!((d.candidates.len(), d.rescan), (1, Some(Rescan::Done)));
        // From now on it is there, so nothing searches.
        let d = rescan_if_none(look, || panic!("searched"));
        assert_eq!((d.candidates.len(), d.rescan), (1, None));
        // Nor for one that does not open.
        let broken = Fake {
            found: Vec::new(),
            error: Some("does not open"),
        };
        let d = rescan_if_none(|| discover(&[&broken]), || panic!("searched"));
        assert_eq!(d.errors.len(), 1);
    }

    #[test]
    fn sim_config_reaches_the_simulator() {
        let config = SimConfig {
            holder: None,
            ..SimConfig::default()
        };
        let mut s = SimSource::new(config).candidate().open().unwrap();
        assert_eq!(
            s.detect_holder(&()).unwrap(),
            crate::holders::Detection::Empty
        );
    }

    fn temp(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("flextight-discovery-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_recorded_session_is_found_and_replayed() {
        let dir = temp("replay");
        let rec =
            trace::Recorder::create(Box::new(Sim848::new(crate::sim::test_chart)), &dir, false)
                .unwrap();
        rec.note("flexctl detect");
        let mut s = Scanner::open(rec.device()).unwrap();
        let recorded = s.detect_holder(&()).unwrap();
        drop((s, rec));

        let source = ReplaySource::new(&dir);
        let d = discover(&[&source]);
        assert!(d.errors.is_empty(), "{:?}", d.errors);
        let c = &d.candidates[0];
        assert_eq!(
            (c.model, c.name.as_str()),
            (Model::F848, "Imacon Flextight 848")
        );
        assert!(c.simulated && c.id.starts_with("replay:"));
        // Each open plays the recording from the start.
        for _ in 0..2 {
            let mut s = c.open().unwrap();
            assert_eq!(s.identity().1, "SIM0000848");
            assert_eq!(s.detect_holder(&()).unwrap(), recorded);
            let rp = source.replay().unwrap();
            assert_eq!(rp.mismatch(), None);
            let (served, total) = rp.progress();
            assert_eq!(served, total);
            // Anything past the recording fails.
            assert!(s.detect_holder(&()).is_err());
            assert!(source.replay().unwrap().mismatch().is_some());
        }

        // The serial is found in the trace's own Conf replies and replaced.
        let red = dir.with_extension("redacted");
        let _ = std::fs::remove_dir_all(&red);
        let what = crate::bringup::redact(&dir, &red).unwrap();
        assert!(what.iter().any(|w| w.starts_with("serial")), "{what:?}");
        let mut s = ReplaySource::new(&red).candidate().unwrap().open().unwrap();
        assert_eq!(s.identity().1, "FAKESN0000");
        assert_eq!(s.detect_holder(&()).unwrap(), recorded);
        for f in [trace::TRACE_FILE, trace::BLOB_FILE] {
            let b = std::fs::read(red.join(f)).unwrap();
            assert!(!b.windows(10).any(|w| w == b"SIM0000848"), "{f}");
        }
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&red);
    }

    #[test]
    fn a_folder_without_a_recording_is_an_error() {
        let dir = temp("empty");
        let d = discover(&[&ReplaySource::new(&dir)]);
        assert!(d.candidates.is_empty());
        assert_eq!(d.errors.len(), 1);
        assert!(d.errors[0].source.starts_with("replay "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_sends_only_inquiry_and_rejects_other_devices() {
        let mut sim = Sim848::new(crate::sim::test_chart);
        let (model, inquiry) = probe(&mut sim).unwrap().unwrap();
        assert_eq!(model, Model::F848);
        assert_eq!(inquiry.product(), "Flextight 848");
        assert_eq!(sim.log, [0x12]);

        let mut other = Sim848::new(crate::sim::test_chart);
        other.vendor = *b"ACME    ";
        assert!(probe(&mut other).unwrap().is_none());
    }
}
