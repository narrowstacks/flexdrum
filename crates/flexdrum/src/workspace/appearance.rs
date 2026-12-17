//! Settings > Application: theme (built-in, included or a user file), accent, text size and the
//! viewer surround, and applying them at startup.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::base::actions::{SelectDown, SelectUp};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::help_panel::{help_area, help_id};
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
            follow_system: self.follow_system,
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
    /// Dark or Light as the OS is.
    System,
    BuiltIn(Brightness),
    /// An included theme or a user file, by name.
    Named(String),
}

impl ThemePick {
    fn set(&self, s: &mut AppSettings) {
        match self {
            ThemePick::System => {
                s.follow_system = true;
                s.user_theme = None;
            }
            ThemePick::BuiltIn(b) => {
                s.brightness = *b;
                s.follow_system = false;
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

/// The item an arrow key moves the theme menu's highlight to, as the menu itself moves it: with
/// no item lit, Down goes to the first item and Up to the last, and both wrap at the ends.
fn step_highlight(at: Option<usize>, len: usize, down: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match (at, down) {
        (None, true) => 0,
        (None, false) => len - 1,
        (Some(i), true) => (i + 1) % len,
        (Some(i), false) => (i + len - 1) % len,
    })
}

impl Workspace {
    fn change_look(&mut self, f: impl FnOnce(&mut AppSettings), cx: &mut Context<Self>) {
        f(&mut self.settings);
        apply_look(&self.settings, cx);
        self.save_settings(cx);
    }

    /// Shows `pick` without saving it while its menu item is lit (pointer or arrow keys); None
    /// goes back to the saved theme (the menu closed).
    fn preview_theme(&mut self, pick: Option<&ThemePick>, cx: &mut Context<Self>) {
        let mut s = self.settings.clone();
        if let Some(pick) = pick {
            pick.set(&mut s);
        }
        theme::apply(&s.look(), cx);
        cx.notify();
    }

    /// The Theme dropdown: the built-in themes, the included themes, then the user's files. The
    /// window takes a theme's look while its item is lit, by the pointer or by Up and Down, and
    /// goes back to the saved theme when the menu closes without a click or Return.
    ///
    /// The menu does not tell which item its arrow keys light, so `theme_menu_lit` follows it:
    /// the pointer sets it as it does the menu's highlight, and Up and Down step it the same way
    /// (`step_highlight`) before the menu takes the key.
    pub(super) fn theme_dropdown(&self, themes: &UserThemes, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.settings;
        let current = match s.user_theme.as_deref().and_then(|n| themes.find(n)) {
            Some(t) => ThemePick::Named(t.spec.name.clone()),
            None if s.follow_system => ThemePick::System,
            None => ThemePick::BuiltIn(s.brightness),
        };
        let label = match &current {
            ThemePick::System => t!("appearance-system"),
            ThemePick::BuiltIn(b) => b.name(),
            ThemePick::Named(n) => n.clone(),
        };
        // (pick, test id, name, spec) for every item, in menu order, with a group heading
        // before each group.
        type Item = (ThemePick, String, String, theme::ThemeSpec);
        // System first, drawn as the built-in theme it shows now.
        let system = if theme::system_dark(cx) {
            Brightness::Dark
        } else {
            Brightness::Light
        };
        let builtin: Vec<Item> = std::iter::once((
            ThemePick::System,
            "pref-bright-system".to_string(),
            t!("appearance-system"),
            system.spec(),
        ))
        .chain(Brightness::ALL.into_iter().map(|b| {
            (
                ThemePick::BuiltIn(b),
                format!("pref-bright-{}", b.label()),
                b.name(),
                b.spec(),
            )
        }))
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
        // Every item in menu order: the menu's arrow keys skip the group headings.
        let picks: Rc<Vec<ThemePick>> = Rc::new(
            groups
                .iter()
                .flat_map(|(_, items)| items.iter().map(|i| i.0.clone()))
                .collect(),
        );
        let lit = self.theme_menu_lit.clone();
        let accent = s.accent;
        let ws = cx.entity().downgrade();
        let ws_close = ws.clone();
        let ws_key = ws.clone();
        let (lit_menu, lit_close) = (lit.clone(), lit.clone());
        let trigger = select_chrome(
            button("pref-theme", ButtonKind::Ghost, ButtonSize::Small, cx),
            false,
            cx,
        )
        .child(select_content(IconName::Palette, false, label, cx))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            menu = menu.min_w(px(240.)).max_h(px(420.)).scrollable(true);
            let mut ix = 0;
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
                    let (item_ix, item_lit) = (ix, lit_menu.clone());
                    ix += 1;
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            let p = palette(cx);
                            let hover_ws = hover_ws.clone();
                            let hover_pick = hover_pick.clone();
                            let item_lit = item_lit.clone();
                            tid(
                                id.clone(),
                                div()
                                    .id(SharedString::from(format!("{id}-row")))
                                    .w_full()
                                    // The full item height, so the pointer lights this item
                                    // here when it does in the menu.
                                    .self_stretch()
                                    .h_flex()
                                    .gap_2()
                                    .text_role_with(TextRole::Body, &p)
                                    .child(theme_dot(&spec, dot_accent))
                                    .child(name.clone())
                                    .on_hover(move |over: &bool, window, cx| {
                                        if *over {
                                            item_lit.set(Some(item_ix));
                                            hover_ws
                                                .update(cx, |this, cx| {
                                                    this.preview_theme(Some(&hover_pick), cx)
                                                })
                                                .ok();
                                        } else if item_lit.get() == Some(item_ix)
                                            && !window.last_input_was_keyboard()
                                        {
                                            // The menu also drops its highlight here.
                                            item_lit.set(None);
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
            // The menu opens and closes with no item lit.
            lit_close.set(None);
            if !*open {
                ws_close
                    .update(cx, |this, cx| this.preview_theme(None, cx))
                    .ok();
            }
        });
        // Up and Down reach the open menu through this element; step the lit item and show its
        // theme, then let the menu move its highlight the same way.
        let step = move |down: bool, cx: &mut App| {
            let next = step_highlight(lit.get(), picks.len(), down);
            lit.set(next);
            if let Some(pick) = next.and_then(|i| picks.get(i)) {
                ws_key
                    .update(cx, |this, cx| this.preview_theme(Some(pick), cx))
                    .ok();
            }
        };
        let step_up = Rc::new(step);
        let step_down = step_up.clone();
        tid(
            "pref-theme",
            help_id(
                "pref-theme",
                div()
                    .id("pref-theme-help")
                    .w(px(260.))
                    .capture_action(move |_: &SelectUp, _, cx| step_up(false, cx))
                    .capture_action(move |_: &SelectDown, _, cx| step_down(true, cx))
                    .child(trigger),
            ),
        )
        .into_any_element()
    }

    /// The theme's name as the Theme menu shows it.
    pub(super) fn theme_name(&self, cx: &App) -> String {
        let s = &self.settings;
        let themes = cx.try_global::<UserThemes>();
        match s.user_theme.as_deref().and_then(|n| themes?.find(n)) {
            Some(t) => t.spec.name.clone(),
            None if s.follow_system => t!("appearance-system"),
            None => s.brightness.name(),
        }
    }

    /// Flat or Rich: in Settings > Application and in the welcome guide.
    pub(super) fn style_control(&self, cx: &mut Context<Self>) -> Div {
        // Flat first: it is the default.
        let mut style = segmented(cx);
        for v in [Style::Flat, Style::Rich] {
            style = style.child(
                segment(
                    SharedString::from(format!("pref-style-{}", v.id())),
                    &v.name(),
                    None,
                    self.settings.style == v,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.change_look(|s| s.style = v, cx))),
            );
        }
        style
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
        let style = self.style_control(cx);
        let animations = Self::pref_check(
            "pref-animations",
            t!("appearance-animations-switch"),
            self.settings.animations,
            |s| s.animations = !s.animations,
            cx,
        );
        let animations_note = div()
            .text_role(TextRole::Caption, cx)
            .text_color(p.muted)
            .child(t!("appearance-animations-note"));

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
                help_area(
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
                ),
            ))
            .child(tid(
                "pref-themes-reload",
                help_area(
                    "pref-themes-reload",
                    tool_button(
                        "pref-themes-reload",
                        IconName::RefreshCw,
                        t!("appearance-reload-themes"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.reload_themes(cx))),
                ),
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
                    theme = s.look().built_in(cx).name()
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
            .child(Self::pref_row(
                &t!("appearance-animations"),
                animations,
                Some(animations_note.into_any_element()),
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

#[cfg(test)]
mod tests {
    use super::step_highlight;

    #[test]
    fn arrow_keys_step_like_the_menu() {
        assert_eq!(step_highlight(None, 4, true), Some(0));
        assert_eq!(step_highlight(None, 4, false), Some(3));
        assert_eq!(step_highlight(Some(1), 4, true), Some(2));
        assert_eq!(step_highlight(Some(3), 4, true), Some(0));
        assert_eq!(step_highlight(Some(0), 4, false), Some(3));
        assert_eq!(step_highlight(None, 0, true), None);
    }
}
