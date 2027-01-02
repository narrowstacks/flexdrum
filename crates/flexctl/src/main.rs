//! `flexctl`: scan with a Flextight from the command line, and convert 3F files.
//!
//! Every hardware command accepts `--sim` to run against the built-in simulated 848, which scans
//! the image in `$FLEXDRUM_SIM_IMAGE` (a 3F or TIFF) when set, else its test chart.

#[macro_use]
mod out;
mod presets;

mod app;
mod bringup;
mod cancel;
mod capabilities;
mod choices;
mod contact_sheet;
mod detect;
mod firmware;
mod focus;
mod it8;
mod library;
mod names;
mod negative;
mod reference;
mod resolve;
mod roll;
mod roundtrip;
mod self_update;
mod serve;
mod service;
mod stats;

use std::cell::RefCell;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use clap::{Args, Parser, Subcommand, ValueEnum};
use flexdrum_acquisition::FitRequest;
use flexdrum_acquisition::report::ScannerReport;
use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::crop::clear_crop;
use flexdrum_imaging::develop::{self, EngineKind, GrayMix};
use flexdrum_imaging::dng::{DngContent, DngOptions};
use flexdrum_imaging::document::{
    ExportOptions, Flavor, PixelEncoding, Rounding8, SaveOptions, ScanDocument,
};
use flexdrum_imaging::export::{ExportSpec, Format, OutputSharpening};
use flexdrum_imaging::flexcolor_preview::{self, Comparison};
use flexdrum_imaging::icc::{self, ColorOptions, GrayOutput, InputProfile, OutputSpace};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::lut::{self, LutOptions};
use flexdrum_imaging::metadata::{Credit, parse_keywords};
use flexdrum_imaging::settings::ImageSetting;
use flexdrum_imaging::setups::{self, Setup};
use flexdrum_imaging::workflow;
use flexdrum_imaging::workflow::ScanDetails;
use flexdrum_library::export::{self, ExportJob, ScanData, Source, Write};
use flexdrum_library::settings::ExportSettings;
use flextight::SimSource;
use flextight::api::{self, LinearScan, ScanSpec, Window};
use flextight::discovery::Discovery;
use flextight::firmware::{FirmwareSet, Kit};
use flextight::frames;
use flextight::model::Model;
use flextight::optics::Calibration;
use flextight::scanner::{Observer, ScanRequest, Scanner, plan_scan};
use flextight::sim::{SimConfig, SimSpeed};
use flextight::transport::{Prompt, Rescan};

/// Exit code of a command that ran fine and found a problem: `library verify` found damaged or
/// changed files, or `focus --fail-on-warning` got a warning. 2 is taken by the argument parser.
pub(crate) const EXIT_FINDING: u8 = 3;

type Error = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Error>;

#[derive(Parser)]
#[command(
    version,
    about = "Scan with a Hasselblad/Imacon Flextight and convert 3F files"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
    /// Leave the app's config folder alone. `scan`, `preview` and `convert` then use the
    /// built-in export defaults and name presets, never link exports, and never touch the
    /// library or the naming counters; `names` sees only the built-in presets and no counters. Other commands
    /// ignore it (those that take `--library` still read the library).
    #[arg(long, global = true, env = app::ENV_VAR, value_parser = clap::builder::BoolishValueParser::new())]
    no_app_settings: bool,
    /// How progress is printed on stderr: `text` (a line that updates) or `json` (one object per
    /// line, `{"phase": ..., "fraction": ...}`).
    #[arg(long, global = true, value_enum, default_value = "text")]
    progress: ProgressArg,
    /// Record every command sent to the scanner into this folder (`trace.jsonl` and
    /// `trace.bin`, as a bring-up bundle has them), to send with a bug report. Real scanners
    /// only; `bringup run` always records.
    #[arg(long, global = true, value_name = "DIR")]
    record: Option<PathBuf>,
}

/// `--record`'s folder, set once at start.
static RECORD: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The trace folder `--record` asked for, checked against `dev`.
fn record_dir(dev: &DeviceArgs) -> Result<Option<&'static Path>> {
    match RECORD.get() {
        Some(_) if dev.sim => Err("--record records a real scanner, not the simulator".into()),
        Some(dir) => {
            eprintln!("recording the scanner's commands into {}", dir.display());
            Ok(Some(dir.as_path()))
        }
        None => Ok(None),
    }
}

/// What heads a recorded trace: the command line without `--record` and its folder (a local
/// path, often with the user's name in it).
fn record_note() -> String {
    let line = format!(
        "flexctl {}",
        without_record(std::env::args().skip(1)).join(" ")
    );
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_default();
    without_home(&line, &home)
}

/// `line` with the home folder written as `~`, in either slash style.
fn without_home(line: &str, home: &str) -> String {
    if home.len() < 3 {
        return line.to_string();
    }
    line.replace(home, "~")
        .replace(&home.replace('\\', "/"), "~")
}

