//! A cell of a long scrolling grid or strip that is built only when it shows. The grid lays out
//! a box of the cell's size for every item, so it wraps and scrolls as if all of them were
//! there; the cell itself (its elements, text and listeners) is made while the frame is
//! prepared, when its place is known, and only if that place is in the visible area. A frame
//! then costs what the cells in view cost, not what the whole list does. [`lazy_grid`] lays out
//! one box for all of its cells, for a list with no limit whose cells have one size.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

type Build = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

/// See the module's notes. Made by [`lazy_cell`].
pub struct LazyCell {
    width: Pixels,
    height: Box<dyn Fn(&Window) -> Pixels>,
    build: Option<Build>,
}

/// A cell `width` wide and as high as `height` says, that `build` makes when it is in view.
/// The size must be the one the built cell takes: debug builds check it.
pub fn lazy_cell(
    width: Pixels,
    height: impl Fn(&Window) -> Pixels + 'static,
    build: impl FnOnce(&mut Window, &mut App) -> AnyElement + 'static,
) -> LazyCell {
    LazyCell {
        width,
        height: Box::new(height),
        build: Some(Box::new(build)),
    }
}

/// The height a column takes with these `parts` (paddings, borders, gaps, boxes) and `lines`
/// lines of text of `size`. GPUI snaps each to the screen's pixels on its own, so this does too:
/// the sum snapped once can be a pixel off.
pub fn stacked_height(window: &Window, parts: &[f32], lines: f32, size: f32) -> Pixels {
    let line = window.text_style().line_height;
    let line = line.to_pixels(px(size).into(), window.rem_size());
    let parts = parts.iter().map(|&p| window.pixel_snap(px(p)));
    parts.fold(window.pixel_snap(line) * lines, |sum, p| sum + p)
}

impl Element for LazyCell {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(self.width.into(), (self.height)(window).into()),
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if !window.content_mask().bounds.intersects(&bounds) {
            return None;
        }
        let mut cell = (self.build.take()?)(window, cx);
        let took = cell.layout_as_root(bounds.size.map(AvailableSpace::Definite), window, cx);
        // Against the size asked for, not `bounds`: layout snaps those by where they are too.
        let said = size(window.pixel_snap(self.width), (self.height)(window));
        debug_assert!(
            (took.height - said.height).abs() < px(0.1)
                && (took.width - said.width).abs() < px(0.1),
            "a lazy cell takes {took:?}, not the {said:?} it said"
        );
        cell.prepaint_at(bounds.origin, window, cx);
        Some(cell)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        cell: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(cell) = cell {
            cell.paint(window, cx);
        }
    }
}

/// Where a [`lazy_grid`] was last drawn, and its scroll position. The view keeps it between
/// frames, to move a selection by rows and to scroll a cell into view.
#[derive(Clone, Default)]
pub struct GridPlace {
    pub scroll: ScrollHandle,
    at: Rc<Cell<Placement>>,
    /// The cell to scroll to when the grid is laid out next.
    next: Rc<Cell<Option<usize>>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Placement {
    columns: usize,
    /// The grid's top in the scrolled content, and the heights of a cell and of a row with the
    /// gap below it, points.
    top: f32,
    cell: f32,
    row: f32,
    /// The cells drawn.
    first: usize,
    end: usize,
}

impl Placement {
    /// The scroll offset (0 or less) that shows cell `k` whole, changed from `offset` only as
    /// far as needed, in a view `height` high. The first row shows with what is above it.
    fn reveal(&self, k: usize, offset: f32, height: f32) -> f32 {
        let margin = self.row - self.cell;
        let row = k / self.columns.max(1);
        let y = self.top + row as f32 * self.row;
        let (top, bottom) = (y - margin, y + self.cell + margin);
        if row == 0 {
            0.
        } else if top + offset < 0. || bottom - top > height {
            -top
        } else if bottom + offset > height {
            height - bottom
        } else {
            offset
        }
    }
}

impl GridPlace {
    /// Cells in a row; 1 before the grid was drawn.
    pub fn columns(&self) -> usize {
        self.at.get().columns.max(1)
    }

