//! Settings > Output: custom RGB and gray output profiles, and the default byline, copyright and
//! keywords written into every export.

use flexdrum_imaging::icc::{self, CustomProfile, GrayOutput, OutputSpace};
use flexdrum_imaging::metadata::parse_keywords;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::model::config_dir;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{segment, tool_button};
use crate::workspace::Workspace;
use crate::workspace::pick::{PickKind, pick_path};
use crate::workspace::testid::tid;

/// The text fields of the default credit.
pub(in crate::workspace) struct CreditInputs {
    byline: Entity<InputState>,
    copyright: Entity<InputState>,
    keywords: Entity<InputState>,
}

/// The saved output profiles, loaded again when Flexdrum starts: a custom choice in the settings
/// file names a profile by a number that only lasts for one run, so it is looked up from the
/// copy in the config folder.
pub(in crate::workspace) fn resolve_output_profiles(
    rgb: OutputSpace,
    gray: GrayOutput,
) -> (OutputSpace, GrayOutput) {
    let rgb = match rgb {
        OutputSpace::Custom(_) => OutputSpace::custom(&config_dir().output_profile(false))
            .unwrap_or_else(|e| {
                log::warn!("output profile: {e}");
                OutputSpace::default()
            }),
        o => o,
    };
    let gray = match gray {
        GrayOutput::Custom(_) => GrayOutput::custom(&config_dir().output_profile(true))
            .unwrap_or_else(|e| {
                log::warn!("gray output profile: {e}");
                GrayOutput::default()
            }),
        g => g,
    };
    (rgb, gray)
}

fn custom_id(rgb: OutputSpace, gray: GrayOutput, is_gray: bool) -> Option<u64> {
    match (is_gray, rgb, gray) {
        (false, OutputSpace::Custom(id), _) | (true, _, GrayOutput::Custom(id)) => Some(id),
        _ => None,
    }
}

