//! The workspace's big regions as views of their own, so a frame that changes only one of them
//! (a panel scrolled, a row hovered) draws only that one: GPUI Fast builds again just the
//! innermost view a scroll or hover happened in, and reuses the others.
//!
//! The state stays on `Workspace`: each region renders through its builder. They are cached
//! views, laid out at a fixed style, because a region writes `Workspace` as it renders (the
//! builders take its context), and a cached view is not drawn again for such a write, only for
//! a notification. Each region observes `Workspace` and notifies itself when it does, which is
//! what upstream GPUI needs to draw a cached view again.

use gpui_kit::*;

use super::Workspace;

#[derive(Clone, Copy)]
enum Part {
    Left,
    Right,
    Viewer,
    Filmstrip,
    Library,
}

pub(super) struct Region {
    ws: WeakEntity<Workspace>,
    part: Part,
    _observe: Subscription,
}

impl Render for Region {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let part = self.part;
        if let Part::Viewer = part {
            crate::perf::count(crate::perf::Work::ViewerRender);
            // A pan draws the viewer alone, dropping tiles as it goes: free their textures.
            crate::render::free_unused_images(window, cx);
        } else {
            crate::perf::count(crate::perf::Work::RegionRender);
        }
        self.ws
            .update(cx, |ws, cx| match part {
                Part::Left => ws.left_panel(cx).into_any_element(),
                Part::Right => ws.right_panel(cx).into_any_element(),
                Part::Viewer => ws.viewer(cx).into_any_element(),
                Part::Filmstrip => ws.filmstrip(cx).into_any_element(),
                Part::Library => ws.library_view(cx).into_any_element(),
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

pub(super) struct Regions {
    left: Entity<Region>,
    right: Entity<Region>,
    viewer: Entity<Region>,
    filmstrip: Entity<Region>,
    library: Entity<Region>,
}

impl Regions {
    pub(super) fn new(ws: &Entity<Workspace>, cx: &mut App) -> Self {
        let mut region = |part| {
            cx.new(|cx| Region {
                ws: ws.downgrade(),
                part,
                _observe: cx.observe(ws, |_, _, cx| cx.notify()),
            })
        };
        Self {
            left: region(Part::Left),
            right: region(Part::Right),
            viewer: region(Part::Viewer),
            filmstrip: region(Part::Filmstrip),
            library: region(Part::Library),
        }
    }

    /// Draws the viewer again without the other regions.
    pub(super) fn notify_viewer(&self, cx: &mut App) {
        self.viewer.update(cx, |_, cx| cx.notify());
    }

    /// Each style matches the root of the region's builder: a cached view is laid out at it.
    pub(super) fn left(&self) -> AnyElement {
        let style = StyleRefinement::default()
            .w(px(232.))
            .flex_shrink_0()
            .h_full();
        self.left.clone().cached(style).into_any_element()
    }

    pub(super) fn right(&self) -> AnyElement {
        let style = StyleRefinement::default()
            .w(px(300.))
            .flex_shrink_0()
            .h_full();
        self.right.clone().cached(style).into_any_element()
    }

    pub(super) fn viewer(&self) -> AnyElement {
        let style = StyleRefinement::default().flex_1().min_w_0().h_full();
        self.viewer.clone().cached(style).into_any_element()
    }

    pub(super) fn filmstrip(&self) -> AnyElement {
        let style = StyleRefinement::default()
            .w_full()
            .h(px(128.))
            .flex_shrink_0();
        self.filmstrip.clone().cached(style).into_any_element()
    }

    pub(super) fn library(&self) -> AnyElement {
        let style = StyleRefinement::default().flex_1().min_w_0().h_full();
        self.library.clone().cached(style).into_any_element()
    }
}
