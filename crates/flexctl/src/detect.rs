//! `flexctl detect`: finds the frames on a preview or scan and prints their crops, for manual
//! review of frame detection (`flexdrum_imaging::detect`).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use clap::Args;
use flexdrum_imaging::detect::{self, DetectOptions, Detection};
use flexdrum_imaging::develop;
use flexdrum_imaging::dx::{self, DxOptions};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::stocks;
use flextight::SimSource;
use flextight::holders::{self, Detection as Holder};
use flextight::scanner::ScanRequest;
use flextight::sim::{SimConfig, SimStrip};

use crate::Result;

/// What `detect` and `dx` look at: a file or a simulated strip, and how to read it.
#[derive(Args)]
pub struct SourceArgs {
    /// A 3F or TIFF to look at. Without it, --sim-strip is previewed in the simulator.
    input: Option<PathBuf>,
    /// Preview a synthetic strip in the simulator instead: `35mm`, `120`, `645` or `single`, with
    /// options such as `35mm,positive,skew=1.5,blank=2` (see `SimStrip::parse`).
    #[arg(long, conflicts_with = "input")]
    sim_strip: Option<String>,
    /// Film is slide film (dense rebate). Default: from the file's setting, or the strip.
    #[arg(long)]
    positive: Option<bool>,
    /// Resolution of the input when its own is missing or wrong (TIFFs re-saved elsewhere).
    #[arg(long)]
    dpi: Option<f64>,
    /// Print one JSON object instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Args)]
pub struct DetectArgs {
    #[command(flatten)]
    pub source: SourceArgs,
    /// Keep this much film base around each picture, mm (negative trims into it).
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    margin: f32,
    /// Nominal picture size across x along the film, mm (e.g. 24x36). Default: from the
    /// frame name the file or the simulated holder gives.
    #[arg(long, value_parser = parse_size)]
    nominal: Option<(f32, f32)>,
    /// Ignore any nominal size (detect from the pixels alone).
    #[arg(long, conflicts_with = "nominal")]
    no_nominal: bool,
    /// Write an 8-bit TIFF of the image with the pictures (green) and crops (yellow) drawn.
    #[arg(long)]
    overlay: Option<PathBuf>,
    /// Also read the DX edge code on the rebate: film stock and frame numbers (not with --json;
    /// `flexctl dx --json` has its own shape).
    #[arg(long, conflicts_with = "json")]
    pub dx: bool,
}

fn parse_size(s: &str) -> std::result::Result<(f32, f32), String> {
    let (a, b) = s.split_once('x').ok_or("expected WxH in mm, e.g. 24x36")?;
    let p = |v: &str| v.trim().parse::<f32>().map_err(|e| e.to_string());
    Ok((p(a)? / 10.0, p(b)? / 10.0))
}

/// The image to look at, its dpi, frame name and whether it is slide film.
fn load(a: &SourceArgs) -> Result<(Image, f64, Option<String>, bool)> {
    if let Some(path) = &a.input {
        let doc = crate::open_scan(path)?;
        let frame = doc
            .settings
            .metadata
            .as_ref()
            .and_then(|m| m.frame_name.clone());
        let positive = develop::film(&doc.current()).is_positive();
        let dpi = a.dpi.unwrap_or(doc.dpi);
        let image = std::sync::Arc::try_unwrap(doc.image.load()?).unwrap_or_else(|i| (*i).clone());
        return Ok((image, dpi, frame, positive));
    }
    let spec = a
        .sim_strip
        .as_deref()
        .ok_or("give a file, or --sim-strip to preview the simulator's strip")?;
    let (strip, code) = SimStrip::parse(spec).ok_or_else(|| format!("bad strip {spec:?}"))?;
    let positive = strip.positive;
    let frame = holders::resolve(&Holder::Code(code), &[]).ok_or("strip holder unknown")?;
    let config = SimConfig {
        strip: Some(strip),
        holder: Some(code),
        ..SimConfig::default()
    };
    let mut scanner = SimSource::new(config).candidate().open()?;
    let mut req = ScanRequest::whole_frame(frame);
    req.preview = true;
    let acq = scanner.acquire(&req, &mut ())?;
    let dpi = f64::from(acq.info.plan.dpi);
    let image = Image::from_interleaved(acq.width as usize, acq.data);
    Ok((image, dpi, Some(frame.name.to_string()), positive))
}

/// Detects the way the app does: with the holder's nominal size, then, when `read_dx` finds a
/// DX code on the film, again with 35 mm pictures (the app's Detect Frames after its DX read).
/// `nominal_override` (Some(None) for none) wins over both. Also returns the nominal used.
fn detect_for(
    image: &Image,
    size_cm: (f32, f32),
    positive: bool,
    frame: Option<&str>,
    nominal_override: Option<Option<(f32, f32)>>,
    read_dx: bool,
) -> (Detection, Option<(f32, f32)>) {
    let options = |dx_35mm: bool| {
        let mut o = DetectOptions::for_film(size_cm, positive, frame, dx_35mm);
        if let Some(n) = nominal_override {
            o.nominal_cm = n;
        }
        o
    };
    let first = options(false);
    let mut d = detect::detect(image, &first);
    if read_dx && nominal_override.is_none() {
        let skew_deg = d.pictures().next().map(|f| f.skew_deg);
        let reading = dx::read(image, &DxOptions { size_cm, skew_deg });
        if reading.vote().is_some() {
            let second = options(true);
            d = detect::detect(image, &second);
            return (d, second.nominal_cm);
        }
    }
    (d, first.nominal_cm)
}

/// `flexctl dx`: only the DX edge code (and the frames' edge numbers).
pub fn run_dx(a: SourceArgs) -> Result<()> {
    let (image, dpi, frame, file_positive) = load(&a)?;
    if dpi <= 0.0 {
        return Err("the input has no resolution; give --dpi".into());
    }
    let cm = |px: usize| (px as f64 * 2.54 / dpi) as f32;
    let size_cm = (cm(image.width), cm(image.height));
    let positive = a.positive.unwrap_or(file_positive);
    let (d, _) = detect_for(&image, size_cm, positive, frame.as_deref(), None, true);
    let r = read_dx(&image, size_cm, &d);
    if a.json {
        return crate::print_json(&r.to_json());
    }
    r.print()
}

/// What the DX read found, ready to print as text or JSON.
struct DxReport {
    reading: dx::DxReading,
    took: std::time::Duration,
    /// The voted product, its agreement and the stock it names; none without a code.
    product: Option<DxProduct>,
    /// The edge number beside each detected picture, top to bottom.
    pictures: Vec<Option<String>>,
}

struct DxProduct {
    vote: dx::DxVote,
    /// The stock's name and whether its DX number is confirmed.
    stock: Option<(String, bool)>,
}

/// Reads the DX code, then looks up the product's stock and each detected picture's edge number.
fn read_dx(image: &Image, size_cm: (f32, f32), d: &Detection) -> DxReport {
    let skew = d.pictures().next().map(|f| f.skew_deg);
    let start = std::time::Instant::now();
    let reading = dx::read(
        image,
        &DxOptions {
            size_cm,
            skew_deg: skew,
        },
    );
    let took = start.elapsed();
    let product = reading.vote().map(|vote| {
        let user = flexdrum_library::ConfigDir::resolve().stocks();
        if let Some(e) = stocks::use_user_file(Some(&user)) {
            eprintln!("note: {e}");
        }
        let stock = stocks::shared()
            .find_dx(vote.product)
            .map(|(s, confirmed)| (s.name.clone(), confirmed));
        DxProduct { vote, stock }
    });
    let pictures = d
        .pictures()
        .map(|f| reading.frame_at((f.center.1 - f.size.1 / 2.0, f.center.1 + f.size.1 / 2.0)))
        .collect();
    DxReport {
        reading,
        took,
        product,
        pictures,
    }
}

/// Reads the DX code and prints it as text (`detect --dx`).
fn print_dx(image: &Image, size_cm: (f32, f32), d: &Detection) -> Result<()> {
    read_dx(image, size_cm, d).print()
}

impl DxReport {
    /// Each code found, the product most agree on and its stock, and each picture's edge number.
    fn print(&self) -> Result<()> {
        let r = &self.reading;
        let mut out = std::io::stdout().lock();
        writeln!(
            out,
            "DX edge code: {} code{} read in {:.0} ms at {:.1} px/mm",
            r.marks.len(),
            if r.marks.len() == 1 { "" } else { "s" },
            self.took.as_secs_f64() * 1000.0,
            r.px_per_mm
        )?;
        if r.px_per_mm == 0.0 {
            writeln!(out, "  (the image is too coarse to read DX codes)")?;
        }
        for m in &r.marks {
            writeln!(
                out,
                "  at {:>6.2}, {:>6.2} cm  {:<8} frame {:<4} {}{} quality {:.2}, {} read{}",
                m.center.0,
                m.center.1,
                m.code.product.to_string(),
                m.code.frame_label().unwrap_or_else(|| "-".into()),
                if m.reversed { "reversed, " } else { "" },
                if m.clear_bars { "clear bars, " } else { "" },
                m.quality,
                m.reads,
                if m.reads == 1 { "" } else { "s" },
            )?;
        }
        for f in &r.frames {
            writeln!(
                out,
                "  at {:>6.2}, {:>6.2} cm  frame code {:<4} {}{}{} read{}",
                f.center.0,
                f.center.1,
                f.label(),
                if f.reversed { "reversed, " } else { "" },
                if f.clear_bars { "clear bars, " } else { "" },
                f.reads,
                if f.reads == 1 { "" } else { "s" },
            )?;
        }
        let Some(p) = &self.product else {
            writeln!(out, "no DX code found")?;
            return self.edge_numbers(&mut out);
        };
        writeln!(
            out,
            "product {} ({} agree, {} disagree, {}): {}",
            p.vote.product,
            p.vote.agree,
            p.vote.disagree,
            if p.vote.confident() {
                "confident"
            } else {
                "not confident"
            },
            match &p.stock {
                Some((name, false)) => format!("{name} (DX number not confirmed)"),
                Some((name, true)) => name.clone(),
                None => "not in the stock list".into(),
            }
        )?;
        self.edge_numbers(&mut out)
    }

