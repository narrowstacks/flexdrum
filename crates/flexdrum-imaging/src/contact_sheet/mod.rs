//! Contact sheets (docs/roadmap/contact-sheet-export.md): the frames of a roll (or any selection)
//! in a grid with their frame numbers and the roll's details, as a print-ready PDF or as JPEG
//! pages.
//!
//! The layout is worked out in PDF points (1/72 in) from the page's top-left corner as a list of
//! marks per page (frames, text, rules). The PDF writer and the JPEG renderer draw the same
//! marks, so both outputs match. Frames are developed by the caller with [`render_frame`] to fit
//! [`SheetOptions::image_box_px`], converted to the sheet's output space, whose profile both
//! outputs embed.

mod font;
mod pdf;
mod raster;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::catalog::Roll;
use crate::crop::ScanSize;
use crate::cube_look;
use crate::develop;
use crate::export;
use crate::helpers::to8_full_scale;
use crate::icc::{self, ColorOptions, GrayOutput, InputProfile, OutputSpace};
use crate::image::Image;
use crate::settings::ImageSetting;
use crate::{Error, Result};

/// Page size of a sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Paper {
    #[default]
    A4,
    Letter,
    A3,
    /// The page is as large as the grid: every frame on one page.
    Fit,
}

impl Paper {
    pub const ALL: [Paper; 4] = [Paper::A4, Paper::Letter, Paper::A3, Paper::Fit];

    pub fn label(self) -> &'static str {
        match self {
            Paper::A4 => "A4",
            Paper::Letter => "US Letter",
            Paper::A3 => "A3",
            Paper::Fit => "Fit to frames",
        }
    }

    /// Portrait size in points, `None` for [`Paper::Fit`].
    pub fn size(self) -> Option<(f32, f32)> {
        const MM: f32 = 72.0 / 25.4;
        match self {
            Paper::A4 => Some((210.0 * MM, 297.0 * MM)),
            Paper::Letter => Some((612.0, 792.0)),
            Paper::A3 => Some((297.0 * MM, 420.0 * MM)),
            Paper::Fit => None,
        }
    }
}

/// How frames are arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Layout {
    /// 35 mm: six strips of six 3:2 frames, like a darkroom proof.
    #[default]
    Strip35,
    /// 120: four columns of three rows of square frames.
    Medium120,
    /// `columns` across; `rows` down, or as many 3:2 rows as fit.
    Custom { columns: u32, rows: Option<u32> },
}

impl Layout {
    pub fn label(self) -> String {
        match self {
            Layout::Strip35 => "35 mm (6 x 6)".into(),
            Layout::Medium120 => "120 (4 x 3)".into(),
            Layout::Custom {
                columns,
                rows: Some(r),
            } => format!("{columns} x {r}"),
            Layout::Custom {
                columns,
                rows: None,
            } => format!("{columns} columns"),
        }
    }

    /// Columns, rows (None: as many as fit) and the image box's width over height (None: as
    /// the page gives).
    fn grid(self) -> (u32, Option<u32>, Option<f32>) {
        match self {
            Layout::Strip35 => (6, Some(6), Some(1.5)),
            Layout::Medium120 => (4, Some(3), Some(1.0)),
            Layout::Custom {
                columns,
                rows: Some(r),
            } => (columns, Some(r), None),
            Layout::Custom {
                columns,
                rows: None,
            } => (columns, None, Some(1.5)),
        }
    }

    /// Image box width in points on a [`Paper::Fit`] page.
    fn fit_width(self) -> f32 {
        match self {
            Layout::Strip35 => 100.0,
            Layout::Medium120 => 144.0,
            Layout::Custom { .. } => 120.0,
        }
    }
}

