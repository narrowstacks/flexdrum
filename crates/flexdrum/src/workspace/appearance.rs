//! Settings > Application: theme (built-in, included or a user file), accent, text size and the
//! viewer surround, and applying them at startup.

use std::path::PathBuf;

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::prefs::{AppSettings, config_dir};
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::theme::{
    self, Accent, Brightness, Look, Style, TextRole, TextRoleExt, TextSize, UserThemes,
    ViewerSurround, palette,
};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};

use crate::widgets::{
    ButtonKind, ButtonSize, button, segment, segmented, select_chrome, select_content, tool_button,
};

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

/// What a theme menu item stands for.
#[derive(Clone, Debug, PartialEq)]
enum ThemePick {
    BuiltIn(Brightness),
    /// An included theme or a user file, by name.
    Named(String),
}

impl ThemePick {
    fn set(&self, s: &mut AppSettings) {
        match self {
            ThemePick::BuiltIn(b) => {
                s.brightness = *b;
                s.user_theme = None;
            }
            ThemePick::Named(n) => s.user_theme = Some(n.clone()),
        }
    }
}

/// A dot of a theme's panel color with its accent inside, so the menu shows each theme's look.
fn theme_dot(spec: &theme::ThemeSpec, accent: theme::Color) -> Div {
    div()
        .size(px(14.))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(spec.surfaces.border.hsla())
        .bg(spec.surfaces.panel.hsla())
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(6.)).rounded_full().bg(accent.hsla()))
}

impl Workspace {
    fn change_look(&mut self, f: impl FnOnce(&mut AppSettings), cx: &mut Context<Self>) {
        f(&mut self.settings);
        apply_look(&self.settings, cx);
        self.save_settings(cx);
    }

    /// Shows `pick` without saving it while the pointer is on its menu item; None goes back to
    /// the saved theme (the menu closed).
    fn preview_theme(&mut self, pick: Option<&ThemePick>, cx: &mut Context<Self>) {
        let mut s = self.settings.clone();
        if let Some(pick) = pick {
            pick.set(&mut s);
        }
        theme::apply(&s.look(), cx);
        cx.notify();
    }

    /// The Theme dropdown: the built-in themes, the included themes, then the user's files. The
    /// window takes a theme's look while the pointer is on its item, and goes back to the saved
    /// theme when the menu closes without a click.
    fn theme_dropdown(&self, themes: &UserThemes, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.settings;
        let current = match s.user_theme.as_deref().and_then(|n| themes.find(n)) {
            Some(t) => ThemePick::Named(t.spec.name.clone()),
            None => ThemePick::BuiltIn(s.brightness),
        };
        let label = match &current {
            ThemePick::BuiltIn(b) => b.name(),
            ThemePick::Named(n) => n.clone(),
        };
        // (pick, test id, name, spec) for every item, in menu order, with a group heading
        // before each group.
        type Item = (ThemePick, String, String, theme::ThemeSpec);
        let builtin: Vec<Item> = Brightness::ALL
            .into_iter()
            .map(|b| {
                (
                    ThemePick::BuiltIn(b),
                    format!("pref-bright-{}", b.label()),
                    b.name(),
                    b.spec(),
                )
            })
            .collect();
        let named = |list: &[theme::user_themes::UserTheme]| -> Vec<Item> {
            list.iter()
                .map(|t| {
                    (
                        ThemePick::Named(t.spec.name.clone()),
                        format!("pref-theme-{}", theme_id(&t.spec.name)),
                        t.spec.name.clone(),
                        t.spec.clone(),
                    )
                })
                .collect()
        };
        let groups: Vec<(String, Vec<Item>)> = [
            (t!("appearance-group-builtin"), builtin),
            (t!("appearance-group-included"), named(&themes.included)),
            (t!("appearance-group-custom"), named(&themes.themes)),
        ]
        .into_iter()
        .filter(|(_, items)| !items.is_empty())
        .collect();
        let accent = s.accent;
        let ws = cx.entity().downgrade();
        let ws_close = ws.clone();
        let trigger = select_chrome(
            button("pref-theme", ButtonKind::Ghost, ButtonSize::Small, cx),
            false,
            cx,
        )
        .child(select_content(IconName::Palette, false, label, cx))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            menu = menu.min_w(px(240.)).max_h(px(420.)).scrollable(true);
            for (gi, (heading, items)) in groups.iter().enumerate() {
                if gi > 0 {
                    menu = menu.separator();
                }
                menu = menu.label(heading.clone());
                for (pick, id, name, spec) in items {
                    let dot_accent = spec
                        .accent
                        .unwrap_or_else(|| accent.fill(spec.dark, spec.surfaces.panel));
                    let spec = spec.clone();
                    let (hover_ws, click_ws) = (ws.clone(), ws.clone());
                    let (hover_pick, click_pick) = (pick.clone(), pick.clone());
                    let (id, name) = (id.clone(), name.clone());
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            let p = palette(cx);
                            let hover_ws = hover_ws.clone();
                            let hover_pick = hover_pick.clone();
                            tid(
                                id.clone(),
                                div()
                                    .id(SharedString::from(format!("{id}-row")))
                                    .w_full()
                                    .h_flex()
                                    .gap_2()
                                    .text_role_with(TextRole::Body, &p)
                                    .child(theme_dot(&spec, dot_accent))
                                    .child(name.clone())
                                    .on_hover(move |over: &bool, _, cx| {
                                        if *over {
                                            hover_ws
                                                .update(cx, |this, cx| {
                                                    this.preview_theme(Some(&hover_pick), cx)
                                                })
                                                .ok();
                                        }
                                    }),
                            )
                        })
                        .checked(*pick == current)
                        .on_click(move |_, _, cx| {
                            let pick = click_pick.clone();
                            click_ws
                                .update(cx, |this, cx| this.change_look(|s| pick.set(s), cx))
                                .ok();
                        }),
                    );
                }
            }
            menu
        })
        .on_open_change(move |open, _, cx| {
            if !*open {
                ws_close
                    .update(cx, |this, cx| this.preview_theme(None, cx))
                    .ok();
            }
        });
        tid("pref-theme", div().w(px(260.)).child(trigger)).into_any_element()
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

        let theme_menu = self.theme_dropdown(&themes, cx);

        // User themes, then what went wrong with the files that did not load.
        let caption = |text: String, color: Hsla| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(color)
                .child(text)
        };
        let mut custom = div().h_flex().flex_wrap().gap_2();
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

        // Flat first: it is the default.
        let mut style = segmented(cx);
        for v in [Style::Flat, Style::Rich] {
            style = style.child(
                segment(
                    SharedString::from(format!("pref-style-{}", v.id())),
                    &v.name(),
                    None,
                    s.style == v,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.change_look(|s| s.style = v, cx))),
            );
        }
        let own_style = user.is_some_and(|u| u.spec.style.is_some());
        let style_note = if own_style {
            caption(t!("appearance-own-style"), p.muted)
        } else {
            caption(t!("appearance-style-note"), p.muted)
        };

        div()
            .v_flex()
            .pt_2()
            .child(Self::pref_row(
                &t!("appearance-theme"),
                theme_menu,
                Some(caption(t!("appearance-theme-note"), p.muted).into_any_element()),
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
            .child(Self::pref_row(
                &t!("appearance-style"),
                style,
                Some(style_note.into_any_element()),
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
    /// The UI harness's way to pick a style.
    #[cfg(feature = "ui-test")]
    pub fn test_set_style(&mut self, style: theme::Style, cx: &mut Context<Self>) {
        self.change_look(|s| s.style = style, cx);
    }
}
