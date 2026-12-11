//! Custom holder editor, shown in place of the image viewer. A scale drawing of the holder sits
//! next to its apertures and their measurements; drag an aperture in the drawing to move it, or
//! its bottom edge to change its length. Every change is saved straight away.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use flextight::profiles::{self, HolderProfile, ProfileStore};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme, Disableable, Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::t;
use crate::theme::{TextRole, TextRoleExt};
use crate::widgets::tone::row_muted;
use crate::widgets::{ButtonKind, ButtonSize, SelectionExt, Unavailable, button, checkbox};
use crate::workspace::testid::tid;

/// The user's holder profiles and where they live on disk. Shared by the editor and the window.
pub struct Profiles {
    pub store: ProfileStore,
    pub path: PathBuf,
    pub error: Option<String>,
}

impl Profiles {
    pub fn load(path: PathBuf) -> Profiles {
        match ProfileStore::load(&path) {
            Ok(store) => Profiles {
                store,
                path,
                error: None,
            },
            Err(e) => Profiles {
                store: ProfileStore::default(),
                path,
                error: Some(e.to_string()),
            },
        }
    }

    pub fn save(&mut self) {
        self.error = self.store.save(&self.path).err().map(|e| e.to_string());
    }
}

/// The latest preview scan, placed where it lies on the holder (cm), drawn behind the apertures.
#[derive(Clone)]
pub struct Backdrop {
    pub image: Arc<RenderImage>,
    pub y_offset: f32,
    pub width: f32,
    pub height: f32,
    pub label: String,
}

pub enum EditorEvent {
    Close,
    /// Preview with this aperture's frame.
    Use(i32),
}

impl EventEmitter<EditorEvent> for HolderEditor {}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Move { aperture: usize, grab_cm: f32 },
    Resize { aperture: usize },
}

pub struct HolderEditor {
    profiles: Entity<Profiles>,
    holder: u32,
    selected: usize,
    split_n: usize,
    name: Entity<InputState>,
    code: Entity<InputState>,
    ap_name: Entity<InputState>,
    offset: Entity<InputState>,
    width: Entity<InputState>,
    height: Entity<InputState>,
    /// Field values need refreshing from the profile on the next render.
    stale: bool,
    drag: Option<Drag>,
    /// The drawing's scale and origin, held still while a drag is under way: the drawing would
    /// otherwise rescale as the holder grows, and the aperture would run away from the pointer.
    frozen: Option<(f32, f32, f32)>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    message: Option<String>,
    backdrop: Option<Backdrop>,
    /// Show the preview behind the apertures (on by default).
    show_backdrop: bool,
    _subs: Vec<Subscription>,
}

fn mm(cm: f32) -> String {
    format!("{:.1}", cm * 10.0)
}