/// What a sheet looks like.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetOptions {
    pub paper: Paper,
    pub landscape: bool,
    pub layout: Layout,
    /// Pixels per inch of the frames (and of JPEG pages).
    pub ppi: f32,
    /// The color space of frames and pages. `Unconverted` is not a single space on a sheet of
    /// mixed engines, so it means sRGB.
    pub space: OutputSpace,
    /// JPEG quality, 1 to 100 (frames in the PDF too).
    pub quality: u8,
    /// Each frame's caption and rating after its number.
    pub captions: bool,
}

impl Default for SheetOptions {
    fn default() -> Self {
        SheetOptions {
            paper: Paper::A4,
            landscape: false,
            layout: Layout::Strip35,
            ppi: 300.0,
            space: OutputSpace::Srgb,
            quality: 90,
            captions: true,
        }
    }
}

/// The file format of a sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SheetFormat {
    #[default]
    Pdf,
    /// One JPEG per page.
    Jpeg,
}

impl SheetFormat {
    pub fn extension(self) -> &'static str {
        match self {
            SheetFormat::Pdf => "pdf",
            SheetFormat::Jpeg => "jpg",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SheetFormat::Pdf => "PDF",
            SheetFormat::Jpeg => "JPEG",
        }
    }

    pub fn from_extension(ext: &str) -> Option<SheetFormat> {
        match ext.to_ascii_lowercase().as_str() {
            "pdf" => Some(SheetFormat::Pdf),
            "jpg" | "jpeg" => Some(SheetFormat::Jpeg),
            _ => None,
        }
    }
}

/// One frame on a sheet.
#[derive(Clone, Debug)]
pub struct SheetFrame {
    /// The developed frame (14-bit, in the sheet's space) at the size it is printed, from
    /// [`render_frame`].
    pub image: Image,
    /// The frame number (or another short name) printed under it.
    pub label: String,
    pub caption: Option<String>,
    pub rating: Option<u8>,
}

/// The text around the frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SheetHeader {
    /// The roll's label, or what the selection is.
    pub title: String,
    /// Roll details, one line each; the first [`HEADER_LINES`] are printed.
    pub lines: Vec<String>,
    /// Bottom left of every page (the page number is bottom right).
    pub footer: String,
}

impl SheetHeader {
    /// A roll's header: its label, then stock and camera, dates and development, place and
    /// photographer. `date` (YYYY-MM-DD) is when the sheet was made, for the footer.
    pub fn for_roll(roll: &Roll, frames: usize, date: &str) -> SheetHeader {
        let join = |parts: Vec<Option<String>>| {
            parts
                .into_iter()
                .flatten()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("  \u{b7}  ")
        };
        let stock = roll.stock.clone().map(|s| match roll.ei {
            Some(ei) if roll.iso_box != Some(ei) => format!("{s} at EI {ei}"),
            _ => s,
        });
        let shot = match (&roll.shot_from, &roll.shot_to) {
            (Some(a), Some(b)) if a != b => Some(format!("Shot {a} to {b}")),
            (Some(a), _) | (None, Some(a)) => Some(format!("Shot {a}")),
            (None, None) => None,
        };
        let dev = &roll.development;
        let developed = match (&dev.process, dev.summary()) {
            (Some(p), s) if !s.is_empty() => Some(format!("{p}: {s}")),
            (Some(p), _) => Some(p.clone()),
            (None, s) if !s.is_empty() => Some(s),
            _ => None,
        };
        let lines = vec![
            join(vec![
                stock,
                roll.format.clone(),
                roll.camera.clone(),
                roll.lens.clone(),
            ]),
            join(vec![
                shot,
                roll.developed.as_ref().map(|d| format!("Developed {d}")),
                developed,
            ]),
            join(vec![
                roll.location.as_ref().and_then(|l| l.name.clone()),
                roll.photographer.clone(),
                Some(format!(
                    "{frames} frame{}",
                    if frames == 1 { "" } else { "s" }
                )),
            ]),
        ];
        SheetHeader {
            title: roll.title().to_string(),
            lines: lines.into_iter().filter(|l| !l.is_empty()).collect(),
            footer: format!(
                "Flexdrum contact sheet  \u{b7}  roll {}  \u{b7}  {date}",
                roll.id
            ),
        }
    }
}

