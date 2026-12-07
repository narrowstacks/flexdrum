//! File names from templates and named presets (docs/roadmap/file-name-presets.md).
//!
//! A template is text with variables: `{name}`, `{name:format}` and `{name|fallback}`
//! (`{name:format|fallback}` for both). `{{` and `}}` are literal braces. A `/` outside braces
//! starts a subfolder; values never do (a `/` in a value is replaced). The format is a width for
//! numbers (`{seq:4}` gives `0042`; for text it pads the leading number, `{frame_no:2}` gives
//! `07A`) or a strftime pattern for dates (`{date:%Y%m%d}`). A variable without a value gives its
//! fallback, or nothing, and is reported as missing so the editor can say so.
//!
//! Every folder and file name is made valid on macOS, Windows and Linux ([`safe_component`]).
//! [`reserve`] picks the file to write under a [`Conflict`] policy. Presets live in the app's
//! settings file ([`NamePresets`]); counters in a file of their own next to it ([`Counters`]), so
//! `flexctl` can share them under a lock.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::ScanDocumentExt;
use crate::catalog::{Resolved, When};
use crate::host::MAX_PATH_BYTES;
use crate::orient::Orient;

/// Longest folder or file name written, in bytes (most file systems allow 255).
pub const MAX_COMPONENT_BYTES: usize = 200;

/// The name used when a template expands to nothing.
pub const EMPTY_NAME: &str = "scan";

/// What a variable holds, which decides the formats it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VarKind {
    Text,
    Number,
    Date,
}

/// One template variable, for the editor's help and `flexctl names vars`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VarInfo {
    pub name: &'static str,
    pub group: &'static str,
    pub kind: VarKind,
    pub help: &'static str,
}

const fn var(
    name: &'static str,
    group: &'static str,
    kind: VarKind,
    help: &'static str,
) -> VarInfo {
    VarInfo {
        name,
        group,
        kind,
        help,
    }
}

use VarKind::{Date, Number, Text};

/// Every variable, grouped as the editor lists them.
pub const VARS: &[VarInfo] = &[
    var("frame", "Scan", Text, "holder frame, e.g. 60x60"),
    var("n", "Scan", Number, "crop number in the preview's batch"),
    var(
        "name",
        "Scan",
        Text,
        "the document's name (exports and saves)",
    ),
    var("film", "Scan", Text, "pos, neg, bw or bwpos"),
    var("engine", "Scan", Text, "classic, flat or print"),
    var("dpi", "Scan", Number, "scan resolution"),
    var("width", "Scan", Number, "width of the file in pixels"),
    var("height", "Scan", Number, "height of the file in pixels"),
    var(
        "rotation",
        "Scan",
        Text,
        "r90, r180, r270, m (flipped), r90m; empty when upright",
    ),
    var("roll", "Roll", Text, "roll label, else its id"),
    var("roll_id", "Roll", Text, "roll id, e.g. R1a2b3c4d"),
    var(
        "camera",
        "Roll",
        Text,
        "camera (the frame's, else the roll's)",
    ),
    var("lens", "Roll", Text, "lens (the frame's, else the roll's)"),
    var("format", "Roll", Text, "film format: 135, 120, 4x5"),
    var("stock", "Roll", Text, "film stock, full name"),
    var(
        "stock_short",
        "Roll",
        Text,
        "film stock abbreviation, e.g. P400",
    ),
    var("iso", "Roll", Number, "box speed"),
    var("ei", "Roll", Number, "exposure index shot at"),
    var("dev", "Roll", Text, "process: C-41, E-6, B&W"),
    var("developer", "Roll", Text, "developer, e.g. Xtol"),
    var("photographer", "Roll", Text, "photographer"),
    var(
        "frame_no",
        "Frame",
        Text,
        "frame number on the roll, e.g. 12 or 12A",
    ),
    var("caption", "Frame", Text, "the frame's caption"),
    var("rating", "Frame", Number, "stars, 0 to 5"),
    var(
        "date",
        "Date",
        Date,
        "today, 2026-12-05 (strftime format: {date:%Y%m%d})",
    ),
    var(
        "time",
        "Date",
        Date,
        "now, 142501 (strftime format: {time:%H-%M})",
    ),
    var(
        "shot_date",
        "Date",
        Date,
        "when the frame was shot, else the roll's first day",
    ),
    var("developed", "Date", Date, "when the roll was developed"),
    var(
        "seq",
        "Counter",
        Number,
        "running number over every file named with a counter",
    ),
    var(
        "roll_seq",
        "Counter",
        Number,
        "running number within the roll",
    ),
    var(
        "day_seq",
        "Counter",
        Number,
        "running number within the day",
    ),
];

pub fn var_info(name: &str) -> Option<&'static VarInfo> {
    VARS.iter().find(|v| v.name == name)
}

/// A problem in a template, at a character position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateError {
    pub pos: usize,
    pub msg: String,
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at {})", self.msg, self.pos + 1)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Fmt {
    Width(usize),
    Strftime(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Lit(String),
    Var {
        info: &'static VarInfo,
        fmt: Option<Fmt>,
        fallback: Option<String>,
    },
}

/// A parsed template: folder and file name components, each a run of parts.
#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    components: Vec<Vec<Part>>,
}

