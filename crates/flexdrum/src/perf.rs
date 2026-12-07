//! Counts of the work frames do, for the UI test harness's `bench` (see `docs/perf/panning.md`).
//! Without the `ui-test` feature [`count`] does nothing.

/// A kind of work counted.
#[derive(Clone, Copy, Debug)]
pub enum Work {
    /// `Workspace` rendered: the toolbar, status bar and every region's frame.
    WorkspaceRender,
    /// A region other than the viewer rendered (left, right, filmstrip, library).
    RegionRender,
    /// The viewer region rendered.
    ViewerRender,
    /// A worker job of tiles started.
    TileJob,
    /// A GPUI image was made (each one is uploaded to the GPU when first painted).
    Image,
}

/// How many kinds [`Work`] has.
pub const KINDS: usize = 5;

#[cfg(feature = "ui-test")]
static COUNTS: [std::sync::atomic::AtomicU64; KINDS] =
    [const { std::sync::atomic::AtomicU64::new(0) }; KINDS];

#[inline]
pub fn count(work: Work) {
    #[cfg(feature = "ui-test")]
    COUNTS[work as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(feature = "ui-test"))]
    let _ = work;
}

/// The counts so far, in [`Work`] order.
#[cfg(feature = "ui-test")]
pub fn counts() -> [u64; KINDS] {
    COUNTS
        .each_ref()
        .map(|c| c.load(std::sync::atomic::Ordering::Relaxed))
}
