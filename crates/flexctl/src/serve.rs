//! `flexctl serve`: a scanner host. Runs the scanner (or the simulator) for one Flexdrum app at
//! a time over the network; see docs/roadmap/network-scanning.md.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use clap::Args;
use flexdrum_library::ConfigDir;
use flexdrum_session::remote::compat::{HostInfo, Install};
use flexdrum_session::remote::discovery::Advertiser;
use flexdrum_session::remote::host::{
    HoldConfig, Host, HostConfig, HostSource, KEEP_FOR, MAX_CLIENTS, RemoteUpdate,
};
use flexdrum_session::remote::pairing::{
    MAX_FAILURES, PAIR_WINDOW, PairingCode, PairingEnd, PairingStatus,
};
use flexdrum_session::remote::{DEFAULT_PORT, Secret};
use flexdrum_session::spill::{self, Spill};
use flextight::sim::SimSpeed;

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
}

/// A number of hours above zero.
fn positive_hours(s: &str) -> std::result::Result<f64, String> {
    match s.parse::<f64>() {
        Ok(h) if h > 0.0 && h.is_finite() => Ok(h),
        _ => Err(format!("{s} is not a number of hours above 0")),
    }
}

pub fn run(a: ServeArgs) -> Result<()> {
    let install = crate::self_update::install_kind();
    let update = (!a.no_remote_update && install == Install::Standalone)
        .then(remote_update)
        .flatten();
    let config = ConfigDir::resolve();
    let path = a
        .secret_file
        .unwrap_or_else(|| config.root().join("host-secret"));
    let (secret, new) = Secret::load_or_create(&path, a.new_secret)
        .map_err(|e| format!("secret {}: {e}", path.display()))?;
    let ip = if a.lan {
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    } else {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    };
    let name = a
        .name
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_else(|| "Flexdrum scanner host".into());
    let code = a.pair.then(PairingCode::generate);
    // Before any client, so that apps can show which scanner this host has. One turned on later
    // shows after the first connection.
    let scanner = (a.lan && !a.sim)
        .then(|| flextight::discover(&[&flextight::discovery::ScsiSource]))
        .and_then(|found| found.candidates.first()?.exact_model());
    let host = Host::start(HostConfig {
        bind: SocketAddr::new(ip, a.port),
        secret: secret.clone(),
        source: if a.sim {
            HostSource::Simulator
        } else {
            HostSource::Scanner
        },
        name: name.clone(),
        sim_speed: SimSpeed::from_env(SimSpeed::REALISTIC),
        pairing: code.clone(),
        hold: HoldConfig {
            keep_for: std::time::Duration::from_secs_f64(a.hold_hours * 3600.0),
            clients: a.hold_clients,
            ..HoldConfig::new(Spill::new(config.spill(), a.hold_memory << 20))
        },
        info: HostInfo::this(env!("CARGO_PKG_VERSION"), install),
        update,
        firmware: Some(config.firmware_root()),
        accept_firmware: !a.no_remote_firmware,
    })
    .map_err(|e| format!("listening on port {}: {e}", a.port))?;
    host.note_scanner(scanner);
    let what = if a.sim {
        "the simulator"
    } else {
        "the first Flextight found"
    };
    eprintln!("{name} serves {what} on {}", host.addr());
    if !a.lan {
        eprintln!("Only this machine can connect; add --lan to let other machines connect.");
    }
    eprintln!(
        "Secret{}: {} (kept in {})",
        if new { " (new)" } else { "" },
        secret.display(),
        path.display()
    );
    let advert = if a.lan {
        match Advertiser::start(&name, host.addr().port(), code.is_some()) {
            Ok(ad) => Some(ad),
            Err(e) => {
                eprintln!(
                    "Could not announce the host on the network ({e}); apps can still enter its address."
                );
                None
            }
        }
    } else {
        None
    };
    if let Some(code) = &code {
        eprintln!(
            "Pairing code: {} (type it in Flexdrum's Settings > Scanning; open for {} minutes or {} wrong codes)",
            code.display(),
            PAIR_WINDOW.as_secs() / 60,
            MAX_FAILURES
        );
    }
    watch(&host, advert, code.is_some(), a.sim);
    host.wait();
    Ok(())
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

/// While the host runs: reports how pairing mode ends, and keeps the announcement right about it
/// and about the scanner.
fn watch(host: &Host, mut advert: Option<Advertiser>, mut pairing: bool, simulated: bool) {
    let mut told = None;
    while host.is_running() && (pairing || advert.is_some()) {
        let scanner = host.scanner();
        if told != scanner
            && let Some(ad) = &mut advert
        {
            told = scanner;
            warn_unannounced(ad.set_scanner(scanner.map(|m| (m, simulated))));
        }
        if pairing && let Some(end) = pairing_end(host) {
            pairing = false;
            if let Some(end) = end {
                report_pairing(end);
                if let Some(ad) = &mut advert {
                    warn_unannounced(ad.set_pairing(false));
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

fn warn_unannounced(r: std::result::Result<(), String>) {
    if let Err(e) = r {
        log::warn!("could not update the network announcement: {e}");
    }
}

/// None while pairing mode is open; else how it ended, if it was ever on.
fn pairing_end(host: &Host) -> Option<Option<PairingEnd>> {
    match host.pairing() {
        PairingStatus::Ended(end) => Some(Some(end)),
        PairingStatus::Off => Some(None),
        PairingStatus::Open { .. } => None,
    }
}

fn report_pairing(end: PairingEnd) {
    match end {
        PairingEnd::Paired(peer) => eprintln!("Paired with the Flexdrum app at {}.", peer.ip()),
        PairingEnd::WrongCodes => eprintln!(
            "Pairing ended after {MAX_FAILURES} wrong codes; restart with --pair for a new code."
        ),
        PairingEnd::TimedOut => {
            eprintln!("Pairing ended (time is up); restart with --pair for a new code.")
        }
    }
}
