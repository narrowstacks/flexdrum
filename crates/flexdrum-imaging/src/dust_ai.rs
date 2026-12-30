//! The optional AI dust detector: gradusnikov's film-dust network (MIT,
//! <https://github.com/gradusnikov/film-dust>), run by the pure Rust `tract`. The model is not part
//! of Flexdrum. The user downloads it ([`URL`]), [`install`] checks it against the size and SHA-256
//! here before it is stored, and it is checked again each time it is loaded.
//!
//! The network reads linear transmission in tiles and answers how sure it is that each pixel is
//! dust. That takes a minute or more on a whole scan, so [`find`] keeps what it found ([`Found`]:
//! every pixel that any level could mark, with its confidence and contrast) in memory and in a
//! file, under a hash of the scan's pixels. A level or a brush stroke never runs the network again.
//!
//! The tiles, the blend between them and the contrast test follow the model's own rules
//! (film-dust's `tiler.rs` and `operating.rs`). The network misses long faint scratches, so
//! [`detect_marks`] adds the ones Auto finds, and leaves out what lies outside the pictures.
//!
//! Only film negatives: the network never saw a slide ([`crate::develop::repair_params`]).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tract_onnx::prelude::*;

use crate::helpers::{Pages, gaussian_blur_exact, gaussian_reach};
use crate::image::Image;
use crate::repair::Marks;

/// The model's address: a file of a fixed release, whose content [`SHA256`] pins.
pub const URL: &str =
    "https://github.com/gradusnikov/film-dust/releases/download/v0.8.0/model.onnx";
/// The project's page, for credit.
pub const PROJECT_URL: &str = "https://github.com/gradusnikov/film-dust";
/// The model's size in bytes.
pub const SIZE: u64 = 12_251_351;
const SHA256: &str = "cc800dc64b43312a8f31e89368c708805136e2b28443da5add10ab5d4a4581d2";
const FILE: &str = "film-dust-v0.8.0.onnx";

/// Side of the square tiles the network reads, and how far neighbors overlap.
pub const TILE: usize = 512;
const OVERLAP: usize = 64;
/// A finer scan is averaged down by a whole number to no less than this: dust is no easier to see
/// above it, and the time grows with the pixels.
const DPI: f64 = 3200.0;
/// The least confidence kept: what level 100 asks for.
const FLOOR: f32 = 0.3;

/// Side of the median window that a pixel's contrast is measured against, and the Gaussians of the
/// grain around it.
const BACKGROUND: usize = 15;
const SMOOTH: f32 = 3.0;
const WINDOW: f32 = 8.0;

/// Most scans whose results stay in memory, and most results files kept.
const IN_MEMORY: usize = 6;
const ON_DISK: usize = 300;

/// The network: a tile's linear RGB (0 to 1), plane by plane, to its confidences.
pub type Network = dyn Fn(&[f32]) -> Result<Vec<f32>, String> + Send + Sync;

/// Why there is no result.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the AI dust detector is not downloaded")]
    NotInstalled,
    #[error("the file is not the expected model")]
    WrongFile,
    #[error("stopped")]
    Stopped,
    #[error("{0}")]
    Failed(String),
}

/// Where the model and the results are, and the network to use in place of the model (tests).
#[derive(Clone)]
struct Place {
    model: PathBuf,
    results: PathBuf,
    network: Option<Arc<Network>>,
}

