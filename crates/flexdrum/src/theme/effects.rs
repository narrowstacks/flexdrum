//! Every depth effect the interface draws: shadows, glows, gradient fills, grain, the translucent
//! inspector and the scan pulse. Widgets ask here and draw what comes back; none of them checks
//! the style itself. Flat returns nothing (solid palette fills, 1 px lines, opaque panels).
//!
//! Rich: soft two-layer shadows with a 1 px inset highlight on cards and buttons, top-lit
//! gradients, the accent glow on Scan only, grain on the ground and cards, and a floating
//! translucent inspector. Shadow alphas are for dark themes; light themes draw them at 0.38 of
//! that. GPUI has no backdrop blur and no blend modes, so the inspector is translucent without
//! blur and the grain is laid over with normal alpha.

use gpui_kit::{Background, BoxShadow, Hsla, black, linear_gradient, point, px, white};

use super::Palette;
use super::model::{SELECTED_TINT, Style};

/// Shadow alphas below are for dark themes; light themes multiply them by this.
const LIGHT_SHADOW: f32 = 0.38;

/// A drop shadow: offset `y` down, blurred `blur`, black at `alpha` (scaled for light themes).
fn drop(p: &Palette, y: f32, blur: f32, alpha: f32) -> BoxShadow {
    let k = if p.dark { 1.0 } else { LIGHT_SHADOW };
    BoxShadow {
        color: black().opacity(alpha * k),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// A 1 px light line along the inside of the top edge.
fn highlight(alpha: f32) -> BoxShadow {
    BoxShadow {
        color: white().opacity(alpha),
        offset: point(px(0.), px(1.)),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: true,
    }
}

/// A glow in `color` all around, blurred `blur`.
fn glow(color: Hsla, blur: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

/// `c` with `t` of white (t > 0) or black (t < 0) laid over it.
fn tint(c: Hsla, t: f32) -> Hsla {
    if t >= 0.0 {
        c.blend(white().opacity(t))
    } else {
        c.blend(black().opacity(-t))
    }
}

/// A top-to-bottom gradient.
fn vertical(top: Hsla, bottom: Hsla) -> Background {
    linear_gradient(
        180.,
        gpui_kit::linear_color_stop(top, 0.),
        gpui_kit::linear_color_stop(bottom, 1.),
    )
}

/// The ground's color `t` (0 top, 1 bottom) of the way down the window: what [`ground_fill`]
/// paints there, for masks that must match it. The solid `app` color when the ground is flat.
pub fn ground_at(p: &Palette, t: f32) -> Hsla {
    match p.style {
        Style::Rich => {
            let (a, b) = ground_stops(p);
            let t = t.clamp(0., 1.);
            let (a, b) = (a.to_rgb(), b.to_rgb());
            gpui_kit::Rgba {
                r: a.r + (b.r - a.r) * t,
                g: a.g + (b.g - a.g) * t,
                b: a.b + (b.b - a.b) * t,
                a: 1.,
            }
            .into()
        }
        Style::Flat => p.app,
    }
}

/// The window ground's top and bottom: `app` 3% lighter and 14% darker.
fn ground_stops(p: &Palette) -> (Hsla, Hsla) {
    (tint(p.app, 0.03), tint(p.app, -0.14))
}

/// Cards in the window and Settings: two soft shadows and a faint top highlight.
pub fn card_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![
            drop(p, 1., 2., 0.35),
            drop(p, 6., 18., 0.30),
            highlight(0.07),
        ],
        Style::Flat => Vec::new(),
    }
}

/// Solid controls that are not buttons of their own kind (Danger buttons).
pub fn control_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![drop(p, 1., 2., 0.40), drop(p, 2., 5., 0.20)],
        Style::Flat => Vec::new(),
    }
}

/// Popovers, menus, sheets and the floating inspector.
pub fn popover_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![drop(p, 10., 30., 0.45), drop(p, 2., 6., 0.30)],
        Style::Flat => Vec::new(),
    }
}

/// The primary button's lift: a top highlight and a drop shadow (its glow is [`primary_glow`]).
pub fn primary_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![highlight(0.30), drop(p, 2., 8., 0.30)],
        Style::Flat => Vec::new(),
    }
}

/// An ordinary (secondary) button's lift: a faint top highlight and a small drop shadow.
pub fn secondary_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![highlight(0.06), drop(p, 1., 2., 0.30)],
        Style::Flat => Vec::new(),
    }
}