/// Detail lines the header has room for.
pub const HEADER_LINES: usize = 3;

// Layout constants, in points.
const MARGIN: f32 = 28.35; // 10 mm
const TITLE_SIZE: f32 = 13.0;
const LINE_SIZE: f32 = 7.5;
const LINE_LEAD: f32 = 10.0;
/// Title, the detail lines, then a rule and some space.
const HEADER_H: f32 = TITLE_SIZE * 1.2 + 4.0 + HEADER_LINES as f32 * LINE_LEAD + 12.0;
const FOOTER_SIZE: f32 = 6.5;
const FOOTER_H: f32 = 14.0;
const COL_GAP: f32 = 6.0;
const ROW_GAP: f32 = 8.0;
const LABEL_SIZE: f32 = 7.5;
const CAPTION_SIZE: f32 = 7.0;
/// Room under each image for its label.
const CAPTION_H: f32 = 12.0;
/// Narrowest [`Paper::Fit`] page, so the header has room.
const FIT_MIN_WIDTH: f32 = 360.0;

/// A rectangle in points from the page's top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Where everything goes, independent of the frames' pictures.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetPlan {
    /// Page size in points.
    pub page: (f32, f32),
    pub columns: usize,
    pub rows: usize,
    /// The box each frame is fitted into, in points.
    pub image_box: (f32, f32),
    /// Left edge of the grid and top of its first row.
    pub origin: (f32, f32),
    pub pages: usize,
}

impl SheetPlan {
    pub fn per_page(&self) -> usize {
        self.columns * self.rows
    }

    /// The image box of frame `i` (counted over the whole sheet) on its page, and the page.
    pub fn cell(&self, i: usize) -> (usize, Rect) {
        let page = i / self.per_page();
        let k = i % self.per_page();
        let (col, row) = (k % self.columns, k / self.columns);
        let (bw, bh) = self.image_box;
        (
            page,
            Rect {
                x: self.origin.0 + col as f32 * (bw + COL_GAP),
                y: self.origin.1 + row as f32 * (bh + CAPTION_H + ROW_GAP),
                w: bw,
                h: bh,
            },
        )
    }
}

impl SheetOptions {
    fn check(&self) -> Result<()> {
        let (columns, rows, _) = self.layout.grid();
        let bad = |m: String| Err(Error::Format(format!("contact sheet: {m}")));
        if !(1..=20).contains(&columns) {
            return bad(format!("{columns} columns (1 to 20)"));
        }
        if let Some(r) = rows
            && !(1..=30).contains(&r)
        {
            return bad(format!("{r} rows (1 to 30)"));
        }
        if !(72.0..=1200.0).contains(&self.ppi) {
            return bad(format!("{} ppi (72 to 1200)", self.ppi));
        }
        Ok(())
    }