impl Template {
    /// Parses `text`, reporting every error found.
    pub fn parse(text: &str) -> Result<Template, Vec<TemplateError>> {
        let chars: Vec<char> = text.chars().collect();
        let mut errors = Vec::new();
        let mut components = vec![Vec::new()];
        let mut lit = String::new();
        let flush = |lit: &mut String, parts: &mut Vec<Part>| {
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(lit)));
            }
        };
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            match c {
                '{' if chars.get(i + 1) == Some(&'{') => {
                    lit.push('{');
                    i += 2;
                }
                '}' if chars.get(i + 1) == Some(&'}') => {
                    lit.push('}');
                    i += 2;
                }
                '}' => {
                    errors.push(TemplateError {
                        pos: i,
                        msg: "a lone } (write }} for a brace)".into(),
                    });
                    i += 1;
                }
                '/' => {
                    flush(&mut lit, components.last_mut().unwrap());
                    components.push(Vec::new());
                    i += 1;
                }
                '{' => {
                    let Some(len) = chars[i + 1..].iter().position(|&c| c == '}') else {
                        errors.push(TemplateError {
                            pos: i,
                            msg: "a { without } (write {{ for a brace)".into(),
                        });
                        break;
                    };
                    let inner: String = chars[i + 1..i + 1 + len].iter().collect();
                    match parse_var(&inner) {
                        Ok(part) => {
                            flush(&mut lit, components.last_mut().unwrap());
                            components.last_mut().unwrap().push(part);
                        }
                        Err(msg) => errors.push(TemplateError { pos: i, msg }),
                    }
                    i += len + 2;
                }
                c => {
                    lit.push(c);
                    i += 1;
                }
            }
        }
        flush(&mut lit, components.last_mut().unwrap());
        if errors.is_empty() {
            Ok(Template { components })
        } else {
            Err(errors)
        }
    }

    fn vars(&self) -> impl Iterator<Item = &'static VarInfo> + '_ {
        self.components.iter().flatten().filter_map(|p| match p {
            Part::Var { info, .. } => Some(*info),
            Part::Lit(_) => None,
        })
    }

    /// Whether the template uses `{seq}`, `{roll_seq}` or `{day_seq}`, so writing a file with it
    /// advances the counters.
    pub fn uses_counters(&self) -> bool {
        self.vars().any(|v| v.group == "Counter")
    }

    /// Whether the template makes subfolders.
    pub fn has_folders(&self) -> bool {
        self.components.len() > 1
    }

    /// The file name (and subfolders) for `f`: every component made file-safe, empty folders
    /// dropped, an empty file name replaced by [`EMPTY_NAME`].
    pub fn expand(&self, f: &NameFields) -> Expansion {
        let mut missing: Vec<&'static str> = Vec::new();
        let mut components = Vec::new();
        for parts in &self.components {
            let mut s = String::new();
            for p in parts {
                match p {
                    Part::Lit(l) => s.push_str(l),
                    Part::Var {
                        info,
                        fmt,
                        fallback,
                    } => match f.value(info.name) {
                        Some(v) => s.push_str(&v.format(info.name, fmt.as_ref())),
                        None => {
                            if fallback.is_none() && !missing.contains(&info.name) {
                                missing.push(info.name);
                            }
                            s.push_str(fallback.as_deref().unwrap_or(""));
                        }
                    },
                }
            }
            components.push(safe_component(&s));
        }
        let file = components.pop().unwrap_or_default();
        components.retain(|c| !c.is_empty());
        components.push(if file.is_empty() {
            EMPTY_NAME.into()
        } else {
            file
        });
        Expansion {
            components,
            missing,
        }
    }
}

fn parse_var(inner: &str) -> Result<Part, String> {
    let (head, fallback) = match inner.split_once('|') {
        Some((h, f)) => (h, Some(f.to_string())),
        None => (inner, None),
    };
    let (name, fmt) = match head.split_once(':') {
        Some((n, f)) => (n.trim(), Some(f)),
        None => (head.trim(), None),
    };
    let info = var_info(name).ok_or_else(|| {
        if name.is_empty() {
            "an empty {} (write {{ for a brace)".to_string()
        } else {
            format!("unknown variable {{{name}}}")
        }
    })?;
    let fmt = match fmt {
        None => None,
        Some(f) => Some(parse_fmt(info, f)?),
    };
    Ok(Part::Var {
        info,
        fmt,
        fallback,
    })
}

fn parse_fmt(info: &VarInfo, f: &str) -> Result<Fmt, String> {
    let name = info.name;
    match info.kind {
        Text | Number => match f.trim().parse::<usize>() {
            Ok(w) if (1..=12).contains(&w) => Ok(Fmt::Width(w)),
            _ => Err(format!(
                "{{{name}:{f}}}: the format is a width from 1 to 12, e.g. {{{name}:3}}"
            )),
        },
        Date => {
            use chrono::format::{Item, StrftimeItems};
            let ok = f.contains('%') && StrftimeItems::new(f).all(|i| !matches!(i, Item::Error));
            if ok {
                Ok(Fmt::Strftime(f.to_string()))
            } else {
                Err(format!(
                    "{{{name}:{f}}}: the format is a date pattern, e.g. {{{name}:%Y%m%d}}"
                ))
            }
        }
    }
}

/// A variable's value.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    Text(String),
    Number(u64),
    Date(NaiveDateTime),
}

impl Value {
    fn format(&self, name: &str, fmt: Option<&Fmt>) -> String {
        match (self, fmt) {
            (Value::Number(n), Some(Fmt::Width(w))) => format!("{n:0w$}"),
            (Value::Number(n), _) => n.to_string(),
            (Value::Text(t), Some(Fmt::Width(w))) => pad_leading_number(t, *w),
            (Value::Text(t), _) => t.clone(),
            (Value::Date(d), Some(Fmt::Strftime(f))) => d.format(f).to_string(),
            (Value::Date(d), _) => d
                .format(if name == "time" { "%H%M%S" } else { "%Y-%m-%d" })
                .to_string(),
        }
    }
}

/// "7A" padded to 2 is "07A"; text without a leading number is kept.
fn pad_leading_number(t: &str, w: usize) -> String {
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits >= w {
        return t.to_string();
    }
    format!("{}{t}", "0".repeat(w - digits))
}

/// Counter values a name is made with: the next numbers the counters give.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterValues {
    pub seq: u64,
    /// None without a roll.
    pub roll_seq: Option<u64>,
    pub day_seq: u64,
}

impl Default for CounterValues {
    fn default() -> Self {
        CounterValues {
            seq: 1,
            roll_seq: None,
            day_seq: 1,
        }
    }
}

/// What a file name can be made from. Unknown values are `None` and show as missing.
#[derive(Clone, Debug)]
pub struct NameFields {
    pub name: Option<String>,
    pub frame: Option<String>,
    pub n: Option<u64>,
    pub film: Option<String>,
    pub engine: Option<String>,
    pub dpi: Option<f32>,
    /// Width and height of the file in pixels.
    pub size: Option<(u32, u32)>,
    /// `rotation_code` of the output orientation; empty when upright.
    pub rotation: Option<String>,
    pub catalog: Option<Resolved>,
    pub now: NaiveDateTime,
    pub counters: CounterValues,
}

impl NameFields {
    /// Nothing known but the time.
    pub fn new(now: NaiveDateTime) -> NameFields {
        NameFields {
            name: None,
            frame: None,
            n: None,
            film: None,
            engine: None,
            dpi: None,
            size: None,
            rotation: None,
            catalog: None,
            now,
            counters: CounterValues::default(),
        }
    }