    /// Each detected picture's edge number (from the DX code or the frame code on the other
    /// edge).
    fn edge_numbers(&self, out: &mut impl std::io::Write) -> Result<()> {
        for (i, edge) in self.pictures.iter().enumerate() {
            writeln!(
                out,
                "  picture {}: edge number {}",
                i + 1,
                edge.as_deref().unwrap_or("-")
            )?;
        }
        Ok(())
    }

    /// The `--json` document: `codes`, `frame_codes`, the voted `product` (null without a code)
    /// and `pictures`.
    fn to_json(&self) -> serde_json::Value {
        let r = &self.reading;
        let codes: Vec<_> = r
            .marks
            .iter()
            .map(|m| {
                serde_json::json!({
                    "x_cm": crate::num(m.center.0),
                    "y_cm": crate::num(m.center.1),
                    "product": m.code.product.to_string(),
                    "frame": m.code.frame_label(),
                    "reversed": m.reversed,
                    "clear_bars": m.clear_bars,
                    "quality": crate::num(m.quality),
                    "reads": m.reads,
                })
            })
            .collect();
        let frame_codes: Vec<_> = r
            .frames
            .iter()
            .map(|f| {
                serde_json::json!({
                    "x_cm": crate::num(f.center.0),
                    "y_cm": crate::num(f.center.1),
                    "frame": f.label(),
                    "reversed": f.reversed,
                    "clear_bars": f.clear_bars,
                    "reads": f.reads,
                })
            })
            .collect();
        let product = self.product.as_ref().map(|p| {
            serde_json::json!({
                "dx": p.vote.product.to_string(),
                "agree": p.vote.agree,
                "disagree": p.vote.disagree,
                "confident": p.vote.confident(),
                "stock": p.stock.as_ref().map(|s| s.0.as_str()),
                "stock_confirmed": p.stock.as_ref().map(|s| s.1),
            })
        });
        let pictures: Vec<_> = self
            .pictures
            .iter()
            .enumerate()
            .map(|(i, edge)| serde_json::json!({ "index": i + 1, "edge_number": edge }))
            .collect();
        serde_json::json!({
            "px_per_mm": crate::num(r.px_per_mm),
            "readable": r.px_per_mm > 0.0,
            "elapsed_ms": crate::num(self.took.as_secs_f64() * 1000.0),
            "codes": codes,
            "frame_codes": frame_codes,
            "frames_trusted": r.frames_trusted(),
            "product": product,
            "pictures": pictures,
        })
    }
}

pub fn run(a: DetectArgs) -> Result<()> {
    let (image, dpi, frame, file_positive) = load(&a.source)?;
    if dpi <= 0.0 {
        return Err("the input has no resolution; give --dpi".into());
    }
    let cm = |px: usize| (px as f64 * 2.54 / dpi) as f32;
    let size_cm = (cm(image.width), cm(image.height));
    let nominal_override = if a.no_nominal {
        Some(None)
    } else {
        a.nominal.map(Some)
    };
    let positive = a.source.positive.unwrap_or(file_positive);
    let start = std::time::Instant::now();
    let (d, nominal) = detect_for(
        &image,
        size_cm,
        positive,
        frame.as_deref(),
        nominal_override,
        a.dx,
    );
    let took = start.elapsed();
    let margin = a.margin / 10.0;
    if a.source.json {
        let frames: Vec<_> = d
            .frames
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let b = f.bounds(margin);
                serde_json::json!({
                    "index": i + 1,
                    "left": crate::num(b[0]),
                    "top": crate::num(b[1]),
                    "width": crate::num(b[2]),
                    "height": crate::num(b[3]),
                    "picture_width": crate::num(f.size.0),
                    "picture_height": crate::num(f.size.1),
                    "skew_deg": crate::num(f.skew_deg),
                    "confidence": crate::num(f.confidence),
                    "blank": f.blank,
                })
            })
            .collect();
        if let Some(path) = &a.overlay {
            write_overlay(path, &image, &d, size_cm, margin)?;
        }
        return crate::print_json(&serde_json::json!({
            "width_px": image.width,
            "height_px": image.height,
            "width_cm": crate::num(size_cm.0),
            "height_cm": crate::num(size_cm.1),
            "dpi": crate::num(dpi),
            "frame_name": frame,
            "film": if d.positive { "slide" } else { "negative" },
            "nominal_mm": nominal.map(|n| [crate::num(n.0 * 10.0), crate::num(n.1 * 10.0)]),
            "margin_mm": crate::num(a.margin),
            "elapsed_ms": crate::num(took.as_secs_f64() * 1000.0),
            "overlay": a.overlay.as_ref().map(|p| p.display().to_string()),
            "frames": frames,
        }));
    }
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "{} x {} px, {:.2} x {:.2} cm at {dpi:.0} dpi, frame {}, {} film, nominal {}",
        image.width,
        image.height,
        size_cm.0,
        size_cm.1,
        frame.as_deref().unwrap_or("unknown"),
        if d.positive { "slide" } else { "negative" },
        nominal.map_or("none".into(), |n| format!(
            "{:.0}x{:.0} mm",
            n.0 * 10.0,
            n.1 * 10.0
        )),
    )?;
    writeln!(
        out,
        "{} frames ({} blank) in {:.0} ms; crops with {:+.1} mm of film base, cm from top-left:",
        d.frames.len(),
        d.frames.iter().filter(|f| f.blank).count(),
        took.as_secs_f64() * 1000.0,
        a.margin
    )?;
    writeln!(
        out,
        "{:>3} {:>7} {:>7} {:>7} {:>7}   {:>13} {:>7} {:>5}",
        "#", "left", "top", "width", "height", "picture", "skew", "conf"
    )?;
    for (i, f) in d.frames.iter().enumerate() {
        let b = f.bounds(margin);
        writeln!(
            out,
            "{:>3} {:>7.3} {:>7.3} {:>7.3} {:>7.3}   {:>6.3}x{:<6.3} {:>+6.2}° {:>5.2}{}",
            i + 1,
            b[0],
            b[1],
            b[2],
            b[3],
            f.size.0,
            f.size.1,
            f.skew_deg,
            f.confidence,
            if f.blank { "  blank" } else { "" }
        )?;
    }
    if let Some(path) = &a.overlay {
        write_overlay(path, &image, &d, size_cm, margin)?;
        writeln!(out, "overlay: {}", path.display())?;
    }
    drop(out);
    if a.dx {
        print_dx(&image, size_cm, &d)?;
    }
    Ok(())
}