fn without_record(args: impl Iterator<Item = String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if std::mem::take(&mut skip) || a.starts_with("--record=") {
            continue;
        }
        if a == "--record" {
            skip = true;
            continue;
        }
        out.push(a);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ProgressArg {
    Text,
    Json,
}

#[derive(Args, Clone)]
struct DeviceArgs {
    /// Use a simulated scanner instead of hardware: the Flextight 848, or --sim-model.
    #[arg(long)]
    sim: bool,
    /// The scanner to simulate: 848, photo, precision2, progression... (see `flexctl list --sim`).
    #[arg(long, requires = "sim", value_name = "MODEL", value_parser = scanner_model)]
    sim_model: Option<Model>,
    /// Firmware file for a Photo, Precision or Progression, from FlexColor's Firmware folder.
    /// These scanners forget theirs when they are turned off; it is sent when it is missing.
    #[arg(long, value_name = "FILE")]
    microcode: Option<PathBuf>,
    /// Device id from `flexctl list` (default: the first Flextight found).
    #[arg(long)]
    device: Option<String>,
}

#[derive(Args, Clone)]
struct Geometry {
    /// Frame (holder aperture) name, see `flexctl frames`.
    #[arg(long, default_value = "60x60")]
    frame: String,
    /// Output resolution. Default: the native resolution for the frame.
    #[arg(long)]
    dpi: Option<f32>,
    /// Crop in cm from the frame's top-left: left,top,width,height.
    #[arg(long, value_parser = parse_crop)]
    crop: Option<[f32; 4]>,
    /// Zoom the lens to the crop for more real resolution (crop must be centered).
    #[arg(long)]
    zoom: bool,
    /// Where open light lands, as a fraction of full scale. Default: FlexColor's 1.0624, which
    /// clips clear film base; 0.9 keeps it for programs that invert negatives themselves.
    #[arg(long, value_name = "LEVEL")]
    white_level: Option<f32>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Film {
    Positive,
    Negative,
    /// B&W negative.
    #[value(alias = "bw-negative")]
    Bw,
    /// B&W positive (slide): a positive developed to gray, as FlexColor stores it.
    BwPositive,
}

#[derive(Clone, Copy, ValueEnum)]
enum GrayMixArg {
    /// FlexColor's luminance weights.
    Luminance,
    Red,
    Green,
    Blue,
}

#[derive(Clone, Copy, ValueEnum)]
enum ImportArg {
    Flexcolor,
    Linear,
}

#[derive(Args, Clone)]
struct Output {
    /// Film type, picks default settings. Default: positive for `scan`; for `convert`, the
    /// film stored in the file (positive, with a warning, when it has none).
    #[arg(long, value_enum)]
    film: Option<Film>,
    /// Rendering engine for the setting stored in the file and for TIFF exports.
    #[arg(long, value_parser = choices::engine(), default_value = EngineKind::Classic.code())]
    engine: EngineKind,
    /// Restore faded dyes on a color slide (positive film, Print or Flat engine): 0 to 1, how much
    /// of the fitted restoration applies (1 for all of it).
    #[arg(long, value_name = "AMOUNT")]
    restore_fade: Option<f32>,
    /// Recover the dense shadows of a slide (positive film, Print engine): 0 to 1, how far they
    /// are lifted (1 for the most the scan's noise allows).
    #[arg(long, value_name = "AMOUNT")]
    dark_detail: Option<f32>,
    /// How the Flat and Print engines make gray for B&W film: luminance or one channel.
    #[arg(long, value_enum, default_value = "luminance")]
    gray_mix: GrayMixArg,
    /// FlexColor preset (.xml) to start from instead of the defaults, or the name of a setup:
    /// Flexdrum's own ("Vivid") or one from the app, also with its folder
    /// ("Film Specific/KODAK/Gold 100"). A setup gives its film type when --film does not; the
    /// engine is always --engine.
    #[arg(long, value_name = "FILE|SETUP")]
    preset: Option<PathBuf>,
    /// Write strict FlexColor 3F (opens in FlexColor 4.8 exactly as its own files) instead of
    /// the lossless format.
    #[arg(long)]
    flexcolor: bool,
    /// Maximum compatibility, with --flexcolor: also write the binary settings tag (0xB4C5) that
    /// FlexColor versions before 4.x read. FlexColor 4.8 does not need it.
    #[arg(long, requires = "flexcolor")]
    max_compat: bool,
    /// Also export the corrected image as a TIFF.
    #[arg(long)]
    tiff: Option<PathBuf>,
    /// TIFF bit depth.
    #[arg(long, default_value_t = 16)]
    bits: u16,
    /// Also export the corrected image as JPEG, PNG, WebP, AVIF, TIFF (or DNG), chosen by
    /// --export-format or the file's extension. Uses --rounding, --output-space, --gray-output and
    /// --input-profile.
    #[arg(long)]
    export: Option<PathBuf>,
    /// Link --export to its source scan (round-trip editing), even when the app's setting
    /// "Link exports to their scan" is off. Without this flag the app's setting decides.
    #[arg(long, requires = "export", overrides_with = "no_link")]
    link: bool,
    /// Do not link --export to its source scan, even when the app's setting is on. The last of
    /// --link and --no-link wins.
    #[arg(long, requires = "export", overrides_with = "link")]
    no_link: bool,
    /// Export preset for --export, by name (built-in or saved in the app): its format, size,
    /// quality and output space replace the app's export settings. Other flags still apply on
    /// top. See `flexctl presets`. A 3F preset is not an export: use -o.
    #[arg(long, requires = "export")]
    export_preset: Option<String>,
    /// Format of --export (default: the preset's, else from its extension).
    #[arg(long, value_parser = choices::export_format(), requires = "export")]
    export_format: Option<Format>,
    /// Bit depth of --export for formats with 16-bit samples (TIFF, PNG); others write 8.
    /// Default: the app's setting (16).
    #[arg(long, requires = "export")]
    export_bits: Option<u16>,
    /// Quality of lossy --export formats (JPEG, WebP, AVIF, JPEG XL), 1 to 100; 100 makes a
    /// JPEG XL lossless. Default: the app's setting (90).
    #[arg(long, requires = "export")]
    quality: Option<u8>,
    /// Longest side of --export in pixels (never enlarges). Replaces the app's size setting.
    #[arg(long, requires = "export")]
    long_edge: Option<u32>,
    /// Shortest side of --export in pixels (never enlarges). Replaces the app's size setting.
    #[arg(long, requires = "export")]
    short_edge: Option<u32>,
    /// Fit --export inside WIDTHxHEIGHT pixels, the aspect ratio kept (never enlarges), such as
    /// 1080x1350. Replaces the app's size setting.
    #[arg(long, requires = "export", value_parser = choices::fit_box)]
    fit: Option<(u32, u32)>,
    /// Size of --export as a percent of the scan's (1 to 99, never enlarges). Replaces the app's
    /// size setting.
    #[arg(long, requires = "export", value_parser = clap::value_parser!(u32).range(1..100))]
    percent: Option<u32>,
    /// Pixels per inch written in --export (a print size). Default: the app's setting, else
    /// the scan's resolution scaled with any resize.
    #[arg(long, requires = "export", value_parser = clap::value_parser!(u32).range(1..))]
    ppi: Option<u32>,
    /// Make --export a flat positive for grading elsewhere: the Flat engine with its ranges
    /// widened until nothing clips, no curves or sharpening, converted to ProPhoto RGB. Use a
    /// 16-bit TIFF.
    #[arg(long, requires = "export")]
    flat: bool,
    /// Output sharpening of --export, after resizing. Default: the app's setting (off).
    #[arg(long, value_parser = choices::sharpening(), requires = "export")]
    output_sharpening: Option<OutputSharpening>,
    /// How 8-bit TIFF samples are made from 14-bit ones. Default: the app's setting (round), or
    /// truncate (as FlexColor does) with --flexcolor.
    #[arg(long, value_parser = choices::rounding())]
    rounding: Option<Rounding8>,
    /// Write TIFF exports without Deflate compression (default: the app's setting, compressed;
    /// uncompressed with --flexcolor).
    #[arg(long, overrides_with = "compress")]
    no_compress: bool,
    /// Write TIFF exports with Deflate compression, even when the app's setting is off. The last
    /// of --compress and --no-compress wins.
    #[arg(long, overrides_with = "no_compress")]
    compress: bool,
    /// Color space of RGB TIFF exports. Default: the app's setting (adobe-rgb), or none with
    /// --flexcolor.
    #[arg(long, value_parser = choices::output_space())]
    output_space: Option<OutputSpace>,
    /// Gray space of gray TIFF exports. Default: the app's setting (gamma22), or none with
    /// --flexcolor.
    #[arg(long, value_parser = choices::gray_output())]
    gray_output: Option<GrayOutput>,
    /// RGB output profile (.icc) to convert to and embed, instead of --output-space.
    #[arg(long, conflicts_with = "output_space")]
    output_profile: Option<PathBuf>,
    /// Gray output profile (.icc) to convert to and embed, instead of --gray-output.
    #[arg(long, conflicts_with = "gray_output")]
    gray_profile: Option<PathBuf>,
    /// Byline (photographer) written into exports whose roll has none. Default: the app's
    /// setting.
    #[arg(long)]
    byline: Option<String>,
    /// Copyright notice written into exports whose roll has none. Default: the app's setting.
    #[arg(long)]
    copyright: Option<String>,
    /// Keywords added to every export, comma separated. Default: the app's setting.
    #[arg(long)]
    keywords: Option<String>,
    /// Scanner input profile (.icc). Default: the 848 profile from $FLEXDRUM_INPUT_PROFILE or
    /// a FlexColor install, else Flexdrum's approximate one.
    #[arg(long)]
    input_profile: Option<PathBuf>,
    /// Also export the uncorrected linear scan as a 16-bit TIFF.
    #[arg(long)]
    linear: Option<PathBuf>,
    /// Also export the setting's color and tone as a 3D LUT (.cube) for Resolve, Photoshop,
    /// darktable and others, converted like --export (--output-space, --gray-output). Its input
    /// is the scan's log TIFF (--log); sharpening and dust repair are not in it.
    #[arg(long)]
    lut: Option<PathBuf>,
    /// Grid points per channel of --lut (65 is the most Resolve reads; 33 is coarser).
    #[arg(long, default_value_t = lut::DEFAULT_SIZE as u16, value_parser = clap::value_parser!(u16).range(2..=256))]
    lut_size: u16,
    /// Also export the uncorrected scan in the log encoding a --lut takes, as a 16-bit TIFF.
    #[arg(long)]
    log: Option<PathBuf>,
    /// Also export a linear DNG for raw editors (color matrices from --input-profile).
    #[arg(long)]
    dng: Option<PathBuf>,
    /// What the DNG holds. Default: the app's setting (scan).
    #[arg(long, value_parser = choices::dng_content())]
    dng_content: Option<DngContent>,
    /// Write the roll's GPS coordinates to exports (default: the app's setting, off; place names
    /// always go).
    #[arg(long, overrides_with = "no_gps")]
    gps: bool,
    /// Leave the roll's GPS coordinates out of exports, even when the app's setting is on. The
    /// last of --gps and --no-gps wins.
    #[arg(long, overrides_with = "gps")]
    no_gps: bool,
    #[command(flatten)]
    naming: names::NameArgs,
}

#[derive(Subcommand)]
enum Cmd {
    /// List SCSI devices the transport can see (with --sim, the simulated scanners).
    List {
        /// List the simulated scanners instead of looking for hardware.
        #[arg(long)]
        sim: bool,
    },
    /// List a scanner's frames (holder apertures).
    Frames {
        /// The scanner: 848, photo, precision2, progression...
        #[arg(long, default_value = "848", value_parser = scanner_model)]
        model: Model,
    },
    /// Identify a scanner and read its configuration.
    Info {
        #[command(flatten)]
        dev: DeviceArgs,
        /// Folder with OSCode.BIN, P3Main.bit and P3CCD.bit, to compare versions.
        #[arg(long)]
        firmware: Option<PathBuf>,
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },
    /// What a scanner can scan: frames, resolutions, area and films (no scanner commands sent).
    Capabilities {
        #[command(flatten)]
        dev: DeviceArgs,
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Load the FPGAs from your FlexColor install (volatile, nothing is written to flash).
    LoadFpga {
        #[command(flatten)]
        dev: DeviceArgs,
        /// Folder holding the firmware files (OSCode.BIN, P3Main.bit, P3CCD.bit; any case), such
        /// as the one `flexctl firmware import` writes.
        #[arg(long)]
        firmware: PathBuf,
    },
    /// Show what a scan would do: optical resolution, binning, pixel size. No hardware needed.
    Plan {
        /// The scanner: 848, photo, precision2, progression...
        #[arg(long, default_value = "848", value_parser = scanner_model)]
        model: Model,
        #[command(flatten)]
        geo: Geometry,
    },
    /// Scan to a 3F file and optional exports (or only exports, without -o).
    Scan {
        #[command(flatten)]
        dev: DeviceArgs,
        #[command(flatten)]
        geo: Geometry,
        #[command(flatten)]
        out: Output,
        /// Sweep the focus before the scan, as FlexColor's "auto focus on final scan".
        #[arg(long)]
        autofocus: bool,
        /// Output .fff file. May be left out when another output (--linear, --tiff, --export,
        /// --dng, --log, --lut) is given; then no 3F is written.
        #[arg(
            short,
            long,
            required_unless_present_any = ["tiff", "export", "linear", "lut", "log", "dng"]
        )]
        output: Option<PathBuf>,
        /// Leave the scanner serial number out of the file's metadata.
        #[arg(long)]
        no_serial: bool,
        /// When the scan fails after rows arrived (a lost cable, say), write those rows to the
        /// 3F, marked partial and with no exports. The exit code is still 1. Not on a stop by
        /// signal.
        #[arg(long, requires = "output")]
        keep_partial: bool,
        /// A fault for `--sim` to play, such as `unplug-after=READS`. A test aid; repeatable.
        #[arg(long, hide = true, requires = "sim", value_name = "FAULT")]
        sim_fault: Vec<String>,
        /// Print one JSON object with the files written instead of text; on a failed scan, the
        /// error.
        #[arg(long)]
        json: bool,
    },
    /// Preview: a quick low-resolution pass over the whole frame, as the app's preview. By
    /// default the frame the inserted holder names. Writes the same outputs as `scan`, or none
    /// (the scanner still ends as after a scan, the holder back at its loading position).
    Preview {
        #[command(flatten)]
        dev: DeviceArgs,
        /// Frame (holder aperture) name, see `flexctl frames`. Default: read the inserted
        /// holder's code strip.
        #[arg(long)]
        frame: Option<String>,
        #[command(flatten)]
        out: Output,
        /// Output .fff file.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Leave the scanner serial number out of the file's metadata.
        #[arg(long)]
        no_serial: bool,
        /// A fault for `--sim` to play, such as `unplug-after=READS`. A test aid; repeatable.
        #[arg(long, hide = true, requires = "sim", value_name = "FAULT")]
        sim_fault: Vec<String>,
        /// Print one JSON object with the files written instead of text; on a failed preview,
        /// the error.
        #[arg(long)]
        json: bool,
    },
    /// Build a per-unit scanner input profile from a scan of an IT8.7/1 target, with a Delta E
    /// report (`--synthetic` tries it on a built-in synthetic target).
    BuildProfile(it8::BuildProfileArgs),
    /// Print the ICC profile embedded in a TIFF (or say there is none).
    Profile { input: PathBuf },
    /// Print what a 3F file contains; optionally compare our classic engine with FlexColor's
    /// own corrected preview stored in the file.
    Inspect {
        input: PathBuf,
        /// Folder to write FlexColor's preview and ours as TIFFs, with a difference report.
        #[arg(long)]
        compare: Option<PathBuf>,
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Find the frames on a preview or scan and print their crops (and skew).
    Detect(detect::DetectArgs),
    /// Read the DX edge code on a 35 mm preview or scan: film stock (DX number) and the
    /// pictures' edge numbers. Reads its input as `detect` does.
    Dx(detect::SourceArgs),
    /// Print a scan's focus map and warn when one side of the frame is softer than the rest.
    Focus(focus::FocusArgs),
    /// Find the lowest dpi that still holds the detail of a scan. More dpi shows only more grain.
    Resolve(resolve::ResolveArgs),
    /// Sweep the focus over a crop without scanning, as the app's Check focus, and print each
    /// sweep line's lens position and score and the correction autofocus would apply.
    CheckFocus {
        #[command(flatten)]
        dev: DeviceArgs,
        #[command(flatten)]
        geo: Geometry,
        /// Lens position of the sweep's first line, in carriage steps from the planned focus
        /// (default: half the sweep range, as FlexColor). A diagnostic for hardware bring-up.
        #[arg(long, allow_hyphen_values = true)]
        start: Option<i32>,
        /// Print one JSON object instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Hardware bring-up kit: record a guided first-connect session (trace, pages, state
    /// backup, usage log, holders, previews) into one folder, add usage samples, replay a
    /// session against the driver, make redacted fixtures. See docs/hardware/bringup-session.md.
    #[command(subcommand)]
    Bringup(bringup::BringupCmd),
    /// Import the scanner firmware from a FlexColor download, or show the imported set.
    #[command(subcommand)]
    Firmware(firmware::FirmwareCmd),
    /// Render color negatives with the Print/Flat engine in several fits (plain, rebate base,
    /// crosstalk, roll, picked white balance) for comparison.
    Negative(negative::NegativeArgs),
    /// Fit a negative's Print or Flat develop to a reference picture of the same frame (a lab
    /// scan, an earlier scan, a photo of a print), turned, cropped or scaled as it may be.
    Match(reference::MatchArgs),
    /// Show and set a scan's roll and frame (camera, stock, dates, ...), roll sheets, stocks.
    Roll(roll::RollArgs),
    /// File name presets: list them and the variables, show the names files would get.
    Names(names::NamesArgs),
    /// Export presets (built-in and the app's): list them with what each writes, for --export-preset.
    Presets(presets::PresetsArgs),
    /// The scan library: import folders, list and search scans, find moved files, history.
    Library(library::LibraryArgs),
    /// Scanner usage statistics the app records: scanning time, previews, scans and frames,
    /// megapixels and bytes written, failures, calibrations, by resolution, film, holder, stock,
    /// format or scanner.
    Stats(stats::StatsArgs),
    /// Run a scanner host: the scanner (or --sim) attached to this machine, for a Flexdrum app
    /// on another one. One app at a time; apps must give the host's secret.
    Serve(serve::ServeArgs),
    /// Share the scanner of this computer each time you log in, without a terminal: installs,
    /// removes or asks a startup service that runs `serve`.
    Service(service::ServiceArgs),
    /// Show where an export came from: its source scan, setting and export choices, and whether
    /// the source is available and the file is still as Flexdrum wrote it.
    ExportInfo(roundtrip::InfoArgs),
    /// Re-render an export in place from its source scan (round-trip editing), keeping the
    /// keywords, ratings and other metadata other programs added.
    UpdateExport(roundtrip::UpdateArgs),
    /// A roll (or other library scans) as a contact sheet: a PDF or JPEG pages of frames with
    /// their numbers and the roll's details.
    ContactSheet(contact_sheet::ContactSheetArgs),
    /// Replace this flexctl with the latest release, or with a release zip (--from). For copies
    /// installed by hand; the app, Homebrew and the system packages update their own.
    SelfUpdate(self_update::SelfUpdateArgs),
    /// Print the licenses of the projects that flexctl and the app use.
    Licenses,
    /// Re-render or convert a 3F file (from FlexColor or from us).
    Convert {
        input: PathBuf,
        #[command(flatten)]
        out: Output,
        /// Write the document again (e.g. with --flexcolor, or a new engine/preset).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Keep the file's own correction instead of re-deriving one from --film/--preset.
        #[arg(long)]
        keep_settings: bool,
        /// Read a plain TIFF whose pixels are scan data: `flexcolor` for a 3F re-saved by
        /// Photoshop, `linear` for our linear export.
        #[arg(long, value_enum)]
        import: Option<ImportArg>,
        /// Print one JSON object with the files written instead of text.
        #[arg(long)]
        json: bool,
    },
}

fn parse_crop(s: &str) -> std::result::Result<[f32; 4], String> {
    let v: Vec<f32> = s
        .split(',')
        .map(|p| p.trim().parse::<f32>().map_err(|e| e.to_string()))
        .collect::<std::result::Result<_, _>>()?;
    v.try_into()
        .map_err(|_| "crop needs four values: left,top,width,height".into())
}

/// Opens a 3F or TIFF; errors name the file, since the format errors do not.
fn open_doc(path: &Path) -> Result<ScanDocument> {
    ScanDocument::open(path).map_err(|e| format!("{}: {e}", path.display()).into())
}

/// Like [`open_doc`], for any scan file the app opens (3F, TIFF, DNG).
fn open_scan(path: &Path) -> Result<ScanDocument> {
    workflow::open_scan_file(path).map_err(|e| format!("{}: {e}", path.display()).into())
}

/// A scanner by its key, as `--model` and `--sim-model` take it.
fn scanner_model(key: &str) -> std::result::Result<Model, String> {
    Model::from_key(key)
        .filter(|m| m.is_supported())
        .ok_or_else(|| {
            let keys: Vec<_> = Model::ALL
                .into_iter()
                .filter(|m| m.is_supported())
                .map(Model::key)
                .collect();
            format!("the scanners are {}", keys.join(", "))
        })
}

fn request(model: Model, geo: &Geometry) -> Result<ScanRequest> {
    let frame = frames::by_name(model, &geo.frame)
        .ok_or_else(|| format!("unknown frame {:?}; see `flexctl frames`", geo.frame))?;
    let mut req = ScanRequest::whole_frame(frame);
    req.dpi = geo.dpi;
    req.zoom_to_crop = geo.zoom;
    if let Some(level) = geo.white_level {
        req.white_target = flextight::api::white_target(level)?;
    }
    if let Some([l, t, w, h]) = geo.crop {
        (req.crop_left, req.crop_top, req.crop_width, req.crop_height) = (l, t, w, h);
    }
    Ok(req)
}

/// The simulator as the environment sets it up ([`SimConfig::from_env`]), instant unless
/// `FLEXDRUM_SIM_SPEED` says otherwise.
fn sim_source(dev: &DeviceArgs) -> SimSource {
    let env = SimConfig::from_env(SimSpeed::INSTANT, Some(flexdrum_session::load_sim_image));
    SimSource::new(SimConfig {
        model: dev.sim_model.unwrap_or(env.model),
        ..env
    })
}

/// Sends an older scanner that has just been turned on the file of `--microcode`.
fn start_firmware(scanner: &mut Scanner, dev: &DeviceArgs) -> Result<()> {
    if !scanner.needs_code() {
        return Ok(());
    }
    let Some(path) = &dev.microcode else {
        return Err(format!(
            "the {} was just turned on and has no firmware; give its file from FlexColor's \
             Firmware folder with --microcode",
            scanner.model.name()
        )
        .into());
    };
    let code = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    eprintln!("sending the firmware");
    // The driver checks this for a real scanner only; a file is no better with `--sim`.
    flextight::firmware::check_known_microcode(flextight::firmware::Kit::of(scanner.model), &code)?;
    Ok(scanner.load_code(&code, &mut ())?)
}

/// `scan`'s request: the frame and crop of `geo`, at FlexColor's white level unless
/// `--white-level` says otherwise.
fn scan_spec(geo: &Geometry, film: api::Film, autofocus: bool) -> ScanSpec {
    let window = match geo.crop {
        Some([left, top, width, height]) => Window::Mm {
            left: left * 10.0,
            top: top * 10.0,
            width: width * 10.0,
            height: height * 10.0,
        },
        None => Window::Whole,
    };
    ScanSpec {
        frame: Some(geo.frame.clone()),
        window,
        dpi: geo.dpi,
        film,
        white_level: Some(geo.white_level.unwrap_or(api::FLEXCOLOR_WHITE_LEVEL)),
        zoom: geo.zoom,
        preview: false,
        autofocus,
    }
}

/// `preview`'s request: a quick low-resolution pass over the whole of `frame`, or of the frame
/// the inserted holder names when there is none, as the app previews.
fn preview_spec(frame: Option<String>, film: api::Film) -> ScanSpec {
    ScanSpec {
        frame,
        window: Window::Whole,
        dpi: None,
        film,
        white_level: Some(api::FLEXCOLOR_WHITE_LEVEL),
        zoom: false,
        preview: true,
        autofocus: false,
    }
}

/// One `scan` or `preview` run: the request, where its outputs go and how it reports.
struct ScanRun<'a> {
    dev: &'a DeviceArgs,
    spec: ScanSpec,
    out: &'a Output,
    /// From `out`, read before the scan: a problem with it must not cost the scan.
    base: Base,
    output: Option<&'a Path>,
    no_serial: bool,
    keep_partial: bool,
    sim_fault: &'a [String],
    json: bool,
}

/// Scans `run.spec` and writes the 3F and exports asked for (none is fine: the scan still
/// runs, and the scanner ends as after any scan).
fn run_scan(run: &ScanRun, progress: &Progress) -> Result<ExitCode> {
    let out = run.out;
    let started = Instant::now();
    cancel::install();
    // What would fail only after scanning.
    names::check(&out.naming)?;
    app::link_exports(out.link, out.no_link, &ExportSettings::default())?;
    let mut session = open_session(run.dev, run.sim_fault)?;
    let scanned = session.scan(&run.spec, &mut &*progress);
    progress.finish();
    let scan = match scanned {
        Ok(scan) => scan,
        Err(e) => {
            return scan_failed(
                e,
                run.base.clone(),
                run.keep_partial,
                out,
                run.output,
                run.no_serial,
                run.json,
            );
        }
    };
    cancel::check()?;
    if let Some(want) = run.spec.dpi
        && (scan.dpi - want).abs() > 0.5
    {
        eprintln!(
            "note: the optics cannot deliver {want:.0} dpi here; scanned at {:.0} dpi",
            scan.dpi
        );
    }
    let details = flexdrum_acquisition::scan_details(&scan.info, !run.no_serial);
    let frame = scan.info.frame.name;
    let doc = scan_document(
        scan,
        &details,
        out,
        run.base.clone(),
        run.spec.preview.then_some(frame),
    )?;
    if run.spec.frame.is_none() {
        eprintln!("frame {frame} (from the holder)");
    }
    eprintln!(
        "{} x {} px at {:.0} dpi",
        doc.image.width(),
        doc.image.height(),
        doc.dpi
    );
    let files = write_outputs(&doc, out, run.output, frame, None)?;
    if run.json {
        print_json(&result_json(&doc, &files, started))?;
    }
    Ok(ExitCode::SUCCESS)
}

/// The scanner `dev` names as an [`api::Session`]; the simulator plays `sim_faults`
/// (`SimFaults::apply` spellings).
fn open_session(dev: &DeviceArgs, sim_faults: &[String]) -> Result<api::Session> {
    let mut session = connect_session(dev, sim_faults)?;
    start_firmware(session.scanner(), dev)?;
    Ok(session)
}

fn connect_session(dev: &DeviceArgs, sim_faults: &[String]) -> Result<api::Session> {
    let record = record_dir(dev)?;
    if dev.sim {
        let config = sim_source(dev).config;
        for f in sim_faults {
            config.faults.apply(f)?;
        }
        return Ok(api::Session::open_sim(config)?);
    }
    let (device, _) = capabilities::find(None, dev.device.as_deref())?;
    if let Some(dir) = record {
        return Ok(api::Session::open_recorded(
            &device.id,
            dir,
            &record_note(),
        )?);
    }
    Ok(api::Session::open(&device.id)?)
}

/// A scan's document, its setting fitted from `out`.
/// `preview_frame` is the holder frame's name when the scan is a preview (`fit_hints`).
fn scan_document(
    scan: LinearScan,
    details: &ScanDetails,
    out: &Output,
    base: Base,
    preview_frame: Option<&str>,
) -> Result<ScanDocument> {
    let mut data = scan.data;
    // The API hands 14-bit samples shifted to 16; the 3F keeps them as the scanner sent them.
    data.iter_mut().for_each(|v| *v >>= 2);
    let image = Image::from_interleaved(scan.width as usize, data);
    let setting = fit_setting(base, out, &image, Some(scan.dpi), preview_frame)?;
    Ok(flexdrum_acquisition::finish_scan(
        image,
        details,
        flexdrum_acquisition::ScanLook::Fitted(setting),
        None,
        flexdrum_imaging::document::DateTime::now(),
    ))
}

/// A failed `scan`: with `keep`, its rows written to the 3F (marked partial, no exports), and
/// with `json`, the error printed. Still a failure: returns the scan's error.
fn scan_failed(
    e: api::ScanError,
    base: Base,
    keep: bool,
    out: &Output,
    output: Option<&Path>,
    no_serial: bool,
    json: bool,
) -> Result<ExitCode> {
    let api::ScanError { error, partial } = e;
    let counts = partial.as_ref().map(|p| (p.scan.height, p.planned_rows));
    let mut files = Vec::new();
    // A stop by signal removes what the run wrote, so it keeps nothing.
    if let Some(p) = partial.filter(|_| keep && !cancel::requested()) {
        let (rows, planned) = (p.scan.height, p.planned_rows);
        let details = flexdrum_acquisition::partial_details(&p.scan.info, rows, !no_serial);
        let frame = p.scan.info.frame.name;
        let only_3f = Output {
            tiff: None,
            export: None,
            linear: None,
            lut: None,
            log: None,
            dng: None,
            ..out.clone()
        };
        let written = scan_document(p.scan, &details, out, base, None)
            .and_then(|doc| write_outputs(&doc, &only_3f, output, frame, None));
        match written {
            Ok(w) => {
                eprintln!("kept {rows} of {planned} rows");
                files = w;
            }
            Err(we) => eprintln!("warning: the partial scan was not saved: {we}"),
        }
    }
    if json {
        let partial = counts.map(|(rows, planned)| {
            serde_json::json!({
                "rows": rows,
                "planned_rows": planned,
                "files": files.iter().map(Written::json).collect::<Vec<_>>(),
            })
        });
        print_json(&serde_json::json!({
            "error": { "message": error.to_string(), "partial": partial },
        }))?;
    }
    Err(error.into())
}

fn open_scanner(dev: &DeviceArgs) -> Result<Scanner> {
    let mut scanner = connect_scanner(dev)?;
    start_firmware(&mut scanner, dev)?;
    Ok(scanner)
}

/// The scanners on this computer, with one that was turned on after it. Asks for a password only
/// where a person can answer.
fn find_scanners() -> Discovery {
    let found = flextight::discover_rescanning(Prompt::Never);
    let person = std::io::IsTerminal::is_terminal(&std::io::stdin())
        && std::io::IsTerminal::is_terminal(&std::io::stderr());
    if found.rescan != Some(Rescan::NotAllowed) || !person {
        return found;
    }
    eprintln!("no Flextight found; asking Linux to search the SCSI bus, which can need a password");
    flextight::discover_rescanning(Prompt::Terminal)
}

/// What follows "no Flextight found" when this user may not search the SCSI bus for a scanner
/// that was turned on after the computer, or may not use the one that is there.
fn late_scanner_hint(rescan: Option<Rescan>) -> String {
    match rescan {
        Some(Rescan::NotAllowed) => {
            // The full path: sudo does not look where Homebrew and install.sh put flexctl.
            let exe = std::env::current_exe().unwrap_or_else(|_| "flexctl".into());
            format!(
                "\nA SCSI scanner that was turned on after the computer needs a search of the SCSI \
                 bus, which needs root: run `sudo '{}' list` once, then try again.",
                exe.display()
            )
        }
        Some(Rescan::NoAccess) => "\nA Flextight is connected, but your user account may not use \
             it: run the setup command once (see Scanner access on Linux in docs/cli.md), \
             or run flexctl with sudo."
            .into(),
        _ => String::new(),
    }
}

fn connect_scanner(dev: &DeviceArgs) -> Result<Scanner> {
    if let Some(dir) = record_dir(dev)? {
        let (device, _) = capabilities::find(None, dev.device.as_deref())?;
        return Ok(flextight::discovery::open_recorded(
            &device.id,
            dir,
            &record_note(),
        )?);
    }
    if dev.sim {
        return Ok(sim_source(dev).candidate().open()?);
    }
    let found = find_scanners();
    let candidates: Vec<_> = match &dev.device {
        Some(id) => found.candidates.iter().filter(|c| &c.id == id).collect(),
        None => found.candidates.iter().collect(),
    };
    let errors: Vec<_> = found.errors.iter().map(ToString::to_string).collect();
    if candidates.is_empty() {
        let why = if errors.is_empty() {
            "is the scanner on, and ASFireWire installed on macOS 26+?".to_string()
        } else {
            errors.join("; ")
        };
        let hint = late_scanner_hint(found.rescan);
        return Err(format!("no Flextight found ({why}){hint}").into());
    }
    let mut last_err = None;
    for c in candidates {
        match c.open() {
            Ok(s) => return Ok(s),
            Err(e) => last_err = Some(format!("{}: {e}", c.name)),
        }
    }
    Err(format!(
        "no supported Flextight found ({})",
        last_err.unwrap_or_default()
    )
    .into())
}

/// Progress on stderr, as text or JSON lines (`--progress`), for the driver and for the rows of
/// a scan; and the driver's way to hear that a stop was asked for (`cancel`). Shared (`&Progress`
/// is the observer) so a scan's row callback reports through it too.
struct Progress {
    json: bool,
    /// The last phase and fraction printed, so a scan's rows print once per percent.
    last: RefCell<Option<(String, f32)>>,
}

impl Progress {
    fn new(mode: ProgressArg) -> Progress {
        Progress {
            json: mode == ProgressArg::Json,
            last: RefCell::new(None),
        }
    }

    /// Prints `fraction` of `phase` (a `snake_case` id such as `scanning`) unless less than a
    /// percent has passed since the last line of the same phase.
    fn report(&self, phase: &str, fraction: f32) {
        let fraction = fraction.clamp(0.0, 1.0);
        let mut last = self.last.borrow_mut();
        // Same phase: print once a percent has passed, and the end once.
        if let Some((p, f)) = &*last
            && p == phase
            && (fraction <= *f || (fraction < 1.0 && fraction - f < 0.01))
        {
            return;
        }
        *last = Some((phase.to_string(), fraction));
        if self.json {
            let line = serde_json::json!({ "phase": phase, "fraction": num(fraction) });
            eprintln!("{line}");
        } else {
            let label = phase.replace('_', " ");
            eprint!("\r{:>5.1}% {label:<40}", fraction * 100.0);
            let _ = std::io::stderr().flush();
        }
    }

    /// Ends the text line, so what follows starts on its own.
    fn finish(&self) {
        if self.last.take().is_some() && !self.json {
            eprintln!();
        }
    }
}

impl Observer for &Progress {
    fn progress(&mut self, fraction: f32, message: &str) {
        // The driver says "Done" when the scanner has delivered the last line.
        let phase = match message {
            "Done" => "scanning".to_string(),
            m => m.to_lowercase().replace(' ', "_"),
        };
        self.report(&phase, fraction);
    }

    fn canceled(&self) -> bool {
        cancel::requested()
    }
}

/// What a scan's setting is fitted from.
#[derive(Clone, Debug)]
enum Base {
    /// The defaults of a film, or a preset file.
    Setting(Box<ImageSetting>),
    /// A setup on the defaults of a film, as the app starts new pictures.
    Setup(develop::Film, Box<Setup>),
}

impl Base {
    /// The setting before any fit.
    fn unfitted(self) -> ImageSetting {
        match self {
            Base::Setting(s) => *s,
            Base::Setup(film, _) => workflow::default_setting(film),
        }
    }
}

/// The base `--preset` and `--film` ask for; `film` is the film type when neither gives one.
fn base_setting(out: &Output, film: develop::Film) -> Result<Base> {
    let given = out.film.map(Film::develop);
    let Some(p) = &out.preset else {
        let s = workflow::default_setting(given.unwrap_or(film));
        return Ok(Base::Setting(Box::new(s)));
    };
    // A path, though the file is missing or cannot be read, is not a setup's name.
    if p.exists() || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) {
        let mut s = ImageSetting::load_preset(p)?;
        // The crop in a preset belongs to the scan the preset was made from.
        clear_crop(&mut s);
        return Ok(Base::Setting(Box::new(s)));
    }
    let setup = app::setup(&p.to_string_lossy())?;
    let film = given.or(setup.film()).unwrap_or(film);
    Ok(Base::Setup(film, Box::new(setup)))
}

impl Film {
    fn api(self) -> api::Film {
        match self {
            Film::Positive => api::Film::Positive,
            Film::Negative => api::Film::Negative,
            Film::Bw => api::Film::BwNegative,
            Film::BwPositive => api::Film::BwPositive,
        }
    }

    fn develop(self) -> develop::Film {
        match self {
            Film::Positive => develop::Film::Positive,
            Film::Negative => develop::Film::ColorNegative,
            Film::Bw => develop::Film::BwNegative,
            Film::BwPositive => develop::Film::BwPositive,
        }
    }
}

/// The film to scan: `--film`, else the setup's, else positive.
fn scan_film(out: &Output, base: &Base) -> api::Film {
    match (out.film, base) {
        (Some(f), _) => f.api(),
        (None, Base::Setting(_)) => api::Film::Positive,
        (None, Base::Setup(film, _)) => match film {
            develop::Film::Positive => api::Film::Positive,
            develop::Film::ColorNegative => api::Film::Negative,
            develop::Film::BwNegative => api::Film::BwNegative,
            develop::Film::BwPositive => api::Film::BwPositive,
        },
    }
}

/// The setting `convert` re-derives from: `--film` when given, else the film stored in the file
/// (a warning and positive when the file stores none).
fn convert_base_setting(out: &Output, doc: &ScanDocument, imported: bool) -> Result<Base> {
    if imported || doc.settings.current().is_none() {
        if out.film.is_none() && out.preset.is_none() {
            eprintln!(
                "warning: the file stores no film type; developing as positive (give --film)"
            );
        }
        return base_setting(out, develop::Film::Positive);
    }
    base_setting(out, develop::film(&doc.current()))
}

/// Derives levels / negative parameters from the scan itself. With the scan's `dpi` the Print
/// and Flat engines fit as the app does when a scan finishes: the film base from the rebate and
/// the density ranges from the pictures (without it, both from the whole image, carrier and
/// frame gaps included).
fn fit_setting(
    base: Base,
    out: &Output,
    image: &Image,
    dpi: Option<f32>,
    preview_frame: Option<&str>,
) -> Result<ImageSetting> {
    let engine = out.engine;
    if out.flexcolor && engine != EngineKind::Classic {
        eprintln!(
            "note: FlexColor only understands the classic engine; the file keeps the classic setting"
        );
    }
    let size_cm = dpi
        .filter(|d| *d > 0.0)
        .map(|d| flexdrum_acquisition::finish::size_cm(image, d));
    let req = FitRequest {
        engine,
        // A preset file keeps its levels; a setup's levels are fitted again, as in the app.
        auto_levels: out.preset.is_none() || matches!(base, Base::Setup(..)),
        restore_fade: out.restore_fade,
        dark_detail: out.dark_detail,
        gray_mix: Some(match out.gray_mix {
            GrayMixArg::Luminance => GrayMix::Luminance,
            GrayMixArg::Red => GrayMix::Red,
            GrayMixArg::Green => GrayMix::Green,
            GrayMixArg::Blue => GrayMix::Blue,
        }),
    };
    let fit = |s| -> Result<ImageSetting> {
        let fitted = flexdrum_acquisition::finish::fit(s, image, size_cm, preview_frame, req)?;
        for n in &fitted.notes {
            eprintln!("note: {n}");
        }
        Ok(fitted.setting)
    };
    match base {
        Base::Setting(s) => fit(*s),
        Base::Setup(film, setup) => {
            let mut failed = None;
            let mut s = setups::start(Some(&setup), film, engine, |s| {
                fit(s.clone()).unwrap_or_else(|e| {
                    failed = Some(e);
                    s
                })
            });
            // The setup's own amount went over the one asked for.
            if let Some(v) = out.dark_detail {
                develop::set_shadow_recovery(&mut s, v);
            }
            failed.map_or(Ok(s), Err)
        }
    }
}

/// A file `scan` or `convert` wrote, as `--json` reports it.
struct Written {
    path: PathBuf,
    /// What it is: `fff`, `tiff`, `export`, `linear`, `log`, `lut` or `dng`.
    kind: &'static str,
    /// The file format: `fff`, `tiff`, `jpeg`, `png`, `webp`, `avif`, `dng` or `cube`.
    format: &'static str,
    /// Pixel size, None for a LUT.
    size: Option<(u32, u32)>,
    dpi: Option<f64>,
    /// Bits per sample, None for a LUT.
    bits: Option<u16>,
}

impl Written {
    /// A plain output (never linked) written through the one export path, which checks the
    /// file before it replaces anything: `--tiff`, `--linear`, `--log` and `--dng`.
    fn plain(
        doc: &ScanDocument,
        path: PathBuf,
        kind: &'static str,
        write: Write,
    ) -> Result<(Written, export::Exported)> {
        let format = if matches!(write, Write::Dng(_)) {
            "dng"
        } else {
            "tiff"
        };
        let job = ExportJob {
            doc,
            path: &path,
            write,
            source: None,
        };
        let exported = export::run(&job, None)?;
        let w = Written {
            path,
            kind,
            format,
            size: Some(exported.size),
            dpi: Some(exported.written.dpi),
            bits: Some(exported.written.bits),
        };
        Ok((w, exported))
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "path": self.path.display().to_string(),
            "kind": self.kind,
            "format": self.format,
            "width": self.size.map(|s| s.0),
            "height": self.size.map(|s| s.1),
            "dpi": self.dpi.map(num),
            "bits": self.bits,
        })
    }
}