    fn value(&self, var: &str) -> Option<Value> {
        let text = |s: &Option<String>| {
            s.as_ref()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(|s| Value::Text(s.to_string()))
        };
        let c = self.catalog.as_ref();
        let ct = |f: fn(&Resolved) -> &Option<String>| c.and_then(|c| text(f(c)));
        let date = |w: Option<When>| w.and_then(when_to_datetime).map(Value::Date);
        match var {
            "name" => text(&self.name),
            "frame" => text(&self.frame),
            "n" => self.n.map(Value::Number),
            "film" => text(&self.film),
            "engine" => text(&self.engine),
            "dpi" => self
                .dpi
                .filter(|d| *d > 0.0)
                .map(|d| Value::Number(d.round() as u64)),
            "width" => self.size.map(|s| Value::Number(u64::from(s.0))),
            "height" => self.size.map(|s| Value::Number(u64::from(s.1))),
            // Upright is a value (empty), not a missing one.
            "rotation" => Some(Value::Text(self.rotation.clone().unwrap_or_default())),
            "roll" => {
                c.and_then(|c| text(&c.roll_label).or_else(|| text(&Some(c.roll_id.clone()))))
            }
            "roll_id" => c.and_then(|c| text(&Some(c.roll_id.clone()))),
            "camera" => ct(|c| &c.camera),
            "lens" => ct(|c| &c.lens),
            "format" => ct(|c| &c.format),
            "stock" => ct(|c| &c.stock_name),
            "stock_short" => c.and_then(|c| text(&c.stock.as_ref().map(|s| s.short.clone()))),
            "iso" => c.and_then(|c| c.iso_box).map(|v| Value::Number(v.into())),
            "ei" => c.and_then(|c| c.ei).map(|v| Value::Number(v.into())),
            "dev" => c.and_then(|c| text(&c.development.process)),
            "developer" => c.and_then(|c| text(&c.development.developer)),
            "photographer" => ct(|c| &c.photographer),
            "frame_no" => ct(|c| &c.frame_no),
            "caption" => ct(|c| &c.caption),
            "rating" => c.and_then(|c| c.rating).map(|v| Value::Number(v.into())),
            "date" | "time" => Some(Value::Date(self.now)),
            "shot_date" => date(c.and_then(|c| c.date)),
            "developed" => date(c.and_then(|c| c.developed)),
            "seq" => Some(Value::Number(self.counters.seq)),
            "roll_seq" => self.counters.roll_seq.map(Value::Number),
            "day_seq" => Some(Value::Number(self.counters.day_seq)),
            _ => None,
        }
    }
}

impl NameFields {
    /// What a document is named from for an export or save: its name, holder frame, film,
    /// engine, resolution, roll and frame, its developed size (as `spec` exports it), and the
    /// orientation `setting` asks for (`{rotation}`). `now` is the local time of the event.
    pub fn of_document(
        doc: &crate::document::ScanDocument,
        setting: &crate::settings::ImageSetting,
        name: &str,
        spec: &crate::export::ExportSpec,
        now: NaiveDateTime,
    ) -> NameFields {
        use crate::develop;
        let (w, h) = develop::oriented_size(doc.image.width, doc.image.height, setting);
        let size = spec.output_size(w.max(1), h.max(1));
        NameFields {
            name: Some(name.to_string()),
            frame: doc
                .settings
                .metadata
                .as_ref()
                .and_then(|m| m.frame_name.clone()),
            film: Some(film_code(develop::film(setting)).into()),
            engine: Some(engine_code(develop::engine(setting)).into()),
            dpi: Some(doc.dpi as f32).filter(|d| *d > 0.0),
            size: Some((size.0 as u32, size.1 as u32)),
            rotation: Some(rotation_code(Orient::of_setting(setting))),
            catalog: doc
                .catalog()
                .map(|c| c.resolve(Some(&crate::stocks::shared()))),
            ..NameFields::new(now)
        }
    }
}

/// `{film}`: pos, neg, bw, bwpos.
pub fn film_code(f: crate::develop::Film) -> &'static str {
    use crate::develop::Film;
    match f {
        Film::Positive => "pos",
        Film::ColorNegative => "neg",
        Film::BwNegative => "bw",
        Film::BwPositive => "bwpos",
    }
}

/// `{engine}`: classic, flat, print.
pub fn engine_code(e: crate::develop::EngineKind) -> &'static str {
    use crate::develop::EngineKind;
    match e {
        EngineKind::Classic => "classic",
        EngineKind::Flat => "flat",
        EngineKind::Print => "print",
    }
}

/// `{rotation}`, the output orientation: degrees clockwise after "r", "m" when flipped left to
/// right first, empty when upright: "", "r90", "r180", "r270", "m", "r90m".
pub fn rotation_code(o: Orient) -> String {
    let turn = match o.turns % 4 {
        0 => String::new(),
        t => format!("r{}", u32::from(t) * 90),
    };
    format!("{turn}{}", if o.mirror { "m" } else { "" })
}

fn when_to_datetime(w: When) -> Option<NaiveDateTime> {
    let (h, m, s) = w.time.unwrap_or((0, 0, 0));
    NaiveDate::from_ymd_opt(i32::from(w.year), u32::from(w.month), u32::from(w.day))?.and_hms_opt(
        u32::from(h),
        u32::from(m),
        u32::from(s),
    )
}

/// An expanded name: subfolders, then the file name (without extension).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expansion {
    /// Never empty; the last one is the file name.
    pub components: Vec<String>,
    /// Variables that had no value and no fallback, in template order.
    pub missing: Vec<&'static str>,
}

impl Expansion {
    /// A plain name (no subfolders, nothing missing).
    pub fn plain(name: &str) -> Expansion {
        let s = safe_component(name);
        Expansion {
            components: vec![if s.is_empty() { EMPTY_NAME.into() } else { s }],
            missing: Vec::new(),
        }
    }

    /// The file name without extension.
    pub fn stem(&self) -> &str {
        self.components.last().map_or(EMPTY_NAME, String::as_str)
    }

    /// The subfolders, as a relative path (empty for none).
    pub fn folder(&self) -> PathBuf {
        self.components[..self.components.len() - 1]
            .iter()
            .collect()
    }

    /// `folder/stem.ext` with `/` between components, for display.
    pub fn display(&self, ext: &str) -> String {
        let s = self.components.join("/");
        if ext.is_empty() {
            s
        } else {
            format!("{s}.{ext}")
        }
    }
}

/// Parses and expands `template`; a template with errors expands as "{frame} {n}" so a scan
/// is never left without a name.
pub fn expand_or_default(template: &str, f: &NameFields) -> Expansion {
    match Template::parse(template) {
        Ok(t) => t.expand(f),
        Err(_) => Template::parse(FLEXCOLOR_TEMPLATE)
            .expect("built-in template parses")
            .expand(f),
    }
}

