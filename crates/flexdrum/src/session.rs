//! The scanner lives on its own thread: the driver is blocking and a scan takes minutes. The UI
//! sends `Command`s and receives `Event`s. Nothing here is platform specific; the transport crate
//! picks the OS backend.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use flexdrum_imaging::image::Image;
use flextight::calib_cache::CalPolicy;
use flextight::frames::Frame;
use flextight::holders::{self, Detection};
use flextight::scanner::{Observer, ScanInfo, ScanRequest, Scanner};
use flextight_transport::DeviceInfo;

#[derive(Clone, Debug)]
pub enum Source {
    Simulator,
    Device(DeviceInfo),
}

pub struct ScanJob {
    pub id: u64,
    pub name: String,
    pub request: ScanRequest,
}

pub enum Command {
    Connect(Source),
    Disconnect,
    /// Preview a frame. With `detect`, read the holder code first and preview the holder it
    /// names instead; `detect` lists the custom holders' codes and frames.
    Preview {
        frame: Frame,
        detect: Option<Vec<(u16, Frame)>>,
    },
    Scan(Vec<ScanJob>),
    /// How the scanner reuses its dark and white calibration; kept across connections.
    SetCalPolicy(CalPolicy),
}

pub enum Event {
    Connected {
        name: String,
        serial: String,
    },
    Disconnected,
    Progress {
        fraction: f32,
        message: String,
    },
    /// Result of reading the holder code; `frame` is the holder that will be previewed.
    HolderDetected {
        detection: Detection,
        frame: Option<Frame>,
    },
    Preview {
        image: Image,
        info: ScanInfo,
    },
    /// A batch job is starting on the scanner.
    JobStarted {
        job: u64,
    },
    Scanned {
        job: u64,
        name: String,
        image: Image,
        info: ScanInfo,
    },
    JobFailed {
        job: u64,
        error: String,
    },
    Idle,
    Error(String),
}

#[derive(Clone)]
pub struct Session {
    commands: std::sync::mpsc::Sender<Command>,
    cancel: Arc<AtomicBool>,
    /// Queued jobs the user removed before they started.
    skipped: Arc<Mutex<HashSet<u64>>>,
}

struct Progress {
    events: async_channel::Sender<Event>,
    cancel: Arc<AtomicBool>,
    /// Maps one job's 0..1 into its share of a batch.
    base: f32,
    span: f32,
}

impl Observer for Progress {
    fn progress(&mut self, fraction: f32, message: &str) {
        let _ = self.events.send_blocking(Event::Progress {
            fraction: self.base + self.span * fraction.clamp(0.0, 1.0),
            message: message.to_owned(),
        });
    }

    fn canceled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

impl Session {
    pub fn start() -> (Session, async_channel::Receiver<Event>) {
        let (tx, rx) = std::sync::mpsc::channel::<Command>();
        let (ev_tx, ev_rx) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let skipped: Arc<Mutex<HashSet<u64>>> = Default::default();
        let (worker_cancel, worker_skipped) = (cancel.clone(), skipped.clone());
        thread::Builder::new()
            .name("scanner".into())
            .spawn(move || worker(rx, ev_tx, worker_cancel, worker_skipped))
            .expect("spawn scanner thread");
        (
            Session {
                commands: tx,
                cancel,
                skipped,
            },
            ev_rx,
        )
    }