/// The files written so far. A stop asked for between two files (`cancel`) removes them all.
#[derive(Default)]
struct Outputs(Vec<Written>);

impl Outputs {
    fn add(&mut self, w: Written) -> Result<()> {
        self.0.push(w);
        if cancel::requested() {
            self.remove();
            return Err(cancel::error());
        }
        Ok(())
    }

    fn remove(&self) {
        for w in &self.0 {
            if std::fs::remove_file(&w.path).is_ok() {
                eprintln!("removed {}", w.path.display());
            }
        }
    }
}

/// Writes the 3F and the exports asked for. With --name-preset or --name-template, every path
/// is a folder and the file in it is named from `name` and the document.
fn write_outputs(
    doc: &ScanDocument,
    out: &Output,
    path: Option<&Path>,
    name: &str,
    source: Option<&Path>,
) -> Result<Vec<Written>> {
    let settings = app::export_settings();
    let settings = match &out.export_preset {
        Some(name) => settings.with_preset(&app::export_preset(name)?),
        None => settings,
    };
    write_outputs_with(doc, out, path, name, source, &settings)
}

/// `write_outputs` starting from `settings` (the app's export settings) for every choice the
/// flags in `out` leave open.
fn write_outputs_with(
    doc: &ScanDocument,
    out: &Output,
    path: Option<&Path>,
    name: &str,
    source: Option<&Path>,
    settings: &ExportSettings,
) -> Result<Vec<Written>> {
    cancel::check()?;
    let namer = names::Namer::new(&out.naming)?;
    let place = |p: &Path, ext: &str| names::place(namer.as_ref(), doc, name, p, ext);
    let linked = app::link_exports(out.link, out.no_link, settings)?;
    let mut done = Outputs::default();
    // The scan the exports are made from: the file converted, else the 3F written here.
    let mut source = source.map(Path::to_path_buf);
    if let Some(p) = path
        && let Some(p) = place(p, "fff")?
    {
        source.get_or_insert_with(|| p.clone());
        doc.save_with(
            &p,
            if out.flexcolor {
                Flavor::FlexColor
            } else {
                Flavor::Flexdrum
            },
            SaveOptions {
                binary_settings: out.max_compat,
                ..Default::default()
            },
        )?;
        eprintln!("wrote {}", p.display());
        done.add(Written {
            path: p,
            kind: "fff",
            format: "fff",
            size: Some((doc.image.width() as u32, doc.image.height() as u32)),
            dpi: Some(doc.dpi),
            bits: Some(16),
        })?;
    }
    let resolved = Resolved::new(out, settings)?;
    if let Some(opts) = &resolved.opts {
        if let Some(p) = &out.tiff
            && let Some(p) = place(p, "tif")?
        {
            let write = Write::Tiff {
                bits: out.bits,
                opts,
            };
            let (w, exported) = Written::plain(doc, p, "tiff", write)?;
            roundtrip::wrote(&w.path, &exported);
            done.add(w)?;
        }
        if let Some(p) = &out.export {
            let spec = export_spec(out, settings, p)?;
            if let Some(p) = place(p, spec.format.extension())? {
                let src = source.as_deref().filter(|s| s.is_file() && linked);
                let lib = src.and_then(|_| app::library());
                let job = ExportJob {
                    doc,
                    path: &p,
                    write: Write::New { spec: &spec, opts },
                    source: src.map(|path| Source { path, scan: None }),
                };
                let exported = export::run(&job, lib.as_ref())?;
                roundtrip::wrote(&p, &exported);
                done.add(Written {
                    path: p,
                    kind: "export",
                    format: choices::format_name(spec.format),
                    size: Some(exported.size),
                    dpi: Some(exported.written.dpi),
                    bits: Some(exported.written.bits),
                })?;
            }
        }
    }
    if let Some(p) = &out.linear
        && let Some(p) = place(p, "tif")?
    {
        let write = Write::ScanData(ScanData::Linear);
        let (w, exported) = Written::plain(doc, p, "linear", write)?;
        roundtrip::wrote(&w.path, &exported);
        done.add(w)?;
    }
    if let Some(p) = &out.lut
        && let Some(p) = place(p, "cube")?
    {
        let opts = LutOptions {
            size: usize::from(out.lut_size),
            color: resolved
                .opts
                .as_ref()
                .and_then(|o| o.color.clone())
                .unwrap_or_default(),
        };
        let title = p.file_stem().unwrap_or_default().to_string_lossy();
        // Not through `export::run`: a `.cube` is text, with no picture to check (module docs).
        let r = lut::export(doc, &p, &title, &opts)?;
        eprintln!(
            "wrote {} ({}-point look LUT; input: the scan's log TIFF, --log; against Flexdrum's \
             render: {})",
            p.display(),
            opts.size,
            r.accuracy
        );
        done.add(Written {
            path: p,
            kind: "lut",
            format: "cube",
            size: None,
            dpi: None,
            bits: None,
        })?;
    }
    if let Some(p) = &out.log
        && let Some(p) = place(p, "tif")?
    {
        let write = Write::ScanData(ScanData::Log);
        let (w, exported) = Written::plain(doc, p, "log", write)?;
        roundtrip::wrote(&w.path, &exported);
        done.add(w)?;
    }
    if let Some(p) = &out.dng
        && let Some(p) = place(p, "dng")?
    {
        let opts = DngOptions {
            gps: pick(out.gps, out.no_gps, settings.spec.gps),
            credit: credit(out, &settings.spec.credit),
            content: out.dng_content.unwrap_or(settings.spec.dng_content),
            input: resolved.input.clone(),
        };
        let (w, exported) = Written::plain(doc, p, "dng", Write::Dng(&opts))?;
        for n in &exported.notes {
            eprintln!("note: {n}");
        }
        if let Some(r) = &exported.dng {
            eprintln!(
                "wrote {} ({:?}, {} x {}, black {} white {}, baseline exposure {:+.2}, neutral \
                 {:.3}/{:.3}/{:.3}, {})",
                w.path.display(),
                r.content,
                r.width,
                r.height,
                r.black_level,
                r.white_level,
                r.baseline_exposure,
                r.as_shot_neutral[0],
                r.as_shot_neutral[1],
                r.as_shot_neutral[2],
                r.profile_name
            );
        }
        done.add(w)?;
    }
    Ok(done.0)
}

