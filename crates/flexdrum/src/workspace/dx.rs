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
        let image = d.doc().image.clone();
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
        Some(match (stock, v.confident()) {
            (Some((s, _)), true) => format!("DX {}: {}.", v.product, s.name),
            (None, true) => format!("DX {}: not in the stock list.", v.product),
            (_, false) => format!("DX {} (unsure).", v.product),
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
                self.status = format!("DX {code} is {stock} from now on.");
            }
            Err(e) => self.status = format!("Could not save the DX number: {e}"),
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
                        .label("Read DX code")
                        .tooltip("Read the film's DX edge code on the preview's rebate")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.read_dx(doc, None, cx);
                        })),
                )),
            );
        };
        let Some(vote) = read.reading.vote() else {
            return Some(out.child(note("No DX edge code on the preview.".into())));
        };
        let code = vote.product;
        let reads = format!(
            "{} code{}",
            vote.agree,
            if vote.agree == 1 { "" } else { "s" }
        );
        let current = self.roll_ui.stock().map(|s| s.name.clone());
        match self.roll_ui.stocks.find_dx(code) {
            Some((s, verified)) => {
                let unconfirmed = if verified {
                    ""
                } else {
                    " (DX number not confirmed)"
                };
                if current.as_deref() == Some(s.name.as_str()) {
                    out = out.child(note(format!("DX {code} on the film ({reads}) agrees.")));
                } else if vote.confident() {
                    out = out.child(note(format!(
                        "DX {code} on the film ({reads}): {}{unconfirmed}",
                        s.name
                    )));
                    let name = s.name.clone();
                    out = out.child(tid(
                        "roll-dx-use",
                        button("roll-dx-use", ButtonKind::Secondary, ButtonSize::XSmall, cx)
                            .icon(icon(IconName::WandSparkles))
                            .label(format!("Use {}", s.name))
                            .tooltip("Set the roll's film and its defaults from the DX code")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.use_dx_stock(name.clone(), window, cx)
                            })),
                    ));
                } else {
                    out = out.child(note(format!(
                        "DX {code} read once ({}?); not sure enough to suggest.",
                        s.name
                    )));
                }
            }
            None => {
                out = out.child(note(format!(
                    "DX {code} on the film ({reads}) is not in the stock list."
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
                        .label(format!("Remember DX {code} as {name}"))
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
            out = out.child(note(format!(
                "Edge numbers of the crops: {}; scans on the roll take them.",
                edges.join(", ")
            )));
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
