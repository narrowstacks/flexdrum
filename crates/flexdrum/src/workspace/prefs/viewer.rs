//! The Viewer pane of Settings, with the display profile it offers.

use flexdrum_imaging::icc::{self, ViewAccuracy};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::units::Units;
use crate::widgets::{segment, segmented, tool_button};
use crate::workspace::pick::{PickKind, pick_path};
use crate::workspace::testid::tid;
use crate::workspace::{EffectsQuality, EffectsRate, LiveEffect, Workspace};

use super::CACHE_GB;

impl Workspace {
    /// Asks for a monitor profile and shows images in it from now on.
    fn choose_display_profile(&mut self, cx: &mut Context<Self>) {
        pick_path(cx, PickKind::Files, "Use profile", |w, path, cx| {
            w.status = match w.use_display_profile(&path) {
                Ok(name) => format!("Display profile: {name}"),
                Err(e) => format!("Could not use {}: {e}", path.display()),
            };
            w.save_settings(cx);
        });
    }

    /// Uses a valid display profile file (kept where it is: calibration software updates it in
    /// place).
    pub(in crate::workspace) fn use_display_profile(
        &mut self,
        path: &std::path::Path,
    ) -> Result<String, String> {
        let p = icc::DisplayProfile::from_file(path).map_err(|e| e.to_string())?;
        let name = p.name().to_string();
        self.settings.display_profile = Some(path.into());
        if self.display_origin != crate::display::DisplayOrigin::Env {
            self.display = std::sync::Arc::new(p);
            self.display_origin = crate::display::DisplayOrigin::File(path.into());
        }
        Ok(name)
    }

    /// Back to the screen's own profile (sRGB off macOS).
    fn forget_display_profile(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.settings.display_profile = None;
        self.refresh_display(window, cx);
        self.status = format!("Display profile: {}", self.display.name());
        self.save_settings(cx);
    }

    pub(super) fn viewer_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let s = self.settings.clone();

