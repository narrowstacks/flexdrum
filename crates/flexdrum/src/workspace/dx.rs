//! The DX edge code in the window (docs/roadmap/dx-barcode-reading.md): every new preview is
//! read in the background (and again by Detect Frames, at the film's skew); the Roll section
//! suggests the stock the code names, and crops scanned onto a roll take the edge number under
//! them as their frame number.

use flexdrum_imaging::dx::{self, DxOptions, DxProduct, DxReading};
use flexdrum_imaging::stocks;
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use super::prefs::config_dir;
use super::testid::tid;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button};

/// What was read on one preview.
#[derive(Clone, Debug)]
pub(crate) struct DxRead {
    pub reading: DxReading,
    /// The preview's size on the film, cm (across, along).
    pub size_cm: (f32, f32),
}

impl DxRead {
    /// The edge number under a crop (fractions of the preview), when the codes are trusted.
    fn frame_for(&self, y: f32, h: f32) -> Option<String> {
        if !self.reading.frames_trusted() {
            return None;
        }
        let along = self.size_cm.1;
        self.reading.frame_at((y * along, (y + h) * along))
    }
}

impl Workspace {
    /// Reads the DX code on the preview with document id `doc` off the main thread and keeps
    /// the result for the Roll section. `skew` is the film's, when frame detection measured it.
    pub(super) fn read_dx(&mut self, doc: u64, skew: Option<f32>, cx: &mut Context<Self>) {
        let Some(d) = self.docs.iter().find(|d| d.id == doc && d.is_preview()) else {
            return;
        };
        let image = d.pixels().clone();
        let size_cm = d.size_cm();
        cx.spawn(async move |this, cx| {
            let reading = cx
                .background_executor()
                .spawn(async move {
                    dx::read(
                        &image,
                        &DxOptions {
                            size_cm,
                            skew_deg: skew,
                        },
                    )
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(note) = w.dx_note(&reading) {
                    let prev = w.status.trim_end();
                    let sep = match prev.chars().last() {
                        None => "",
                        Some('.') => " ",
                        Some(_) => ". ",
                    };
                    w.status = format!("{prev}{sep}{note}");
                }
                w.roll_ui.dx.insert(doc, DxRead { reading, size_cm });
                cx.notify();
            });
        })
        .detach();
    }

    /// A short status note for a reading that found a code.
    fn dx_note(&self, r: &DxReading) -> Option<String> {
        let v = r.vote()?;
        let stock = self.roll_ui.stocks.find_dx(v.product);
        let code = v.product.to_string();
        Some(match (stock, v.confident()) {
            (Some((s, _)), true) => t!("dx-note", code = code, stock = s.name.as_str()),
            (None, true) => t!("dx-note-unknown", code = code),
            (_, false) => t!("dx-note-unsure", code = code),
        })
    }

    /// The reading of the preview scans are taken from.
    fn target_dx(&self) -> Option<(u64, Option<&DxRead>)> {
        let i = self.target_preview()?;
        let id = self.docs[i].id;
        Some((id, self.roll_ui.dx.get(&id)))
    }

    /// The edge number for a batch job's crop, from its preview's DX code.
    pub(super) fn dx_frame_for_job(&self, job: u64) -> Option<String> {
        let (doc, crop) = self.job_crops.get(&job)?;
        self.roll_ui.dx.get(doc)?.frame_for(crop.y, crop.h)
    }

    /// Takes the stock the DX code names for the current roll, with its film defaults.
    fn use_dx_stock(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.set_roll_stock(&name, window, cx);
        self.use_stock_defaults(cx);
    }

    /// Remembers that a DX number means the roll's stock (`dx-codes.toml` next to the user's
    /// `stocks.toml`).
    fn remember_dx(&mut self, code: DxProduct, cx: &mut Context<Self>) {
        let Some(stock) = self.roll_ui.stock().map(|s| s.name.clone()) else {
            return;
        };
        let path = config_dir().stocks().with_file_name(stocks::DX_FILE);
        match stocks::remember_dx(&path, code, &stock) {
            Ok(()) => {
                self.reload_stocks();
                self.status = t!(
                    "dx-remembered",
                    code = code.to_string(),
                    stock = stock.as_str()
                );
            }
            Err(e) => self.tell_failed(t!("dx-save-failed", error = e.to_string())),
        }
        cx.notify();
    }

