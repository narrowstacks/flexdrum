//! Talking to the scanner host that runs on this computer: what it does now, a new pairing code,
//! and to stop. Flexdrum's Share this scanner, `flexctl service` and the menu bar helper use it.
//!
//! The host listens on a port of the loopback address that the system selects, and writes the port
//! and a random token to `host-control.json` in the config folder, which only this user can read.
//! A request is one line of JSON with the token; the answer is one line too. None of this is on
//! the network: another computer uses the scanner through [`super::wire`].

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::Secret;

/// How long one request or answer may take. The answer to Stop waits for nothing.
const TIME: Duration = Duration::from_secs(5);
/// The longest line read.
const MAX_LINE: u64 = 16 * 1024;

/// Which program is the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// `flexctl serve` in a terminal.
    Serve,
    /// `flexctl serve` started by the entry of `flexctl service install`.
    Service,
    /// The menu bar or tray program of Share this scanner.
    Helper,
}

/// Why a host that runs cannot be used yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Problem {
    /// Another program uses the port.
    PortTaken,
    /// The last search found no scanner.
    NoScanner,
    /// The scanner needs its firmware.
    NoFirmware,
    /// The host did not start; the system's own words.
    Other(String),
}

/// Pairing mode while it is open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pairing {
    /// The code as the host shows it: two groups of four digits.
    pub code: String,
    /// Seconds until it ends by itself.
    pub left: u64,
}

/// What the host does now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub kind: Kind,
    /// The version of the program.
    pub version: String,
    /// The name other computers see.
    pub name: String,
    /// The port that apps connect to; 0 while the host does not listen.
    pub port: u16,
    /// Other computers can connect, not only this one.
    pub lan: bool,
    pub simulated: bool,
    /// The [`Model::key`](flextight::model::Model::key) of its scanner, when it is known.
    #[serde(default)]
    pub scanner: Option<String>,
    /// The address of the computer that uses the scanner.
    #[serde(default)]
    pub client: Option<std::net::IpAddr>,
    /// A preview or a scan runs.
    pub busy: bool,
    /// How far it is, 0 to 1.
    pub fraction: f32,
    #[serde(default)]
    pub pairing: Option<Pairing>,
    /// The last pairing mode ended because a computer paired.
    #[serde(default)]
    pub paired: bool,
    #[serde(default)]
    pub problem: Option<Problem>,
    /// Finished scans that wait for a computer whose connection dropped. They go with the host.
    #[serde(default)]
    pub kept: usize,
    /// Its secret is the one in [`SECRET_FILE`](super::serve::SECRET_FILE), so programs of this
    /// user can connect.
    #[serde(default)]
    pub usual_secret: bool,
}

impl Status {
    /// To stop the host loses a scan: one runs, or a finished one waits for its computer.
    pub fn has_scans(&self) -> bool {
        self.busy || self.kept > 0
    }

    /// Somebody uses the scanner, so nothing else may look for it.
    pub fn in_use(&self) -> bool {
        self.busy || self.client.is_some()
    }

    /// Another computer uses the scanner.
    pub fn other_client(&self) -> Option<std::net::IpAddr> {
        self.client.filter(|ip| !ip.to_canonical().is_loopback())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Request {
    Status,
    /// Start pairing mode with a new code, and answer with the status that has it.
    Pair,
    /// Look for the scanner once; the status tells it after a moment.
    Look,
    /// Stop the host. Refused with [`Refusal::Busy`] while it [has scans](Status::has_scans),
    /// unless `force`.
    Stop {
        force: bool,
    },
}

/// Why the host did not do what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// A scan runs, or a finished one waits for its computer.
    Busy,
    /// The host takes no other computers, or it does not listen.
    NotOnNetwork,
    /// A request that a newer program sent.
    #[serde(other)]
    Unknown,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::Busy => "a scan runs, or a finished scan waits for its computer",
            Refusal::NotOnNetwork => "the host does not take other computers (no --lan)",
            Refusal::Unknown => "the host does not know this request; update it",
        })
    }
}

pub type Answer = Result<Status, Refusal>;

#[derive(Serialize, Deserialize)]
struct Line {
    token: String,
    #[serde(rename = "do")]
    request: Request,
}

/// What [`FILE`] holds.
#[derive(Serialize, Deserialize)]
struct Place {
    port: u16,
    token: String,
}

/// The file in the config folder that says where the host listens for requests.
const FILE: &str = "host-control.json";

/// Answers requests while it lives.
pub struct Control {
    addr: SocketAddr,
    path: PathBuf,
    token: String,
    stop: Arc<AtomicBool>,
}

