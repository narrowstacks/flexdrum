//! The control connection: other programs of the same user on this computer, such as the Stream
//! Deck plugin (`integrations/streamdeck`), run commands and move sliders through it, and see what
//! the app shows. `docs/control-protocol.md` has the messages.
//!
//! It is a Unix socket or a Windows named pipe (`platform::listen_control`), never a network port,
//! so no other computer, user or web page can reach it. This file has the messages and the
//! connections; `workspace/control.rs` does what they ask. It has no GPUI, so it tests alone.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::Arc;

use async_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};

use crate::platform::{self, ControlClient};
use crate::single_instance::instance_name;

/// Goes up when a program written for the old messages would misread the new ones.
pub const PROTOCOL: u32 = 1;

/// The file in the config folder that says where the running copy listens.
pub const ADDRESS_FILE: &str = "control.json";

/// The longest request line. A longer one ends the connection.
const MAX_LINE: u64 = 64 * 1024;

/// Messages waiting for one watcher. One that does not read them is dropped, not waited for.
const WATCH_QUEUE: usize = 32;

/// One line from a program.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Request {
    /// The catalog and the state now, then each change, until the program disconnects.
    Watch,
    /// A command of the menus.
    Command { name: String },
    /// A slider by whole steps, up or down.
    Step { slider: String, steps: i32 },
    /// A slider back to its start.
    Reset { slider: String },
    /// Apply a setup to the selected pictures.
    Setup { id: String },
}

/// Why a request did nothing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// The line is not a request that this version knows.
    BadRequest,
    /// No such command, slider or setup.
    Unknown,
    /// It does nothing now, like a dimmed menu command.
    NotNow,
    /// The main window is closed.
    NoWindow,
}

/// What a program can ask for.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Catalog {
    pub protocol: u32,
    pub commands: Vec<Named>,
    pub sliders: Vec<Named>,
    pub setups: Vec<Named>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Named {
    pub id: String,
    /// In the app's language.
    pub name: String,
    /// The menu, tool or folder that it is in.
    pub group: String,
}

