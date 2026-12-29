//! Turning documents into pixels on screen, off the UI thread.

use std::any::{Any, TypeId};
use std::sync::{Arc, Mutex, OnceLock};

use flexdrum_imaging::crop::{ScanSize, crop_key};
use flexdrum_imaging::cube_look;
use flexdrum_imaging::develop::{self, RepairKey};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::export::Format;
use flexdrum_imaging::icc::{
    ColorOptions, Conversion, DisplayProfile, Source, ViewAccuracy, ViewTransform,
};
use flexdrum_imaging::image::Image;
use flexdrum_imaging::repair::{FillCache, Marks, Mask, state};
use flexdrum_imaging::settings::{ImageSetting, ToPlist};
use flexdrum_imaging::sharpness::{FocusMap, Peaks, SoftRegion};
use flexdrum_imaging::tile::{self, SharedRepair};
use gpui_kit::RenderImage;

/// Every image handed to GPUI, so its GPU texture can be freed once the app lets go of it.
///
/// GPUI uploads a `RenderImage` into its texture atlas the first time it is painted and keeps
/// it there until `drop_image` is called; dropping the last `Arc` does not free it. A slider
/// drag makes a new view-sized image (about 17 MB) for every render, so without this each one
/// stayed on the GPU for the life of the window.
static LIVE_IMAGES: std::sync::Mutex<Vec<Arc<RenderImage>>> = std::sync::Mutex::new(Vec::new());

/// Wraps a frame as a GPUI image and registers it for [`free_unused_images`]. Every image the
/// app paints is made here (any thread).
pub fn new_image(frame: image::RgbaImage) -> Arc<RenderImage> {
    crate::perf::count(crate::perf::Work::Image);
    let img = Arc::new(RenderImage::new(vec![image::Frame::new(frame)]));
    LIVE_IMAGES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(img.clone());
    img
}

/// Images handed to GPUI and not freed yet (each may hold a GPU texture).
pub fn live_images() -> usize {
    LIVE_IMAGES.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// Frees the GPU textures of images nothing but the registry holds any more. Called at the
/// start of each workspace render: an image no one holds cannot be painted in this frame.
pub fn free_unused_images(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    let unused: Vec<Arc<RenderImage>> = {
        let mut live = LIVE_IMAGES.lock().unwrap_or_else(|e| e.into_inner());
        let (unused, kept) = std::mem::take(&mut *live)
            .into_iter()
            .partition(|img| Arc::strong_count(img) == 1);
        *live = kept;
        unused
    };
    for img in unused {
        cx.drop_image(img, Some(window));
    }
}

/// 14-bit RGB (gamma-encoded) to a GPUI BGRA image.
pub fn to_render_image(img: &Image) -> Arc<RenderImage> {
    new_image(to_bgra(img))
}

fn to_bgra(img: &Image) -> image::RgbaImage {
    let mut buf = image::RgbaImage::new(img.width as u32, img.height as u32);
    let raw: &mut [u8] = &mut buf;
    for (dst, src) in raw
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(img.data.as_chunks::<3>().0.iter())
    {
        dst[0] = (src[2].min(16383) >> 6) as u8;
        dst[1] = (src[1].min(16383) >> 6) as u8;
        dst[2] = (src[0].min(16383) >> 6) as u8;
        dst[3] = 255;
    }
    buf
}

/// How the viewer shows developed pixels. With a display profile, through the export's
/// conversion (scanner or sRGB source to the output space, as `format` applies `color`) and on
/// to the display in one pass ([`ViewTransform`]), so the screen shows what exports. Without one,
/// developed pixels go to the screen as they are (unmanaged, as before color management). The
/// histogram and clipping overlays count output-space values either way: what the export holds.
#[derive(Clone, Debug)]
pub struct ViewColor {
    pub color: ColorOptions,
    pub format: Format,
    /// None: the display is not color managed.
    pub display: Option<Arc<DisplayProfile>>,
    /// Table size of the one-pass transform to the display.
    pub accuracy: ViewAccuracy,
}

impl ViewColor {
    /// Unmanaged display; exports as `ColorOptions::default()` with the approximate profile.
    #[cfg(test)]
    pub fn unmanaged() -> ViewColor {
        ViewColor {
            color: ColorOptions {
                input: Some(Arc::new(flexdrum_imaging::icc::InputProfile::approximate())),
                ..ColorOptions::default()
            },
            format: Format::Tiff,
            display: None,
            accuracy: ViewAccuracy::default(),
        }
    }

    /// Changes whenever a render under this would look different.
    pub fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.color.rgb, self.color.gray, self.color.input().id()).hash(&mut h);
        (self.format.srgb_only(), self.format.has_gray()).hash(&mut h);
        self.display.as_ref().map(|d| d.id()).hash(&mut h);
        self.accuracy.hash(&mut h);
        h.finish()
    }

    /// The export's conversion for developed pixels from `source`.
    pub fn conversion(&self, source: Source, gray: bool) -> Option<Arc<Conversion>> {
        let c = self.format.color_options(Some(self.color.clone()), gray)?;
        c.conversion(source, gray)
            .map_err(|e| log::warn!("viewer color: {e}"))
            .ok()
    }

    /// The viewer's transform for developed pixels converted by `conv`; None when the display
    /// is not color managed (or its transform cannot be made).
    fn transform(&self, conv: Option<&Arc<Conversion>>) -> Option<Arc<ViewTransform>> {
        let (d, c) = self.display.as_ref().zip(conv)?;
        ViewTransform::new(c, d, self.accuracy)
            .map_err(|e| log::warn!("display profile {}: {e}", d.name()))
            .ok()
    }

    /// Developed pixels from `source` on screen, and what the histogram and clipping overlays
    /// need of them in the output space.
    pub fn show(&self, img: Image, source: Source, gray: bool) -> (Arc<RenderImage>, Output) {
        let conv = self.conversion(source, gray);
        let shown = match self.transform(conv.as_ref()) {
            Some(t) => view_image(&img, &t),
            None => to_render_image(&img),
        };
        (
            shown,
            Output {
                developed: img,
                conv,
            },
        )
    }

    /// Developed pixels from `source` as the viewer shows them.
    pub fn to_screen(&self, img: Image, source: Source, gray: bool) -> Arc<RenderImage> {
        match self.transform(self.conversion(source, gray).as_ref()) {
            Some(t) => view_image(&img, &t),
            None => to_render_image(&img),
        }
    }

    /// The reference picture of a match, with the scan's crop and turns (`setting`): clear where
    /// the reference does not reach.
    pub fn reference(
        &self,
        laid: &flexdrum_imaging::reference::Laid,
        setting: &ImageSetting,
        scan: flexdrum_imaging::crop::ScanSize,
    ) -> Arc<RenderImage> {
        let oriented = |img: &Image| develop::orient_image(img.clone(), setting, scan);
        let (picture, covered) = (oriented(&laid.picture), oriented(&laid.covered));
        let mut buf = match self.transform(self.conversion(Source::Srgb, false).as_ref()) {
            Some(t) => {
                let mut buf = image::RgbaImage::new(picture.width as u32, picture.height as u32);
                t.to_bgra(&picture, &mut buf);
                buf
            }
            None => to_bgra(&picture),
        };
        let raw: &mut [u8] = &mut buf;
        let covered = covered.data.as_chunks::<3>().0;
        for (px, c) in raw.as_chunks_mut::<4>().0.iter_mut().zip(covered) {
            // An edge pixel that straightening mixed with the black outside goes too.
            if c[0] < 16000 {
                *px = [0; 4];
            }
        }
        new_image(buf)
    }
}

/// A developed 14-bit image through the viewer's transform, as a GPUI BGRA image.
pub fn view_image(img: &Image, t: &ViewTransform) -> Arc<RenderImage> {
    let mut buf = image::RgbaImage::new(img.width as u32, img.height as u32);
    t.to_bgra(img, &mut buf);
    new_image(buf)
}

/// Pixels apart, each way, of the output-space sample the histogram counts: a 2400 px view
/// gives 240K pixels, plenty for [`BINS`] bins and a fraction of a full conversion's time.
pub const SAMPLE_STEP: usize = 4;

/// Every [`SAMPLE_STEP`]th pixel of `img` each way, from near the middle of each block.
pub fn subsample(img: &Image) -> Image {
    let (w, h) = (
        img.width.div_ceil(SAMPLE_STEP),
        img.height.div_ceil(SAMPLE_STEP),
    );
    let at = |i: usize, size: usize| (i * SAMPLE_STEP + 1).min(size - 1);
    let mut out = Image::new(w, h);
    for (y, row) in out.data.chunks_mut(w * 3).enumerate() {
        let sy = at(y, img.height);
        for (x, px) in row.chunks_mut(3).enumerate() {
            let i = (sy * img.width + at(x, img.width)) * 3;
            px.copy_from_slice(&img.data[i..i + 3]);
        }
    }
    out
}

/// Developed pixels and the conversion that takes them to the output space (what exports),
/// for the histogram and the clipping overlays to convert what they read.
pub struct Output {
    developed: Image,
    /// None: the pixels are in the output space already.
    conv: Option<Arc<Conversion>>,
}

impl Output {
    /// A [`subsample`] in the output space, for the histogram.
    pub fn sample(&self) -> Image {
        let mut sample = subsample(&self.developed);
        if let Some(c) = &self.conv {
            c.apply(&mut sample);
        }
        sample
    }

    /// Every pixel's clipping, converted when it is first asked for.
    pub fn clip(self) -> Arc<LazyClipMap> {
        Arc::new(LazyClipMap::new(self.developed, self.conv))
    }
}

/// Counts of the rendered (output-space) image, in [`BINS`] bins: one channel for a gray
/// image (whose three channels are equal), R, G and B otherwise.
#[derive(Clone, Debug)]
pub struct Histogram {
    pub channels: Vec<[u32; BINS]>,
    pub gray: bool,
}

pub const BINS: usize = 128;

/// What the histogram counts: the rendered image in the output space (what exports), or the
/// linear scan data before develop, to judge exposure and the film base.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistSource {
    #[default]
    Output,
    Raw,
}

impl Histogram {
    pub fn of(img: &Image, gray: bool) -> Histogram {
        Histogram::of_region(img, gray, (0.0, 0.0, 1.0, 1.0))
    }

