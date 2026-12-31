//! Survey (issue 759): 2 to 4 scans side by side at the same size, to compare frames of a roll
//! or the virtual copies of one. N opens it on the scans selected in the Library, or on the
//! pictures selected in the Edit filmstrip. The keys 0 to 5, P, X and U act on the outlined scan.
//!
//! A tile shows the render of its document when the scan is open, else the scan's cached view
//! developed with the library's setting, made off the main thread; until that is ready it shows
//! the Library's thumbnail.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use flexdrum_library::{Flag, Library, ScanRow};
use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{Mode, Workspace, view_scale};
use crate::render::{self, RenderInput, RepairCache, ViewColor};
use crate::scan_cache;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, badge, button};

/// The fewest and the most scans side by side.
const MIN: usize = 2;
const MAX: usize = 4;

pub(super) struct Survey {
    pub(super) tiles: Vec<ScanRow>,
    /// The outlined tile: ratings and flags go to it.
    at: usize,
    /// Developed pictures of the scans that are not open, by scan.
    images: HashMap<i64, Arc<RenderImage>>,
    /// Scans whose picture was asked for (made, being made, or not readable), with the number
    /// of that request.
    asked: HashMap<i64, u64>,
    /// The number of the newest request, so an older one that ends later is dropped.
    request: u64,
}

impl Survey {
    fn new(tiles: Vec<ScanRow>, at: usize) -> Survey {
        Survey {
            at: at.min(tiles.len().saturating_sub(1)),
            tiles,
            images: HashMap::new(),
            asked: HashMap::new(),
            request: 0,
        }
    }

    pub(super) fn outlined(&self) -> Option<i64> {
        self.tiles.get(self.at).map(|r| r.id)
    }

    /// Makes the picture of `scan` again: its setting changed.
    pub(super) fn forget(&mut self, scan: i64) {
        self.images.remove(&scan);
        self.asked.remove(&scan);
    }

    /// Makes every picture again: the colors of the view changed.
    pub(super) fn forget_all(&mut self) {
        self.images.clear();
        self.asked.clear();
    }

    /// Reads the scans again; one that left the library goes, and the outline stays on its
    /// scan. False when fewer than two are left.
    pub(super) fn refresh(&mut self, lib: &Library) -> bool {
        let outlined = self.outlined();
        self.tiles = (self.tiles.iter())
            .filter_map(|r| lib.scan(r.id).ok().flatten())
            .collect();
        self.at = (self.tiles.iter())
            .position(|r| Some(r.id) == outlined)
            .unwrap_or(0);
        self.tiles.len() >= MIN
    }
}

/// Tiles in each row: up to three side by side, four as two rows of two.
fn rows(count: usize) -> Vec<std::ops::Range<usize>> {
    if count == MAX {
        vec![0..2, 2..4]
    } else {
        std::iter::once(0..count).collect()
    }
}

/// The scan at `path` developed with its current library setting, for one tile.
fn develop_tile(
    lib: &Library,
    scan: i64,
    path: &Path,
    store: Option<&scan_cache::Store>,
    side: usize,
    color: ViewColor,
) -> Option<Arc<RenderImage>> {
    let shown = match scan_cache::open(path, store, side) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("survey: {}: {e}", path.display());
            return None;
        }
    };
    if let Some(store) = store {
        store.keep(path, side, &shown.view, shown.focus.as_deref());
    }
    let setting = (lib.history(scan).ok())
        .and_then(|h| h.current_step().map(|s| s.setting.clone()))
        .unwrap_or_else(|| shown.doc.current());
    let scale = view_scale(&shown.view, &shown.doc);
    let input = RenderInput::new(&shown.doc, setting, color, scale);
    let none = (false, false);
    Some(render::render_view(&shown.view, &input, none, &RepairCache::default()).image)
}

impl Workspace {
    pub(super) fn in_survey(&self) -> bool {
        self.library.survey.is_some()
    }

