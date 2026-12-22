//! Every depth effect the interface draws: shadows, rings, the translucent inspector and the scan
//! pulse. Widgets ask here and draw what comes back; none of them checks the style itself. Flat
//! returns nothing (solid palette fills, 1 px lines, opaque panels).
//!
//! Rich is quiet depth: solid fills, see-through hairline edges, and shadows only under what
//! floats (the inspector, popovers, sheets). Cards on the ground stand out by their tone, not by
//! a shadow. The primary button has a faint top highlight; Scan gets a soft accent ring only while
//! a batch runs, and selected rows take a light accent tint. No gradients, grain or glows at rest.
//! Shadow alphas are for dark themes; light themes draw them at 0.38 of that. GPUI has no backdrop
//! blur, so the inspector is translucent without blur.

use gpui_kit::{BoxShadow, Hsla, black, point, px, white};

use super::Palette;
use super::model::{SELECTED_TINT, Style};

/// Shadow alphas below are for dark themes; light themes multiply them by this.
const LIGHT_SHADOW: f32 = 0.38;

/// The accent's opacity in a selected row or card's fill (Rich).
const SELECTION_TINT: f32 = 0.14;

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

/// A ring in `color` around the element, `spread` wide and softened by `blur`.
fn ring(color: Hsla, spread: f32, blur: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// A glow in `color` all around, blurred `blur`.
fn glow(color: Hsla, blur: f32) -> BoxShadow {
    ring(color, 0., blur)
}

/// `c` with `t` of white (t > 0) or black (t < 0) laid over it.
fn tint(c: Hsla, t: f32) -> Hsla {
    if t >= 0.0 {
        c.blend(white().opacity(t))
    } else {
        c.blend(black().opacity(-t))
    }
}

/// The 1 px edge of cards, sheets and popovers. Rich: a hairline of white at 7.5% (black at 9% in
/// light themes) that lets the surface's own tone show through; Flat: the theme's border.
pub fn edge(p: &Palette) -> Hsla {
    match p.style {
        Style::Rich if p.dark => white().opacity(0.075),
        Style::Rich => black().opacity(0.09),
        Style::Flat => p.border,
    }
}

/// Under what floats over the window: the translucent inspector. A soft wide shadow and a tight
/// one under the edge.
pub fn float_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![drop(p, 12., 32., 0.28), drop(p, 1., 2., 0.20)],
        Style::Flat => Vec::new(),
    }
}

/// Popovers, menus and sheets.
pub fn popover_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![drop(p, 16., 40., 0.35), drop(p, 2., 6., 0.20)],
        Style::Flat => Vec::new(),
    }
}

/// The primary button's faint top highlight over its solid accent fill.
pub fn primary_shadow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![highlight(0.14)],
        Style::Flat => Vec::new(),
    }
}

/// The glow on a scan progress ring: tight on the stroke, wide and soft around the disc. It shows
/// only while a scan runs.
pub fn progress_glow(p: &Palette) -> Vec<BoxShadow> {
    match p.style {
        Style::Rich => vec![glow(p.accent, 3.), glow(p.accent.opacity(0.45), 12.)],
        Style::Flat => Vec::new(),
    }
}

/// How long one pulse of the Scan button's ring takes, there and back.
pub const PULSE_SECONDS: f32 = 2.4;

/// Whether the Scan button pulses while scanning (reduced motion turns it off as well).
pub fn scan_pulse(p: &Palette) -> bool {
    match p.style {
        Style::Rich => true,
        Style::Flat => false,
    }
}

/// The Scan button's ring `t` (0..1, already eased) of the way through a pulse, while a batch
/// scans: the accent at 18%, 1.5 px wide at rest, to the accent at 32%, 4 px wide.
pub fn pulse_glow(p: &Palette, t: f32) -> Vec<BoxShadow> {
    if !scan_pulse(p) {
        return Vec::new();
    }
    let t = t.clamp(0., 1.);
    vec![ring(p.accent.opacity(0.18 + 0.14 * t), 1.5 + 2.5 * t, 1.)]
}

/// The fill of a selected row or card. Rich: the accent at 14% over the panel; None: the
/// neutral hover fill (and its ring, see [`selection_ring`]).
pub fn selection_fill(p: &Palette) -> Option<Hsla> {
    match p.style {
        Style::Rich => Some(p.panel.blend(p.accent.opacity(SELECTION_TINT))),
        Style::Flat => None,
    }
}

/// Whether a selected row or card draws the 1 px ring around its fill (Flat only: Rich's tint is
/// enough).
pub fn selection_ring(p: &Palette) -> bool {
    p.style == Style::Flat
}

