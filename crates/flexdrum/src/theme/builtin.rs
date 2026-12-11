//! The four built-in themes, Black to Light, expressed in the theme model.

use super::model::{Color, Radii, Semantic, Surfaces, Text, ThemeSpec};
use super::type_scale::TypeScale;

/// The built-in themes (the setting keeps its old name so settings files stay valid).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Brightness {
    Black,
    Dark,
    Medium,
    Light,
}

impl Brightness {
    pub const ALL: [Brightness; 4] = [
        Brightness::Black,
        Brightness::Dark,
        Brightness::Medium,
        Brightness::Light,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Brightness::Black => "Black",
            Brightness::Dark => "Dark",
            Brightness::Medium => "Medium",
            Brightness::Light => "Light",
        }
    }

    /// The theme's name as shown; [`Brightness::label`] stays the English id.
    pub fn name(self) -> String {
        match self {
            Brightness::Black => crate::t!("appearance-black"),
            Brightness::Dark => crate::t!("appearance-dark"),
            Brightness::Medium => crate::t!("appearance-medium"),
            Brightness::Light => crate::t!("appearance-light"),
        }
    }

    pub fn from_label(s: &str) -> Option<Brightness> {
        Brightness::ALL
            .into_iter()
            .find(|b| b.label().eq_ignore_ascii_case(s))
    }

    pub fn spec(self) -> ThemeSpec {
        // The app ground is darker than the panels' cards in every theme. Per theme:
        // [app, panel, raised, hover, border, viewer, control],
        // [fg, muted, disabled, on_control], [danger, ok, warn].
        let (s, t, sem) = match self {
            Brightness::Black => (
                [
                    0x09090a, 0x151517, 0x1f1f22, 0x2a2a2e, 0x2c2c30, 0x09090a, 0xa9a9ae,
                ],
                [0xe4e4e6, 0x8f8f96, 0x808086, 0x17171a],
                [0xff6369, 0x46a758, 0xf5b83d],
            ),
            Brightness::Dark => (
                [
                    0x161618, 0x232326, 0x2e2e32, 0x38383d, 0x3a3a40, 0x141415, 0xb4b4ba,
                ],
                [0xe8e8ea, 0xa2a2a9, 0x8e8e94, 0x17171a],
                [0xff6369, 0x4cb35f, 0xf5b83d],
            ),
            Brightness::Medium => (
                [
                    0x333333, 0x424242, 0x4d4d4d, 0x595959, 0x2a2a2a, 0x303030, 0xd0d0d0,
                ],
                [0xf2f2f2, 0xcacaca, 0xb4b4b4, 0x17171a],
                [0xff9a97, 0x7ad08a, 0xf5c04f],
            ),
            Brightness::Light => (
                [
                    0xd2d2d5, 0xe9e9eb, 0xf7f7f8, 0xdcdcdf, 0x9c9ca3, 0xbdbdc0, 0x5a5a60,
                ],
                [0x1c1c1f, 0x4f4f55, 0x646469, 0xffffff],
                [0xb42126, 0x23692f, 0x8f5508],
            ),
        };
        let c = Color;
        ThemeSpec {
            name: self.label().into(),
            dark: self != Brightness::Light,
            surfaces: Surfaces {
                app: c(s[0]),
                panel: c(s[1]),
                raised: c(s[2]),
                hover: c(s[3]),
                border: c(s[4]),
                viewer: c(s[5]),
                control: c(s[6]),
            },
            text: Text {
                fg: c(t[0]),
                muted: c(t[1]),
                disabled: c(t[2]),
                on_control: c(t[3]),
            },
            accent: None,
            on_accent: None,
            accent_text: None,
            // Built-in themes follow the style chosen in Settings.
            style: None,
            semantic: Semantic {
                danger: c(sem[0]),
                ok: c(sem[1]),
                warn: c(sem[2]),
            },
            radius: Radii {
                control: 6.0,
                card: 10.0,
            },
            type_scale: TypeScale::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::accent::Accent;
    use super::super::model::{INK, SELECTED_TINT, WHITE, accent_colors, contrast};
    use super::*;

    /// WCAG AA for normal text.
    const AA: f32 = 4.5;

    #[test]
    fn text_meets_aa_in_every_builtin_theme() {
        for b in Brightness::ALL {
            let th = b.spec();
            let (s, t, m) = (&th.surfaces, &th.text, &th.semantic);
            let name = b.label();
            let check = |what: &str, fg: Color, bg: Color, bg_name: &str| {
                let r = contrast(fg, bg);
                assert!(r >= AA, "{name}: {what} on {bg_name} is {r:.2}:1");
            };
            for (bg, bn) in [(s.app, "app"), (s.panel, "panel"), (s.raised, "raised")] {
                check("fg", t.fg, bg, bn);
            }
            for (bg, bn) in [(s.panel, "panel"), (s.raised, "raised")] {
                check("muted", t.muted, bg, bn);
            }
            check("disabled", t.disabled, s.panel, "panel");
            check("warn", m.warn, s.panel, "panel");
            check("danger", m.danger, s.panel, "panel");
            check("ok", m.ok, s.panel, "panel");
            // Disabled still reads as dimmer than muted.
            assert!(
                contrast(t.disabled, s.panel) < contrast(t.muted, s.panel),
                "{name}"
            );
            // Checked boxes and slider fills stand out from the panel (non-text 3:1).
            let r = contrast(s.control, s.panel);
            assert!(r >= 3.0, "{name}: control on panel is {r:.2}:1");
        }
    }

    /// Every accent in every built-in theme: text and icons on the fill (toggled icon tiles,
    /// primary buttons), the accent as text on the panel and on a selected chip reach 4.5:1.
    #[test]
    fn every_accent_reads_in_every_builtin_theme() {
        for b in Brightness::ALL {
            let th = b.spec();
            for a in Accent::ALL {
                let ac = accent_colors(&th, a.fill(th.dark, th.surfaces.panel));
                let what = format!("{} {}", b.label(), a.label());
                let r = contrast(ac.on_fill, ac.fill);
                assert!(r >= AA, "{what}: on_accent on accent is {r:.2}:1");
                let r = contrast(ac.text, th.surfaces.panel);
                assert!(r >= AA, "{what}: accent text on panel is {r:.2}:1");
                // A checked checkbox (the accent fill) stands out from the panel (2:1; the check mark carries the state too).
                let r = contrast(ac.fill, th.surfaces.panel);
                assert!(r >= 2.0, "{what}: checked box on panel is {r:.2}:1");
                // A selected chip: the accent at 10% over the panel, under accent text.
                let chip = th.surfaces.panel.mix(ac.fill, SELECTED_TINT);
                let r = contrast(ac.selected_text, chip);
                assert!(r >= AA, "{what}: selected chip text is {r:.2}:1");
                // Fixed accents are used as they are; only the system accent may be nudged.
                if let Some((dark, light)) = a.fixed_rgb() {
                    let fill = if th.dark { dark } else { light };
                    assert_eq!(ac.fill, Color(fill), "{what}");
                }
            }
        }
    }

    #[test]
    fn light_amber_is_deep_with_white_text() {
        let th = Brightness::Light.spec();
        let ac = accent_colors(&th, Accent::Amber.fill(false, th.surfaces.panel));
        assert_eq!(ac.fill, Color(0x9a5608));
        assert_eq!(ac.on_fill, WHITE);
        assert_eq!(ac.text, ac.fill);
        let dark = Brightness::Dark.spec();
        let ac = accent_colors(&dark, Accent::Amber.fill(true, dark.surfaces.panel));
        assert_eq!((ac.fill, ac.on_fill), (Color(0xf2a93b), INK));
    }

    #[test]
    fn light_theme_uses_the_reviewed_amber_and_border() {
        let th = Brightness::Light.spec();
        assert!(contrast(th.surfaces.border, th.surfaces.panel) > 2.0);
        assert!(contrast(th.semantic.warn, th.surfaces.panel) >= AA);
    }
}
