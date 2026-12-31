//! The workspace's big regions as views of their own, so a frame that changes only one of them
//! (a panel scrolled, a row hovered) draws only that one: GPUI Fast builds again just the
//! innermost view a scroll or hover happened in, and reuses the others.
//!
//! The state stays on `Workspace`: each region renders through its builder. They are cached
//! views, laid out at a fixed style, because a region writes `Workspace` as it renders (the
//! builders take its context), and a cached view is not drawn again for such a write, only for
//! a notification. Each region observes `Workspace` and notifies itself when it does, which is
//! what upstream GPUI needs to draw a cached view again.
//!
//! The toolbar and the status bar are cached too, at their fixed heights. On upstream GPUI a view
//! that draws again redraws its ancestors, so every viewer-only frame (a pan, a crop drag, a
//! hover with the densitometer) renders `Workspace` itself: with the bars cached, that is only
//! the window's frame around the regions.
//!
//! The scan progress readouts (the status bar, the Scan button's footer, the queue and tasks
//! drawer) are views of the same kind, so a progress report, one per band of a scan, draws them
//! and not the panels. The footer and the drawer are not cached (no fixed height): each is
//! laid out as its builder's root, and draws again whenever `Workspace` does. The parts that show progress also observe the report
//! ([`ScannerProgress`]) and draw again when it changes; on upstream GPUI that redraws the view's
//! ancestors too, so the filmstrip's progress rings are drawn by the whole filmstrip region.

use gpui_kit::*;

use super::Workspace;
use super::scan_progress::ScannerProgress;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Left,
    Right,
    Viewer,
    Filmstrip,
    Library,
    StatusBar,
    ScanFooter,
    Drawer,
    /// The open sheet over the window (Settings, Export, the welcome guide...).
    Sheet,
    /// The toolbar (the window's title bar).
    Toolbar,
    /// The job pill in the toolbar: what the scanner does, in every mode.
    JobPill,
    /// The tools in cards over the picture (`tools::cards`).
    Cards,
    /// Setups or History over the picture (`side_panel`).
    Side,
}

impl Part {
    /// A progress readout rather than a region: not cached, and not counted as a region render.
    fn readout(self) -> bool {
        matches!(
            self,
            Part::StatusBar | Part::ScanFooter | Part::Drawer | Part::JobPill
        )
    }

    /// Counted as a region render (the toolbar is chrome, drawn with `Workspace`, like a readout).
    fn counted(self) -> bool {
        !self.readout() && self != Part::Toolbar
    }

    /// Whether a progress report changes what this part draws while a batch is (`batch`) or is not
    /// scanning: a preview's progress shows only in the status bar and the tasks drawer, a
    /// batch's also on the Scan button and the filmstrip's rings.
    fn shows_progress(self, batch: bool) -> bool {
        match self {
            Part::StatusBar | Part::Drawer | Part::JobPill => true,
            Part::ScanFooter | Part::Filmstrip => batch,
            Part::Left
            | Part::Right
            | Part::Viewer
            | Part::Library
            | Part::Sheet
            | Part::Cards
            | Part::Side
            | Part::Toolbar => false,
        }
    }
}

pub(super) struct Region {
    ws: WeakEntity<Workspace>,
    part: Part,
    /// Times this region was asked to draw again, for the repaint flash's color. Counted on the
    /// request, not the render, so redrawing the same state keeps the same color.
    redraws: u64,
    _observe: [Subscription; 2],
}

