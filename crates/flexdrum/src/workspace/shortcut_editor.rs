//! The Shortcuts pane of Settings: every action with its keys, recording new keys, conflicts,
//! reset, import and export; and the read-only Keyboard Shortcuts sheet.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::shortcuts::{self, Bind};
use super::testid::tid;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, tool_button};

/// Where the editor is: recording keys for an action, or asking about the keys just pressed.
#[derive(Default)]
pub(super) struct KeyEditor {
    /// Recording keys for an action, in place of one of its bindings when given.
    recording: Option<(String, Option<String>)>,
    pending: Option<Pending>,
    search: Option<Entity<InputState>>,
    /// The outcome of the last import or export.
    notice: Option<String>,
    /// The last keystroke went to the recorder rather than to the app.
    took_last_key: bool,
}

/// Keys that were pressed but need a decision: they belong to other actions or the system.
struct Pending {
    action: String,
    replacing: Option<String>,
    keys: String,
    taken_by: Vec<String>,
    reserved: Option<&'static str>,
}

impl Workspace {
    fn key_binds(&self) -> Vec<Bind> {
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
        self.status = format!(
            "{} is now {}",
            shortcuts::label(action),
            shortcuts::display(keys)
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
        self.key_edit.notice = Some("All shortcuts are back to their defaults.".into());
        self.apply_shortcuts(cx);
    }

    fn export_shortcuts(&mut self, cx: &mut Context<Self>) {
        let json = shortcuts::export(&self.settings.shortcuts);
        let dir = dirs::document_dir().unwrap_or_else(|| self.output_dir());
        let target = cx.prompt_for_new_path(&dir, Some("Flexdrum Shortcuts.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = target.await else {
                return;
            };
            let result = std::fs::write(&path, json);
            let _ = this.update(cx, |w, cx| {
                w.key_edit.notice = Some(match result {
                    Ok(()) => format!("Exported to {}", path.display()),
                    Err(e) => format!("Could not export: {e}"),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn import_shortcuts(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read = std::fs::read_to_string(&path).map_err(|e| e.to_string());
            let _ = this.update(cx, |w, cx| {
                let notice = read
                    .and_then(|j| shortcuts::import(&j))
                    .map(|(o, skipped)| {
                        w.settings.shortcuts = o;
                        w.apply_shortcuts(cx);
                        if skipped.is_empty() {
                            format!("Imported {}", path.display())
                        } else {
                            format!(
                                "Imported {}; skipped actions this version does not have: {}",
                                path.display(),
                                skipped.join(", ")
                            )
                        }
                    });
                w.key_edit.notice =
                    Some(notice.unwrap_or_else(|e| format!("Could not import: {e}")));
                cx.notify();
            });
        })
        .detach();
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
                                .child("Search"),
                        ),
                    )),
                )
            })
            .child(tid(
                "key-import",
                tool_button(
                    "key-import",
                    IconName::ArrowDownToLine,
                    "Import shortcuts...",
                )
                .on_click(cx.listener(|this, _, _, cx| this.import_shortcuts(cx))),
            ))
            .child(tid(
                "key-export",
                tool_button("key-export", IconName::ArrowUpToLine, "Export shortcuts...")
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
                .label("Reset All")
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
            let rows: Vec<_> = shortcuts::ACTIONS
                .iter()
                .filter(|(g, _, _)| g == group)
                .filter(|(_, a, l)| {
                    query.is_empty()
                        || l.to_lowercase().contains(&query)
                        || group.to_lowercase().contains(&query)
                        || shortcuts::keys_for(&binds, a)
                            .iter()
                            .any(|k| shortcuts::display(k).to_lowercase().contains(&query))
                })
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
                    .child(group.to_uppercase()),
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
                    .child("No action matches the search."),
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
                clashes.push(format!(
                    "{} is also {}",
                    shortcuts::display(&k),
                    others
                        .iter()
                        .map(|a| shortcuts::label(a))
                        .collect::<Vec<_>>()
                        .join(", ")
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
                chip("Press keys...".into())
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
                    .child("None"),
            );
        }

        let plain = keys.iter().any(|k| shortcuts::is_plain(k));
        let mut controls = div().h_flex().gap_1().flex_shrink_0();
        if recording.is_some() {
            if replacing.is_some() {
                controls = controls.child(tid(
                    "key-remove",
                    button("key-remove", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                        .label("Remove")
                        .on_click(cx.listener(|this, _, _, cx| this.remove_recorded(cx))),
                ));
            }
            controls = controls.child(tid(
                "key-cancel",
                button("key-cancel", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                    .label("Cancel")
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
                            "Reset to default",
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
                        "Add a shortcut",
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
                                        .child("Not while typing in a field"),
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
                    msg.push(format!(
                        "{shown} is used by {}.",
                        pd.taken_by
                            .iter()
                            .map(|a| shortcuts::label(a))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                if let Some(why) = pd.reserved {
                    msg.push(format!("{shown} may never reach Flexdrum: {why}."));
                }
                let confirm = if pd.taken_by.is_empty() {
                    "Use Anyway"
                } else {
                    "Replace"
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
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| this.stop_recording(cx))),
                        )),
                )
            })
    }

    /// The read-only list in Help > Keyboard Shortcuts, from the current bindings.
    pub(super) fn shortcuts_sheet(&self, cx: &App) -> Div {
        let p = palette(cx);
        let binds = self.key_binds();
        let mut list = div().v_flex().pt_2();
        for group in shortcuts::GROUPS {
            let rows: Vec<_> = shortcuts::ACTIONS
                .iter()
                .filter(|(g, a, _)| g == group && !shortcuts::keys_for(&binds, a).is_empty())
                .collect();
            if rows.is_empty() {
                continue;
            }
            list = list.child(
                div()
                    .pt_2()
                    .pb_0p5()
                    .text_role(TextRole::Caption, cx)
                    .font_semibold()
                    .text_color(p.muted)
                    .child(group.to_uppercase()),
            );
            for (_, action, label) in rows {
                let keys: Vec<String> = shortcuts::keys_for(&binds, action)
                    .iter()
                    .map(|k| shortcuts::display(k))
                    .collect();
                list = list.child(
                    div()
                        .h_flex()
                        .justify_between()
                        .py_0p5()
                        .border_b_1()
                        .border_color(p.border.opacity(0.5))
                        .child(div().text_role(TextRole::Body, cx).child(label.to_string()))
                        .child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .child(keys.join("  ")),
                        ),
                );
            }
        }
        list.child(
            div()
                .pt_3()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child("Change shortcuts in Settings, under Shortcuts."),
        )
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
        for (_, action, _) in shortcuts::ACTIONS {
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
                .map(|p| (&p.action, &p.keys, &p.taken_by, p.reserved)),
        );
        out
    }
}