    /// The layout of a sheet of `frames` frames.
    pub fn plan(&self, frames: usize) -> Result<SheetPlan> {
        self.check()?;
        let (columns, rows, aspect) = self.layout.grid();
        let c = columns as usize;
        let Some((pw, ph)) = self.paper.size() else {
            // Fit: fixed boxes, every frame on one page sized to the grid.
            let bw = self.layout.fit_width();
            let bh = bw / aspect.unwrap_or(1.5);
            let r = frames.div_ceil(c).max(1);
            let grid_w = c as f32 * bw + (c - 1) as f32 * COL_GAP;
            let pw = (grid_w + 2.0 * MARGIN).max(FIT_MIN_WIDTH);
            let ph = 2.0 * MARGIN
                + HEADER_H
                + r as f32 * (bh + CAPTION_H)
                + (r - 1) as f32 * ROW_GAP
                + FOOTER_H;
            return Ok(SheetPlan {
                page: (pw, ph),
                columns: c,
                rows: r,
                image_box: (bw, bh),
                origin: ((pw - grid_w) / 2.0, MARGIN + HEADER_H),
                pages: 1,
            });
        };
        let (pw, ph) = if self.landscape { (ph, pw) } else { (pw, ph) };
        let width = pw - 2.0 * MARGIN;
        let height = ph - 2.0 * MARGIN - HEADER_H - FOOTER_H;
        let mut bw = (width - (c - 1) as f32 * COL_GAP) / c as f32;
        let (bh, r) = match rows {
            Some(r) => {
                let most = (height - (r - 1) as f32 * ROW_GAP) / r as f32 - CAPTION_H;
                let bh = match aspect {
                    Some(a) => (bw / a).min(most),
                    None => most,
                };
                if let Some(a) = aspect {
                    bw = bw.min(bh * a);
                }
                (bh, r as usize)
            }
            None => {
                let a = aspect.unwrap_or(1.5);
                let mut bh = bw / a;
                let fit = ((height + ROW_GAP) / (bh + CAPTION_H + ROW_GAP)).floor() as usize;
                if fit == 0 {
                    bh = height - CAPTION_H;
                    bw = bw.min(bh * a);
                }
                (bh, fit.max(1))
            }
        };
        if bw < 10.0 || bh < 10.0 {
            return Err(Error::Format(
                "contact sheet: the frames would be too small on this paper".into(),
            ));
        }
        let grid_w = c as f32 * bw + (c - 1) as f32 * COL_GAP;
        Ok(SheetPlan {
            page: (pw, ph),
            columns: c,
            rows: r,
            image_box: (bw, bh),
            origin: (MARGIN + (width - grid_w) / 2.0, MARGIN + HEADER_H),
            pages: frames.div_ceil(c * r).max(1),
        })
    }

    /// The box frames are developed to fit, in pixels at the sheet's ppi.
    pub fn image_box_px(&self) -> Result<(usize, usize)> {
        let (w, h) = self.plan(1)?.image_box;
        Ok((self.px(w).max(1), self.px(h).max(1)))
    }

    fn px(&self, pt: f32) -> usize {
        (pt * self.ppi / 72.0).round() as usize
    }

    /// The sheet's color: its RGB space, and gray documents on the same tone curve as gray.
    pub fn color(&self, input: Option<Arc<InputProfile>>) -> ColorOptions {
        let rgb = self.rgb_space();
        ColorOptions {
            rgb,
            gray: match rgb {
                OutputSpace::AdobeRgb => GrayOutput::Gamma22,
                OutputSpace::ProPhoto => GrayOutput::Gamma18,
                _ => GrayOutput::Srgb,
            },
            input,
        }
    }

    fn rgb_space(&self) -> OutputSpace {
        match self.space {
            OutputSpace::Unconverted => OutputSpace::Srgb,
            s => s,
        }
    }
}

/// `(w, h)` scaled to fit `bx` with its aspect kept.
fn fit_size((w, h): (usize, usize), bx: (usize, usize)) -> (usize, usize) {
    let s = (bx.0 as f64 / w.max(1) as f64).min(bx.1 as f64 / h.max(1) as f64);
    (
        ((w as f64 * s).round() as usize).clamp(1, bx.0),
        ((h as f64 * s).round() as usize).clamp(1, bx.1),
    )
}

/// A frame for a sheet: `linear` (a scan's linear pixels) developed with `setting`, oriented,
/// converted to `color` and scaled to fit `box_px`. The scan is first box-filtered to about twice
/// the printed size, so a 36-frame roll does not develop 36 full-resolution scans.
pub fn render_frame(
    linear: &Image,
    setting: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    color: &ColorOptions,
    box_px: (usize, usize),
) -> Result<Image> {
    cube_look::require(setting)?;
    let oriented = develop::oriented_size(ScanSize::new(linear.width, linear.height, dpi), setting);
    let (tw, th) = fit_size(oriented, box_px);
    let s = (tw as f64 / oriented.0.max(1) as f64).max(th as f64 / oriented.1.max(1) as f64);
    let long = linear.width.max(linear.height);
    let want = (long as f64 * s * 2.0).ceil() as usize;
    let small;
    let src = if want < long {
        small = linear.downscale(want.max(1));
        &small
    } else {
        linear
    };
    let scale = src.width as f32 / linear.width.max(1) as f32;
    let dev = develop::develop_scaled(src, setting, dark_std_dev, dpi, true, scale);
    render_developed(dev.image, setting, color, box_px)
}