impl HolderEditor {
    pub fn new(
        profiles: Entity<Profiles>,
        holder: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HolderEditor {
        let field =
            |window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx));
        let (name, code, ap_name, offset, width, height) = (
            field(window, cx),
            field(window, cx),
            field(window, cx),
            field(window, cx),
            field(window, cx),
            field(window, cx),
        );
        let mut subs = Vec::new();
        for f in [&name, &code, &ap_name, &offset, &width, &height] {
            subs.push(
                cx.subscribe_in(f, window, |this: &mut Self, _, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        this.commit_fields(cx);
                    }
                }),
            );
        }
        subs.push(cx.observe(&profiles, |_, _, cx| cx.notify()));
        HolderEditor {
            profiles,
            holder,
            selected: 0,
            split_n: 2,
            name,
            code,
            ap_name,
            offset,
            width,
            height,
            stale: true,
            drag: None,
            frozen: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            message: None,
            backdrop: None,
            show_backdrop: true,
            _subs: subs,
        }
    }

    /// Updates the preview shown behind the apertures (no-op when it is the same image).
    pub fn set_backdrop(&mut self, b: Option<Backdrop>, cx: &mut Context<Self>) {
        let same = match (&self.backdrop, &b) {
            (Some(a), Some(b)) => Arc::ptr_eq(&a.image, &b.image) && a.label == b.label,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.backdrop = b;
            cx.notify();
        }
    }

    /// Width and length the drawing must show: the holder, and the preview when shown.
    fn extent(&self, p: &HolderProfile) -> (f32, f32) {
        let (mut w, mut l) = (body_width(p), body_length(p));
        if let (true, Some(b)) = (self.show_backdrop, &self.backdrop) {
            w = w.max(b.width + 1.6);
            l = l.max(b.y_offset + b.height + 1.0);
        }
        (w, l)
    }

    pub fn holder_id(&self) -> u32 {
        self.holder
    }

    fn profile(&self, cx: &App) -> Option<HolderProfile> {
        self.profiles
            .read(cx)
            .store
            .holders
            .iter()
            .find(|h| h.id == self.holder)
            .cloned()
    }

    /// Applies a change to this holder, keeps it in range and saves the file.
    fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut HolderProfile)) {
        let id = self.holder;
        self.profiles.update(cx, |p, cx| {
            if let Some(h) = p.store.get_mut(id) {
                f(h);
                h.clamp();
            }
            p.save();
            cx.notify();
        });
    }

    fn commit_fields(&mut self, cx: &mut Context<Self>) {
        let read = |e: &Entity<InputState>, cx: &App| e.read(cx).value().trim().to_string();
        let num = |e: &Entity<InputState>, cx: &App| {
            read(e, cx)
                .replace(',', ".")
                .parse::<f32>()
                .ok()
                .map(|v| v / 10.0)
        };
        let name = read(&self.name, cx);
        let code_text = read(&self.code, cx);
        let ap_name = read(&self.ap_name, cx);
        let (off, w, h) = (
            num(&self.offset, cx),
            num(&self.width, cx),
            num(&self.height, cx),
        );
        let code = if code_text.is_empty() {
            Ok(None)
        } else {
            u16::from_str_radix(code_text.trim_start_matches("0x"), 16)
                .ok()
                .filter(|c| profiles::CUSTOM_CODES.contains(c))
                .map(Some)
                .ok_or(())
        };
        self.message = match code {
            Err(()) => Some(t!("holder-code-invalid")),
            Ok(_) => None,
        };
        let sel = self.selected;
        self.edit(cx, |p| {
            if !name.is_empty() {
                p.name = name;
            }
            if let Ok(c) = code {
                p.code = c;
            }
            if let Some(a) = p.apertures.get_mut(sel) {
                if !ap_name.is_empty() {
                    a.name = ap_name;
                }
                if let Some(v) = off {
                    a.y_offset = v;
                }
                if let Some(v) = w {
                    a.width = v;
                }
                if let Some(v) = h {
                    a.height = v;
                }
            }
        });
        self.stale = true;
        cx.notify();
    }

    fn refresh_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.profile(cx) else { return };
        self.selected = self.selected.min(p.apertures.len().saturating_sub(1));
        let a = p.apertures.get(self.selected).cloned();
        let set =
            |e: &Entity<InputState>, v: String, window: &mut Window, cx: &mut Context<Self>| {
                e.update(cx, |s, cx| s.set_value(v, window, cx));
            };
        set(&self.name, p.name.clone(), window, cx);
        set(
            &self.code,
            p.code.map(|c| format!("{c:04X}")).unwrap_or_default(),
            window,
            cx,
        );
        if let Some(a) = a {
            set(&self.ap_name, a.name, window, cx);
            set(&self.offset, mm(a.y_offset), window, cx);
            set(&self.width, mm(a.width), window, cx);
            set(&self.height, mm(a.height), window, cx);
        }
    }

    // ---- drawing -----------------------------------------------------------------------

    /// Scale and origin of the drawing: (px per cm, left, top) inside the canvas bounds.
    fn layout(&self, p: &HolderProfile) -> (f32, f32, f32) {
        if let Some(l) = self.frozen {
            return l;
        }
        let b = self.bounds.get();
        let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
        let (body_w, body_h) = self.extent(p);
        // 60 px on the left for the ruler.
        let s = ((bw - 100.0) / body_w).min((bh - 40.0) / body_h).max(1.0);
        (s, 60.0 + (bw - 60.0 - body_w * s) / 2.0, 20.0)
    }

    fn to_cm(&self, p: &HolderProfile, pos: Point<Pixels>) -> (f32, f32) {
        let b = self.bounds.get();
        let (s, left, top) = self.layout(p);
        (
            (f32::from(pos.x) - f32::from(b.origin.x) - left) / s,
            (f32::from(pos.y) - f32::from(b.origin.y) - top) / s,
        )
    }

    fn drawing(&self, p: &HolderProfile, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let pal = crate::theme::palette(cx);
        let (s, left, top) = self.layout(p);
        let (bw, bl) = self.extent(p);
        let cell = self.bounds.clone();
        let this = cx.entity().downgrade();
        let mut d = div()
            .id("holder-drawing")
            .relative()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, cx| {
                        if cell.get() != bounds {
                            cell.set(bounds);
                            let this = this.clone();
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        // Holder body.
        d = d.child(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(bw * s))
                .h(px(bl * s))
                .rounded_md()
                .bg(pal.raised)
                .border_1()
                .border_color(pal.border),
        );
        // The latest preview, where it lies on the holder, so apertures can be lined up on film.
        if let (true, Some(b)) = (self.show_backdrop, &self.backdrop) {
            let x = left + (bw - b.width) / 2.0 * s;
            d = d
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(top + b.y_offset * s))
                        .w(px(b.width * s))
                        .h(px(b.height * s))
                        .opacity(0.85)
                        .child(img(ImageSource::Render(b.image.clone())).size_full()),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(top + (b.y_offset + b.height) * s + 2.0))
                        .text_role(TextRole::Caption, cx)
                        .text_color(theme.muted_foreground)
                        .child(b.label.clone()),
                );
        }
        // Ruler: a tick every cm along the holder, labeled every 2 cm.
        for cm in 0..=(bl.floor() as i32) {
            let y = top + cm as f32 * s;
            d = d.child(
                div()
                    .absolute()
                    .left(px(left - 14.0))
                    .top(px(y))
                    .w(px(if cm % 2 == 0 { 10.0 } else { 6.0 }))
                    .h(px(1.0))
                    .bg(theme.muted_foreground),
            );
            if cm % 2 == 0 {
                d = d.child(
                    div()
                        .absolute()
                        .left(px(left - 56.0))
                        .top(px(y - 7.0))
                        .w(px(40.0))
                        .text_role(TextRole::Caption, cx)
                        .numeric()
                        .text_color(theme.muted_foreground)
                        .child(t!("units-grid-spacing", value = cm, unit = t!("units-cm"))),
                );
            }
        }
        // Apertures, centered across the field like the scan.
        for (i, a) in p.apertures.iter().enumerate() {
            let x = left + (bw - a.width) / 2.0 * s;
            let y = top + a.y_offset * s;
            let sel = i == self.selected;
            let label = t!(
                "holder-aperture-label",
                name = a.name.clone(),
                width = mm(a.width),
                length = mm(a.height)
            );
            d = d.child(
                div()
                    .id(("ap", i))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(a.width * s))
                    .h(px(a.height * s))
                    .bg(if sel {
                        pal.accent.opacity(0.2)
                    } else {
                        pal.fg.opacity(0.08)
                    })
                    .border_2()
                    .border_color(if sel { pal.accent } else { pal.muted })
                    .cursor_move()
                    .child(
                        div()
                            .p_1()
                            .text_role(TextRole::Caption, cx)
                            .numeric()
                            .text_color(if sel { pal.accent_text } else { pal.fg })
                            .child(label),
                    )
                    // Bottom edge: drag to change the length.
                    .child(
                        div()
                            .id(("ap-edge", i))
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom(px(-4.0))
                            .h(px(8.0))
                            .cursor_ns_resize()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.selected = i;
                                    this.stale = true;
                                    this.drag = Some(Drag::Resize { aperture: i });
                                    this.frozen = this.profile(cx).map(|p| this.layout(&p));
                                    cx.notify();
                                }),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            let Some(p) = this.profile(cx) else { return };
                            let (_, ycm) = this.to_cm(&p, ev.position);
                            let grab_cm = ycm - p.apertures[i].y_offset;
                            this.selected = i;
                            this.stale = true;
                            this.drag = Some(Drag::Move {
                                aperture: i,
                                grab_cm,
                            });
                            this.frozen = Some(this.layout(&p));
                            cx.notify();
                        }),
                    ),
            );
        }
        d.on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
            let (Some(drag), Some(p)) = (this.drag, this.profile(cx)) else {
                return;
            };
            let (_, ycm) = this.to_cm(&p, ev.position);
            // Snap to 0.5 mm, the precision FlexColor's holder measurements use.
            let snap = |v: f32| (v * 20.0).round() / 20.0;
            this.edit(cx, |p| match drag {
                Drag::Move { aperture, grab_cm } => {
                    p.apertures[aperture].y_offset = snap(ycm - grab_cm)
                }
                Drag::Resize { aperture } => {
                    let a = &mut p.apertures[aperture];
                    a.height = snap(ycm - a.y_offset).max(0.5);
                }
            });
            this.stale = true;
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.drag = None;
                this.frozen = None;
                cx.notify();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                this.drag = None;
                this.frozen = None;
                cx.notify();
            }),
        )
    }

    fn field(id: &str, label: &str, input: &Entity<InputState>, suffix: &str, cx: &App) -> Div {
        div()
            .h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .w(px(70.))
                    .text_role(TextRole::Caption, cx)
                    .child(label.to_string()),
            )
            .child(div().flex_1().child(tid(id, Input::new(input).small())))
            .child(
                div()
                    .w(px(24.))
                    .text_role(TextRole::Caption, cx)
                    .child(suffix.to_string()),
            )
    }
}