/// Windows' reserved device names; a file named so (with any extension) cannot be created.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// One folder or file name, valid on macOS, Windows and Linux: "60x60 / 60x45" becomes
/// "60x60-60x45", 4"x5" becomes 4inx5in, `/ \ : * ? < > |` become `_`, control characters go,
/// leading dots (hidden files) and trailing dots and spaces (Windows) are trimmed, Windows device
/// names (CON, NUL, COM1, ...) get a `_`, and the result is at most [`MAX_COMPONENT_BYTES`].
pub fn safe_component(s: &str) -> String {
    let s = s.replace(" / ", "-").replace('"', "in");
    let s: String = s
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '<' | '>' | '|' => '_',
            c => c,
        })
        .collect();
    let mut s = tidy(&s).to_string();
    if s.len() > MAX_COMPONENT_BYTES {
        let mut end = MAX_COMPONENT_BYTES;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
        s = tidy(&s).to_string();
    }
    let base = s.split('.').next().unwrap_or("");
    if RESERVED
        .iter()
        .any(|r| r.eq_ignore_ascii_case(base.trim_end()))
    {
        s.insert(base.len(), '_');
    }
    s
}

fn tidy(s: &str) -> &str {
    s.trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
}

/// What to do when the file a name gives already exists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    /// Add a number: "name 2", "name 3", ... (FlexColor rebuild's behavior so far).
    #[default]
    Counter,
    /// Write nothing.
    Skip,
    /// Replace the existing file (the editor asks before choosing this).
    Overwrite,
}

impl Conflict {
    pub const ALL: [Conflict; 3] = [Conflict::Counter, Conflict::Skip, Conflict::Overwrite];

    pub fn id(self) -> &'static str {
        match self {
            Conflict::Counter => "counter",
            Conflict::Skip => "skip",
            Conflict::Overwrite => "overwrite",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Conflict::Counter => "Add a number",
            Conflict::Skip => "Skip",
            Conflict::Overwrite => "Replace",
        }
    }

    pub fn from_id(id: &str) -> Option<Conflict> {
        Conflict::ALL.into_iter().find(|c| c.id() == id)
    }
}

/// Where a file will be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A new file (created empty, so concurrent writers cannot take it).
    New(PathBuf),
    /// An existing file to replace.
    Replace(PathBuf),
    /// The file exists and the policy is to skip.
    Skipped(PathBuf),
}

impl Target {
    /// The path to write, or None when skipped.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Target::New(p) | Target::Replace(p) => Some(p),
            Target::Skipped(_) => None,
        }
    }
}

/// Picks the file for `name` with extension `ext` in `dir` (making its subfolders) under
/// `policy`. A file `protected` says must not be replaced (one open in the app) gets a number
/// instead. The file name is shortened to keep the whole path under [`MAX_PATH_BYTES`].
pub fn reserve(
    dir: &Path,
    name: &Expansion,
    ext: &str,
    policy: Conflict,
    protected: &dyn Fn(&Path) -> bool,
) -> std::io::Result<Target> {
    let folder = dir.join(name.folder());
    std::fs::create_dir_all(&folder)?;
    // Room for the folder, a separator, " 999", the dot and the extension.
    let room = MAX_PATH_BYTES.saturating_sub(folder.as_os_str().len() + 1 + 4 + 1 + ext.len());
    let mut stem = name.stem().to_string();
    if stem.len() > room {
        let mut end = room.max(1).min(stem.len());
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        stem.truncate(end.max(1));
        let t = tidy(&stem).to_string();
        stem = if t.is_empty() { EMPTY_NAME.into() } else { t };
    }
    let file = |n: u32| {
        let s = if n == 1 {
            stem.clone()
        } else {
            format!("{stem} {n}")
        };
        if ext.is_empty() {
            folder.join(s)
        } else {
            folder.join(format!("{s}.{ext}"))
        }
    };
    let create = |p: &Path| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)
    };
    let first = file(1);
    match policy {
        Conflict::Skip => match create(&first) {
            Ok(_) => return Ok(Target::New(first)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Ok(Target::Skipped(first));
            }
            Err(e) => return Err(e),
        },
        Conflict::Overwrite if first.exists() && !protected(&first) => {
            return Ok(Target::Replace(first));
        }
        _ => {}
    }
    for n in 1.. {
        let p = file(n);
        match create(&p) {
            Ok(_) => return Ok(Target::New(p)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

// ---------------------------------------------------------------------------------------------
// Counters
// ---------------------------------------------------------------------------------------------

/// The counters' next values, kept in `name-counters.json` in the config folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counters {
    /// Next `{seq}`.
    pub seq: u64,
    /// The day `day_seq` counts in, `YYYY-MM-DD`.
    pub day: String,
    /// Next `{day_seq}` on `day`.
    pub day_seq: u64,
    /// Next `{roll_seq}` per roll id.
    pub rolls: BTreeMap<String, u64>,
}

impl Default for Counters {
    fn default() -> Self {
        Counters {
            seq: 1,
            day: String::new(),
            day_seq: 1,
            rolls: BTreeMap::new(),
        }
    }
}

/// The counters file's name in the config folder.
pub const COUNTERS_FILE: &str = "name-counters.json";

impl Counters {
    /// The values the next name gets, `ahead` files later (to preview a batch).
    pub fn values(&self, roll: Option<&str>, today: NaiveDate, ahead: u64) -> CounterValues {
        let day_seq = if self.day == today.format("%Y-%m-%d").to_string() {
            self.day_seq
        } else {
            1
        };
        CounterValues {
            seq: self.seq + ahead,
            roll_seq: roll.map(|r| self.rolls.get(r).copied().unwrap_or(1) + ahead),
            day_seq: day_seq + ahead,
        }
    }

    /// Counts one file written.
    pub fn advance(&mut self, roll: Option<&str>, today: NaiveDate) {
        let v = self.values(roll, today, 0);
        self.seq = v.seq + 1;
        self.day = today.format("%Y-%m-%d").to_string();
        self.day_seq = v.day_seq + 1;
        if let (Some(r), Some(n)) = (roll, v.roll_seq) {
            self.rolls.insert(r.to_string(), n + 1);
        }
    }

    pub fn load(path: &Path) -> Counters {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, path)
    }

    /// Reads the counters, lets `f` use and change them, and writes them back, holding a lock
    /// on a `.lock` file beside them so the app and `flexctl` never hand out the same number.
    pub fn update<R>(path: &Path, f: impl FnOnce(&mut Counters) -> R) -> std::io::Result<R> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))?;
        lock.lock()?;
        let mut c = Counters::load(path);
        let before = c.clone();
        let r = f(&mut c);
        if c != before {
            c.save(path)?;
        }
        lock.unlock()?;
        Ok(r)
    }
}

