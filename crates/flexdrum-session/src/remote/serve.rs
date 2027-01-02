//! A whole scanner host for a program that shares the scanner: the [`Host`], its announcement on
//! the network, pairing codes, [`control`] requests from this computer, and the computer kept
//! awake while an app uses the scanner. `flexctl serve` and the menu bar helper both run this.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flextight::sim::SimSpeed;

use super::compat::HostInfo;
use super::computer::KeepAwake;
use super::control::{self, Answer, Control, Kind, Problem, Refusal, Request, Status};
use super::discovery::Advertiser;
use super::host::{HoldConfig, Host, HostConfig, HostSource, RemoteUpdate};
use super::pairing::{PAIR_WINDOW, PairingCode, PairingEnd, PairingStatus};
use super::{DEFAULT_PORT, Secret};
use crate::spill::Spill;

/// The secret of this computer's host, in the config folder.
pub const SECRET_FILE: &str = "host-secret";

/// How often the host looks at what changed.
const TICK: Duration = Duration::from_millis(250);
/// Between two tries to start a host whose port is taken.
const RETRY: Duration = Duration::from_secs(5);

/// What to do when the host cannot listen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IfTaken {
    /// Try for this long, then fail.
    Fail(Duration),
    /// Run without a host, tell it as the [`Problem`], and try again until it works.
    KeepTrying,
}

pub struct Options {
    pub kind: Kind,
    /// The config folder, which holds the secret, the firmware and where to send requests.
    pub config: PathBuf,
    /// Take other computers, not only this one.
    pub lan: bool,
    /// Announce the host on the network.
    pub announce: bool,
    pub port: u16,
    pub secret: Secret,
    pub source: HostSource,
    /// The name other computers see.
    pub name: String,
    /// Start in pairing mode.
    pub pair: bool,
    pub sim_speed: SimSpeed,
    pub hold: HoldConfig,
    pub info: HostInfo,
    pub update: Option<RemoteUpdate>,
    /// Where the scanner firmware is.
    pub firmware: PathBuf,
    pub accept_firmware: bool,
    pub if_taken: IfTaken,
}

impl Options {
    /// A host for other computers with the usual port, name and limits. `spill` is the folder for
    /// scans that wait for their app.
    pub fn new(
        kind: Kind,
        config: PathBuf,
        firmware: PathBuf,
        spill: PathBuf,
        secret: Secret,
        info: HostInfo,
    ) -> Options {
        Options {
            kind,
            config,
            lan: true,
            announce: true,
            port: DEFAULT_PORT,
            secret,
            source: HostSource::Scanner,
            name: super::computer::name(),
            pair: false,
            sim_speed: SimSpeed::from_env(SimSpeed::REALISTIC),
            hold: HoldConfig::new(Spill::new(spill, crate::spill::MEMORY_BOUND)),
            info,
            update: None,
            firmware,
            accept_firmware: true,
            if_taken: IfTaken::Fail(Duration::ZERO),
        }
    }

    fn host(&self, code: Option<PairingCode>) -> HostConfig {
        let ip = if self.lan {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        HostConfig {
            bind: SocketAddr::new(IpAddr::V4(ip), self.port),
            secret: self.secret.clone(),
            source: self.source,
            name: self.name.clone(),
            sim_speed: self.sim_speed.clone(),
            pairing: code,
            hold: self.hold.clone(),
            info: self.info.clone(),
            update: self.update.clone(),
            firmware: Some(self.firmware.clone()),
            accept_firmware: self.accept_firmware,
        }
    }
}

/// What the host tells the program that runs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// A pairing mode with this code started.
    Pairing(PairingCode),
    PairingEnded(PairingEnd),
    /// Apps do not find the host by themselves; the system's own words.
    NotAnnounced(String),
    /// The host stopped.
    Stopped,
}

/// The open pairing code, and since when.
struct Code {
    code: PairingCode,
    since: Instant,
}

struct Shared {
    options: Options,
    /// [`Status::usual_secret`].
    usual_secret: bool,
    host: Mutex<Option<Host>>,
    code: Mutex<Option<Code>>,
    /// Why there is no host.
    failed: Mutex<Option<Problem>>,
    stop: Mutex<bool>,
    notice: Box<dyn Fn(Notice) + Send + Sync>,
}

/// A host that runs in the background until [`Serving::stop`], a stop request, or the drop.
pub struct Serving {
    shared: Arc<Shared>,
    watch: Option<std::thread::JoinHandle<()>>,
}