/// A developed, oriented image (14-bit, in the setting's source space, e.g. a library
/// thumbnail) converted to `color` and scaled to fit `box_px`.
pub fn render_developed(
    mut img: Image,
    setting: &ImageSetting,
    color: &ColorOptions,
    box_px: (usize, usize),
) -> Result<Image> {
    // A thumbnail was made without the LUT too when this computer does not have it.
    cube_look::require(setting)?;
    let conv = color.conversion_for(setting)?;
    conv.apply(&mut img);
    let (w, h) = fit_size((img.width, img.height), box_px);
    if (w, h) == (img.width, img.height) {
        return Ok(img);
    }
    Ok(export::resize(&img, w, h, conv.tone()))
}

/// Something drawn on a page.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mark {
    /// Frame `frame`'s image, filling `rect` (its own size at the sheet's ppi).
    Image { frame: usize, rect: Rect },
    /// Printable text with its baseline's left end at `(x, y)`; `gray` 0 is black.
    Text {
        x: f32,
        y: f32,
        size: f32,
        gray: f32,
        text: String,
    },
    /// A filled rectangle.
    Rule { rect: Rect, gray: f32 },
}

/// The marks of every page.
pub(crate) fn compose(
    plan: &SheetPlan,
    opts: &SheetOptions,
    header: &SheetHeader,
    frames: &[SheetFrame],
) -> Vec<Vec<Mark>> {
    let f = font::font();
    let (pw, ph) = plan.page;
    let text_w = pw - 2.0 * MARGIN;
    let text = |x: f32, y: f32, size: f32, gray: f32, s: &str, max: f32| Mark::Text {
        x,
        y,
        size,
        gray,
        text: font::fit(&font::printable(s), size, max),
    };
    let mut pages: Vec<Vec<Mark>> = (0..plan.pages).map(|_| Vec::new()).collect();
    for (n, marks) in pages.iter_mut().enumerate() {
        let mut y = MARGIN + TITLE_SIZE;
        marks.push(text(MARGIN, y, TITLE_SIZE, 0.0, &header.title, text_w));
        y += 4.0;
        for line in header.lines.iter().take(HEADER_LINES) {
            y += LINE_LEAD;
            marks.push(text(MARGIN, y, LINE_SIZE, 0.3, line, text_w));
        }
        marks.push(Mark::Rule {
            rect: Rect {
                x: MARGIN,
                y: MARGIN + HEADER_H - 8.0,
                w: text_w,
                h: 0.5,
            },
            gray: 0.75,
        });
        let base = ph - MARGIN - 2.0;
        let page_no = format!("Page {} of {}", n + 1, plan.pages);
        let page_w = f.width(&page_no, FOOTER_SIZE);
        marks.push(text(
            MARGIN,
            base,
            FOOTER_SIZE,
            0.45,
            &header.footer,
            text_w - page_w - 12.0,
        ));
        marks.push(text(
            pw - MARGIN - page_w,
            base,
            FOOTER_SIZE,
            0.45,
            &page_no,
            page_w + 1.0,
        ));
    }
    let k = 72.0 / opts.ppi;
    for (i, fr) in frames.iter().enumerate() {
        let (page, bx) = plan.cell(i);
        let Some(marks) = pages.get_mut(page) else {
            break;
        };
        let (w, h) = (fr.image.width as f32 * k, fr.image.height as f32 * k);
        marks.push(Mark::Image {
            frame: i,
            rect: Rect {
                x: bx.x + (bx.w - w) / 2.0,
                // On the caption, so a 3:2 frame in a square box keeps its number under it.
                y: bx.y + bx.h - h,
                w,
                h,
            },
        });
        let base = bx.y + bx.h + CAPTION_H - 3.0;
        let label = font::fit(&font::printable(&fr.label), LABEL_SIZE, bx.w);
        let label_w = f.width(&label, LABEL_SIZE);
        marks.push(Mark::Text {
            x: bx.x,
            y: base,
            size: LABEL_SIZE,
            gray: 0.0,
            text: label,
        });
        if !opts.captions {
            continue;
        }
        let stars = "*".repeat(usize::from(fr.rating.unwrap_or(0).min(5)));
        let stars_w = f.width(&stars, LABEL_SIZE);
        if !stars.is_empty() && label_w + stars_w + 4.0 <= bx.w {
            marks.push(Mark::Text {
                x: bx.x + bx.w - stars_w,
                y: base,
                size: LABEL_SIZE,
                gray: 0.3,
                text: stars,
            });
        }
        if let Some(c) = fr.caption.as_deref().filter(|c| !c.trim().is_empty()) {
            let x = bx.x + label_w + 4.0;
            let max = bx.w - label_w - 4.0 - if stars_w > 0.0 { stars_w + 4.0 } else { 0.0 };
            if max > 12.0 {
                marks.push(text(x, base, CAPTION_SIZE, 0.45, c.trim(), max));
            }
        }
    }
    pages
}

