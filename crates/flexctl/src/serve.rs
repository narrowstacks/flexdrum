//! `flexctl serve`: a scanner host. Runs the scanner (or the simulator) for one Flexdrum app at
//! a time over the network; see docs/roadmap/network-scanning.md.

use std::path::PathBuf;
use std::time::Duration;

use clap::Args;
use flexdrum_library::ConfigDir;
use flexdrum_session::remote::compat::{HostInfo, Install};
use flexdrum_session::remote::control::{self, Kind};
use flexdrum_session::remote::host::{HoldConfig, HostSource, KEEP_FOR, MAX_CLIENTS, RemoteUpdate};
use flexdrum_session::remote::pairing::{MAX_FAILURES, PAIR_WINDOW, PairingEnd};
use flexdrum_session::remote::serve::{IfTaken, Notice, Options, SECRET_FILE, Serving};
use flexdrum_session::remote::{DEFAULT_PORT, Secret};
use flexdrum_session::spill::{self, Spill};

use crate::Result;

#[derive(Args)]
pub struct ServeArgs {
    /// Serve the simulated Flextight 848 instead of a real scanner.
    #[arg(long)]
    sim: bool,
    /// Listen on every network interface, so other machines can connect, and announce the host
    /// on the local network (mDNS) so apps list it. Without it only apps on this machine can.
    #[arg(long)]
    lan: bool,
    /// Show a short code to type in the app's Settings, which then receives the secret. Pairing
    /// ends when an app pairs, after a few wrong codes, or after five minutes.
    #[arg(long)]
    pair: bool,
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,
    /// The file holding the secret clients must give (default: host-secret in the app's config
    /// folder). Created with a new random secret when missing.
    #[arg(long)]
    secret_file: Option<PathBuf>,
    /// Replace the secret with a new one (apps paired with the old one must be given the new one).
    #[arg(long)]
    new_secret: bool,
    /// The name apps show for this host (default: the computer's name).
    #[arg(long)]
    name: Option<String>,
    /// Refuse the app's Update Host. Without it, an app with the secret can make a standalone
    /// flexctl update itself (`self-update`, signed releases only) and start again.
    #[arg(long)]
    no_remote_update: bool,
    /// Refuse scanner firmware from the app. Without it, an app with the secret can send the
    /// firmware it imported when this host has none; the host checks it as `flexctl firmware
    /// import` does and never replaces a verified set with one that is not.
    #[arg(long)]
    no_remote_firmware: bool,
    /// Hours to keep a scan finished after the app's connection dropped, for the app to collect
    /// when it connects again.
    #[arg(long, default_value_t = KEEP_FOR.as_secs_f64() / 3600.0, value_parser = positive_hours)]
    hold_hours: f64,
    /// MiB of kept scans held in memory; past it their rows wait in files in the config
    /// folder's spill folder.
    #[arg(long, default_value_t = spill::MEMORY_BOUND >> 20)]
    hold_memory: usize,
    /// Apps whose dropped scans are kept at once; one more replaces the one kept longest.
    #[arg(long, default_value_t = MAX_CLIENTS, value_parser = clap::builder::TypedValueParser::map(clap::value_parser!(u16).range(1..), usize::from))]
    hold_clients: usize,
    /// Set by `flexctl service install`: the system started this host, so nobody reads what it
    /// prints.
    #[arg(long, hide = true)]
    service: bool,
    /// The config folder of the user who installed the service, when the environment named it.
    #[arg(long, hide = true)]
    config_dir: Option<PathBuf>,
}

impl ServeArgs {
    fn config(&self) -> ConfigDir {
        match &self.config_dir {
            Some(d) => ConfigDir::at(d),
            None => ConfigDir::resolve(),
        }
    }

    pub fn takes_others(&self) -> bool {
        self.lan
    }

    pub fn simulated(&self) -> bool {
        self.sim
    }

    /// The secret, and whether it is new.
    fn secret(&self) -> Result<(Secret, bool, PathBuf)> {
        let path = match &self.secret_file {
            Some(p) => p.clone(),
            None => self.config().root().join(SECRET_FILE),
        };
        let (secret, new) = Secret::load_or_create(&path, self.new_secret)
            .map_err(|e| format!("secret {}: {e}", path.display()))?;
        Ok((secret, new, path))
    }

