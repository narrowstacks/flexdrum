//! `flexctl service`: the scanner host as a startup service of this user, so that nobody needs an
//! open terminal. The service itself is `flexctl serve`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Args, Subcommand};
use flexdrum_library::ConfigDir;
use flexdrum_session::remote::compat::Install;
use flexdrum_session::remote::control::{self, Kind, Problem, Request, Status};
use flexdrum_session::remote::startup::{self, Entry, Program};

use crate::Result;
use crate::serve::{ServeArgs, print_code};

#[derive(Args)]
pub struct ServiceArgs {
    #[command(subcommand)]
    cmd: ServiceCmd,
}

#[derive(Subcommand)]
enum ServiceCmd {
    /// Start the scanner host now and each time you log in. Takes the options of `serve`; install
    /// again to change them. Needs no administrator password.
    Install(ServeArgs),
    /// Stop the service and do not start it again. Keeps the secret, the scanner firmware and the
    /// paired computers.
    Remove {
        /// Also when this loses a scan that runs or that waits for its computer.
        #[arg(long)]
        force: bool,
    },
    /// Show a new pairing code from the scanner host that runs on this computer.
    Pair,
    /// Show whether the service is installed and what the scanner host does now.
    Status,
}

/// How long the service may take to start or to end.
const WAIT: Duration = Duration::from_secs(20);

pub fn run(a: ServiceArgs) -> Result<()> {
    let config = ConfigDir::resolve();
    match a.cmd {
        ServiceCmd::Install(args) => install(&config, &args),
        ServiceCmd::Remove { force } => remove(&config, force),
        ServiceCmd::Pair => pair(&config),
        ServiceCmd::Status => {
            status(&config);
            Ok(())
        }
    }
}

/// What the service prints on macOS and Windows; Linux keeps it in the journal.
pub fn log_file(config: &ConfigDir) -> PathBuf {
    config.logs().join("host-service.log")
}

fn install(config: &ConfigDir, args: &ServeArgs) -> Result<()> {
    if crate::self_update::install_kind() == Install::AppImage {
        return Err(
            "flexctl inside an AppImage has no fixed place to start from; install flexctl on \
                    its own first"
                .into(),
        );
    }
    if startup::installed(Entry::Helper) {
        return Err(
            "Flexdrum already shares the scanner when you log in; turn that off in \
                    Flexdrum's Settings > Connect first"
                .into(),
        );
    }
    // What can fail comes before the service that runs ends.
    let program = Program {
        path: program()?,
        args: args.for_service()?,
    };
    let runs = control::status(config.root());
    match runs {
        Some(s) if s.kind != Kind::Service => return Err(already_shares(&s).into()),
        Some(_) => stop(config, false)?,
        None => {}
    }
    startup::install(Entry::Service, &program, &log_file(config))?;
    let Some(s) = control::wait_running(config.root(), WAIT) else {
        return Err(format!(
            "the service is installed, but the scanner host did not start; {}",
            where_log(config)
        )
        .into());
    };
    eprintln!(
        "{} shares its scanner now, and each time you log in.",
        s.name
    );
    if startup::LINGERS {
        eprintln!("To start it with the computer, before you log in, run: loginctl enable-linger");
        if !args.simulated() && !Path::new("/etc/udev/rules.d/61-flexdrum-host.rules").exists() {
            eprintln!(
                "While you are not at the computer, the service may not use the scanner. To let \
                 it, run this once, then restart the computer:\n  curl -fsSL \
                 https://raw.githubusercontent.com/narrowstacks/flexdrum/main/packaging/linux/scanner-access.sh \
                 | sudo sh -s -- --host"
            );
        }
    }
    if args.takes_others() {
        pair(config)
    } else {
        eprintln!(
            "Only this machine can connect; install it again with --lan to let other machines \
             connect."
        );
        Ok(())
    }
}

