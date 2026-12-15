//! Cards: the window's regions on the ground, and the cards of Rich's translucent inspector.

use gpui_kit::*;

use crate::theme::{Palette, effects};

/// A card: `content` on a panel tile with the theme's card radius over the window ground, edged
/// by the style's 1 px line. GPUI clips children to rectangles only, so a ring in the ground's
/// color masks the four corners over whatever the content paints.
pub fn card(content: AnyElement, p: &Palette) -> Div {
    let r = px(p.radius.card);
    div()
        .relative()
        .rounded(r)
        .overflow_hidden()
        .bg(p.panel)
        .child(content)
        .child(corner_mask(p.app, r))
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(r)
                .border_1()
                .border_color(effects::edge(p)),
        )
}

/// Paints the ground over the card's corners outside its radius: a ring of width `r` around the
/// card in `ground`.
fn corner_mask(ground: Hsla, r: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_quad(quad(
                    bounds.dilate(r),
                    Corners::all(r * 2.),
                    transparent_black(),
                    Edges::all(r),
                    ground,
                    BorderStyle::Solid,
                ));
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A card of the inspector in Rich: `panel` and `raised` at the style's opacities over the window
/// ground, with the floating shadow. Its fill is rounded by itself, so nothing behind it
/// needs masking; it takes the same room as a [`card`].
pub fn inspector_card(content: AnyElement, p: &Palette) -> Div {
    let r = px(p.radius.card);
    let (panel, card) = effects::inspector_opacity(p);
    div()
        .relative()
        .rounded(r)
        .overflow_hidden()
        .bg(p.panel.opacity(panel))
        .shadow(effects::float_shadow(p))
        .child(div().absolute().inset_0().bg(p.raised.opacity(card)))
        .child(content)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(r)
                .border_1()
                .border_color(effects::edge(p)),
        )
}