    /// The arguments that start this host as the service. A new secret is made here, once, and not
    /// each time the service starts.
    pub fn for_service(&self) -> Result<Vec<String>> {
        self.secret()?;
        let mut args = vec!["serve".to_string(), "--service".into()];
        let mut flag = |on: bool, name: &str| {
            if on {
                args.push(name.into());
            }
        };
        flag(self.sim, "--sim");
        flag(self.lan, "--lan");
        flag(self.no_remote_update, "--no-remote-update");
        flag(self.no_remote_firmware, "--no-remote-firmware");
        let mut value = |name: &str, v: String| args.extend([name.to_string(), v]);
        value("--port", self.port.to_string());
        value("--hold-hours", self.hold_hours.to_string());
        value("--hold-memory", self.hold_memory.to_string());
        value("--hold-clients", self.hold_clients.to_string());
        if let Some(n) = &self.name {
            // One word, so that a name can start with a dash.
            args.push(format!("--name={n}"));
        }
        // The service starts in another folder.
        let absolute = |p: PathBuf| -> Result<String> {
            let p = std::path::absolute(&p)?;
            let text = p.to_str();
            Ok(text
                .ok_or_else(|| format!("{} is not Unicode text", p.display()))?
                .to_string())
        };
        if let Some(p) = &self.secret_file {
            args.extend(["--secret-file".into(), absolute(p.clone())?]);
        }
        // The service does not get this shell's environment.
        if [flexdrum_library::config::ENV_VAR, "XDG_CONFIG_HOME"]
            .iter()
            .any(|v| std::env::var_os(v).is_some())
        {
            let root = self.config().root().to_path_buf();
            args.extend(["--config-dir".into(), absolute(root)?]);
        }
        Ok(args)
    }
}

/// A number of hours above zero.
fn positive_hours(s: &str) -> std::result::Result<f64, String> {
    match s.parse::<f64>() {
        Ok(h) if h > 0.0 && h.is_finite() => Ok(h),
        _ => Err(format!("{s} is not a number of hours above 0")),
    }
}

pub fn run(a: ServeArgs) -> Result<()> {
    let config = a.config();
    if a.service {
        leave_console(&config);
    }
    let install = crate::self_update::install_kind();
    let update = (!a.no_remote_update && install == Install::Standalone)
        .then(remote_update)
        .flatten();
    let (secret, new, path) = a.secret()?;
    let (kind, if_taken) = if a.service {
        // The service before an update or other options can need a moment to end.
        (Kind::Service, IfTaken::Fail(Duration::from_secs(10)))
    } else {
        (Kind::Serve, IfTaken::Fail(Duration::ZERO))
    };
    let mut options = Options::new(
        kind,
        config.root().into(),
        config.firmware_root(),
        config.spill(),
        secret.clone(),
        HostInfo::this(env!("CARGO_PKG_VERSION"), install),
    );
    options.lan = a.lan;
    options.announce = a.lan;
    options.port = a.port;
    options.pair = a.pair;
    options.update = update;
    options.accept_firmware = !a.no_remote_firmware;
    options.if_taken = if_taken;
    options.hold = HoldConfig {
        keep_for: Duration::from_secs_f64(a.hold_hours * 3600.0),
        clients: a.hold_clients,
        ..HoldConfig::new(Spill::new(config.spill(), a.hold_memory << 20))
    };
    if a.sim {
        options.source = HostSource::Simulator;
    }
    if let Some(name) = a.name {
        options.name = name;
    }
    let name = options.name.clone();
    let service = a.service;
    // The host's name and address come first, then what happens.
    let (tell, happened) = std::sync::mpsc::channel();
    let notice = move |n| {
        let _ = tell.send(n);
    };
    let serving = Serving::start(options, notice).map_err(|e| {
        match control::status(config.root()).filter(|s| s.port == a.port) {
            Some(s) => crate::service::already_shares(&s),
            None => format!("listening on port {}: {e}", a.port),
        }
    })?;
    let what = if a.sim {
        "the simulator"
    } else {
        "the first Flextight found"
    };
    if let Some(addr) = serving.addr() {
        eprintln!("{name} serves {what} on {addr}");
    }
    if !a.lan {
        eprintln!("Only this machine can connect; add --lan to let other machines connect.");
    }
    // What a service prints goes to a log, where the secret must not be.
    if !service {
        eprintln!(
            "Secret{}: {} (kept in {})",
            if new { " (new)" } else { "" },
            secret.display(),
            path.display()
        );
    }
    let printer = std::thread::spawn(move || happened.iter().for_each(|n| report(n, service)));
    serving.wait();
    let _ = printer.join();
    Ok(())
}