/// A selected segment chip: the top highlight only (a shadow would show through its tint).
pub fn chip_highlight(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![highlight(0.06)],
        Style::Flat => Vec::new(),
    }
}

/// The accent glow around the Scan button while it waits (no other button glows).
pub fn primary_glow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![glow(p.accent.opacity(0.35), 16.)],
        Style::Flat => Vec::new(),
    }
}

/// The glow on a scan progress ring: tight on the stroke, wide and soft around the disc.
pub fn progress_glow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![glow(p.accent, 3.), glow(p.accent.opacity(0.45), 12.)],
        Style::Flat => Vec::new(),
    }
}

/// How long one pulse of the Scan button's glow takes, there and back.
pub const PULSE_SECONDS: f32 = 2.4;

/// How many times the Scan button's glow pulses when a batch starts; it then holds still at
/// the pulse's rest (`pulse_glow` at 0) for the rest of the batch, so a long batch draws no
/// frames for it. The performance profile (#352) is to set 0 (no pulse) under Reduced.
pub const PULSE_CYCLES: u32 = 3;

/// Whether the Scan button pulses while scanning (reduced motion turns it off as well).
pub fn scan_pulse(p: &Palette) -> bool {
    match p.style {
        Style::Rich => true,
        Style::Flat => false,
    }
}

/// The Scan button's glow `t` (0..1, already eased) of the way through a pulse: blur 6 at 30%
/// to blur 20 at 65%.
pub fn pulse_glow(p: &Palette, t: f32) -> Vec<BoxShadow> {
    if !scan_pulse(p) {
        return Vec::new();
    }
    let t = t.clamp(0., 1.);
    vec![glow(p.accent.opacity(0.30 + 0.35 * t), 6. + 14. * t)]
}

/// The window's ground behind the panels; None: the solid `app` color.
pub fn ground_fill(p: &Palette) -> Option<Background> {
    match p.style {
        Style::Rich => {
            let (top, bottom) = ground_stops(p);
            Some(vertical(top, bottom))
        }
        Style::Flat => None,
    }
}

/// A card's fill: the panel lit 4% from the top; None: the solid `panel` color.
pub fn card_fill(p: &Palette) -> Option<Background> {
    match p.style {
        Style::Rich => Some(vertical(tint(p.panel, 0.04), p.panel)),
        Style::Flat => None,
    }
}

/// The primary button's fill: the accent 18% lighter at the top to 8% darker at the bottom;
/// None: the solid accent.
pub fn primary_fill(p: &Palette) -> Option<Background> {
    match p.style {
        Style::Rich => Some(vertical(tint(p.accent, 0.18), tint(p.accent, -0.08))),
        Style::Flat => None,
    }
}

/// An ordinary button's fill: `raised` 5% lighter at the top; None: the solid `raised` color.
pub fn secondary_fill(p: &Palette) -> Option<Background> {
    match p.style {
        Style::Rich => Some(vertical(tint(p.raised, 0.05), p.raised)),
        Style::Flat => None,
    }
}

/// How many times the grain (its 3.5% opacity baked in) is laid over the ground, cards and
/// empty states; the Scan button gets twice this. None: no grain.
pub fn grain(p: &Palette) -> Option<u8> {
    match p.style {
        Style::Rich => Some(1),
        Style::Flat => None,
    }
}

/// The translucent inspector's fill opacity (the panel color) and its cards' (the raised color);
/// 1 is the docked opaque inspector. See [`settle`].
pub fn inspector_opacity(p: &Palette) -> (f32, f32) {
    match p.style {
        Style::Rich => p.inspector_alpha,
        Style::Flat => (1., 1.),
    }
}

/// The opaque colors the inspector's cards come out as over the window ground, at its top and at
/// its bottom (the ground is a gradient in Rich).
pub fn inspector_grounds(p: &Palette) -> [Hsla; 2] {
    let (panel, card) = inspector_opacity(p);
    let (top, bottom) = ground_stops(p);
    match p.style {
        Style::Rich => [top, bottom],
        Style::Flat => [p.app, p.app],
    }
    .map(|base| composite(p, base, panel, card))
}

/// `base` (the ground) under the card's own shadow (GPUI draws a drop shadow under the whole
/// element, so a translucent one shows it), then the panel and a card at these opacities.
fn composite(p: &Palette, base: Hsla, panel: f32, card: f32) -> Hsla {
    let shade = card_shadow(p)
        .iter()
        .filter(|s| !s.inset)
        .fold(1., |clear, s| clear * (1. - s.color.a));
    base.blend(black().opacity(1. - shade))
        .blend(p.panel.opacity(panel))
        .blend(p.raised.opacity(card))
}

