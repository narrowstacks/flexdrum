//! Finding scanners. A [`ScannerSource`] reports the Flextights it can reach as [`Candidate`]s;
//! [`discover`] asks several sources at once and keeps each source's failure next to the
//! scanners the others found.
//!
//! Sources: [`ScsiSource`] (the OS SCSI targets, identified by INQUIRY) and [`SimSource`] (the
//! simulated 848). A replay source for recorded SCSI traces and a network source are planned.

use std::fmt;
use std::sync::Arc;

use flextight_transport::{self as transport, DataPhase, DeviceInfo, ScsiDevice};

use crate::cdb;
use crate::model::{Inquiry, Model};
use crate::scanner::Scanner;
use crate::sim::SimConfig;
use crate::{Error, Result};

type Opener = dyn Fn() -> Result<Scanner> + Send + Sync;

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
        }
    }

    /// Connects. A model this driver does not support yet fails here, not in discovery.
    pub fn open(&self) -> Result<Scanner> {
        (self.open)()
    }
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
    Candidate::new(model, name, id, false, move || {
        Scanner::open(transport::open(&info)?)
    })
}

/// Connects to the SCSI scanner `id` with every command recorded into `dir` (created if
/// missing): `trace.jsonl` and `trace.bin`, as a bring-up bundle has them (`crate::trace`). Not
/// read-only: scanning sends commands that set the scanner up. `note` heads the trace.
pub fn open_recorded(id: &str, dir: &std::path::Path, note: &str) -> Result<Scanner> {
    let info = transport::enumerate()?
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| Error::Disconnected(format!("no Flextight with id {id:?} is connected")))?;
    std::fs::create_dir_all(dir)?;
    let rec = crate::trace::Recorder::create(transport::open(&info)?, dir, false)?;
    rec.note(note);
    Scanner::open(rec.device())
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

/// The simulated Flextight 848. Each connection gets a freshly powered-on simulator.
#[derive(Clone, Debug, Default)]
pub struct SimSource {
    pub config: SimConfig,
}

impl SimSource {
    pub fn new(config: SimConfig) -> SimSource {
        SimSource { config }
    }

    /// The simulator, which is always there.
    pub fn candidate(&self) -> Candidate {
        let config = self.config.clone();
        Candidate::new(
            Model::F848,
            "Imacon Flextight 848",
            "sim",
            true,
            move || Scanner::open(Box::new(config.build())),
        )
    }
}

impl ScannerSource for SimSource {
    fn find(&self) -> Vec<std::result::Result<Candidate, SourceError>> {
        vec![Ok(self.candidate())]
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