    /// The cells drawn last: those in view.
    pub fn drawn(&self) -> std::ops::Range<usize> {
        let at = self.at.get();
        at.first..at.end
    }

    /// Scrolls just far enough to show cell `k` whole.
    pub fn reveal(&self, k: usize) {
        let at = self.at.get();
        let offset = self.scroll.offset();
        let height = f32::from(self.scroll.bounds().size.height);
        if at.columns == 0 || height <= 0. {
            return self.reveal_next(k);
        }
        let y = at.reveal(k, offset.y.into(), height);
        self.scroll.set_offset(point(offset.x, px(y)));
    }

    /// Shows cell `k` once the grid is laid out again: for a change of its cells or their size.
    pub fn reveal_next(&self, k: usize) {
        self.next.set(Some(k));
    }
}

type CellSize = Box<dyn Fn(&Window) -> Size<Pixels>>;
type BuildCell = Box<dyn FnMut(usize, &mut Window, &mut App) -> AnyElement>;
type Drawn = Box<dyn FnOnce(std::ops::Range<usize>, bool, &mut Window, &mut App)>;

/// A wrapping grid of `count` cells of one size in a container that scrolls (its handle is
/// `place.scroll`). Only the cells in view cost anything, in layout too, so the grid can hold
/// any number of them. Made by [`lazy_grid`].
pub struct LazyGrid {
    count: usize,
    gap: Pixels,
    size: CellSize,
    place: GridPlace,
    build: BuildCell,
    drawn: Option<Drawn>,
}

/// A grid of `count` cells `gap` apart. `size` is the size each cell that `build` makes takes:
/// debug builds check it. `drawn` is told the cells in view each time the grid is drawn, and
/// whether it scrolled for [`GridPlace::reveal_next`] and so must be drawn again.
pub fn lazy_grid(
    count: usize,
    gap: Pixels,
    place: &GridPlace,
    size: impl Fn(&Window) -> Size<Pixels> + 'static,
    build: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
    drawn: impl FnOnce(std::ops::Range<usize>, bool, &mut Window, &mut App) + 'static,
) -> LazyGrid {
    LazyGrid {
        count,
        gap,
        size: Box::new(size),
        place: place.clone(),
        build: Box::new(build),
        drawn: Some(Box::new(drawn)),
    }
}

/// How many cells `cell` wide and `gap` apart fit side by side in `width`: at least one.
fn columns_in(width: f32, cell: f32, gap: f32) -> usize {
    // A width that is a rounding error short still fits its last cell.
    (((width + gap + 0.01) / (cell + gap)) as usize).max(1)
}

/// The rows of `rows`, each `row` high from `top` on, that show between `from` and `to`.
fn rows_between(rows: usize, top: f32, row: f32, from: f32, to: f32) -> std::ops::Range<usize> {
    let first = ((from - top) / row).floor().max(0.) as usize;
    let end = (((to - top) / row).ceil().max(0.) as usize).min(rows);
    first.min(end)..end
}

impl LazyGrid {
    /// The cell size and the gap on the screen's pixels.
    fn cell(&self, window: &Window) -> (Size<Pixels>, Pixels) {
        let said = (self.size)(window);
        let cell = size(
            window.pixel_snap(said.width),
            window.pixel_snap(said.height),
        );
        (cell, window.pixel_snap(self.gap))
    }
}

impl Element for LazyGrid {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let (cell, gap) = self.cell(window);
        let count = self.count;
        let style = Style {
            flex_shrink: 0.,
            ..Style::default()
        };
        let id = window.request_measured_layout(style, move |known, available, _, _| {
            let across = |n: usize| (cell.width + gap) * n as f32 - gap;
            let room = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(w) => w,
                AvailableSpace::MinContent => cell.width,
                AvailableSpace::MaxContent => across(count.max(1)),
            });
            let columns = columns_in(room.into(), cell.width.into(), gap.into());
            let rows = count.div_ceil(columns);
            size(
                known.width.unwrap_or(across(columns.min(count.max(1)))),
                ((cell.height + gap) * rows as f32 - gap).max(px(0.)),
            )
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let (cell, gap) = self.cell(window);
        let (across, down) = (cell.width + gap, cell.height + gap);
        let columns = columns_in(bounds.size.width.into(), cell.width.into(), gap.into());
        let view = window.content_mask().bounds;
        let rows = rows_between(
            self.count.div_ceil(columns),
            bounds.top().into(),
            down.into(),
            view.top().into(),
            view.bottom().into(),
        );
        let range = (rows.start * columns).min(self.count)..(rows.end * columns).min(self.count);
        let scroll = &self.place.scroll;
        self.place.at.set(Placement {
            columns,
            top: (bounds.top() - scroll.bounds().top() - scroll.offset().y).into(),
            cell: cell.height.into(),
            row: down.into(),
            first: range.start,
            end: range.end,
        });
        let was = scroll.offset();
        if let Some(k) = self.place.next.take()
            && scroll.bounds().size.height > px(0.)
        {
            self.place.reveal(k.min(self.count.saturating_sub(1)));
        }
        let moved = self.place.scroll.offset() != was;
        let space = cell.map(AvailableSpace::Definite);
        let mut cells = Vec::with_capacity(range.len());
        for k in range.clone() {
            let mut built = (self.build)(k, window, cx);
            let took = built.layout_as_root(space, window, cx);
            debug_assert!(
                (took.height - cell.height).abs() < px(0.1)
                    && (took.width - cell.width).abs() < px(0.1),
                "a grid cell takes {took:?}, not the {cell:?} it said"
            );
            let origin = point(across * (k % columns) as f32, down * (k / columns) as f32);
            built.prepaint_at(bounds.origin + origin, window, cx);
            cells.push(built);
        }
        if let Some(drawn) = self.drawn.take() {
            drawn(range, moved, window, cx);
        }
        cells
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        cells: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for cell in cells {
            cell.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Placement, columns_in, rows_between};

