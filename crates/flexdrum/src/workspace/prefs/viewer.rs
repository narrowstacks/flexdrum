//! The Viewer pane of Settings, with the display profile it offers.

use flexdrum_imaging::icc::{self, ViewAccuracy};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::icons::IconName;
use crate::t;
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
        pick_path(
            cx,
            PickKind::Files,
            &t!("prefs-viewer-use-profile"),
            |w, path, cx| {
                w.status = match w.use_display_profile(&path) {
                    Ok(name) => t!("status-display-profile", profile = name),
                    Err(e) => t!(
                        "status-display-profile-failed",
                        file = path.display().to_string(),
                        error = e
                    ),
                };
                w.save_settings(cx);
            },
        );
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
        self.status = t!("status-display-profile", profile = self.display.name());
        self.save_settings(cx);
    }

    /// The View pane, and the display rows that the Color pane shows.
    pub(super) fn viewer_pane(&mut self, cx: &mut Context<Self>) -> (Div, Div) {
        let s = self.settings.clone();

        let live_effect = self.live_effect_control(cx);
        let quality = self.effects_quality_control(cx);
        let mut rate = segmented(cx);
        for r in EffectsRate::ALL {
            rate = rate.child(
                segment(
                    SharedString::from(format!("pref-fps-{}", r.label().to_lowercase())),
                    &rate_name(r),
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
        let rate_info = t!("prefs-viewer-frame-rate", "info", hz = self.native_fps);

        let mut cache = segmented(cx);
        for gb in CACHE_GB {
            cache = cache.child(
                segment(
                    SharedString::from(format!("pref-cache-{gb}")),
                    &t!("prefs-viewer-cache-size", gb = gb),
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
                    t!("prefs-viewer-choose-display-profile"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_display_profile(cx))),
            ))
            .when(chosen, |d| {
                d.child(tid(
                    "pref-forget-display",
                    tool_button(
                        "pref-forget-display",
                        IconName::RotateCcw,
                        t!("prefs-viewer-use-screen-profile"),
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.forget_display_profile(window, cx)),
                    ),
                ))
            });
        let display_note = div()
            .text_role(TextRole::Caption, cx)
            .text_color(p.muted)
            .child(t!(
                "prefs-viewer-display-note",
                origin = origin_note(&self.display_origin),
                os = crate::i18n::os()
            ))
            .into_any_element();

        let color = div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-viewer-group-color"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-viewer-color-management"),
                Some(t!("prefs-viewer-color-management", "info")),
                Self::pref_check(
                    "pref-manage-display",
                    t!("prefs-viewer-manage-display"),
                    s.manage_display,
                    |s| s.manage_display = !s.manage_display,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-viewer-preview-color-accuracy"),
                Some(t!("prefs-viewer-preview-color-accuracy", "info")),
                accuracy,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-viewer-display-profile"),
                display_row,
                Some(display_note),
                cx,
            ));
        let view = div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-viewer-group-image"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-viewer-cache"),
                Some(t!("prefs-viewer-cache", "info")),
                cache,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-viewer-histogram"),
                Self::pref_check(
                    "pref-hist",
                    t!("prefs-viewer-hist"),
                    s.show_histogram,
                    |s| s.show_histogram = !s.show_histogram,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-viewer-clipping"),
                Self::stack([
                    Self::pref_check(
                        "pref-clip-lo",
                        t!("prefs-viewer-clip-lo"),
                        s.clip_shadows,
                        |s| s.clip_shadows = !s.clip_shadows,
                        cx,
                    ),
                    Self::pref_check(
                        "pref-clip-hi",
                        t!("prefs-viewer-clip-hi"),
                        s.clip_highlights,
                        |s| s.clip_highlights = !s.clip_highlights,
                        cx,
                    ),
                ]),
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-viewer-crop"),
                Self::pref_check(
                    "pref-labels",
                    t!("prefs-viewer-labels"),
                    s.show_crop_labels,
                    |s| s.show_crop_labels = !s.show_crop_labels,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-viewer-grid"),
                Some(t!("prefs-viewer-grid", "info")),
                Self::stack([
                    Self::pref_check(
                        "pref-grid",
                        t!("prefs-viewer-grid-2"),
                        s.show_grid,
                        |s| s.show_grid = !s.show_grid,
                        cx,
                    ),
                    grid_spacing,
                ]),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-viewer-units"),
                Some(t!("prefs-viewer-units", "info")),
                units,
                None,
                cx,
            ))
            .child(Self::pref_group(&t!("prefs-viewer-group-panels"), cx))
            .child(Self::pref_row(
                &t!("prefs-viewer-show"),
                Self::stack([
                    Self::pref_check(
                        "pref-right",
                        t!("prefs-viewer-right"),
                        s.show_right,
                        |s| s.show_right = !s.show_right,
                        cx,
                    ),
                    Self::pref_check(
                        "pref-strip",
                        t!("prefs-viewer-strip"),
                        s.show_filmstrip,
                        |s| s.show_filmstrip = !s.show_filmstrip,
                        cx,
                    ),
                ]),
                None,
                cx,
            ))
            .child(Self::pref_group(&t!("prefs-viewer-group-live-scan"), cx))
            .child(Self::pref_row(
                &t!("prefs-viewer-unscanned-area"),
                live_effect,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-viewer-effects-quality"),
                quality,
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-viewer-frame-rate"),
                Some(rate_info),
                rate,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-viewer-scan-line"),
                self.glow_line_switch(cx),
                None,
                cx,
            ));
        (view, color)
    }

    /// The live scan's effect on the unscanned area: in Viewer > Live scan, and in the welcome
    /// guide.
    pub(in crate::workspace) fn live_effect_control(&self, cx: &mut Context<Self>) -> Div {
        let mut live_effect = segmented(cx);
        for e in LiveEffect::ALL {
            live_effect = live_effect.child(
                segment(
                    SharedString::from(format!("pref-live-{}", e.label())),
                    &live_effect_name(e),
                    None,
                    self.settings.live_effect == e,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.live_effect = e;
                    this.save_settings(cx);
                    this.ensure_live_ticker(cx);
                    cx.notify();
                })),
            );
        }
        live_effect
    }

    /// Effects quality (Auto, Light, Full): in Viewer > Live scan, and under the performance
    /// profile, which sets it.
    pub(super) fn effects_quality_control(&self, cx: &mut Context<Self>) -> Div {
        let mut quality = segmented(cx);
        for q in EffectsQuality::ALL {
            quality = quality.child(
                segment(
                    SharedString::from(format!("pref-fx-{}", q.label())),
                    &quality_name(q),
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
    pub(in crate::workspace) fn glow_line_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        Self::pref_check(
            "pref-glow",
            t!("prefs-viewer-glow"),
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
                    &accuracy_name(a),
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

/// Where the display profile comes from, as the start of the note under it.
fn origin_note(o: &crate::display::DisplayOrigin) -> String {
    use crate::display::DisplayOrigin;
    match o {
        DisplayOrigin::Env => t!("prefs-viewer-origin-env"),
        DisplayOrigin::File(p) => t!("prefs-viewer-origin-file", file = p.display().to_string()),
        DisplayOrigin::System => t!("prefs-viewer-origin-system"),
        DisplayOrigin::Srgb => t!("prefs-viewer-origin-srgb"),
    }
}

pub(in crate::workspace) fn live_effect_name(e: LiveEffect) -> String {
    match e {
        LiveEffect::None => t!("prefs-viewer-live-none"),
        LiveEffect::Blur => t!("prefs-viewer-live-blur"),
        LiveEffect::Shimmer => t!("prefs-viewer-live-shimmer"),
        LiveEffect::Aurora => t!("prefs-viewer-live-aurora"),
        LiveEffect::Embers => t!("prefs-viewer-live-embers"),
        LiveEffect::Ridgelines => t!("prefs-viewer-live-ridgelines"),
    }
}

fn quality_name(q: EffectsQuality) -> String {
    match q {
        EffectsQuality::Auto => t!("prefs-viewer-quality-auto"),
        EffectsQuality::Light => t!("prefs-viewer-quality-light"),
        EffectsQuality::Full => t!("prefs-viewer-quality-full"),
    }
}

fn rate_name(r: EffectsRate) -> String {
    match r {
        EffectsRate::Auto => t!("prefs-viewer-rate-auto"),
        EffectsRate::Native => t!("prefs-viewer-rate-native"),
        other => other.label().to_string(),
    }
}

fn accuracy_name(a: ViewAccuracy) -> String {
    match a {
        ViewAccuracy::Standard => t!("prefs-viewer-accuracy-standard"),
        ViewAccuracy::High => t!("prefs-viewer-accuracy-high"),
    }
}