impl Render for Region {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let part = self.part;
        let timed = matches!(part, Part::Viewer) && crate::perf::recording();
        let start = timed.then(std::time::Instant::now);
        if let Part::Viewer = part {
            crate::perf::count(crate::perf::Work::ViewerRender);
            // A pan draws the viewer alone, dropping tiles as it goes: free their textures.
            crate::render::free_unused_images(window, cx);
        } else if part.counted() {
            crate::perf::count(crate::perf::Work::RegionRender);
        }
        let (el, flash) = self
            .ws
            .update(cx, |ws, cx| {
                let el = match part {
                    Part::Left => ws.left_panel(cx).into_any_element(),
                    Part::Right => ws.right_panel(cx).into_any_element(),
                    Part::Viewer => ws.viewer(cx).into_any_element(),
                    Part::Filmstrip => ws.filmstrip(cx).into_any_element(),
                    Part::Library => ws.library_view(cx).into_any_element(),
                    // Laid out as a root, the bars would take their content's width: a
                    // column stretches them across the window, as the workspace's column does.
                    Part::StatusBar => full_width(ws.status_bar(window, cx).into_any_element()),
                    Part::Toolbar => full_width(ws.toolbar(window, cx)),
                    Part::ScanFooter => ws.scan_footer(cx).into_any_element(),
                    Part::JobPill => ws.job_pill(cx),
                    Part::Drawer => ws.drawer(window, cx),
                    Part::Side => ws.side_layer(cx).into_any_element(),
                    Part::Cards => ws.tool_cards(cx).into_any_element(),
                    Part::Sheet => ws
                        .sheet_layer(window, cx)
                        .unwrap_or_else(|| div().into_any_element()),
                };
                (
                    el,
                    ws.settings.dev.flash_repaints && part.counted() && part != Part::Sheet,
                )
            })
            .unwrap_or_else(|_| (div().into_any_element(), false));
        if let Some(start) = start {
            crate::perf::frame(start, start.elapsed());
        }
        if !flash {
            return el;
        }
        // Settings > Developer: a border whose color changes each time this region is redrawn.
        let hue = (self.redraws as f32 * 0.17).fract();
        div()
            .relative()
            .flex()
            .size_full()
            .child(el)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .border_4()
                    .border_color(hsla(hue, 0.9, 0.55, 0.9)),
            )
            .into_any_element()
    }
}

fn full_width(el: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(el)
        .into_any_element()
}

pub(super) struct Regions {
    left: Entity<Region>,
    right: Entity<Region>,
    viewer: Entity<Region>,
    filmstrip: Entity<Region>,
    library: Entity<Region>,
    status_bar: Entity<Region>,
    scan_footer: Entity<Region>,
    drawer: Entity<Region>,
    sheet: Entity<Region>,
    toolbar: Entity<Region>,
    job_pill: Entity<Region>,
    cards: Entity<Region>,
    side: Entity<Region>,
}

impl Regions {
    pub(super) fn new(
        ws: &Entity<Workspace>,
        progress: &Entity<ScannerProgress>,
        cx: &mut App,
    ) -> Self {
        let mut region = |part| {
            cx.new(|cx| Region {
                ws: ws.downgrade(),
                part,
                redraws: 0,
                _observe: [
                    cx.observe(ws, |r: &mut Region, _, cx| {
                        r.redraws += 1;
                        cx.notify()
                    }),
                    cx.observe(progress, |r: &mut Region, _, cx| {
                        let batch =
                            r.ws.upgrade()
                                .is_some_and(|ws| ws.read(cx).scan_running(cx));
                        if r.part.shows_progress(batch) {
                            r.redraws += 1;
                            cx.notify()
                        }
                    }),
                ],
            })
        };
        Self {
            left: region(Part::Left),
            right: region(Part::Right),
            viewer: region(Part::Viewer),
            filmstrip: region(Part::Filmstrip),
            library: region(Part::Library),
            status_bar: region(Part::StatusBar),
            scan_footer: region(Part::ScanFooter),
            drawer: region(Part::Drawer),
            sheet: region(Part::Sheet),
            toolbar: region(Part::Toolbar),
            job_pill: region(Part::JobPill),
            cards: region(Part::Cards),
            side: region(Part::Side),
        }
    }

    /// Draws the filmstrip again without the other regions.
    pub(super) fn notify_filmstrip(&self, cx: &mut App) {
        Self::notify(&self.filmstrip, cx);
    }

    /// Draws the inspector again without the other regions.
    pub(super) fn notify_right(&self, cx: &mut App) {
        Self::notify(&self.right, cx);
    }

    /// Draws the tool cards again without the other regions.
    pub(super) fn notify_cards(&self, cx: &mut App) {
        Self::notify(&self.cards, cx);
    }

    fn notify(region: &Entity<Region>, cx: &mut App) {
        region.update(cx, |r, cx| {
            r.redraws += 1;
            cx.notify()
        });
    }