    #[test]
    fn a_grid_fits_whole_cells_and_at_least_one() {
        assert_eq!(columns_in(348., 168., 12.), 2);
        assert_eq!(columns_in(347., 168., 12.), 1);
        assert_eq!(columns_in(20., 168., 12.), 1);
    }

    #[test]
    fn only_rows_in_view_are_drawn() {
        // 100 rows of 50 that start at 10, seen through 0 to 120.
        assert_eq!(rows_between(100, 10., 50., 0., 120.), 0..3);
        // Scrolled by 1000.
        assert_eq!(rows_between(100, -990., 50., 0., 120.), 19..23);
        // Scrolled past the end, or not there yet.
        assert_eq!(rows_between(3, -990., 50., 0., 120.), 3..3);
        assert_eq!(rows_between(3, 500., 50., 0., 120.), 0..0);
    }

    #[test]
    fn reveal_scrolls_only_as_far_as_needed() {
        let p = Placement {
            columns: 4,
            top: 12.,
            cell: 100.,
            row: 110.,
            ..Default::default()
        };
        // Row 1 (122 to 222) shows already.
        assert_eq!(p.reveal(5, 0., 300.), 0.);
        // Row 5 (562 to 662) comes up from below, with the gap under it.
        assert_eq!(p.reveal(20, 0., 300.), 300. - 672.);
        // Row 5 comes down from above.
        assert_eq!(p.reveal(20, -2000., 300.), -552.);
        // The first row brings the top of the content with it.
        assert_eq!(p.reveal(0, -2000., 300.), 0.);
    }
}