/// The translucent inspector's fill opacity (the panel color) and its cards' (the raised color);
/// 1 is the docked opaque inspector. See [`settle`].
pub fn inspector_opacity(p: &Palette) -> (f32, f32) {
    match p.style {
        Style::Rich => p.inspector_alpha,
        Style::Flat => (1., 1.),
    }
}

/// The opaque color the inspector's cards come out as over the window ground.
pub fn inspector_ground(p: &Palette) -> Hsla {
    let (panel, card) = inspector_opacity(p);
    composite(p, p.app, panel, card)
}

/// `base` (the ground) under the inspector's own shadow (GPUI draws a drop shadow under the whole
/// element, so a translucent one shows it), then the panel and a card at these opacities.
fn composite(p: &Palette, base: Hsla, panel: f32, card: f32) -> Hsla {
    let shade = float_shadow(p)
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
            let ground = composite(p, p.app, panel, card);
            plain_texts(p).iter().all(|&t| contrast(t, ground) >= 4.5)
        })
        // Opaque, as docked, with the cards in the panel color.
        .unwrap_or((1., 0.));
    let texts = [inspector_ground(p), p.panel];
    p.accent_text = readable(p.accent_text, &texts, p.dark);
    let chips = texts.map(|g| g.blend(p.accent.opacity(SELECTED_TINT)));
    p.accent_selected_text = readable(p.accent_selected_text, &chips, p.dark);
}

/// The text colors drawn on the inspector's cards, the accent's aside.
fn plain_texts(p: &Palette) -> [Hsla; 6] {
    [p.fg, p.muted, p.disabled, p.danger, p.ok, p.warn]
}

/// `c`, lightened (dark themes) or darkened in steps of 5% until it reads at 4.5:1, the ratio for
/// text, on every one of `grounds`.
pub(crate) fn readable(c: Hsla, grounds: &[Hsla], dark: bool) -> Hsla {
    readable_at(c, grounds, dark, 4.5)
}

/// [`readable`] at 3:1, the ratio for icons, so the color changes less.
pub(crate) fn readable_icon(c: Hsla, grounds: &[Hsla], dark: bool) -> Hsla {
    readable_at(c, grounds, dark, 3.)
}

fn readable_at(c: Hsla, grounds: &[Hsla], dark: bool, ratio: f32) -> Hsla {
    let dir = if dark { 1. } else { -1. };
    (0..=20)
        .map(|i| tint(c, dir * 0.05 * i as f32))
        .find(|&t| grounds.iter().all(|&g| contrast(t, g) >= ratio))
        .unwrap_or(tint(c, dir))
}

/// WCAG contrast of two opaque colors.
pub(crate) fn contrast(a: Hsla, b: Hsla) -> f32 {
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
            follow_system: false,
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
            float_shadow(&p),
            popover_shadow(&p),
            primary_shadow(&p),
            progress_glow(&p),
            pulse_glow(&p, 0.5),
        ] {
            assert!(shadows.is_empty());
        }
        assert_eq!(edge(&p), p.border);
        assert!(selection_fill(&p).is_none() && selection_ring(&p));
        assert_eq!(inspector_opacity(&p), (1.0, 1.0));
        assert!(!scan_pulse(&p));
    }

    #[test]
    fn rich_draws_quiet_depth() {
        let p = palette(Style::Rich);
        // Only what floats casts a shadow; the primary button keeps a faint top line.
        assert_eq!(float_shadow(&p)[0].blur_radius, px(32.));
        assert_eq!(popover_shadow(&p)[0].blur_radius, px(40.));
        assert!(primary_shadow(&p).iter().all(|s| s.inset));
        // A see-through hairline, not the opaque border.
        assert!(edge(&p).a < 0.1);
        assert!(selection_fill(&p).is_some() && !selection_ring(&p));
        assert!(scan_pulse(&p));
        // The ring runs from 1.5 px at 18% at rest to 4 px at 32%.
        let (lo, hi) = (pulse_glow(&p, 0.)[0].clone(), pulse_glow(&p, 1.)[0].clone());
        assert_eq!((lo.spread_radius, hi.spread_radius), (px(1.5), px(4.)));
        assert!((lo.color.a - 0.18).abs() < 1e-4 && (hi.color.a - 0.32).abs() < 1e-4);
    }

    #[test]
    fn light_themes_soften_shadows() {
        let mut l = look(Style::Rich);
        l.brightness = Brightness::Light;
        let light = Palette::new(&Brightness::Light.spec(), &l);
        let dark = palette(Style::Rich);
        let (a, b) = (
            popover_shadow(&light)[0].color.a,
            popover_shadow(&dark)[0].color.a,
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
                    {
                        let ground = inspector_ground(&p);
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
    /// floating inspector's cards, and (as `row_muted`) on the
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
                    (inspector_ground(&p), "an inspector card"),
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