impl Control {
    /// Starts to answer requests for the host whose config folder is `config`. `answer` runs on a
    /// thread of its own, one request at a time.
    pub fn start(
        config: &Path,
        answer: impl Fn(Request) -> Answer + Send + 'static,
    ) -> std::io::Result<Control> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let token = Secret::generate().display();
        let path = config.join(FILE);
        write_private(
            &path,
            &serde_json::to_string(&Place {
                port: addr.port(),
                token: token.clone(),
            })?,
        )?;
        let stop = Arc::new(AtomicBool::new(false));
        let (ends, want) = (stop.clone(), token.clone());
        std::thread::Builder::new()
            .name("host-control".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if ends.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Ok(s) = stream
                        && let Err(e) = serve_one(&s, &want, &answer)
                    {
                        log::debug!("a request to the scanner host: {e}");
                    }
                }
            })?;
        Ok(Control {
            addr,
            path,
            token,
            stop,
        })
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Only its own file: a host that started since has written another.
        if read_place(&self.path).is_some_and(|p| p.token == self.token) {
            let _ = std::fs::remove_file(&self.path);
        }
        // Wakes the thread so it sees `stop`.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
    }
}

/// Writes `text` to a new file at `path` that only this user can read.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(text.as_bytes())
}

fn read_place(path: &Path) -> Option<Place> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn read_line(s: &TcpStream) -> std::io::Result<String> {
    let mut line = String::new();
    BufReader::new(s.take(MAX_LINE)).read_line(&mut line)?;
    Ok(line)
}

fn write_line(mut s: &TcpStream, v: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_string(v)?;
    line.push('\n');
    s.write_all(line.as_bytes())
}

fn serve_one(
    s: &TcpStream,
    token: &str,
    answer: &impl Fn(Request) -> Answer,
) -> std::io::Result<()> {
    s.set_read_timeout(Some(TIME))?;
    s.set_write_timeout(Some(TIME))?;
    let line: serde_json::Value = serde_json::from_str(&read_line(s)?)?;
    if line["token"].as_str() != Some(token) {
        return Err(std::io::Error::other("a wrong token"));
    }
    let r = match serde_json::from_value::<Line>(line) {
        Ok(l) => answer(l.request),
        Err(_) => Err(Refusal::Unknown),
    };
    write_line(s, &r)
}

/// Asks the host of config folder `config`. None when no host runs there.
pub fn ask(config: &Path, request: Request) -> Option<Answer> {
    let place = read_place(&config.join(FILE))?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, place.port));
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).ok()?;
    s.set_read_timeout(Some(TIME)).ok()?;
    s.set_write_timeout(Some(TIME)).ok()?;
    write_line(
        &s,
        &Line {
            token: place.token,
            request,
        },
    )
    .ok()?;
    serde_json::from_str(&read_line(&s).ok()?).ok()
}

/// The status of the host that runs on this computer, if one does.
pub fn status(config: &Path) -> Option<Status> {
    ask(config, Request::Status)?.ok()
}

/// Waits until no host answers, for at most `time`; whether none does.
pub fn wait_gone(config: &Path, time: Duration) -> bool {
    let end = std::time::Instant::now() + time;
    loop {
        if status(config).is_none() {
            return true;
        }
        if std::time::Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Waits for a host to answer, for at most `time`.
pub fn wait_running(config: &Path, time: Duration) -> Option<Status> {
    let end = std::time::Instant::now() + time;
    loop {
        if let Some(s) = status(config) {
            return Some(s);
        }
        if std::time::Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flexdrum-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample() -> Status {
        Status {
            kind: Kind::Helper,
            version: "0.3.0".into(),
            name: "Studio".into(),
            port: 48848,
            lan: true,
            simulated: false,
            scanner: Some("848".into()),
            client: None,
            busy: false,
            fraction: 0.0,
            pairing: None,
            paired: false,
            problem: Some(Problem::Other("why".into())),
            kept: 0,
            usual_secret: true,
        }
    }

    #[test]
    fn a_request_gets_its_answer_and_the_file_goes_with_the_host() {
        let dir = temp("control");
        assert!(ask(&dir, Request::Status).is_none());
        let c = Control::start(&dir, |r| match r {
            Request::Stop { force: false } => Err(Refusal::Busy),
            _ => Ok(sample()),
        })
        .unwrap();
        assert_eq!(status(&dir), Some(sample()));
        assert_eq!(
            ask(&dir, Request::Stop { force: false }),
            Some(Err(Refusal::Busy))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(FILE)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
        drop(c);
        assert!(status(&dir).is_none());
        assert!(!dir.join(FILE).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_wrong_token_and_other_bytes_get_no_answer() {
        let dir = temp("control-token");
        let c = Control::start(&dir, |_| panic!("nothing valid was asked")).unwrap();
        for text in [
            "{\"token\":\"no\",\"do\":\"status\"}\n",
            "GET / HTTP/1.1\r\n\r\n",
            "\n",
        ] {
            let mut s = TcpStream::connect(c.addr).unwrap();
            s.write_all(text.as_bytes()).unwrap();
            let mut got = Vec::new();
            let _ = s.read_to_end(&mut got);
            assert!(got.is_empty(), "{text:?}");
        }
        drop(c);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_host_that_ended_leaves_the_file_of_the_next_one() {
        let dir = temp("control-next");
        let old = Control::start(&dir, |_| Ok(sample())).unwrap();
        let new = Control::start(&dir, |_| Ok(sample())).unwrap();
        drop(old);
        assert!(status(&dir).is_some());
        drop(new);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
