//! Finder thumbnails and Quick Look previews for 3F files.
//!
//! FlexColor stores three previews in every 3F (`docs/re/3f-format.md` section 5): a corrected
//! thumbnail of at most 300 px in IFD0 tag 0xC51A, a corrected 8-bit preview of about 800 px in
//! IFD1, and an uncorrected 16-bit preview in IFD2. Flexdrum writes the same. Reading one of them
//! touches a few hundred kilobytes, so a thumbnail never decodes the scan itself.
//!
//! Files without usable previews (re-saved by another program) fall back to a coarse, strip by
//! strip decimation of IFD0, capped so a Quick Look extension stays inside its memory budget.
//!
//! FlexColor stores the preview before its gray conversion (that is a line handler of its own,
//! after the correction), so a B&W setting's preview keeps the film's slight color. When the
//! current setting has a gray Mode, the rendering is made gray here, as the app shows it.
//!
//! The stored previews are also in film orientation: FlexColor and Flexdrum develop them without
//! the setting's crop, turn, mirror or (Flexdrum's) fine rotation. Every rendering is cropped,
//! straightened and turned here as the app's `develop::orient_image` does it.

use std::path::Path;

use fff_format::crop::{PixelCrop, ScanSize};
use fff_format::document::{SourceInfo, read_settings, stored_dpi};
use fff_format::settings::{ImageSetting, SettingsList};
use fff_format::tiff::{ByteOrder, Ifd, TiffFile, tag};
use fff_format::{Error, Result};

/// Requests up to this many pixels are served from the 300 px thumbnail tag.
pub const THUMBNAIL_MAX_SIDE: u32 = 300;

/// Largest IFD0 (in pixels) the fallback will decode; bigger scans without previews are refused.
const FALLBACK_MAX_PIXELS: usize = 24_000_000;

/// An 8-bit RGB image.
#[derive(Clone, Debug)]
pub struct Rgb8 {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// Which stored image a rendering came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// IFD0 tag 0xC51A (or legacy 0xB4C1), at most 300 px.
    Thumbnail,
    /// IFD1, FlexColor's corrected preview.
    Preview,
    /// Decimated IFD0 with a per-channel stretch; no embedded preview was usable.
    Fallback,
}

/// Renders `path` for a request whose longest side is `max_side` pixels.
pub fn render(path: &Path, max_side: u32) -> Result<(Rgb8, Source)> {
    let mut t = TiffFile::open(path)?;
    let settings = stored_settings(&t, path);
    let setting = settings.current();
    let look = Look::of(setting);
    let scan = scan_size(&t, &settings);
    let (mut img, src) = render_rgb(&mut t, max_side, look)?;
    if look.gray {
        to_gray(&mut img);
    }
    // The whole scan, at any size, until here.
    if let Some(r) = setting.and_then(|s| scan?.crop_resized(s, img.width, img.height)) {
        img = cut(&img, r);
    }
    let img = orient(straighten(&img, look.skew), look.mirror, look.turns);
    Ok((img, src))
}

/// What the file's current setting asks of a rendering. Unreadable settings count as an
/// unturned color positive, as the app opens them with a default setting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    /// A gray Mode (B&W film).
    gray: bool,
    /// A negative film type: the fallback inverts the raw scan (the stored previews are
    /// already corrected).
    negative: bool,
    /// FlexColor's `Mirror` (left to right, first) and `Rotation` (quarter turns clockwise,
    /// after), as the app's `Orient` reads them.
    mirror: bool,
    turns: u8,
    /// Flexdrum's fine rotation in degrees (positive clockwise as shown), applied before the
    /// mirror and turns.
    skew: f32,
}

/// The setting key of Flexdrum's fine rotation (the app's `develop::SKEW_KEY`; a test checks
/// the app writes it). FlexColor's own keys have quarter turns only.
const SKEW_KEY: &str = "FlexdrumSkew";

/// The file's settings, none when they do not read.
fn stored_settings(t: &TiffFile, path: &Path) -> SettingsList {
    (t.ifds.first())
        .and_then(|ifd0| read_settings(t.order, ifd0, path).ok())
        .unwrap_or_default()
}

