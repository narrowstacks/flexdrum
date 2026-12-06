//! The Dust section of the adjustments panel: FlexColor's dust and scratch repair (`ApplyDust`,
//! `DustLevel`), its grain filter, the choice of detector, and a viewer overlay of what the
//! repair marked.

use flexdrum_imaging::develop::{self, Dust, DustDetector};
use gpui_kit::component::Disableable;
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::*;

use super::testid::tid;
use super::{Doc, Workspace, slider};
use crate::doc::Step;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{Fill, checkbox, segment, segmented, switch};

pub(super) struct DustUi {
    pub level: Entity<SliderState>,
    /// The viewer shows the dust mask over the picture.
    pub show: bool,
}

impl DustUi {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Workspace>,
        subs: &mut Vec<Subscription>,
    ) -> Self {
        let level = slider(0.0, 100.0, 1.0, 50.0, cx);
        subs.push(cx.subscribe_in(
            &level,
            window,
            |this: &mut Workspace, _, ev: &SliderEvent, _, cx| match ev {
                SliderEvent::Change(_) => this.apply_dust_level(Step::Continue, cx),
                SliderEvent::Release(_) => {
                    if let Some(i) = this.selected {
                        this.docs[i].end_step();
                    }
                }
            },
        ));
        DustUi { level, show: false }
    }
}

impl Workspace {
    fn set_dust(&mut self, f: impl FnOnce(&mut Dust), step: Step, cx: &mut Context<Self>) {
        if self.syncing_sliders {
            return;
        }
        let Some(i) = self.selected else { return };
        let mut s = self.docs[i].setting();
        let mut d = develop::dust(&s);
        f(&mut d);
        if d == develop::dust(&s) {
            return;
        }
        develop::set_dust(&mut s, &d);
        self.docs[i].set_setting(s, step);
        self.ensure_render(i, cx);
        cx.notify();
    }

    /// Puts the Level slider's value into the setting.
    pub(super) fn apply_dust_level(&mut self, step: Step, cx: &mut Context<Self>) {
        let level = self.dust_ui.level.read(cx).value().start().round() as i64;
        self.set_dust(|d| d.level = level, step, cx);
    }

    pub(super) fn sync_dust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let level = develop::dust(&self.docs[i].setting()).level as f32;
        self.dust_ui
            .level
            .update(cx, |st, cx| st.set_value(level, window, cx));
    }

    pub(super) fn dust_state(&self) -> String {
        let Some(i) = self.selected else {
            return String::new();
        };
        let d = develop::dust(&self.docs[i].setting());
        format!(
            "dust: on={} level={} grain={} detector={:?} show={} marked={}\n",
            d.on,
            d.level,
            d.grain,
            d.detector,
            self.dust_ui.show,
            self.docs[i].dust.as_ref().map_or(0, |o| o.marked),
        )
    }

    /// The dust mask over the picture at `(x, y, w, h)`, when the overlay is on.
    pub(super) fn dust_layer(
        &self,
        v: Stateful<Div>,
        d: &Doc,
        rect: (f32, f32, f32, f32),
    ) -> Stateful<Div> {
        let Some(o) = d.dust.as_ref().filter(|_| self.dust_ui.show) else {
            return v;
        };
        let (x, y, w, h) = rect;
        v.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .child(img(ImageSource::Render(o.image.clone())).size_full()),
        )
    }

    pub(super) fn dust_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let p = palette(cx);
        let (head, open) = self.header_with_help(
            "Dust",
            IconName::ScanSearch,
            Some(
                "FlexColor finds specks against their surroundings; Auto looks for dust and \
                 scratches at every size."
                    .into(),
            ),
            None,
            cx,
        );
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let d = develop::dust(&self.docs[i].setting());
        let on = d.on;
        let mut seg = segmented(cx);
        for (id, label, det) in [
            ("dust-classic", "FlexColor", DustDetector::Classic),
            ("dust-auto", "Auto", DustDetector::Auto),
        ] {
            seg = seg.child(
                segment(id, label, None, d.detector == det, !on, cx).on_click(cx.listener(
                    move |this, _, _, cx| this.set_dust(|d| d.detector = det, Step::New, cx),
                )),
            );
        }
        let marked = self.docs[i].dust.as_ref().map(|o| o.marked);
        panel
            .child(div().py_1().child(tid(
                "dust-on",
                switch("dust-on", cx).label("Remove dust").checked(on).on_click(cx.listener(
                    |this, _: &bool, _, cx| this.set_dust(|d| d.on = !d.on, Step::New, cx),
                )),
            )))
            .child(seg)
            .child(self.slider_row(
                "dust-level",
                "Level",
                format!("{}", d.level),
                &self.dust_ui.level,
                50.0,
                Fill::Left,
                cx,
            ))
            .child(div().py_1().child(tid(
                "dust-grain",
                checkbox("dust-grain")
                    .label("Grain filter")
                    .checked(d.grain)
                    .disabled(!on)
                    .on_click(cx.listener(|this, _: &bool, _, cx| {
                        this.set_dust(|d| d.grain = !d.grain, Step::New, cx)
                    })),
            )))
            .child(div().py_1().child(tid(
                "dust-show",
                checkbox("dust-show")
                    .label("Show dust mask")
                    .checked(self.dust_ui.show)
                    .disabled(!on)
                    .on_click(cx.listener(|this, _: &bool, _, cx| {
                        this.dust_ui.show = !this.dust_ui.show;
                        cx.notify();
                    })),
            )))
            .child(div().text_role(TextRole::Caption, cx).numeric().text_color(p.muted).pt_1().child(match (on, marked) {
                (false, _) => "Off.".to_string(),
                (true, Some(n)) => format!("{n} pixels marked in this view: dust green, scratches yellow."),
                (true, None) => "Marks show once the view renders.".to_string(),
            }))
    }
}