/// Windows opens a console window for a scheduled `flexctl`: closes it, and writes to the log file
/// from here on. The other systems give a service no window and keep what it prints.
fn leave_console(config: &ConfigDir) {
    #[cfg(windows)]
    {
        use std::os::windows::io::IntoRawHandle;
        use windows_sys::Win32::System::Console::{FreeConsole, STD_ERROR_HANDLE, SetStdHandle};
        let _ = std::fs::create_dir_all(config.logs());
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(crate::service::log_file(config));
        // SAFETY: plain calls; the handle stays open for the rest of the run.
        unsafe {
            FreeConsole();
            if let Ok(f) = log {
                SetStdHandle(STD_ERROR_HANDLE, f.into_raw_handle());
            }
        }
    }
    #[cfg(not(windows))]
    let _ = config;
}

/// The app's Update Host for this standalone flexctl: `flexctl self-update`, then this program
/// again with the same arguments. The path is read now: after the update it names the new file.
fn remote_update() -> Option<RemoteUpdate> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let run_exe = exe.clone();
    Some(RemoteUpdate {
        run: std::sync::Arc::new(move || {
            eprintln!("The Flexdrum app asked for an update; running flexctl self-update.");
            let out = std::process::Command::new(&run_exe)
                .arg("self-update")
                .output()
                .map_err(|e| format!("cannot run {}: {e}", run_exe.display()))?;
            let said = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
            if out.status.success() {
                Ok(said(&out.stdout))
            } else {
                Err(said(&out.stderr))
            }
        }),
        restart: std::sync::Arc::new(move || {
            eprintln!("Starting again on the new flexctl.");
            let e = restart(&exe, &args);
            eprintln!("Could not start the new flexctl ({e}); start flexctl serve again.");
            std::process::exit(1);
        }),
    })
}

/// Replaces this process with `exe args` (the same process id, so a service manager keeps
/// it). Returns only on failure.
#[cfg(unix)]
fn restart(exe: &std::path::Path, args: &[std::ffi::OsString]) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(exe).args(args).exec()
}

/// Windows cannot replace a running process: starts `exe args` in this console and ends this
/// one. Returns only on failure.
#[cfg(windows)]
fn restart(exe: &std::path::Path, args: &[std::ffi::OsString]) -> std::io::Error {
    match std::process::Command::new(exe).args(args).spawn() {
        Ok(_) => std::process::exit(0),
        Err(e) => e,
    }
}

fn report(n: Notice, service: bool) {
    match n {
        Notice::Pairing(_) if service => eprintln!("Pairing mode is open."),
        Notice::Pairing(code) => print_code(&code.display()),
        Notice::PairingEnded(PairingEnd::Paired(peer)) => {
            eprintln!("Paired with the Flexdrum app at {}.", peer.ip());
        }
        Notice::PairingEnded(PairingEnd::WrongCodes) => eprintln!(
            "Pairing ended after {MAX_FAILURES} wrong codes; for a new code, run flexctl service pair."
        ),
        Notice::PairingEnded(PairingEnd::TimedOut) => {
            eprintln!("Pairing ended (time is up); for a new code, run flexctl service pair.");
        }
        Notice::Stopped => {}
        Notice::NotAnnounced(e) => eprintln!(
            "Could not announce the host on the network ({e}); apps can still enter its address."
        ),
    }
}

/// Says the pairing code, and where to type it.
pub fn print_code(code: &str) {
    eprintln!(
        "Pairing code: {code} (type it in Flexdrum's Settings > Connect on the other computer; open \
         for {} minutes or {MAX_FAILURES} wrong codes)",
        PAIR_WINDOW.as_secs() / 60,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        args: ServeArgs,
    }

    #[test]
    fn the_service_starts_with_the_same_options() {
        let dir = std::env::temp_dir().join(format!("flexctl-service-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let secret = dir.join("s").display().to_string();
        let given = [
            "x",
            "--sim",
            "--lan",
            "--pair",
            "--new-secret",
            "--port",
            "5",
            "--name=-A b",
            "--hold-hours",
            "1.5",
            "--secret-file",
            &secret,
            "--no-remote-firmware",
        ];
        let words = Cli::parse_from(given).args.for_service().unwrap();
        assert_eq!(words[0], "serve");
        let a = Cli::parse_from(&words).args;
        assert!(a.service && a.sim && a.lan && a.no_remote_firmware && !a.no_remote_update);
        // Once, at the install.
        assert!(!a.pair && !a.new_secret);
        assert_eq!((a.port, a.hold_hours), (5, 1.5));
        assert_eq!(a.name.as_deref(), Some("-A b"));
        assert_eq!(a.secret_file, Some(dir.join("s")));
        assert!(dir.join("s").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