/// The stored scan's size and resolution, as the app reads them.
fn scan_size(t: &TiffFile, settings: &SettingsList) -> Option<ScanSize> {
    let ifd0 = t.ifds.first()?;
    let side = |tag| ifd0.uint(t.order, tag).map(|v| v as usize);
    let source = ifd0
        .get(tag::SOURCE_INFO)
        .and_then(|e| SourceInfo::decode(t.order, &e.bytes));
    Some(ScanSize::new(
        side(tag::IMAGE_WIDTH)?,
        side(tag::IMAGE_LENGTH)?,
        stored_dpi(settings, source.as_ref()),
    ))
}

/// Pixels `(x, y, w, h)` of `i`, which lie inside it.
fn cut(i: &Rgb8, (x, y, w, h): PixelCrop) -> Rgb8 {
    let rows = i.data.chunks_exact(i.width * 3).skip(y).take(h);
    Rgb8 {
        width: w,
        height: h,
        data: rows.flat_map(|r| &r[x * 3..(x + w) * 3]).copied().collect(),
    }
}

impl Look {
    fn of(s: Option<&ImageSetting>) -> Look {
        let Some(s) = s else {
            return Look::default();
        };
        let d = s.description.as_ref();
        Look {
            gray: s.correction.is_gray(),
            negative: s.correction.film_type.unwrap_or(0) != 0,
            mirror: d.and_then(|d| d.mirror).unwrap_or(false),
            turns: d.and_then(|d| d.rotation).unwrap_or(0).clamp(0, 3) as u8,
            skew: s
                .extra
                .get(SKEW_KEY)
                .and_then(|v| v.as_real())
                .map_or(0.0, |v| v as f32),
        }
    }
}

