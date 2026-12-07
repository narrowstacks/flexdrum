//! Cards: the window's regions on the ground, and the cards of Rich's translucent inspector.

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::theme::{Palette, effects, texture};

/// A layered card: `content` on a panel tile with the theme's card radius over the window
/// ground, with the style's shadow, fill and grain. GPUI clips children to rectangles only, so a
/// ring in the ground's color masks the four corners over whatever the content paints, and a
/// 1 px border line separates the card from the ground.
pub fn card(content: AnyElement, p: &Palette) -> Div {
    ground_card(content, p, true)
}

/// A [`card`] without grain, for regions that are pictures (the viewer) or rows of them (the
/// filmstrip, the library).
pub fn picture_card(content: AnyElement, p: &Palette) -> Div {
    ground_card(content, p, false)
}

fn ground_card(content: AnyElement, p: &Palette, grain: bool) -> Div {
    let r = px(p.radius.card);
    div()
        .relative()
        .rounded(r)
        .overflow_hidden()
        .shadow(effects::card_shadow(p))
        .bg(effects::card_fill(p).unwrap_or(p.panel.into()))
        .when(grain, |d| d.children(texture::grain(p, 1, r)))
        .child(content)
        .child(corner_mask(*p, r))
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(r)
                .border_1()
                .border_color(p.border),
        )
}

/// Paints the ground over the card's corners outside its radius: a ring of width `r` around the
/// card, in the ground's color where the card's top and bottom are (the ground can be a
/// gradient down the window).
fn corner_mask(p: Palette, r: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let height = window.viewport_size().height;
            let half = bounds.size.height / 2.;
            let top = Bounds::new(bounds.origin, size(bounds.size.width, half));
            let bottom = Bounds::new(
                bounds.origin + point(px(0.), half),
                size(bounds.size.width, bounds.size.height - half),
            );
            for (part, y) in [(top, bounds.top()), (bottom, bounds.bottom())] {
                let color = effects::ground_at(&p, y / height);
                window.with_content_mask(Some(ContentMask { bounds: part }), |window| {
                    window.paint_quad(quad(
                        bounds.dilate(r),
                        Corners::all(r * 2.),
                        transparent_black(),
                        Edges::all(r),
                        color,
                        BorderStyle::Solid,
                    ));
                });
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A card of the inspector in Rich: `panel` and `raised` at the style's opacities over the window
/// ground, with the card shadow and grain. Its fill is rounded by itself, so nothing behind it
/// needs masking; it takes the same room as a [`card`].
pub fn inspector_card(content: AnyElement, p: &Palette) -> Div {
    let r = px(p.radius.card);
    let (panel, card) = effects::inspector_opacity(p);
    div()
        .relative()
        .rounded(r)
        .overflow_hidden()
        .bg(p.panel.opacity(panel))
        .shadow(effects::card_shadow(p))
        .child(div().absolute().inset_0().bg(p.raised.opacity(card)))
        .children(texture::grain(p, 1, r))
        .child(content)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(r)
                .border_1()
                .border_color(white().opacity(0.07)),
        )
}
