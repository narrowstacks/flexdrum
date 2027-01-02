//! `flexctl firmware`: import the scanner firmware from a FlexColor download into the folder the
//! app uses, or show what is there (`flextight::firmware::import`).

use std::path::{Path, PathBuf};

use clap::Subcommand;
use flextight::firmware::Kit;
use flextight::firmware::driver;
use flextight::firmware::import::{self, Manifest};
use flextight::firmware::profiles;
use flextight::model::Model;
use flextight::transport::driver::{self as system, Install};

use flexdrum_library::ConfigDir;

use crate::Result;

#[derive(Subcommand)]
pub enum FirmwareCmd {
    /// Copy the firmware of every scanner out of a FlexColor installer (Mac or Windows download,
    /// .zip, .exe, an installed FlexColor.app or program folder) after checking it.
    Import {
        source: PathBuf,
        /// Firmware folder (default: the app's, see `flexctl firmware show`).
        #[arg(long)]
        root: Option<PathBuf>,
        /// A scanner whose firmware must be there, such as 848, x1 or photo: without it, import
        /// nothing. Repeat it for more than one.
        #[arg(long = "model", value_parser = model)]
        models: Vec<Model>,
        /// Only find and check the files; write nothing.
        #[arg(long)]
        check: bool,
    },
    /// Windows: add Hasselblad's scanner driver, which `import` keeps from the Windows FlexColor
    /// download. Windows asks for the permission of an administrator.
    AddDriver {
        /// Firmware folder (default: the app's).
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Show the imported sets and where they are.
    Show {
        /// Firmware folder (default: the app's).
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

fn model(key: &str) -> std::result::Result<Model, String> {
    Model::from_key(&key.to_ascii_lowercase()).ok_or_else(|| {
        let keys = Model::ALL.map(Model::key);
        format!("no scanner {key:?}; use one of {}", keys.join(", "))
    })
}

fn print(m: &Manifest) {
    println!("set       {}", m.model);
    println!("status    {}", m.status());
    println!("source    {}", m.source);
    for f in &m.files {
        println!(
            "{:<11} {:<5} {:>7} bytes  sha256 {}  {}",
            f.name,
            f.version,
            f.size,
            f.sha256,
            f.release.as_deref().unwrap_or("unknown release")
        );
        println!("            from {}", f.origin);
    }
    for w in &m.warnings {
        println!("warning   {w}");
    }
}

/// The kept scanner profiles.
fn print_profiles(root: &Path) {
    let all = profiles::stored(root);
    for p in &all {
        let release = if p.known { "" } else { "  unknown release" };
        println!("profile   {}  sha256 {}{release}", p.name, p.sha256);
    }
    if !all.is_empty() {
        println!("stored in {}", profiles::folder(root).display());
    }
}

/// The kept Windows scanner driver, and whether Windows still needs it.
fn print_driver(root: &Path) {
    match driver::stored(root) {
        Ok(Some(d)) => {
            let m = &d.manifest;
            println!("driver    {} from {}", m.inf.name, m.source);
            println!("stored in {}", d.dir.display());
        }
        Ok(None) => {}
        Err(e) => println!("warning   {e}"),
    }
    if system::missing() {
        println!("Windows has no driver for a Flextight; run flexctl firmware add-driver");
    }
}

pub fn run(cmd: FirmwareCmd) -> Result<()> {
    match cmd {
        FirmwareCmd::Import {
            source,
            root,
            models,
            check,
        } => {
            let root = root.unwrap_or_else(|| ConfigDir::resolve().firmware_root());
            let mut progress = |m: &str| eprintln!("{m}");
            if check {
                for set in import::inspect(&source, &models, &mut progress)? {
                    print(&set.manifest);
                }
            } else {
                for m in import::import(&source, &root, &models, &mut progress)? {
                    print(&m);
                    println!("stored in {}", root.join(&m.model).display());
                }
                print_profiles(&root);
                print_driver(&root);
            }
        }
        FirmwareCmd::AddDriver { root } => {
            let root = root.unwrap_or_else(|| ConfigDir::resolve().firmware_root());
            if !system::supported() {
                return Err(
                    "only Windows on a 64-bit Intel or AMD processor uses this driver".into(),
                );
            }
            if !system::missing() {
                println!("Windows has a driver for a Flextight already");
                return Ok(());
            }
            match driver::register(&root)? {
                Install::Done => println!("added the scanner driver; turn on the scanner"),
                Install::RestartNeeded => println!("added the scanner driver; restart Windows"),
                Install::NotTrusted => {
                    return Err(
                        "Windows does not trust the publisher of the driver; nothing \
                                changed"
                            .into(),
                    );
                }
                Install::Refused => {
                    return Err("Windows did not get the permission; nothing changed".into());
                }
            }
        }
        FirmwareCmd::Show { root } => {
            let root = root.unwrap_or_else(|| ConfigDir::resolve().firmware_root());
            let mut any = false;
            for kit in Kit::ALL {
                if let Some(inst) = import::installed(&root, kit)? {
                    any = true;
                    print(&inst.manifest);
                    println!("stored in {}", inst.dir.display());
                }
            }
            if !any {
                println!(
                    "no firmware in {}; import FlexColor from {}",
                    root.display(),
                    import::DOWNLOAD_PAGE
                );
            }
            print_profiles(&root);
            print_driver(&root);
        }
    }
    Ok(())
}