    /// Draws the viewer again without the other regions.
    pub(super) fn notify_viewer(&self, cx: &mut App) {
        self.viewer.update(cx, |r, cx| {
            r.redraws += 1;
            cx.notify()
        });
    }

    /// The holder list. Not cached: it is drawn only inside the holder popover, a deferred draw,
    /// and upstream GPUI does not keep a cached view inside a deferred draw right. When the view
    /// around the popover is reused, the cached view keeps text layout ranges from an older
    /// frame, and the next fresh draw of the popover reuses them out of range (a panic in
    /// `LineLayoutCache::reuse_layouts`, seen on Linux, whose menu row moves the ranges).
    pub(super) fn left(&self) -> AnyElement {
        self.left.clone().into_any_element()
    }

    /// Each style matches the root of the region's builder: a cached view is laid out at it.
    pub(super) fn right(&self, mode: super::Mode) -> AnyElement {
        let style = StyleRefinement::default()
            .w(super::panels::inspector_w(mode))
            .flex_shrink_0()
            .h_full();
        self.right.clone().cached(style).into_any_element()
    }

    pub(super) fn viewer(&self) -> AnyElement {
        let style = StyleRefinement::default().flex_1().min_w_0().h_full();
        self.viewer.clone().cached(style).into_any_element()
    }

    /// The tool cards, over the whole picture area.
    pub(super) fn cards(&self) -> AnyElement {
        Self::over_picture(&self.cards)
    }

    /// The layer of Setups or History, over the whole picture area.
    pub(super) fn side(&self) -> AnyElement {
        Self::over_picture(&self.side)
    }

    fn over_picture(region: &Entity<Region>) -> AnyElement {
        let style = StyleRefinement::default()
            .absolute()
            .top_0()
            .left_0()
            .size_full();
        region.clone().cached(style).into_any_element()
    }

    /// At its full height with cells, or as a slim bar with one line when it is empty.
    pub(super) fn filmstrip(&self, empty: bool) -> AnyElement {
        let style = StyleRefinement::default()
            .w_full()
            .h(strip_height(empty))
            .flex_shrink_0();
        self.filmstrip.clone().cached(style).into_any_element()
    }

    pub(super) fn library(&self) -> AnyElement {
        let style = StyleRefinement::default().flex_1().min_w_0().h_full();
        self.library.clone().cached(style).into_any_element()
    }

    /// Cached, at the bar's fixed height: a frame that draws only the viewer reuses it.
    pub(super) fn status_bar(&self) -> AnyElement {
        let style = StyleRefinement::default()
            .w_full()
            .h(px(23.))
            .flex_shrink_0();
        self.status_bar.clone().cached(style).into_any_element()
    }

    /// Cached, at the title bar's height (twice it on Windows and Linux, under the menu row): a
    /// frame that draws only the viewer reuses it.
    pub(super) fn toolbar(&self, menu_row: bool) -> AnyElement {
        // gpui-kit's TITLE_BAR_HEIGHT, which it does not export.
        let rows = if menu_row { 2. } else { 1. };
        let style = StyleRefinement::default()
            .w_full()
            .h(px(34. * rows))
            .flex_shrink_0();
        self.toolbar.clone().cached(style).into_any_element()
    }

    pub(super) fn scan_footer(&self) -> AnyElement {
        self.scan_footer.clone().into_any_element()
    }

    /// Not cached: its width follows what it says.
    pub(super) fn job_pill(&self) -> AnyElement {
        self.job_pill.clone().into_any_element()
    }

    pub(super) fn drawer(&self) -> AnyElement {
        self.drawer.clone().into_any_element()
    }

    /// The open sheet, as a cached view: scrolling it or hovering its rows draws the sheet
    /// alone, not every region behind it.
    pub(super) fn sheet(&self) -> AnyElement {
        let style = StyleRefinement::default().absolute().size_full();
        self.sheet.clone().cached(style).into_any_element()
    }
}

/// The filmstrip card's height: full with cells, a slim bar when it is empty (issue 711). The
/// queue popover and the message details card sit above it.
pub(super) fn strip_height(empty: bool) -> Pixels {
    px(if empty { 32. } else { 128. })
}
