//! `flexctl firmware`: import the scanner firmware from a FlexColor download into the folder the
//! app uses, or show what is there (`flextight::firmware::import`).

use std::path::PathBuf;

use clap::Subcommand;
use flextight::firmware::Kit;
use flextight::firmware::import::{self, Manifest};
use flextight::model::Model;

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
        }
    }
    Ok(())
}