    /// P, X and U flag scans: in the Library, and in a survey wherever it is open.
    pub(super) fn flags_scans(&self) -> bool {
        self.in_library() || self.in_survey()
    }

    /// The scans a survey would show, in the order they are shown, and which one is current.
    fn survey_scans(&self) -> (Vec<i64>, Option<i64>) {
        match self.mode() {
            Mode::Library => (self.library_selection(), self.library.selected()),
            Mode::Edit => {
                let scan = |i: usize| self.library.scan_of(self.docs[i].id);
                let marked = (0..self.docs.len())
                    .filter(|&i| self.marked.contains(&self.docs[i].id))
                    .filter_map(scan)
                    .collect();
                (marked, self.selected.and_then(scan))
            }
            Mode::Scan => (Vec::new(), None),
        }
    }

    /// Whether the window has room for a survey now: the Library, or the viewer in Edit with no
    /// editor over it.
    fn shows_survey(&self) -> bool {
        match self.mode() {
            Mode::Library => true,
            Mode::Edit => self.editor.is_none(),
            Mode::Scan => false,
        }
    }

    /// N: opens the survey on the selected scans, or closes it.
    pub(super) fn toggle_survey(&mut self, cx: &mut Context<Self>) {
        if self.close_survey(cx) {
            return;
        }
        let Some(lib) = self.library.lib.clone().filter(|_| self.shows_survey()) else {
            return;
        };
        let (scans, current) = self.survey_scans();
        let tiles: Vec<ScanRow> = scans
            .iter()
            .filter_map(|&s| lib.scan(s).ok().flatten())
            .collect();
        if !(MIN..=MAX).contains(&tiles.len()) {
            self.status = t!("status-survey-select", min = MIN, max = MAX);
            return cx.notify();
        }
        let at = tiles
            .iter()
            .position(|r| Some(r.id) == current)
            .unwrap_or(0);
        self.library.survey = Some(Survey::new(tiles, at));
        // In Edit the outlined picture is the one that the inspector changes.
        self.outline_tile(at, cx);
        self.render_survey_docs(cx);
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Renders the open documents among the scans of the survey.
    fn render_survey_docs(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.library.survey else {
            return;
        };
        let docs: Vec<usize> = (s.tiles.iter())
            .filter_map(|r| self.doc_of_scan(r.id))
            .collect();
        for i in docs {
            self.ensure_render(i, cx);
        }
    }

    /// The display or its colors changed: every picture is made again.
    pub(super) fn survey_color_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.library.survey {
            s.forget_all();
            self.render_survey_docs(cx);
        }
    }

    /// Whether the menu offers the survey: one is open, or enough scans are selected.
    pub(super) fn survey_offered(&self) -> bool {
        self.in_survey() || self.survey_scans().0.len() >= MIN
    }

    /// Closes the survey; false when none was open.
    pub(super) fn close_survey(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.library.survey.take().is_some();
        if open {
            self.refresh_menus(cx);
            cx.notify();
        }
        open
    }

    /// Outlines tile `k`: it becomes the scan selected in the Library, or the picture selected
    /// in Edit when it is open there.
    fn outline_tile(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(scan) = self.library.survey.as_mut().and_then(|s| {
            s.at = k.min(s.tiles.len().saturating_sub(1));
            s.outlined()
        }) else {
            return;
        };
        if self.in_library() {
            self.library.keep_selected(scan);
        } else if let Some(i) = self.doc_of_scan(scan) {
            // The other pictures stay selected in the filmstrip.
            self.selected = Some(i);
            self.focus_doc(cx);
        }
        cx.notify();
    }

    /// The arrow keys move the outline in a survey; false when none is open.
    pub(super) fn step_survey(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) -> bool {
        let Some(s) = &self.library.survey else {
            return false;
        };
        let next = step(s.at, s.tiles.len(), dx, dy);
        self.outline_tile(next, cx);
        true
    }

