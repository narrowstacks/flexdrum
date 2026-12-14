//! Counts of the work frames do, for the performance overlay (Settings > Developer) and the UI
//! test harness's `bench` (see `docs/perf/panning.md`).
//!
//! The counters are relaxed atomic adds, always on. Viewer frame times are kept only while
//! [`set_recording`] is on (the overlay is shown or slow frames are logged); off, recording a
//! frame is one atomic load.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// A kind of work counted.
#[derive(Clone, Copy, Debug)]
pub enum Work {
    /// `Workspace` rendered: the window's frame around the regions, the toolbar and the status bar
    /// (views of their own, drawn again with it only when it changed).
    WorkspaceRender,
    /// A region other than the viewer rendered (left, right, filmstrip, library).
    RegionRender,
    /// The viewer region rendered.
    ViewerRender,
    /// A worker job of tiles started.
    TileJob,
    /// A GPUI image was made (each one is uploaded to the GPU when first painted).
    Image,
    /// A tile was rendered (a cache miss; the tiles of a job).
    TileRendered,
    /// A tile's pixels were developed (each costs a develop and a display conversion).
    TileDeveloped,
    /// A tile in view was sent to a worker: the viewer shows the scaled view there until the
    /// job lands.
    TileLate,
}

/// How many kinds [`Work`] has.
pub const KINDS: usize = 8;

static COUNTS: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];

#[inline]
pub fn count(work: Work) {
    add(work, 1);
}

#[inline]
pub fn add(work: Work, n: u64) {
    COUNTS[work as usize].fetch_add(n, Ordering::Relaxed);
}

/// The counts so far, in [`Work`] order.
pub fn counts() -> [u64; KINDS] {
    COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed))
}

/// Tiles in worker jobs not landed yet.
static TILE_QUEUE: AtomicI64 = AtomicI64::new(0);

/// `n` tiles went to a worker (negative: landed).
pub fn tiles_queued(n: i64) {
    TILE_QUEUE.fetch_add(n, Ordering::Relaxed);
}

pub fn tile_queue() -> u64 {
    TILE_QUEUE.load(Ordering::Relaxed).max(0) as u64
}

/// Viewer frames kept for the overlay's graph.
pub const FRAME_HISTORY: usize = 120;

/// A viewer frame slower than this to build counts as slow.
pub const SLOW_FRAME: Duration = Duration::from_millis(50);

static RECORDING: AtomicBool = AtomicBool::new(false);
static LOG_SLOW: AtomicBool = AtomicBool::new(false);
static FRAMES: Mutex<Frames> = Mutex::new(Frames::new());

/// The last [`FRAME_HISTORY`] viewer frames: when each started and how long it took to build.
#[derive(Clone)]
pub struct Frames {
    starts: [Option<Instant>; FRAME_HISTORY],
    builds: [Duration; FRAME_HISTORY],
    /// Index of the next frame's slot.
    next: usize,
    /// Frames slower than [`SLOW_FRAME`] to build since recording began.
    pub slow: u64,
}

impl Frames {
    const fn new() -> Self {
        Frames {
            starts: [None; FRAME_HISTORY],
            builds: [Duration::ZERO; FRAME_HISTORY],
            next: 0,
            slow: 0,
        }
    }

    fn push(&mut self, start: Instant, build: Duration) {
        self.starts[self.next] = Some(start);
        self.builds[self.next] = build;
        self.next = (self.next + 1) % FRAME_HISTORY;
        if build > SLOW_FRAME {
            self.slow += 1;
        }
    }

    /// Frames oldest first: start and build time.
    fn ordered(&self) -> impl Iterator<Item = (Instant, Duration)> + '_ {
        (0..FRAME_HISTORY).filter_map(move |k| {
            let i = (self.next + k) % FRAME_HISTORY;
            Some((self.starts[i]?, self.builds[i]))
        })
    }

    /// Time between consecutive frames, oldest first, at most [`FRAME_HISTORY`] - 1.
    pub fn intervals(&self) -> Vec<Duration> {
        let starts: Vec<Instant> = self.ordered().map(|(s, _)| s).collect();
        starts.windows(2).map(|w| w[1] - w[0]).collect()
    }

    /// Frames that started in the second before `now`.
    pub fn fps(&self, now: Instant) -> usize {
        self.ordered()
            .filter(|(s, _)| now.saturating_duration_since(*s) <= Duration::from_secs(1))
            .count()
    }

    /// The last frame's build time and the longest of the kept ones.
    pub fn build_times(&self) -> (Duration, Duration) {
        let last = self.ordered().last().map_or(Duration::ZERO, |(_, b)| b);
        let max = self.ordered().map(|(_, b)| b).max().unwrap_or_default();
        (last, max)
    }

    /// When the last frame started.
    pub fn last_start(&self) -> Option<Instant> {
        self.ordered().last().map(|(s, _)| s)
    }
}

/// Keep viewer frame times (`on`), and log the slow ones (`log_slow`).
pub fn set_recording(on: bool, log_slow: bool) {
    let was = RECORDING.swap(on || log_slow, Ordering::Relaxed);
    LOG_SLOW.store(log_slow, Ordering::Relaxed);
    if !was {
        *FRAMES.lock().unwrap_or_else(|e| e.into_inner()) = Frames::new();
    }
}

/// Whether viewer frames are being timed.
#[inline]
pub fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

/// A viewer frame began at `start` and took `build` to build.
pub fn frame(start: Instant, build: Duration) {
    if !recording() {
        return;
    }
    FRAMES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(start, build);
    if build > SLOW_FRAME && LOG_SLOW.load(Ordering::Relaxed) {
        log::warn!(
            "slow viewer frame: {:.1} ms to build",
            build.as_secs_f64() * 1000.0
        );
    }
}

/// The kept viewer frames.
pub fn frames() -> Frames {
    FRAMES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_the_last_ones_and_count_a_second_of_them() {
        let mut f = Frames::new();
        let t0 = Instant::now();
        for i in 0..(FRAME_HISTORY as u64 + 30) {
            f.push(
                t0 + Duration::from_millis(i * 20),
                Duration::from_millis(if i == 140 { 60 } else { 2 }),
            );
        }
        let iv = f.intervals();
        assert_eq!(iv.len(), FRAME_HISTORY - 1);
        assert!(iv.iter().all(|d| *d == Duration::from_millis(20)));
        let last = f.last_start().unwrap();
        // 20 ms apart: the frame a second back and the 50 after it.
        assert_eq!(f.fps(last), 51);
        assert_eq!(f.fps(last + Duration::from_secs(5)), 0);
        assert_eq!(f.slow, 1);
        assert_eq!(
            f.build_times(),
            (Duration::from_millis(2), Duration::from_millis(60))
        );
    }
}