    /// Counts of the part of `img` inside `rect` (x, y, width, height, each 0..1 of the image),
    /// at least one pixel.
    pub fn of_region(img: &Image, gray: bool, rect: (f32, f32, f32, f32)) -> Histogram {
        let n = if gray { 1 } else { 3 };
        let mut channels = vec![[0u32; BINS]; n];
        let span = |start: f32, len: f32, size: usize| {
            let a = ((start * size as f32).floor().max(0.0) as usize).min(size.saturating_sub(1));
            let b = (((start + len) * size as f32).ceil().max(0.0) as usize).clamp(a + 1, size);
            a..b
        };
        let (xs, ys) = (
            span(rect.0, rect.2, img.width),
            span(rect.1, rect.3, img.height),
        );
        for y in ys {
            let row = &img.data[(y * img.width + xs.start) * 3..(y * img.width + xs.end) * 3];
            for px in row.as_chunks::<3>().0 {
                for (c, bins) in channels.iter_mut().enumerate() {
                    bins[(usize::from(px[c].min(16383)) * BINS) >> 14] += 1;
                }
            }
        }
        Histogram { channels, gray }
    }

    /// Pixels counted (per channel).
    pub fn total(&self) -> u64 {
        self.channels
            .first()
            .map_or(0, |c| c.iter().map(|&n| u64::from(n)).sum())
    }

    /// Share of pixels at the very ends, per channel: (shadows, highlights).
    pub fn clipped(&self) -> (Vec<f32>, Vec<f32>) {
        self.channels
            .iter()
            .map(|c| {
                let total = c.iter().sum::<u32>().max(1) as f32;
                (c[0] as f32 / total, c[BINS - 1] as f32 / total)
            })
            .unzip()
    }
}

/// A rendered working copy: the picture, its histogram, and its clipping overlays, and the dust
/// mask overlay when the setting removes dust.
pub struct Rendered {
    pub image: Arc<RenderImage>,
    pub histogram: Arc<Histogram>,
    /// The picture's [`subsample`] in the output space, for the histogram of a crop.
    pub output: Arc<Image>,
    pub clipping: Clipping,
    pub dust: Option<DustOverlay>,
}

/// What a render of a document reads besides its pixels: the setting, the scan's dark noise
/// level (`ScanDocument::dark_std_dev`, so the screen matches the export) and dpi, the rendered
/// pixels' size over the full scan, and how the picture reaches the screen. The working copy
/// and the full-resolution tiles render from one; it derives the dust repair's key.
#[derive(Clone)]
pub struct RenderInput {
    pub setting: ImageSetting,
    pub dark: f32,
    pub dpi: f64,
    /// Scales the sharpening radius as FlexColor's on-screen preview does, and with `dpi`
    /// sizes the dust repair. 1 for tiles.
    pub scale: f32,
    pub color: ViewColor,
}

impl RenderInput {
    /// Of `doc` under `setting`, for pixels `scale` of the scan's size.
    pub fn new(doc: &ScanDocument, setting: ImageSetting, color: ViewColor, scale: f32) -> Self {
        RenderInput {
            setting,
            dark: doc.dark_std_dev(),
            dpi: doc.dpi,
            scale,
            color,
        }
    }

    /// The dust repair this render asks for, at the resolution of the pixels it renders; None
    /// when the setting repairs nothing.
    pub fn repair_key(&self) -> Option<RepairKey> {
        develop::repair_key(&self.setting, self.dpi * f64::from(self.scale))
    }

    /// The developed picture on screen, and what the histogram and the clipping overlays read
    /// of it ([`Output`]); the one step from developed pixels that the working copy and its
    /// tiles share.
    pub fn picture(&self, developed: Image, gray: bool) -> (Arc<RenderImage>, Output) {
        self.color
            .show(developed, develop::color_source(&self.setting), gray)
    }
}

/// Dust repairs of one open document, kept between renders so a change to a later stage
/// (Exposure, color, curves, orientation) does not find and repair dust again: the working
/// copy's, its draft's and the whole scan's that the tiles share, each by the image repaired and
/// the [`RepairKey`]. Clones share one cache; it is locked only to look up and keep, never
/// while a repair runs. A repair being made is shared too: a second caller asking for it waits
/// for the first one's instead of making it again (the whole scan's takes seconds and hundreds
/// of megabytes). Each image also keeps its fills ([`FillCache`]), so a dust edit refills only
/// the defects it touched. Only the viewer uses it: batch and export renders repair dust
/// themselves.
#[derive(Clone, Default)]
pub struct RepairCache {
    kept: Arc<Mutex<Vec<Repair>>>,
    fills: Arc<Mutex<Vec<KeptFills>>>,
}

/// An image and the fills kept for its repairs.
type KeptFills = (Arc<Image>, Arc<FillCache>);

/// A repair, made or being made: None in the cell when the setting repaired nothing.
type Made = Arc<OnceLock<Option<Arc<dyn Any + Send + Sync>>>>;

struct Repair {
    /// The image repaired; held so its identity cannot be reused by another image.
    image: Arc<Image>,
    key: RepairKey,
    /// What the repair is: a [`develop::Repaired`] of a working copy or a `tile::SharedRepair`
    /// of a scan.
    kind: TypeId,
    made: Made,
}

/// Repairs kept per image: the picture's and its "before"'s, and the detections they came from.
const REPAIRS_PER_IMAGE: usize = 4;
/// Images repaired: the working copy, its draft and the scan.
const IMAGES: usize = 3;
/// Repairs kept in all.
const REPAIRS: usize = IMAGES * REPAIRS_PER_IMAGE;

impl RepairCache {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Repair>> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The kept repair `key` asks of `image`, when it is made (not one still being made).
    pub fn get<T: Any + Send + Sync>(&self, image: &Arc<Image>, key: &RepairKey) -> Option<Arc<T>> {
        let made = self.find::<T>(&self.lock(), image, key)?;
        made.get()?.clone()?.downcast().ok()
    }

    fn find<T: Any>(&self, kept: &[Repair], image: &Arc<Image>, key: &RepairKey) -> Option<Made> {
        kept.iter()
            .find(|r| Arc::ptr_eq(&r.image, image) && r.key == *key && r.kind == TypeId::of::<T>())
            .map(|r| r.made.clone())
    }

    /// Keeps `made` as the repair `key` asks of `image`, in place of one kept, dropping the
    /// oldest beyond the limits.
    fn keep<T: Any>(
        &self,
        kept: &mut Vec<Repair>,
        image: &Arc<Image>,
        key: &RepairKey,
        made: Made,
    ) {
        let same = |r: &Repair| Arc::ptr_eq(&r.image, image);
        let kind = TypeId::of::<T>();
        kept.retain(|r| !(same(r) && r.key == *key && r.kind == kind));
        kept.push(Repair {
            image: image.clone(),
            key: key.clone(),
            kind,
            made,
        });
        if kept.iter().filter(|r| same(r)).count() > REPAIRS_PER_IMAGE {
            let oldest = kept.iter().position(same).expect("one of this image");
            kept.remove(oldest);
        }
        if kept.len() > REPAIRS {
            kept.remove(0);
        }
    }

    /// The repair `key` asks of `image`: the kept one, the one another caller is making (waited
    /// for), or `make`'s, then kept.
    pub fn get_or_make<T: Any + Send + Sync>(
        &self,
        image: &Arc<Image>,
        key: &RepairKey,
        make: impl FnOnce() -> Option<T>,
    ) -> Option<Arc<T>> {
        let made = {
            let mut kept = self.lock();
            match self.find::<T>(&kept, image, key) {
                Some(m) => m,
                None => {
                    let m = Made::default();
                    self.keep::<T>(&mut kept, image, key, m.clone());
                    m
                }
            }
        };
        let r = made.get_or_init(|| make().map(|t| Arc::new(t) as Arc<dyn Any + Send + Sync>));
        r.clone()?.downcast().ok()
    }

    /// What `setting`'s detector finds on `image` at `dpi`, kept under [`develop::detect_key`]:
    /// a brush stroke, a fill or a grain filter change reuses it.
    fn detection(
        &self,
        image: &Arc<Image>,
        setting: &ImageSetting,
        dpi: f64,
    ) -> Option<Arc<Marks>> {
        let key = develop::detect_key(setting, dpi)?;
        self.get_or_make(image, &key, || {
            #[cfg(test)]
            DETECTIONS.with(|n| n.set(n.get() + 1));
            develop::detection(image, setting, dpi)
        })
    }

    /// The fills kept for repairs of `image`, made when there are none.
    pub(crate) fn fills(&self, image: &Arc<Image>) -> Arc<FillCache> {
        let mut fills = self.fills.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, f)) = fills.iter().find(|(i, _)| Arc::ptr_eq(i, image)) {
            return f.clone();
        }
        let f = Arc::new(FillCache::default());
        fills.push((image.clone(), f.clone()));
        if fills.len() > IMAGES {
            fills.remove(0);
        }
        f
    }

    /// The repair of a working copy `view` under `setting` (`key` its [`RenderInput::repair_key`]),
    /// from its kept detection and fills.
    pub fn view_repair(
        &self,
        view: &Arc<Image>,
        setting: &ImageSetting,
        key: &RepairKey,
    ) -> Option<Arc<develop::Repaired>> {
        self.get_or_make(view, key, || {
            #[cfg(test)]
            DUST_REPAIRS.with(|n| n.set(n.get() + 1));
            let detected = self.detection(view, setting, key.dpi)?;
            develop::repair_detected(view, setting, key.dpi, &detected, Some(&self.fills(view)))
        })
    }

    /// The whole scan's repair under `setting` at `dpi` that its tiles share, from its kept
    /// detection and fills.
    pub fn scan_repair(
        &self,
        linear: &Arc<Image>,
        setting: &ImageSetting,
        dpi: f64,
    ) -> Option<Arc<SharedRepair>> {
        let key = develop::repair_key(setting, dpi)?;
        self.get_or_make(linear, &key, || {
            let detected = self.detection(linear, setting, dpi)?;
            let fills = self.fills(linear);
            tile::shared_repair_detected(linear, setting, dpi, &detected, Some(&fills))
        })
    }

    /// Keeps `repair` as the one `key` asks of `image`, replacing any kept: a repair of the
    /// working copy made from the whole scan's.
    pub fn put<T: Any + Send + Sync>(&self, image: &Arc<Image>, key: &RepairKey, repair: T) {
        let made = Made::new(OnceLock::from(Some(
            Arc::new(repair) as Arc<dyn Any + Send + Sync>
        )));
        self.keep::<T>(&mut self.lock(), image, key, made);
    }
}