    /// Under the roll's Film field: what the DX code on the preview says, with a button to take
    /// the stock it names (or to remember an unknown number as the roll's stock).
    pub(super) fn dx_line(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let (doc, read) = self.target_dx()?;
        let note = |t: String| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(t)
        };
        let mut out = div().v_flex().gap_1().pl(px(80.)).pb_1();
        let Some(read) = read else {
            return Some(
                out.child(tid(
                    "roll-dx-read",
                    button("roll-dx-read", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(IconName::ScanSearch))
                        .label(t!("dx-read"))
                        .tooltip(t!("dx-read-tip"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.read_dx(doc, None, cx);
                        })),
                )),
            );
        };
        let Some(vote) = read.reading.vote() else {
            return Some(out.child(note(t!("dx-none"))));
        };
        let code = vote.product;
        let reads = t!("dx-codes", count = vote.agree);
        let current = self.roll_ui.stock().map(|s| s.name.clone());
        match self.roll_ui.stocks.find_dx(code) {
            Some((s, verified)) => {
                let unconfirmed = if verified {
                    String::new()
                } else {
                    t!("dx-unconfirmed")
                };
                if current.as_deref() == Some(s.name.as_str()) {
                    out = out.child(note(t!(
                        "dx-agrees",
                        code = code.to_string(),
                        reads = reads.as_str()
                    )));
                } else if vote.confident() {
                    out = out.child(note(t!(
                        "dx-names",
                        code = code.to_string(),
                        reads = reads.as_str(),
                        stock = s.name.as_str(),
                        unconfirmed = unconfirmed
                    )));
                    let name = s.name.clone();
                    out = out.child(tid(
                        "roll-dx-use",
                        button("roll-dx-use", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                            .icon(icon(IconName::WandSparkles))
                            .label(t!("dx-use", stock = s.name.as_str()))
                            .tooltip(t!("dx-use-tip"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.use_dx_stock(name.clone(), window, cx)
                            })),
                    ));
                } else {
                    out = out.child(note(t!(
                        "dx-unsure",
                        code = code.to_string(),
                        stock = s.name.as_str()
                    )));
                }
            }
            None => {
                out = out.child(note(t!(
                    "dx-unknown",
                    code = code.to_string(),
                    reads = reads.as_str()
                )));
                if let Some(name) = current.filter(|_| vote.confident()) {
                    out = out.child(tid(
                        "roll-dx-remember",
                        button(
                            "roll-dx-remember",
                            ButtonKind::Ghost,
                            ButtonSize::XSmall,
                            cx,
                        )
                        .label(t!(
                            "dx-remember",
                            code = code.to_string(),
                            stock = name.as_str()
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| this.remember_dx(code, cx))),
                    ));
                }
            }
        }
        let edges: Vec<String> = self
            .target_preview()
            .map(|i| self.docs[i].crops())
            .unwrap_or_default()
            .iter()
            .filter_map(|c| read.frame_for(c.y, c.h))
            .collect();
        if !edges.is_empty() {
            out = out.child(note(t!("dx-edges", edges = edges.join(", "))));
        }
        Some(out)
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn dx_state(&self) -> String {
        let mut out = String::new();
        for d in self.docs.iter().filter(|d| d.is_preview()) {
            let Some(r) = self.roll_ui.dx.get(&d.id) else {
                continue;
            };
            let v = r.reading.vote();
            out += &format!(
                "dx {}: codes={} product={} confident={} frames=[{}]\n",
                d.name,
                r.reading.marks.len(),
                v.map_or("-".into(), |v| v.product.to_string()),
                v.is_some_and(|v| v.confident()),
                d.crops()
                    .iter()
                    .map(|c| r.frame_for(c.y, c.h).unwrap_or_else(|| "-".into()))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        out
    }
}
