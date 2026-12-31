//! `flexctl bringup`: the hardware bring-up kit (`flextight::bringup`). `run` records a guided
//! first-connect session into a bundle folder; `usage` adds a later usage-log sample to it;
//! `replay` runs the driver against a bundle; `fixture` makes a redacted copy for tests.
//! The session plan is docs/hardware/bringup-session.md.

use std::fs::File;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Subcommand};
use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop;
use flexdrum_imaging::document::{ExportOptions, Flavor};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::workflow;
use flexdrum_library::ConfigDir;
use flextight::bringup::{self, FirmwareFiles, Operator, Options, PreviewSink, Scripted, Setup};
use flextight::firmware::{FirmwareSet, Kit, import};
use flextight::model::{Model, Protocol};
use flextight::scanner::Acquired;
use flextight::state;
use flextight::trace::Recorder;
use flextight::transport::{self, ScsiDevice};

use crate::{DeviceArgs, EXIT_FINDING, Result, find_scanners, late_scanner_hint, sim_source};

#[derive(Subcommand)]
pub enum BringupCmd {
    /// Guided first-connect session: SCSI trace, inquiry, mode pages (state backup), usage log,
    /// holder reads and optional previews, into one folder. Sends only read-only commands and
    /// what FlexColor sends to connect, read a holder and preview.
    Run(RunArgs),
    /// Add a usage-log sample to a bundle (run it again hours later, scanner left on, to work
    /// out the unit of the time counters) and print how the counters moved.
    Usage {
        /// The bundle folder `bringup run` wrote.
        bundle: PathBuf,
        #[command(flatten)]
        dev: DeviceArgs,
        /// What the sample is, e.g. "after 2 h idle".
        #[arg(long, default_value = "later")]
        label: String,
    },
    /// Run the session again against a bundle's recording and report where the driver now
    /// sends something else.
    Replay {
        bundle: PathBuf,
        /// Folder for the replay's own bundle (default: next to the bundle, `-replay` added).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Also write each preview as a lossless 3F, rebuilt from the recorded lines.
        #[arg(long)]
        previews: bool,
    },
    /// Copy a bundle, or a `--record` trace folder, with the serial number and board ids
    /// replaced, as a test fixture, and check that a bundle's copy still replays.
    Fixture {
        bundle: PathBuf,
        out: PathBuf,
        /// Make the copy small: keep every command, but repeat the first image lines of each
        /// preview and scan in place of the rest.
        #[arg(long)]
        thin: bool,
    },
    /// Compare two state backups (`state.json`) of one scanner.
    StateDiff { old: PathBuf, new: PathBuf },
}

#[derive(Args)]
pub struct RunArgs {
    #[command(flatten)]
    dev: DeviceArgs,
    /// Bundle folder (default: `flexdrum-bringup-<date>-<time>` here).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Holder labels, comma separated, instead of asking (no prompts; for the simulator and
    /// scripted runs). The holders must already be where the labels say.
    #[arg(long)]
    holders: Option<String>,
    /// With --holders: preview every holder. Without: do not offer previews.
    #[arg(long)]
    preview: bool,
    /// Do not offer a preview after each holder read.
    #[arg(long, conflicts_with = "preview")]
    no_preview: bool,
    /// Folder with OSCode.BIN, P3Main.bit and P3CCD.bit to compare with the scanner (default:
    /// the imported firmware, if any).
    #[arg(long)]
    firmware: Option<PathBuf>,
    /// Read holders and preview even when the scanner runs older firmware than the files.
    #[arg(long)]
    ignore_firmware: bool,
    /// Also read the mode pages FlexColor never reads, INQUIRY VPD and the supported log pages.
    /// Run last; a probe the scanner does not answer needs a power cycle on Windows.
    #[arg(long)]
    extra_probes: bool,
}

impl RunArgs {
    fn dir(&self) -> PathBuf {
        self.out.clone().unwrap_or_else(|| {
            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
            let sim = if self.dev.sim { "-sim" } else { "" };
            PathBuf::from(format!("flexdrum-bringup-{stamp}{sim}"))
        })
    }
}