/// What `scan --json` and `convert --json` print: the files written, the time taken, and the
/// scan they came from.
fn result_json(doc: &ScanDocument, files: &[Written], started: Instant) -> serde_json::Value {
    serde_json::json!({
        "files": files.iter().map(Written::json).collect::<Vec<_>>(),
        "elapsed_ms": started.elapsed().as_millis() as u64,
        "model": doc
            .settings
            .metadata
            .as_ref()
            .and_then(|m| m.scanner.as_deref())
            .filter(|m| !m.is_empty()),
        "film": film_name(develop::film(&doc.current())),
        "width": doc.image.width(),
        "height": doc.image.height(),
        "dpi": num(doc.dpi),
    })
}

/// The `--film` spelling of `film`.
fn film_name(film: develop::Film) -> &'static str {
    match film {
        develop::Film::Positive => "positive",
        develop::Film::ColorNegative => "negative",
        develop::Film::BwNegative => "bw",
        develop::Film::BwPositive => "bw-positive",
    }
}

/// The output choices resolved once per run: the scanner profile loaded from --input-profile
/// (None when not given), and, when a TIFF, export or LUT is asked for, the export options.
struct Resolved {
    input: Option<Arc<InputProfile>>,
    opts: Option<ExportOptions>,
}

impl Resolved {
    fn new(out: &Output, settings: &ExportSettings) -> Result<Resolved> {
        let wants_opts = out.tiff.is_some() || out.export.is_some() || out.lut.is_some();
        let input = if wants_opts || out.dng.is_some() {
            load_input_profile(out.input_profile.as_deref())?
        } else {
            None
        };
        let opts = wants_opts
            .then(|| export_options(out, settings, input.clone()))
            .transpose()?;
        Ok(Resolved { input, opts })
    }
}