/// The image (gamma 2.2 of the linear values, shrunk to at most 1600 px) with each picture's
/// outline in green (blank frames in red) and its crop box in yellow.
fn write_overlay(
    path: &Path,
    image: &Image,
    d: &Detection,
    size_cm: (f32, f32),
    margin: f32,
) -> Result<()> {
    let small = image.downscale(1600);
    let (w, h) = (small.width, small.height);
    let mut rgb: Vec<u8> = small
        .data
        .iter()
        .map(|&v| ((f32::from(v) / 16383.0).clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8)
        .collect();
    let (kx, ky) = (w as f32 / size_cm.0, h as f32 / size_cm.1);
    let mut line = |a: (f32, f32), b: (f32, f32), color: [u8; 3]| {
        let n = ((b.0 - a.0).abs() * kx).max((b.1 - a.1).abs() * ky).ceil() as usize + 1;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let (x, y) = (
                ((a.0 + (b.0 - a.0) * t) * kx) as isize,
                ((a.1 + (b.1 - a.1) * t) * ky) as isize,
            );
            if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                let i = (y as usize * w + x as usize) * 3;
                rgb[i..i + 3].copy_from_slice(&color);
            }
        }
    };
    for f in &d.frames {
        let (s, c) = f.skew_deg.to_radians().sin_cos();
        let corner = |u: f32, v: f32| {
            let (du, dv) = (u * f.size.0 / 2.0, v * f.size.1 / 2.0);
            (f.center.0 + du * c - dv * s, f.center.1 + du * s + dv * c)
        };
        let pts = [
            corner(-1., -1.),
            corner(1., -1.),
            corner(1., 1.),
            corner(-1., 1.),
        ];
        let color = if f.blank {
            [255, 60, 60]
        } else {
            [60, 255, 90]
        };
        for k in 0..4 {
            line(pts[k], pts[(k + 1) % 4], color);
        }
        let b = f.bounds(margin);
        let bx = [
            (b[0], b[1]),
            (b[0] + b[2], b[1]),
            (b[0] + b[2], b[1] + b[3]),
            (b[0], b[1] + b[3]),
        ];
        for k in 0..4 {
            line(bx[k], bx[(k + 1) % 4], [255, 220, 40]);
        }
    }
    std::fs::write(path, rgb8_tiff(w as u32, h as u32, &rgb))?;
    Ok(())
}

