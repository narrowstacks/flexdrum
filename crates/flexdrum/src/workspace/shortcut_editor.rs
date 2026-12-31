//! The Shortcuts pane of Settings: every action with its keys, recording new keys, conflicts,
//! reset, import and export; and the read-only Keyboard Shortcuts sheet.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::pick::{PickKind, pick_new_path, pick_path};
use super::prefs::SettingsPane;
use super::shortcuts::{self, Bind};
use super::testid::tid;
use super::{Sheet, Workspace};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, tool_button};

/// Where the editor is: recording keys for an action, or asking about the keys just pressed.
#[derive(Default)]
pub(super) struct KeyEditor {
    /// Recording keys for an action, in place of one of its bindings when given.
    recording: Option<(String, Option<String>)>,
    pending: Option<Pending>,
    search: Option<Entity<InputState>>,
    /// The search field of the Keyboard Shortcuts sheet (Help), apart from the Settings one.
    sheet_search: Option<Entity<InputState>>,
    /// The outcome of the last import or export.
    notice: Option<String>,
    /// The last keystroke went to the recorder rather than to the app.
    took_last_key: bool,
}

/// Whether an action shows for the search `query` (lowercase, trimmed): it matches the action's
/// name, its menu, or one of its keys as shown. An empty query shows all.
pub(super) fn shortcut_matches(query: &str, menu: &str, label: &str, keys: &[String]) -> bool {
    query.is_empty()
        || label.to_lowercase().contains(query)
        || menu.to_lowercase().contains(query)
        || keys.iter().any(|k| k.to_lowercase().contains(query))
}

/// A row of the Keyboard Shortcuts sheet: the action's name and its keys as shown.
type SheetRow = (String, Vec<String>);

/// The keys of `action` as the lists show them ("⌘E", "Ctrl+E").
pub(super) fn shown_keys(binds: &[Bind], action: &str) -> Vec<String> {
    shortcuts::keys_for(binds, action)
        .iter()
        .map(|k| shortcuts::display(k))
        .collect()
}

/// Keys that were pressed but need a decision: they belong to other actions or the system.
struct Pending {
    action: String,
    replacing: Option<String>,
    keys: String,
    taken_by: Vec<String>,
    reserved: Option<String>,
}

impl Workspace {
    pub(super) fn key_binds(&self) -> Vec<Bind> {
        shortcuts::effective(&self.settings.shortcuts)
    }

    /// Installs the current shortcuts, saves them and rebuilds the menus around them.
    fn apply_shortcuts(&mut self, cx: &mut Context<Self>) {
        shortcuts::install(&self.key_binds(), cx);
        self.save_settings(cx);
    }

    fn set_binds(&mut self, binds: &[Bind], cx: &mut Context<Self>) {
        self.settings.shortcuts = shortcuts::diff(binds);
        self.apply_shortcuts(cx);
    }

