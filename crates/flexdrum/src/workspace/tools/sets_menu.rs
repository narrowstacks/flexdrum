//! The Sets button under the tools rail, its menu, and the field that names a set.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::sets::{BadName, ToolSet};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, RAIL_W, button};
use crate::workspace::help_panel::help_area;
use crate::workspace::inspector::InspectorTab;
use crate::workspace::testid::tid;
use crate::workspace::{Mode, Workspace};

/// The widest name in the menu.
const NAME_W: Pixels = px(220.);

/// The field that names a set.
pub(super) struct Naming {
    /// The set that gets the name. None: a new one, of the tools that are open.
    of: Option<usize>,
    input: Entity<InputState>,
    bad: Option<BadName>,
    _enter: Subscription,
}

impl BadName {
    fn text(self) -> String {
        match self {
            BadName::Empty => t!("tool-set-name-empty"),
            BadName::Taken => t!("tool-set-name-taken"),
            BadName::NoTools => t!("tool-set-no-tools"),
        }
    }
}

/// One line of the menu.
fn item(
    id: String,
    label: String,
    ws: &WeakEntity<Workspace>,
    act: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> PopupMenuItem {
    let (ws, text) = (ws.clone(), label.clone());
    PopupMenuItem::element(move |_, cx| {
        let line = div()
            .pr_4()
            .max_w(NAME_W)
            .truncate()
            .text_role_with(TextRole::Body, &palette(cx))
            .child(text.clone());
        tid(&id, line)
    })
    .accessibility_label(label)
    .on_click(move |_, window, cx| {
        ws.update(cx, |ws, cx| act(ws, window, cx)).ok();
    })
}

type SetAct = fn(&mut Workspace, usize, &mut Window, &mut Context<Workspace>);

/// What the menu shows, read when it opens.
struct Sets {
    /// Each name, and whether its tools are the open ones.
    names: Vec<(String, bool)>,
    /// A tool is open.
    any: bool,
}

impl Sets {
    /// A submenu that does one thing to a set.
    fn each(
        &self,
        menu: PopupMenu,
        (id, label): (&'static str, String),
        act: SetAct,
        ws: &WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let (names, ws) = (self.names.clone(), ws.clone());
        menu.submenu(label, window, cx, move |menu, _, _| {
            names.iter().enumerate().fold(menu, |menu, (n, (name, _))| {
                let id = format!("tool-set-{id}-{n}");
                menu.item(item(id, name.clone(), &ws, move |ws, window, cx| {
                    act(ws, n, window, cx)
                }))
            })
        })
    }

    fn menu(
        &self,
        mut menu: PopupMenu,
        ws: &WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        for (n, (name, open)) in self.names.iter().enumerate() {
            let id = format!("tool-set-{n}");
            let line = item(id, name.clone(), ws, move |ws, _, cx| ws.open_set(n, cx));
            menu = menu.item(line.checked(*open));
        }
        if !self.names.is_empty() {
            menu = menu.separator();
        }
        let save = item(
            "tool-set-save".into(),
            t!("tool-set-save"),
            ws,
            |ws, window, cx| ws.name_set(None, window, cx),
        );
        menu = menu.item(save.disabled(!self.any));
        if self.names.is_empty() {
            return menu;
        }
        if self.any {
            let replace = ("replace", t!("tool-set-replace"));
            menu = self.each(
                menu,
                replace,
                |w, n, _, cx| w.replace_set(n, cx),
                ws,
                window,
                cx,
            );
        }
        let rename = ("rename", t!("tool-set-rename"));
        let start: SetAct = |w, n, window, cx| w.name_set(Some(n), window, cx);
        menu = self.each(menu, rename, start, ws, window, cx);
        let delete = ("delete", t!("tool-set-delete"));
        self.each(
            menu,
            delete,
            |w, n, _, cx| w.delete_set(n, cx),
            ws,
            window,
            cx,
        )
    }
}

impl Workspace {
    fn set_name(&self, n: usize) -> String {
        let set = self.settings.tool_sets.get(n);
        set.map(|s| s.name.text()).unwrap_or_default()
    }

    /// Opens the tools of a set and closes the others. The picture stays as it is.
    fn open_set(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(set) = self.settings.tool_sets.get(n) else {
            return;
        };
        let open = set.open();
        for t in (open.kept.iter().copied()).chain(open.cards.iter().map(|c| c.tool)) {
            self.collapsed.remove(t.def().section);
        }
        if !open.cards.is_empty() {
            self.dens.front = false;
        }
        self.settings.open_tools = open;
        self.settings.show_right = true;
        self.settings.show_cards = true;
        // The tab first: it brings back its own scroll.
        self.set_inspector_tab(InspectorTab::Develop, cx);
        self.inspector_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn replace_set(&mut self, n: usize, cx: &mut Context<Self>) {
        (self.settings.tool_sets).replace(n, &self.settings.open_tools);
        self.status = t!("status-tool-set-saved", name = self.set_name(n));
        self.save_settings(cx);
        cx.notify();
    }

    fn delete_set(&mut self, n: usize, cx: &mut Context<Self>) {
        self.status = t!("status-tool-set-deleted", name = self.set_name(n));
        self.settings.tool_sets.delete(n);
        // The field names a set by its place, which can be another set's now.
        self.tools_ui.naming = None;
        self.save_settings(cx);
        cx.notify();
    }

    /// Shows the field for the name of set `of`, or of a new one.
    fn name_set(&mut self, of: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let start = of.map(|n| self.set_name(n)).unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("tool-set-name"))
                .default_value(start)
        });
        let enter = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.finish_naming(window, cx);
            }
        });
        // The menu gives the focus back to its button when it closes.
        let field = input.clone();
        window.defer(cx, move |window, cx| {
            field.update(cx, |st, cx| {
                st.focus(window, cx);
                st.select_all(window, cx);
            });
        });
        self.tools_ui.naming = Some(Naming {
            of,
            input,
            bad: None,
            _enter: enter,
        });
        cx.notify();
    }

    fn finish_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = &mut self.tools_ui.naming else {
            return;
        };
        let typed = field.input.read(cx).value().to_string();
        let sets = &mut self.settings.tool_sets;
        let done = match field.of {
            Some(n) => sets.rename(n, &typed),
            None => sets.add(&typed, &self.settings.open_tools),
        };
        match done {
            Ok(()) => {
                self.status = t!("status-tool-set-saved", name = typed.trim());
                self.save_settings(cx);
                self.stop_naming(window, cx);
            }
            Err(bad) => {
                field.bad = Some(bad);
                cx.notify();
            }
        }
    }

    /// Closes the name field when it is not on the screen any more, so that it does not keep the
    /// keyboard.
    pub(in crate::workspace) fn settle_naming(&mut self, window: &mut Window, cx: &mut App) {
        if self.tools_ui.naming.is_some()
            && !(self.mode() == Mode::Edit && self.settings.show_right)
        {
            self.tools_ui.naming = None;
            window.focus(&self.focus, cx);
        }
    }

    fn stop_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tools_ui.naming = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The button under the rail.
    pub(super) fn sets_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let ws = cx.weak_entity();
        let face = div()
            .v_flex()
            .items_center()
            .gap_0p5()
            .child(icon(IconName::LayoutList).small())
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_size(px(10.))
                    .child(t!("tool-sets")),
            );
        let trigger = button("tool-sets", ButtonKind::Ghost, ButtonSize::XSmall, cx)
            .h_auto()
            .w_full()
            .py_1()
            .text_color(p.muted)
            .accessibility_label(t!("tool-sets"))
            .tooltip(t!("tool-sets", "tooltip"))
            .child(face)
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, window, cx| {
                let Ok(sets) = ws.read_with(cx, |w, _| w.sets_now()) else {
                    return menu;
                };
                sets.menu(menu, &ws, window, cx)
            });
        div()
            .w(RAIL_W)
            .flex_shrink_0()
            .px_1()
            .py_1()
            .border_l_1()
            .border_t_1()
            .border_color(p.border)
            .child(tid("tool-sets", help_area("tool-sets", trigger)))
    }

    fn sets_now(&self) -> Sets {
        let open = &self.settings.open_tools;
        let sets = &self.settings.tool_sets;
        Sets {
            names: (sets.iter().map(|s| (s.name.text(), s.is_open(open)))).collect(),
            any: ToolSet::of(super::sets::SetName::Color, open).is_some(),
        }
    }

    /// The field that names a set, above the tools while it is open.
    pub(in crate::workspace) fn set_name_field(&self, cx: &mut Context<Self>) -> Option<Div> {
        let field = self.tools_ui.naming.as_ref()?;
        let p = palette(cx);
        let ok = button("tool-set-ok", ButtonKind::Secondary, ButtonSize::XSmall, cx)
            .label(t!("tool-set-ok"))
            .on_click(cx.listener(|this, _, window, cx| this.finish_naming(window, cx)));
        let cancel = button("tool-set-cancel", ButtonKind::Ghost, ButtonSize::XSmall, cx)
            .icon(icon(IconName::X))
            .tooltip(t!("tool-set-cancel"))
            .on_click(cx.listener(|this, _, window, cx| this.stop_naming(window, cx)));
        let input = div()
            .flex_1()
            .min_w_0()
            .child(tid("tool-set-name", Input::new(&field.input).xsmall()));
        let row = div()
            .h_flex()
            .gap_1()
            .child(input)
            .child(tid("tool-set-ok", ok))
            .child(tid("tool-set-cancel", cancel));
        let bad = field.bad.map(|b| {
            let line = div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.danger)
                .child(b.text());
            tid("tool-set-bad-name", line)
        });
        Some(
            div()
                .v_flex()
                .flex_shrink_0()
                .gap_1()
                .px_3()
                .py_2()
                .border_b_1()
                .border_color(p.border)
                // The field takes Esc for itself: catch it on the way down.
                .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.stop_naming(window, cx);
                    }
                }))
                .child(row)
                .children(bad),
        )
    }

    /// For the UI test harness's `state`.
    pub(super) fn sets_state(&self) -> String {
        let sets = self.sets_now();
        let all: Vec<_> = (sets.names.iter())
            .map(|(name, on)| format!("{name}{}", if *on { "*" } else { "" }))
            .collect();
        format!("[{}]", all.join(", "))
    }
}