/// A minimal uncompressed 8-bit RGB TIFF (little-endian, one strip).
fn rgb8_tiff(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    const ENTRIES: u16 = 9;
    let ifd_at = 8u32;
    let bps_at = ifd_at + 2 + u32::from(ENTRIES) * 12 + 4;
    let data_at = bps_at + 6;
    let mut b = Vec::with_capacity(data_at as usize + rgb.len());
    b.extend_from_slice(b"II*\0");
    b.extend_from_slice(&ifd_at.to_le_bytes());
    b.extend_from_slice(&ENTRIES.to_le_bytes());
    let mut entry = |tag: u16, ty: u16, count: u32, value: u32| {
        b.extend_from_slice(&tag.to_le_bytes());
        b.extend_from_slice(&ty.to_le_bytes());
        b.extend_from_slice(&count.to_le_bytes());
        b.extend_from_slice(&value.to_le_bytes());
    };
    entry(256, 4, 1, w);
    entry(257, 4, 1, h);
    entry(258, 3, 3, bps_at);
    entry(259, 3, 1, 1);
    entry(262, 3, 1, 2);
    entry(273, 4, 1, data_at);
    entry(277, 3, 1, 3);
    entry(278, 4, 1, h);
    entry(279, 4, 1, rgb.len() as u32);
    b.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..3 {
        b.extend_from_slice(&8u16.to_le_bytes());
    }
    b.extend_from_slice(rgb);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dx_json_without_a_code_has_null_product_and_empty_codes() {
        let r = DxReport {
            reading: dx::DxReading::default(),
            took: std::time::Duration::from_millis(5),
            product: None,
            pictures: vec![None, Some("7A".into())],
        };
        let j = r.to_json();
        assert_eq!(j["codes"], serde_json::json!([]));
        assert_eq!(j["frame_codes"], serde_json::json!([]));
        assert_eq!(j["frames_trusted"], false);
        assert!(j["product"].is_null());
        assert_eq!(j["readable"], false);
        assert_eq!(j["pictures"][0]["edge_number"], serde_json::Value::Null);
        assert_eq!(j["pictures"][1]["edge_number"], "7A");
    }

    #[test]
    fn sim_strip_with_a_dx_code_yields_four_frames_and_edge_numbers() {
        let a = SourceArgs {
            input: None,
            sim_strip: Some("35mm-rebate,dx=95-13,dxframe=7".into()),
            positive: None,
            dpi: None,
            json: false,
        };
        let (image, dpi, frame, positive) = load(&a).unwrap();
        let cm = |px: usize| (px as f64 * 2.54 / dpi) as f32;
        let size_cm = (cm(image.width), cm(image.height));
        let (d, nominal) = detect_for(&image, size_cm, positive, frame.as_deref(), None, true);
        assert_eq!(nominal, Some(dx::PICTURE_CM));
        assert_eq!(d.pictures().count(), 4, "{d:?}");
        let r = read_dx(&image, size_cm, &d);
        assert_eq!(
            r.pictures,
            ["7", "8", "9", "10"].map(|n| Some(n.to_string()))
        );
        // An explicit nominal size still wins over the DX code.
        let (_, nominal) = detect_for(
            &image,
            size_cm,
            positive,
            frame.as_deref(),
            Some(None),
            true,
        );
        assert_eq!(nominal, None);
    }
}
