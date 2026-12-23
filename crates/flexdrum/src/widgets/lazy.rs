//! A cell of a long scrolling grid or strip that is built only when it shows. The grid lays out
//! a box of the cell's size for every item, so it wraps and scrolls as if all of them were
//! there; the cell itself (its elements, text and listeners) is made while the frame is
//! prepared, when its place is known, and only if that place is in the visible area. A frame
//! then costs what the cells in view cost, not what the whole list does.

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
