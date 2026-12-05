//! Settings kept between runs, the Preferences / About / Shortcuts sheets, and scan file names.

use std::path::PathBuf;

use flexdrum_imaging::workflow::{EngineKind, Film};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::naming::{NameFields, TOKENS, expand_template};
use crate::theme::{self, Accent, Brightness, TextSize, palette, segment, segmented, tool_button};

/// Where per-user files live: holder profiles and app settings.
pub(super) fn config_dir() -> PathBuf {
    std::env::var_os("FLEXDRUM_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
            let dir = base.join("Flexdrum");
            // Settings and holder profiles from before the rename move over once.
            let old = base.join("FlexColor Rebuild");
            if !dir.exists() && old.is_dir() {
                let _ = std::fs::rename(&old, &dir);
            }
            dir
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FilmPref {
    Positive,
    ColorNegative,
    BwNegative,
    BwPositive,
}

impl FilmPref {
    pub fn film(self) -> Film {
        match self {
            FilmPref::Positive => Film::Positive,
            FilmPref::ColorNegative => Film::ColorNegative,
            FilmPref::BwNegative => Film::BwNegative,
            FilmPref::BwPositive => Film::BwPositive,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EnginePref {
    Classic,
    Print,
    Flat,
}

impl EnginePref {
    pub fn engine(self) -> EngineKind {
        match self {
            EnginePref::Classic => EngineKind::Classic,
            EnginePref::Print => EngineKind::Print,
            EnginePref::Flat => EngineKind::Flat,
        }
    }
}

/// Settings kept between runs (settings.json in the config folder). Missing fields take their
/// defaults, so older files keep working.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub auto_detect_holder: bool,
    pub brightness: Brightness,
    pub accent: Accent,
    pub text_size: TextSize,
    /// None: Pictures/Flexdrum.
    pub output_dir: Option<PathBuf>,
    pub name_template: String,
    /// Deflate-compress TIFF exports (lossless; 3F files are never compressed).
    pub compress_exports: bool,
    pub default_film: FilmPref,
    /// Conversion for negatives (positives always use FlexColor's).
    pub default_engine: EnginePref,
    pub show_left: bool,
    pub show_right: bool,
    pub show_filmstrip: bool,
    pub show_histogram: bool,
    pub show_crop_labels: bool,
    /// Paint clipped shadows blue over the image.
    pub clip_shadows: bool,
    /// Paint clipped highlights red over the image.
    pub clip_highlights: bool,
    /// Collapsed frame groups and panel sections.
    pub collapsed: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            auto_detect_holder: true,
            brightness: Brightness::Dark,
            accent: Accent::Amber,
            text_size: TextSize::Normal,
            output_dir: None,
            name_template: "{frame} {n}".into(),
            compress_exports: true,
            default_film: FilmPref::ColorNegative,
            default_engine: EnginePref::Print,
            show_left: true,
            show_right: true,
            show_filmstrip: true,
            show_histogram: true,
            show_crop_labels: true,
            clip_shadows: false,
            clip_highlights: false,
            collapsed: vec!["Reflective".into(), "Other".into()],
        }
    }
}

impl AppSettings {
    fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> AppSettings {
        std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(config_dir());
        if let Ok(j) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(Self::path(), j);
        }
    }
}

impl Workspace {
    pub(super) fn open_sheet(&mut self, sheet: Sheet, window: &mut Window, cx: &mut Context<Self>) {
        if sheet == Sheet::Preferences && self.template_input.is_none() {
            let value = self.settings.name_template.clone();
            let input = cx.new(|cx| {
                let mut st = InputState::new(window, cx);
                st.set_value(value, window, cx);
                st
            });
            let sub = cx.subscribe_in(
                &input,
                window,
                |this: &mut Self, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        this.settings.name_template = input.read(cx).value().to_string();
                        this.settings.save();
                        cx.notify();
                    }
                },
            );
            self._subscriptions.push(sub);
            self.template_input = Some(input);
        }
        self.sheet = Some(sheet);
        cx.notify();
    }

    fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sheet = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn set_look(&mut self, b: Brightness, a: Accent, t: TextSize, cx: &mut Context<Self>) {
        self.settings.brightness = b;
        self.settings.accent = a;
        self.settings.text_size = t;
        theme::apply(b, a, t, cx);
        self.save_settings(cx);
    }

    /// The sheet over the window, if one is open.
    pub(super) fn sheet_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let sheet = self.sheet?;
        let p = palette(cx);
        let (title, body) = match sheet {
            Sheet::Preferences => ("Settings", self.preferences(window, cx).into_any_element()),
            Sheet::About => ("About", self.about(cx).into_any_element()),
            Sheet::Shortcuts => ("Keyboard Shortcuts", self.shortcuts(cx).into_any_element()),
        };
        let card = div()
            .id("sheet-card")
            .v_flex()
            .w(px(if sheet == Sheet::About { 420. } else { 600. }))
            .max_h(relative(0.88))
            .rounded(px(10.))
            .bg(p.panel)
            .border_1()
            .border_color(p.border)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(p.border)
                    .child(div().text_sm().font_semibold().child(title))
                    .child(
                        tool_button("sheet-close", IconName::X, "Close (Esc)").on_click(
                            cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .id("sheet-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_4()
                    .child(body),
            );
        Some(
            div()
                .id("sheet-scrim")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.5))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_sheet(window, cx)),
                )
                // Esc closes the sheet even while one of its text fields has focus.
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_sheet(window, cx);
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }

    fn pref_row(label: &str, control: impl IntoElement, cx: &App) -> Div {
        let p = palette(cx);
        div()
            .h_flex()
            .items_center()
            .gap_3()
            .py_1p5()
            .child(
                div()
                    .w(px(150.))
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(p.muted)
                    .child(label.to_string()),
            )
            .child(div().flex_1().min_w_0().child(control))
    }

    fn preferences(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = self.settings.clone();

        let mut bright = segmented(cx);
        for b in Brightness::ALL {
            bright = bright.child(
                segment(
                    SharedString::from(format!("pref-bright-{}", b.label())),
                    b.label(),
                    None,
                    s.brightness == b,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let st = &this.settings;
                    let (a, t) = (st.accent, st.text_size);
                    this.set_look(b, a, t, cx)
                })),
            );
        }
        let mut accents = div().h_flex().gap_2();
        for a in Accent::ALL {
            let selected = s.accent == a;
            accents = accents.child(
                div()
                    .id(SharedString::from(format!("pref-accent-{}", a.label())))
                    .size(px(22.))
                    .rounded_full()
                    .bg(rgb(a.rgb()))
                    .border_2()
                    .border_color(if selected { p.fg } else { p.panel })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let st = &this.settings;
                        let (b, t) = (st.brightness, st.text_size);
                        this.set_look(b, a, t, cx)
                    })),
            );
        }
        accents = accents.child(div().text_xs().text_color(p.muted).child(s.accent.label()));
        let mut text = segmented(cx);
        for t in TextSize::ALL {
            text = text.child(
                segment(
                    SharedString::from(format!("pref-text-{}", t.label())),
                    t.label(),
                    None,
                    s.text_size == t,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let st = &this.settings;
                    let (b, a) = (st.brightness, st.accent);
                    this.set_look(b, a, t, cx)
                })),
            );
        }

        let mut film = segmented(cx);
        for (label, f) in [
            ("Positive", FilmPref::Positive),
            ("Color neg", FilmPref::ColorNegative),
            ("B&W neg", FilmPref::BwNegative),
            ("B&W pos", FilmPref::BwPositive),
        ] {
            film = film.child(
                segment(
                    SharedString::from(format!("pref-film-{label}")),
                    label,
                    None,
                    s.default_film == f,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.default_film = f;
                    this.save_settings(cx)
                })),
            );
        }
        let mut engine = segmented(cx);
        for (label, e) in [
            ("FlexColor", EnginePref::Classic),
            ("Print", EnginePref::Print),
            ("Flat", EnginePref::Flat),
        ] {
            engine = engine.child(
                segment(
                    SharedString::from(format!("pref-engine-{label}")),
                    label,
                    None,
                    s.default_engine == e,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.default_engine = e;
                    this.save_settings(cx)
                })),
            );
        }

        let check = |id: &'static str,
                     label: &'static str,
                     on: bool,
                     f: fn(&mut AppSettings),
                     cx: &mut Context<Self>| {
            Checkbox::new(id)
                .label(label)
                .checked(on)
                .on_click(cx.listener(move |this, _: &bool, _, cx| {
                    f(&mut this.settings);
                    this.save_settings(cx);
                }))
        };

        let example = expand_template(
            &s.name_template,
            &NameFields {
                frame: self.frame.name,
                n: 1,
                film: self.film,
                dpi: 3200.0,
                now: chrono::Local::now(),
            },
        );
        let out = self.output_dir();
        let env_dir = std::env::var_os("FLEXDRUM_OUTPUT_DIR").is_some();

        let heading = |t: &str| {
            div()
                .pt_4()
                .pb_1()
                .text_xs()
                .font_semibold()
                .text_color(p.muted)
                .child(t.to_uppercase())
        };
        div()
            .v_flex()
            .child(heading("Appearance"))
            .child(Self::pref_row("Interface", bright, cx))
            .child(Self::pref_row("Accent", accents, cx))
            .child(Self::pref_row("Text size", text, cx))
            .child(heading("Scanning"))
            .child(Self::pref_row(
                "Holder",
                check(
                    "pref-detect",
                    "Detect holder automatically",
                    s.auto_detect_holder,
                    |s| s.auto_detect_holder = !s.auto_detect_holder,
                    cx,
                ),
                cx,
            ))
            .child(Self::pref_row("New documents", film, cx))
            .child(Self::pref_row("Negative conversion", engine, cx))
            .child(heading("Output"))
            .child(Self::pref_row(
                "Folder",
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(out.display().to_string()),
                    )
                    .child(
                        tool_button("pref-choose-dir", IconName::FolderCog, "Choose folder...")
                            .on_click(cx.listener(|this, _, _, cx| this.choose_output_dir(cx))),
                    )
                    .child(
                        tool_button(
                            "pref-reveal-dir",
                            IconName::FolderOpen,
                            "Show in file browser",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.reveal_output(cx))),
                    ),
                cx,
            ))
            .when(env_dir, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(p.warn)
                        .child("FLEXDRUM_OUTPUT_DIR is set and overrides the folder."),
                )
            })
            .child(Self::pref_row(
                "File names",
                div()
                    .v_flex()
                    .gap_1()
                    .when_some(self.template_input.clone(), |d, i| {
                        d.child(Input::new(&i).small())
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("Fields: {TOKENS}")),
                    )
                    .child(div().text_xs().child(format!("Example: {example}.fff"))),
                cx,
            ))
            .child(Self::pref_row(
                "TIFF export",
                check(
                    "pref-compress",
                    "Compress (lossless Deflate)",
                    s.compress_exports,
                    |s| s.compress_exports = !s.compress_exports,
                    cx,
                ),
                cx,
            ))
            .child(heading("Interface"))
            .child(Self::pref_row(
                "Viewer",
                check(
                    "pref-hist",
                    "Show histogram",
                    s.show_histogram,
                    |s| s.show_histogram = !s.show_histogram,
                    cx,
                ),
                cx,
            ))
            .child(Self::pref_row(
                "",
                check(
                    "pref-clip-lo",
                    "Show clipped shadows in blue",
                    s.clip_shadows,
                    |s| s.clip_shadows = !s.clip_shadows,
                    cx,
                ),
                cx,
            ))
            .child(Self::pref_row(
                "",
                check(
                    "pref-clip-hi",
                    "Show clipped highlights in red",
                    s.clip_highlights,
                    |s| s.clip_highlights = !s.clip_highlights,
                    cx,
                ),
                cx,
            ))
            .child(Self::pref_row(
                "",
                check(
                    "pref-labels",
                    "Show crop size and resolution",
                    s.show_crop_labels,
                    |s| s.show_crop_labels = !s.show_crop_labels,
                    cx,
                ),
                cx,
            ))
            .child(Self::pref_row(
                "Panels",
                check(
                    "pref-left",
                    "Frames panel",
                    s.show_left,
                    |s| s.show_left = !s.show_left,
                    cx,
                ),
                cx,
            ))
            .child(Self::pref_row(
                "",
                check(
                    "pref-right",
                    "Adjustments panel",
                    s.show_right,
                    |s| s.show_right = !s.show_right,
                    cx,
                ),
                cx,
            ))
            .child(Self::pref_row(
                "",
                check(
                    "pref-strip",
                    "Filmstrip",
                    s.show_filmstrip,
                    |s| s.show_filmstrip = !s.show_filmstrip,
                    cx,
                ),
                cx,
            ))
    }

    fn about(&self, cx: &App) -> Div {
        let p = palette(cx);
        div()
            .v_flex()
            .items_center()
            .gap_2()
            .pt_4()
            .child(div().size(px(56.)).rounded(px(14.)).bg(p.accent).flex().items_center().justify_center().child(theme::icon(IconName::Aperture).size(px(32.)).text_color(p.accent_fg)))
            .child(div().text_lg().font_semibold().child("Flexdrum"))
            .child(div().text_xs().text_color(p.muted).child(format!("Version {}", env!("CARGO_PKG_VERSION"))))
            .child(
                div()
                    .text_sm()
                    .text_center()
                    .text_color(p.muted)
                    .child("Scanning and film conversion for Flextight scanners. An independent rebuild, not made or endorsed by Hasselblad."),
            )
    }

    fn shortcuts(&self, cx: &App) -> Div {
        let p = palette(cx);
        let mut list = div().v_flex().pt_2();
        for (keys, action) in super::menus::shortcut_list() {
            let name = humanize(action);
            list = list.child(
                div()
                    .h_flex()
                    .justify_between()
                    .py_0p5()
                    .border_b_1()
                    .border_color(p.border.opacity(0.5))
                    .child(div().text_sm().child(name))
                    .child(
                        div()
                            .text_xs()
                            .font_family("Menlo")
                            .text_color(p.muted)
                            .child(keys),
                    ),
            );
        }
        list
    }
}

/// "ToggleLeftPanel" -> "Toggle left panel".
fn humanize(action: &str) -> String {
    let mut out = String::new();
    for (i, ch) in action.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out.replace("Nudge left", "Move selected crop")
        .replace("tiff", "TIFF")
}