static PLACE: Mutex<Option<Place>> = Mutex::new(None);
static MEMORY: Mutex<Vec<(String, Arc<Found>)>> = Mutex::new(Vec::new());
/// Held while the network runs: a second caller waits, then finds the first one's result.
static RUN: Mutex<()> = Mutex::new(());
/// How many [`find_first`] calls wait or run: a run of [`find`] makes way for them.
static FIRST: AtomicUsize = AtomicUsize::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Says where the model is kept (`models`, the user's) and where results are (`results`, a
/// cache). Nothing is found before this.
pub fn use_dirs(models: &Path, results: &Path) {
    *lock(&PLACE) = Some(Place {
        model: models.join(FILE),
        results: results.to_path_buf(),
        network: None,
    });
}

/// Uses `network` in place of the model, so the UI tests need no download: any file then counts as
/// the model.
pub fn use_network(network: Arc<Network>) {
    if let Some(p) = lock(&PLACE).as_mut() {
        p.network = Some(network);
    }
}

fn place() -> Option<Place> {
    lock(&PLACE).clone()
}

/// Whether the model is downloaded (a file of its size; [`find`] checks its content).
pub fn installed() -> bool {
    place().is_some_and(|p| {
        std::fs::metadata(&p.model).is_ok_and(|m| m.len() == SIZE || p.network.is_some())
    })
}

fn check(data: &[u8]) -> Result<(), Error> {
    let right = data.len() as u64 == SIZE && hex(&Sha256::digest(data)) == SHA256;
    right.then_some(()).ok_or(Error::WrongFile)
}

/// Stores the downloaded model when it is the expected file.
pub fn install(data: &[u8]) -> Result<(), Error> {
    let p = place();
    if p.as_ref().is_none_or(|p| p.network.is_none()) {
        check(data)?;
    }
    let p = p.ok_or(Error::NotInstalled)?;
    write(&p.model, data).map_err(|e| Error::Failed(e.to_string()))
}

/// Deletes the model. Results stay: a scan the detector already looked at still has its marks.
pub fn uninstall() -> io::Result<()> {
    match place().map(|p| std::fs::remove_file(p.model)) {
        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Writes `data` beside `path`, then moves it there, so a stopped write leaves no half file.
fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension(format!("part{}", std::process::id()));
    let done = std::fs::write(&part, data).and_then(|()| std::fs::rename(&part, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The model, checked and ready to run.
fn load(path: &Path) -> Result<Arc<Network>, Error> {
    let data = std::fs::read(path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Error::NotInstalled,
        _ => Error::Failed(e.to_string()),
    })?;
    check(&data)?;
    let shape = [1, 3, TILE, TILE];
    let failed = |e: TractError| Error::Failed(e.to_string());
    let model = tract_onnx::onnx()
        .model_for_read(&mut &data[..])
        .and_then(|m| m.with_input_fact(0, f32::fact(shape).into()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .map_err(failed)?;
    Ok(Arc::new(move |rgb: &[f32]| {
        let run = || -> TractResult<Vec<f32>> {
            let input = Tensor::from_shape(&shape, rgb)?;
            let out = model.run(tvec!(input.into()))?;
            let out = out[0].cast_to::<f32>()?.into_owned();
            Ok(out.to_plain_array_view::<f32>()?.iter().copied().collect())
        };
        run().map_err(|e| e.to_string())
    }))
}

/// How many pixels a side of the scan make one the network reads.
fn step(dpi: f64) -> usize {
    ((dpi / DPI) as usize).max(1)
}

/// What a scan's result is kept under: its pixels, its size, the scale and the model.
fn key(linear: &Image, k: usize) -> String {
    let rows = 256 * (linear.width * 3).max(1);
    let parts = flexdrum_pool::map(linear.data.chunks(rows), |c| {
        Sha256::digest(bytemuck::cast_slice::<u16, u8>(c))
    });
    let mut all = Sha256::new();
    all.update(format!("{SHA256} {} {} {k}", linear.width, linear.height));
    for p in parts {
        all.update(p);
    }
    hex(&all.finalize())
}

/// Every pixel of a scan that some level could mark.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// Scan pixels a side of one of these.
    k: usize,
    /// Pixels in a row, at the scale the network read.
    width: usize,
    /// The pixels, in raster order.
    at: Vec<u32>,
    confidence: Vec<f32>,
    contrast: Vec<f32>,
}

const MAGIC: &[u8; 8] = b"FDDUST01";

impl Found {
    fn to_bytes(&self) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        for n in [self.k, self.width, self.at.len()] {
            b.extend((n as u64).to_le_bytes());
        }
        b.extend(self.at.iter().flat_map(|v| v.to_le_bytes()));
        for v in [&self.confidence, &self.contrast] {
            b.extend(v.iter().flat_map(|v| v.to_le_bytes()));
        }
        b
    }

    /// None when the file is damaged or does not fit a scan of `w` x `h`.
    fn from_bytes(b: &[u8], w: usize, h: usize, k: usize) -> Option<Found> {
        let b = b.strip_prefix(MAGIC)?;
        let (head, b) = b.split_at_checked(24)?;
        let n = |i: usize| u64::from_le_bytes(head[i * 8..][..8].try_into().unwrap()) as usize;
        let (width, len) = (n(1), n(2));
        if n(0) != k || width != w / k || b.len() != len.checked_mul(12)? {
            return None;
        }
        let words = |i: usize| b[i * len * 4..][..len * 4].as_chunks::<4>().0.iter();
        let at: Vec<u32> = words(0).map(|b| u32::from_le_bytes(*b)).collect();
        let sorted = at.windows(2).all(|p| p[0] < p[1]);
        let inside = at.last().is_none_or(|&i| (i as usize) < width * (h / k));
        (sorted && inside).then(|| Found {
            k,
            width,
            at,
            confidence: words(1).map(|b| f32::from_le_bytes(*b)).collect(),
            contrast: words(2).map(|b| f32::from_le_bytes(*b)).collect(),
        })
    }

    /// The scan pixels of the spots at `level` (DustLevel / 100): pixels that touch and are
    /// confident enough, kept when the darkest one stands out from the grain. `keep` is asked
    /// about the scan position of that pixel.
    fn spots(&self, level: f64, keep: impl Fn(f32, f32) -> bool) -> Vec<Vec<usize>> {
        let (least, contrast) = thresholds(level);
        let on: Vec<usize> = (0..self.at.len())
            .filter(|&i| self.confidence[i] >= least)
            .collect();
        let w = self.width;
        let pos = |n: usize| self.at[on[n]] as usize;
        let find_at = |i: usize| on.binary_search_by_key(&i, |&j| self.at[j] as usize).ok();
        let mut parent: Vec<usize> = (0..on.len()).collect();
        fn root(parent: &mut [usize], mut n: usize) -> usize {
            while parent[n] != n {
                parent[n] = parent[parent[n]];
                n = parent[n];
            }
            n
        }
        for n in 0..on.len() {
            let i = pos(n);
            let (x, y) = (i % w, i / w);
            let left = (x > 0 && n > 0 && pos(n - 1) == i - 1).then(|| n - 1);
            let above = (y > 0)
                .then(|| x.saturating_sub(1)..(x + 2).min(w))
                .into_iter()
                .flatten()
                .filter_map(|xx| find_at((y - 1) * w + xx));
            for m in left.into_iter().chain(above) {
                let (a, b) = (root(&mut parent, n), root(&mut parent, m));
                parent[a.max(b)] = a.min(b);
            }
        }
        // A spot's root is its first pixel, so spots come in raster order.
        let mut spots: Vec<Vec<usize>> = vec![Vec::new(); on.len()];
        for n in 0..on.len() {
            let r = root(&mut parent, n);
            spots[r].push(n);
        }
        let k = self.k;
        spots.retain(|s| {
            let of = |n: usize| self.contrast[on[n]];
            let Some(&dark) = s.iter().max_by(|&&a, &&b| of(a).total_cmp(&of(b))) else {
                return false;
            };
            let at = |v: usize| (v * k) as f32 + (k - 1) as f32 / 2.0;
            of(dark) >= contrast && keep(at(pos(dark) % w), at(pos(dark) / w))
        });
        for s in &mut spots {
            for n in s {
                *n = pos(*n);
            }
        }
        spots
    }
}

/// The least confidence of a pixel and contrast of a spot at a level: the model's own at 50.
fn thresholds(level: f64) -> (f32, f32) {
    let l = level.clamp(0.0, 1.0) as f32 * 2.0;
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    if l <= 1.0 {
        (mix(0.7, 0.5, l), mix(7.0, 4.0, l))
    } else {
        (mix(0.5, FLOOR, l - 1.0), mix(4.0, 1.5, l - 1.0))
    }
}

/// The kept result of a scan at `dpi`, without a run of the network.
pub fn kept(linear: &Image, dpi: f64) -> Option<Arc<Found>> {
    let p = place()?;
    let k = step(dpi);
    kept_under(&p, &key(linear, k), linear, k)
}

fn kept_under(p: &Place, key: &str, linear: &Image, k: usize) -> Option<Arc<Found>> {
    if let Some((_, f)) = lock(&MEMORY).iter().find(|(have, _)| have == key) {
        return Some(f.clone());
    }
    let data = std::fs::read(p.results.join(key)).ok()?;
    let found = Arc::new(Found::from_bytes(&data, linear.width, linear.height, k)?);
    remember(key, &found);
    Some(found)
}

fn remember(key: &str, found: &Arc<Found>) {
    let mut m = lock(&MEMORY);
    m.retain(|(k, _)| k != key);
    m.push((key.into(), found.clone()));
    // A result that someone holds (an open scan) stays, so it is there for each render.
    while m.len() > IN_MEMORY
        && let Some(i) = m.iter().position(|(_, f)| Arc::strong_count(f) == 1)
    {
        m.remove(i);
    }
}

/// [`find`] for a caller that the user waits for (an export): a run of [`find`] on any scan
/// stops for it, with [`Error::Stopped`].
pub fn find_first(linear: &Image, dpi: f64, threads: usize) -> Result<Arc<Found>, Error> {
    struct First;
    impl Drop for First {
        fn drop(&mut self) {
            FIRST.fetch_sub(1, Ordering::SeqCst);
        }
    }
    FIRST.fetch_add(1, Ordering::SeqCst);
    let _first = First;
    find_when(linear, dpi, threads, &|_| true, &|| lock(&RUN))
}

/// What the network finds on a scan at `dpi`: the kept result, else a run on `threads` threads,
/// then kept. `progress` hears the part done, from any of the threads, and stops the run with
/// false. It also stops for a [`find_first`]. Slow: never on the main thread.
pub fn find(
    linear: &Image,
    dpi: f64,
    threads: usize,
    progress: &(dyn Fn(f32) -> bool + Sync),
) -> Result<Arc<Found>, Error> {
    let alone = || FIRST.load(Ordering::SeqCst) == 0;
    find_when(linear, dpi, threads, &|p| alone() && progress(p), &|| {
        loop {
            let run = lock(&RUN);
            if alone() {
                return run;
            }
            drop(run);
            std::thread::sleep(Duration::from_millis(50));
        }
    })
}

/// [`find`], with `turn` to wait for the network.
fn find_when(
    linear: &Image,
    dpi: f64,
    threads: usize,
    progress: &(dyn Fn(f32) -> bool + Sync),
    turn: &dyn Fn() -> MutexGuard<'static, ()>,
) -> Result<Arc<Found>, Error> {
    let p = place().ok_or(Error::NotInstalled)?;
    let k = step(dpi);
    let key = key(linear, k);
    if let Some(f) = kept_under(&p, &key, linear, k) {
        return Ok(f);
    }
    let _one = turn();
    // The run waited for could have been this scan's.
    if let Some(f) = kept_under(&p, &key, linear, k) {
        return Ok(f);
    }
    if !progress(0.0) {
        return Err(Error::Stopped);
    }
    let network = match &p.network {
        Some(_) if !p.model.exists() => return Err(Error::NotInstalled),
        Some(n) => n.clone(),
        None => load(&p.model)?,
    };
    let found = Arc::new(run(linear, k, &*network, threads, progress)?);
    remember(&key, &found);
    if let Err(e) = write(&p.results.join(&key), &found.to_bytes()) {
        log::warn!("AI dust results: {e}");
    }
    trim(&p.results);
    Ok(found)
}

/// Deletes the oldest results files beyond [`ON_DISK`].
fn trim(dir: &Path) {
    let Ok(files) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = files
        .flatten()
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    files.sort();
    let extra = files.len().saturating_sub(ON_DISK);
    for (_, f) in &files[..extra] {
        let _ = std::fs::remove_file(f);
    }
}

/// The scan as the network reads it: every `k` x `k` pixels averaged to one, 0 to 1.
struct Source<'a> {
    linear: &'a Image,
    k: usize,
    w: usize,
    h: usize,
}

impl Source<'_> {
    fn px(&self, x: usize, y: usize) -> [f32; 3] {
        let mut sum = [0u32; 3];
        for yy in y * self.k..(y + 1) * self.k {
            let i = (yy * self.linear.width + x * self.k) * 3;
            for p in self.linear.data[i..i + self.k * 3].as_chunks::<3>().0 {
                for c in 0..3 {
                    sum[c] += u32::from(p[c].min(16383));
                }
            }
        }
        sum.map(|v| v as f32 / ((self.k * self.k) as f32 * 16383.0))
    }
}

/// Where the tiles start along an axis of `n` pixels: the last one ends on the edge.
fn starts(n: usize) -> Vec<usize> {
    let last = n.saturating_sub(TILE);
    (0..last)
        .step_by(TILE - OVERLAP)
        .chain(std::iter::once(last))
        .collect()
}

/// Position `i` of an axis of `n` pixels, mirrored about the edge pixels.
fn mirror(i: usize, n: usize) -> usize {
    let period = 2 * (n - 1).max(1);
    let m = i % period;
    if n == 1 { 0 } else { m.min(period - m) }
}

/// The share each tile along an axis has in each of its pixels: a ramp over the sides it shares
/// with a neighbor, the shares of a pixel adding up to 1.
fn shares(starts: &[usize], n: usize) -> Vec<Vec<f32>> {
    let ramp = |d: usize| ((d + 1) as f32 / (OVERLAP + 1) as f32).min(1.0);
    let mut out: Vec<Vec<f32>> = (0..starts.len())
        .map(|i| {
            (0..TILE)
                .map(|t| {
                    let first = if i > 0 { ramp(t) } else { 1.0 };
                    let last = i + 1 < starts.len();
                    first.min(if last { ramp(TILE - 1 - t) } else { 1.0 })
                })
                .collect()
        })
        .collect();
    let mut sum = vec![0f32; n.max(TILE)];
    for (s, w) in starts.iter().zip(&out) {
        for (o, w) in sum[*s..].iter_mut().zip(w) {
            *o += w;
        }
    }
    for (s, w) in starts.iter().zip(&mut out) {
        for (o, sum) in w.iter_mut().zip(&sum[*s..]) {
            *o /= sum;
        }
    }
    out
}

fn run(
    linear: &Image,
    k: usize,
    network: &Network,
    threads: usize,
    progress: &(dyn Fn(f32) -> bool + Sync),
) -> Result<Found, Error> {
    let (w, h) = (linear.width / k, linear.height / k);
    if w == 0 || h == 0 {
        return Ok(Found {
            k,
            width: w,
            ..Found::default()
        });
    }
    let src = Source { linear, k, w, h };
    let (xs, ys) = (starts(w), starts(h));
    let (wx, wy) = (shares(&xs, w), shares(&ys, h));
    let total = xs.len() * ys.len();
    // Confidences as parts of 65535: half the memory of floats.
    let map = Mutex::new(Pages::<u16>::zeroed(w * h));
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let stop = AtomicBool::new(false);
    let failure = Mutex::new(None);
    let work = || {
        let mut rgb = vec![0f32; 3 * TILE * TILE];
        while !stop.load(Ordering::Relaxed) {
            let n = next.fetch_add(1, Ordering::Relaxed);
            if n >= total {
                return;
            }
            let (i, j) = (n % xs.len(), n / xs.len());
            for ty in 0..TILE {
                let y = mirror(ys[j] + ty, h);
                for tx in 0..TILE {
                    let p = src.px(mirror(xs[i] + tx, w), y);
                    for (c, v) in p.into_iter().enumerate() {
                        rgb[(c * TILE + ty) * TILE + tx] = v;
                    }
                }
            }
            let answer = match network(&rgb) {
                Ok(a) if a.len() == TILE * TILE => a,
                Ok(a) => {
                    *lock(&failure) = Some(format!("the model gave {} values", a.len()));
                    return stop.store(true, Ordering::Relaxed);
                }
                Err(e) => {
                    *lock(&failure) = Some(e);
                    return stop.store(true, Ordering::Relaxed);
                }
            };
            {
                let mut map = lock(&map);
                for ty in 0..TILE.min(h) {
                    let at = (ys[j] + ty) * w + xs[i];
                    let row = &answer[ty * TILE..][..TILE.min(w)];
                    for ((o, v), wx) in map[at..].iter_mut().zip(row).zip(&wx[i]) {
                        let part = v.clamp(0.0, 1.0) * wx * wy[j][ty] * 65535.0;
                        *o = o.saturating_add(part.round() as u16);
                    }
                }
            }
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if !progress(n as f32 / total as f32) {
                stop.store(true, Ordering::Relaxed);
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 1..threads.clamp(1, total) {
            flexdrum_pool::spawn(s, "ai-dust", work);
        }
        work();
    });
    if let Some(e) = lock(&failure).take() {
        return Err(Error::Failed(e));
    }
    if done.load(Ordering::Relaxed) < total {
        return Err(Error::Stopped);
    }
    let map = map.into_inner().unwrap_or_else(|e| e.into_inner());
    let floor = (FLOOR * 65535.0) as u16;
    let at: Vec<u32> = (0..w * h)
        .filter(|&i| map[i] >= floor)
        .map(|i| i as u32)
        .collect();
    Ok(Found {
        k,
        width: w,
        confidence: at
            .iter()
            .map(|&i| f32::from(map[i as usize]) / 65535.0)
            .collect(),
        contrast: contrasts(&src, &at),
        at,
    })
}

/// How many deviations of the grain around it each pixel of `at` (in raster order) is darker than
/// the median of its surroundings.
fn contrasts(src: &Source, at: &[u32]) -> Vec<f32> {
    const ROWS: usize = 256;
    let (w, h) = (src.w, src.h);
    let reach = gaussian_reach(SMOOTH) + gaussian_reach(WINDOW);
    let half = BACKGROUND / 2;
    let mut out = Vec::with_capacity(at.len());
    let bands: Vec<&[u32]> = at
        .chunk_by(|a, b| *a as usize / w / ROWS == *b as usize / w / ROWS)
        .collect();
    for band in bands {
        let first = band[0] as usize / w / ROWS * ROWS;
        let y0 = first.saturating_sub(reach);
        let y1 = (first + ROWS + reach).min(h);
        let hb = y1 - y0;
        let x = Pages::fill(w, hb, |y, row| {
            for (x, o) in row.iter_mut().enumerate() {
                *o = src.px(x, y0 + y).iter().sum::<f32>() / 3.0;
            }
        });
        let mut rest = gaussian_blur_exact(&x, w, hb, SMOOTH);
        for (r, x) in rest.iter_mut().zip(x.iter()) {
            *r = (x - *r).powi(2);
        }
        let grain = gaussian_blur_exact(&rest, w, hb, WINDOW);
        let parts = band.chunks(band.len().div_ceil(flexdrum_pool::threads()));
        out.extend(
            flexdrum_pool::map(parts, |part| {
                let mut window = Vec::with_capacity(BACKGROUND * BACKGROUND);
                let around = |v: usize, n: usize| {
                    (0..BACKGROUND).map(move |d| (v + d).saturating_sub(half).min(n - 1))
                };
                part.iter()
                    .map(|&i| {
                        let (px, py) = (i as usize % w, i as usize / w - y0);
                        window.clear();
                        for yy in around(py, hb) {
                            window.extend(around(px, w).map(|xx| x[yy * w + xx]));
                        }
                        let mid = window.len() / 2;
                        let (_, median, _) = window.select_nth_unstable_by(mid, f32::total_cmp);
                        let o = py * w + px;
                        (*median - x[o]) / (grain[o].sqrt() + 1e-9)
                    })
                    .collect::<Vec<f32>>()
            })
            .into_iter()
            .flatten(),
        );
    }
    out
}

/// The marks of a scan at `level` (DustLevel / 100) from what the network `found` on it: its spots
/// inside the pictures, and Auto's scratches.
pub fn detect_marks(linear: &Image, dpi: f64, level: f64, found: &Found) -> Marks {
    crate::dust::with_scratches(linear, dpi, level, |keep| {
        let (k, w) = (found.k, found.width);
        found
            .spots(level, keep)
            .into_iter()
            .flatten()
            .flat_map(|i| {
                let (x, y) = (i % w * k, i / w * k);
                (y..y + k).flat_map(move |yy| (x..x + k).map(move |xx| yy * linear.width + xx))
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Darker than half: dust.
    fn dark(rgb: &[f32]) -> Result<Vec<f32>, String> {
        Ok(rgb[..TILE * TILE]
            .iter()
            .map(|v| if *v < 0.25 { 0.9 } else { 0.02 })
            .collect())
    }

    /// Gray film with a little grain and dark squares of `size` at `spots`.
    fn film(w: usize, h: usize, size: usize, spots: &[(usize, usize)]) -> Image {
        let mut data = vec![0u16; w * h * 3];
        for (i, p) in data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let grain = (i.wrapping_mul(2_654_435_761) >> 7) % 200;
            let (x, y) = (i % w, i / w);
            let on = |&(sx, sy): &(usize, usize)| {
                (sx..sx + size).contains(&x) && (sy..sy + size).contains(&y)
            };
            p.fill(if spots.iter().any(on) { 1000 } else { 8000 } + grain as u16);
        }
        Image {
            width: w,
            height: h,
            data,
        }
    }

    #[test]
    fn tiles_cover_an_axis_and_their_shares_add_up() {
        for n in [1, 300, 512, 513, 960, 961, 2000] {
            let s = starts(n);
            assert_eq!(s[0], 0);
            assert_eq!(*s.last().unwrap(), n.saturating_sub(TILE));
            let mut sum = vec![0f32; n.max(TILE)];
            for (s, w) in s.iter().zip(shares(&s, n)) {
                for (o, w) in sum[*s..].iter_mut().zip(w) {
                    *o += w;
                }
            }
            assert!(sum[..n].iter().all(|v| (v - 1.0).abs() < 1e-5), "{n}");
        }
        assert_eq!(
            (0..8).map(|i| mirror(i, 4)).collect::<Vec<_>>(),
            [0, 1, 2, 3, 2, 1, 0, 1]
        );
        assert_eq!(mirror(5, 1), 0);
    }

    #[test]
    fn finds_spots_across_tiles_on_any_number_of_threads() {
        // One in a corner, one over a tile seam, one alone.
        let at = [(0, 0), (478, 300), (700, 500)];
        let scan = film(800, 600, 6, &at);
        let one = run(&scan, 1, &dark, 1, &|_| true).unwrap();
        assert_eq!(one, run(&scan, 1, &dark, 3, &|_| true).unwrap());
        let spots = one.spots(0.5, |_, _| true);
        assert_eq!(spots.len(), 3);
        for (s, (x, y)) in spots.iter().zip(at) {
            assert_eq!(s.len(), 36);
            assert_eq!(s[0], y * 800 + x);
        }
        assert_eq!(one.spots(0.5, |x, _| x > 600.0).len(), 1);
    }

    #[test]
    fn a_fine_scan_is_read_smaller_and_marked_whole() {
        let scan = film(1200, 1100, 8, &[(600, 400)]);
        assert_eq!((step(3200.0), step(6300.0), step(8000.0)), (1, 1, 2));
        let found = run(&scan, 2, &dark, 2, &|_| true).unwrap();
        assert_eq!(found.at.len(), 16);
        let marks = detect_marks(&scan, 8000.0, 0.5, &found).to_mask();
        // The eight by eight square and a pixel around it.
        for (x, y, on) in [(599, 399, true), (608, 408, true), (598, 400, false)] {
            let m = marks.data[y * 1200 + x];
            assert_eq!(m == crate::repair::state::DUST, on, "{x} {y}");
        }
    }

    #[test]
    fn the_level_asks_for_less_confidence_and_contrast() {
        assert_eq!(thresholds(0.5), (0.5, 4.0));
        let f = Found {
            k: 1,
            width: 10,
            at: vec![5, 25, 45, 46],
            confidence: vec![0.9, 0.55, 0.35, 0.35],
            contrast: vec![8.0, 5.0, 1.0, 2.0],
        };
        let n = |level| f.spots(level, |_, _| true).len();
        assert_eq!((n(0.01), n(0.5), n(1.0)), (1, 2, 3));
    }

    #[test]
    fn a_result_reads_back_and_a_damaged_one_does_not() {
        let scan = film(600, 520, 6, &[(100, 100), (300, 200)]);
        let f = run(&scan, 1, &dark, 2, &|_| true).unwrap();
        let b = f.to_bytes();
        assert_eq!(Found::from_bytes(&b, 600, 520, 1), Some(f));
        assert_eq!(Found::from_bytes(&b, 600, 520, 2), None);
        assert_eq!(Found::from_bytes(&b, 600, 100, 1), None);
        assert_eq!(Found::from_bytes(&b[..b.len() - 1], 600, 520, 1), None);
        assert_eq!(Found::from_bytes(b"x", 600, 520, 1), None);
    }

    #[test]
    fn a_run_stops_and_a_failure_is_told() {
        let scan = film(1500, 600, 4, &[]);
        assert_eq!(
            run(&scan, 1, &dark, 2, &|part| part < 0.3),
            Err(Error::Stopped)
        );
        let broken = |_: &[f32]| Err("no".to_string());
        assert_eq!(
            run(&scan, 1, &broken, 2, &|_| true),
            Err(Error::Failed("no".into()))
        );
    }

    #[test]
    fn only_the_expected_file_is_installed() {
        assert_eq!(install(b"not a model"), Err(Error::WrongFile));
        assert_eq!(install(&vec![0; SIZE as usize]), Err(Error::WrongFile));
    }
}
