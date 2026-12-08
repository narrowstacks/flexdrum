//! `flexctl serve`: a scanner host. Runs the scanner (or the simulator) for one Flexdrum app at
//! a time over the network; see docs/roadmap/network-scanning.md.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use clap::Args;
use flexdrum_library::ConfigDir;
use flexdrum_session::remote::host::{HoldConfig, Host, HostConfig, HostSource};
use flexdrum_session::remote::{DEFAULT_PORT, Secret};
use flextight::sim::SimSpeed;

use crate::Result;

#[derive(Args)]
pub struct ServeArgs {
    /// Serve the simulated Flextight 848 instead of a real scanner.
    #[arg(long)]
    sim: bool,
    /// Listen on every network interface, so other machines can connect. Without it only apps on
    /// this machine can.
    #[arg(long)]
    lan: bool,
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
    let path = a
        .secret_file
        .unwrap_or_else(|| ConfigDir::resolve().root().join("host-secret"));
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
        hold: HoldConfig::default(),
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
    host.wait();
    Ok(())
}