fn remove(config: &ConfigDir, force: bool) -> Result<()> {
    if control::status(config.root()).is_some_and(|s| s.kind == Kind::Service) {
        stop(config, force)?;
    }
    if startup::remove(Entry::Service)? {
        eprintln!(
            "The service is removed. The secret, the firmware and the paired computers stay."
        );
    } else {
        eprintln!("No service is installed.");
    }
    Ok(())
}

/// Ends the service that runs.
fn stop(config: &ConfigDir, force: bool) -> Result<()> {
    match control::ask(config.root(), Request::Stop { force }) {
        Some(Err(control::Refusal::Busy)) => {
            return Err(
                "a scan runs, or a finished scan waits for its computer; wait until it has the \
                        scan, or lose the scan with flexctl service remove --force"
                    .into(),
            );
        }
        Some(Err(e)) => return Err(e.to_string().into()),
        Some(Ok(_)) | None => {}
    }
    if control::wait_gone(config.root(), WAIT) {
        Ok(())
    } else {
        Err("the scanner host did not stop".into())
    }
}

fn pair(config: &ConfigDir) -> Result<()> {
    let s = control::ask(config.root(), Request::Pair)
        .ok_or(
            "no scanner host runs on this computer; start one with flexctl service install --lan",
        )?
        .map_err(|e| e.to_string())?;
    let p = s.pairing.ok_or("the host gave no pairing code")?;
    print_code(&p.code);
    Ok(())
}

fn status(config: &ConfigDir) {
    println!(
        "Service: {}",
        if startup::installed(Entry::Service) {
            "installed"
        } else {
            "not installed"
        }
    );
    let mut now = control::status(config.root());
    if matches!(&now, Some(s) if s.problem == Some(Problem::NoScanner)) {
        // Somebody can have turned it on since the last search.
        control::ask(config.root(), Request::Look);
        std::thread::sleep(Duration::from_secs(1));
        now = control::status(config.root());
    }
    let Some(s) = now else {
        println!("Scanner host: not running");
        if startup::installed(Entry::Service) {
            println!("{}", where_log(config));
        }
        return;
    };
    println!(
        "Scanner host: {} on port {}, {} {}",
        s.name,
        s.port,
        started_by(s.kind),
        s.version
    );
    println!("State: {}", state(&s));
    if !s.lan {
        println!("Only this machine can connect (no --lan).");
    }
}

fn state(s: &Status) -> String {
    let by = match s.client {
        Some(ip) => format!("in use by {ip}"),
        None => "ready".into(),
    };
    match &s.problem {
        _ if s.busy => format!("{by}, {:.0}% of a scan", s.fraction * 100.0),
        Some(Problem::NoScanner) => "no scanner found; turn it on".into(),
        Some(Problem::NoFirmware) => "the scanner needs its firmware".into(),
        Some(Problem::PortTaken) => "another program uses the port".into(),
        Some(Problem::Other(e)) => e.clone(),
        None => by,
    }
}

fn started_by(k: Kind) -> &'static str {
    match k {
        Kind::Serve => "flexctl serve",
        Kind::Service => "the flexctl service",
        Kind::Helper => "Flexdrum",
    }
}

/// Only one host per computer: why another one cannot start.
pub fn already_shares(s: &Status) -> String {
    let how = match s.kind {
        Kind::Serve => "stop that flexctl serve first",
        Kind::Service => "run flexctl service remove first",
        Kind::Helper => "turn off Share this scanner in Flexdrum's Settings > Connect first",
    };
    format!(
        "{} already shares the scanner on port {}; {how}",
        started_by(s.kind),
        s.port
    )
}

fn where_log(config: &ConfigDir) -> String {
    startup::service_log(&log_file(config))
}

/// The flexctl that the service starts: the one on the PATH when it is this program, because a
/// package manager's link there stays the same over updates.
fn program() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let real = std::fs::canonicalize(&exe)?;
    let name = exe.file_name().ok_or("flexctl has no file name")?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    Ok(std::env::split_paths(&path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| std::fs::canonicalize(p).is_ok_and(|p| p == real))
        .unwrap_or(exe))
}