/// `i` mirrored left to right when asked, then turned `turns` quarter turns clockwise, as the
/// app's `Orient::image` does.
fn orient(i: Rgb8, mirror: bool, turns: u8) -> Rgb8 {
    let (w, h) = (i.width, i.height);
    let swap = turns % 2 == 1;
    let (ow, oh) = if swap { (h, w) } else { (w, h) };
    let mut data = vec![0u8; i.data.len()];
    for y in 0..h {
        for x in 0..w {
            let sx = if mirror { w - 1 - x } else { x };
            let (dx, dy) = match turns % 4 {
                0 => (x, y),
                1 => (h - 1 - y, x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let from = (y * w + sx) * 3;
            let to = (dy * ow + dx) * 3;
            data[to..to + 3].copy_from_slice(&i.data[from..from + 3]);
        }
    }
    Rgb8 {
        width: ow,
        height: oh,
        data,
    }
}

/// Below this a skew is not resampled for; larger ones are clamped. The app's
/// `straighten::MIN_SKEW_DEG` and `MAX_SKEW_DEG` (a test checks they agree).
const MIN_SKEW_DEG: f32 = 0.05;
const MAX_SKEW_DEG: f32 = 20.0;

fn is_skewed(deg: f32) -> bool {
    deg.is_finite() && deg.abs() >= MIN_SKEW_DEG
}

/// Size of `straighten`'s output for a `width` x `height` image: the largest upright picture
/// whose bounding box, turned by `deg`, is the image. The same sizes as the app's
/// `straighten::straightened_size` (a test checks they agree).
fn straightened_size(width: usize, height: usize, deg: f32) -> (usize, usize) {
    if !is_skewed(deg) {
        return (width, height);
    }
    let (w, h) = (width as f32, height as f32);
    let (s, c) = deg.abs().min(MAX_SKEW_DEG).to_radians().sin_cos();
    let det = c * c - s * s;
    let iw = ((w * c - h * s) / det).max(1.0);
    let ih = ((h * c - w * s) / det).max(1.0);
    (
        (iw.round() as usize).clamp(1, width),
        (ih.round() as usize).clamp(1, height),
    )
}

/// `i` turned back by `deg` about its center, with the upright picture cut out, as the app's
/// `straighten::straighten` does. Bilinear, not the app's bicubic: at preview size the
/// difference does not show, and this keeps the extensions small.
fn straighten(i: &Rgb8, deg: f32) -> Rgb8 {
    if !is_skewed(deg) || i.width < 2 || i.height < 2 {
        return i.clone();
    }
    let (ow, oh) = straightened_size(i.width, i.height, deg);
    let deg = deg.clamp(-MAX_SKEW_DEG, MAX_SKEW_DEG);
    let (s, c) = deg.to_radians().sin_cos();
    let (cx, cy) = (i.width as f32 / 2.0, i.height as f32 / 2.0);
    let (ocx, ocy) = (ow as f32 / 2.0, oh as f32 / 2.0);
    let (wmax, hmax) = (i.width as f32 - 1.0, i.height as f32 - 1.0);
    let mut data = Vec::with_capacity(ow * oh * 3);
    for y in 0..oh {
        let v = y as f32 + 0.5 - ocy;
        for x in 0..ow {
            let u = x as f32 + 0.5 - ocx;
            // The upright point (u, v) sits turned by deg in the source.
            let sx = (cx + u * c - v * s - 0.5).clamp(0.0, wmax);
            let sy = (cy + u * s + v * c - 0.5).clamp(0.0, hmax);
            let (x0, y0) = (sx as usize, sy as usize);
            let (x1, y1) = ((x0 + 1).min(i.width - 1), (y0 + 1).min(i.height - 1));
            let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
            let at = |x: usize, y: usize, ch: usize| f32::from(i.data[(y * i.width + x) * 3 + ch]);
            for ch in 0..3 {
                let top = at(x0, y0, ch) * (1.0 - fx) + at(x1, y0, ch) * fx;
                let bottom = at(x0, y1, ch) * (1.0 - fx) + at(x1, y1, ch) * fx;
                data.push((top * (1.0 - fy) + bottom * fy).round().min(255.0) as u8);
            }
        }
    }
    Rgb8 {
        width: ow,
        height: oh,
        data,
    }
}

/// `RGBToGray`'s weights, FlexColor's gray for Gray Modes; the same as the app's
/// `flexdrum_imaging::helpers::GRAY_FLEXCOLOR_WEIGHTS` (a test checks they agree). This crate
/// does not depend on flexdrum-imaging, to keep the extensions small.
const GRAY_WEIGHTS: [f32; 3] = [0.2125, 0.7154, 0.0721];

/// Makes every pixel gray with [`GRAY_WEIGHTS`].
fn to_gray(i: &mut Rgb8) {
    let [wr, wg, wb] = GRAY_WEIGHTS;
    for p in i.data.as_chunks_mut::<3>().0 {
        let [r, g, b] = p.map(f32::from);
        let v = (wr * r + wg * g + wb * b).round().min(255.0) as u8;
        *p = [v; 3];
    }
}

fn render_rgb(t: &mut TiffFile, max_side: u32, look: Look) -> Result<(Rgb8, Source)> {
    let ifd0 = t.ifds.first().ok_or_else(|| bad("no IFD0"))?.clone();
    let is_3f = [tag::THUMBNAIL, tag::THUMBNAIL_LEGACY, tag::SETTINGS_XML]
        .iter()
        .any(|&g| ifd0.get(g).is_some());
    if !is_3f {
        return Err(bad("not a 3F scan file"));
    }
    let order = t.order;
    let thumb = || thumbnail(order, &ifd0).map(|i| (i, Source::Thumbnail));
    if max_side <= THUMBNAIL_MAX_SIDE
        && let Some(r) = thumb()
    {
        return Ok(r);
    }
    if let Some(i) = corrected_preview(t) {
        return Ok((i, Source::Preview));
    }
    if let Some(r) = thumb() {
        return Ok(r);
    }
    let raw = fallback(t, max_side.max(THUMBNAIL_MAX_SIDE), look.negative)?;
    Ok((raw, Source::Fallback))
}

fn bad(msg: &str) -> Error {
    Error::Format(msg.into())
}

/// Decodes the thumbnail tag: u16 version, u16 width, u16 height, then RGB8 (version 2 and older
/// carry 20 more header bytes).
fn thumbnail(o: ByteOrder, ifd0: &Ifd) -> Option<Rgb8> {
    let e = ifd0
        .get(tag::THUMBNAIL)
        .or_else(|| ifd0.get(tag::THUMBNAIL_LEGACY))?;
    let b = &e.bytes;
    if b.len() < 6 {
        return None;
    }
    let version = o.read_u16(&b[0..2]);
    let (w, h) = (
        usize::from(o.read_u16(&b[2..4])),
        usize::from(o.read_u16(&b[4..6])),
    );
    let start = if version < 3 { 26 } else { 6 };
    let data = b.get(start..start + w * h * 3)?;
    (w > 0 && h > 0).then(|| Rgb8 {
        width: w,
        height: h,
        data: data.to_vec(),
    })
}

fn corrected_preview(t: &mut TiffFile) -> Option<Rgb8> {
    if t.ifds.len() < 2 {
        return None;
    }
    let p = t.read_pixels(1).ok()?;
    if p.samples != 3 || p.bits != 8 || p.width == 0 || p.height == 0 {
        return None;
    }
    Some(Rgb8 {
        width: p.width,
        height: p.height,
        data: p.data.iter().map(|&v| v.min(255) as u8).collect(),
    })
}

/// Box-decimates IFD0 to about `target` px, then stretches each channel between its 0.5 and
/// 99.5 percentile so a raw scan is viewable, inverted first for a `negative`. IFD0 holds
/// display-encoded values (gamma 2.0 or sqrt), so no transfer curve is applied. The per-channel
/// stretch also takes out most of a color negative's orange mask.
fn fallback(t: &mut TiffFile, target: u32, negative: bool) -> Result<Rgb8> {
    let (w, h) = {
        let ifd = &t.ifds[0];
        let o = t.order;
        (
            ifd.uint(o, tag::IMAGE_WIDTH).unwrap_or(0) as usize,
            ifd.uint(o, tag::IMAGE_LENGTH).unwrap_or(0) as usize,
        )
    };
    if w == 0 || h == 0 || w * h > FALLBACK_MAX_PIXELS {
        return Err(bad(
            "no embedded preview and the scan is too large to decode here",
        ));
    }
    let px = t.read_pixels(0)?;
    if px.samples != 3 || px.bits != 16 {
        return Err(bad("unsupported 3F image layout"));
    }
    let f = (px.width.max(px.height)).div_ceil(target as usize).max(1);
    let (ow, oh) = (px.width / f, px.height / f);
    if ow == 0 || oh == 0 {
        return Err(bad("empty image"));
    }
    let mut out = vec![0u16; ow * oh * 3];
    let n = (f * f) as u32;
    for y in 0..oh {
        for x in 0..ow {
            let mut sum = [0u32; 3];
            for dy in 0..f {
                let row = ((y * f + dy) * px.width + x * f) * 3;
                for dx in 0..f {
                    for c in 0..3 {
                        sum[c] += u32::from(px.data[row + dx * 3 + c]);
                    }
                }
            }
            for c in 0..3 {
                let v = (sum[c] / n) as u16;
                out[(y * ow + x) * 3 + c] = if negative { u16::MAX - v } else { v };
            }
        }
    }
    let mut bounds = [(0u16, 65535u16); 3];
    for (c, b) in bounds.iter_mut().enumerate() {
        let mut v: Vec<u16> = out.iter().skip(c).step_by(3).copied().collect();
        v.sort_unstable();
        *b = (
            v[v.len() * 5 / 1000],
            v[(v.len() * 995 / 1000).min(v.len() - 1)],
        );
    }
    let data = out
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let (lo, hi) = bounds[i % 3];
            let span = f32::from(hi.saturating_sub(lo).max(1));
            (f32::from(v.saturating_sub(lo)) / span * 255.0).min(255.0) as u8
        })
        .collect();
    Ok(Rgb8 {
        width: ow,
        height: oh,
        data,
    })
}