/// Writes a sheet of `frames`: one PDF, or one JPEG per page (`name-1.jpg`, `name-2.jpg`... when
/// there are several). Returns the files written.
pub fn write_sheet(
    path: &Path,
    format: SheetFormat,
    opts: &SheetOptions,
    header: &SheetHeader,
    frames: &[SheetFrame],
) -> Result<Vec<PathBuf>> {
    let plan = opts.plan(frames.len())?;
    let pages = compose(&plan, opts, header, frames);
    let icc = icc::output_profile(opts.rgb_space())?;
    match format {
        SheetFormat::Pdf => {
            let bytes = pdf::write(&plan, &pages, frames, opts, &icc, &header.title)?;
            std::fs::write(path, bytes)?;
            Ok(vec![path.to_path_buf()])
        }
        SheetFormat::Jpeg => {
            let paths = page_paths(path, pages.len());
            for (marks, p) in pages.iter().zip(&paths) {
                let bytes = raster::jpeg(&plan, marks, frames, opts, &icc)?;
                std::fs::write(p, bytes)?;
            }
            Ok(paths)
        }
    }
}

/// `path` for one page; `stem-1.ext`, `stem-2.ext`... for several.
pub fn page_paths(path: &Path, pages: usize) -> Vec<PathBuf> {
    if pages <= 1 {
        return vec![path.to_path_buf()];
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (1..=pages)
        .map(|n| path.with_file_name(format!("{stem}-{n}{ext}")))
        .collect()
}

/// 8-bit RGB of a 14-bit image, rounded.
fn rgb8(img: &Image) -> Vec<u8> {
    img.data.iter().map(|&v| to8_full_scale(v)).collect()
}

/// A frame as the JPEG stream the PDF embeds.
fn frame_jpeg(img: &Image, quality: u8) -> Result<Vec<u8>> {
    use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, quality.clamp(1, 100));
    enc.set_sampling_factor(SamplingFactor::R_4_4_4);
    enc.encode(
        &rgb8(img),
        img.width as u16,
        img.height as u16,
        ColorType::Rgb,
    )
    .map_err(|e| Error::Format(format!("contact sheet JPEG: {e}")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(paper: Paper, layout: Layout) -> SheetOptions {
        SheetOptions {
            paper,
            layout,
            ..SheetOptions::default()
        }
    }

    fn inside(r: Rect, page: (f32, f32)) -> bool {
        r.x >= MARGIN - 0.01
            && r.y >= MARGIN + HEADER_H - 0.01
            && r.x + r.w <= page.0 - MARGIN + 0.01
            && r.y + r.h + CAPTION_H <= page.1 - MARGIN - FOOTER_H + 0.01
    }

    #[test]
    fn a_35mm_roll_fits_one_a4_page_in_six_strips_of_six() {
        let p = opts(Paper::A4, Layout::Strip35).plan(36).unwrap();
        assert_eq!((p.columns, p.rows, p.pages), (6, 6, 1));
        let (bw, bh) = p.image_box;
        assert!((bw / bh - 1.5).abs() < 1e-3, "{bw} x {bh}");
        // About 30 mm wide on A4 with 10 mm margins.
        assert!((bw * 25.4 / 72.0 - 30.0).abs() < 1.0, "{bw}");
        for i in 0..36 {
            let (page, r) = p.cell(i);
            assert_eq!(page, 0);
            assert!(inside(r, p.page), "frame {i}: {r:?}");
        }
        // Columns do not overlap, rows go down.
        let (_, a) = p.cell(0);
        let (_, b) = p.cell(1);
        let (_, c) = p.cell(6);
        assert!(b.x >= a.x + a.w + COL_GAP - 0.01);
        assert!(c.y >= a.y + a.h + CAPTION_H + ROW_GAP - 0.01);
        assert_eq!(c.x, a.x);
        // The grid is centered.
        let (_, last) = p.cell(5);
        let left = a.x;
        let right = p.page.0 - (last.x + last.w);
        assert!((left - right).abs() < 0.01);
    }

    #[test]
    fn frames_past_a_page_break_onto_the_next() {
        let p = opts(Paper::A4, Layout::Strip35).plan(37).unwrap();
        assert_eq!(p.pages, 2);
        assert_eq!(p.cell(36).0, 1);
        assert_eq!(p.cell(36).1, p.cell(0).1);
        let p = opts(Paper::Letter, Layout::Medium120).plan(12).unwrap();
        assert_eq!((p.columns, p.rows, p.pages), (4, 3, 1));
        let (bw, bh) = p.image_box;
        assert!((bw - bh).abs() < 1e-3);
        assert_eq!(
            opts(Paper::A3, Layout::Medium120).plan(25).unwrap().pages,
            3
        );
        // An empty selection still has one page (header only).
        assert_eq!(opts(Paper::A4, Layout::Strip35).plan(0).unwrap().pages, 1);
    }

    #[test]
    fn custom_grids_fill_the_page_or_fit_rows() {
        let o = opts(
            Paper::A4,
            Layout::Custom {
                columns: 3,
                rows: Some(4),
            },
        );
        let p = o.plan(12).unwrap();
        assert_eq!((p.columns, p.rows, p.pages), (3, 4, 1));
        // Rows fill the height: the last row ends at the footer.
        let (_, last) = p.cell(11);
        let bottom = last.y + last.h + CAPTION_H;
        assert!((bottom - (p.page.1 - MARGIN - FOOTER_H)).abs() < 0.01);
        let o = opts(
            Paper::A4,
            Layout::Custom {
                columns: 5,
                rows: None,
            },
        );
        let p = o.plan(100).unwrap();
        assert_eq!(p.columns, 5);
        assert!(p.rows >= 5, "{}", p.rows);
        assert_eq!(p.pages, 100usize.div_ceil(p.per_page()));
        for i in 0..p.per_page() {
            assert!(inside(p.cell(i).1, p.page));
        }
        // Landscape swaps the page.
        let l = SheetOptions {
            landscape: true,
            ..opts(Paper::A4, Layout::Strip35)
        };
        let p = l.plan(36).unwrap();
        assert!(p.page.0 > p.page.1);
        for i in 0..36 {
            assert!(inside(p.cell(i).1, p.page), "{i}");
        }
    }

    #[test]
    fn a_fit_page_holds_every_frame() {
        let p = opts(Paper::Fit, Layout::Strip35).plan(14).unwrap();
        assert_eq!((p.columns, p.rows, p.pages), (6, 3, 1));
        let (_, last) = p.cell(13);
        assert!((last.y + last.h + CAPTION_H + FOOTER_H + MARGIN - p.page.1).abs() < 0.01);
        let p = opts(
            Paper::Fit,
            Layout::Custom {
                columns: 1,
                rows: None,
            },
        )
        .plan(2)
        .unwrap();
        assert_eq!(p.page.0, FIT_MIN_WIDTH);
    }

    #[test]
    fn bad_grids_are_refused() {
        for layout in [
            Layout::Custom {
                columns: 0,
                rows: None,
            },
            Layout::Custom {
                columns: 21,
                rows: None,
            },
            Layout::Custom {
                columns: 2,
                rows: Some(0),
            },
        ] {
            assert!(opts(Paper::A4, layout).plan(1).is_err(), "{layout:?}");
        }
        let o = SheetOptions {
            ppi: 10.0,
            ..SheetOptions::default()
        };
        assert!(o.plan(1).is_err());
    }

    #[test]
    fn the_image_box_is_the_printed_size_at_the_ppi() {
        let o = SheetOptions::default();
        let (w, h) = o.image_box_px().unwrap();
        let (bw, bh) = o.plan(1).unwrap().image_box;
        assert_eq!(w, (bw * 300.0 / 72.0).round() as usize);
        assert_eq!(h, (bh * 300.0 / 72.0).round() as usize);
        assert_eq!(fit_size((3000, 2000), (300, 300)), (300, 200));
        assert_eq!(fit_size((2000, 3000), (300, 200)), (133, 200));
    }

    #[test]
    fn a_rolls_header_lists_its_details() {
        let mut r = Roll::new("2026-041");
        r.stock = Some("Portra 400".into());
        r.ei = Some(800);
        r.camera = Some("Nikon F3".into());
        r.shot_from = Some("2026-04-12".into());
        r.development.process = Some("C-41".into());
        r.development.push_pull = Some(1.0);
        let h = SheetHeader::for_roll(&r, 36, "2026-12-06");
        assert_eq!(h.title, "2026-041");
        assert_eq!(
            h.lines,
            [
                "Portra 400 at EI 800  \u{b7}  Nikon F3",
                "Shot 2026-04-12  \u{b7}  C-41: +1",
                "36 frames"
            ]
        );
        assert!(h.footer.contains(&r.id) && h.footer.ends_with("2026-12-06"));
    }

    #[test]
    fn captions_are_cut_to_their_cell() {
        let o = SheetOptions::default();
        let plan = o.plan(2).unwrap();
        let frames: Vec<SheetFrame> = (0..2)
            .map(|i| SheetFrame {
                image: Image::new(30, 20),
                label: format!("{}", i + 1),
                caption: Some("A very long caption about the tram depot at dawn".into()),
                rating: Some(3),
            })
            .collect();
        let header = SheetHeader {
            title: "2026-041".into(),
            lines: vec![
                "Portra 400".into(),
                "x".into(),
                "y".into(),
                "dropped".into(),
            ],
            footer: "Flexdrum".into(),
        };
        let pages = compose(&plan, &o, &header, &frames);
        assert_eq!(pages.len(), 1);
        let texts: Vec<&str> = pages[0]
            .iter()
            .filter_map(|m| match m {
                Mark::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"Page 1 of 1"));
        assert!(texts.contains(&"***"));
        assert!(!texts.contains(&"dropped"));
        let cap = texts.iter().find(|t| t.starts_with("A very")).unwrap();
        assert!(cap.ends_with('\u{2026}'), "{cap}");
        let images = pages[0]
            .iter()
            .filter(|m| matches!(m, Mark::Image { .. }))
            .count();
        assert_eq!(images, 2);
    }
}
