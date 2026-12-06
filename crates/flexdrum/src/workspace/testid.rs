//! Element ids for the offscreen UI tests. `tid("film-bw-pos", element)` records where the
//! element is drawn so a script can `click-id film-bw-pos` instead of clicking coordinates.
//! Without the `ui-test` feature `tid` returns the element untouched and costs nothing.

/// An element that records where it is drawn; with the `ui-test` feature off, the element itself.
#[cfg(not(feature = "ui-test"))]
pub type Tagged<E> = E;

#[cfg(not(feature = "ui-test"))]
pub(crate) fn tid<E>(_id: impl std::fmt::Display, element: E) -> E {
    element
}

#[cfg(feature = "ui-test")]
pub(crate) use recording::tid;

#[cfg(feature = "ui-test")]
pub use recording::{Placed, Tagged, TestIds};

#[cfg(feature = "ui-test")]
mod recording {
    use std::collections::HashMap;

    use gpui_kit::*;

    /// Where a tagged element was last drawn, in window coordinates after scrolling.
    #[derive(Clone, Copy, Debug)]
    pub struct Placed {
        /// The element's full bounds, even where a scrolled panel clips them.
        pub bounds: Bounds<Pixels>,
        /// The visible area its nearest clipping ancestor leaves (the scrolled panel's viewport).
        pub clip: Bounds<Pixels>,
    }

    /// Every tagged element drawn since the last [`TestIds::clear`].
    #[derive(Default)]
    pub struct TestIds(HashMap<SharedString, Placed>);

    impl Global for TestIds {}

    impl TestIds {
        pub fn clear(cx: &mut App) {
            cx.default_global::<Self>().0.clear();
        }

        pub fn get(cx: &App, id: &str) -> Option<Placed> {
            cx.try_global::<Self>()?.0.get(id).copied()
        }

        pub fn all(cx: &App) -> Vec<(SharedString, Placed)> {
            cx.try_global::<Self>()
                .map(|t| t.0.iter().map(|(k, v)| (k.clone(), *v)).collect())
                .unwrap_or_default()
        }
    }

    /// Ids are lower case words joined by dashes, so scripts can write them without quoting:
    /// "pref-film-B&W neg" becomes "pref-film-b-w-neg".
    fn slug(id: &str) -> SharedString {
        let mut out = String::new();
        for c in id.chars() {
            if c.is_alphanumeric() {
                out.extend(c.to_lowercase());
            } else if !out.ends_with('-') {
                out.push('-');
            }
        }
        out.trim_end_matches('-').to_string().into()
    }

    pub(crate) fn tid<E: IntoElement>(
        id: impl std::fmt::Display,
        element: E,
    ) -> Tagged<E::Element> {
        Tagged {
            id: slug(&id.to_string()),
            child: element.into_element(),
        }
    }

    /// Lays out and paints exactly like its child and keeps the child's builder methods, so it can
    /// stand in for it mid-chain (`.on_click`, `.flex_1`, `.child`); it only notes the bounds.
    pub struct Tagged<E> {
        id: SharedString,
        child: E,
    }

    // GPUI Fast already implements IntoElement for every Element.
    #[cfg(not(feature = "gpui-fast"))]
    impl<E: Element> IntoElement for Tagged<E> {
        type Element = Self;
        fn into_element(self) -> Self {
            self
        }
    }

    impl<E: Styled> Styled for Tagged<E> {
        fn style(&mut self) -> &mut StyleRefinement {
            self.child.style()
        }
    }

    impl<E: InteractiveElement> InteractiveElement for Tagged<E> {
        fn interactivity(&mut self) -> &mut Interactivity {
            self.child.interactivity()
        }
    }

    impl<E: StatefulInteractiveElement> StatefulInteractiveElement for Tagged<E> {}

    impl<E: ParentElement> ParentElement for Tagged<E> {
        fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
            self.child.extend(elements);
        }
    }

    impl<E: Element> Element for Tagged<E> {
        type RequestLayoutState = E::RequestLayoutState;
        type PrepaintState = E::PrepaintState;

        fn id(&self) -> Option<ElementId> {
            self.child.id()
        }

        fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
            self.child.source_location()
        }

        fn request_layout(
            &mut self,
            id: Option<&GlobalElementId>,
            inspector_id: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, Self::RequestLayoutState) {
            self.child.request_layout(id, inspector_id, window, cx)
        }

        fn prepaint(
            &mut self,
            id: Option<&GlobalElementId>,
            inspector_id: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            state: &mut Self::RequestLayoutState,
            window: &mut Window,
            cx: &mut App,
        ) -> Self::PrepaintState {
            let clip = window.content_mask().bounds;
            cx.default_global::<TestIds>()
                .0
                .insert(self.id.clone(), Placed { bounds, clip });
            self.child
                .prepaint(id, inspector_id, bounds, state, window, cx)
        }

        fn paint(
            &mut self,
            id: Option<&GlobalElementId>,
            inspector_id: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            state: &mut Self::RequestLayoutState,
            prepaint: &mut Self::PrepaintState,
            window: &mut Window,
            cx: &mut App,
        ) {
            self.child
                .paint(id, inspector_id, bounds, state, prepaint, window, cx);
        }
    }
}