/// Loads --input-profile when given.
pub(crate) fn load_input_profile(path: Option<&Path>) -> Result<Option<Arc<InputProfile>>> {
    Ok(path
        .map(|p| InputProfile::from_file(p).map(Arc::new))
        .transpose()?)
}

/// Color, rounding and compression for TIFF and other exports: the app's settings (FlexColor's
/// with --flexcolor), then the flags.
fn export_options(
    out: &Output,
    settings: &ExportSettings,
    input: Option<Arc<InputProfile>>,
) -> Result<ExportOptions> {
    let mut opts = if out.flexcolor {
        // FlexColor's pixels; JPEG tables still follow the app's performance profile.
        ExportOptions {
            optimize_jpeg: settings.optimize_jpeg,
            ..ExportOptions::flexcolor()
        }
    } else {
        settings.options(None)
    };
    opts.compress = pick(out.compress, out.no_compress, opts.compress);
    if let Some(r) = out.rounding {
        opts.rounding = r;
    }
    let color = opts.color.get_or_insert_with(ColorOptions::default);
    if let Some(s) = out.output_space {
        color.rgb = s;
    }
    if let Some(path) = &out.output_profile {
        color.rgb = OutputSpace::custom(path)?;
    }
    if let Some(path) = &out.gray_profile {
        color.gray = GrayOutput::custom(path)?;
    }
    if let Some(g) = out.gray_output {
        color.gray = g;
    }
    if input.is_some() {
        color.input = input;
    }
    let input = color.input();
    if input.is_approximate() {
        eprintln!("note: no scanner profile found; using {}", input.name());
    }
    Ok(opts)
}

