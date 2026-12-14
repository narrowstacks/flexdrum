//! Settings > Application: theme (built-in, included or a user file), accent, text size and the
//! viewer surround, and applying them at startup.

use std::path::PathBuf;

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::prefs::{AppSettings, config_dir};
use super::testid::{Tagged, tid};
use crate::icons::IconName;
use crate::t;
use crate::theme::{
    self, Accent, Brightness, Look, TextRole, TextRoleExt, TextSize, UserThemes, ViewerSurround,
    palette,
};
use crate::widgets::{segment, segmented, tool_button};

/// Where user theme files live (`$FLEXDRUM_THEMES_DIR` overrides it, see `theme`).
pub fn themes_dir() -> PathBuf {
    config_dir().themes()
}

impl AppSettings {
    pub fn look(&self) -> Look {
        Look {
            brightness: self.brightness,
            user_theme: self.user_theme.clone(),
            accent: self.accent,
            text_size: self.text_size,
            surround: self.viewer_surround,
            style: self.style,
        }
    }
}

/// Applies the settings' look, reading the user themes the first time.
pub fn apply_look(s: &AppSettings, cx: &mut App) {
    if !cx.has_global::<UserThemes>() {
        theme::load_user_themes(themes_dir(), cx);
    }
    theme::apply(&s.look(), cx);
}

/// Test id part for a user theme's name.
fn theme_id(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// One included theme in Settings: a dot of its panel color with its accent inside, then its
/// name; selected, an accent ring like a selected segment.
fn theme_chip(
    id: &str,
    spec: &theme::ThemeSpec,
    selected: bool,
    cx: &App,
) -> Tagged<Stateful<Div>> {
    let accent = spec.accent.unwrap_or(spec.surfaces.panel);
    let dot = div()
        .size(px(14.))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(spec.surfaces.border.hsla())
        .bg(spec.surfaces.panel.hsla())
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(6.)).rounded_full().bg(accent.hsla()));
    // The segment's own label is empty (it would come before the dot); the name follows it.
    segment(
        SharedString::from(id.to_string()),
        "",
        None,
        selected,
        false,
        cx,
    )
    .flex_none()
    .px_1p5()
    .child(dot)
    .child(spec.name.clone())
}

impl Workspace {
    fn change_look(&mut self, f: impl FnOnce(&mut AppSettings), cx: &mut Context<Self>) {
        f(&mut self.settings);
        apply_look(&self.settings, cx);
        self.save_settings(cx);
    }

    fn reload_themes(&mut self, cx: &mut Context<Self>) {
        theme::load_user_themes(themes_dir(), cx);
        apply_look(&self.settings, cx);
        cx.notify();
    }

    /// Picks up a new macOS accent color when the window comes back to the front.
    pub(super) fn follow_system_accent(&mut self, cx: &mut Context<Self>) {
        if self.settings.accent != Accent::System {
            return;
        }
        let look = self.settings.look();
        let fresh = theme::Palette::new(&theme::spec_for(&look, cx), &look);
        if fresh.accent != palette(cx).accent {
            theme::apply(&look, cx);
            cx.notify();
        }
    }

    pub(super) fn appearance_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = &self.settings;
        let themes = cx.try_global::<UserThemes>().cloned().unwrap_or_default();
        // The chosen theme when it is not built in: a user file or an included theme.
        let user = s.user_theme.as_deref().and_then(|n| themes.find(n));