/// What the app shows now.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct State {
    /// The main window is open.
    pub window: bool,
    /// The commands that do nothing now.
    pub off: Vec<String>,
    /// The commands with a check mark.
    pub on: Vec<String>,
    /// The sliders of the selected picture that work now.
    pub sliders: BTreeMap<String, SliderNow>,
    pub scan: ScanNow,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SliderNow {
    /// As the app writes it, such as "+0.25 EV".
    pub value: String,
    /// Where the handle is, 0 to 1.
    pub at: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ScanNow {
    /// The scanner works: a preview, a scan or something else.
    pub busy: bool,
    /// How far a scan is.
    pub percent: Option<u8>,
    /// Such as "1/2 · 3 min left".
    pub caption: String,
}

/// One line to a program.
#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Message<'a> {
    Ok(bool),
    Error(Refusal),
    Catalog(&'a Catalog),
    State(&'a State),
}

impl Message<'_> {
    pub fn line(&self) -> Arc<str> {
        let mut s = serde_json::to_string(self).expect("plain data");
        s.push('\n');
        s.into()
    }
}

/// What a connection wants from the app.
pub enum Call {
    Do(Request, Sender<Result<(), Refusal>>),
    /// Lines for a program that watches.
    Watch(Sender<Arc<str>>),
}

/// Listens for programs, and says where in the config folder. Their requests go to `calls`.
pub fn serve(config_root: &Path, calls: Sender<Call>) -> std::io::Result<()> {
    let address = platform::listen_control(
        &format!("{}-ctl", instance_name(config_root)),
        config_root,
        Arc::new(move |client| talk(client, &calls)),
    )?;
    // Renamed into place, so a program never reads half of it.
    let file = config_root.join(ADDRESS_FILE);
    let new = file.with_extension("json.new");
    let text = serde_json::json!({ "protocol": PROTOCOL, "address": address }).to_string();
    std::fs::create_dir_all(config_root)?;
    std::fs::write(&new, text)?;
    std::fs::rename(&new, &file)
}

/// One program's connection, until it disconnects. Each request gets one line back before the
/// next is read, so neither side waits to write while the other writes.
fn talk(client: ControlClient, calls: &Sender<Call>) {
    let mut read = BufReader::new(client.read);
    let mut write = client.write;
    let mut line = String::new();
    loop {
        line.clear();
        match read.by_ref().take(MAX_LINE).read_line(&mut line) {
            Ok(n) if n > 0 && line.ends_with('\n') => {}
            _ => return,
        }
        let done = match serde_json::from_str(&line) {
            Ok(Request::Watch) => return watch(write, calls),
            Ok(request) => {
                let (reply, replied) = async_channel::bounded(1);
                if calls.send_blocking(Call::Do(request, reply)).is_err() {
                    return;
                }
                let Ok(done) = replied.recv_blocking() else {
                    return;
                };
                done
            }
            Err(_) => Err(Refusal::BadRequest),
        };
        let reply = match done {
            Ok(()) => Message::Ok(true),
            Err(why) => Message::Error(why),
        };
        if write.write_all(reply.line().as_bytes()).is_err() {
            return;
        }
    }
}

fn watch(mut write: Box<dyn Write + Send>, calls: &Sender<Call>) {
    let (tx, rx): (_, Receiver<Arc<str>>) = async_channel::bounded(WATCH_QUEUE);
    if calls.send_blocking(Call::Watch(tx)).is_err() {
        return;
    }
    while let Ok(line) = rx.recv_blocking() {
        if write.write_all(line.as_bytes()).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_read_as_documented() {
        let read = |s: &str| serde_json::from_str::<Request>(s).ok();
        assert_eq!(read(r#"{"do":"watch"}"#), Some(Request::Watch));
        assert_eq!(
            read(r#"{"do":"step","slider":"exp","steps":-2}"#),
            Some(Request::Step {
                slider: "exp".into(),
                steps: -2
            })
        );
        assert_eq!(read(r#"{"do":"erase"}"#), None);
    }

    #[test]
    fn messages_are_one_line_each() {
        assert_eq!(&*Message::Ok(true).line(), "{\"ok\":true}\n");
        assert_eq!(
            &*Message::Error(Refusal::NotNow).line(),
            "{\"error\":\"not-now\"}\n"
        );
    }

    /// A real socket (or pipe on Windows) with an app that refuses what it does not know.
    #[test]
    fn a_program_asks_and_watches() {
        let dir = std::env::temp_dir().join(format!("flexdrum-control-{}", std::process::id()));
        let (tx, rx) = async_channel::unbounded();
        serve(&dir, tx.clone()).unwrap();
        // A second copy with the same folder does not take the address over.
        assert!(serve(&dir, tx).is_err());
        std::thread::spawn(move || {
            while let Ok(call) = rx.recv_blocking() {
                match call {
                    Call::Do(Request::Command { name }, reply) if name == "Scan" => {
                        reply.send_blocking(Ok(())).unwrap()
                    }
                    Call::Do(_, reply) => reply.send_blocking(Err(Refusal::Unknown)).unwrap(),
                    Call::Watch(to) => {
                        let state = State::default();
                        to.send_blocking(Message::State(&state).line()).unwrap();
                    }
                }
            }
        });
        let said: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(ADDRESS_FILE)).unwrap()).unwrap();
        let address = said["address"].as_str().unwrap().to_string();

        #[cfg(unix)]
        let mut to = std::os::unix::net::UnixStream::connect(&address).unwrap();
        #[cfg(windows)]
        let mut to = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&address)
            .unwrap();
        let mut from = BufReader::new(to.try_clone().unwrap());
        let mut ask = |line: &str| {
            writeln!(to, "{line}").unwrap();
            let mut back = String::new();
            from.read_line(&mut back).unwrap();
            back
        };
        assert_eq!(ask(r#"{"do":"command","name":"Scan"}"#), "{\"ok\":true}\n");
        assert_eq!(
            ask(r#"{"do":"setup","id":"x"}"#),
            "{\"error\":\"unknown\"}\n"
        );
        assert_eq!(ask("hello"), "{\"error\":\"bad-request\"}\n");
        assert!(ask(r#"{"do":"watch"}"#).starts_with("{\"state\":{\"window\":false"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