    fn doc_of_scan(&self, scan: i64) -> Option<usize> {
        (self.docs.iter()).position(|d| self.library.scan_of(d.id) == Some(scan))
    }

    /// Asks for the pictures the survey still needs, one after another in the background.
    /// Called on every frame; cheap when nothing is missing.
    pub(super) fn survey_frame(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.library.survey else {
            return;
        };
        let want: Vec<(i64, std::path::PathBuf)> = (s.tiles.iter())
            .filter(|r| !r.missing && !s.asked.contains_key(&r.id))
            .filter(|r| self.doc_of_scan(r.id).is_none())
            .map(|r| (r.id, r.path.clone()))
            .collect();
        let Some(lib) = self.library.lib.clone().filter(|_| !want.is_empty()) else {
            return;
        };
        let store = self.library.scan_store();
        let files = self.library.files();
        let side = self.settings.performance.working_side();
        let color = self.view_color();
        let key = color.key();
        let Some(s) = &mut self.library.survey else {
            return;
        };
        s.request += 1;
        let request = s.request;
        s.asked.extend(want.iter().map(|(id, _)| (*id, request)));
        cx.spawn(async move |this, cx| {
            for (scan, path) in want {
                let (lib, store, color) = (lib.clone(), store.clone(), color.clone());
                // While the scan is restored: the survey asks again after that.
                let Some(held) = files.read(&path) else {
                    continue;
                };
                let image = cx
                    .background_executor()
                    .spawn(async move {
                        let _held = held;
                        develop_tile(&lib, scan, &path, store.as_ref(), side, color)
                    })
                    .await;
                let goes_on = this.update(cx, |w, cx| {
                    let current = w.view_color().key() == key;
                    let Some(s) = w.library.survey.as_mut().filter(|_| current) else {
                        return false;
                    };
                    // Asked for again since (its setting changed): that picture is on its way.
                    let newest = s.asked.get(&scan) == Some(&request);
                    if let (Some(image), true) = (image, newest) {
                        s.images.insert(scan, image);
                        cx.notify();
                    }
                    true
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// The survey over the whole center of the window.
    pub(super) fn survey_view(&self, s: &Survey, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let head = div()
            .h_flex()
            .justify_between()
            .px_3()
            .pt_2()
            .child(
                div()
                    .text_role(TextRole::Body, cx)
                    .child(t!("survey-title", count = s.tiles.len())),
            )
            .child(
                div()
                    .h_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(t!("survey-keys")),
                    )
                    .child(tid(
                        "survey-close",
                        button(
                            "survey-close",
                            ButtonKind::Secondary,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .label(t!("survey-close"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_survey(cx);
                        })),
                    )),
            );
        let mut body = div().v_flex().flex_1().min_h_0().gap_3().p_3();
        for r in rows(s.tiles.len()) {
            let mut row = div().h_flex().flex_1().min_h_0().w_full().gap_3();
            for k in r {
                row = row.child(self.survey_tile(s, k, cx));
            }
            body = body.child(row);
        }
        div()
            .id("survey")
            .v_flex()
            .size_full()
            .min_w_0()
            .bg(p.surround)
            .child(head)
            .child(body)
    }

    fn survey_tile(&self, s: &Survey, k: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let r = &s.tiles[k];
        let scan = r.id;
        let on = k == s.at;
        let image = (self.doc_of_scan(scan))
            .and_then(|i| self.docs[i].whole_picture().cloned())
            .or_else(|| s.images.get(&scan).cloned())
            .or_else(|| self.library.thumb(scan));
        let stars = r.rating.filter(|n| *n > 0).map(|n| "★".repeat(n.into()));
        let flag = match r.flag {
            Flag::Picked => Some(badge(t!("library-badge-picked"), p.accent, p.accent_fg, cx)),
            Flag::Rejected => Some(badge(
                t!("library-badge-rejected"),
                gpui_kit::black().opacity(0.7),
                gpui_kit::white(),
                cx,
            )),
            Flag::None => None,
        };
        tid(
            format_args!("survey-tile-{k}"),
            div()
                .id(("survey-tile", k))
                .v_flex()
                // The same width for each, whatever the caption's length.
                .flex_1()
                .flex_basis(px(0.))
                .min_w_0()
                .h_full()
                .gap_2()
                .p_2()
                .rounded(px(6.))
                .border_2()
                .border_color(if on {
                    p.fg
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    if ev.click_count() >= 2 {
                        this.library_open(scan, cx)
                    } else {
                        this.outline_tile(k, cx)
                    }
                }))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        // A rejected scan dims, so the keepers stand out.
                        .when(r.flag == Flag::Rejected, |d| d.opacity(0.55))
                        .children(image.map(|i| {
                            img(ImageSource::Render(i))
                                .size_full()
                                .object_fit(ObjectFit::Contain)
                        })),
                )
                .child(
                    div()
                        .h_flex()
                        .justify_center()
                        .gap_2()
                        .h(px(20.))
                        .text_role(TextRole::Caption, cx)
                        .child(div().min_w_0().truncate().child(r.title()))
                        .children(stars.map(|s| div().flex_shrink_0().text_color(p.warn).child(s)))
                        .children(flag),
                ),
        )
    }

    /// The Survey button over the Library grid, while 2 to 4 scans are selected.
    pub(super) fn survey_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let n = self.library.selected_count();
        (MIN..=MAX).contains(&n).then(|| {
            tid(
                "lib-survey",
                button("lib-survey", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                    .label(t!("survey-open", count = n))
                    .tooltip(t!("survey-open-tip"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_survey(cx))),
            )
        })
    }

    /// The survey for the UI tests' state.
    pub(super) fn survey_state(&self) -> String {
        let Some(s) = &self.library.survey else {
            return "survey: none\n".into();
        };
        let ready = (s.tiles.iter())
            .filter(|r| {
                s.images.contains_key(&r.id)
                    || (self.doc_of_scan(r.id)).is_some_and(|i| self.docs[i].rendered.is_some())
            })
            .count();
        let titles: Vec<String> = s.tiles.iter().map(ScanRow::title).collect();
        format!(
            "survey: {} scans outlined={} ready={ready} [{}]\n",
            s.tiles.len(),
            s.at,
            titles.join(" | ")
        )
    }
}

/// The tile an arrow key goes to from `at`; it stays at the edges.
fn step(at: usize, count: usize, dx: f32, dy: f32) -> usize {
    let two_rows = rows(count).len() > 1;
    let next = if dx != 0.0 {
        at as i32 + dx.signum() as i32
    } else if two_rows {
        at as i32 + 2 * dy.signum() as i32
    } else {
        at as i32
    };
    if (0..count as i32).contains(&next) {
        next as usize
    } else {
        at
    }
}

#[cfg(test)]
mod tests {
    use super::{rows, step};

    #[test]
    fn four_scans_take_two_rows() {
        assert_eq!((rows(2).len(), rows(3).len()), (1, 1));
        assert_eq!(rows(3)[0], 0..3);
        assert_eq!(rows(4), [0..2, 2..4]);
    }

    #[test]
    fn arrows_move_the_outline_and_stop_at_the_edges() {
        assert_eq!(step(0, 3, 1.0, 0.0), 1);
        assert_eq!(step(2, 3, 1.0, 0.0), 2);
        assert_eq!(step(0, 3, -1.0, 0.0), 0);
        assert_eq!(step(1, 3, 0.0, 1.0), 1);
        assert_eq!(step(1, 4, 0.0, 1.0), 3);
        assert_eq!(step(3, 4, 0.0, -1.0), 1);
        assert_eq!(step(1, 4, 0.0, -1.0), 1);
    }
}