    /// Prepares the editor when Settings opens: a fresh search field, nothing recording.
    pub(super) fn open_key_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.key_edit.recording = None;
        self.key_edit.pending = None;
        self.key_edit.notice = None;
        if self.key_edit.search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx));
            let sub = cx.subscribe(&input, |_, _, ev: &InputEvent, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            });
            self._subscriptions.push(sub);
            self.key_edit.search = Some(input);
        }
    }

    /// Every keystroke passes here before the app sees it. While the editor records, the key is
    /// recorded and true is returned: the app must not act on it.
    pub(super) fn intercept_keystroke(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        self.key_edit.took_last_key = self.key_edit.recording.is_some();
        if self.key_edit.took_last_key {
            self.record_keystroke(k, cx);
        }
        self.key_edit.took_last_key
    }

    /// Whether the keystroke being handled went to the recorder.
    pub(super) fn recorder_took_last_key(&self) -> bool {
        self.key_edit.took_last_key
    }

    fn start_recording(&mut self, action: &str, replacing: Option<String>, cx: &mut Context<Self>) {
        self.key_edit.recording = Some((action.to_string(), replacing));
        self.key_edit.pending = None;
        cx.notify();
    }

    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        self.key_edit.recording = None;
        self.key_edit.pending = None;
        cx.notify();
    }

    /// A key pressed while recording. Esc stops recording; a modifier alone is ignored.
    fn record_keystroke(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        if k.key == "escape" && k.modifiers.number_of_modifiers() == 0 {
            self.stop_recording(cx);
            return;
        }
        let Some(keys) = shortcuts::from_keystroke(k) else {
            return;
        };
        let Some((action, replacing)) = self.key_edit.recording.take() else {
            return;
        };
        let binds = self.key_binds();
        let taken_by: Vec<String> = shortcuts::conflicts(&binds, &keys, &action)
            .into_iter()
            .map(String::from)
            .collect();
        let reserved = shortcuts::reserved(&keys);
        if taken_by.is_empty() && reserved.is_none() {
            self.assign_keys(&action, replacing.as_deref(), &keys, cx);
        } else {
            self.key_edit.pending = Some(Pending {
                action,
                replacing,
                keys,
                taken_by,
                reserved,
            });
            cx.notify();
        }
    }

    fn assign_keys(
        &mut self,
        action: &str,
        replacing: Option<&str>,
        keys: &str,
        cx: &mut Context<Self>,
    ) {
        let mut binds = self.key_binds();
        shortcuts::assign(&mut binds, action, replacing, keys);
        self.key_edit.pending = None;
        self.status = t!(
            "keys-assigned",
            action = shortcuts::label(action),
            keys = shortcuts::display(keys)
        );
        self.set_binds(&binds, cx);
    }

    fn confirm_pending(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.key_edit.pending.take() {
            self.assign_keys(&p.action, p.replacing.as_deref(), &p.keys, cx);
        }
    }

    /// Takes the keys being re-recorded away from their action.
    fn remove_recorded(&mut self, cx: &mut Context<Self>) {
        if let Some((action, Some(keys))) = self.key_edit.recording.take() {
            let mut binds = self.key_binds();
            shortcuts::unassign(&mut binds, &action, &keys);
            self.set_binds(&binds, cx);
        }
    }

    fn reset_shortcut(&mut self, action: &str, cx: &mut Context<Self>) {
        self.settings.shortcuts = shortcuts::reset_action(&self.settings.shortcuts, action);
        self.key_edit.recording = None;
        self.key_edit.pending = None;
        self.apply_shortcuts(cx);
    }

    fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.settings.shortcuts = shortcuts::Overrides::default();
        self.key_edit.recording = None;
        self.key_edit.pending = None;
        self.key_edit.notice = Some(t!("keys-reset-all-done"));
        self.apply_shortcuts(cx);
    }

    fn export_shortcuts(&mut self, cx: &mut Context<Self>) {
        let json = shortcuts::export(&self.settings.shortcuts);
        let dir = dirs::document_dir().unwrap_or_else(|| self.output_dir());
        let file = t!("keys-file-name");
        pick_new_path(cx, &dir, Some(&file), |w, path, cx| {
            let result = std::fs::write(&path, json);
            w.key_edit.notice = Some(match result {
                Ok(()) => t!("keys-exported", path = path.display().to_string()),
                Err(e) => t!("keys-export-failed", error = e.to_string()),
            });
            cx.notify();
        });
    }

    fn import_shortcuts(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Files,
            &t!("library-import-button"),
            |w, path, cx| {
                let notice = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|j| shortcuts::import(&j))
                    .map(|(o, skipped)| {
                        w.settings.shortcuts = o;
                        w.apply_shortcuts(cx);
                        let path = path.display().to_string();
                        if skipped.is_empty() {
                            t!("keys-imported", path = path)
                        } else {
                            t!(
                                "keys-imported-skipped",
                                path = path,
                                skipped = skipped.join(", ")
                            )
                        }
                    });
                w.key_edit.notice =
                    Some(notice.unwrap_or_else(|e| t!("keys-import-failed", error = e)));
                cx.notify();
            },
        );
    }

    /// Search, import, export and Reset All, above the list; they stay put while it scrolls.
    pub(super) fn shortcut_toolbar(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let changed = shortcuts::changed_actions(&self.settings.shortcuts);

        let bar = div()
            .h_flex()
            .gap_2()
            .when_some(self.key_edit.search.clone(), |d, s| {
                d.child(
                    div().flex_1().child(tid(
                        "key-search",
                        Input::new(&s).small().cleanable(true).prefix(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .child(t!("keys-search")),
                        ),
                    )),
                )
            })
            .child(tid(
                "key-import",
                tool_button("key-import", IconName::ArrowDownToLine, t!("keys-import"))
                    .on_click(cx.listener(|this, _, _, cx| this.import_shortcuts(cx))),
            ))
            .child(tid(
                "key-export",
                tool_button("key-export", IconName::ArrowUpToLine, t!("keys-export"))
                    .on_click(cx.listener(|this, _, _, cx| this.export_shortcuts(cx))),
            ))
            .child(tid(
                "key-reset-all",
                button(
                    "key-reset-all",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .icon(icon(IconName::RotateCcw))
                .label(t!("keys-reset-all"))
                .unavailable(changed == 0)
                .on_click(cx.listener(|this, _, _, cx| this.reset_all_shortcuts(cx))),
            ));

        div()
            .v_flex()
            .gap_1()
            .pb_2()
            .border_b_1()
            .border_color(p.border)
            .child(bar)
            .child(
                div().text_role(TextRole::Caption, cx).numeric().text_color(p.muted).child(match changed {
                    0 => {
                        "Click keys to change them, + to add another. Changes apply at once, menus \
                      included."
                            .to_string()
                    }
                    1 => "Click keys to change them, + to add another. 1 action differs from the \
                      shipped set."
                        .to_string(),
                    n => format!(
                        "Click keys to change them, + to add another. {n} actions differ from the \
                     shipped set."
                    ),
                }),
            )
            .when_some(self.key_edit.notice.clone(), |d, n| {
                d.child(div().text_role(TextRole::Caption, cx).child(n))
            })
    }

    /// Every action with its keys, grouped like the menus and narrowed by the search.
    pub(super) fn shortcut_list(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let binds = self.key_binds();
        let query = self
            .key_edit
            .search
            .as_ref()
            .map(|s| s.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();

        let mut list = div().v_flex();
        let mut list_is_empty = true;
        for group in shortcuts::GROUPS {
            let title = super::menus::menu_title(group);
            let rows: Vec<_> = shortcuts::ACTIONS
                .iter()
                .filter(|(g, _, _)| g == group)
                .filter(|(_, a, l)| shortcut_matches(&query, &title, l, &shown_keys(&binds, a)))
                .collect();
            if rows.is_empty() {
                continue;
            }
            list_is_empty = false;
            list = list.child(
                div()
                    .pt_3()
                    .pb_0p5()
                    .text_role(TextRole::Caption, cx)
                    .font_semibold()
                    .text_color(p.muted)
                    .child(title.to_uppercase()),
            );
            for (_, action, label) in rows {
                list = list.child(self.shortcut_row(action, label, &binds, cx));
            }
        }

        if list_is_empty {
            list = list.child(
                div()
                    .pt_3()
                    .text_role(TextRole::Body, cx)
                    .text_color(p.muted)
                    .child(t!("keys-no-match")),
            );
        }
        list
    }

    fn shortcut_row(
        &self,
        action: &'static str,
        label: &str,
        binds: &[Bind],
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let keys = shortcuts::keys_for(binds, action);
        let recording = self
            .key_edit
            .recording
            .as_ref()
            .filter(|(a, _)| a == action);
        let replacing = recording.and_then(|(_, r)| r.clone());
        let changed = shortcuts::is_changed(&self.settings.shortcuts, action);

        let chip = |text: String| {
            div()
                .px_1p5()
                .py(px(1.))
                .rounded(px(4.))
                .border_1()
                .text_role(TextRole::Caption, cx)
                .whitespace_nowrap()
                .child(text)
        };
        let mut chips = div().h_flex().flex_wrap().gap_1().items_center();
        let mut clashes: Vec<String> = Vec::new();
        for (i, k) in keys.iter().enumerate() {
            let k = k.to_string();
            if replacing.as_deref() == Some(k.as_str()) {
                continue;
            }
            let others = shortcuts::conflicts(binds, &k, action);
            let clash = !others.is_empty();
            if clash {
                let actions = others
                    .iter()
                    .map(|a| shortcuts::label(a))
                    .collect::<Vec<_>>()
                    .join(", ");
                clashes.push(t!(
                    "keys-also",
                    keys = shortcuts::display(&k),
                    actions = actions
                ));
            }
            let id = SharedString::from(format!("key-{action}-{i}"));
            chips = chips.child(tid(
                &id,
                chip(shortcuts::display(&k))
                    .id(id.clone())
                    .h_flex()
                    .gap_1()
                    .bg(p.raised)
                    .border_color(if clash { p.warn } else { p.border })
                    .cursor_pointer()
                    .hover(|d| d.bg(p.hover))
                    .when(clash, |d| {
                        d.child(icon(IconName::TriangleAlert).xsmall().text_color(p.warn))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_recording(action, Some(k.clone()), cx)
                    })),
            ));
        }
        if recording.is_some() {
            chips = chips.child(tid(
                "key-recording",
                chip(t!("keys-press"))
                    .border_color(p.accent)
                    .text_color(p.accent_text)
                    .bg(p.accent_soft),
            ));
        }
        if keys.is_empty() && recording.is_none() {
            chips = chips.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(t!("keys-none")),
            );
        }

        let plain = keys.iter().any(|k| shortcuts::is_plain(k));
        let mut controls = div().h_flex().gap_1().flex_shrink_0();
        if recording.is_some() {
            if replacing.is_some() {
                controls = controls.child(tid(
                    "key-remove",
                    button("key-remove", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                        .label(t!("keys-remove"))
                        .on_click(cx.listener(|this, _, _, cx| this.remove_recorded(cx))),
                ));
            }
            controls = controls.child(tid(
                "key-cancel",
                button("key-cancel", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                    .label(t!("export-cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.stop_recording(cx))),
            ));
        } else {
            controls = controls
                .when(changed, |d| {
                    d.child(tid(
                        format_args!("key-reset-{action}"),
                        tool_button(
                            SharedString::from(format!("key-reset-{action}")),
                            IconName::RotateCcw,
                            t!("keys-reset-one"),
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.reset_shortcut(action, cx)),
                        ),
                    ))
                })
                .child(tid(
                    format_args!("key-add-{action}"),
                    tool_button(
                        SharedString::from(format!("key-add-{action}")),
                        IconName::Plus,
                        t!("keys-add"),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.start_recording(action, None, cx)),
                    ),
                ));
        }

        let pending = self
            .key_edit
            .pending
            .as_ref()
            .filter(|pd| pd.action == action);

        div()
            .v_flex()
            .border_b_1()
            .border_color(p.border.opacity(0.5))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_3()
                    .py_0p5()
                    .min_h(px(28.))
                    .child(
                        div()
                            .w(px(210.))
                            .flex_shrink_0()
                            .v_flex()
                            .child(
                                div()
                                    .text_role(TextRole::Body, cx)
                                    .when(changed, |d| d.font_semibold())
                                    .child(label.to_string()),
                            )
                            .when(plain, |d| {
                                d.child(
                                    div()
                                        .text_role(TextRole::Caption, cx)
                                        .text_color(p.muted)
                                        .child(t!("keys-not-in-fields")),
                                )
                            }),
                    )
                    .child(div().flex_1().min_w_0().child(chips))
                    .child(controls),
            )
            .children(clashes.into_iter().map(|c| {
                div()
                    .pb_1()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.warn)
                    .child(c)
            }))
            .when_some(pending, |d, pd| {
                let shown = shortcuts::display(&pd.keys);
                let mut msg = Vec::new();
                if !pd.taken_by.is_empty() {
                    let actions = pd
                        .taken_by
                        .iter()
                        .map(|a| shortcuts::label(a))
                        .collect::<Vec<_>>()
                        .join(", ");
                    msg.push(t!("keys-used-by", keys = shown.as_str(), actions = actions));
                }
                if let Some(why) = &pd.reserved {
                    msg.push(t!("keys-reserved", keys = shown.as_str(), why = why));
                }
                let confirm = if pd.taken_by.is_empty() {
                    t!("keys-use-anyway")
                } else {
                    t!("keys-replace")
                };
                d.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .pb_1p5()
                        .child(icon(IconName::TriangleAlert).xsmall().text_color(p.warn))
                        .child(
                            div()
                                .flex_1()
                                // Wraps, so a long reason never pushes the buttons out.
                                .min_w_0()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.warn)
                                .child(msg.join(" ")),
                        )
                        .child(tid(
                            "key-replace",
                            button("key-replace", ButtonKind::Primary, ButtonSize::XSmall, cx)
                                .label(confirm)
                                .on_click(cx.listener(|this, _, _, cx| this.confirm_pending(cx))),
                        ))
                        .child(tid(
                            "key-cancel",
                            button("key-cancel", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                                .label(t!("export-cancel"))
                                .on_click(cx.listener(|this, _, _, cx| this.stop_recording(cx))),
                        )),
                )
            })
    }

    /// Help > Keyboard Shortcuts: the sheet, with an empty search field that has the focus.
    pub(super) fn open_shortcuts_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = match self.key_edit.sheet_search.clone() {
            Some(i) => i,
            None => {
                let i = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(t!("keys-sheet-search-placeholder"))
                });
                let sub = cx.subscribe(&i, |_, _, ev: &InputEvent, cx| {
                    if let InputEvent::Change = ev {
                        cx.notify();
                    }
                });
                self._subscriptions.push(sub);
                self.key_edit.sheet_search = Some(i.clone());
                i
            }
        };
        self.open_sheet(Sheet::Shortcuts, window, cx);
        input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });
    }

    /// The sheet's search text, lowercase and trimmed.
    fn sheet_query(&self, cx: &App) -> String {
        self.key_edit
            .sheet_search
            .as_ref()
            .map(|s| s.read(cx).value().trim().to_lowercase())
            .unwrap_or_default()
    }

    /// Customize...: Settings > Shortcuts, searched for what the sheet was searched for, so the
    /// same actions show there with their keys to change.
    fn customize_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self
            .key_edit
            .sheet_search
            .as_ref()
            .map(|s| s.read(cx).value().trim().to_string())
            .unwrap_or_default();
        self.open_settings_on(SettingsPane::Shortcuts, window, cx);
        if let Some(s) = self.key_edit.search.clone() {
            s.update(cx, |st, cx| st.set_value(query, window, cx));
        }
    }

    /// The actions that have keys, grouped like the menus and narrowed by `query`, as
    /// (menu title, [(label, keys)]).
    fn sheet_rows(&self, query: &str) -> Vec<(String, Vec<SheetRow>)> {
        let binds = self.key_binds();
        let mut out = Vec::new();
        for group in shortcuts::GROUPS {
            let title = super::menus::menu_title(group);
            let rows: Vec<_> = shortcuts::ACTIONS
                .iter()
                .filter(|(g, _, _)| g == group)
                .map(|(_, a, l)| (l.to_string(), shown_keys(&binds, a)))
                .filter(|(l, keys)| !keys.is_empty() && shortcut_matches(query, &title, l, keys))
                .collect();
            if !rows.is_empty() {
                out.push((title, rows));
            }
        }
        out
    }

    /// The read-only list in Help > Keyboard Shortcuts, from the current bindings: a search
    /// field and Customize... at the top, which stay in view while the list scrolls.
    pub(super) fn shortcuts_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let query = self.sheet_query(cx);
        let groups = self.sheet_rows(&query);
        let mut list = div().v_flex();
        if groups.is_empty() {
            list = list.child(
                div()
                    .pt_3()
                    .text_role(TextRole::Body, cx)
                    .text_color(p.muted)
                    .child(t!("keys-no-match")),
            );
        }
        for (title, rows) in groups {
            list = list.child(
                div()
                    .pt_2()
                    .pb_0p5()
                    .text_role(TextRole::Caption, cx)
                    .font_semibold()
                    .text_color(p.muted)
                    .child(title.to_uppercase()),
            );
            for (label, keys) in rows {
                list = list.child(
                    div()
                        .h_flex()
                        .justify_between()
                        .gap_3()
                        .py_0p5()
                        .border_b_1()
                        .border_color(p.border.opacity(0.5))
                        .child(div().text_role(TextRole::Body, cx).child(label))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .child(keys.join("  ")),
                        ),
                );
            }
        }
        let top = div()
            .flex_shrink_0()
            .h_flex()
            .gap_2()
            .px_4()
            .pt_1()
            .pb_2()
            .when_some(self.key_edit.sheet_search.clone(), |d, s| {
                d.child(div().flex_1().child(tid(
                    "keys-sheet-search",
                    Input::new(&s).small().cleanable(true),
                )))
            })
            .child(tid(
                "keys-customize",
                button(
                    "keys-customize",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .icon(icon(IconName::Settings))
                .label(t!("keys-customize"))
                .tooltip(t!("keys-customize-tip"))
                .on_click(cx.listener(|this, _, window, cx| this.customize_shortcuts(window, cx))),
            ));
        div()
            .flex_1()
            .min_h_0()
            .v_flex()
            .child(top)
            .child(
                div()
                    .id("sheet-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_4()
                    .child(list),
            )
            .into_any_element()
    }

    /// How many actions the Keyboard Shortcuts sheet lists now, for the UI test harness.
    pub(super) fn shortcuts_sheet_state(&self, cx: &App) -> String {
        if self.key_edit.sheet_search.is_none() {
            return String::new();
        }
        let n: usize = self
            .sheet_rows(&self.sheet_query(cx))
            .iter()
            .map(|(_, r)| r.len())
            .sum();
        format!("shortcuts sheet rows: {n}\n")
    }

    /// The shortcuts for the UI test harness's state text.
    pub(super) fn shortcuts_state(&self, cx: &App) -> String {
        let binds = self.key_binds();
        let mut out = String::new();
        // What GPUI actually has installed (the native menus read their keys from it).
        let mut installed: Vec<(String, String)> = Vec::new();
        for b in cx.key_bindings().borrow().bindings() {
            let Some(action) = b.action().name().strip_prefix("flexdrum::") else {
                continue;
            };
            let keys: Vec<String> = b
                .keystrokes()
                .iter()
                .filter_map(|k| shortcuts::from_keystroke(k.inner()))
                .collect();
            match installed.iter_mut().find(|(a, _)| a == action) {
                Some((_, k)) => *k += &format!(" {}", keys.join(" ")),
                None => installed.push((action.to_string(), keys.join(" "))),
            }
        }
        for (action, keys) in installed {
            out += &format!("keymap {action}: {keys}\n");
        }
        for (_, action, _) in shortcuts::ACTIONS.iter() {
            let keys = shortcuts::keys_for(&binds, action);
            if !keys.is_empty() {
                out += &format!("shortcut {action}: {}\n", keys.join(" "));
            }
        }
        out += &format!(
            "shortcuts changed: {}\nshortcut recording: {:?}\nshortcut pending: {:?}\n",
            !self.settings.shortcuts.is_empty(),
            self.key_edit.recording,
            self.key_edit
                .pending
                .as_ref()
                .map(|p| (&p.action, &p.keys, &p.taken_by, &p.reserved)),
        );
        out
    }
}

#[cfg(test)]
mod sheet_tests {
    use super::shortcut_matches;

    #[test]
    fn search_matches_names_menus_and_keys() {
        let keys = vec!["⌘E".to_string()];
        assert!(shortcut_matches("", "File", "Export...", &keys));
        assert!(shortcut_matches("expo", "File", "Export...", &keys));
        assert!(shortcut_matches("file", "File", "Export...", &keys));
        assert!(shortcut_matches("⌘e", "File", "Export...", &keys));
        assert!(!shortcut_matches("rotate", "File", "Export...", &keys));
    }
}
