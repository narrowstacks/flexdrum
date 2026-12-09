//! `flexctl serve`: a scanner host. Runs the scanner (or the simulator) for one Flexdrum app at
//! a time over the network; see docs/roadmap/network-scanning.md.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use clap::Args;
use flexdrum_library::ConfigDir;
use flexdrum_session::remote::discovery::Advertiser;
use flexdrum_session::remote::host::{HoldConfig, Host, HostConfig, HostSource};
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
}

pub fn run(a: ServeArgs) -> Result<()> {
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
        hold: HoldConfig::new(Spill::new(config.spill(), spill::MEMORY_BOUND)),
    })
    .map_err(|e| format!("listening on port {}: {e}", a.port))?;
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
    let mut advert = if a.lan {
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
        watch_pairing(&host, advert.as_mut());
    }
    host.wait();
    Ok(())
}

/// Reports how pairing mode ends, and stops announcing it.
fn watch_pairing(host: &Host, mut advert: Option<&mut Advertiser>) {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let end = match host.pairing() {
            PairingStatus::Ended(end) => end,
            PairingStatus::Off => return,
            PairingStatus::Open { .. } => continue,
        };
        match end {
            PairingEnd::Paired(peer) => eprintln!("Paired with the Flexdrum app at {}.", peer.ip()),
            PairingEnd::WrongCodes => eprintln!(
                "Pairing ended after {MAX_FAILURES} wrong codes; restart with --pair for a new code."
            ),
            PairingEnd::TimedOut => {
                eprintln!("Pairing ended (time is up); restart with --pair for a new code.")
            }
        }
        if let Some(ad) = advert.as_deref_mut()
            && let Err(e) = ad.set_pairing(false)
        {
            log::warn!("could not update the network announcement: {e}");
        }
        return;
    }
}