/// Rgb8 to opaque RGBA8.
fn to_rgba(i: &Rgb8) -> Vec<u8> {
    let mut v = Vec::with_capacity(i.width * i.height * 4);
    for p in i.data.as_chunks::<3>().0 {
        v.extend_from_slice(&[p[0], p[1], p[2], 255]);
    }
    v
}

/// C ABI behind the Swift extensions; see `include/flexdrum_quicklook.h`.
///
/// # Safety
/// `path` must be a NUL-terminated string and `out`, `width`, `height` valid for writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fdql_render(
    path: *const std::ffi::c_char,
    max_side: u32,
    out: *mut *mut u8,
    width: *mut u32,
    height: *mut u32,
) -> i32 {
    if path.is_null() || out.is_null() || width.is_null() || height.is_null() {
        return 1;
    }
    // SAFETY: the caller passes a NUL-terminated string.
    let Ok(path) = unsafe { std::ffi::CStr::from_ptr(path) }.to_str() else {
        return 1;
    };
    let result = std::panic::catch_unwind(|| render(Path::new(path), max_side));
    match result {
        Ok(Ok((img, _))) => {
            let rgba = to_rgba(&img).into_boxed_slice();
            // SAFETY: the pointers were checked above.
            unsafe {
                *width = img.width as u32;
                *height = img.height as u32;
                *out = Box::into_raw(rgba).cast::<u8>();
            }
            0
        }
        Ok(Err(e)) => {
            log::debug!("quicklook: {path}: {e}");
            2
        }
        Err(_) => 3,
    }
}

