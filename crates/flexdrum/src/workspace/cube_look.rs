//! The LUT section of the Develop tab: a `.cube` file over a color negative's finished picture, and
//! how strong it is. The math and the folder of files are `flexdrum_imaging::cube_look`.

use flexdrum_imaging::cube_look::{self, CreativeLut};
use flexdrum_imaging::develop;
use flexdrum_imaging::knobs::KnobId;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::*;

use super::Workspace;
use super::pick::{PickKind, pick_path};
use super::tasks::Task;
use super::testid::tid;
use crate::doc::Step;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, select_chrome, select_content};

/// One line of the menu, with a test id.
fn item(id: String, label: String) -> PopupMenuItem {
    PopupMenuItem::element(move |_, cx| {
        let p = palette(cx);
        tid(
            id.clone(),
            div()
                .text_role_with(TextRole::Body, &p)
                .child(label.clone()),
        )
    })
}

impl Workspace {
    /// Puts `lut` on the document `doc`, or takes its LUT off, as one undo step. The strength
    /// stays when another LUT takes the place of one.
    fn set_lut(&mut self, doc: u64, lut: Option<CreativeLut>, cx: &mut Context<Self>) {
        let Some(i) = self.docs.iter().position(|d| d.id == doc) else {
            return;
        };
        self.edit_docs(&[i], Step::New, cx, |s| {
            let amount = develop::creative_lut(s).map_or(1.0, |l| l.amount);
            let lut = lut.clone().map(|l| CreativeLut { amount, ..l });
            develop::set_creative_lut(s, lut.as_ref())
        });
        self.pending_slider_sync = true;
        cx.notify();
    }

    /// Asks for a `.cube` file, keeps a copy of it and puts it on the selected document.
    fn load_lut(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.selected.map(|i| self.docs[i].id) else {
            return;
        };
        pick_path(
            cx,
            PickKind::Files,
            &t!("lut-load-prompt"),
            move |w, path, cx| {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let task = Task::new("Loading LUT", name.clone());
                w.run_task(
                    task,
                    cx,
                    move || cube_look::add(&path),
                    move |w, result, cx| match result {
                        Ok(lut) => {
                            w.status = t!("status-lut-loaded", name = lut.name.clone());
                            // Pictures that showed without this LUT until now have their setting
                            // already.
                            let id = lut.id.clone();
                            w.set_lut(doc, Some(lut), cx);
                            w.dens.drop_look();
                            for i in 0..w.docs.len() {
                                let has = develop::creative_lut(&w.docs[i].setting());
                                if has.is_some_and(|l| l.id == id) {
                                    w.ensure_render(i, cx);
                                }
                            }
                        }
                        Err(e) => {
                            w.status =
                                t!("status-lut-load-failed", name = name, error = e.to_string());
                        }
                    },
                );
            },
        );
    }

    /// For color negatives on Print and Flat only.
    pub(super) fn lut_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let setting = self.docs[i].setting();
        if !develop::takes_lut(&setting) {
            return panel;
        }
        let (head, open) = self.header_with_help(
            "Lut",
            IconName::Palette,
            Some(t!("lut-help").into()),
            None,
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let lut = develop::creative_lut(&setting);
        let label = lut
            .as_ref()
            .map_or_else(|| t!("lut-none"), |l| l.name.clone());
        let id = lut.as_ref().map(|l| l.id.clone());
        let (doc, this) = (self.docs[i].id, cx.entity().downgrade());
        let menu = select_chrome(
            button("lut-menu", ButtonKind::Ghost, ButtonSize::Small, cx),
            false,
            cx,
        )
        .child(select_content(IconName::Palette, false, label, cx))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let choose = |lut: Option<CreativeLut>| {
                let this = this.clone();
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    this.update(cx, |w, cx| w.set_lut(doc, lut.clone(), cx))
                        .ok();
                }
            };
            let mut menu = menu.min_w(px(200.)).max_h(px(420.)).scrollable(true).item(
                item("lut-none".into(), t!("lut-none"))
                    .checked(id.is_none())
                    .on_click(choose(None)),
            );
            for (n, l) in cube_look::available().into_iter().enumerate() {
                menu = menu.item(
                    item(format!("lut-{n}"), l.name.clone())
                        .checked(id.as_ref() == Some(&l.id))
                        .on_click(choose(Some(l))),
                );
            }
            let this = this.clone();
            menu.separator()
                .item(
                    item("lut-load".into(), t!("lut-load")).on_click(move |_, _, cx| {
                        this.update(cx, |w, cx| w.load_lut(cx)).ok();
                    }),
                )
        });
        panel = panel
            .child(tid("lut-menu", div().py_1().child(menu)))
            .children(self.knob_row(KnobId::LutAmount, &setting, cx));
        panel.children(cube_look::missing(&setting).map(|l| {
            let p = palette(cx);
            tid(
                "lut-missing",
                div()
                    .text_role_with(TextRole::Caption, &p)
                    .text_color(p.warn)
                    .pt_1()
                    .child(t!("lut-missing", name = l.name)),
            )
        }))
    }

    /// A line for the UI test harness's `state`.
    pub(super) fn lut_state(&self) -> String {
        let setting = self.selected.map(|i| self.docs[i].setting());
        match setting.as_ref().and_then(develop::creative_lut) {
            Some(l) => format!(
                "lut: {} {:.0}% missing={}\n",
                l.name,
                l.amount * 100.0,
                setting.is_some_and(|s| cube_look::missing(&s).is_some())
            ),
            None => "lut: none\n".into(),
        }
    }
}