/// The --export format and choices: the app's settings, then the flags. The format comes from
/// --export-format or the extension.
fn export_spec(out: &Output, settings: &ExportSettings, path: &Path) -> Result<ExportSpec> {
    let base = &settings.spec;
    // With a preset the settings already hold its format; the extension only decides without one.
    let format = match out.export_format {
        Some(f) => f,
        None if out.export_preset.is_some() => base.format,
        None => path
            .extension()
            .and_then(|e| Format::from_extension(&e.to_string_lossy()))
            .ok_or_else(|| {
                format!(
                    "{}: unknown export format; use .jpg, .jxl, .png, .webp, .avif, .tif, .dng or --export-format",
                    path.display()
                )
            })?,
    };
    // A size given on the command line replaces the app's (or the preset's) size, whichever
    // way that was set.
    let flag_size = out.long_edge.is_some()
        || out.short_edge.is_some()
        || out.fit.is_some()
        || out.percent.is_some();
    let (long_edge, scale_percent, short_edge, fit) = if flag_size {
        (out.long_edge, out.percent, out.short_edge, out.fit)
    } else {
        (
            base.long_edge,
            base.scale_percent,
            base.short_edge,
            base.fit,
        )
    };
    Ok(ExportSpec {
        format,
        bits: out.export_bits.unwrap_or(base.bits),
        quality: out.quality.unwrap_or(base.quality),
        long_edge,
        scale_percent,
        short_edge,
        fit,
        ppi: out.ppi.or(base.ppi),
        sharpening: out.output_sharpening.unwrap_or(base.sharpening),
        dng_content: out.dng_content.unwrap_or(base.dng_content),
        // A raw preset's linear TIFF stays linear while the format is still TIFF.
        linear: out.export_preset.is_some() && base.linear && format == Format::Tiff,
        gps: pick(out.gps, out.no_gps, base.gps),
        credit: credit(out, &base.credit),
        // A preset's flat positive stays flat; the app's own setting has no flat choice.
        flat: out.flat || (out.export_preset.is_some() && base.flat),
    })
}

/// A yes/no choice: the flag for it, or the flag against it (clap keeps only the last one given),
/// else the app's value.
fn pick(on: bool, off: bool, app: bool) -> bool {
    if on {
        true
    } else if off {
        false
    } else {
        app
    }
}

/// The byline, copyright and keywords of the export: the app's, each replaced by its flag (an
/// empty one clears it).
fn credit(out: &Output, base: &Credit) -> Credit {
    let text = |v: &str| Some(v.trim().to_string()).filter(|s| !s.is_empty());
    Credit {
        byline: out.byline.as_deref().map_or(base.byline.clone(), text),
        copyright: out
            .copyright
            .as_deref()
            .map_or(base.copyright.clone(), text),
        keywords: out
            .keywords
            .as_deref()
            .map_or(base.keywords.clone(), parse_keywords),
    }
}