/// Where and how a named file is reserved (see [`reserve_named`]).
pub struct Place<'a> {
    pub dir: &'a Path,
    pub ext: &'a str,
    pub policy: Conflict,
    /// Files that must not be replaced (see [`reserve`]).
    pub protected: &'a dyn Fn(&Path) -> bool,
}

/// The roll the counters count `f` under.
fn roll_of(f: &NameFields) -> Option<&str> {
    f.catalog.as_ref().map(|c| c.roll_id.as_str())
}

/// Expands `template` for `f` with the counters' next values and reserves the file under
/// `place`, all under the counters' lock. The counters advance only when a file was taken
/// ([`Target::New`] or [`Target::Replace`]) and the template uses them: a skipped file, or an
/// error, leaves them alone. `plain` is a ready-made name used in place of the expansion (the
/// counters still advance for it). Returns the target and the expansion.
pub fn reserve_named(
    counters: &Path,
    template: &Template,
    mut f: NameFields,
    plain: Option<&str>,
    place: &Place,
) -> std::io::Result<(Target, Expansion)> {
    Counters::update(counters, |c| {
        let roll = roll_of(&f).map(str::to_string);
        let today = f.now.date();
        f.counters = c.values(roll.as_deref(), today, 0);
        let name = match plain {
            Some(p) => Expansion::plain(p),
            None => template.expand(&f),
        };
        let target = reserve(place.dir, &name, place.ext, place.policy, place.protected)?;
        if matches!(target, Target::New(_) | Target::Replace(_)) && template.uses_counters() {
            c.advance(roll.as_deref(), today);
        }
        Ok((target, name))
    })?
}

/// The name [`reserve_named`] would give next, without reserving or advancing anything.
pub fn peek_name(counters: &Path, template: &Template, mut f: NameFields) -> Expansion {
    f.counters = Counters::load(counters).values(roll_of(&f), f.now.date(), 0);
    template.expand(&f)
}

// ---------------------------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------------------------

/// FlexColor's way: holder frame and crop number.
pub const FLEXCOLOR_TEMPLATE: &str = "{frame} {n}";

/// A named template and what to do when its file exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamePreset {
    pub name: String,
    pub template: String,
    #[serde(default)]
    pub conflict: Conflict,
}

impl NamePreset {
    pub fn new(name: &str, template: &str) -> NamePreset {
        NamePreset {
            name: name.into(),
            template: template.into(),
            conflict: Conflict::Counter,
        }
    }
}

/// The presets that ship with Flexdrum. They cannot be changed; duplicate one to edit it.
pub fn built_in() -> Vec<NamePreset> {
    [
        ("FlexColor style", FLEXCOLOR_TEMPLATE),
        ("Document name", "{name}"),
        ("Roll and frame", "{roll|No roll}_{frame_no:2}"),
        ("Roll folders", "{roll|No roll}/{roll|No roll}_{frame_no:2}"),
        ("Date and sequence", "{date:%Y%m%d}-{seq:4}"),
    ]
    .into_iter()
    .map(|(n, t)| NamePreset::new(n, t))
    .collect()
}

/// The name of the preset made from the template of settings files older than presets.
pub const MIGRATED: &str = "Default";

/// The user's presets and which ones scans and exports use, stored in the app's settings file
/// under `name_presets`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NamePresets {
    /// 0 for a settings file written before presets existed (see [`NamePresets::migrate`]).
    pub version: u32,
    /// The user's presets (built-ins are not stored).
    pub user: Vec<NamePreset>,
    /// The preset batch scans are saved with.
    pub scans: String,
    /// The preset exports and Save As are named with.
    pub exports: String,
}

impl Default for NamePresets {
    fn default() -> Self {
        NamePresets::from_template(FLEXCOLOR_TEMPLATE)
    }
}

impl NamePresets {
    pub const VERSION: u32 = 1;

    /// What a settings file without presets holds (to be migrated).
    pub fn unmigrated() -> NamePresets {
        NamePresets {
            version: 0,
            user: Vec::new(),
            scans: String::new(),
            exports: String::new(),
        }
    }

    /// Presets for a settings file that had a single template: it becomes the user preset
    /// "Default" that scans use. A `/` in it was never a folder, so it stays a character.
    pub fn from_template(template: &str) -> NamePresets {
        NamePresets {
            version: Self::VERSION,
            user: vec![NamePreset::new(MIGRATED, &template.replace('/', "_"))],
            scans: MIGRATED.into(),
            exports: "Document name".into(),
        }
    }

    /// Fills in presets for a file written before presets existed, from its `name_template`.
    pub fn migrate(&mut self, old_template: &str) {
        if self.version == 0 {
            *self = NamePresets::from_template(old_template);
        }
    }

    /// Built-ins first, then the user's.
    pub fn all(&self) -> Vec<NamePreset> {
        let mut v = built_in();
        v.extend(self.user.iter().cloned());
        v
    }

    pub fn is_built_in(name: &str) -> bool {
        built_in().iter().any(|p| p.name == name)
    }

    /// A preset by name, in any letter case.
    pub fn get(&self, name: &str) -> Option<NamePreset> {
        self.all()
            .into_iter()
            .find(|p| p.name.eq_ignore_ascii_case(name.trim()))
    }

    fn or_first(&self, name: &str) -> NamePreset {
        self.get(name)
            .unwrap_or_else(|| built_in().into_iter().next().unwrap())
    }

    /// The preset batch scans use (FlexColor style if it was deleted).
    pub fn scan_preset(&self) -> NamePreset {
        self.or_first(&self.scans)
    }

    /// The preset exports and saves use.
    pub fn export_preset(&self) -> NamePreset {
        self.or_first(&self.exports)
    }