impl BringupCmd {
    /// Fixes the bundle folder, creates it and opens its `driver.log`, so the driver's log can
    /// go there from the start (before the logger is set up).
    pub fn prepare(&mut self) -> Result<Option<File>> {
        let BringupCmd::Run(args) = self else {
            return Ok(None);
        };
        let dir = args.dir();
        if dir.join(bringup::MANIFEST).exists() {
            return Err(format!(
                "{} already holds a bring-up bundle; give another --out",
                dir.display()
            )
            .into());
        }
        std::fs::create_dir_all(&dir)?;
        args.out = Some(dir.clone());
        Ok(Some(File::create(dir.join("driver.log"))?))
    }
}

/// Opens the device itself (not a [`flextight::scanner::Scanner`]), so the recorder can sit
/// under the driver: the simulator, or the first OS SCSI target whose INQUIRY names a
/// Flextight (or the one `--device` names). With its device id and model.
fn open_raw(dev: &DeviceArgs) -> Result<(Box<dyn ScsiDevice>, String, Model)> {
    if dev.sim {
        let config = sim_source(dev).config;
        return Ok((
            config.device()?,
            flextight::discovery::SimSource::id(config.model),
            config.model,
        ));
    }
    let hint = late_scanner_hint(find_scanners().rescan);
    let mut errors = Vec::new();
    for info in transport::enumerate()? {
        if dev.device.as_ref().is_some_and(|id| *id != info.id) {
            continue;
        }
        match transport::open(&info) {
            Ok(mut d) => match flextight::discovery::probe(d.as_mut()) {
                Ok(Some((model, _))) => return Ok((d, info.id, model)),
                Ok(None) => {}
                Err(e) => errors.push(format!("{} {}: {e}", info.id, info.product)),
            },
            Err(e) => errors.push(format!("{}: {e}", info.id)),
        }
    }
    let why = if errors.is_empty() {
        "is the scanner on? After power-on, wait until it has finished starting".to_string()
    } else {
        errors.join("; ")
    };
    Err(format!("no Flextight found ({why}){hint}").into())
}

struct Console;

impl Operator for Console {
    fn say(&mut self, text: &str) {
        println!("{text}");
    }

    fn ask(&mut self, question: &str) -> String {
        print!("{question}\n> ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(_) => line.trim().to_string(),
            Err(_) => String::new(),
        }
    }
}

/// Scripted answers, shown as if typed.
struct Echo(Scripted);

impl Operator for Echo {
    fn say(&mut self, text: &str) {
        println!("{text}");
    }

    fn ask(&mut self, question: &str) -> String {
        let a = self.0.ask(question);
        println!("{question}\n> {a}");
        a
    }
}

/// Saves each preview as a small JPEG to look at (developed as a positive, so a negative looks
/// like one) and, with `full`, as a lossless 3F without the serial number. The session leaves
/// the 3F out: the trace already holds every line, and `replay --previews` rebuilds it.
struct Previews {
    full: bool,
}

impl PreviewSink for Previews {
    fn save(
        &mut self,
        dir: &Path,
        stem: &str,
        acq: &Acquired,
    ) -> std::result::Result<Vec<String>, String> {
        let details = flexdrum_acquisition::scan_details(&acq.info, false);
        let image = Image::from_interleaved(acq.width as usize, acq.data.clone());
        let setting = workflow::default_setting(develop::Film::Positive);
        let doc = workflow::document_from_scan(
            image,
            &details,
            setting,
            flexdrum_imaging::document::DateTime::now(),
        );
        let mut names = Vec::new();
        let jpeg = format!("{stem}.jpg");
        let spec = ExportSpec {
            format: Format::Jpeg,
            bits: 8,
            long_edge: Some(1200),
            ..ExportSpec::default()
        };
        doc.export(&dir.join(&jpeg), &spec, &ExportOptions::default())
            .map_err(|e| e.to_string())?;
        names.push(jpeg);
        if self.full {
            let fff = format!("{stem}.fff");
            doc.save(&dir.join(&fff), Flavor::Flexdrum)
                .map_err(|e| e.to_string())?;
            names.push(fff);
        }
        Ok(names)
    }
}