impl Workspace {
    /// Creates the credit fields the first time Settings opens.
    pub(in crate::workspace) fn ensure_credit_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.credit_inputs.is_some() {
            return;
        }
        let credit = self.settings.export.credit.clone();
        let make = |v: String, ph: &str, window: &mut Window, cx: &mut Context<Self>| {
            let ph = ph.to_string();
            cx.new(|cx| {
                let mut st = InputState::new(window, cx).placeholder(ph);
                st.set_value(v, window, cx);
                st
            })
        };
        let byline = make(credit.byline.unwrap_or_default(), "Your name", window, cx);
        let copyright = make(
            credit.copyright.unwrap_or_default(),
            "(c) 2026 Your name",
            window,
            cx,
        );
        let keywords = make(credit.keywords.join(", "), "film, scan, 35mm", window, cx);
        let opt = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty());
        let subs = [
            cx.subscribe_in(
                &byline,
                window,
                move |this: &mut Self, i, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        this.settings.export.credit.byline = opt(i.read(cx).value().as_ref());
                        this.save_settings(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &copyright,
                window,
                move |this: &mut Self, i, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        this.settings.export.credit.copyright = opt(i.read(cx).value().as_ref());
                        this.save_settings(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &keywords,
                window,
                |this: &mut Self, i, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        this.settings.export.credit.keywords =
                            parse_keywords(i.read(cx).value().as_ref());
                        this.save_settings(cx);
                    }
                },
            ),
        ];
        self._subscriptions.extend(subs);
        self.credit_inputs = Some(CreditInputs {
            byline,
            copyright,
            keywords,
        });
    }

    /// Settings > Output, Credit: the default byline, copyright and keywords.
    pub(super) fn credit_rows(&self, cx: &mut Context<Self>) -> Div {
        let field = |id: &'static str, input: Option<&Entity<InputState>>| {
            div()
                .max_w(px(420.))
                .children(input.map(|i| tid(id, Input::new(i).small())))
        };
        let inputs = self.credit_inputs.as_ref();
        div()
            .v_flex()
            .child(Self::pref_row(
                "Byline",
                field("pref-byline", inputs.map(|c| &c.byline)),
                Some(Self::note(
                    "Written as the photographer (EXIF Artist, XMP creator, IPTC by-line) when \
                     the roll has none.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Copyright",
                field("pref-copyright", inputs.map(|c| &c.copyright)),
                Some(Self::note(
                    "Written as the copyright notice when the roll has none.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Keywords",
                field("pref-keywords", inputs.map(|c| &c.keywords)),
                Some(Self::note(
                    "Comma separated; added to the roll's and frame's keywords in every export.",
                    cx,
                )),
                cx,
            ))
    }

    /// The segment that picks the custom RGB or gray profile; with none saved it asks for one.
    pub(super) fn custom_segment(&self, gray: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.settings;
        let on = custom_id(s.output_space, s.gray_output, gray).is_some();
        let id = if gray {
            "pref-gray-custom"
        } else {
            "pref-space-custom"
        };
        segment(id, "Custom", None, on, false, cx)
            .on_click(cx.listener(move |this, _, _, cx| this.select_custom_profile(gray, cx)))
    }

    /// The custom profile's name with buttons to choose and forget it.
    pub(super) fn custom_profile_row(
        &self,
        gray: bool,
        cx: &mut Context<Self>,
    ) -> (Div, AnyElement) {
        let p = palette(cx);
        let s = &self.settings;
        let saved = config_dir().output_profile(gray).is_file();
        let name = custom_id(s.output_space, s.gray_output, gray)
            .and_then(icc::custom_profile_name)
            .or_else(|| {
                saved.then(|| {
                    CustomProfile::load(&config_dir().output_profile(gray), gray)
                        .map(|c| c.name().to_string())
                        .unwrap_or_else(|e| e.to_string())
                })
            });
        let (choose, forget) = if gray {
            ("pref-choose-gray-profile", "pref-forget-gray-profile")
        } else {
            ("pref-choose-output-profile", "pref-forget-output-profile")
        };
        let row = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_role(TextRole::Body, cx)
                    .when(name.is_none(), |d| d.text_color(p.muted))
                    .child(name.unwrap_or_else(|| "None chosen".into())),
            )
            .child(tid(
                choose,
                tool_button(choose, IconName::FolderOpen, "Choose profile...").on_click(
                    cx.listener(move |this, _, _, cx| this.choose_output_profile(gray, cx)),
                ),
            ))
            .when(saved, |d| {
                d.child(tid(
                    forget,
                    tool_button(forget, IconName::RotateCcw, "Stop using this profile").on_click(
                        cx.listener(move |this, _, _, cx| this.forget_output_profile(gray, cx)),
                    ),
                ))
            });
        let note = Self::note(
            if gray {
                "A gray ICC profile (such as Hasselblad Gray.icc) that gray exports are converted \
                 to and carry. Formats that cannot store gray get sRGB."
            } else {
                "An RGB ICC profile (such as Hasselblad RGB.icc) that exports are converted to \
                 and carry. AVIF is always sRGB; DNG files are not converted."
            },
            cx,
        );
        (row, note)
    }

    /// Asks for a profile file and uses it.
    fn choose_output_profile(&mut self, gray: bool, cx: &mut Context<Self>) {
        pick_path(cx, PickKind::Files, "Use profile", move |w, path, cx| {
            w.status = match w.use_output_profile(gray, &path, cx) {
                Ok(name) => format!("Output profile: {name}"),
                Err(e) => format!("Could not use {}: {e}", path.display()),
            };
            cx.notify();
        });
    }

    /// Checks a profile, keeps a copy in the config folder and selects it.
    pub(in crate::workspace) fn use_output_profile(
        &mut self,
        gray: bool,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        CustomProfile::load(path, gray).map_err(|e| e.to_string())?;
        let dest = config_dir().output_profile(gray);
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::copy(path, &dest).map_err(|e| e.to_string())?;
        let name = self.select_saved_profile(gray)?;
        self.save_settings(cx);
        Ok(name)
    }

    /// Selects the saved copy as the output space.
    fn select_saved_profile(&mut self, gray: bool) -> Result<String, String> {
        let dest = config_dir().output_profile(gray);
        let c = CustomProfile::load(&dest, gray).map_err(|e| e.to_string())?;
        let id = c.id();
        if gray {
            self.settings.gray_output = GrayOutput::Custom(id);
        } else {
            self.settings.output_space = OutputSpace::Custom(id);
        }
        Ok(c.name().to_string())
    }

    /// The Custom segment: the saved profile, or a prompt for one.
    fn select_custom_profile(&mut self, gray: bool, cx: &mut Context<Self>) {
        if config_dir().output_profile(gray).is_file() && self.select_saved_profile(gray).is_ok() {
            return self.save_settings(cx);
        }
        self.choose_output_profile(gray, cx);
    }

    fn forget_output_profile(&mut self, gray: bool, cx: &mut Context<Self>) {
        let _ = std::fs::remove_file(config_dir().output_profile(gray));
        if gray {
            if let GrayOutput::Custom(_) = self.settings.gray_output {
                self.settings.gray_output = GrayOutput::default();
            }
        } else if let OutputSpace::Custom(_) = self.settings.output_space {
            self.settings.output_space = OutputSpace::default();
        }
        self.save_settings(cx);
    }
}