    pub fn send(&self, c: Command) {
        self.cancel.store(false, Ordering::Relaxed);
        let _ = self.commands.send(c);
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Drops a queued job that has not started yet.
    pub fn skip(&self, job: u64) {
        self.skipped.lock().unwrap().insert(job);
    }
}

fn open(source: &Source) -> flextight::Result<Scanner> {
    match source {
        Source::Simulator => {
            let mut sim = flextight::sim::Sim848::new(flextight::sim::test_chart);
            // FLEXDRUM_SIM_HOLDER=7707 (hex code) or "none" picks the simulated holder.
            if let Ok(v) = std::env::var("FLEXDRUM_SIM_HOLDER") {
                sim.holder = if v == "none" {
                    None
                } else {
                    u16::from_str_radix(v.trim_start_matches("0x"), 16).ok()
                };
            }
            Scanner::open(Box::new(sim))
        }
        Source::Device(info) => Scanner::open(flextight_transport::open(info)?),
    }
}

fn worker(
    rx: std::sync::mpsc::Receiver<Command>,
    events: async_channel::Sender<Event>,
    cancel: Arc<AtomicBool>,
    skipped: Arc<Mutex<HashSet<u64>>>,
) {
    let send = |e: Event| {
        let _ = events.send_blocking(e);
    };
    let mut scanner: Option<Scanner> = None;
    let mut policy = CalPolicy::default();
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Command::Connect(source) => match open(&source) {
                Ok(mut s) => {
                    s.cal_policy = policy;
                    let (name, serial) = s.identity();
                    send(Event::Connected {
                        name: name.to_owned(),
                        serial: serial.to_owned(),
                    });
                    scanner = Some(s);
                }
                Err(e) => send(Event::Error(format!("Could not connect: {e}"))),
            },
            Command::SetCalPolicy(p) => {
                policy = p;
                if let Some(s) = scanner.as_mut() {
                    s.cal_policy = p;
                }
            }
            Command::Disconnect => {
                scanner = None;
                send(Event::Disconnected);
            }
            Command::Preview { frame, detect } => {
                let Some(s) = scanner.as_mut() else {
                    send(Event::Error("No scanner connected".into()));
                    continue;
                };
                let mut frame = frame;
                if let Some(custom) = detect {
                    send(Event::Progress {
                        fraction: 0.0,
                        message: "Reading holder".into(),
                    });
                    let detection = match s.detect_holder(&Progress {
                        events: events.clone(),
                        cancel: cancel.clone(),
                        base: 0.0,
                        span: 0.0,
                    }) {
                        Ok(d) => d,
                        Err(e) => {
                            send(Event::Error(format!("Reading the holder failed: {e}")));
                            send(Event::Idle);
                            continue;
                        }
                    };
                    let found = holders::resolve(&detection, &custom);
                    send(Event::HolderDetected {
                        detection,
                        frame: found,
                    });
                    match found {
                        Some(f) => frame = f,
                        None => {
                            send(Event::Idle);
                            continue;
                        }
                    }
                }
                let mut req = ScanRequest::whole_frame(frame);
                req.preview = true;
                let mut obs = Progress {
                    events: events.clone(),
                    cancel: cancel.clone(),
                    base: 0.0,
                    span: 1.0,
                };
                match s.acquire(&req, &mut obs) {
                    Ok(a) => {
                        let image = Image::from_interleaved(a.width as usize, a.data);
                        send(Event::Preview {
                            image,
                            info: a.info,
                        });
                    }
                    Err(e) => send(Event::Error(format!("Preview failed: {e}"))),
                }
                send(Event::Idle);
            }
            Command::Scan(jobs) => {
                let Some(s) = scanner.as_mut() else {
                    send(Event::Error("No scanner connected".into()));
                    continue;
                };
                let n = jobs.len().max(1) as f32;
                for (i, job) in jobs.into_iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        send(Event::JobFailed {
                            job: job.id,
                            error: "canceled".into(),
                        });
                        continue;
                    }
                    if skipped.lock().unwrap().remove(&job.id) {
                        send(Event::JobFailed {
                            job: job.id,
                            error: "removed".into(),
                        });
                        continue;
                    }
                    send(Event::JobStarted { job: job.id });
                    let mut obs = Progress {
                        events: events.clone(),
                        cancel: cancel.clone(),
                        base: i as f32 / n,
                        span: 1.0 / n,
                    };
                    match s.acquire(&job.request, &mut obs) {
                        Ok(a) => {
                            let image = Image::from_interleaved(a.width as usize, a.data);
                            send(Event::Scanned {
                                job: job.id,
                                name: job.name,
                                image,
                                info: a.info,
                            });
                        }
                        Err(e) => send(Event::JobFailed {
                            job: job.id,
                            error: e.to_string(),
                        }),
                    }
                }
                send(Event::Idle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flextight::frames::FRAMES_848;

    fn job(id: u64) -> ScanJob {
        let frame = *FRAMES_848.iter().find(|f| f.name == "60x60").unwrap();
        let mut request = ScanRequest::whole_frame(frame);
        request.dpi = Some(800.0);
        request.crop_height = 1.0;
        request.white_target = 16000.0;
        ScanJob {
            id,
            name: format!("job {id}"),
            request,
        }
    }

    #[test]
    fn skipped_job_reports_removed_and_progress_never_decreases() {
        let (session, events) = Session::start();
        session.send(Command::Connect(Source::Simulator));
        session.skip(2);
        session.send(Command::Scan(vec![job(1), job(2), job(3)]));
        let mut last = 0.0f32;
        let mut scanned = Vec::new();
        let mut removed = Vec::new();
        loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Progress { fraction, .. } => {
                    assert!(fraction >= last, "progress went {last} -> {fraction}");
                    last = fraction;
                }
                Event::Scanned { job, info, .. } => {
                    assert_eq!(info.white_target, 16000.0);
                    assert_eq!(info.serial, "SIM0000848");
                    scanned.push(job);
                }
                Event::JobFailed { job, error } => {
                    assert_eq!(error, "removed");
                    removed.push(job);
                }
                Event::Error(e) => panic!("{e}"),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(scanned, [1, 3]);
        assert_eq!(removed, [2]);
    }

    #[test]
    fn cal_policy_set_before_connecting_applies_to_scans() {
        let (session, events) = Session::start();
        session.send(Command::SetCalPolicy(CalPolicy {
            calibrate_every_scan: true,
            ..CalPolicy::default()
        }));
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Scan(vec![job(1), job(2)]));
        let mut reused = Vec::new();
        loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Scanned { info, .. } => reused.push(info.calibration.reused),
                Event::Error(e) => panic!("{e}"),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(reused, [false, false]);
    }

    #[test]
    fn default_policy_reuses_calibration_on_the_second_scan() {
        let (session, events) = Session::start();
        session.send(Command::Connect(Source::Simulator));
        session.send(Command::Scan(vec![job(1), job(2)]));
        let mut reused = Vec::new();
        loop {
            match events.recv_blocking().expect("worker alive") {
                Event::Scanned { info, .. } => reused.push(info.calibration.reused),
                Event::Idle => break,
                _ => {}
            }
        }
        assert_eq!(reused, [false, true]);
    }
}