#[cfg(test)]
thread_local! {
    /// Dust repairs run by [`render_view`] on this thread.
    static DUST_REPAIRS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Dust detections run by [`RepairCache`] on this thread.
    static DETECTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What the dust repair marked, drawn as FlexColor's `ShowDamage` did: dust green, scratches
/// yellow (and brushed marks magenta), transparent elsewhere; rejected spots get a dim red
/// outline. Marks are grown by a pixel so single-pixel specks show.
#[derive(Clone)]
pub struct DustOverlay {
    pub image: Arc<RenderImage>,
    /// The marks drawn, oriented as shown: what a click on a spot finds.
    pub mask: Arc<Mask>,
    /// Pixels the repair marked (before the growing), rejected spots left out.
    pub marked: usize,
    /// Detected spots, and the rejected ones, as the repair counted them
    /// ([`develop::Repaired::spots`]).
    pub spots: (usize, usize),
}

const GREEN: [u8; 4] = [0x20, 0xff, 0x20, 0xff]; // BGRA
const YELLOW: [u8; 4] = [0x00, 0xe6, 0xff, 0xff];
const MAGENTA: [u8; 4] = [0xff, 0x30, 0xf0, 0xff];
const DIM_RED: [u8; 4] = [0x30, 0x30, 0xa8, 0xff];

/// The overlay of `m`, the mask a repair counting `spots` used.
pub fn dust_overlay(m: Mask, spots: (usize, usize)) -> DustOverlay {
    DustOverlay {
        image: new_image(dust_rgba(&m)),
        marked: m
            .data
            .iter()
            .filter(|&&s| s != state::CLEAN && !state::rejected(s))
            .count(),
        spots,
        mask: Arc::new(m),
    }
}

/// The picture of [`dust_overlay`]. Only the marked pixels are visited: each colors itself and
/// its 8 neighbors, dust over brushed marks over scratches over rejected outlines.
pub fn dust_rgba(m: &Mask) -> image::RgbaImage {
    const COLORS: [[u8; 4]; 5] = [[0; 4], DIM_RED, YELLOW, MAGENTA, GREEN];
    let (w, h) = (m.width, m.height);
    let rank_of = |v: u8| match v {
        v if state::rejected(v) => 1,
        state::DUST | state::GROWN => 4,
        state::BRUSH => 3,
        _ => 2,
    };
    let mut rank = vec![0u8; w * h];
    let mut rejected = Vec::new();
    // Marks are sparse: skip clean words of 8 pixels at a time.
    for (n, word) in m.data.chunks(8).enumerate() {
        if word.iter().all(|&v| v == state::CLEAN) {
            continue;
        }
        for (k, &v) in word.iter().enumerate() {
            if v == state::CLEAN {
                continue;
            }
            let i = n * 8 + k;
            let r = rank_of(v);
            if r == 1 {
                rejected.push(i);
            }
            let (x, y) = (i % w, i / w);
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for o in &mut rank[yy * w + x.saturating_sub(1)..yy * w + (x + 2).min(w)] {
                    *o = (*o).max(r);
                }
            }
        }
    }
    // A rejected spot shows by its outline only, the film inside it left in view.
    for i in rejected {
        if rank[i] == 1 {
            rank[i] = 0;
        }
    }
    let mut buf = image::RgbaImage::new(w as u32, h as u32);
    {
        let raw: &mut [u8] = &mut buf;
        for (px, &r) in raw.as_chunks_mut::<4>().0.iter_mut().zip(&rank) {
            if r > 0 {
                *px = COLORS[usize::from(r)];
            }
        }
    }
    buf
}

/// A document's focus measurements: the [`FocusMap`] of its full-size scan and focus peaking on
/// the working copy's grid, both in film orientation. Measured once per document, off the UI
/// thread (`FocusMap::measure_peaks`); orientation and skew only change how it is drawn.
pub struct Focus {
    pub map: FocusMap,
    pub peaks: Peaks,
    /// The map's soft side, if any (`FocusMap::check`), in film orientation.
    pub soft: Option<SoftRegion>,
    /// Size of the scan measured, pixels.
    pub size: (usize, usize),
}

impl Focus {
    /// Measures `scan`, with peaking on the grid of its working copy `view`.
    pub fn measure(scan: &Image, view: &Image) -> Focus {
        let (map, peaks) = FocusMap::measure_peaks(scan, view.width, view.height);
        Focus {
            soft: map.check(),
            map,
            peaks,
            size: (scan.width, scan.height),
        }
    }
}

/// The focus map and peaking as drawn over the picture: oriented and straightened as the
/// document shows. The map tints tiles from red (soft) through yellow to green (as sharp as the
/// frame gets), leaving tiles without texture clear; peaking tints crisp edges magenta.
#[derive(Clone)]
pub struct FocusOverlay {
    /// [`focus_key`] of what this was drawn for.
    pub key: u64,
    pub map: Arc<RenderImage>,
    pub peaks: Arc<RenderImage>,
}

/// Changes whenever the overlay of `focus` under `setting` would look different.
pub fn focus_key(focus: &Arc<Focus>, setting: &ImageSetting) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (Arc::as_ptr(focus) as usize).hash(&mut h);
    flexdrum_imaging::orient::Orient::of_setting(setting)
        .code()
        .hash(&mut h);
    develop::skew(setting).to_bits().hash(&mut h);
    crop_key(setting).hash(&mut h);
    h.finish()
}

const PEAK: [u8; 4] = [0xff, 0x30, 0xff, 0xff]; // BGRA magenta
/// Opacity of the focus map's tint, over the dimmed gray picture ([`focus_backdrop`]).
const MAP_ALPHA: u8 = 0xa0;
/// Brightness of the gray picture under the focus map.
const BACKDROP_LEVEL: f32 = 0.45;

/// The shown picture as dimmed gray, drawn under the focus map so its tints read as the map,
/// not mixed with the picture's colors. None if `shown` has no pixels to read.
pub fn focus_backdrop(shown: &RenderImage) -> Option<Arc<RenderImage>> {
    let s = shown.size(0);
    let (w, h) = (i32::from(s.width) as u32, i32::from(s.height) as u32);
    let mut out = image::RgbaImage::new(w, h);
    let src = shown.as_bytes(0)?;
    let dst: &mut [u8] = &mut out;
    if src.len() != dst.len() {
        return None;
    }
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0)
    {
        // BGRA; Rec. 709 luma of the display values.
        let y = 0.0722 * f32::from(s[0]) + 0.7152 * f32::from(s[1]) + 0.2126 * f32::from(s[2]);
        let v = (y * BACKDROP_LEVEL) as u8;
        *d = [v, v, v, 0xff];
    }
    Some(new_image(out))
}

/// The focus map's colors from soft to sharp, for a legend: red, yellow, green as RGB.
pub const FOCUS_LEGEND: [u32; 3] = [0xff3030, 0xffff30, 0x00dc30];

/// Red (soft) through yellow to green (as sharp as the frame gets) for a relative sharpness.
fn focus_color(r: f32) -> [u8; 4] {
    // Relative sharpness at which the tint is red, yellow and green.
    let t = ((r - 0.4) / 0.5).clamp(0.0, 1.0);
    let (red, green) = if t < 0.5 {
        (255.0, 255.0 * t * 2.0)
    } else {
        (255.0 * (1.0 - t) * 2.0, 220.0)
    };
    [0x30, green as u8, red as u8, MAP_ALPHA]
}

/// Draws `focus` as `setting` shows the document (its crop, orientation and skew). `dpi` is the
/// scan's.
pub fn focus_overlay(focus: &Arc<Focus>, setting: &ImageSetting, dpi: f64) -> FocusOverlay {
    let (map, peaks) = (&focus.map, &focus.peaks);
    let (w, h) = (peaks.width, peaks.height);
    // Film-space layers in one image, turned the way the picture is: relative sharpness + 1
    // (0 = no texture), peaking, and full level where there is picture at all (straightening
    // leaves none at the corners).
    let mut layers = Image::new(w, h);
    let tile = map.tile as f32;
    let (sx, sy) = (
        focus.size.0 as f32 / w.max(1) as f32,
        focus.size.1 as f32 / h.max(1) as f32,
    );
    for y in 0..h {
        let row = ((y as f32 + 0.5) * sy / tile) as usize;
        for x in 0..w {
            let col = ((x as f32 + 0.5) * sx / tile) as usize;
            let rel = (col < map.cols && row < map.rows)
                .then(|| map.relative(col, row))
                .flatten();
            let i = (y * w + x) * 3;
            layers.data[i] = rel.map_or(0, |r| 1 + (r * 16382.0) as u16);
            layers.data[i + 1] = if peaks.get(x, y) { 16383 } else { 0 };
            layers.data[i + 2] = 16383;
        }
    }
    let scan = ScanSize::new(focus.size.0, focus.size.1, dpi);
    let shown = develop::orient_image(layers, setting, scan);
    let (ow, oh) = (shown.width as u32, shown.height as u32);
    let mut tint = image::RgbaImage::new(ow, oh);
    let mut edges = image::RgbaImage::new(ow, oh);
    {
        let (tint, edges): (&mut [u8], &mut [u8]) = (&mut tint, &mut edges);
        for ((src, t), e) in shown
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .zip(tint.as_chunks_mut::<4>().0)
            .zip(edges.as_chunks_mut::<4>().0)
        {
            if src[2] < 8192 {
                continue;
            }
            if src[0] > 0 {
                *t = focus_color(f32::from(src[0] - 1) / 16382.0);
            }
            if src[1] >= 8192 {
                *e = PEAK;
            }
        }
    }
    // Peaking one pixel thicker, so it reads at loupe scale.
    let thin = edges.clone();
    for y in 0..oh {
        for x in 0..ow {
            if thin.get_pixel(x, y)[3] == 0
                && [(0, 1), (2, 1), (1, 0), (1, 2)].iter().any(|&(dx, dy)| {
                    let (nx, ny) = ((x + dx).wrapping_sub(1), (y + dy).wrapping_sub(1));
                    nx < ow && ny < oh && thin.get_pixel(nx, ny)[3] != 0
                })
            {
                edges.put_pixel(x, y, image::Rgba(PEAK));
            }
        }
    }
    FocusOverlay {
        key: focus_key(focus, setting),
        map: new_image(tint),
        peaks: new_image(edges),
    }
}

/// Lightroom-style clipping overlays, drawn independently: blue where every channel is at
/// black, red where any channel is blown, transparent elsewhere.
///
/// Each overlay is a view-sized RGBA image, so only the ones switched on are made; the others
/// come from `map` when they are switched on. The map itself (a full conversion to the output
/// space) is made with the first overlay.
#[derive(Clone)]
pub struct Clipping {
    pub map: Arc<LazyClipMap>,
    pub shadows: Option<Arc<RenderImage>>,
    pub highlights: Option<Arc<RenderImage>>,
}