        let mut live_effect = segmented(cx);
        for e in LiveEffect::ALL {
            live_effect = live_effect.child(
                segment(
                    SharedString::from(format!("pref-live-{}", e.label())),
                    e.label(),
                    None,
                    s.live_effect == e,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.live_effect = e;
                    this.save_settings(cx);
                    this.ensure_live_ticker(cx);
                })),
            );
        }
        let quality = self.effects_quality_control(cx);
        let mut rate = segmented(cx);
        for r in EffectsRate::ALL {
            rate = rate.child(
                segment(
                    SharedString::from(format!("pref-fps-{}", r.label().to_lowercase())),
                    r.label(),
                    None,
                    s.effects_rate == r,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.effects_rate = r;
                    this.save_settings(cx);
                    this.ensure_live_ticker(cx);
                    cx.notify();
                })),
            );
        }
        let rate_hint = format!(
            "Auto: 60 fps with full effects, 30 with light. Native: this screen's {} Hz.",
            self.native_fps
        );

        let mut cache = segmented(cx);
        for gb in CACHE_GB {
            cache = cache.child(
                segment(
                    SharedString::from(format!("pref-cache-{gb}")),
                    &format!("{gb} GB"),
                    None,
                    s.cache_gb == gb,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.cache_gb = gb;
                    this.library.cache.set_cap(this.settings.cache_bytes());
                    this.save_settings(cx);
                })),
            );
        }

        let accuracy = self.view_accuracy_control(cx);

        let mut units = segmented(cx);
        for u in Units::ALL {
            units = units.child(
                segment(
                    SharedString::from(format!("pref-units-{}", u.id())),
                    &u.name(),
                    None,
                    s.units == u,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.units = u;
                    this.save_settings(cx);
                })),
            );
        }
        let mut grid_spacing = segmented(cx);
        for (i, label) in self.grid_labels().into_iter().enumerate() {
            grid_spacing = grid_spacing.child(
                segment(
                    SharedString::from(format!("pref-grid-spacing-{i}")),
                    &label,
                    None,
                    s.grid_spacing == i,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.grid_spacing = i;
                    this.save_settings(cx);
                })),
            );
        }
        let grid_spacing = grid_spacing.into_any_element();

        let p = palette(cx);
        let chosen = s.display_profile.is_some();
        let display_row = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_role(TextRole::Body, cx)
                    .child(self.display.name().to_string()),
            )
            .child(tid(
                "pref-choose-display",
                tool_button(
                    "pref-choose-display",
                    IconName::FolderOpen,
                    "Choose display profile...",
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_display_profile(cx))),
            ))
            .when(chosen, |d| {
                d.child(tid(
                    "pref-forget-display",
                    tool_button(
                        "pref-forget-display",
                        IconName::RotateCcw,
                        "Use the screen's profile",
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.forget_display_profile(window, cx)),
                    ),
                ))
            });
        let display_note = div()
            .text_role(TextRole::Caption, cx)
            .text_color(p.muted)
            .child(format!(
                "{}. {}",
                capitalize(&self.display_origin.label()),
                if crate::platform::MAC {
                    "Follows the window to another screen."
                } else {
                    "Choose your monitor's profile if it is not close to sRGB."
                }
            ))
            .into_any_element();

        div()
            .v_flex()
            .child(Self::pref_group("Color", cx))
            .child(Self::pref_row(
                "Color management",
                Self::pref_check(
                    "pref-manage-display",
                    "Show images as they export, matched to the display",
                    s.manage_display,
                    |s| s.manage_display = !s.manage_display,
                    cx,
                ),
                Some(Self::note(
                    "Through the export's color space (Settings > Output) and the display \
                     profile. Off shows the developed pixels unconverted, for comparison. The \
                     histogram always shows the export's values.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Cache",
                cache,
                Some(Self::note(
                    "Scans' working copies and focus maps are kept here, so a scan reopens \
                     without reading the whole file. The least recently used go first.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Preview color accuracy",
                accuracy,
                Some(Self::note(
                    "How finely the preview's color conversion is sampled. High is closer to \
                     the export (mostly in saturated shadows) but takes about 3 times longer \
                     to set up when the color settings change. Exports are not affected.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Display profile",
                display_row,
                Some(display_note),
                cx,
            ))
            .child(Self::pref_group("Image", cx))
            .child(Self::pref_row(
                "Histogram",
                Self::pref_check(
                    "pref-hist",
                    "Show the histogram",
                    s.show_histogram,
                    |s| s.show_histogram = !s.show_histogram,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Clipping",
                Self::stack([
                    Self::pref_check(
                        "pref-clip-lo",
                        "Show clipped shadows in blue",
                        s.clip_shadows,
                        |s| s.clip_shadows = !s.clip_shadows,
                        cx,
                    ),
                    Self::pref_check(
                        "pref-clip-hi",
                        "Show clipped highlights in red",
                        s.clip_highlights,
                        |s| s.clip_highlights = !s.clip_highlights,
                        cx,
                    ),
                ]),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Crop",
                Self::pref_check(
                    "pref-labels",
                    "Show size and resolution",
                    s.show_crop_labels,
                    |s| s.show_crop_labels = !s.show_crop_labels,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                "Grid",
                Self::stack([
                    Self::pref_check(
                        "pref-grid",
                        "Show a grid over the image",
                        s.show_grid,
                        |s| s.show_grid = !s.show_grid,
                        cx,
                    ),
                    grid_spacing,
                ]),
                Some(Self::note(
                    "For checking horizons and verticals. Spaced in the unit below; \
                     a scan's pixels are its own.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Units",
                units,
                Some(Self::note(
                    "For the crop's place and size, the grid and print sizes. Pixels are the \
                     finished scan's.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("Panels", cx))
            .child(Self::pref_row(
                "Show",
                Self::stack([
                    Self::pref_check(
                        "pref-right",
                        "Adjustments",
                        s.show_right,
                        |s| s.show_right = !s.show_right,
                        cx,
                    ),
                    Self::pref_check(
                        "pref-strip",
                        "Filmstrip",
                        s.show_filmstrip,
                        |s| s.show_filmstrip = !s.show_filmstrip,
                        cx,
                    ),
                ]),
                None,
                cx,
            ))
            .child(Self::pref_group("Live scan", cx))
            .child(Self::pref_row("Unscanned area", live_effect, None, cx))
            .child(Self::pref_row("Effects quality", quality, None, cx))
            .child(Self::pref_row(
                "Frame rate",
                rate,
                Some(Self::note(rate_hint, cx)),
                cx,
            ))
            .child(Self::pref_row(
                "Scan line",
                self.glow_line_switch(cx),
                None,
                cx,
            ))
    }

    /// Effects quality (Auto, Light, Full): in Viewer > Live scan, and under the performance
    /// profile, which sets it.
    pub(super) fn effects_quality_control(&self, cx: &mut Context<Self>) -> Div {
        let mut quality = segmented(cx);
        for q in EffectsQuality::ALL {
            quality = quality.child(
                segment(
                    SharedString::from(format!("pref-fx-{}", q.label())),
                    q.label(),
                    None,
                    self.settings.effects_quality == q,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.effects_quality = q;
                    // A fresh choice gets a fresh chance at full effects.
                    this.fx_throttled = false;
                    this.save_settings(cx);
                    this.ensure_live_ticker(cx);
                    cx.notify();
                })),
            );
        }
        quality
    }

    /// The glow around the live scan line: in Viewer > Live scan, and under the performance
    /// profile, which sets it.
    pub(super) fn glow_line_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        Self::pref_check(
            "pref-glow",
            "Glow around the scan line",
            self.settings.glow_line,
            |s| s.glow_line = !s.glow_line,
            cx,
        )
    }

    /// Preview color accuracy: in Viewer > Color, and under the performance profile, which
    /// sets it.
    pub(super) fn view_accuracy_control(&self, cx: &mut Context<Self>) -> Div {
        let mut accuracy = segmented(cx);
        for a in ViewAccuracy::ALL {
            accuracy = accuracy.child(
                segment(
                    SharedString::from(format!("pref-accuracy-{}", a.label().to_lowercase())),
                    a.label(),
                    None,
                    self.settings.view_accuracy == a,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.view_accuracy = a;
                    this.save_settings(cx);
                })),
            );
        }
        accuracy
    }
}

/// "from x" to "From x".
fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}