fn run_session(args: RunArgs) -> Result<ExitCode> {
    let dir = args.dir();
    let (dev, id, model) = open_raw(&args.dev)?;
    let scripted = args.holders.as_ref().map(|list| {
        let mut answers = Vec::new();
        for label in list.split(',').map(str::trim).filter(|l| !l.is_empty()) {
            answers.push(label.to_string());
            if args.preview {
                answers.push("y".into());
            }
        }
        Scripted::new(answers)
    });
    let previews = if scripted.is_some() {
        args.preview
    } else {
        !args.no_preview
    };
    let setup = Setup {
        dir: dir.clone(),
        device: id,
        simulated: args.dev.sim,
        tool: format!("flexctl {}", env!("CARGO_PKG_VERSION")),
        options: Options {
            previews,
            extra_probes: args.extra_probes,
            firmware_files: firmware_files(args.firmware.as_deref(), model)?,
            ignore_firmware: args.ignore_firmware,
        },
        clock: None,
    };
    println!("Recording into {}", dir.display());
    let r = match scripted {
        Some(s) => bringup::run(dev, setup, &mut Echo(s), &mut Previews { full: false }),
        None => bringup::run(dev, setup, &mut Console, &mut Previews { full: false }),
    };
    let manifest = r?;
    let failed = manifest.steps.iter().filter(|s| !s.ok).count();
    if let Some(e) = &manifest.trace_error {
        eprintln!("warning: the trace could not be written completely: {e}");
    }
    // The state backup also goes next to the app's config, one folder per serial.
    if !args.dev.sim {
        keep_state(&dir);
    }
    for line in bringup::usage_rates(&bringup::load_usage(&dir)?) {
        println!("{line}");
    }
    println!(
        "{} steps, {failed} failed, {} trace lines",
        manifest.steps.len(),
        manifest.trace_lines
    );
    Ok(if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_FINDING)
    })
}

/// The versions of the firmware files for `model`: `--firmware`, else the imported set, else
/// unknown. An older scanner keeps no firmware to compare them with.
fn firmware_files(dir: Option<&Path>, model: Model) -> Result<Option<FirmwareFiles>> {
    if model.protocol() == Protocol::One {
        return Ok(None);
    }
    let kit = Kit::of(model);
    let dir = match dir {
        Some(d) => d.to_path_buf(),
        None => match import::installed(&ConfigDir::resolve().firmware_root(), kit) {
            Ok(Some(inst)) => inst.dir,
            _ => {
                println!("No firmware files to compare with (see `flexctl firmware import`).");
                return Ok(None);
            }
        },
    };
    let set = FirmwareSet::load(&dir, kit).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(Some(FirmwareFiles::of(&set)))
}