/// # Safety
/// `ptr` and `len` must come from a successful [`fdql_render`] and be freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fdql_free(ptr: *mut u8, len: usize) {
    if !ptr.is_null() {
        // SAFETY: fdql_render leaked a boxed slice of exactly this length.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fff_format::document::{SourceInfo, flexdrum_metadata};
    use fff_format::settings::{ImageCorrection, ImageDescription, ImageSetting};
    use fff_format::tiff::{self, Entry, IfdSpec, ty};
    use fff_format::{Flavor, Image, SaveOptions, ScanDocument};
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fdql-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    /// Writes a synthetic scan (a red-to-black ramp, no real film) as a 3F.
    fn synthetic_3f(path: &Path, w: usize, h: usize, flavor: Flavor) {
        synthetic_3f_with(path, w, h, flavor, ImageCorrection::positive());
    }

    /// As [`synthetic_3f`], with this correction. The preview is stored without gray conversion,
    /// as FlexColor stores it.
    fn synthetic_3f_with(path: &Path, w: usize, h: usize, flavor: Flavor, c: ImageCorrection) {
        synthetic_3f_setting(path, w, h, flavor, ImageSetting::new("Scan", c));
    }

    /// As [`synthetic_3f`], with this current setting.
    fn synthetic_3f_setting(path: &Path, w: usize, h: usize, flavor: Flavor, s: ImageSetting) {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = (x * 16383 / (w - 1)) as u16;
                img.row_mut(y)[x * 3..x * 3 + 3].copy_from_slice(&[v, v / 8, v / 8]);
            }
        }
        let doc = ScanDocument::new(
            img,
            3200.0,
            s,
            flexdrum_metadata(3200.0, "Flexdrum"),
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", "Flexdrum"),
        );
        let developer = |p: &Image, _: &ImageSetting, _: f32, _: f64| p.clone();
        doc.write_3f(path, flavor, SaveOptions::default(), &developer)
            .unwrap();
    }

    fn assert_reddish(i: &Rgb8) {
        let px = &i.data[(i.width - 1) * 3..(i.width - 1) * 3 + 3];
        assert!(px[0] > 200 && px[1] < 100 && px[2] < 100, "{px:?}");
        assert_eq!(i.data.len(), i.width * i.height * 3);
    }

    #[test]
    fn small_requests_use_the_thumbnail_tag() {
        let p = scratch("thumb.fff");
        synthetic_3f(&p, 1200, 800, Flavor::Flexdrum);
        let (i, src) = render(&p, 128).unwrap();
        assert_eq!(src, Source::Thumbnail);
        assert_eq!(i.width.max(i.height), 300);
        assert_eq!(i.width, 300);
        assert!((199..=200).contains(&i.height));
        assert_reddish(&i);
    }

    #[test]
    fn large_requests_use_the_corrected_preview() {
        let p = scratch("preview.fff");
        synthetic_3f(&p, 1200, 800, Flavor::Flexdrum);
        let (i, src) = render(&p, 1024).unwrap();
        assert_eq!(src, Source::Preview);
        assert!(i.width > 300);
        assert_reddish(&i);
    }

    #[test]
    fn flexcolor_flavor_files_render_too() {
        let p = scratch("flexcolor.fff");
        synthetic_3f(&p, 1200, 800, Flavor::FlexColor);
        for max in [128, 1024] {
            assert_reddish(&render(&p, max).unwrap().0);
        }
    }

    #[test]
    fn gray_mode_scans_render_gray() {
        for flavor in [Flavor::Flexdrum, Flavor::FlexColor] {
            let p = scratch(&format!("gray-{flavor:?}.fff"));
            synthetic_3f_with(&p, 1200, 800, flavor, ImageCorrection::bw_positive());
            for max in [128, 1024] {
                let (i, _) = render(&p, max).unwrap();
                assert!(
                    i.data
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .all(|p| p[0] == p[1] && p[1] == p[2]),
                    "{flavor:?} {max}"
                );
                // The red end of the ramp is the red weight of full scale, not white or black.
                let v = i.data[(i.width - 1) * 3];
                assert!((40..=80).contains(&v), "{flavor:?} {max}: {v}");
            }
        }
    }

    #[test]
    fn gray_weights_are_the_apps() {
        let w = flexdrum_imaging::helpers::GRAY_FLEXCOLOR_WEIGHTS;
        assert_eq!(GRAY_WEIGHTS, w.map(|v| v as f32));
    }

    #[test]
    fn rendering_is_fast() {
        let p = scratch("fast.fff");
        synthetic_3f(&p, 4000, 3000, Flavor::Flexdrum);
        let t = std::time::Instant::now();
        render(&p, 256).unwrap();
        assert!(t.elapsed().as_millis() < 250, "{:?}", t.elapsed());
    }

    #[test]
    fn without_previews_falls_back_to_a_stretched_decimation() {
        let p = scratch("bare.fff");
        let (w, h) = (900usize, 600usize);
        let o = ByteOrder::Big;
        let mut data = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let v = (10_000 + x * 20) as u16;
                data.extend([v, v / 2, v / 2].iter().flat_map(|v| o.u16(*v)));
            }
        }
        let spec = IfdSpec {
            width: w as u32,
            height: h as u32,
            bits: 16,
            samples: 3,
            photometric: 2,
            entries: vec![Entry::bytes(tag::SETTINGS_XML, ty::BYTE, vec![0; 8])],
            pixels: Box::new(move |out| out.write_all(&data)),
            rows_per_strip: None,
            planar_config: false,
            deflate: false,
            children: vec![],
        };
        tiff::write(&p, o, vec![spec]).unwrap();
        let (i, src) = render(&p, 200).unwrap();
        assert_eq!(src, Source::Fallback);
        assert!(i.width <= 300 && i.width >= 150);
        assert!(i.data[0] < 20 && i.data[(i.width - 1) * 3] > 235);
    }

    #[test]
    fn the_fallback_inverts_a_negative() {
        let p = scratch("bare-negative.fff");
        let (w, h) = (900usize, 600usize);
        let o = ByteOrder::Big;
        let mut data = Vec::new();
        for _ in 0..h {
            for x in 0..w {
                let v = (10_000 + x * 20) as u16;
                data.extend([v, v, v].iter().flat_map(|v| o.u16(*v)));
            }
        }
        let spec = IfdSpec {
            width: w as u32,
            height: h as u32,
            bits: 16,
            samples: 3,
            photometric: 2,
            entries: vec![Entry::bytes(tag::SETTINGS_XML, ty::BYTE, vec![0; 8])],
            pixels: Box::new(move |out| out.write_all(&data)),
            rows_per_strip: None,
            planar_config: false,
            deflate: false,
            children: vec![],
        };
        tiff::write(&p, o, vec![spec]).unwrap();
        let mut t = TiffFile::open(&p).unwrap();
        let i = fallback(&mut t, 300, true).unwrap();
        // The film's clear (bright) side is the print's dark side.
        assert!(i.data[0] > 235 && i.data[(i.width - 1) * 3] < 20);
    }

    /// A 3x2 image whose pixels are numbered 0..6 in the red channel.
    fn numbered() -> Rgb8 {
        Rgb8 {
            width: 3,
            height: 2,
            data: (0..6u8).flat_map(|v| [v, 0, 0]).collect(),
        }
    }

    fn reds(i: &Rgb8) -> Vec<u8> {
        i.data.iter().step_by(3).copied().collect()
    }

    #[test]
    fn orient_turns_and_mirrors_as_the_app_does() {
        // 0 1 2
        // 3 4 5
        assert_eq!(reds(&orient(numbered(), false, 0)), [0, 1, 2, 3, 4, 5]);
        let cw = orient(numbered(), false, 1);
        assert_eq!((cw.width, cw.height), (2, 3));
        assert_eq!(reds(&cw), [3, 0, 4, 1, 5, 2]);
        assert_eq!(reds(&orient(numbered(), false, 2)), [5, 4, 3, 2, 1, 0]);
        assert_eq!(reds(&orient(numbered(), false, 3)), [2, 5, 1, 4, 0, 3]);
        // Mirror first, then turn.
        assert_eq!(reds(&orient(numbered(), true, 0)), [2, 1, 0, 5, 4, 3]);
        assert_eq!(reds(&orient(numbered(), true, 1)), [5, 2, 4, 1, 3, 0]);
    }

    #[test]
    fn the_look_comes_from_the_current_setting() {
        let p = scratch("negative-turned.fff");
        synthetic_3f_with(
            &p,
            64,
            48,
            Flavor::Flexdrum,
            ImageCorrection::color_negative(),
        );
        let t = TiffFile::open(&p).unwrap();
        let look = Look::of(stored_settings(&t, &p).current());
        assert!(look.negative && !look.gray);
    }

    /// A positive setting turned and mirrored as asked, with an optional skew in the app's key.
    fn turned(turns: i64, mirror: bool, skew: f32) -> ImageSetting {
        let mut s = ImageSetting::new("Scan", ImageCorrection::positive());
        s.description = Some(ImageDescription {
            rotation: Some(turns),
            mirror: Some(mirror),
            ..Default::default()
        });
        if skew != 0.0 {
            flexdrum_imaging::develop::set_skew(&mut s, skew);
        }
        s
    }

    /// Mean of the red channel over a box given in fractions of the image.
    fn red_in(i: &Rgb8, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
        let (xs, ys) = (
            (x0 * i.width as f32) as usize..(x1 * i.width as f32) as usize,
            (y0 * i.height as f32) as usize..(y1 * i.height as f32) as usize,
        );
        let n = (xs.len() * ys.len()).max(1) as f32;
        let sum: u32 = ys
            .flat_map(|y| xs.clone().map(move |x| (y, x)))
            .map(|(y, x)| u32::from(i.data[(y * i.width + x) * 3]))
            .sum();
        sum as f32 / n
    }

    /// The stored previews are of the whole scan: only the crop shows, at every size, turned with
    /// the rest.
    #[test]
    fn renderings_show_only_the_crop() {
        for flavor in [Flavor::Flexdrum, Flavor::FlexColor] {
            let mut s = turned(1, false, 0.0);
            // The bright right quarter of the ramp.
            assert!(ScanSize::new(1200, 800, 3200.0).set_crop(&mut s, (900, 200, 300, 600)));
            if flavor == Flavor::Flexdrum {
                // Without its own resolution the crop is in the scan's.
                s.description.as_mut().unwrap().resolution = None;
            }
            let p = scratch(&format!("crop-{flavor:?}.fff"));
            synthetic_3f_setting(&p, 1200, 800, flavor, s);
            for max in [128, 1024] {
                let (i, _) = render(&p, max).unwrap();
                let aspect = i.width as f32 / i.height as f32;
                assert!((aspect - 2.0).abs() < 0.05, "{flavor:?} {max}: {aspect}");
                assert!(red_in(&i, 0.0, 0.0, 1.0, 0.1) > 180.0, "{flavor:?} {max}");
            }
        }
    }

    #[test]
    fn previews_are_turned_and_mirrored_as_the_setting_asks() {
        // The scan's ramp runs dark to red, left to right.
        for flavor in [Flavor::Flexdrum, Flavor::FlexColor] {
            for max in [128, 1024] {
                let cw = scratch(&format!("cw-{flavor:?}-{max}.fff"));
                synthetic_3f_setting(&cw, 1200, 800, flavor, turned(1, false, 0.0));
                let (i, _) = render(&cw, max).unwrap();
                assert!(i.height > i.width, "{flavor:?} {max}: not turned");
                // A quarter turn clockwise puts the scan's right edge at the bottom.
                let (top, bottom) = (
                    red_in(&i, 0.0, 0.0, 1.0, 0.1),
                    red_in(&i, 0.0, 0.9, 1.0, 1.0),
                );
                assert!(bottom > top + 150.0, "{flavor:?} {max}: {top} {bottom}");

                let m = scratch(&format!("mirror-{flavor:?}-{max}.fff"));
                synthetic_3f_setting(&m, 1200, 800, flavor, turned(0, true, 0.0));
                let (i, _) = render(&m, max).unwrap();
                assert!(i.width > i.height);
                let (left, right) = (
                    red_in(&i, 0.0, 0.0, 0.1, 1.0),
                    red_in(&i, 0.9, 0.0, 1.0, 1.0),
                );
                assert!(left > right + 150.0, "{flavor:?} {max}: {left} {right}");
            }
        }
    }

    #[test]
    fn skewed_scans_are_straightened_first() {
        let p = scratch("skewed.fff");
        synthetic_3f_setting(&p, 1200, 800, Flavor::Flexdrum, turned(1, false, 4.0));
        let t = TiffFile::open(&p).unwrap();
        let look = Look::of(stored_settings(&t, &p).current());
        assert_eq!((look.turns, look.mirror, look.skew), (1, false, 4.0));
        for max in [128, 1024] {
            let mut t = TiffFile::open(&p).unwrap();
            let (stored, _) = render_rgb(&mut t, max, look).unwrap();
            let (i, _) = render(&p, max).unwrap();
            let (sw, sh) = straightened_size(stored.width, stored.height, 4.0);
            assert!(sw < stored.width && sh < stored.height);
            // Cut, then turned a quarter.
            assert_eq!((i.width, i.height), (sh, sw), "{max}");
        }
    }

    #[test]
    fn straightening_matches_the_app() {
        use flexdrum_imaging::straighten as app;
        assert_eq!(
            (MIN_SKEW_DEG, MAX_SKEW_DEG),
            (app::MIN_SKEW_DEG, app::MAX_SKEW_DEG)
        );
        for (w, h) in [(300, 200), (200, 300), (596, 739), (40, 30)] {
            for deg in [
                -25.0,
                -7.5,
                -1.0,
                -0.04,
                0.0,
                0.05,
                0.3,
                3.0,
                19.9,
                f32::NAN,
            ] {
                assert_eq!(
                    straightened_size(w, h, deg),
                    app::straightened_size(w, h, deg),
                    "{w}x{h} {deg}"
                );
            }
        }
        // A smooth pattern, so bilinear and the app's bicubic agree closely.
        let (w, h) = (240usize, 160usize);
        let mut i = Rgb8 {
            width: w,
            height: h,
            data: Vec::with_capacity(w * h * 3),
        };
        for y in 0..h {
            for x in 0..w {
                i.data.extend([
                    (x * 255 / (w - 1)) as u8,
                    (y * 255 / (h - 1)) as u8,
                    ((x + y) * 255 / (w + h - 2)) as u8,
                ]);
            }
        }
        let wide = Image {
            width: w,
            height: h,
            data: i.data.iter().map(|&v| u16::from(v) << 6).collect(),
        };
        for deg in [-6.0f32, 2.5, 12.0] {
            let ours = straighten(&i, deg);
            let theirs = app::straighten(&wide, deg);
            assert_eq!((ours.width, ours.height), (theirs.width, theirs.height));
            let worst = ours
                .data
                .iter()
                .zip(&theirs.data)
                .map(|(&a, &b)| (i32::from(a) - i32::from(b >> 6)).abs())
                .max()
                .unwrap();
            assert!(worst <= 2, "{deg}: off by {worst}");
        }
    }

    #[test]
    fn plain_files_are_refused() {
        let p = scratch("plain.fff");
        std::fs::write(&p, b"not a tiff at all").unwrap();
        assert!(render(&p, 128).is_err());
        assert!(render(&scratch("missing.fff"), 128).is_err());
    }

    #[test]
    fn c_abi_round_trip() {
        let p = scratch("abi.fff");
        synthetic_3f(&p, 600, 400, Flavor::Flexdrum);
        let c = std::ffi::CString::new(p.to_str().unwrap()).unwrap();
        let (mut out, mut w, mut h) = (std::ptr::null_mut(), 0, 0);
        // SAFETY: valid C string and out pointers; the buffer is freed with its length.
        unsafe {
            assert_eq!(fdql_render(c.as_ptr(), 256, &mut out, &mut w, &mut h), 0);
            assert_eq!(w, 300);
            let px = std::slice::from_raw_parts(out, (w * h * 4) as usize);
            assert_eq!(px[3], 255);
            fdql_free(out, (w * h * 4) as usize);
            let bad = std::ffi::CString::new("/nonexistent/x.fff").unwrap();
            assert_ne!(fdql_render(bad.as_ptr(), 256, &mut out, &mut w, &mut h), 0);
        }
    }
}
