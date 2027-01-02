//! The program behind Flexdrum's Share this scanner (#952): a menu bar or tray icon that runs the
//! scanner host, so other computers can scan while Flexdrum is closed. It has no window and no
//! GPUI, because old Macs (10.13) that no longer run the app can still have the scanner.
//!
//! The host is [`Serving`], the same as `flexctl serve`; `remote::share` says how the app and this
//! program work together. Usage: `flexdrum-host [--sim]`, and for installers
//! `--stop-for-update`, `--after-update` and `--uninstall`.

// No console window beside the icon; debug builds keep it for the log.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod face;
mod i18n;
mod icon;
mod system;
mod tray;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use flexdrum_library::ConfigDir;
use flexdrum_session::remote::Secret;
use flexdrum_session::remote::compat::{HostInfo, Install};
use flexdrum_session::remote::control::Kind;
use flexdrum_session::remote::host::HostSource;
use flexdrum_session::remote::pairing::PAIR_WINDOW;
use flexdrum_session::remote::serve::{IfTaken, Notice, Options, SECRET_FILE, Serving};
use flexdrum_session::remote::share::{self, Shared};
use flexdrum_session::remote::startup::{self, Entry};

use crate::face::{Act, Face};
use crate::tray::Tray;

/// How often the icon and the menu follow the host.
const TICK: Duration = Duration::from_millis(500);
/// How often the name in Settings is looked at.
const NAME_TICK: Duration = Duration::from_secs(2);
/// An installer stops when this says that a scan runs.
const BUSY: u8 = 2;

fn main() -> ExitCode {
    let config = ConfigDir::resolve();
    init_log(&config);
    let exe = std::env::current_exe().unwrap_or_default();
    let folder = exe.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut sim = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--sim" => sim = true,
            "--stop-for-update" => {
                return match share::stop_for_update(config.root(), &folder) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(_) => ExitCode::from(BUSY),
                };
            }
            "--after-update" => {
                if !share::after_update(config.root()) {
                    return ExitCode::SUCCESS;
                }
            }
            "--uninstall" => {
                share::uninstall(config.root(), &folder);
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::FAILURE;
            }
        }
    }
    i18n::init(language(&config).as_deref());
    system::init();
    match run(config, exe, sim) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("cannot share the scanner: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Writes the log of this run to `Logs/host.log`.
fn init_log(config: &ConfigDir) {
    let mut log = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,mdns_sd=error"),
    );
    let _ = std::fs::create_dir_all(config.logs());
    // Those calls of an installer leave the log of the host that runs.
    let ends = std::env::args().any(|a| a == "--stop-for-update" || a == "--uninstall");
    if !ends && let Ok(f) = std::fs::File::create(config.logs().join("host.log")) {
        log.target(env_logger::Target::Pipe(Box::new(f)));
    }
    log.init();
}

/// The Language setting of the app; None follows the system.
fn language(config: &ConfigDir) -> Option<String> {
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(config.settings()).ok()?).ok()?;
    settings.get("language")?.as_str().map(str::to_string)
}

/// Starts the host for the other computers.
fn share(
    config: &ConfigDir,
    exe: &Path,
    sim: bool,
    name: String,
    restarts: Arc<AtomicBool>,
) -> std::io::Result<Serving> {
    let (secret, _) = Secret::load_or_create(&config.root().join(SECRET_FILE), false)?;
    let install = match Install::of(exe, |f| exe.with_file_name(f).exists()) {
        // Never `flexctl self-update`: this program comes with the app.
        Install::Standalone => Install::App,
        other => other,
    };
    let mut options = Options::new(
        Kind::Helper,
        config.root().into(),
        config.firmware_root(),
        config.spill(),
        secret,
        HostInfo::this(env!("CARGO_PKG_VERSION"), install),
    );
    options.name = name;
    options.if_taken = IfTaken::KeepTrying;
    if sim {
        options.source = HostSource::Simulator;
    }
    Serving::start(options, move |n| match n {
        Notice::Pairing(_) => log::info!("pairing mode is open"),
        Notice::PairingEnded(end) => log::info!("pairing mode ended: {end:?}"),
        Notice::NotAnnounced(e) => log::warn!("the host is not announced on the network: {e}"),
        Notice::Stopped if restarts.load(Ordering::Relaxed) => {}
        Notice::Stopped => {
            // The main thread ends the program, unless it shows a message: nobody has to close
            // that first.
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(3));
                std::process::exit(0);
            });
        }
    })
}

fn run(config: ConfigDir, exe: PathBuf, sim: bool) -> std::io::Result<()> {
    let restarts = Arc::new(AtomicBool::new(false));
    let start = |name: String| share(&config, &exe, sim, name, restarts.clone());
    let mut name = Shared::load(config.root()).shown_name();
    // The name at the last look: a name that somebody still types is not used yet.
    let mut typed = name.clone();
    let mut serving = start(name.clone())?;
    let program = share::helper(&exe);
    let mut at_login = startup::installed(Entry::Helper);
    let mut looked = Instant::now();
    let mut tray = Tray::default();
    while serving.is_running() {
        let status = serving.status();
        if looked.elapsed() >= NAME_TICK {
            looked = Instant::now();
            at_login = startup::installed(Entry::Helper);
            let wanted = Shared::load(config.root()).shown_name();
            let idle = !status.in_use() && status.kept == 0;
            let done = std::mem::replace(&mut typed, wanted.clone()) == wanted;
            if wanted != name && done && idle {
                name = wanted;
                restarts.store(true, Ordering::Relaxed);
                drop(serving);
                restarts.store(false, Ordering::Relaxed);
                serving = start(name.clone())?;
                // The code went with the old host.
                if status.pairing.is_some()
                    && let Err(e) = serving.pair()
                {
                    log::warn!("no new pairing code: {e}");
                }
                continue;
            }
        }
        tray.show(Face::of(&status, at_login));
        match tray.next(TICK) {
            Some(Act::Pair) => match serving.pair() {
                Ok(s) => {
                    let minutes = PAIR_WINDOW.as_secs() / 60;
                    let code = s
                        .pairing
                        .as_ref()
                        .map(|p| p.code.clone())
                        .unwrap_or_default();
                    tray.show(Face::of(&s, at_login));
                    system::tell(
                        &t!("host-pair-title"),
                        &t!(
                            "host-pair-text",
                            name = s.name.as_str(),
                            code = code,
                            minutes = minutes
                        ),
                    );
                }
                Err(e) => log::warn!("no pairing code: {e}"),
            },
            Some(Act::StartAtLogin) => {
                let r = if at_login {
                    startup::remove(Entry::Helper).map(|_| ())
                } else {
                    startup::install(Entry::Helper, &program, &config.logs().join("host.log"))
                };
                if let Err(e) = r {
                    log::warn!("start at login: {e}");
                    system::tell(&t!("host-login-title"), &e);
                }
                at_login = startup::installed(Entry::Helper);
            }
            Some(Act::Look) => {
                let _ = serving.look();
            }
            Some(Act::OpenApp) => {
                if let Err(e) = system::open_app(&exe) {
                    log::warn!("cannot open Flexdrum: {e}");
                }
            }
            Some(Act::Quit { force }) => {
                // A scan that started since the menu opened refuses; the menu then asks.
                if let Err(e) = serving.stop(force) {
                    log::info!("not stopped: {e}");
                }
            }
            None => {}
        }
    }
    Ok(())
}