fn keep_state(bundle: &Path) {
    let snap = match std::fs::read(bundle.join("state.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<state::Snapshot>(&b).ok())
    {
        Some(s) => s,
        None => return,
    };
    let dir = ConfigDir::resolve().scanners();
    match state::keep(&dir, &snap) {
        Ok(s) => {
            if let Some(p) = &s.written {
                println!("state backup kept in {}", p.display());
            }
            for c in &s.changes {
                println!("changed since the last backup: {c}");
            }
        }
        Err(e) => eprintln!(
            "warning: could not keep the state backup in {}: {e}",
            dir.display()
        ),
    }
}

fn usage(bundle: &Path, dev: &DeviceArgs, label: &str) -> Result<()> {
    if !bundle.join(bringup::MANIFEST).is_file() {
        return Err(format!("{} is not a bring-up bundle", bundle.display()).into());
    }
    let (raw, ..) = open_raw(dev)?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let sub = bundle.join(format!("usage-{stamp}"));
    std::fs::create_dir_all(&sub)?;
    let rec = Recorder::create(raw, &sub, true)?;
    let sample = bringup::usage_sample(rec.device().as_mut(), label);
    bringup::append_usage(bundle, &sample)?;
    match &sample.log_error {
        Some(e) => println!("usage log: {e}"),
        None => println!(
            "sample \"{label}\" added ({} counters)",
            sample.counters.len()
        ),
    }
    for line in bringup::usage_rates(&bringup::load_usage(bundle)?) {
        println!("{line}");
    }
    Ok(())
}

fn print_report(r: &bringup::ReplayReport) {
    println!("replayed {} of {} commands", r.served, r.total);
    if let Some(m) = &r.mismatch {
        println!("first difference: {m}");
    }
    for d in &r.differences {
        println!("{d}");
    }
    if r.ok() {
        println!("the driver sent exactly the recorded commands, with the same results");
    }
}

pub fn run(cmd: BringupCmd) -> Result<ExitCode> {
    match cmd {
        BringupCmd::Run(args) => return run_session(args),
        BringupCmd::Usage { bundle, dev, label } => usage(&bundle, &dev, &label)?,
        BringupCmd::Replay {
            bundle,
            out,
            previews,
        } => {
            let out = out.unwrap_or_else(|| {
                let mut name = bundle.file_name().unwrap_or_default().to_os_string();
                name.push("-replay");
                bundle.with_file_name(name)
            });
            let r = bringup::replay(&bundle, &out, &mut Previews { full: previews })?;
            print_report(&r);
            if !r.ok() {
                return Ok(ExitCode::from(EXIT_FINDING));
            }
        }
        BringupCmd::Fixture { bundle, out, thin } => {
            if out.exists() {
                return Err(format!("{} exists; give a new folder", out.display()).into());
            }
            let what = bringup::redact(&bundle, &out)?;
            if what.is_empty() {
                // Nothing found is not proof there is nothing: a trace that never read the
                // Conf page or state backup may still hold the serial elsewhere.
                eprintln!(
                    "warning: no serial number or board id found to replace; check the copy \
                     before sharing it"
                );
            }
            for w in &what {
                println!("replaced {w}");
            }
            if thin {
                let t = flextight::trace::thin(&out)?;
                println!(
                    "{} of {} image reads repeat kept lines: {} KB instead of {} KB",
                    t.repeated,
                    t.reads,
                    t.after / 1000,
                    t.before / 1000
                );
            }
            if !out.join("manifest.json").exists() {
                // A `--record` trace has no session to rerun here: replay it with
                // `flextight::ReplaySource` and the command that recorded it.
                println!(
                    "fixture written to {} (a trace without a bundle)",
                    out.display()
                );
                return Ok(ExitCode::SUCCESS);
            }
            let check =
                std::env::temp_dir().join(format!("flexdrum-fixture-check-{}", std::process::id()));
            let r = bringup::replay(&out, &check, &mut bringup::NoPreviewFiles);
            let _ = std::fs::remove_dir_all(&check);
            let r = r?;
            print_report(&r);
            println!("fixture written to {}", out.display());
            if !r.ok() {
                return Ok(ExitCode::from(EXIT_FINDING));
            }
        }
        BringupCmd::StateDiff { old, new } => {
            let load = |p: &Path| -> Result<state::Snapshot> {
                Ok(serde_json::from_slice(&std::fs::read(p)?)
                    .map_err(|e| format!("{}: {e}", p.display()))?)
            };
            let changes = state::diff(&load(&old)?, &load(&new)?);
            if changes.is_empty() {
                println!("no differences");
            }
            for c in &changes {
                println!("{c}");
            }
            if !changes.is_empty() {
                return Ok(ExitCode::from(EXIT_FINDING));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripted_session_on_the_simulator_writes_a_bundle_that_replays() {
        let base = std::env::temp_dir().join(format!("flexctl-bringup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("bundle");
        let mut cmd = BringupCmd::Run(RunArgs {
            dev: DeviceArgs {
                sim: true,
                sim_model: None,
                microcode: None,
                device: None,
            },
            out: Some(dir.clone()),
            holders: Some("6x6, again".into()),
            preview: true,
            no_preview: false,
            firmware: None,
            ignore_firmware: false,
            extra_probes: false,
        });
        assert!(cmd.prepare().unwrap().is_some());
        assert_eq!(run(cmd).unwrap(), ExitCode::SUCCESS);
        let m = bringup::Manifest::load(&dir).unwrap();
        let names: Vec<_> = m.steps.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "connect",
                "usage-start",
                "state",
                "holder 01-6x6",
                "preview 01-6x6",
                "holder 02-again",
                "preview 02-again",
                "usage-end"
            ]
        );
        assert!(dir.join("previews/01-6x6.jpg").is_file());
        assert!(dir.join("driver.log").is_file());
        let r = bringup::replay(&dir, &base.join("replay"), &mut Previews { full: true }).unwrap();
        assert!(r.ok(), "{r:#?}");
        assert!(base.join("replay/previews/02-again.fff").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }
}