impl Clipping {
    /// The overlays `want` (shadows, highlights) asks for, made from `map`.
    pub fn new(map: Arc<LazyClipMap>, want: (bool, bool)) -> Clipping {
        // None when the pixels were forgotten meanwhile: still missing, the view renders again.
        let made = (want.0 || want.1).then(|| map.try_get()).flatten();
        let overlay = |on: bool, hi: bool| made.as_ref().filter(|_| on).map(|m| m.overlay(hi));
        Clipping {
            shadows: overlay(want.0, false),
            highlights: overlay(want.1, true),
            map,
        }
    }

    /// Whether an overlay `want` asks for has not been made yet.
    pub fn missing(&self, want: (bool, bool)) -> bool {
        (want.0 && self.shadows.is_none()) || (want.1 && self.highlights.is_none())
    }
}

/// A [`ClipMap`] of developed pixels, made on first use: it needs every pixel's exact
/// output-space value, a full conversion the viewer otherwise skips.
pub struct LazyClipMap {
    pending: Mutex<Option<(Image, Option<Arc<Conversion>>)>>,
    map: std::sync::OnceLock<Arc<ClipMap>>,
}

impl LazyClipMap {
    /// Of developed pixels that `conv` takes to the output space (None: they are in it).
    pub fn new(developed: Image, conv: Option<Arc<Conversion>>) -> LazyClipMap {
        LazyClipMap {
            pending: Mutex::new(Some((developed, conv))),
            map: std::sync::OnceLock::new(),
        }
    }

    /// The map, made now if it has not been; the developed pixels go once it is.
    pub fn get(&self) -> Arc<ClipMap> {
        self.try_get().expect("pixels kept until the map is made")
    }

    /// [`LazyClipMap::get`], or None when the pixels were let go ([`LazyClipMap::forget`])
    /// before the map was made.
    pub fn try_get(&self) -> Option<Arc<ClipMap>> {
        if let Some(m) = self.map.get() {
            return Some(m.clone());
        }
        // Held while the map is made, so a second caller waits for it.
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = self.map.get() {
            return Some(m.clone());
        }
        let (mut img, conv) = pending.take()?;
        if let Some(c) = conv {
            c.apply(&mut img);
        }
        Some(self.map.get_or_init(|| Arc::new(ClipMap::of(&img))).clone())
    }