    /// `base`, or `base 2`, `base 3`, ... whichever no preset has.
    pub fn unique_name(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "Preset" } else { base };
        (1..)
            .map(|n| {
                if n == 1 {
                    base.to_string()
                } else {
                    format!("{base} {n}")
                }
            })
            .find(|n| self.get(n).is_none())
            .unwrap()
    }

    /// Adds a user preset and returns its name.
    pub fn create(&mut self, base: &str, template: &str) -> String {
        let name = self.unique_name(base);
        self.user.push(NamePreset::new(&name, template));
        name
    }

    /// Copies a preset (built-in or not) as "<name> copy" and returns the copy's name.
    pub fn duplicate(&mut self, name: &str) -> Option<String> {
        let mut p = self.get(name)?;
        p.name = self.unique_name(&format!("{} copy", p.name));
        let n = p.name.clone();
        self.user.push(p);
        Some(n)
    }

    fn user_mut(&mut self, name: &str) -> Option<&mut NamePreset> {
        self.user.iter_mut().find(|p| p.name == name)
    }

    /// Renames a user preset, keeping the scans' and exports' choice on it.
    pub fn rename(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("A preset needs a name.".into());
        }
        if Self::is_built_in(old) {
            return Err("Built-in presets cannot be renamed; duplicate one first.".into());
        }
        if !new.eq_ignore_ascii_case(old) && self.get(new).is_some() {
            return Err(format!("There is already a preset named \"{new}\"."));
        }
        let p = self.user_mut(old).ok_or("No such preset.")?;
        p.name = new.to_string();
        for slot in [&mut self.scans, &mut self.exports] {
            if slot == old {
                *slot = new.to_string();
            }
        }
        Ok(())
    }

    /// Deletes a user preset; scans or exports that used it go back to FlexColor style and
    /// Document name.
    pub fn delete(&mut self, name: &str) -> bool {
        let before = self.user.len();
        self.user.retain(|p| p.name != name);
        if self.scans == name {
            self.scans = "FlexColor style".into();
        }
        if self.exports == name {
            self.exports = "Document name".into();
        }
        self.user.len() != before
    }

    /// Changes a user preset's template; false for a built-in or unknown one.
    pub fn set_template(&mut self, name: &str, template: &str) -> bool {
        self.user_mut(name)
            .map(|p| p.template = template.to_string())
            .is_some()
    }

    pub fn set_conflict(&mut self, name: &str, c: Conflict) -> bool {
        self.user_mut(name).map(|p| p.conflict = c).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Catalog, Roll};
    use crate::develop::{EngineKind, Film};
    use crate::stocks::StockDb;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    fn fields() -> NameFields {
        NameFields {
            name: Some("Tram stop".into()),
            frame: Some("60x60 / 60x45".into()),
            n: Some(3),
            film: Some("neg".into()),
            engine: Some("print".into()),
            dpi: Some(3200.4),
            size: Some((4000, 3000)),
            rotation: Some(String::new()),
            ..NameFields::new(at("2026-12-05 14:25:01"))
        }
    }

    #[test]
    fn a_document_is_named_at_the_time_it_is_given() {
        let mut doc = crate::document::ScanDocument::new(
            crate::image::Image::new(4, 4),
            1600.0,
            crate::workflow::default_setting(crate::develop::Film::Positive),
            Default::default(),
            crate::document::SourceInfo::scanner_848(1600.0, 3, 2.0, "SIM"),
        );
        doc.source.created = Default::default();
        let f = NameFields::of_document(
            &doc,
            &doc.current(),
            "a",
            &Default::default(),
            at("2026-12-05 14:25:01"),
        );
        let t = Template::parse("{name}_{date}").unwrap();
        assert_eq!(t.expand(&f).stem(), "a_2026-12-05");
    }

    fn rolled() -> NameFields {
        let mut roll = Roll::new("2026-041");
        roll.camera = Some("Nikon F3".into());
        roll.lens = Some("50/1.4".into());
        roll.format = Some("135".into());
        roll.stock = Some("portra 400".into());
        roll.ei = Some(800);
        roll.photographer = Some("A. Adams".into());
        roll.shot_from = Some("2026-04-12".into());
        roll.developed = Some("2026-04-20".into());
        roll.development.developer = Some("Xtol".into());
        let mut c = Catalog::new(roll, Some("7A".into()));
        c.frame.caption = Some("Tram 28".into());
        c.frame.rating = Some(4);
        c.frame.date = Some("2026-04-13 10:15".into());
        let db = StockDb::built_in();
        NameFields {
            catalog: Some(c.resolve(Some(&db))),
            counters: CounterValues {
                seq: 42,
                roll_seq: Some(7),
                day_seq: 2,
            },
            ..fields()
        }
    }

    fn x(t: &str, f: &NameFields) -> String {
        Template::parse(t).unwrap().expand(f).display("")
    }

    #[test]
    fn old_templates_expand_as_before() {
        let f = fields();
        assert_eq!(x("{frame} {n}", &f), "60x60-60x45 3");
        assert_eq!(x("roll-{film}-{dpi}-{n}", &f), "roll-neg-3200-3");
        assert_eq!(x("a:{n}", &f), "a_3");
        assert_eq!(x("  ", &f), "scan");
        assert_eq!(x("{n}-{rotation}", &f), "3-");
        let r = NameFields {
            rotation: Some("r90m".into()),
            ..fields()
        };
        assert_eq!(x("{n}{rotation}", &r), "3r90m");
        assert_eq!(x("{date}", &f), "2026-12-05");
        assert_eq!(x("{time}", &f), "142501");
    }

    #[test]
    fn every_variable_has_a_value_and_appears_in_the_list() {
        let f = rolled();
        let expect = [
            ("frame", "60x60-60x45"),
            ("n", "3"),
            ("name", "Tram stop"),
            ("film", "neg"),
            ("engine", "print"),
            ("dpi", "3200"),
            ("width", "4000"),
            ("height", "3000"),
            ("rotation", ""),
            ("roll", "2026-041"),
            ("camera", "Nikon F3"),
            ("lens", "50_1.4"),
            ("format", "135"),
            ("stock", "Kodak Portra 400"),
            ("stock_short", "P400"),
            ("iso", "400"),
            ("ei", "800"),
            ("dev", "C-41"),
            ("developer", "Xtol"),
            ("photographer", "A. Adams"),
            ("frame_no", "7A"),
            ("caption", "Tram 28"),
            ("rating", "4"),
            ("date", "2026-12-05"),
            ("time", "142501"),
            ("shot_date", "2026-04-13"),
            ("developed", "2026-04-20"),
            ("seq", "42"),
            ("roll_seq", "7"),
            ("day_seq", "2"),
        ];
        for (v, want) in expect {
            assert_eq!(x(&format!("a{{{v}}}"), &f), format!("a{want}"), "{{{v}}}");
        }
        let roll_id = f.catalog.as_ref().unwrap().roll_id.clone();
        assert_eq!(x("{roll_id}", &f), roll_id);
        // The table and the test agree.
        assert_eq!(VARS.len(), expect.len() + 1);
        for v in VARS {
            assert!(
                v.name == "roll_id" || expect.iter().any(|(n, _)| *n == v.name),
                "{} untested",
                v.name
            );
        }
    }

    #[test]
    fn formats_pad_and_dates_take_strftime() {
        let f = rolled();
        assert_eq!(x("{seq:4}", &f), "0042");
        assert_eq!(x("{seq:1}", &f), "42");
        assert_eq!(x("{roll_seq:3}-{day_seq:2}", &f), "007-02");
        assert_eq!(x("{frame_no:3}", &f), "007A");
        assert_eq!(x("{n:2}", &f), "03");
        assert_eq!(x("{date:%Y%m%d}", &f), "20261205");
        assert_eq!(x("{time:%H-%M}", &f), "14-25");
        assert_eq!(x("{shot_date:%y%m%d %H%M}", &f), "260413 1015");
        // Frame text without a number stays as is.
        let mut g = rolled();
        g.catalog.as_mut().unwrap().frame_no = Some("00".into());
        assert_eq!(x("{frame_no:1}", &g), "00");
        g.catalog.as_mut().unwrap().frame_no = Some("X".into());
        assert_eq!(x("{frame_no:3}", &g), "X");
    }

    #[test]
    fn braces_escape_and_errors_are_reported_with_positions() {
        let f = fields();
        assert_eq!(x("{{{n}}}", &f), "{3}");
        let e = Template::parse("a{bogus}b{n:x}{date:Y}}").unwrap_err();
        assert_eq!(e.len(), 4, "{e:?}");
        assert_eq!(e[0].pos, 1);
        assert!(e[0].msg.contains("unknown variable {bogus}"));
        assert!(e[1].msg.contains("width"));
        assert!(e[2].msg.contains("date pattern"));
        assert!(e[3].msg.contains("lone }"));
        assert!(
            Template::parse("{n").unwrap_err()[0]
                .msg
                .contains("without }")
        );
        assert!(Template::parse("{}").unwrap_err()[0].msg.contains("empty"));
        assert!(Template::parse("{n:0}").is_err());
        assert!(Template::parse("{n:13}").is_err());
        // A broken template still names the scan, FlexColor's way.
        assert_eq!(
            expand_or_default("{oops", &f).display("fff"),
            "60x60-60x45 3.fff"
        );
    }

    #[test]
    fn missing_values_take_fallbacks_and_are_reported() {
        let f = fields();
        let t = Template::parse("{roll}_{frame_no:2}_{stock|unknown}_{caption|}").unwrap();
        let e = t.expand(&f);
        assert_eq!(e.stem(), "__unknown_");
        assert_eq!(e.missing, vec!["roll", "frame_no"]);
        assert_eq!(x("{stock|no film}", &f), "no film");
        // An empty name becomes "scan"; a missing counter's roll too.
        assert_eq!(x("{caption}", &f), "scan");
        assert_eq!(
            Template::parse("{roll_seq}").unwrap().expand(&f).missing,
            vec!["roll_seq"]
        );
        // The built-in roll preset without a roll.
        let rf = &built_in()[2].template;
        assert_eq!(x(rf, &f), "No roll_");
        assert_eq!(x(rf, &rolled()), "2026-041_07A");
    }

    #[test]
    fn slashes_make_subfolders_and_values_never_do() {
        let f = rolled();
        let e = Template::parse("{roll}/{camera}/{roll}-{frame_no:2}")
            .unwrap()
            .expand(&f);
        assert_eq!(e.components, vec!["2026-041", "Nikon F3", "2026-041-07A"]);
        assert_eq!(e.folder(), PathBuf::from("2026-041").join("Nikon F3"));
        assert!(Template::parse("{roll}/{n}").unwrap().has_folders());
        // A value with a slash stays in one name; empty folders and ".." vanish.
        assert_eq!(x("{lens}", &f), "50_1.4");
        assert_eq!(x("{caption}/../x", &fields()), "x");
        assert_eq!(x("/{n}//a/", &fields()), "3/a/scan");
    }

    #[test]
    fn names_are_valid_on_every_platform() {
        assert_eq!(safe_component("a*b?c<d>e|f\\g:h"), "a_b_c_d_e_f_g_h");
        assert_eq!(safe_component("4\"x5\""), "4inx5in");
        assert_eq!(safe_component("tab\there\n"), "tabhere");
        assert_eq!(safe_component("..hidden"), "hidden");
        assert_eq!(safe_component("end. . "), "end");
        assert_eq!(safe_component("CON"), "CON_");
        assert_eq!(safe_component("nul.txt"), "nul_.txt");
        assert_eq!(safe_component("com1"), "com1_");
        assert_eq!(safe_component("Lpt9 .x"), "Lpt9 _.x");
        assert_eq!(safe_component("CONSOLE"), "CONSOLE");
        let long = "é".repeat(150);
        let s = safe_component(&long);
        assert!(s.len() <= MAX_COMPONENT_BYTES && s.len() >= MAX_COMPONENT_BYTES - 1);
        assert!(s.chars().all(|c| c == 'é'));
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flexdrum-naming-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn conflicts_add_a_number_skip_or_replace() {
        let dir = temp("conflict");
        let e = Expansion::plain("a");
        let none = |_: &Path| false;
        let t1 = reserve(&dir, &e, "fff", Conflict::Counter, &none).unwrap();
        assert_eq!(t1, Target::New(dir.join("a.fff")));
        let t2 = reserve(&dir, &e, "fff", Conflict::Counter, &none).unwrap();
        assert_eq!(t2, Target::New(dir.join("a 2.fff")));
        let t3 = reserve(&dir, &e, "fff", Conflict::Skip, &none).unwrap();
        assert_eq!(t3, Target::Skipped(dir.join("a.fff")));
        assert_eq!(t3.path(), None);
        let t4 = reserve(&dir, &Expansion::plain("b"), "fff", Conflict::Skip, &none).unwrap();
        assert_eq!(t4, Target::New(dir.join("b.fff")));
        let t5 = reserve(&dir, &e, "fff", Conflict::Overwrite, &none).unwrap();
        assert_eq!(t5, Target::Replace(dir.join("a.fff")));
        // A file open in the app is never replaced.
        let open = |p: &Path| p.ends_with("a.fff");
        let t6 = reserve(&dir, &e, "fff", Conflict::Overwrite, &open).unwrap();
        assert_eq!(t6, Target::New(dir.join("a 3.fff")));
        // Subfolders are made.
        let sub = Template::parse("r/{n}").unwrap().expand(&fields());
        let t7 = reserve(&dir, &sub, "tif", Conflict::Counter, &none).unwrap();
        assert_eq!(t7, Target::New(dir.join("r").join("3.tif")));
        assert!(dir.join("r").join("3.tif").is_file());
        // Over-long paths are cut to fit.
        let big = Expansion::plain(&"x".repeat(MAX_COMPONENT_BYTES));
        let deep = dir.join(
            "d".repeat(
                MAX_PATH_BYTES
                    .saturating_sub(dir.as_os_str().len() + 60)
                    .min(200),
            ),
        );
        if let Ok(Target::New(p)) = reserve(&deep, &big, "tif", Conflict::Counter, &none) {
            assert!(p.as_os_str().len() + 4 <= MAX_PATH_BYTES, "{}", p.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn counters_count_per_roll_and_day_and_persist_under_a_lock() {
        let dir = temp("counters");
        let path = dir.join(COUNTERS_FILE);
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        let d2 = d1.succ_opt().unwrap();
        let v = Counters::update(&path, |c| {
            let v = c.values(Some("R1"), d1, 0);
            c.advance(Some("R1"), d1);
            v
        })
        .unwrap();
        assert_eq!(
            v,
            CounterValues {
                seq: 1,
                roll_seq: Some(1),
                day_seq: 1
            }
        );
        let c = Counters::load(&path);
        assert_eq!(c.values(Some("R1"), d1, 0).roll_seq, Some(2));
        assert_eq!(c.values(Some("R2"), d1, 0).roll_seq, Some(1));
        assert_eq!(c.values(None, d1, 2).seq, 4);
        // A new day starts day_seq over; seq runs on.
        let v = c.values(None, d2, 0);
        assert_eq!((v.seq, v.day_seq, v.roll_seq), (2, 1, None));
        // Many writers, one number each.
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let p = path.clone();
                std::thread::spawn(move || {
                    Counters::update(&p, |c| {
                        let v = c.values(None, d1, 0).seq;
                        c.advance(None, d1);
                        v
                    })
                    .unwrap()
                })
            })
            .collect();
        let mut got: Vec<u64> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        got.sort();
        assert_eq!(got, (2..10).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reserve_named_advances_counters_only_when_a_file_is_taken() {
        let dir = temp("reserve-named");
        let counters = dir.join(COUNTERS_FILE);
        let t = Template::parse("{seq:3}").unwrap();
        let none = |_: &Path| false;
        let go = |policy| {
            let place = Place {
                dir: &dir,
                ext: "tif",
                policy,
                protected: &none,
            };
            reserve_named(&counters, &t, fields(), None, &place).unwrap()
        };
        let peek = || peek_name(&counters, &t, fields()).stem().to_string();
        assert_eq!(peek(), "001");
        // New file: 001 taken, counter moves on, and peeking changed nothing.
        let (target, e) = go(Conflict::Counter);
        assert_eq!(target.path().unwrap(), dir.join("001.tif"));
        assert_eq!(e.stem(), "001");
        assert_eq!(peek(), "002");
        // Skipped (a file named 002 exists): no file taken, counter stays.
        std::fs::write(dir.join("002.tif"), b"x").unwrap();
        let (target, _) = go(Conflict::Skip);
        assert!(matches!(target, Target::Skipped(_)));
        assert_eq!(peek(), "002");
        // Replace takes the file, so the counter advances.
        let (target, _) = go(Conflict::Overwrite);
        assert!(matches!(target, Target::Replace(_)));
        assert_eq!(peek(), "003");
        // A template without counters never writes them.
        let plain = Template::parse("{name}").unwrap();
        let place = Place {
            dir: &dir,
            ext: "tif",
            policy: Conflict::Counter,
            protected: &none,
        };
        reserve_named(&counters, &plain, fields(), None, &place).unwrap();
        assert_eq!(peek(), "003");
        // A ready-made name replaces the expansion; the counters still advance.
        let (target, _) = reserve_named(&counters, &t, fields(), Some("planned"), &place).unwrap();
        assert_eq!(target.path().unwrap(), dir.join("planned.tif"));
        assert_eq!(peek(), "004");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_migrate_and_can_be_created_renamed_duplicated_and_deleted() {
        let mut p = NamePresets::default();
        let a = p.create("Mine", "{roll}-{seq:3}");
        assert_eq!(a, "Mine");
        assert_eq!(p.create("mine", "x"), "mine 2");
        assert_eq!(
            p.duplicate("Roll folders").as_deref(),
            Some("Roll folders copy")
        );
        assert!(p.get("roll folders COPY").is_some());
        assert!(p.rename("Roll folders", "x").is_err());
        assert!(p.rename("Mine", "Default").is_err());
        assert!(p.rename("Mine", " ").is_err());
        p.scans = "Mine".into();
        p.exports = "Mine".into();
        p.rename("Mine", "Ours").unwrap();
        assert_eq!((p.scans.as_str(), p.exports.as_str()), ("Ours", "Ours"));
        assert!(p.set_template("Ours", "{n}"));
        assert!(p.set_conflict("Ours", Conflict::Skip));
        assert!(!p.set_template("FlexColor style", "{n}"));
        assert_eq!(p.scan_preset().conflict, Conflict::Skip);
        assert!(p.delete("Ours"));
        assert!(!p.delete("FlexColor style"));
        assert_eq!(p.scan_preset().name, "FlexColor style");
        assert_eq!(p.export_preset().name, "Document name");
        // Every built-in parses.
        for b in built_in() {
            Template::parse(&b.template).unwrap();
        }
    }

    #[test]
    fn rotation_codes() {
        assert_eq!(rotation_code(Orient::IDENTITY), "");
        let r1 = Orient::IDENTITY.rotated(1);
        assert_eq!(rotation_code(r1), "r90");
        assert_eq!(rotation_code(r1.rotated(1)), "r180");
        assert_eq!(rotation_code(r1.rotated(2)), "r270");
        assert_eq!(rotation_code(Orient::IDENTITY.flipped()), "m");
        assert_eq!(
            rotation_code(Orient {
                turns: 1,
                mirror: true
            }),
            "r90m"
        );
        assert_eq!(rotation_code(Orient::IDENTITY.rotated(-1)), "r270");
        assert_eq!(film_code(Film::BwPositive), "bwpos");
        assert_eq!(engine_code(EngineKind::Print), "print");
    }
}
