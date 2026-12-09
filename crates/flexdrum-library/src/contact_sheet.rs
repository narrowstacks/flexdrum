//! Contact sheets of library scans (docs/roadmap/contact-sheet-export.md): each scan developed
//! with its current library setting at the sheet's size, under its roll's details. The layout
//! and the PDF and JPEG writers are `flexdrum_imaging::contact_sheet`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use flexdrum_imaging::catalog::Roll;
use flexdrum_imaging::contact_sheet::{
    self, SheetFormat, SheetFrame, SheetHeader, SheetOptions, render_developed, render_frame,
};
use flexdrum_imaging::develop::Film;
use flexdrum_imaging::icc::{ColorOptions, InputProfile};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::workflow;

use crate::{Library, Result, ScanRow};

/// What [`Library::export_contact_sheet`] did.
#[derive(Debug, Default)]
pub struct SheetReport {
    /// The files written (several JPEG pages are numbered).
    pub files: Vec<PathBuf>,
    pub frames: usize,
    /// Frames drawn from the library thumbnail because the file was missing or unreadable.
    pub from_thumbnails: Vec<String>,
    /// Frames left out (no file and no thumbnail), with why.
    pub skipped: Vec<(String, String)>,
}

/// How a frame came out.
enum Got {
    Frame(SheetFrame),
    Thumb(SheetFrame),
    Skipped(String),
}

/// Scans developed at once: each holds its file's full pixels while it develops.
const WORKERS: usize = 3;

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

impl Library {
    /// The header of a sheet of `rows`: their roll's details when they are all on one roll,
    /// else a summary of the selection.
    pub fn sheet_header(&self, rows: &[ScanRow]) -> Result<SheetHeader> {
        if let Some(id) = one_roll(rows) {
            let roll = match self.roll(id)? {
                Some(r) => r.roll,
                None => Roll {
                    id: id.to_string(),
                    ..Default::default()
                },
            };
            return Ok(SheetHeader::for_roll(&roll, rows.len(), &today()));
        }
        let mut rolls: Vec<String> = Vec::new();
        let mut stocks: Vec<String> = Vec::new();
        for r in rows {
            if let Some(l) = r.roll_label.clone().or_else(|| r.roll_id.clone())
                && !rolls.contains(&l)
            {
                rolls.push(l);
            }
            if let Some(s) = r.stock.clone().filter(|s| !s.is_empty())
                && !stocks.contains(&s)
            {
                stocks.push(s);
            }
        }
        let n = rows.len();
        let mut lines = vec![match rolls.len() {
            0 => format!("{n} scan{}", if n == 1 { "" } else { "s" }),
            k => format!(
                "{n} scan{} from {k} roll{}: {}",
                if n == 1 { "" } else { "s" },
                if k == 1 { "" } else { "s" },
                rolls.join(", ")
            ),
        }];
        if !stocks.is_empty() {
            lines.push(stocks.join(", "));
        }
        Ok(SheetHeader {
            title: "Contact sheet".into(),
            lines,
            footer: format!("Flexdrum contact sheet  \u{b7}  {}", today()),
        })
    }

    /// One frame: the scan file developed with the library's current setting, or the library
    /// thumbnail when the file cannot be read.
    fn sheet_frame(
        &self,
        row: &ScanRow,
        label: String,
        color: &ColorOptions,
        box_px: (usize, usize),
    ) -> Got {
        let frame = |image: Image| SheetFrame {
            image,
            label: label.clone(),
            caption: row.caption.clone(),
            rating: row.rating.filter(|r| *r > 0),
        };
        let setting = self.current_setting(row.id).ok().flatten();
        let why = if row.missing {
            "the file is missing".to_string()
        } else {
            match workflow::open_scan_file(&row.path) {
                Ok(doc) => {
                    let s = setting.clone().unwrap_or_else(|| doc.current());
                    let frame_px = doc.image.load();
                    match frame_px.and_then(|px| {
                        render_frame(&px, &s, doc.dark_std_dev(), doc.dpi, color, box_px)
                    }) {
                        Ok(img) => return Got::Frame(frame(img)),
                        Err(e) => e.to_string(),
                    }
                }
                Err(e) => e.to_string(),
            }
        };
        let Some(t) = self.thumbnail(row.id).ok().flatten() else {
            return Got::Skipped(why);
        };
        log::warn!("{}: {why}; using the library thumbnail", row.path.display());
        let film = match row.film.as_str() {
            "Positive" => Film::Positive,
            "BwNegative" => Film::BwNegative,
            "BwPositive" => Film::BwPositive,
            _ => Film::ColorNegative,
        };
        let s = setting.unwrap_or_else(|| workflow::default_setting(film));
        let img = Image {
            width: t.width,
            height: t.height,
            data: t.rgb.iter().map(|&v| u16::from(v) << 6).collect(),
        };
        match render_developed(img, &s, color, box_px) {
            Ok(img) => Got::Thumb(frame(img)),
            Err(e) => Got::Skipped(e.to_string()),
        }
    }

    /// Writes a contact sheet of `rows`, in their order, to `path`. `input` is the scanner
    /// profile for the classic engine's color (None: the default). `progress(done, total)` is
    /// called as frames are developed.
    pub fn export_contact_sheet(
        &self,
        rows: &[ScanRow],
        path: &Path,
        format: SheetFormat,
        opts: &SheetOptions,
        input: Option<Arc<InputProfile>>,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<SheetReport> {
        let header = self.sheet_header(rows)?;
        let box_px = opts.image_box_px()?;
        let color = opts.color(input);
        let single = one_roll(rows).is_some();
        let labels: Vec<String> = rows
            .iter()
            .map(|r| match (&r.frame_no, single) {
                (Some(f), true) => match &r.copy_name {
                    Some(c) => format!("{f} ({c})"),
                    None => f.clone(),
                },
                _ => r.title(),
            })
            .collect();

        let total = rows.len();
        let next = AtomicUsize::new(0);
        let (tx, rx) = mpsc::channel::<(usize, Got)>();
        let mut got: Vec<Option<Got>> = (0..total).map(|_| None).collect();
        std::thread::scope(|s| {
            for _ in 0..WORKERS.min(total) {
                let tx = tx.clone();
                let (next, labels, color) = (&next, &labels, &color);
                s.spawn(move || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= total {
                            break;
                        }
                        let g = self.sheet_frame(&rows[i], labels[i].clone(), color, box_px);
                        if tx.send((i, g)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);
            let mut done = 0;
            progress(0, total);
            for (i, g) in rx {
                got[i] = Some(g);
                done += 1;
                progress(done, total);
            }
        });

        let mut report = SheetReport::default();
        let mut frames = Vec::with_capacity(total);
        for (row, g) in rows.iter().zip(got) {
            match g {
                Some(Got::Frame(f)) => frames.push(f),
                Some(Got::Thumb(f)) => {
                    report.from_thumbnails.push(row.title());
                    frames.push(f);
                }
                Some(Got::Skipped(why)) => report.skipped.push((row.title(), why)),
                None => report.skipped.push((row.title(), "not developed".into())),
            }
        }
        report.frames = frames.len();
        report.files = contact_sheet::write_sheet(path, format, opts, &header, &frames)?;
        Ok(report)
    }
}

/// The roll every row is on, if they share one.
fn one_roll(rows: &[ScanRow]) -> Option<&str> {
    let first = rows.first()?.roll_id.as_deref()?;
    rows.iter()
        .all(|r| r.roll_id.as_deref() == Some(first))
        .then_some(first)
}