/// Fits a new palette to its style. Rich: the inspector's panel at 80% and cards at 45%; where
/// the window ground would pull the text colors under 4.5:1 on them, the cards fainter and the
/// panel more opaque until they read. Then the accent text (and a selected chip's) is taken
/// further from the ground until it reads on both that and the opaque panel.
pub(super) fn settle(p: &mut Palette) {
    if p.style != Style::Rich {
        return;
    }
    // Cards nearer 45% first, fainter before stronger: a raised card lighter than the panel is
    // what pulls dim text under 4.5:1 in the darkest theme.
    let cards = [
        0.45, 0.40, 0.50, 0.35, 0.30, 0.25, 0.20, 0.15, 0.10, 0.05, 0.0,
    ];
    p.inspector_alpha = [0.80, 0.85, 0.90, 0.95, 0.97, 0.99]
        .into_iter()
        .flat_map(|panel| cards.map(|card| (panel, card)))
        .find(|&(panel, card)| {
            let (top, bottom) = ground_stops(p);
            [top, bottom].into_iter().all(|base| {
                let ground = composite(p, base, panel, card);
                plain_texts(p).iter().all(|&t| contrast(t, ground) >= 4.5)
            })
        })
        // Opaque, as docked, with the cards in the panel color.
        .unwrap_or((1., 0.));
    let grounds = inspector_grounds(p);
    let chip = |bg: Hsla| bg.blend(p.accent.opacity(SELECTED_TINT));
    let mut texts: Vec<Hsla> = grounds.to_vec();
    texts.push(p.panel);
    p.accent_text = readable(p.accent_text, &texts, p.dark);
    let chips: Vec<Hsla> = texts.iter().map(|&g| chip(g)).collect();
    p.accent_selected_text = readable(p.accent_selected_text, &chips, p.dark);
}

/// The text colors drawn on the inspector's cards, the accent's aside.
fn plain_texts(p: &Palette) -> [Hsla; 6] {
    [p.fg, p.muted, p.disabled, p.danger, p.ok, p.warn]
}

/// `c`, lightened (dark themes) or darkened in steps of 5% until it reads at 4.5:1 on every one
/// of `grounds`.
pub(crate) fn readable(c: Hsla, grounds: &[Hsla], dark: bool) -> Hsla {
    let dir = if dark { 1. } else { -1. };
    (0..=20)
        .map(|i| tint(c, dir * 0.05 * i as f32))
        .find(|&t| grounds.iter().all(|&g| contrast(t, g) >= 4.5))
        .unwrap_or(tint(c, dir))
}