fn compare_previews(input: &Path, doc: &ScanDocument, dir: &Path) -> Result<Comparison> {
    std::fs::create_dir_all(dir)?;
    let (theirs, uncorrected) =
        ScanDocument::read_previews(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let reproduced = flexcolor_preview::reproduce(doc, &uncorrected);
    match &reproduced.note {
        Some(n) => eprintln!("FlexColor for {:?} preview, {n}", reproduced.flavor),
        None => eprintln!("FlexColor for {:?} preview", reproduced.flavor),
    }
    let ours = reproduced.image;
    let comparison = flexcolor_preview::compare(&ours, &theirs)?;
    flexdrum_imaging::document::write_plain(
        &dir.join("preview-flexcolor.tif"),
        &theirs,
        false,
        8,
        0.0,
    )?;
    flexdrum_imaging::document::write_plain(
        &dir.join("preview-ours-classic.tif"),
        &ours,
        false,
        8,
        0.0,
    )?;
    eprintln!("wrote previews to {}", dir.display());
    Ok(comparison)
}

/// A number for JSON, rounded to 4 decimals (an f32 would print as 0.4112217426300049).
pub(crate) fn num(v: impl Into<f64>) -> f64 {
    (v.into() * 1e4).round() / 1e4
}

/// Prints a JSON document, pretty, on stdout (the `--json` output of every command).
fn print_json(v: &serde_json::Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}

fn run(cli: Cli) -> Result<ExitCode> {
    if cli.no_app_settings {
        app::ignore();
    }
    // Part of a picture, as its curves are, so `--no-app-settings` does not turn it off.
    let dirs = flexdrum_library::ConfigDir::resolve();
    flexdrum_imaging::cube_look::use_dir(&dirs.luts());
    flexdrum_imaging::dust_ai::use_dirs(&dirs.models(), &dirs.dust_results());
    let progress = Progress::new(cli.progress);
    match cli.cmd {
        Cmd::List { sim } => {
            if sim {
                for d in api::list_devices(true)?.iter().filter(|d| d.is_sim) {
                    println!("{}\t{} {}\tsimulated", d.id, d.vendor, d.product);
                }
                return Ok(ExitCode::SUCCESS);
            }
            let hint = late_scanner_hint(find_scanners().rescan);
            let devices = flextight_transport::enumerate()?;
            if devices.is_empty() {
                eprintln!("no SCSI devices found (is the scanner on? use --sim for the simulator)");
            }
            if !hint.is_empty() {
                eprintln!("{}", hint.trim_start());
            }
            for d in devices {
                println!(
                    "{}\t{} {} {}\ttype {}",
                    d.id, d.vendor, d.product, d.revision, d.peripheral_type
                );
            }
        }
        Cmd::Frames { model } => {
            println!(
                "{:<16} {:>9} {:>9} {:>10}",
                "frame", "width cm", "height cm", "native dpi"
            );
            for f in frames::for_model(model) {
                let dpi = flextight::optics::native_dpi(model, f.width_mode1);
                println!(
                    "{:<16} {:>9.3} {:>9.3} {:>10.0}",
                    f.name, f.width_mode1, f.height, dpi
                );
            }
        }
        Cmd::Info {
            dev,
            firmware,
            json,
        } => {
            let mut s = open_scanner(&dev)?;
            let set = firmware
                .map(|dir| FirmwareSet::load(&dir, Kit::of(s.model)))
                .transpose()?;
            let report = ScannerReport::read(&mut s, set.as_ref(), today())?;
            if json {
                print_json(&serde_json::to_value(&report)?)?;
                return Ok(ExitCode::SUCCESS);
            }
            print!("{report}");
        }
        Cmd::Capabilities { dev, json } => {
            let sim = dev.sim.then(|| dev.sim_model.unwrap_or(Model::F848));
            let (device, caps) = capabilities::find(sim, dev.device.as_deref())?;
            if json {
                print_json(&capabilities::json(&device, &caps))?;
            } else {
                capabilities::print(&device, &caps);
            }
        }
        Cmd::LoadFpga { dev, firmware } => {
            let mut s = open_scanner(&dev)?;
            let set = FirmwareSet::load(&firmware, Kit::of(s.model))?;
            s.update_fpgas(&set, &mut &progress)?;
            progress.finish();
            eprintln!("FPGAs loaded");
        }
        Cmd::Plan { model, geo } => {
            let p = plan_scan(&request(model, &geo)?, &Calibration::for_model(model))?;
            println!("field width   {:.3} cm", p.field_width_cm);
            println!(
                "optical dpi   {:.0} (binning x{} -> {:.0} dpi delivered)",
                p.take_one_dpi, p.take, p.dpi
            );
            println!("pixels        {} x {}", p.width, p.lines);
            println!(
                "size          {:.1} MB as 16-bit RGB",
                f64::from(p.width) * f64::from(p.lines) * 6.0 / 1e6
            );
        }
        Cmd::Scan {
            dev,
            geo,
            out,
            autofocus,
            output,
            no_serial,
            keep_partial,
            sim_fault,
            json,
        } => {
            let base = base_setting(&out, develop::Film::Positive)?;
            let spec = scan_spec(&geo, scan_film(&out, &base), autofocus);
            return run_scan(
                &ScanRun {
                    dev: &dev,
                    spec,
                    out: &out,
                    base,
                    output: output.as_deref(),
                    no_serial,
                    keep_partial,
                    sim_fault: &sim_fault,
                    json,
                },
                &progress,
            );
        }
        Cmd::Preview {
            dev,
            frame,
            out,
            output,
            no_serial,
            sim_fault,
            json,
        } => {
            let base = base_setting(&out, develop::Film::Positive)?;
            let spec = preview_spec(frame, scan_film(&out, &base));
            return run_scan(
                &ScanRun {
                    dev: &dev,
                    spec,
                    out: &out,
                    base,
                    output: output.as_deref(),
                    no_serial,
                    keep_partial: false,
                    sim_fault: &sim_fault,
                    json,
                },
                &progress,
            );
        }
        Cmd::Detect(args) => detect::run(args)?,
        Cmd::Dx(args) => detect::run_dx(args)?,
        Cmd::Focus(args) => return focus::run(args),
        Cmd::Resolve(args) => resolve::run(args)?,
        Cmd::CheckFocus {
            dev,
            geo,
            start,
            json,
        } => {
            let mut scanner = open_scanner(&dev)?;
            let req = request(scanner.model, &geo)?;
            let sweep = scanner.check_focus_from(&req, start, &mut &progress);
            progress.finish();
            focus::print_sweep(&sweep?, start, json)?;
        }
        Cmd::BuildProfile(args) => it8::run(args)?,
        Cmd::Firmware(cmd) => firmware::run(cmd)?,
        Cmd::Bringup(cmd) => return bringup::run(cmd),
        Cmd::Negative(args) => negative::run(args)?,
        Cmd::Match(args) => reference::run(args)?,
        Cmd::Roll(args) => roll::run(args)?,
        Cmd::Names(args) => names::run(args)?,
        Cmd::Presets(args) => presets::run(args)?,
        Cmd::Library(args) => library::run(args)?,
        Cmd::Stats(args) => stats::run(args)?,
        Cmd::Serve(args) => serve::run(args)?,
        Cmd::Service(args) => service::run(args)?,
        Cmd::ContactSheet(args) => contact_sheet::run(args)?,
        Cmd::SelfUpdate(args) => return self_update::run(args),
        Cmd::Licenses => {
            // Not `print!`, which panics when a pager closes the pipe early.
            let text = include_bytes!("../../../THIRD-PARTY-LICENSES.txt");
            match std::io::stdout().write_all(text) {
                Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => return Err(e.into()),
                _ => {}
            }
        }
        Cmd::ExportInfo(args) => roundtrip::info(args)?,
        Cmd::UpdateExport(args) => roundtrip::update(args)?,
        Cmd::Profile { input } => {
            let t = flexdrum_imaging::tiff::TiffFile::open(&input)
                .map_err(|e| format!("{}: {e}", input.display()))?;
            match t.ifds[0].get(flexdrum_imaging::tiff::tag::ICC_PROFILE) {
                Some(e) => println!(
                    "{} ({} bytes)",
                    icc::profile_description(&e.bytes).unwrap_or_else(|| "unreadable".into()),
                    e.bytes.len()
                ),
                None => println!("no embedded profile"),
            }
        }
        Cmd::Inspect {
            input,
            compare,
            json,
        } => {
            // Even --compare uses only the two preview images, never the full scan.
            let doc = ScanDocument::open_unloaded(&input)
                .map_err(|e| format!("{}: {e}", input.display()))?;
            let src = &doc.source;
            let compared = match &compare {
                Some(dir) => Some(compare_previews(&input, &doc, dir)?),
                None => None,
            };
            let catalog = doc.catalog();
            if json {
                let settings: Vec<_> = doc
                    .settings
                    .settings
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let c = &s.correction;
                        serde_json::json!({
                            "index": i,
                            "current": i as i64 == doc.settings.current_ix,
                            "name": s.name.clone().unwrap_or_default(),
                            "film": format!("{:?}", develop::film(s)),
                            "mode": c.mode(),
                            "gray_mix": format!("{:?}", develop::gray_mix(s)),
                            "gamma": num(c.gamma()),
                            "highlight": c.highlight4(),
                            "shadow": c.shadow4(),
                            "saturation": c.saturation.unwrap_or(0),
                            "engine": format!("{:?}", develop::engine(s)),
                            "negative": develop::negative_params(s).as_ref().map(negative::fit_json),
                        })
                    })
                    .collect();
                let c = &src.created;
                print_json(&serde_json::json!({
                    "file": input.display().to_string(),
                    "width": doc.image.width(),
                    "height": doc.image.height(),
                    "dpi": num(doc.dpi),
                    "source": {
                        "device_type": src.device_type,
                        "scanner_model": src.scanner_model,
                        "dark_std_dev": num(src.dark_std_dev),
                        "frame": src.frame,
                        "scanned": format!(
                            "{}-{:02}-{:02}T{:02}:{:02}", c.year, c.month, c.day, c.hour, c.minute
                        ),
                        "application": src.application,
                        "scanner": src.scanner,
                    },
                    "settings": settings,
                    "roll": catalog.as_ref().map(|c| &c.roll),
                    "frame": catalog.as_ref().map(|c| &c.frame),
                    "provenance": doc.provenance().map(|p| p.lines()),
                    "compare": compared.as_ref().map(|c| serde_json::json!({
                        "mean_difference": c.channels.map(|e| num(e.mean)),
                        "p99_difference": c.channels.map(|e| e.p99),
                        "max_difference": c.channels.map(|e| e.max),
                        "within_1_percent": num(c.hist[0]),
                        "within_2_to_4_percent": num(c.hist[1]),
                        "within_5_to_10_percent": num(c.hist[2]),
                        "within_11_to_25_percent": num(c.hist[3]),
                        "over_25_percent": num(c.hist[4]),
                        "mean_signed_difference": c.signed.map(num),
                        "signed_difference_by_tone": c.by_tone.map(|b| b.map(|v| v.map(num))),
                    })),
                }))?;
                return Ok(ExitCode::SUCCESS);
            }
            println!(
                "image     {} x {} px, {:.0} dpi",
                doc.image.width(),
                doc.image.height(),
                doc.dpi
            );
            println!(
                "source    device {} model {} dark sd {:.2}, frame {}, scanned {}-{:02}-{:02} {:02}:{:02}",
                src.device_type,
                src.scanner_model,
                src.dark_std_dev,
                src.frame,
                src.created.year,
                src.created.month,
                src.created.day,
                src.created.hour,
                src.created.minute
            );
            println!(
                "          app {:?}, scanner {:?}",
                src.application, src.scanner
            );
            for (i, s) in doc.settings.settings.iter().enumerate() {
                let c = &s.correction;
                println!(
                    "{} setting {:?}: film {:?}, mode {}, gray mix {:?}, gamma {}, highlight {:?}, shadow {:?}, sat {}, engine {:?} {:?}",
                    if i as i64 == doc.settings.current_ix {
                        "*"
                    } else {
                        " "
                    },
                    s.name.clone().unwrap_or_default(),
                    develop::film(s),
                    c.mode(),
                    develop::gray_mix(s),
                    c.gamma(),
                    c.highlight4(),
                    c.shadow4(),
                    c.saturation.unwrap_or(0),
                    develop::engine(s),
                    develop::adjustments(s)
                );
                if let Some(p) = develop::negative_params(s) {
                    println!("          fit {}", negative::fit_line(&p));
                }
            }
            if let Some(m) = &doc.settings.metadata {
                let mut m = m.clone();
                m.extra.remove(flexdrum_imaging::provenance::PROVENANCE_KEY);
                m.extra.remove(flexdrum_imaging::catalog::ROLL_KEY);
                m.extra.remove(flexdrum_imaging::catalog::FRAME_KEY);
                println!("flexdrum  {m:?}");
            }
            if let Some(c) = &catalog {
                let db = flexdrum_imaging::stocks::shared();
                for (i, l) in roll::describe(c, &db).iter().enumerate() {
                    println!("{} {l}", if i == 0 { "roll     " } else { "         " });
                }
            }
            match doc.provenance() {
                Some(p) => {
                    for (i, l) in p.lines().iter().enumerate() {
                        println!("{} {l}", if i == 0 { "provenance" } else { "         " });
                    }
                }
                None => println!("provenance none"),
            }
            if let Some(c) = compared {
                println!(
                    "compare   mean |ours - FlexColor| per channel (8-bit levels): R {:.2} G {:.2} B {:.2}",
                    c.channels[0].mean, c.channels[1].mean, c.channels[2].mean
                );
                println!(
                    "          samples within 1: {:.1}%, 2-4: {:.1}%, 5-10: {:.1}%, 11-25: {:.1}%, >25: {:.1}%",
                    c.hist[0], c.hist[1], c.hist[2], c.hist[3], c.hist[4]
                );
                println!(
                    "          mean ours - FlexColor: R {:+.2} G {:+.2} B {:+.2}",
                    c.signed[0], c.signed[1], c.signed[2]
                );
                for (ch, bins) in ["R", "G", "B"].iter().zip(&c.by_tone) {
                    let cells: Vec<String> = bins
                        .iter()
                        .enumerate()
                        .map(|(i, v)| match v {
                            Some(v) => format!("{:>3}: {v:+6.1}", i * 32),
                            None => format!("{:>3}:      -", i * 32),
                        })
                        .collect();
                    println!("          {ch} by FlexColor value  {}", cells.join("  "));
                }
            }
        }
        Cmd::Convert {
            input,
            out,
            output,
            keep_settings,
            import,
            json,
        } => {
            let started = Instant::now();
            cancel::install();
            let mut doc = match import {
                None => open_doc(&input)?,
                Some(i) => {
                    let enc = match i {
                        ImportArg::Flexcolor => PixelEncoding::FlexColorGamma2,
                        ImportArg::Linear => PixelEncoding::Linear16,
                    };
                    ScanDocument::import_tiff(
                        &input,
                        enc,
                        base_setting(&out, develop::Film::Positive)?.unfitted(),
                        flexdrum_imaging::document::SOFTWARE,
                    )
                    .map_err(|e| format!("{}: {e}", input.display()))?
                }
            };
            eprintln!(
                "{}: {} x {} px at {:.0} dpi",
                input.display(),
                doc.image.width(),
                doc.image.height(),
                doc.dpi
            );
            if !keep_settings {
                let base = convert_base_setting(&out, &doc, import.is_some())?;
                let s = fit_setting(base, &out, &*doc.image.load()?, Some(doc.dpi as f32), None)?;
                doc.settings.settings.push(s);
                doc.settings.current_ix = doc.settings.settings.len() as i64 - 1;
            }
            let name = input.file_stem().map(|s| s.to_string_lossy().into_owned());
            let files = write_outputs(
                &doc,
                &out,
                output.as_deref(),
                &name.unwrap_or_default(),
                Some(&input),
            )?;
            if json {
                print_json(&result_json(&doc, &files, started))?;
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Rust ignores SIGPIPE, so printing to a closed pipe (`flexctl ... | head`) would panic.
/// Restore the default so the process ends quietly, as other command line tools do. Other
/// platforms get the same result from `out` (a broken pipe is a quiet exit).
fn restore_sigpipe() {
    #[cfg(unix)]
    // SAFETY: setting a signal disposition to the default, before any threads exist.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

fn main() -> ExitCode {
    restore_sigpipe();
    self_update::clean_old();
    let mut cli = Cli::parse();
    if let Some(dir) = cli.record.take() {
        if matches!(cli.cmd, Cmd::Bringup(_)) {
            eprintln!("error: bringup records its own trace into its bundle; leave out --record");
            return ExitCode::FAILURE;
        }
        let _ = RECORD.set(dir);
    }
    let mut logger =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"));
    // A bring-up session logs the driver in detail into its bundle instead of the terminal.
    if let Cmd::Bringup(cmd) = &mut cli.cmd {
        match cmd.prepare() {
            Ok(Some(file)) => {
                logger = env_logger::Builder::new();
                logger
                    .parse_filters("info,flextight=debug,flexctl=debug")
                    .target(env_logger::Target::Pipe(Box::new(file)));
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    logger.init();
    match run(cli) {
        Ok(code) => code,
        Err(e) if out::is_broken_pipe_error(e.as_ref()) => ExitCode::from(out::BROKEN_PIPE_EXIT),
        Err(_) if cancel::requested() => {
            eprintln!("canceled");
            ExitCode::from(cancel::EXIT_CANCELED)
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The local date, for the service interval.
fn today() -> flextight::usage::Date {
    flexdrum_acquisition::usage_date(chrono::Local::now().date_naive())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_recorded_command_line_hides_the_home_folder() {
        assert_eq!(
            without_home(
                r"scan --out C:/Users/Ann B/x --in C:\Users\Ann B\y",
                r"C:\Users\Ann B"
            ),
            r"scan --out ~/x --in ~\y"
        );
        assert_eq!(without_home("info", ""), "info");
    }

    #[test]
    fn the_recorded_command_line_leaves_out_the_trace_folder() {
        let args = [
            "--record",
            "/home/me/t",
            "scan",
            "--record=/x",
            "--dpi",
            "3200",
        ];
        assert_eq!(
            without_record(args.iter().map(|s| s.to_string())),
            ["scan", "--dpi", "3200"]
        );
    }

    use super::*;

    fn convert(extra: &[&str]) -> Output {
        let mut args = vec!["flexctl", "convert", "in.3f"];
        args.extend_from_slice(extra);
        match Cli::try_parse_from(args).unwrap().cmd {
            Cmd::Convert { out, .. } => out,
            _ => unreachable!(),
        }
    }

    /// The flags' defaults are the library's, which the app starts from too.
    #[test]
    fn flag_defaults_are_the_export_defaults() {
        let out = convert(&["--export", "x.tif"]);
        let none = ExportSettings::default();
        let spec = export_spec(&out, &none, Path::new("x.tif")).unwrap();
        assert_eq!(spec, ExportSpec::default());
        assert_eq!(
            export_options(&out, &none, None).unwrap(),
            ExportOptions::default()
        );
        assert!(credit(&out, &none.spec.credit).is_empty());
    }

    /// The app's settings that differ from the defaults.
    fn app_settings() -> ExportSettings {
        let mut s = ExportSettings::default();
        s.spec.format = Format::Jpeg;
        s.spec.bits = 8;
        s.spec.quality = 60;
        s.spec.scale_percent = Some(50);
        s.spec.ppi = Some(300);
        s.spec.sharpening = OutputSharpening::Low;
        s.spec.dng_content = DngContent::LinearPositive;
        s.spec.gps = true;
        s.spec.credit.byline = Some("App Name".into());
        s.spec.credit.keywords = vec!["film".into()];
        s.rounding = Rounding8::Dither;
        s.compress = false;
        s.space = OutputSpace::Srgb;
        s.gray = GrayOutput::Gamma18;
        s.link = true;
        s.optimize_jpeg = false;
        s
    }

    /// With no flag for a choice, flexctl takes the app's setting.
    #[test]
    fn absent_flags_follow_the_apps_settings() {
        let s = app_settings();
        let out = convert(&["--export", "x.out"]);
        let spec = export_spec(&out, &s, Path::new("x.png")).unwrap();
        // The format still comes from the file name, not the app's format.
        assert_eq!(spec.format, Format::Png);
        assert_eq!((spec.bits, spec.quality, spec.ppi), (8, 60, Some(300)));
        assert_eq!(spec.scale_percent, Some(50));
        assert_eq!(spec.sharpening, OutputSharpening::Low);
        assert_eq!(spec.dng_content, DngContent::LinearPositive);
        assert!(spec.gps);
        assert_eq!(spec.credit, s.spec.credit);
        let opts = export_options(&out, &s, None).unwrap();
        let color = opts.color.unwrap();
        assert_eq!(opts.rounding, Rounding8::Dither);
        assert!(!opts.compress);
        // The app's Reduced JPEG tables (#471), with and without --flexcolor.
        assert!(!opts.optimize_jpeg);
        let fc = convert(&["--export", "x.out", "--flexcolor"]);
        assert!(!export_options(&fc, &s, None).unwrap().optimize_jpeg);
        assert_eq!(
            (color.rgb, color.gray),
            (OutputSpace::Srgb, GrayOutput::Gamma18)
        );
    }

    /// `--preset` takes a setup by name: its values are on the fitted setting of either engine.
    #[test]
    fn a_preset_can_be_a_setup_by_name() {
        let image = Image::from_interleaved(64, (0..64 * 48 * 3).map(|i| i as u16).collect());
        let set = |args: &[&str]| {
            let out = convert(args);
            let base = base_setting(&out, develop::Film::ColorNegative)?;
            fit_setting(base, &out, &image, None, None)
        };
        let s = set(&["--preset", "vivid"]).unwrap();
        assert_eq!(develop::film(&s), develop::Film::ColorNegative);
        assert_eq!(s.correction.saturation, Some(25));
        let s = set(&["--preset", "Flexdrum/Vivid", "--engine", "print"]).unwrap();
        assert!((develop::saturation(&s).unwrap() - 1.25).abs() < 1e-4);
        let e = set(&["--preset", "no such setup"]).unwrap_err();
        assert!(e.to_string().contains("no setup"), "{e}");
        assert!(set(&["--preset", "missing.xml"]).is_err());
    }

    /// A preset replaces the app's export choices; its format wins over the extension, and
    /// size flags still replace its size.
    #[test]
    fn an_export_preset_replaces_the_apps_choices() {
        use flexdrum_library::presets::{ExportPreset, find};
        let all = ExportPreset::builtins();
        let web = app_settings().with_preset(find(&all, "Web JPEG").unwrap());
        let out = convert(&["--export", "x.tif", "--export-preset", "web jpeg"]);
        let spec = export_spec(&out, &web, Path::new("x.tif")).unwrap();
        assert_eq!(spec.format, Format::Jpeg);
        assert_eq!((spec.long_edge, spec.scale_percent), (Some(2048), None));
        let out = convert(&[
            "--export",
            "x.jpg",
            "--export-preset",
            "Web JPEG",
            "--fit",
            "1080x1350",
        ]);
        let spec = export_spec(&out, &web, Path::new("x.jpg")).unwrap();
        assert_eq!((spec.long_edge, spec.fit), (None, Some((1080, 1350))));
        // The flat positive stays flat.
        let flat = app_settings().with_preset(find(&all, "Flat positive").unwrap());
        let out = convert(&["--export", "x.tif", "--export-preset", "Flat positive"]);
        assert!(export_spec(&out, &flat, Path::new("x.tif")).unwrap().flat);
    }

    #[test]
    fn size_flags_parse_and_replace_each_other() {
        let s = app_settings();
        let out = convert(&[
            "--export",
            "x.jpg",
            "--short-edge",
            "800",
            "--percent",
            "40",
        ]);
        let spec = export_spec(&out, &s, Path::new("x.jpg")).unwrap();
        assert_eq!(
            (spec.short_edge, spec.scale_percent, spec.long_edge),
            (Some(800), Some(40), None)
        );
        assert_eq!(choices::fit_box("1080X1350"), Ok((1080, 1350)));
        assert_eq!(choices::fit_box(" 10 * 20 "), Ok((10, 20)));
        assert!(choices::fit_box("10x0").is_err());
        assert!(choices::fit_box("wide").is_err());
        let bad = [
            "flexctl",
            "convert",
            "in.3f",
            "--export",
            "x.jpg",
            "--percent",
            "100",
        ];
        assert!(Cli::try_parse_from(bad).is_err());
    }

    /// A flag the user passed wins over the app's setting.
    #[test]
    fn explicit_flags_win_over_the_apps_settings() {
        let s = app_settings();
        let out = convert(&[
            "--export",
            "x.out",
            "--export-format",
            "webp",
            "--export-bits",
            "16",
            "--quality",
            "95",
            "--long-edge",
            "1000",
            "--output-sharpening",
            "high",
            "--dng-content",
            "scan",
            "--rounding",
            "round",
            "--output-space",
            "prophoto",
            "--gray-output",
            "none",
            "--byline",
            "  Flag Name ",
            "--copyright",
            "",
            "--keywords",
            "a, b",
        ]);
        let spec = export_spec(&out, &s, Path::new("x.jpg")).unwrap();
        assert_eq!(spec.format, Format::WebP);
        assert_eq!((spec.bits, spec.quality), (16, 95));
        // The flag's size replaces the app's percent; the app's ppi stays.
        assert_eq!((spec.long_edge, spec.scale_percent), (Some(1000), None));
        assert_eq!(spec.ppi, Some(300));
        assert_eq!(spec.sharpening, OutputSharpening::High);
        assert_eq!(spec.dng_content, DngContent::Scan);
        assert_eq!(spec.credit.byline.as_deref(), Some("Flag Name"));
        assert_eq!(spec.credit.copyright, None);
        assert_eq!(spec.credit.keywords, ["a", "b"]);
        let opts = export_options(&out, &s, None).unwrap();
        let color = opts.color.unwrap();
        assert_eq!(opts.rounding, Rounding8::Round);
        assert_eq!(
            (color.rgb, color.gray),
            (OutputSpace::ProPhoto, GrayOutput::Unconverted)
        );
        // --no-compress and --flexcolor are flags too.
        let fc = convert(&["--export", "x.out", "--flexcolor"]);
        assert_eq!(export_options(&fc, &s, None).unwrap(), {
            let mut o = ExportOptions::flexcolor();
            o.color.as_mut().unwrap().input = None;
            o.optimize_jpeg = s.optimize_jpeg;
            o
        });
    }

    /// The yes/no choices as (gps, link, compress) after resolving against an app setting.
    fn yes_no(extra: &[&str], s: &ExportSettings) -> (bool, bool, bool) {
        let mut args = vec!["--export", "x.out"];
        args.extend_from_slice(extra);
        let out = convert(&args);
        let spec = export_spec(&out, s, Path::new("x.png")).unwrap();
        let opts = export_options(&out, s, None).unwrap();
        (spec.gps, pick(out.link, out.no_link, s.link), opts.compress)
    }

    /// --no-gps, --no-link and --compress reverse an app setting for one run.
    #[test]
    fn opposite_flags_override_the_apps_settings() {
        // App: GPS on, link on, compression off.
        let on = app_settings();
        assert_eq!(yes_no(&[], &on), (true, true, false));
        assert_eq!(
            yes_no(&["--no-gps", "--no-link", "--compress"], &on),
            (false, false, true)
        );
        // App: GPS off, link off, compression on. The first flags still turn them the other way.
        let off = ExportSettings::default();
        assert_eq!(yes_no(&[], &off), (false, false, true));
        assert_eq!(
            yes_no(&["--gps", "--link", "--no-compress"], &off),
            (true, true, false)
        );
    }

    /// When both flags of a pair are given, the last one wins.
    #[test]
    fn the_last_of_a_flag_pair_wins() {
        for s in [app_settings(), ExportSettings::default()] {
            assert_eq!(
                yes_no(
                    &[
                        "--gps",
                        "--no-gps",
                        "--link",
                        "--no-link",
                        "--compress",
                        "--no-compress"
                    ],
                    &s
                ),
                (false, false, false)
            );
            assert_eq!(
                yes_no(
                    &[
                        "--no-gps",
                        "--gps",
                        "--no-link",
                        "--link",
                        "--no-compress",
                        "--compress"
                    ],
                    &s
                ),
                (true, true, true)
            );
        }
    }

    /// End to end: the written file follows the app's size setting, and a flag overrides it.
    #[test]
    fn a_written_export_follows_the_settings_unless_a_flag_says_otherwise() {
        let dir = std::env::temp_dir().join(format!("flexctl-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc = flexdrum_library::fixtures::scan(1, develop::Film::Positive);
        let mut s = ExportSettings::default();
        s.spec.long_edge = Some(32);
        // The long edge from the JPEG's start-of-frame marker.
        let edge = |p: &Path| {
            let b = std::fs::read(p).unwrap();
            let i = b
                .windows(2)
                .position(|m| m[0] == 0xFF && matches!(m[1], 0xC0..=0xC2))
                .unwrap();
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]);
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]);
            w.max(h)
        };
        let a = dir.join("a.jpg");
        let out = convert(&["--export", a.to_str().unwrap()]);
        write_outputs_with(&doc, &out, None, "x", None, &s).unwrap();
        assert_eq!(edge(&a), 32);
        let b = dir.join("b.jpg");
        let out = convert(&["--export", b.to_str().unwrap(), "--long-edge", "48"]);
        write_outputs_with(&doc, &out, None, "x", None, &s).unwrap();
        assert_eq!(edge(&b), 48);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flag_spellings_parse_to_the_variants() {
        let out = convert(&[
            "--export",
            "x.out",
            "--export-format",
            "webp",
            "--output-space",
            "display-p3",
            "--gray-output",
            "gamma18",
            "--rounding",
            "dither",
            "--output-sharpening",
            "high",
            "--dng-content",
            "positive",
            "--conflict",
            "skip",
        ]);
        assert_eq!(out.export_format, Some(Format::WebP));
        assert_eq!(out.output_space, Some(OutputSpace::DisplayP3));
        assert_eq!(out.gray_output, Some(GrayOutput::Gamma18));
        assert_eq!(out.rounding, Some(Rounding8::Dither));
        assert_eq!(out.output_sharpening, Some(OutputSharpening::High));
        assert_eq!(out.dng_content, Some(DngContent::LinearPositive));
        assert_eq!(
            out.naming.conflict,
            Some(flexdrum_imaging::naming::Conflict::Skip)
        );
        let none = convert(&["--output-space", "none", "--gray-output", "none"]);
        assert_eq!(none.output_space, Some(OutputSpace::Unconverted));
        assert_eq!(none.gray_output, Some(GrayOutput::Unconverted));
    }

    /// `--export` goes through the one export path, so the file is read back after writing; a
    /// path it cannot write is an error.
    #[test]
    fn an_export_is_written_and_read_back() {
        let dir = std::env::temp_dir().join(format!("flexctl-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let doc = flexdrum_library::fixtures::scan(1, develop::Film::Positive);
        let jpg = dir.join("x.jpg");
        let out = convert(&["--export", jpg.to_str().unwrap(), "--long-edge", "64"]);
        write_outputs_with(&doc, &out, None, "x", None, &ExportSettings::default()).unwrap();
        assert!(flexdrum_imaging::verify::check_written(&jpg, Format::Jpeg).is_ok());
        // A folder where the file should go.
        let taken = dir.join("taken.jpg");
        std::fs::create_dir_all(&taken).unwrap();
        let out = convert(&["--export", taken.to_str().unwrap()]);
        let none = ExportSettings::default();
        assert!(write_outputs_with(&doc, &out, None, "x", None, &none).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_spellings_are_refused() {
        assert!(Cli::try_parse_from(["flexctl", "convert", "a", "--output-space", "x"]).is_err());
        assert!(Cli::try_parse_from(["flexctl", "convert", "a", "--rounding", "Round"]).is_err());
    }
}