impl Serving {
    /// Starts the host. `notice` hears what happens, on a background thread.
    pub fn start(
        options: Options,
        notice: impl Fn(Notice) + Send + Sync + 'static,
    ) -> std::io::Result<Serving> {
        let usual = std::fs::read_to_string(options.config.join(SECRET_FILE));
        let usual = usual.ok().and_then(|s| Secret::parse(&s));
        let shared = Arc::new(Shared {
            usual_secret: usual.is_some_and(|s| s == options.secret),
            options,
            host: Mutex::new(None),
            code: Mutex::new(None),
            failed: Mutex::new(None),
            stop: Mutex::new(false),
            notice: Box::new(notice),
        });
        shared.start_host()?;
        // `flexctl serve` can run beside another host, on another port; that one then keeps the
        // requests.
        let other = control::status(&shared.options.config);
        let control = match other {
            Some(s) if shared.options.kind != Kind::Serve => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("this computer already shares a scanner as {}", s.name),
                ));
            }
            Some(_) => None,
            None => {
                let to = shared.clone();
                let config = &shared.options.config;
                match Control::start(config, move |r| to.answer(r)) {
                    Ok(c) => Some(c),
                    Err(e) if shared.options.kind == Kind::Serve => {
                        log::warn!("flexctl service cannot reach this host: {e}");
                        None
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        let to = shared.clone();
        let watch = std::thread::Builder::new()
            .name("host-watch".into())
            .spawn(move || {
                to.watch();
                // No request finds the host after it is gone.
                drop(control);
                (to.notice)(Notice::Stopped);
            })?;
        Ok(Serving {
            shared,
            watch: Some(watch),
        })
    }

    /// Where the host listens; None while its port is taken.
    pub fn addr(&self) -> Option<SocketAddr> {
        self.shared.host.lock().unwrap().as_ref().map(Host::addr)
    }

    pub fn status(&self) -> Status {
        self.shared.status()
    }

    /// Starts pairing mode with a new code; the status has it.
    pub fn pair(&self) -> Answer {
        self.shared.answer(Request::Pair)
    }

    /// Looks for the scanner once, in the background.
    pub fn look(&self) -> Answer {
        self.shared.answer(Request::Look)
    }

    /// Stops the host; refused when that loses a scan, unless `force`.
    pub fn stop(&self, force: bool) -> Answer {
        self.shared.answer(Request::Stop { force })
    }

    pub fn is_running(&self) -> bool {
        self.watch.as_ref().is_some_and(|w| !w.is_finished())
    }

    /// Returns when the host stopped.
    pub fn wait(mut self) {
        if let Some(w) = self.watch.take() {
            let _ = w.join();
        }
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        *self.shared.stop.lock().unwrap() = true;
        if let Some(w) = self.watch.take() {
            let _ = w.join();
        }
    }
}

impl Shared {
    /// Starts the [`Host`], as the options say when its port is taken.
    fn start_host(&self) -> std::io::Result<()> {
        let o = &self.options;
        let code = o.pair.then(PairingCode::generate);
        let end = Instant::now()
            + match o.if_taken {
                IfTaken::Fail(time) => time,
                IfTaken::KeepTrying => Duration::ZERO,
            };
        let host = loop {
            match Host::start(o.host(code.clone())) {
                Ok(h) => break h,
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && Instant::now() < end => {
                    std::thread::sleep(TICK);
                }
                Err(e) if o.if_taken == IfTaken::KeepTrying => {
                    let mut failed = self.failed.lock().unwrap();
                    if failed.is_none() {
                        log::warn!("the scanner host cannot listen on port {}: {e}", o.port);
                    }
                    *failed = Some(if e.kind() == std::io::ErrorKind::AddrInUse {
                        Problem::PortTaken
                    } else {
                        Problem::Other(e.to_string())
                    });
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
        };
        if o.lan {
            // Apps can then show which scanner this host has. One turned on later shows after the
            // first connection.
            host.look_for_scanner();
        }
        *self.failed.lock().unwrap() = None;
        *self.host.lock().unwrap() = Some(host);
        if let Some(code) = code {
            self.opened(code);
        }
        Ok(())
    }

    fn opened(&self, code: PairingCode) {
        *self.code.lock().unwrap() = Some(Code {
            code: code.clone(),
            since: Instant::now(),
        });
        (self.notice)(Notice::Pairing(code));
    }

    fn status(&self) -> Status {
        let o = &self.options;
        let mut s = Status {
            kind: o.kind,
            version: o.info.version.clone(),
            name: o.name.clone(),
            port: 0,
            lan: o.lan,
            simulated: o.source == HostSource::Simulator,
            scanner: None,
            client: None,
            busy: false,
            fraction: 0.0,
            pairing: None,
            paired: false,
            problem: self.failed.lock().unwrap().clone(),
            kept: 0,
            usual_secret: self.usual_secret,
        };
        let host = self.host.lock().unwrap();
        let Some(h) = host.as_ref() else {
            return s;
        };
        s.port = h.addr().port();
        s.kept = h.held().len();
        s.scanner = h.scanner().map(|m| m.key().into());
        s.client = (h.client())
            .and_then(|c| c.parse::<SocketAddr>().ok())
            .map(|a| a.ip());
        let now = h.activity();
        (s.busy, s.fraction) = (now.busy, now.fraction);
        match h.pairing() {
            PairingStatus::Open { .. } => {
                s.pairing = (self.code.lock().unwrap().as_ref()).map(|c| control::Pairing {
                    code: c.code.display(),
                    left: PAIR_WINDOW.saturating_sub(c.since.elapsed()).as_secs(),
                });
            }
            PairingStatus::Ended(PairingEnd::Paired(_)) => s.paired = true,
            PairingStatus::Ended(_) | PairingStatus::Off => {}
        }
        s.problem = if h.needs_firmware() {
            Some(Problem::NoFirmware)
        } else if h.has_scanner() == Some(false) {
            Some(Problem::NoScanner)
        } else {
            None
        };
        s
    }

    fn answer(&self, r: Request) -> Answer {
        match r {
            Request::Status => {}
            Request::Look => {
                if let Some(h) = self.host.lock().unwrap().as_ref() {
                    h.look_for_scanner();
                }
            }
            Request::Pair => {
                let host = self.host.lock().unwrap();
                let Some(h) = host.as_ref().filter(|_| self.options.lan) else {
                    return Err(Refusal::NotOnNetwork);
                };
                let code = PairingCode::generate();
                h.start_pairing(code.clone());
                if h.has_scanner() == Some(false) {
                    // The person is at the host now and can have turned the scanner on.
                    h.look_for_scanner();
                }
                drop(host);
                self.opened(code);
            }
            Request::Stop { force } => {
                let status = self.status();
                if status.has_scans() && !force {
                    return Err(Refusal::Busy);
                }
                *self.stop.lock().unwrap() = true;
                return Ok(status);
            }
        }
        Ok(self.status())
    }

    /// Until the host stops: keeps the announcement right, the computer awake for a client, and
    /// says how each pairing mode ends.
    fn watch(&self) {
        let mut advert: Option<Advertiser> = None;
        let mut announced = (None, false);
        let mut tried_advert = false;
        let mut awake: Option<KeepAwake> = None;
        let mut next_try = Instant::now() + RETRY;
        while !*self.stop.lock().unwrap() {
            if self.host.lock().unwrap().is_none() {
                if Instant::now() >= next_try {
                    let _ = self.start_host();
                    next_try = Instant::now() + RETRY;
                }
                std::thread::sleep(TICK);
                continue;
            }
            let (port, running, scanner, pairing, client) = {
                let host = self.host.lock().unwrap();
                let h = host
                    .as_ref()
                    .expect("checked above; only this thread takes it");
                let client = h.client().is_some();
                (
                    h.addr().port(),
                    h.is_running(),
                    h.scanner(),
                    h.pairing(),
                    client || h.activity().busy,
                )
            };
            if !running {
                break;
            }
            let open = matches!(pairing, PairingStatus::Open { .. });
            if let PairingStatus::Ended(end) = pairing
                && self.code.lock().unwrap().take().is_some()
            {
                (self.notice)(Notice::PairingEnded(end));
            }
            if self.options.announce && !tried_advert {
                tried_advert = true;
                match Advertiser::start(&self.options.name, port, open) {
                    Ok(ad) => advert = Some(ad),
                    Err(e) => (self.notice)(Notice::NotAnnounced(e)),
                }
                announced.1 = open;
            }
            if let Some(ad) = &mut advert {
                if announced.0 != scanner {
                    let simulated = self.options.source == HostSource::Simulator;
                    warn_unannounced(ad.set_scanner(scanner.map(|m| (m, simulated))));
                }
                if announced.1 != open {
                    warn_unannounced(ad.set_pairing(open));
                }
                announced = (scanner, open);
            }
            if client != awake.is_some() {
                awake = client.then(KeepAwake::start);
            }
            std::thread::sleep(TICK);
        }
        drop(advert);
        *self.host.lock().unwrap() = None;
    }
}

fn warn_unannounced(r: Result<(), String>) {
    if let Err(e) = r {
        log::warn!("could not update the network announcement: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::super::compat::Install;
    use super::super::control::tests::temp;
    use super::super::pairing;
    use super::*;

    fn options(config: &std::path::Path, kind: Kind) -> Options {
        Options {
            announce: false,
            port: 0,
            source: HostSource::Simulator,
            name: "test host".into(),
            ..Options::new(
                kind,
                config.into(),
                config.join("fw"),
                config.join("spill"),
                Secret::generate(),
                HostInfo::this("9.9.9", Install::App),
            )
        }
    }

    fn address(s: &Status) -> String {
        format!("127.0.0.1:{}", s.port)
    }

    #[test]
    fn a_running_host_gives_new_pairing_codes() {
        let dir = temp("serve-pair");
        let serving = Serving::start(options(&dir, Kind::Helper), |_| {}).unwrap();
        let first = control::status(&dir).unwrap();
        assert_eq!(first.pairing, None);
        assert_eq!(
            (first.kind, first.version.as_str()),
            (Kind::Helper, "9.9.9")
        );

        let old = control::ask(&dir, Request::Pair).unwrap().unwrap();
        let old = old.pairing.unwrap();
        assert!(old.left > 290, "{}", old.left);
        let s = control::ask(&dir, Request::Pair).unwrap().unwrap();
        let new = s.pairing.clone().unwrap();
        // The older code ends with its mode.
        let old = PairingCode::parse(&old.code).unwrap();
        assert!(pairing::pair(&address(&s), &old).is_err());
        let new = PairingCode::parse(&new.code).unwrap();
        let paired = pairing::pair(&address(&s), &new).unwrap();
        assert!(paired.secret == serving.shared.options.secret);
        let s = control::status(&dir).unwrap();
        assert!(s.paired && s.pairing.is_none());

        // And again after one computer paired.
        let s = control::ask(&dir, Request::Pair).unwrap().unwrap();
        assert!(!s.paired && s.pairing.is_some());
        drop(serving);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_host_per_computer_and_a_request_stops_it() {
        let dir = temp("serve-one");
        let serving = Serving::start(options(&dir, Kind::Service), |_| {}).unwrap();
        let second = Serving::start(options(&dir, Kind::Helper), |_| {});
        assert_eq!(
            second.err().map(|e| e.kind()),
            Some(std::io::ErrorKind::AlreadyExists)
        );
        // `flexctl serve` on another port is no conflict, and leaves the requests to the first.
        drop(Serving::start(options(&dir, Kind::Serve), |_| {}).unwrap());
        assert_eq!(control::status(&dir).unwrap().kind, Kind::Service);
        let stop = control::ask(&dir, Request::Stop { force: false });
        assert!(stop.unwrap().is_ok());
        assert!(control::wait_gone(&dir, Duration::from_secs(10)));
        serving.wait();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_taken_port_is_a_problem_until_it_is_free() {
        let dir = temp("serve-port");
        let other = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let taken = Options {
            port: other.local_addr().unwrap().port(),
            if_taken: IfTaken::KeepTrying,
            ..options(&dir, Kind::Helper)
        };
        let serving = Serving::start(taken, |_| {}).unwrap();
        let s = serving.status();
        assert_eq!((s.port, s.problem), (0, Some(Problem::PortTaken)));
        assert_eq!(serving.pair(), Err(Refusal::NotOnNetwork));
        drop(other);
        let end = Instant::now() + 4 * RETRY;
        while serving.addr().is_none() {
            assert!(Instant::now() < end, "the host never started");
            std::thread::sleep(TICK);
        }
        assert_eq!(serving.status().problem, None);
        drop(serving);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_port_is_free_as_soon_as_a_host_ended() {
        let dir = temp("serve-again");
        let first = Serving::start(options(&dir, Kind::Helper), |_| {}).unwrap();
        assert!(!first.status().usual_secret, "no secret is stored");
        let port = first.status().port;
        drop(first);
        let (secret, _) = Secret::load_or_create(&dir.join(SECRET_FILE), false).unwrap();
        let again = Options {
            port,
            secret,
            ..options(&dir, Kind::Helper)
        };
        let again = Serving::start(again, |_| {}).unwrap();
        assert!(again.status().usual_secret);
        drop(again);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_host_for_this_computer_alone_does_not_pair() {
        let dir = temp("serve-local");
        let local = Options {
            lan: false,
            ..options(&dir, Kind::Serve)
        };
        let serving = Serving::start(local, |_| {}).unwrap();
        assert_eq!(serving.pair(), Err(Refusal::NotOnNetwork));
        drop(serving);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