/// WCAG contrast of two opaque colors.
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let l = |c: Hsla| {
        let c = c.to_rgb();
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    };
    let (la, lb) = (l(a), l(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Accent, Brightness, Look, TextSize, ViewerSurround};

    fn look(style: Style) -> Look {
        Look {
            brightness: Brightness::Dark,
            user_theme: None,
            accent: Accent::Amber,
            text_size: TextSize::Normal,
            surround: ViewerSurround::default(),
            style,
        }
    }

    fn palette(style: Style) -> Palette {
        Palette::new(&Brightness::Dark.spec(), &look(style))
    }

    #[test]
    fn flat_draws_no_effects() {
        let p = palette(Style::Flat);
        assert_eq!(p.style, Style::Flat);
        for shadows in [
            card_shadow(&p),
            control_shadow(&p),
            popover_shadow(&p),
            primary_shadow(&p),
            secondary_shadow(&p),
            chip_highlight(&p),
            primary_glow(&p),
            progress_glow(&p),
            pulse_glow(&p, 0.5),
        ] {
            assert!(shadows.is_empty());
        }
        for fill in [
            ground_fill(&p),
            card_fill(&p),
            primary_fill(&p),
            secondary_fill(&p),
        ] {
            assert!(fill.is_none());
        }
        assert!(grain(&p).is_none());
        assert_eq!(inspector_opacity(&p), (1.0, 1.0));
        assert!(!scan_pulse(&p));
        assert_eq!(ground_at(&p, 0.7), p.app);
    }

    #[test]
    fn rich_draws_the_picked_effects() {
        let p = palette(Style::Rich);
        assert_eq!(card_shadow(&p).len(), 3);
        assert!(card_shadow(&p)[2].inset);
        assert_eq!(popover_shadow(&p)[0].blur_radius, px(30.));
        assert_eq!(primary_glow(&p)[0].blur_radius, px(16.));
        assert!(ground_fill(&p).is_some() && primary_fill(&p).is_some());
        assert_eq!(grain(&p), Some(1));
        assert!(scan_pulse(&p));
        // The pulse runs from blur 6 at 30% to blur 20 at 65%.
        let (lo, hi) = (pulse_glow(&p, 0.)[0].clone(), pulse_glow(&p, 1.)[0].clone());
        assert_eq!((lo.blur_radius, hi.blur_radius), (px(6.), px(20.)));
        assert!((lo.color.a - 0.30).abs() < 1e-4 && (hi.color.a - 0.65).abs() < 1e-4);
        // The ground runs from 3% lighter than `app` to 14% darker.
        assert!(ground_at(&p, 0.).l > p.app.l && ground_at(&p, 1.).l < p.app.l);
    }

    #[test]
    fn light_themes_soften_shadows() {
        let mut l = look(Style::Rich);
        l.brightness = Brightness::Light;
        let light = Palette::new(&Brightness::Light.spec(), &l);
        let dark = palette(Style::Rich);
        let (a, b) = (
            card_shadow(&light)[1].color.a,
            card_shadow(&dark)[1].color.a,
        );
        assert!((a - b * LIGHT_SHADOW).abs() < 1e-4);
    }

    /// The floating inspector is 80% / 45% where that keeps its text readable, and more opaque
    /// where a viewer surround would not: every text color reads at 4.5:1 on it in every built-in
    /// theme, accent and surround.
    #[test]
    fn floating_inspector_text_reads_on_every_surround() {
        for b in Brightness::ALL {
            for surround in ViewerSurround::ALL {
                for accent in Accent::ALL {
                    let l = Look {
                        brightness: b,
                        surround,
                        accent,
                        ..look(Style::Rich)
                    };
                    let p = Palette::new(&b.spec(), &l);
                    let chip = |bg: Hsla| bg.blend(p.accent.opacity(SELECTED_TINT));
                    let what = format!("{b:?} {surround:?} {accent:?}");
                    for ground in inspector_grounds(&p) {
                        for (t, bg) in plain_texts(&p)
                            .into_iter()
                            .chain([p.accent_text])
                            .map(|t| (t, ground))
                            .chain([
                                (p.accent_text, p.panel),
                                (p.accent_selected_text, chip(ground)),
                                (p.accent_selected_text, chip(p.panel)),
                            ])
                        {
                            let r = contrast(t, bg);
                            assert!(r >= 4.5, "{what}: {r:.2}:1");
                        }
                    }
                }
            }
        }
        let p = palette(Style::Rich);
        assert_eq!(inspector_opacity(&p), (0.80, 0.45));
    }

    /// Muted text on cards reads at 4.5:1 in every built-in theme and style: on `raised`, on the
    /// lit top of the card fill, on the floating inspector's cards, and (as `row_muted`) on the
    /// hover and selection fill of rows and cards.
    #[test]
    fn muted_text_reads_on_cards_in_every_builtin_theme() {
        use crate::widgets::tone::{row_muted, selection_fill};
        for b in Brightness::ALL {
            for style in [Style::Rich, Style::Flat] {
                let l = Look {
                    brightness: b,
                    ..look(style)
                };
                let p = Palette::new(&b.spec(), &l);
                for (bg, on) in [
                    (p.raised, "raised"),
                    (tint(p.panel, 0.04), "the card fill's top"),
                    (inspector_grounds(&p)[0], "an inspector card at the top"),
                    (inspector_grounds(&p)[1], "an inspector card at the bottom"),
                ] {
                    let r = contrast(p.muted, bg);
                    assert!(r >= 4.5, "{b:?} {style:?}: muted on {on} is {r:.2}:1");
                }
                for (bg, on) in [(selection_fill(&p), "selection"), (p.hover, "hover")] {
                    let r = contrast(row_muted(&p), bg);
                    assert!(r >= 4.5, "{b:?} {style:?}: row muted on {on} is {r:.2}:1");
                }
            }
        }
    }

    #[test]
    fn a_theme_style_overrides_the_setting() {
        let mut spec = Brightness::Dark.spec();
        spec.style = Some(Style::Flat);
        assert_eq!(Palette::new(&spec, &look(Style::Rich)).style, Style::Flat);
        assert_eq!(palette(Style::Rich).style, Style::Rich);
    }
}