    /// Lets go of the developed pixels if the map has not been made: it cannot be made after.
    pub fn forget(&self) {
        if self.map.get().is_none() {
            *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// Whether the map can no longer be made: [`LazyClipMap::forget`] let go of the pixels first.
    pub fn forgotten(&self) -> bool {
        self.map.get().is_none()
            && self
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_none()
    }
}

/// Which pixels of a rendered image are clipped, one byte each: [`CLIPPED_LO`], [`CLIPPED_HI`]
/// or 0.
pub struct ClipMap {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

const CLIPPED_LO: u8 = 1;
const CLIPPED_HI: u8 = 2;

impl ClipMap {
    pub fn of(img: &Image) -> ClipMap {
        let data = img
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|src| {
                if src.iter().any(|&v| v >= CLIP_HI) {
                    CLIPPED_HI
                } else if src.iter().all(|&v| v <= CLIP_LO) {
                    CLIPPED_LO
                } else {
                    0
                }
            })
            .collect();
        ClipMap {
            width: img.width as u32,
            height: img.height as u32,
            data,
        }
    }

    /// The highlights overlay (red where any channel is blown) or the shadows one (blue where
    /// every channel is at black), transparent elsewhere.
    pub fn overlay(&self, highlights: bool) -> Arc<RenderImage> {
        new_image(self.rgba(highlights))
    }

    /// Whether any pixel is clipped the way the highlights or the shadows overlay shows.
    pub fn any(&self, highlights: bool) -> bool {
        let mark = if highlights { CLIPPED_HI } else { CLIPPED_LO };
        self.data.contains(&mark)
    }

    /// The picture of [`ClipMap::overlay`].
    pub fn rgba(&self, highlights: bool) -> image::RgbaImage {
        let (mark, color) = if highlights {
            (CLIPPED_HI, RED)
        } else {
            (CLIPPED_LO, BLUE)
        };
        let mut buf = image::RgbaImage::new(self.width, self.height);
        let raw: &mut [u8] = &mut buf;
        for (px, &m) in raw.as_chunks_mut::<4>().0.iter_mut().zip(&self.data) {
            if m == mark {
                px.copy_from_slice(&color);
            }
        }
        buf
    }
}

/// Levels (of 16383) at or beyond which a channel counts as clipped.
const CLIP_LO: u16 = 48;
const CLIP_HI: u16 = 16383 - 48;

const RED: [u8; 4] = [0x30, 0x30, 0xff, 0xff]; // BGRA
const BLUE: [u8; 4] = [0xff, 0x70, 0x20, 0xff];

/// Both clipping overlays of a rendered image in the output space.
pub fn clipping_masks(img: &Image) -> Clipping {
    Clipping::new(Arc::new(LazyClipMap::new(img.clone(), None)), (true, true))
}

/// Develops the working copy `view` under `input`, oriented as its setting asks; the histogram
/// and clipping overlays are of the output space. `clip` (shadows, highlights) says which
/// clipping overlays to make now. The dust repair comes from `repairs` when it is kept there.
pub fn render_view(
    view: &Arc<Image>,
    input: &RenderInput,
    clip: (bool, bool),
    repairs: &RepairCache,
) -> Rendered {
    let repaired = input
        .repair_key()
        .and_then(|key| repairs.view_repair(view, &input.setting, &key));
    let d = develop::develop_repaired(
        view,
        repaired.as_deref(),
        &input.setting,
        input.dark,
        input.dpi,
        true,
        input.scale,
    );
    let (image, out) = input.picture(d.image, d.gray);
    let sample = out.sample();
    Rendered {
        image,
        histogram: Arc::new(Histogram::of(&sample, d.gray)),
        clipping: Clipping::new(out.clip(), clip),
        output: Arc::new(sample),
        dust: d
            .dust
            .zip(repaired.as_ref())
            .map(|(m, r)| dust_overlay(m, r.spots)),
    }
}

/// Whether a drag over `view` renders a smaller draft, `side` pixels on its long side (while a
/// slider is dragged the viewer renders a copy of the view at half the working size, 4x fewer
/// pixels to develop and upload, drawn scaled up in its place: `Performance::draft_side`); a
/// view no larger than one renders as is.
pub fn drafts(view: &Image, side: usize) -> bool {
    view.width.max(view.height) > side
}

/// How a slider drag renders its draft.
#[derive(Clone, Copy, Debug)]
pub struct Draft {
    /// The draft's long side, pixels.
    pub side: usize,
    /// Whether the draft repairs dust (the grain filter always runs). Only a drag that changes
    /// the repair asks for it: at this size the detector takes fine picture detail for dust, so
    /// the detail would go when a drag starts and come back when it ends.
    pub repair: bool,
}

/// The smaller copy of one open document's view that a slider drag renders, made once per
/// view and draft size.
#[derive(Clone, Default)]
pub struct ViewCache {
    /// The view the draft was made from, the draft's side, and the draft.
    draft: Option<(Arc<Image>, usize, Arc<Image>)>,
}

impl ViewCache {
    /// [`render_view`] of `view` under `input` or, with a `draft` (and a view that [`drafts`]
    /// at its side), of its copy that size at the matching scale, with dust repaired only when
    /// the draft asks for it. Returns the render and the cache to keep.
    pub fn render(
        mut self,
        view: &Arc<Image>,
        draft: Option<Draft>,
        input: &RenderInput,
        clip: (bool, bool),
        repairs: &RepairCache,
    ) -> (Rendered, ViewCache) {
        let Some(Draft { side, repair }) = draft.filter(|d| drafts(view, d.side)) else {
            return (render_view(view, input, clip, repairs), self);
        };
        let small = match &self.draft {
            Some((of, s, small)) if Arc::ptr_eq(of, view) && *s == side => small.clone(),
            _ => {
                let small = Arc::new(view.downscale(side));
                self.draft = Some((view.clone(), side, small.clone()));
                small
            }
        };
        let mut input = RenderInput {
            scale: input.scale * small.width as f32 / view.width.max(1) as f32,
            ..input.clone()
        };
        if !repair {
            input.setting = develop::leave_dust(input.setting);
        }
        (render_view(&small, &input, clip, repairs), self)
    }
}

/// A small picture of part of a rendered image: `rect` (x, y, w, h in 0..1 of `src`) turned by
/// `o` (as a crop's scan comes out against the screen), at most `max_side` pixels on the long
/// side. Nearest-neighbor sampling: it is a thumbnail.
pub fn crop_thumbnail(
    src: &RenderImage,
    rect: (f32, f32, f32, f32),
    skew: f32,
    o: crate::batch::Orient,
    max_side: u32,
) -> Option<Arc<RenderImage>> {
    let bytes = src.as_bytes(0)?;
    let size = src.size(0);
    let (sw, sh) = (i32::from(size.width) as f32, i32::from(size.height) as f32);
    let (x, y, w, h) = rect;
    if sw < 1.0 || sh < 1.0 || w <= 0.0 || h <= 0.0 {
        return None;
    }
    // The picture: the whole box, or the straightened picture inside a skewed one.
    let (iw, ih) = if skew == 0.0 {
        (w * sw, h * sh)
    } else {
        flexdrum_imaging::straighten::inner_size(w * sw, h * sh, skew)
    };
    let (s, c) = skew.to_radians().sin_cos();
    let (cx0, cy0) = ((x + w / 2.0) * sw, (y + h / 2.0) * sh);
    // Output size: the picture's pixel size, turned, scaled to fit.
    let (cw, ch) = o.size((iw, ih));
    let k = (max_side as f32 / cw.max(ch)).min(1.0);
    let (ow, oh) = (
        ((cw * k).round() as u32).max(1),
        ((ch * k).round() as u32).max(1),
    );
    let back = o.inverse();
    let stride = sw as usize * 4;
    let mut buf = image::RgbaImage::new(ow, oh);
    for (ox, oy, px) in buf.enumerate_pixels_mut() {
        let (u, v) = back.point(((ox as f32 + 0.5) / ow as f32, (oy as f32 + 0.5) / oh as f32));
        let (du, dv) = ((u - 0.5) * iw, (v - 0.5) * ih);
        let sx = (cx0 + du * c - dv * s).clamp(0.0, sw - 1.0) as usize;
        let sy = (cy0 + du * s + dv * c).clamp(0.0, sh - 1.0) as usize;
        let at = sy * stride + sx * 4;
        px.0.copy_from_slice(&bytes[at..at + 4]);
    }
    Some(new_image(buf))
}

/// `src` shrunk to at most `max_side` pixels on the long side, each pixel the average of the
/// source pixels it covers, so fine detail (a 1 px grid line) shows faint instead of aliasing
/// into a coarser false pattern, as sampling a large image down on the GPU does.
pub fn box_thumbnail(src: &RenderImage, max_side: u32) -> Option<Arc<RenderImage>> {
    let bytes = src.as_bytes(0)?;
    let size = src.size(0);
    let (sw, sh) = (
        i32::from(size.width) as usize,
        i32::from(size.height) as usize,
    );
    if sw == 0 || sh == 0 {
        return None;
    }
    let k = (max_side as f64 / sw.max(sh) as f64).min(1.0);
    let (ow, oh) = (
        ((sw as f64 * k).round() as usize).max(1),
        ((sh as f64 * k).round() as usize).max(1),
    );
    let mut buf = image::RgbaImage::new(ow as u32, oh as u32);
    let raw: &mut [u8] = &mut buf;
    flexdrum_pool::map(raw.chunks_mut(ow * 4).enumerate(), |(oy, row)| {
        let y0 = oy * sh / oh;
        let y1 = ((oy + 1) * sh / oh).max(y0 + 1);
        for (ox, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x0 = ox * sw / ow;
            let x1 = ((ox + 1) * sw / ow).max(x0 + 1);
            // Sums over slices of whole rows, narrow enough for SIMD: a box is far under the
            // 16 million pixels that fill 32 bits.
            let mut acc = [0u32; 4];
            for y in y0..y1 {
                let line = &bytes[(y * sw + x0) * 4..(y * sw + x1) * 4];
                for p in line.as_chunks::<4>().0 {
                    for (a, &v) in acc.iter_mut().zip(p) {
                        *a += u32::from(v);
                    }
                }
            }
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            *px = acc.map(|v| ((v + n / 2) / n) as u8);
        }
    });
    Some(new_image(buf))
}

/// Mixed into the render key of a draft, so the full-size render on release is not taken
/// for one already done.
const DRAFT_KEY: u64 = 0x9e37_79b9_7f4a_7c15;

/// Mixed into the render key of a picture that shows without its LUT.
const MISSING_LUT_KEY: u64 = 0xc2b2_ae3d_27d4_eb4f;

/// Render key of a view: the setting, the view color, whether it is a half-size draft and whether
/// its LUT is missing.
/// The renderer and the UI state dump both use it, so they agree on what "fresh" means.
pub fn view_key(setting: &ImageSetting, color: &ViewColor, draft: bool) -> u64 {
    let draft = if draft { DRAFT_KEY } else { 0 };
    // Loading the file changes the picture and not its setting.
    let lut = if cube_look::missing(setting).is_some() {
        MISSING_LUT_KEY
    } else {
        0
    };
    setting_key(setting) ^ color.key() ^ draft ^ lut
}

/// Cache key for a rendered setting: the setting's serialized form.
pub fn setting_key(setting: &ImageSetting) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut xml = Vec::new();
    let _ = setting.to_plist().to_writer_xml(&mut xml);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    xml.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::ScanDocumentExt;

    /// A draft and the full-size render of the same view have different keys, and the key
    /// follows the setting and the view color.
    #[test]
    fn view_key_tells_drafts_settings_and_colors_apart() {
        let (s, color) = (ImageSetting::default(), ViewColor::unmanaged());
        let full = view_key(&s, &color, false);
        assert_eq!(full, view_key(&s, &color, false));
        assert_ne!(full, view_key(&s, &color, true));
        let managed = ViewColor {
            display: Some(p3_display()),
            ..ViewColor::unmanaged()
        };
        assert_ne!(full, view_key(&s, &managed, false));
        assert_eq!(full, setting_key(&s) ^ color.key());
    }

    /// The setting reaches the viewer's transform and changes the render key, so a change
    /// re-renders the view (and its tiles, which follow the render's key).
    #[test]
    fn view_accuracy_reaches_the_transform_and_the_render_key() {
        let standard = ViewColor {
            display: Some(p3_display()),
            ..ViewColor::unmanaged()
        };
        let high = ViewColor {
            accuracy: ViewAccuracy::High,
            ..standard.clone()
        };
        assert_ne!(standard.key(), high.key());
        let grid = |v: &ViewColor| {
            let conv = v.conversion(Source::Scanner, false);
            v.transform(conv.as_ref()).unwrap().grid_points()
        };
        assert_eq!(grid(&standard), Some(65));
        assert_eq!(grid(&high), Some(97));
    }

    #[test]
    fn box_thumbnail_averages_fine_lines_instead_of_aliasing() {
        // A white 1 px line every 16 px on black, shrunk 16x: every output pixel is the same
        // faint gray, not some black and some white.
        let mut src = image::RgbaImage::new(320, 160);
        for (x, _, px) in src.enumerate_pixels_mut() {
            let v = if x % 16 == 0 { 255 } else { 0 };
            px.0 = [v, v, v, 255];
        }
        let t = box_thumbnail(&RenderImage::new(vec![image::Frame::new(src)]), 20).unwrap();
        let size = t.size(0);
        assert_eq!((i32::from(size.width), i32::from(size.height)), (20, 10));
        let px = t.as_bytes(0).unwrap();
        assert!(
            px.chunks(4).all(|p| p == [16, 16, 16, 255]),
            "{:?}",
            &px[..8]
        );
    }

    #[test]
    fn dust_overlay_grows_marks_and_colors_scratches() {
        let mut m = Mask::new(5, 5);
        m.data[12] = state::DUST;
        m.data[0] = state::SCRATCH;
        m.data[24] = state::BRUSH;
        let spots = flexdrum_imaging::dust_edits::count_spots(&m);
        let o = dust_overlay(m, spots);
        assert_eq!(o.marked, 3);
        let px = o.image.as_bytes(0).unwrap();
        let at = |x: usize, y: usize| &px[(y * 5 + x) * 4..(y * 5 + x) * 4 + 4];
        assert_eq!(
            (at(2, 2), at(1, 1), at(3, 3)),
            (&GREEN[..], &GREEN[..], &GREEN[..])
        );
        assert_eq!(at(0, 0), &YELLOW[..]);
        assert_eq!(at(4, 4), &MAGENTA[..]);
        assert_eq!(at(4, 0)[3], 0);
        assert_eq!(o.spots, (2, 0));
    }

    #[test]
    fn dust_overlay_outlines_rejected_spots() {
        let mut m = Mask::new(7, 7);
        m.data[3 * 7 + 3] = state::DUST | state::REJECTED;
        m.data[3 * 7 + 4] = state::GROWN | state::REJECTED;
        let spots = flexdrum_imaging::dust_edits::count_spots(&m);
        let o = dust_overlay(m, spots);
        assert_eq!((o.marked, o.spots), (0, (0, 1)));
        let px = o.image.as_bytes(0).unwrap();
        let at = |x: usize, y: usize| &px[(y * 7 + x) * 4..(y * 7 + x) * 4 + 4];
        assert_eq!(at(3, 3)[3], 0, "the film inside shows");
        assert_eq!(at(2, 2), &DIM_RED[..]);
        assert_eq!(at(5, 4), &DIM_RED[..]);
        assert_eq!(at(0, 0)[3], 0);
    }

    /// Random 6-pixel blocks, the right half blurred.
    fn half_soft(w: usize, h: usize) -> Image {
        let v = |x: usize, y: usize| {
            let k = ((x / 6) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ ((y / 6) as u64).wrapping_mul(0xC2B2_AE3D);
            1500 + ((k ^ (k >> 29)) % 12000) as u16
        };
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let px = if x < w / 2 {
                    v(x, y)
                } else {
                    // A 7x7 box blur.
                    let mut sum = 0u32;
                    for yy in y.saturating_sub(3)..(y + 4).min(h) {
                        for xx in x.saturating_sub(3)..(x + 4).min(w) {
                            sum += u32::from(v(xx, yy));
                        }
                    }
                    let n = ((y + 4).min(h) - y.saturating_sub(3))
                        * ((x + 4).min(w) - x.saturating_sub(3));
                    (sum / n as u32) as u16
                };
                img.data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[px; 3]);
            }
        }
        img
    }

    #[test]
    fn focus_overlay_tints_soft_tiles_and_follows_the_orientation() {
        let scan = half_soft(768, 512);
        let view = scan.downscale(384);
        let focus = Arc::new(Focus::measure(&scan, &view));
        let at = |img: &RenderImage, x: usize, y: usize| {
            let b = img.as_bytes(0).unwrap();
            let w = i32::from(img.size(0).width) as usize;
            [
                b[(y * w + x) * 4],
                b[(y * w + x) * 4 + 1],
                b[(y * w + x) * 4 + 2],
                b[(y * w + x) * 4 + 3],
            ]
        };
        let upright = ImageSetting::default();
        let o = focus_overlay(&focus, &upright, 0.0);
        let s = o.map.size(0);
        assert_eq!((i32::from(s.width), i32::from(s.height)), (384, 256));
        // Sharp on the left (green), soft on the right (red); peaking on the left only.
        let (left, right) = (at(&o.map, 60, 128), at(&o.map, 330, 128));
        assert!(left[1] > 150 && left[2] < 100, "{left:?}");
        assert!(right[2] > 200 && right[1] < 100, "{right:?}");
        let peaks = |img: &RenderImage, x0: usize, x1: usize| {
            (x0..x1)
                .flat_map(|x| (0..256).map(move |y| (x, y)))
                .filter(|&(x, y)| at(img, x, y)[3] > 0)
                .count()
        };
        let (sharp, soft) = (peaks(&o.peaks, 0, 150), peaks(&o.peaks, 230, 384));
        assert!(sharp > 1000 && soft * 50 < sharp, "{sharp} {soft}");
        // Turned a quarter right, the soft side is at the bottom.
        let turned = flexdrum_imaging::orient::Orient::IDENTITY
            .rotated(1)
            .apply_to(upright.clone());
        let t = focus_overlay(&focus, &turned, 0.0);
        assert_ne!(t.key, o.key);
        let s = t.map.size(0);
        assert_eq!((i32::from(s.width), i32::from(s.height)), (256, 384));
        let (top, bottom) = (at(&t.map, 128, 60), at(&t.map, 128, 330));
        assert!(top[1] > 150 && bottom[2] > 200, "{top:?} {bottom:?}");
    }

    #[test]
    fn clipping_marks_blown_and_blocked_pixels() {
        let img = Image {
            width: 3,
            height: 1,
            data: vec![16383, 9000, 9000, 0, 10, 20, 8000, 8000, 8000],
        };
        let m = clipping_masks(&img);
        let (lo, hi) = (
            m.shadows.as_ref().unwrap().as_bytes(0).unwrap(),
            m.highlights.as_ref().unwrap().as_bytes(0).unwrap(),
        );
        assert_eq!(&hi[0..4], &RED);
        assert_eq!(&lo[4..8], &BLUE);
        assert_eq!((lo[3], hi[7], lo[11], hi[11]), (0, 0, 0, 0));
    }

    #[test]
    fn crop_thumbnails_take_the_crop_and_turn_it() {
        use crate::batch::Orient;
        // 4 x 2: the left half is pixel value 10, the right half 200 (in every byte).
        let mut buf = image::RgbaImage::new(4, 2);
        for (x, _, px) in buf.enumerate_pixels_mut() {
            px.0 = [if x < 2 { 10 } else { 200 }; 4];
        }
        let src = RenderImage::new(vec![image::Frame::new(buf)]);
        let right = crop_thumbnail(&src, (0.5, 0.0, 0.5, 1.0), 0.0, Orient::IDENTITY, 64).unwrap();
        assert_eq!(i32::from(right.size(0).width), 2);
        assert!(right.as_bytes(0).unwrap().iter().all(|&b| b == 200));
        // The whole image turned a quarter: 2 wide, 4 tall, the left half now on top.
        let o = Orient {
            turns: 1,
            mirror: false,
        };
        let t = crop_thumbnail(&src, (0.0, 0.0, 1.0, 1.0), 0.0, o, 64).unwrap();
        let s = t.size(0);
        assert_eq!((i32::from(s.width), i32::from(s.height)), (2, 4));
        let b = t.as_bytes(0).unwrap();
        assert_eq!((b[0], b[b.len() - 1]), (10, 200));
        // Scaled down to fit.
        let small = crop_thumbnail(&src, (0.0, 0.0, 1.0, 1.0), 0.0, Orient::IDENTITY, 2).unwrap();
        assert_eq!(i32::from(small.size(0).width), 2);
    }

    use flexdrum_imaging::document::{ExportOptions, ScanDocument, SourceInfo};
    use flexdrum_imaging::icc::{
        DisplayTransform, GrayOutput, InputProfile, OutputSpace, exact_display_rgb,
    };
    use flexdrum_imaging::settings::ImageSetting;
    use flexdrum_imaging::workflow::{EngineKind, Film, default_setting};

    /// What a render of a scan of `dpi` under `setting` reads.
    fn render_input(
        setting: &ImageSetting,
        dark: f32,
        dpi: f64,
        scale: f32,
        color: &ViewColor,
    ) -> RenderInput {
        RenderInput {
            setting: setting.clone(),
            dark,
            dpi,
            scale,
            color: color.clone(),
        }
    }

    /// A smooth synthetic scan, small enough that the view is the scan itself.
    fn scan(w: usize, h: usize, setting: impl FnOnce(&Image) -> ImageSetting) -> ScanDocument {
        let mut img = Image::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                let bump = (-((u - 0.5).powi(2) + (v - 0.5).powi(2)) * 8.0).exp();
                let p = [
                    0.05 + 0.6 * u + 0.2 * bump,
                    0.05 + 0.5 * v + 0.3 * bump,
                    0.1 + 0.3 * (1.0 - u) + 0.2 * bump,
                ];
                for c in 0..3 {
                    img.data[(y * w + x) * 3 + c] = (p[c] * 16383.0) as u16;
                }
            }
        }
        let meta = flexdrum_imaging::settings::ScanMetadata {
            format_version: 1,
            encoding: flexdrum_imaging::document::ENCODING_SQRT16.into(),
            dpi: 3200.0,
            software: flexdrum_imaging::document::SOFTWARE.into(),
            scanner: Some("Flextight 848".into()),
            serial: None,
            frame_name: Some("60x60".into()),
            take: Some(1),
            field_width_cm: Some(6.344),
            integration_time: None,
            dark_std_dev: Some(2.0),
            white_target: Some(17406.0),
            extra: Default::default(),
        };
        let setting = setting(&img);
        ScanDocument::new(
            img,
            3200.0,
            setting,
            meta,
            SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", flexdrum_imaging::document::SOFTWARE),
        )
    }

    fn p3_display() -> Arc<DisplayProfile> {
        let icc = flexdrum_imaging::icc::output_profile(OutputSpace::DisplayP3).unwrap();
        Arc::new(DisplayProfile::from_icc(icc.to_vec()).unwrap())
    }

    /// What you see is what exports: the viewer's pixels are the 16-bit TIFF export's pixels,
    /// read back with their embedded profile and converted to the display, for the classic
    /// engine (scanner source), the Print engine (sRGB source) and gray. Where the viewer joins
    /// the conversions into one pass (RGB exports converted to another space), within one 8-bit
    /// level of an exact conversion of the export; elsewhere exactly what the display transform
    /// makes of it.
    #[test]
    fn viewer_pixels_are_the_export_converted_to_the_display() {
        let dir = std::env::temp_dir().join(format!("fd-viewcolor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let print = |img: &Image| {
            develop::fit(
                default_setting(Film::ColorNegative),
                EngineKind::Print,
                img,
                true,
            )
            .unwrap()
        };
        let docs: [(&str, ScanDocument); 3] = [
            ("classic", scan(96, 64, |_| default_setting(Film::Positive))),
            ("print", scan(96, 64, print)),
            ("gray", scan(96, 64, |_| default_setting(Film::BwPositive))),
        ];
        for (name, doc) in docs {
            for (rgb, display) in [
                (OutputSpace::AdobeRgb, p3_display()),
                (OutputSpace::Srgb, DisplayProfile::srgb()),
                (OutputSpace::Unconverted, p3_display()),
            ] {
                let color = ColorOptions {
                    rgb,
                    gray: GrayOutput::Gamma22,
                    input: Some(Arc::new(InputProfile::approximate())),
                };
                let path = dir.join(format!("{name}-{rgb:?}.tif"));
                let opts = ExportOptions {
                    compress: false,
                    color: Some(color.clone()),
                    ..ExportOptions::default()
                };
                doc.export_tiff_with(&path, 16, &opts).unwrap();
                let mut t = flexdrum_imaging::tiff::TiffFile::open(&path).unwrap();
                let icc = t.ifds[0]
                    .get(flexdrum_imaging::tiff::tag::ICC_PROFILE)
                    .unwrap()
                    .bytes
                    .clone();
                let px = t.read_pixels(0).unwrap();
                let samples: Vec<[u16; 3]> = match px.samples {
                    1 => px.data.iter().map(|&v| [v; 3]).collect(),
                    _ => px.data.as_chunks::<3>().0.to_vec(),
                };
                let gray = px.samples == 1;
                let view_color = ViewColor {
                    color,
                    format: Format::Tiff,
                    display: Some(display.clone()),
                    accuracy: ViewAccuracy::default(),
                };
                let conv = view_color
                    .conversion(develop::color_source(&doc.current()), gray)
                    .unwrap();
                let joined = !gray
                    && ViewTransform::new(&conv, &display, ViewAccuracy::default())
                        .unwrap()
                        .is_joined();
                let mut want = vec![[0u8; 3]; samples.len()];
                if joined {
                    let export = Image::from_interleaved(
                        samples.len(),
                        samples.iter().flat_map(|p| p.map(|v| v >> 2)).collect(),
                    );
                    want = exact_display_rgb(&icc, &display, &export).unwrap();
                } else {
                    DisplayTransform::new(&icc, &display)
                        .unwrap()
                        .convert16(&samples, &mut want);
                }

                let r = render_view(
                    &doc.image.load().unwrap(),
                    &render_input(
                        &doc.current(),
                        doc.dark_std_dev(),
                        doc.dpi,
                        1.0,
                        &view_color,
                    ),
                    (false, false),
                    &RepairCache::default(),
                );
                let got = r.image.as_bytes(0).unwrap();
                assert_eq!(got.len(), want.len() * 4);
                let tolerance = u8::from(joined);
                for (i, (g, w)) in got.chunks(4).zip(&want).enumerate() {
                    let off = [g[2], g[1], g[0]]
                        .into_iter()
                        .zip(*w)
                        .map(|(a, b)| a.abs_diff(b))
                        .max();
                    assert!(
                        off.unwrap() <= tolerance,
                        "{name} {rgb:?} pixel {i}: {g:?} for {w:?}"
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With color management of the display off the viewer shows developed pixels as before;
    /// the histogram counts the export's values either way.
    #[test]
    fn unmanaged_display_shows_developed_pixels_and_the_histogram_follows_the_export() {
        let doc = scan(64, 48, |_| default_setting(Film::Positive));
        let mut color = ViewColor::unmanaged();
        color.color.rgb = OutputSpace::ProPhoto;
        let s = doc.current();
        let r = render_view(
            &doc.image.load().unwrap(),
            &render_input(&s, 2.0, doc.dpi, 1.0, &color),
            (false, false),
            &RepairCache::default(),
        );
        let developed =
            develop::develop_scaled(&doc.image.load().unwrap(), &s, 2.0, doc.dpi, true, 1.0).image;
        assert_eq!(
            r.image.as_bytes(0).unwrap(),
            to_render_image(&developed).as_bytes(0).unwrap()
        );
        let mut out = developed.clone();
        color
            .conversion(develop::color_source(&s), false)
            .unwrap()
            .apply(&mut out);
        assert_eq!(
            r.histogram.channels,
            Histogram::of(&subsample(&out), false).channels
        );
        assert_ne!(
            r.histogram.channels,
            Histogram::of(&subsample(&developed), false).channels
        );
        // The key tells managed from unmanaged and one display from another.
        let mut managed = color.clone();
        managed.display = Some(DisplayProfile::srgb());
        let mut p3 = color.clone();
        p3.display = Some(p3_display());
        assert_ne!(color.key(), managed.key());
        assert_ne!(managed.key(), p3.key());
    }

    /// Render time of a full-size view (2400 x 1600) before and after color management. Run
    /// with `cargo test --release -p flexdrum view_render_time -- --ignored --nocapture`;
    /// `FLEXDRUM_INPUT_PROFILE` picks the scanner profile.
    #[test]
    #[ignore]
    fn view_render_time() {
        use std::time::Instant;
        let doc = scan(2400, 1600, |_| default_setting(Film::Positive));
        let s = doc.current();
        let input = InputProfile::default_848();
        eprintln!("input profile: {}", input.name());
        // Median and fastest of 15 runs: other work on the machine skews a mean.
        let time = |label: &str, f: &dyn Fn()| {
            f();
            let mut ms: Vec<f64> = (0..15)
                .map(|_| {
                    let t = Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            eprintln!("{label}: median {:.1} ms, min {:.1} ms", ms[7], ms[0]);
        };
        time("develop only", &|| {
            develop::develop_scaled(&doc.image.load().unwrap(), &s, 2.0, doc.dpi, true, 1.0);
        });
        time("before (develop, upload, histogram, clipping)", &|| {
            let d =
                develop::develop_scaled(&doc.image.load().unwrap(), &s, 2.0, doc.dpi, true, 1.0);
            let _ = to_render_image(&d.image);
            let _ = Histogram::of(&d.image, d.gray);
            let _ = clipping_masks(&d.image);
        });
        let with = |display: Option<Arc<DisplayProfile>>| ViewColor {
            color: ColorOptions {
                input: Some(input.clone()),
                ..ColorOptions::default()
            },
            format: Format::Tiff,
            display,
            accuracy: ViewAccuracy::default(),
        };
        for (label, c) in [
            ("after, display unmanaged", with(None)),
            (
                "after, Adobe RGB to an sRGB display",
                with(Some(DisplayProfile::srgb())),
            ),
            ("after, Adobe RGB to a P3 display", with(Some(p3_display()))),
        ] {
            time(label, &|| {
                render_view(
                    &doc.image.load().unwrap(),
                    &render_input(&s, 2.0, doc.dpi, 1.0, &c),
                    (false, false),
                    &RepairCache::default(),
                );
            });
        }
        let c = with(Some(p3_display()));
        time("after, P3 display, clipping overlays on", &|| {
            render_view(
                &doc.image.load().unwrap(),
                &render_input(&s, 2.0, doc.dpi, 1.0, &c),
                (true, true),
                &RepairCache::default(),
            );
        });
        let developed =
            develop::develop_scaled(&doc.image.load().unwrap(), &s, 2.0, doc.dpi, true, 1.0).image;
        let c = with(Some(p3_display()));
        let conv = c.conversion(develop::color_source(&s), false).unwrap();
        time("  export conversion alone", &|| {
            conv.apply(&mut developed.clone());
        });
        let t = DisplayTransform::new(conv.icc(), &p3_display()).unwrap();
        time("  display transform alone", &|| {
            let mut buf = image::RgbaImage::new(developed.width as u32, developed.height as u32);
            t.to_bgra(&developed, &mut buf);
        });
        let t = ViewTransform::new(&conv, &p3_display(), ViewAccuracy::default()).unwrap();
        time("  joined view transform", &|| {
            view_image(&developed, &t);
        });
        time("  histogram sample", &|| {
            let mut sample = subsample(&developed);
            conv.apply(&mut sample);
            Histogram::of(&sample, false);
        });
    }

    /// A repair asked for twice at once is made once: the second caller waits for the first
    /// one's. One not yet made is not there to `get`; a `put` replaces a kept one.
    #[test]
    fn repair_cache_makes_a_repair_asked_for_twice_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let mut s = default_setting(Film::Positive);
        let on = develop::Dust {
            on: true,
            ..develop::dust(&s)
        };
        develop::set_dust(&mut s, &on);
        let key = develop::repair_key(&s, 2400.0).unwrap();
        let image = Arc::new(Image::new(4, 4));
        let cache = RepairCache::default();
        let made = AtomicUsize::new(0);
        let (started, go) = (std::sync::Barrier::new(2), std::sync::Barrier::new(2));
        std::thread::scope(|t| {
            let slow = t.spawn(|| {
                cache.get_or_make(&image, &key, || {
                    started.wait();
                    go.wait();
                    made.fetch_add(1, Ordering::SeqCst);
                    Some(7u32)
                })
            });
            started.wait();
            assert!(cache.get::<u32>(&image, &key).is_none(), "not made yet");
            let waiter = t.spawn(|| {
                cache.get_or_make(&image, &key, || {
                    made.fetch_add(1, Ordering::SeqCst);
                    Some(8u32)
                })
            });
            go.wait();
            assert_eq!(slow.join().unwrap().as_deref(), Some(&7));
            assert_eq!(waiter.join().unwrap().as_deref(), Some(&7));
        });
        assert_eq!(made.load(Ordering::SeqCst), 1);
        cache.put(&image, &key, 9u32);
        assert_eq!(cache.get::<u32>(&image, &key).as_deref(), Some(&9));
    }

    /// A brush stroke repairs again from the kept detection, without detecting again, and
    /// renders what a render with nothing kept does; a level change detects again.
    #[test]
    fn a_brush_stroke_keeps_the_detection_and_fills() {
        use flexdrum_imaging::develop::{Dust, DustDetector, Film};
        use flexdrum_imaging::dust_edits::{DustEdits, Mode, Stroke};
        use flexdrum_imaging::workflow::default_setting;
        let doc = scan(160, 120, |img| {
            let _ = img;
            default_setting(Film::Positive)
        });
        let mut img = (*doc.image.load().unwrap()).clone();
        for (x, y) in [(20, 30), (80, 60), (130, 100), (50, 90)] {
            for c in 0..3 {
                img.data[(y * img.width + x) * 3 + c] /= 4;
            }
        }
        let view = Arc::new(img);
        let color = ViewColor::unmanaged();
        let count = |n: &'static std::thread::LocalKey<std::cell::Cell<usize>>| n.with(|n| n.get());
        let render = |s: &ImageSetting, cache: &RepairCache| {
            render_view(
                &view,
                &render_input(s, 2.0, doc.dpi, 0.5, &color),
                (false, false),
                cache,
            )
        };
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            let mut s = doc.current();
            let dust = Dust {
                on: true,
                level: 50,
                grain: false,
                detector,
                fill: None,
            };
            develop::set_dust(&mut s, &dust);
            let cache = RepairCache::default();
            render(&s, &cache);
            let (detected, repaired) = (count(&DETECTIONS), count(&DUST_REPAIRS));
            let edits = DustEdits {
                width: view.width,
                height: view.height,
                strokes: vec![Stroke {
                    mode: Mode::Add,
                    radius: 4.0,
                    points: vec![(60.0, 40.0), (70.0, 44.0)],
                }],
            };
            develop::set_dust_edits(&mut s, Some(&edits));
            let stroked = render(&s, &cache);
            assert_eq!(count(&DETECTIONS), detected, "{detector:?}: detected again");
            assert_eq!(count(&DUST_REPAIRS), repaired + 1, "{detector:?}");
            // Only the stroke is filled: the specks' fills were kept.
            let refilled = cache.fills(&view).refilled();
            assert!(refilled <= 2, "{detector:?}: refilled {refilled}");
            let fresh = render(&s, &RepairCache::default());
            assert_eq!(stroked.image.as_bytes(0), fresh.image.as_bytes(0));
            assert_eq!(
                stroked.dust.as_ref().unwrap().marked,
                fresh.dust.as_ref().unwrap().marked
            );
            develop::set_dust(&mut s, &Dust { level: 70, ..dust });
            let before = count(&DETECTIONS);
            render(&s, &cache);
            assert_eq!(count(&DETECTIONS), before + 1, "{detector:?}: level kept");
        }
    }

    /// With dust on, a change after the repair (Exposure, a turn) reuses the cached repair and
    /// renders exactly what an uncached render does, dust overlay included. A change to what the
    /// repair reads repairs again.
    #[test]
    fn repair_cache_skips_the_repair_and_renders_the_same() {
        use flexdrum_imaging::develop::{Adjustments, Dust, DustDetector, EngineKind, Film};
        use flexdrum_imaging::workflow::default_setting;
        let doc = scan(160, 120, |img| {
            let s = default_setting(Film::ColorNegative);
            develop::fit(s, EngineKind::Print, img, false).unwrap()
        });
        let mut img = (*doc.image.load().unwrap()).clone();
        for (x, y) in [(20, 30), (80, 60), (130, 100), (50, 90)] {
            for c in 0..3 {
                img.data[(y * img.width + x) * 3 + c] /= 4;
            }
        }
        let view = Arc::new(img);
        let color = ViewColor::unmanaged();
        let repairs = || DUST_REPAIRS.with(|n| n.get());
        let render = |s: &ImageSetting, cache: &RepairCache| {
            render_view(
                &view,
                &render_input(s, 2.0, doc.dpi, 0.5, &color),
                (false, false),
                cache,
            )
        };
        let fresh = RepairCache::default;
        let same = |a: &Rendered, b: &Rendered| {
            assert_eq!(a.image.as_bytes(0), b.image.as_bytes(0));
            let (da, db) = (a.dust.as_ref().unwrap(), b.dust.as_ref().unwrap());
            assert_eq!(da.marked, db.marked);
            assert_eq!(da.image.as_bytes(0), db.image.as_bytes(0));
        };
        for detector in [DustDetector::Classic, DustDetector::Auto] {
            let mut s = doc.current();
            let dust = Dust {
                on: true,
                level: 50,
                grain: false,
                detector,
                fill: None,
            };
            develop::set_dust(&mut s, &dust);
            let n = repairs();
            let cache = RepairCache::default();
            let first = render(&s, &cache);
            assert_eq!(repairs(), n + 1);
            assert!(first.dust.as_ref().unwrap().marked > 0, "{detector:?}");
            let key = render_input(&s, 2.0, doc.dpi, 0.5, &color)
                .repair_key()
                .unwrap();
            let kept = cache.get::<develop::Repaired>(&view, &key).unwrap();

            let Adjustments::Negative {
                exposure,
                balance,
                print_contrast,
            } = develop::adjustments(&s)
            else {
                panic!("a color negative develops with a negative engine");
            };
            develop::set_adjustments(
                &mut s,
                &Adjustments::Negative {
                    exposure: exposure + 0.7,
                    balance,
                    print_contrast,
                },
            );
            s.description.get_or_insert_default().rotation = Some(1);
            let cached = render(&s, &cache);
            assert_eq!(
                repairs(),
                n + 1,
                "{detector:?}: Exposure and a turn do not repair again"
            );
            assert!(Arc::ptr_eq(
                &cache.get::<develop::Repaired>(&view, &key).unwrap(),
                &kept
            ));
            let uncached = render(&s, &fresh());
            assert_eq!(repairs(), n + 2);
            same(&cached, &uncached);
            assert_ne!(cached.image.as_bytes(0), first.image.as_bytes(0));

            // What the repair reads: its settings, its dpi, the view itself.
            develop::set_dust(&mut s, &Dust { level: 70, ..dust });
            render(&s, &cache);
            assert_eq!(repairs(), n + 3);
            develop::set_dust(&mut s, &dust);
            render_view(
                &view,
                &render_input(&s, 2.0, doc.dpi, 0.25, &color),
                (false, false),
                &cache,
            );
            assert_eq!(repairs(), n + 4);
            let other = Arc::new((*view).clone());
            render_view(
                &other,
                &render_input(&s, 2.0, doc.dpi, 0.5, &color),
                (false, false),
                &cache,
            );
            assert_eq!(repairs(), n + 5);

            develop::set_dust(&mut s, &Dust { on: false, ..dust });
            let off = render(&s, &cache);
            assert!(off.dust.is_none());
            assert_eq!(repairs(), n + 5);
            // Kept: the two latest repairs of each image. The first is gone from the view's.
            develop::set_dust(&mut s, &dust);
            render(&s, &cache);
            assert_eq!(repairs(), n + 6);
        }
    }

    /// A drag renders a half-size copy of the view, made once; the render on release is the
    /// full-size render, byte for byte, and reuses the full-size dust repair the drag left alone.
    /// The draft leaves dust in, unless the drag changes the repair.
    #[test]
    fn drags_render_drafts_at_half_size_and_release_renders_the_same() {
        use flexdrum_imaging::develop::{Adjustments, Dust, EngineKind, Film};
        use flexdrum_imaging::workflow::default_setting;
        let draft_side = crate::performance::Performance::default().draft_side();
        let doc = scan(draft_side + 200, 40, |img| {
            let s = default_setting(Film::ColorNegative);
            develop::fit(s, EngineKind::Print, img, false).unwrap()
        });
        let view = doc.image.load().unwrap();
        assert!(drafts(&view, draft_side) && !drafts(&view.downscale(draft_side), draft_side));
        let color = ViewColor::unmanaged();
        let mut s = doc.current();
        let dust = Dust {
            on: true,
            ..develop::dust(&s)
        };
        develop::set_dust(&mut s, &dust);
        let repairs_kept = RepairCache::default();
        let render = |cache: ViewCache, draft: Option<bool>, s: &ImageSetting| {
            let input = render_input(s, 2.0, doc.dpi, 1.0, &color);
            cache.render(
                &view,
                draft.map(|repair| Draft {
                    side: draft_side,
                    repair,
                }),
                &input,
                (false, false),
                &repairs_kept,
            )
        };
        let size = |r: &Rendered| {
            let s = r.image.size(0);
            (s.width.0 as usize, s.height.0 as usize)
        };
        let repairs = || DUST_REPAIRS.with(|n| n.get());

        let n = repairs();
        let (full, cache) = render(ViewCache::default(), None, &s);
        assert_eq!(size(&full), (view.width, view.height));
        let Adjustments::Negative {
            exposure,
            balance,
            print_contrast,
        } = develop::adjustments(&s)
        else {
            panic!("a color negative develops with a negative engine");
        };
        let mut drags = Vec::new();
        let mut cache = cache;
        for step in 1..=3 {
            develop::set_adjustments(
                &mut s,
                &Adjustments::Negative {
                    exposure: exposure + 0.2 * step as f32,
                    balance,
                    print_contrast,
                },
            );
            let (r, c) = render(cache, Some(false), &s);
            cache = c;
            assert_eq!(size(&r), (draft_side, 40 * draft_side / view.width));
            assert!(r.dust.is_none(), "the draft leaves dust in");
            drags.push(cache.draft.as_ref().unwrap().2.clone());
        }
        assert!(drags.iter().all(|d| Arc::ptr_eq(d, &drags[0])), "one draft");
        // One repair at full size, none for the drag or on release.
        assert_eq!(repairs(), n + 1);
        let (released, cache) = render(cache, None, &s);
        assert_eq!(repairs(), n + 1);
        // A drag of a Dust slider shows its repair.
        let (dusting, _) = render(cache, Some(true), &s);
        assert!(dusting.dust.is_some());
        assert_eq!(repairs(), n + 2);
        // The grain filter is not dust: a draft keeps it, without marks.
        let mut grainy = s.clone();
        develop::set_dust(
            &mut grainy,
            &Dust {
                grain: true,
                ..dust
            },
        );
        let (grain, _) = render(ViewCache::default(), Some(false), &grainy);
        assert_eq!(repairs(), n + 3);
        assert_eq!(grain.dust.unwrap().marked, 0);
        let today = render_view(
            &view,
            &render_input(&s, 2.0, doc.dpi, 1.0, &color),
            (false, false),
            &RepairCache::default(),
        );
        assert_eq!(size(&released), (view.width, view.height));
        assert_eq!(released.image.as_bytes(0), today.image.as_bytes(0));
        assert_eq!(
            released.dust.unwrap().image.as_bytes(0),
            today.dust.unwrap().image.as_bytes(0)
        );
        assert_ne!(full.image.as_bytes(0), released.image.as_bytes(0));
    }

    #[test]
    fn gray_renders_have_one_histogram_channel_and_clip_on_gray() {
        use flexdrum_imaging::develop::Film;
        use flexdrum_imaging::workflow::default_setting;
        // Flat at both ends, so the histogram's subsample sees them.
        let mut view = Image::new(64, 4);
        for (i, v) in view.data.iter_mut().enumerate() {
            *v = ((i / 3 % 64) * 300).saturating_sub(1000).min(16383) as u16;
        }
        let view = Arc::new(view);
        let gray = render_view(
            &view,
            &render_input(
                &default_setting(Film::BwPositive),
                2.0,
                0.0,
                1.0,
                &ViewColor::unmanaged(),
            ),
            (true, true),
            &RepairCache::default(),
        );
        assert!(gray.histogram.gray);
        assert_eq!(gray.histogram.channels.len(), 1);
        let (lo, hi) = gray.histogram.clipped();
        assert_eq!((lo.len(), hi.len()), (1, 1));
        assert!(lo[0] > 0.0 && hi[0] > 0.0, "the ramp clips at both ends");
        let masks = |c: &Clipping| {
            let n = |img: &RenderImage| {
                img.as_bytes(0)
                    .unwrap()
                    .chunks(4)
                    .filter(|p| p[3] != 0)
                    .count()
            };
            (
                n(c.shadows.as_ref().unwrap()),
                n(c.highlights.as_ref().unwrap()),
            )
        };
        let (shadows, highlights) = masks(&gray.clipping);
        assert!(shadows > 0 && highlights > 0);
        let color = render_view(
            &view,
            &render_input(
                &default_setting(Film::Positive),
                2.0,
                0.0,
                1.0,
                &ViewColor::unmanaged(),
            ),
            (false, false),
            &RepairCache::default(),
        );
        assert!(!color.histogram.gray);
        assert_eq!(color.histogram.channels.len(), 3);
    }

    /// Left half black, right half full scale.
    fn halves() -> Image {
        let mut img = Image::new(8, 4);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = if i / 3 % 8 < 4 { 0 } else { 16383 };
        }
        img
    }

    #[test]
    fn a_crop_counts_only_its_own_pixels() {
        let img = halves();
        let all = Histogram::of(&img, false);
        assert_eq!(all.total(), 32);
        assert_eq!(all.channels[0][0], 16);
        assert_eq!(all.channels[0][BINS - 1], 16);
        let right = Histogram::of_region(&img, false, (0.5, 0.0, 0.5, 1.0));
        assert_eq!(right.total(), 16);
        assert_eq!(right.channels[0][0], 0);
        assert_eq!(right.channels[0][BINS - 1], 16);
        let (lo, hi) = right.clipped();
        assert_eq!((lo[0], hi[0]), (0.0, 1.0));
        let left = Histogram::of_region(&img, true, (0.0, 0.0, 0.5, 0.5));
        assert_eq!((left.total(), left.channels.len()), (8, 1));
        assert_eq!(left.channels[0][0], 8);
    }

    #[test]
    fn a_crop_region_is_held_to_the_image_and_at_least_a_pixel() {
        let img = halves();
        let tiny = Histogram::of_region(&img, false, (0.99, 0.99, 0.0, 0.0));
        assert_eq!(tiny.total(), 1);
        let over = Histogram::of_region(&img, false, (0.75, 0.5, 2.0, 2.0));
        assert_eq!(over.total(), 2 * 2);
        assert_eq!(over.channels[0][BINS - 1], 4);
    }

    #[test]
    fn a_render_keeps_its_output_for_a_crop_histogram() {
        let mut view = Image::new(64, 48);
        for (i, v) in view.data.iter_mut().enumerate() {
            *v = ((i / 3 % 64) * 250) as u16;
        }
        let r = render_view(
            &Arc::new(view),
            &render_input(
                &default_setting(Film::Positive),
                2.0,
                0.0,
                1.0,
                &ViewColor::unmanaged(),
            ),
            (false, false),
            &RepairCache::default(),
        );
        let whole = Histogram::of(&r.output, false);
        assert_eq!(whole.channels, r.histogram.channels);
        let half = Histogram::of_region(&r.output, false, (0.0, 0.0, 0.5, 1.0));
        assert_eq!(half.total(), whole.total() / 2);
    }

    /// The histogram counts a subsample of the output; its share of pixels in each bin stays
    /// within 0.2% of the whole picture's, and at the clipped ends within 0.1% (on real scans:
    /// 0.13% and 0.08% at most, against the 0.5% that raises a clipping warning).
    #[test]
    fn the_histogram_sample_follows_the_whole_picture() {
        let doc = scan(480, 320, |_| default_setting(Film::Positive));
        let s = doc.current();
        let mut out =
            develop::develop_scaled(&doc.image.load().unwrap(), &s, 2.0, doc.dpi, true, 1.0).image;
        ViewColor::unmanaged()
            .conversion(develop::color_source(&s), false)
            .unwrap()
            .apply(&mut out);
        let (whole, sample) = (
            Histogram::of(&out, false),
            Histogram::of(&subsample(&out), false),
        );
        assert_eq!(sample.total(), 120 * 80);
        let share =
            |h: &Histogram, c: usize, b: usize| f64::from(h.channels[c][b]) / h.total() as f64;
        for c in 0..3 {
            for b in 0..BINS {
                let d = (share(&whole, c, b) - share(&sample, c, b)).abs();
                assert!(d < 0.002, "channel {c} bin {b}: {d}");
            }
        }
        let ends = |h: &Histogram| {
            let (lo, hi) = h.clipped();
            [lo, hi].concat()
        };
        for (a, b) in ends(&whole).into_iter().zip(ends(&sample)) {
            assert!((a - b).abs() < 0.001, "{a} {b}");
        }
    }
}