        let mut bright = segmented(cx);
        for b in Brightness::ALL {
            bright = bright.child(
                segment(
                    SharedString::from(format!("pref-bright-{}", b.label())),
                    &b.name(),
                    None,
                    user.is_none() && s.brightness == b,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_look(
                        |s| {
                            s.brightness = b;
                            s.user_theme = None;
                        },
                        cx,
                    )
                })),
            );
        }

        // Included themes: chips that show each theme's panel and accent.
        let mut included = div().h_flex().flex_wrap().gap(px(4.));
        for t in &themes.included {
            let name = t.spec.name.clone();
            let selected = user.is_some_and(|u| u.spec.name == name) && !themes.is_users(&name);
            included = included.child(
                theme_chip(
                    &format!("pref-theme-{}", theme_id(&name)),
                    &t.spec,
                    selected,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let name = name.clone();
                    this.change_look(|s| s.user_theme = Some(name), cx)
                })),
            );
        }
        let included = tid("pref-included-themes", included);

        // User themes, then what went wrong with the files that did not load.
        let caption = |text: String, color: Hsla| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(color)
                .child(text)
        };
        let mut custom = div().h_flex().flex_wrap().gap_2();
        if !themes.themes.is_empty() {
            let mut seg = segmented(cx);
            for t in &themes.themes {
                let name = t.spec.name.clone();
                let selected = user.is_some_and(|u| u.spec.name == name) && themes.is_users(&name);
                seg = seg.child(
                    segment(
                        SharedString::from(format!("pref-theme-{}", theme_id(&name))),
                        &name,
                        None,
                        selected,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let name = name.clone();
                        this.change_look(|s| s.user_theme = Some(name), cx)
                    })),
                );
            }
            custom = custom.child(seg);
        }
        let dir = themes.dir.clone();
        custom = custom
            .child(tid(
                "pref-themes-open",
                tool_button(
                    "pref-themes-open",
                    IconName::FolderOpen,
                    t!("appearance-themes-folder"),
                )
                .on_click(cx.listener(move |_, _, _, cx| {
                    let _ = std::fs::create_dir_all(&dir);
                    cx.reveal_path(&dir)
                })),
            ))
            .child(tid(
                "pref-themes-reload",
                tool_button(
                    "pref-themes-reload",
                    IconName::RefreshCw,
                    t!("appearance-reload-themes"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.reload_themes(cx))),
            ));
        let mut notes = div().v_flex().gap_0p5().child(caption(
            t!(
                "appearance-themes-note",
                dir = themes.dir.display().to_string()
            ),
            p.muted,
        ));
        if let (Some(name), None) = (s.user_theme.as_deref(), user) {
            notes = notes.child(caption(
                t!(
                    "appearance-theme-missing",
                    name = name,
                    theme = s.brightness.name()
                ),
                p.warn,
            ));
        }
        for w in user.map(|u| u.warnings.as_slice()).unwrap_or_default() {
            notes = notes.child(caption(w.clone(), p.warn));
        }
        for e in &themes.errors {
            let file = e.path.file_name().unwrap_or_default().to_string_lossy();
            notes = notes.child(caption(format!("{file}: {}", e.message), p.warn));
        }

        // The Style choice (Rich or Flat) is hidden for now: see `theme::enable_rich`.

        // Swatches show each accent as the current theme draws it.
        let spec = theme::spec_for(&s.look(), cx);
        let own_accent = user.is_some_and(|u| u.spec.accent.is_some());
        let mut accents = div().h_flex().gap_2();
        for a in Accent::ALL.into_iter().filter(|a| a.available()) {
            let selected = s.accent == a;
            let id = format!("pref-accent-{}", a.label());
            accents = accents.child(tid(
                &id,
                div()
                    .id(SharedString::from(id.clone()))
                    .size(px(22.))
                    .rounded_full()
                    .bg(a.fill(spec.dark, spec.surfaces.panel).hsla())
                    .border_2()
                    .border_color(if selected { p.fg } else { p.panel })
                    .cursor_pointer()
                    // System shows the OS color with a mark, so it reads as "follow macOS".
                    .when(a == Accent::System, |d| {
                        d.flex()
                            .items_center()
                            .justify_center()
                            .child(div().size(px(6.)).rounded_full().bg(p.panel.opacity(0.85)))
                    })
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.change_look(|s| s.accent = a, cx)),
                    ),
            ));
        }
        accents = accents.child(
            div()
                .pl_1()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(s.accent.name()),
        );
        let accent_note =
            own_accent.then(|| caption(t!("appearance-own-accent"), p.muted).into_any_element());

        let mut text = segmented(cx);
        for t in TextSize::ALL {
            text = text.child(
                segment(
                    SharedString::from(format!("pref-text-{}", t.label())),
                    &t.name(),
                    None,
                    s.text_size == t,
                    false,
                    cx,
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.change_look(|s| s.text_size = t, cx)),
                ),
            );
        }

        let mut surround = segmented(cx);
        for v in ViewerSurround::ALL {
            surround = surround.child(
                segment(
                    SharedString::from(format!("pref-surround-{}", v.id())),
                    &v.label(),
                    None,
                    s.viewer_surround == v,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_look(|s| s.viewer_surround = v, cx)
                })),
            );
        }
        let surround_note = caption(t!("appearance-surround-note"), p.muted);

        div()
            .v_flex()
            .pt_2()
            .child(Self::pref_row(
                &t!("appearance-interface"),
                bright,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("appearance-included-themes"),
                included,
                Some(caption(t!("appearance-included-note"), p.muted).into_any_element()),
                cx,
            ))
            .child(Self::pref_row(
                &t!("appearance-custom-themes"),
                custom,
                Some(notes.into_any_element()),
                cx,
            ))
            .child(Self::pref_row(
                &t!("appearance-accent"),
                accents,
                accent_note,
                cx,
            ))
            .child(Self::pref_row(&t!("appearance-text-size"), text, None, cx))
            .child(Self::pref_row(
                &t!("appearance-surround"),
                surround,
                Some(surround_note.into_any_element()),
                cx,
            ))
    }
}

impl Workspace {
    /// The UI harness's way to pick a style now that Settings no longer offers one.
    #[cfg(feature = "ui-test")]
    pub fn test_set_style(&mut self, style: theme::Style, cx: &mut Context<Self>) {
        theme::enable_rich(true);
        self.change_look(|s| s.style = style, cx);
    }
}