/// Explains apertures that overlap: FlexColor's split makes each frame 7 mm longer than the
/// step between them, so nothing between frames is lost.
fn overlap_note(p: &HolderProfile) -> Option<String> {
    let mut aps: Vec<_> = p.apertures.iter().collect();
    aps.sort_by(|a, b| a.y_offset.total_cmp(&b.y_offset));
    let pairs: Vec<String> = aps
        .windows(2)
        .filter_map(|w| {
            let o = w[0].y_offset + w[0].height - w[1].y_offset;
            (o > 0.01).then(|| {
                t!(
                    "holder-overlap",
                    first = w[0].name.clone(),
                    second = w[1].name.clone(),
                    mm = mm(o)
                )
            })
        })
        .collect();
    (!pairs.is_empty()).then(|| t!("holder-overlap-note", pairs = pairs.join("; ")))
}

/// The holder plate: the widest aperture plus a rim.
fn body_width(p: &HolderProfile) -> f32 {
    p.apertures.iter().map(|a| a.width).fold(0.0, f32::max) + 1.6
}

fn body_length(p: &HolderProfile) -> f32 {
    p.length().max(6.0) + 1.0
}

impl Render for HolderEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.stale) {
            self.refresh_fields(window, cx);
        }
        let theme = cx.theme().clone();
        let Some(p) = self.profile(cx) else {
            return div()
                .size_full()
                .child(t!("holder-deleted"))
                .into_any_element();
        };
        let base = profiles::base_frame(p.base_frame);
        let free = base.is_some_and(|b| profiles::free_width(b.model));
        let a = p.apertures.get(self.selected).cloned();
        let max_split = a.as_ref().map_or(0, |a| profiles::max_split(a.height));
        let n = self.split_n.clamp(2, max_split.max(2));
        let error = self.profiles.read(cx).error.clone();

        let mut list = div().v_flex().gap_0p5();
        for (i, ap) in p.apertures.iter().enumerate() {
            let sel = i == self.selected;
            list = list.child(
                div()
                    .id(("ap-row", i))
                    .h_flex()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_role(TextRole::Body, cx)
                    .cursor_pointer()
                    .selected_row(sel, cx)
                    .when(!sel, |d| d.hover(|d| d.bg(theme.secondary_hover)))
                    .child(ap.name.clone())
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .numeric()
                            .text_color(row_muted(&crate::theme::palette(cx)))
                            .child(t!(
                                "holder-aperture-row",
                                offset = mm(ap.y_offset),
                                width = mm(ap.width),
                                length = mm(ap.height)
                            )),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = i;
                        this.stale = true;
                        cx.notify();
                    })),
            );
        }

        let selected_frame = a.as_ref().map(|a| a.frame_id);
        let fields = div()
            .id("holder-fields")
            .v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_2()
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(theme.muted_foreground)
                    .child(t!("holder-custom")),
            )
            .child(Self::field(
                "holder-name",
                &t!("holder-name"),
                &self.name,
                "",
                cx,
            ))
            .child(Self::field(
                "holder-code",
                &t!("holder-code"),
                &self.code,
                &t!("holder-hex"),
                cx,
            ))
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(theme.muted_foreground)
                    .child(t!("holder-code-note")),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(theme.muted_foreground)
                    .child(match base {
                        Some(b) if free => t!(
                            "holder-base-free",
                            frame = b.name,
                            max = mm(profiles::max_width(b))
                        ),
                        Some(b) => t!("holder-base-fixed", frame = b.name),
                        None => t!("holder-base-unknown"),
                    }),
            )
            .child(
                div()
                    .pt_1()
                    .text_role(TextRole::Caption, cx)
                    .text_color(theme.muted_foreground)
                    .child(t!("holder-list-under")),
            )
            .child({
                let current = p.group();
                let mut row = crate::widgets::segmented(cx).flex_wrap();
                for g in flextight::frames::FORMAT_GROUPS {
                    row = row.child(
                        crate::widgets::segment(
                            SharedString::from(format!("category-{g}")),
                            g,
                            None,
                            g == current,
                            false,
                            cx,
                        )
                        .min_w(px(90.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |p| p.category = g.to_string())
                        })),
                    );
                }
                row
            })
            .child(tid(
                "show-backdrop",
                checkbox("show-backdrop")
                    .label(t!("holder-show-backdrop"))
                    .checked(self.show_backdrop)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.show_backdrop = *checked;
                        cx.notify();
                    })),
            ))
            .when(self.show_backdrop && self.backdrop.is_none(), |d| {
                d.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(theme.muted_foreground)
                        .child(t!("holder-no-backdrop")),
                )
            })
            .child(
                div()
                    .pt_2()
                    .text_role(TextRole::Caption, cx)
                    .text_color(theme.muted_foreground)
                    .child(t!("holder-apertures")),
            )
            .child(list)
            .when_some(overlap_note(&p), |d, note| {
                d.child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(theme.muted_foreground)
                        .child(note),
                )
            })
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .child(tid(
                        "ap-add",
                        button("ap-add", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                            .icon(crate::theme::icon(crate::icons::IconName::Plus))
                            .label(t!("holder-add"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let id = this.holder;
                                let added = this.profiles.update(cx, |p, cx| {
                                    let ok = p.store.add_aperture(id);
                                    p.save();
                                    cx.notify();
                                    ok
                                });
                                this.message = (!added).then(|| t!("holder-no-room"));
                                if added {
                                    this.selected = usize::MAX;
                                }
                                this.stale = true;
                                cx.notify();
                            })),
                    ))
                    .child(tid(
                        "ap-del",
                        button("ap-del", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                            .icon(crate::theme::icon(crate::icons::IconName::Minus))
                            .label(t!("library-remove"))
                            .unavailable(p.apertures.len() < 2)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let sel = this.selected;
                                this.edit(cx, |p| {
                                    if p.apertures.len() > 1 {
                                        p.apertures.remove(sel);
                                    }
                                });
                                this.stale = true;
                            })),
                    ))
                    .child(div().w(px(8.)))
                    .child(tid(
                        "split-minus",
                        button("split-minus", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .label("-")
                            .disabled(n <= 2)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.split_n = this.split_n.saturating_sub(1).max(2);
                                cx.notify();
                            })),
                    ))
                    .child(tid(
                        "split",
                        button("split", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                            .label(t!("holder-split", n = n))
                            .unavailable(max_split < 2)
                            .tooltip(t!("holder-split-tip"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let (id, sel) = (this.holder, this.selected);
                                this.message = None;
                                this.profiles.update(cx, |p, cx| {
                                    p.store.split(id, sel, n);
                                    p.save();
                                    cx.notify();
                                });
                                this.stale = true;
                                cx.notify();
                            })),
                    ))
                    .child(tid(
                        "split-plus",
                        button("split-plus", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .label("+")
                            .disabled(n >= max_split)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.split_n += 1;
                                cx.notify();
                            })),
                    )),
            )
            .when_some(a, |d, _| {
                d.child(
                    div()
                        .pt_2()
                        .text_role(TextRole::Caption, cx)
                        .text_color(theme.muted_foreground)
                        .child(t!("holder-selected")),
                )
                .child(Self::field(
                    "aperture-name",
                    &t!("holder-name"),
                    &self.ap_name,
                    "",
                    cx,
                ))
                .child(Self::field(
                    "aperture-offset",
                    &t!("holder-offset"),
                    &self.offset,
                    &t!("units-mm"),
                    cx,
                ))
                .child(Self::field(
                    "aperture-width",
                    &t!("holder-width"),
                    &self.width,
                    &t!("units-mm"),
                    cx,
                ))
                .child(Self::field(
                    "aperture-length",
                    &t!("holder-length"),
                    &self.height,
                    &t!("units-mm"),
                    cx,
                ))
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(theme.muted_foreground)
                        .child(t!("holder-drag-note")),
                )
            });
        // The actions stay at the bottom while the fields scroll.
        let sidebar = div()
            .v_flex()
            .w(px(340.))
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .when_some(self.message.clone().or(error), |d, m| {
                d.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .m_3()
                        .mb_0()
                        .p_2()
                        .rounded(px(6.))
                        .bg(theme.danger.opacity(0.15))
                        .text_role(TextRole::Caption, cx)
                        .text_color(theme.danger)
                        .child(div().flex_1().child(m))
                        .child(
                            crate::widgets::tool_button(
                                "dismiss-msg",
                                crate::icons::IconName::X,
                                t!("holder-dismiss"),
                            )
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.message = None;
                                cx.notify();
                            })),
                        ),
                )
            })
            .child(fields)
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .p_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(tid(
                        "done",
                        button("done", ButtonKind::Primary, ButtonSize::Small, cx)
                            .icon(crate::theme::icon(crate::icons::IconName::Check))
                            .label(t!("firmware-done"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(EditorEvent::Close))),
                    ))
                    .when_some(selected_frame, |d, f| {
                        d.child(tid(
                            "use",
                            button("use", ButtonKind::Secondary, ButtonSize::Small, cx)
                                .icon(crate::theme::icon(crate::icons::IconName::Eye))
                                .label(t!("holder-preview-aperture"))
                                .on_click(
                                    cx.listener(move |_, _, _, cx| cx.emit(EditorEvent::Use(f))),
                                ),
                        ))
                    })
                    .child(div().flex_1())
                    .child(tid(
                        "delete-holder",
                        button("delete-holder", ButtonKind::Ghost, ButtonSize::Small, cx)
                            .icon(crate::theme::icon(crate::icons::IconName::Trash))
                            .label(t!("holder-delete"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let id = this.holder;
                                this.profiles.update(cx, |p, cx| {
                                    p.store.remove(id);
                                    p.save();
                                    cx.notify();
                                });
                                cx.emit(EditorEvent::Close);
                            })),
                    )),
            );

        div()
            .h_flex()
            .size_full()
            .child(sidebar)
            .child(self.drawing(&p, cx))
            .into_any_element()
    }
}
