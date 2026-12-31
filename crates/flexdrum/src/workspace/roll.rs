//! The Roll section of the adjustments panel (docs/roadmap/roll-cataloging-and-metadata.md):
//! pick or start the current roll and edit what is known about it; every crop scanned while it is
//! current joins it with the next frame number. The selected scan's frame number and caption are
//! edited here too, and marked filmstrip scans can join the roll in one go.
//!
//! Rolls are kept in the library (`flexdrum_library::Rolls`), or as small files in the config
//! folder (`Rolls/<id>.json`) when the library cannot be opened; each scan carries a copy of its
//! roll in its Flexdrum metadata.

use std::collections::HashMap;
use std::sync::Arc;

use flexdrum_imaging::catalog::{Catalog, FrameMeta, Place, Roll, StoredRoll, When};
use flexdrum_imaging::metadata::parse_keywords;
use flexdrum_imaging::setups::Setup;
use flexdrum_imaging::stocks::{self, Stock, StockDb};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::prefs::config_dir;
use super::roll_break::{self, Gauge, RollBatch};
use super::shortcuts;
use super::testid::tid;
use crate::doc::{Kind, Step};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, tool_button};
use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::{EngineKind, Film};

/// One text field of the section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Field {
    Label,
    Camera,
    Lens,
    Stock,
    Ei,
    NextFrame,
    Format,
    Developer,
    Lab,
    Shot,
    Location,
    Photographer,
    Copyright,
    Keywords,
    Notes,
    FrameNo,
    Caption,
    FrameKeywords,
}

impl Field {
    /// Always shown when a roll is current.
    const MAIN: [Field; 6] = [
        Field::Label,
        Field::Camera,
        Field::Lens,
        Field::Stock,
        Field::Ei,
        Field::NextFrame,
    ];
    /// Behind "More details".
    const MORE: [Field; 9] = [
        Field::Format,
        Field::Developer,
        Field::Lab,
        Field::Shot,
        Field::Location,
        Field::Photographer,
        Field::Copyright,
        Field::Keywords,
        Field::Notes,
    ];
    const FRAME: [Field; 3] = [Field::FrameNo, Field::Caption, Field::FrameKeywords];

    fn id(self) -> &'static str {
        match self {
            Field::Label => "roll-label",
            Field::Camera => "roll-camera",
            Field::Lens => "roll-lens",
            Field::Stock => "roll-stock",
            Field::Ei => "roll-ei",
            Field::NextFrame => "roll-next-frame",
            Field::Format => "roll-format",
            Field::Developer => "roll-developer",
            Field::Lab => "roll-lab",
            Field::Shot => "roll-shot",
            Field::Location => "roll-location",
            Field::Photographer => "roll-photographer",
            Field::Copyright => "roll-copyright",
            Field::Keywords => "roll-keywords",
            Field::Notes => "roll-notes",
            Field::FrameNo => "frame-no",
            Field::Caption => "frame-caption",
            Field::FrameKeywords => "frame-keywords",
        }
    }

    fn label(self) -> String {
        match self {
            Field::Label => t!("roll-field-roll"),
            Field::Camera => t!("roll-field-camera"),
            Field::Lens => t!("roll-field-lens"),
            Field::Stock => t!("roll-field-film"),
            Field::Ei => t!("roll-field-ei"),
            Field::NextFrame => t!("roll-field-next-frame"),
            Field::Format => t!("roll-field-format"),
            Field::Developer => t!("roll-field-developer"),
            Field::Lab => t!("roll-field-lab"),
            Field::Shot => t!("roll-field-shot"),
            Field::Location => t!("roll-field-place"),
            Field::Photographer => t!("roll-field-by"),
            Field::Copyright => t!("roll-field-copyright"),
            Field::Keywords | Field::FrameKeywords => t!("roll-field-keywords"),
            Field::Notes => t!("roll-field-notes"),
            Field::FrameNo => t!("roll-field-frame"),
            Field::Caption => t!("roll-field-caption"),
        }
    }

    /// An example of what goes in the field: names of real cameras, lenses and films stay as
    /// they are; the rest is in the app's language.
    fn placeholder(self) -> String {
        match self {
            Field::Label => "2026-041".into(),
            Field::Camera => "Nikon F3".into(),
            Field::Lens => "50mm f/1.4".into(),
            Field::Stock => "Portra 400".into(),
            Field::Ei => t!("roll-hint-ei"),
            Field::NextFrame => "1".into(),
            Field::Format => "135, 120, 4x5".into(),
            Field::Developer => "D-76 1:1".into(),
            Field::Shot => t!("roll-hint-date"),
            Field::Keywords => t!("roll-hint-keywords"),
            Field::FrameNo => "12".into(),
            Field::FrameKeywords => t!("roll-hint-frame-keywords"),
            Field::Lab
            | Field::Location
            | Field::Photographer
            | Field::Copyright
            | Field::Notes
            | Field::Caption => String::new(),
        }
    }

    fn is_frame(self) -> bool {
        Field::FRAME.contains(&self)
    }
}

fn opt(s: &str) -> Option<String> {
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The text a roll field shows.
fn roll_text(r: &StoredRoll, f: Field) -> String {
    let o = |v: &Option<String>| v.clone().unwrap_or_default();
    let roll = &r.roll;
    match f {
        Field::Label => roll.label.clone(),
        Field::Camera => o(&roll.camera),
        Field::Lens => o(&roll.lens),
        Field::Stock => o(&roll.stock),
        Field::Ei => roll.ei.map(|v| v.to_string()).unwrap_or_default(),
        Field::NextFrame => r.next_frame.clone(),
        Field::Format => o(&roll.format),
        Field::Developer => o(&roll.development.developer),
        Field::Lab => o(&roll.development.lab),
        Field::Shot => o(&roll.shot_from),
        Field::Location => roll
            .location
            .as_ref()
            .and_then(|l| l.name.clone())
            .unwrap_or_default(),
        Field::Photographer => o(&roll.photographer),
        Field::Copyright => o(&roll.copyright),
        Field::Keywords => roll.keywords.join(", "),
        Field::Notes => roll.notes.clone(),
        Field::FrameNo | Field::Caption | Field::FrameKeywords => String::new(),
    }
}

/// Puts typed text into a roll field. Numbers and dates that do not parse are left out (the
/// section says so).
fn set_roll_text(r: &mut StoredRoll, f: Field, v: &str) {
    let roll = &mut r.roll;
    match f {
        Field::Label => roll.label = v.trim().to_string(),
        Field::Camera => roll.camera = opt(v),
        Field::Lens => roll.lens = opt(v),
        Field::Stock => roll.stock = opt(v),
        Field::Ei => roll.ei = v.trim().parse().ok().filter(|e| *e > 0),
        Field::NextFrame => r.next_frame = v.trim().to_string(),
        Field::Format => roll.format = opt(v),
        Field::Developer => roll.development.developer = opt(v),
        Field::Lab => roll.development.lab = opt(v),
        Field::Shot => roll.shot_from = opt(v).filter(|d| When::parse(d).is_some()),
        Field::Location => {
            let place = roll.location.get_or_insert_with(Place::default);
            place.name = opt(v);
            if *place == Place::default() {
                roll.location = None;
            }
        }
        Field::Photographer => roll.photographer = opt(v),
        Field::Copyright => roll.copyright = opt(v),
        Field::Keywords => roll.keywords = parse_keywords(v),
        Field::Notes => roll.notes = v.to_string(),
        Field::FrameNo | Field::Caption | Field::FrameKeywords => {}
    }
}

fn frame_text(f: &FrameMeta, field: Field) -> String {
    match field {
        Field::FrameNo => f.frame_no.clone().unwrap_or_default(),
        Field::Caption => f.caption.clone().unwrap_or_default(),
        Field::FrameKeywords => f.keywords.join(", "),
        _ => String::new(),
    }
}

/// What the text fields were last filled from.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SyncKey {
    roll: Option<String>,
    doc: Option<u64>,
    rev: u64,
}

pub(super) struct RollUi {
    store: flexdrum_library::Rolls,
    pub(super) stocks: Arc<StockDb>,
    /// The roll new scans join.
    pub current: Option<StoredRoll>,
    /// Every saved roll, newest first.
    rolls: Vec<StoredRoll>,
    inputs: HashMap<Field, Entity<InputState>>,
    synced: Option<SyncKey>,
    /// Bumped when values change other than by typing, so the fields are filled again.
    rev: u64,
    /// The extra roll fields are shown.
    more: bool,
    /// The Scan inspector's Roll row shows the roll's fields (issue 752).
    pub(super) scan_open: bool,
    /// The DX edge code read on each preview (by document id).
    pub dx: HashMap<u64, super::dx::DxRead>,
}

impl RollUi {
    pub fn new(current: Option<&str>, store: flexdrum_library::Rolls) -> RollUi {
        if let Some(e) = stocks::use_user_file(Some(&config_dir().stocks())) {
            log::warn!("{e}");
        }
        let rolls = store.list();
        let current = current.and_then(|id| rolls.iter().find(|r| r.roll.id == id).cloned());
        RollUi {
            store,
            stocks: stocks::shared(),
            current,
            rolls,
            inputs: HashMap::new(),
            synced: None,
            rev: 0,
            more: false,
            scan_open: false,
            dx: HashMap::new(),
        }
    }

    pub(super) fn stock(&self) -> Option<&Stock> {
        let name = self.current.as_ref()?.roll.stock.as_deref()?;
        self.stocks.find(name)
    }
}

impl Workspace {
    /// Creates the text fields once and fills them when the current roll or the selected
    /// document changes. Called while rendering, which has the window the fields need.
    pub(super) fn sync_roll_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.roll_ui.inputs.is_empty() {
            for f in Field::MAIN
                .iter()
                .chain(&Field::MORE)
                .chain(&Field::FRAME)
                .copied()
            {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(f.placeholder()));
                let sub = cx.subscribe_in(
                    &input,
                    window,
                    move |this: &mut Self, input, ev: &InputEvent, _, cx| {
                        if let InputEvent::Change = ev {
                            let v = input.read(cx).value().to_string();
                            this.roll_field_changed(f, &v, cx);
                        }
                    },
                );
                self._subscriptions.push(sub);
                self.roll_ui.inputs.insert(f, input);
            }
        }
        let doc = self.selected.map(|i| self.docs[i].id);
        let key = SyncKey {
            roll: self.roll_ui.current.as_ref().map(|r| r.roll.id.clone()),
            doc,
            rev: self.roll_ui.rev,
        };
        if self.roll_ui.synced.as_ref() == Some(&key) {
            return;
        }
        let frame = self
            .selected
            .and_then(|i| self.docs[i].doc().catalog())
            .map(|c| c.frame);
        let values: Vec<(Entity<InputState>, String)> = self
            .roll_ui
            .inputs
            .iter()
            .map(|(f, input)| {
                let v = if f.is_frame() {
                    frame
                        .as_ref()
                        .map(|fr| frame_text(fr, *f))
                        .unwrap_or_default()
                } else {
                    self.roll_ui
                        .current
                        .as_ref()
                        .map(|r| roll_text(r, *f))
                        .unwrap_or_default()
                };
                (input.clone(), v)
            })
            .collect();
        for (input, v) in values {
            if input.read(cx).value().as_ref() != v {
                input.update(cx, |st, cx| st.set_value(v, window, cx));
            }
        }
        self.roll_ui.synced = Some(key);
    }

    /// Typing in a field: the current roll (saved at once and copied to its open scans) or the
    /// selected scan's frame.
    fn roll_field_changed(&mut self, f: Field, v: &str, cx: &mut Context<Self>) {
        if f.is_frame() {
            let Some(i) = self.selected else { return };
            let Some(mut c) = self.docs[i].doc().catalog() else {
                return;
            };
            if frame_text(&c.frame, f) == v.trim()
                || (f == Field::FrameKeywords && c.frame.keywords == parse_keywords(v))
            {
                return;
            }
            match f {
                Field::FrameNo => c.frame.frame_no = opt(v),
                Field::Caption => c.frame.caption = opt(v),
                Field::FrameKeywords => c.frame.keywords = parse_keywords(v),
                _ => {}
            }
            self.docs[i].set_catalog(Some(&c));
            return cx.notify();
        }
        let Some(mut r) = self.roll_ui.current.clone() else {
            return;
        };
        if roll_text(&r, f) == v {
            return;
        }
        set_roll_text(&mut r, f, v);
        if Some(&r) == self.roll_ui.current.as_ref() {
            // Nothing stored changed (a number or date still being typed).
            return cx.notify();
        }
        self.store_roll(r);
        cx.notify();
    }

    /// Saves `r` as the current roll and gives open scans of that roll the new values.
    fn store_roll(&mut self, r: StoredRoll) {
        if let Err(e) = self.roll_ui.store.save(&r) {
            self.tell_failed(t!("status-roll-save-failed", error = e.to_string()));
        }
        for d in &mut self.docs {
            if let Some(mut c) = d.doc().catalog()
                && c.roll.id == r.roll.id
                && c.roll != r.roll
            {
                c.roll = r.roll.clone();
                d.set_catalog(Some(&c));
            }
        }
        match self
            .roll_ui
            .rolls
            .iter_mut()
            .find(|x| x.roll.id == r.roll.id)
        {
            Some(x) => *x = r.clone(),
            None => self.roll_ui.rolls.insert(0, r.clone()),
        }
        self.roll_ui.current = Some(r);
    }

    fn set_current_roll(&mut self, r: Option<StoredRoll>, cx: &mut Context<Self>) {
        self.settings.current_roll = r.as_ref().map(|r| r.roll.id.clone());
        // A roll picked by hand says what is loaded: its first batch does not break it.
        self.settings.roll_batch = None;
        self.roll_ui.current = r;
        self.roll_ui.rev += 1;
        self.save_settings(cx);
        cx.notify();
    }

    /// Starts a roll: the camera, lens, film and speed of the current one carry over, the
    /// label counts on ("2026-041" after "2026-040"), frames start at 1.
    fn new_roll(&mut self, cx: &mut Context<Self>) {
        let roll = match &self.roll_ui.current {
            Some(prev) => successor(&prev.roll),
            None => Roll::new(""),
        };
        let r = StoredRoll {
            roll,
            next_frame: "1".into(),
        };
        self.store_roll(r.clone());
        self.status = t!("status-roll-new", roll = r.roll.title());
        self.set_current_roll(Some(r), cx);
    }

    /// Steps through the saved rolls (and "no roll" after the oldest).
    fn cycle_roll(&mut self, by: isize, cx: &mut Context<Self>) {
        self.roll_ui.rolls = self.roll_ui.store.list();
        let n = self.roll_ui.rolls.len() as isize;
        if n == 0 {
            return;
        }
        let at = self
            .roll_ui
            .current
            .as_ref()
            .and_then(|c| {
                self.roll_ui
                    .rolls
                    .iter()
                    .position(|r| r.roll.id == c.roll.id)
            })
            .map_or(n, |i| i as isize);
        let next = (at + by).rem_euclid(n + 1);
        let r = (next < n).then(|| self.roll_ui.rolls[next as usize].clone());
        self.set_current_roll(r, cx);
    }

    /// Puts the selected scan (and the marked ones) on the current roll. Scans without a frame
    /// number take the next ones, in filmstrip order.
    fn assign_roll(&mut self, cx: &mut Context<Self>) {
        let Some(mut r) = self.roll_ui.current.clone() else {
            return;
        };
        let sel = self.selected.map(|i| self.docs[i].id);
        let ids: Vec<u64> = self
            .docs
            .iter()
            .filter(|d| !d.is_preview() && (Some(d.id) == sel || self.marked.contains(&d.id)))
            .map(|d| d.id)
            .collect();
        let mut n = 0;
        for d in self.docs.iter_mut().filter(|d| ids.contains(&d.id)) {
            let frame_no = d
                .doc()
                .catalog()
                .and_then(|c| c.frame.frame_no)
                .or_else(|| {
                    let no = take_frame_no(&mut r);
                    Some(no)
                });
            let mut c = Catalog::new(r.roll.clone(), frame_no.clone());
            if let Some(old) = d.doc().catalog() {
                c.frame = FrameMeta {
                    roll: r.roll.id.clone(),
                    frame_no,
                    ..old.frame
                };
            }
            d.set_catalog(Some(&c));
            n += 1;
        }
        self.store_roll(r);
        self.roll_ui.rev += 1;
        self.status = t!(
            "status-roll-assigned",
            count = n,
            roll = self.roll_ui.current.as_ref().map_or("", |r| r.roll.title()),
            save = shortcuts::shortcut_hint("Save", cx)
        );
        cx.notify();
    }

    /// Takes the selected scan off its roll.
    fn remove_from_roll(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.docs[i].set_catalog(None);
        self.roll_ui.rev += 1;
        cx.notify();
    }

    /// Sets the current roll's film stock as if typed.
    pub(super) fn set_roll_stock(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(input) = self.roll_ui.inputs.get(&Field::Stock).cloned() {
            input.update(cx, |st, cx| st.set_value(name.to_string(), window, cx));
        }
        self.roll_field_changed(Field::Stock, name, cx);
    }

    /// The film stock's DX numbers were just changed (a remembered code): reload them.
    pub(super) fn reload_stocks(&mut self) {
        if let Some(e) = stocks::use_user_file(Some(&config_dir().stocks())) {
            self.tell_failed(e);
        }
        self.roll_ui.stocks = stocks::shared();
    }

    /// Film type and engine (and Print contrast) from the roll's stock, then the setup chosen for
    /// it, whose conversion wins over the stock's.
    pub(super) fn use_stock_defaults(&mut self, cx: &mut Context<Self>) {
        let Some(stock) = self.roll_ui.stock().cloned() else {
            return;
        };
        if self.selection_lacks_full_view(cx) {
            return;
        }
        self.set_film(stock.film(), cx);
        let setup = self.setups.for_stock(&stock).cloned();
        let engine = setup
            .as_ref()
            .filter(|s| s.film() == Some(stock.film()))
            .and_then(Setup::engine);
        self.set_engine(engine.unwrap_or(stock.engine()), cx);
        if let Some(i) = self.selected {
            let old = self.docs[i].setting();
            let mut s = old.clone();
            stock.apply_contrast(&mut s);
            if let Some(setup) = &setup {
                s = setup.apply_as_default(&s);
                // The FlexColor engine's levels come from the picture, not from the setup, as
                // on a new picture (`setups::start`).
                if self.engine == EngineKind::Classic {
                    s = self.fit_doc(self.engine, s, i);
                }
            }
            if s != old {
                self.docs[i].set_setting(s, Step::New);
                self.pending_slider_sync = true;
                self.ensure_render(i, cx);
            }
        }
        let kind = crate::labels::stock_type(stock.kind);
        let engine = crate::labels::engine(self.engine);
        self.status = match setup {
            Some(setup) => t!(
                "status-roll-stock-setup",
                stock = stock.name,
                kind = kind,
                engine = engine,
                setup = setup.name
            ),
            None => t!(
                "status-roll-stock-defaults",
                stock = stock.name,
                kind = kind,
                engine = engine
            ),
        };
        cx.notify();
    }

    /// Starts a new roll when the batch about to scan (in the current holder, with `film`, its
    /// crops `sizes_cm` across) cannot be on the current roll's film ([`roll_break::start_batch`]).
    /// Returns a note for the status line: the break, or a stock that does not suit the film type.
    pub(super) fn roll_for_batch(
        &mut self,
        film: Film,
        sizes_cm: impl IntoIterator<Item = (f32, f32)>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let current = self.roll_ui.current.clone()?;
        let mut next = RollBatch {
            roll: current.roll.id.clone(),
            holder: self.frame.name.to_string(),
            film,
            gauge: Gauge::of_crops(sizes_cm),
        };
        let last = self.settings.roll_batch.clone();
        let start =
            roll_break::start_batch(&current.roll, last.as_ref(), &next, &self.roll_ui.stocks);
        if let Some(roll) = start.new_roll {
            let r = StoredRoll {
                roll,
                next_frame: "1".into(),
            };
            next.roll = r.roll.id.clone();
            self.store_roll(r.clone());
            self.set_current_roll(Some(r), cx);
        }
        self.settings.roll_batch = Some(next);
        self.save_settings(cx);
        start.note
    }

    /// The roll and frame a new batch job's scan gets (the next frame number), or none without a
    /// current roll.
    pub(super) fn roll_for_job(&mut self, job: u64) {
        let Some(mut r) = self.roll_ui.current.clone() else {
            return;
        };
        let mut no = take_frame_no(&mut r);
        // The edge number under the crop, when the preview's DX code gives one.
        if let Some(edge) = self.dx_frame_for_job(job) {
            r.next_frame = flexdrum_imaging::catalog::next_frame_no(Some(&edge));
            no = edge;
        }
        self.job_plans
            .set_catalog(job, Catalog::new(r.roll.clone(), Some(no)));
        self.store_roll(r);
        self.roll_ui.rev += 1;
    }

    /// The id a roll fit over documents `members` shares: their catalog roll when they are all
    /// on one, else the current roll's for a preview's crops, else a new one.
    pub(super) fn roll_fit_id(&self, members: &[usize], preview: bool) -> String {
        let ids: Vec<Option<String>> = members
            .iter()
            .map(|&i| self.docs[i].doc().catalog().map(|c| c.roll.id))
            .collect();
        if let Some(Some(first)) = ids.first()
            && ids.iter().all(|x| x.as_ref() == Some(first))
        {
            return first.clone();
        }
        match (&self.roll_ui.current, preview) {
            (Some(r), true) => r.roll.id.clone(),
            _ => flexdrum_imaging::roll::new_id(),
        }
    }

    fn roll_input(&self, f: Field, cx: &App) -> Div {
        let p = palette(cx);
        let mut row = div().h_flex().gap_2().items_center().py(px(1.)).child(
            div()
                .w(px(72.))
                .flex_shrink_0()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(f.label()),
        );
        if let Some(input) = self.roll_ui.inputs.get(&f) {
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(tid(f.id(), Input::new(input).xsmall())),
            );
        }
        row
    }

    /// Earlier rolls' values for an empty field, as buttons that fill it in.
    fn suggestion_chips(&self, f: Field, cx: &mut Context<Self>) -> Option<Div> {
        let r = self.roll_ui.current.as_ref()?;
        if !roll_text(r, f).is_empty() {
            return None;
        }
        let values: Vec<String> = match f {
            Field::Camera => self.roll_ui.store.suggestions(|r| r.camera.as_ref()),
            Field::Lens => self.roll_ui.store.suggestions(|r| r.lens.as_ref()),
            _ => Vec::new(),
        };
        if values.is_empty() {
            return None;
        }
        let mut row = div().h_flex().flex_wrap().gap_1().pl(px(80.)).pb_1();
        for (n, v) in values.into_iter().take(3).enumerate() {
            let id = SharedString::from(format!("{}-pick-{n}", f.id()));
            let value = v.clone();
            row = row.child(tid(
                &id,
                button(id.clone(), ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .label(v)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(input) = this.roll_ui.inputs.get(&f).cloned() {
                            input.update(cx, |st, cx| st.set_value(value.clone(), window, cx));
                        }
                        this.roll_field_changed(f, &value, cx);
                    })),
            ));
        }
        Some(row)
    }

    /// What the typed film stock resolves to, or the closest names while it does not.
    fn stock_line(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = palette(cx);
        let typed = self.roll_ui.current.as_ref()?.roll.stock.clone()?;
        let note = |t: String| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .child(t)
        };
        let mut out = div().v_flex().gap_1().pl(px(80.)).pb_1();
        match self.roll_ui.stock() {
            Some(s) => {
                out = out.child(note(t!(
                    "roll-stock-line",
                    stock = s.name.clone(),
                    kind = crate::labels::stock_type(s.kind),
                    iso = s.iso,
                    process = s.process.to_string(),
                    discontinued = if s.discontinued { "yes" } else { "no" }
                )));
                if let Some(setup) = self.setups.for_stock(s) {
                    out = out.child(tid(
                        "roll-stock-setup",
                        note(t!("roll-stock-setup", setup = setup.name.clone())),
                    ));
                }
                out = out.child(tid(
                    "roll-stock-defaults",
                    button(
                        "roll-stock-defaults",
                        ButtonKind::Ghost,
                        ButtonSize::XSmall,
                        cx,
                    )
                    .icon(icon(IconName::WandSparkles))
                    .label(t!("roll-stock-defaults"))
                    .tooltip(t!("roll-stock-defaults-tip"))
                    .on_click(cx.listener(|this, _, _, cx| this.use_stock_defaults(cx))),
                ));
            }
            None => {
                let hits = self.roll_ui.stocks.search(&typed);
                if hits.is_empty() {
                    out = out.child(note(t!("roll-stock-unknown")));
                }
                let mut chips = div().h_flex().flex_wrap().gap_1();
                for (n, s) in hits.into_iter().take(3).enumerate() {
                    let id = SharedString::from(format!("roll-stock-pick-{n}"));
                    let name = s.name.clone();
                    chips = chips.child(tid(
                        &id,
                        button(id.clone(), ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .label(s.name.clone())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(input) = this.roll_ui.inputs.get(&Field::Stock).cloned()
                                {
                                    input.update(cx, |st, cx| {
                                        st.set_value(name.clone(), window, cx)
                                    });
                                }
                                this.roll_field_changed(Field::Stock, &name, cx);
                            })),
                    ));
                }
                out = out.child(chips);
            }
        }
        Some(out)
    }

    /// The Roll section: the current roll and its fields, then the selected scan's frame.
    pub(super) fn roll_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let (head, open) = self.header("Roll", None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let note = |t: String| {
            div()
                .text_role_with(TextRole::Caption, &p)
                .text_color(p.muted)
                .py_0p5()
                .child(t)
        };
        let current = self.roll_ui.current.as_ref();
        panel = self.roll_fields(panel, cx);

        // The selected scan's frame.
        let Some(i) = self.selected else {
            return panel;
        };
        let d = &self.docs[i];
        if d.is_preview() {
            return panel;
        }
        let marked = self
            .marked
            .iter()
            .filter(|id| {
                self.docs
                    .iter()
                    .any(|d| d.id == **id && !matches!(d.kind(), Kind::Preview { .. }))
            })
            .count()
            .max(1);
        panel = panel.child(div().h(px(1.)).my_1().bg(p.border));
        match d.doc().catalog() {
            Some(c) => {
                if current.is_none_or(|r| r.roll.id != c.roll.id) {
                    panel = panel.child(note(t!("roll-scan-on", roll = c.roll.title())));
                }
                for f in Field::FRAME {
                    panel = panel.child(self.roll_input(f, cx));
                }
                let mut row = div().h_flex().gap_1().pt_0p5();
                if current.is_some_and(|r| r.roll.id != c.roll.id) || marked > 1 {
                    row = row.child(self.assign_button(marked, cx));
                }
                row = row.child(tid(
                    "roll-remove",
                    button("roll-remove", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .label(t!("roll-take-off"))
                        .on_click(cx.listener(|this, _, _, cx| this.remove_from_roll(cx))),
                ));
                panel = panel.child(row);
            }
            None => {
                panel = panel.child(note(t!("roll-scan-on-none")));
                if current.is_some() {
                    panel = panel.child(self.assign_button(marked, cx));
                }
            }
        }
        panel
    }

    /// The Scan inspector's Roll row (issue 752): the roll that new scans join, with its film,
    /// camera and next frame, and Change... to edit it without leaving Scan.
    pub(super) fn roll_row(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let open = self.roll_ui.scan_open;
        let current = self.roll_ui.current.as_ref();
        let title = current.map_or(t!("roll-none"), |r| {
            t!("roll-row-title", roll = r.roll.title().to_string())
        });
        let line = match current {
            Some(r) => roll_summary(
                r.roll.stock.as_deref(),
                r.roll.camera.as_deref(),
                &r.next_frame,
            ),
            None => t!("roll-row-none"),
        };
        let row = div()
            .v_flex()
            .gap_0p5()
            .mt_2()
            .p_2()
            .rounded(px(8.))
            .bg(p.raised)
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(icon(IconName::Film).small().text_color(p.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_role(TextRole::Label, cx)
                            .child(title),
                    )
                    .child(tid(
                        "roll-row-change",
                        button("roll-row-change", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                            .label(if open {
                                t!("roll-row-done")
                            } else {
                                t!("roll-row-change")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.roll_ui.scan_open = !this.roll_ui.scan_open;
                                cx.notify();
                            })),
                    )),
            )
            .child(
                div()
                    .truncate()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child(line),
            );
        panel = panel.child(tid("roll-row", row));
        if open {
            panel = self.roll_fields(panel, cx);
        }
        panel
    }

    /// The roll picker and the current roll's fields: Edit > Info > Roll, and the Scan
    /// inspector's Roll row while it is open (issue 752).
    fn roll_fields(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let note = |t: String| {
            div()
                .text_role_with(TextRole::Caption, &p)
                .text_color(p.muted)
                .py_0p5()
                .child(t)
        };
        let current = self.roll_ui.current.as_ref();
        let has_rolls = !self.roll_ui.rolls.is_empty();
        let picker = div()
            .h_flex()
            .gap_1()
            .items_center()
            .child(tid(
                "roll-prev",
                tool_button("roll-prev", IconName::ChevronLeft, t!("roll-newer"))
                    .xsmall()
                    .disabled(!has_rolls)
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_roll(-1, cx))),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_role(TextRole::Title, cx)
                    .text_color(if current.is_some() { p.fg } else { p.muted })
                    .child(current.map_or(t!("roll-none"), |r| r.roll.title().to_string())),
            )
            .child(tid(
                "roll-next",
                tool_button("roll-next", IconName::ChevronRight, t!("roll-older"))
                    .xsmall()
                    .disabled(!has_rolls)
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_roll(1, cx))),
            ))
            .child(tid(
                "roll-new",
                button("roll-new", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                    .icon(icon(IconName::Plus))
                    .label(t!("names-new"))
                    .tooltip(t!("roll-new-tip"))
                    .on_click(cx.listener(|this, _, _, cx| this.new_roll(cx))),
            ))
            .child(tid(
                "roll-end",
                tool_button("roll-end", IconName::X, t!("roll-end-tip"))
                    .xsmall()
                    .disabled(current.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.set_current_roll(None, cx))),
            ));
        panel = panel.child(picker);
        match current {
            None => {
                panel = panel.child(note(t!("roll-none-note")));
            }
            Some(r) => {
                for f in Field::MAIN {
                    panel = panel.child(self.roll_input(f, cx));
                    if f == Field::Stock {
                        panel = panel.children(self.stock_line(cx));
                        panel = panel.children(self.dx_line(cx));
                    } else {
                        panel = panel.children(self.suggestion_chips(f, cx));
                    }
                }
                let more = self.roll_ui.more;
                panel = panel.child(tid(
                    "roll-more",
                    button("roll-more", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                        .icon(icon(if more {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        }))
                        .label(t!("roll-more"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.roll_ui.more = !this.roll_ui.more;
                            cx.notify();
                        })),
                ));
                if more {
                    for f in Field::MORE {
                        panel = panel.child(self.roll_input(f, cx));
                    }
                    let shot = self
                        .roll_ui
                        .inputs
                        .get(&Field::Shot)
                        .map(|i| i.read(cx).value().to_string())
                        .unwrap_or_default();
                    if !shot.trim().is_empty() && r.roll.shot_from.is_none() {
                        panel = panel.child(note(t!("roll-date-format")));
                    }
                }
            }
        }

        panel
    }

    fn assign_button(&self, marked: usize, cx: &mut Context<Self>) -> impl IntoElement {
        tid(
            "roll-assign",
            button("roll-assign", ButtonKind::Ghost, ButtonSize::XSmall, cx)
                .icon(icon(IconName::Film))
                .label(if marked > 1 {
                    t!("roll-assign-many", count = marked)
                } else {
                    t!("roll-assign")
                })
                .on_click(cx.listener(|this, _, _, cx| this.assign_roll(cx))),
        )
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn roll_state(&self) -> String {
        let mut out = match &self.roll_ui.current {
            Some(r) => format!(
                "roll: {} id={} camera={} stock={} ei={} next_frame={} keywords={:?}\n",
                r.roll.title(),
                r.roll.id,
                r.roll.camera.as_deref().unwrap_or("-"),
                r.roll.stock.as_deref().unwrap_or("-"),
                r.roll.ei.map_or("-".into(), |v| v.to_string()),
                r.next_frame,
                r.roll.keywords,
            ),
            None => "roll: none\n".into(),
        };
        for d in &self.docs {
            if let Some(c) = d.doc().catalog() {
                out += &format!(
                    "doc {} roll={} frame={} caption={} keywords={:?}\n",
                    d.name,
                    c.roll.title(),
                    c.frame.frame_no.as_deref().unwrap_or("-"),
                    c.frame.caption.as_deref().unwrap_or("-"),
                    c.frame.keywords,
                );
            }
        }
        out
    }
}

/// "Portra 400 · Nikon F3 · next frame 3": what the Roll row in Scan says about the current
/// roll, leaving out what is not known.
fn roll_summary(stock: Option<&str>, camera: Option<&str>, next_frame: &str) -> String {
    let mut parts: Vec<String> = [stock, camera]
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .collect();
    if !next_frame.trim().is_empty() {
        parts.push(t!("roll-row-next", frame = next_frame.trim().to_string()));
    }
    parts.join(" \u{b7} ")
}

/// A roll started after `prev`: the camera, lens, format, film, speed and credits carry over, the
/// label counts on.
pub(super) fn successor(prev: &Roll) -> Roll {
    let mut roll = Roll::new("");
    roll.camera = prev.camera.clone();
    roll.lens = prev.lens.clone();
    roll.format = prev.format.clone();
    roll.stock = prev.stock.clone();
    roll.ei = prev.ei;
    roll.photographer = prev.photographer.clone();
    roll.copyright = prev.copyright.clone();
    roll.label = next_label(&prev.label);
    roll
}

/// Hands out the roll's next frame number and counts on.
fn take_frame_no(r: &mut StoredRoll) -> String {
    let no = if r.next_frame.trim().is_empty() {
        "1".to_string()
    } else {
        r.next_frame.trim().to_string()
    };
    r.next_frame = flexdrum_imaging::catalog::next_frame_no(Some(&no));
    no
}

/// The label after `prev`: its trailing number plus one, padding kept ("2026-041" gives
/// "2026-042"); empty when it has no trailing number.
fn next_label(prev: &str) -> String {
    let digits: String = prev
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let Ok(n) = digits.parse::<u64>() else {
        return String::new();
    };
    format!(
        "{}{:0width$}",
        &prev[..prev.len() - digits.len()],
        n + 1,
        width = digits.len()
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Field, StoredRoll, next_label, roll_summary, roll_text, set_roll_text, take_frame_no,
    };

    #[test]
    fn roll_row_says_only_what_is_known() {
        assert_eq!(
            roll_summary(Some("Portra 400"), Some("Nikon F3"), "3"),
            "Portra 400 \u{b7} Nikon F3 \u{b7} next frame 3"
        );
        assert_eq!(roll_summary(None, Some(" "), "1"), "next frame 1");
        assert_eq!(roll_summary(Some("HP5"), None, " "), "HP5");
    }

    #[test]
    fn labels_and_frames_count_on() {
        assert_eq!(next_label("2026-041"), "2026-042");
        assert_eq!(next_label("Roll 9"), "Roll 10");
        assert_eq!(next_label("Lisbon"), "");
        let mut r = StoredRoll::default();
        assert_eq!(take_frame_no(&mut r), "1");
        assert_eq!(take_frame_no(&mut r), "2");
        r.next_frame = "09".into();
        assert_eq!(take_frame_no(&mut r), "09");
        assert_eq!(r.next_frame, "10");
    }

    #[test]
    fn fields_read_and_write_the_roll() {
        let mut r = StoredRoll::default();
        set_roll_text(&mut r, Field::Ei, "800");
        set_roll_text(&mut r, Field::Stock, " Portra 400 ");
        set_roll_text(&mut r, Field::Shot, "2026-04");
        set_roll_text(&mut r, Field::Location, "Lisbon");
        assert_eq!(r.roll.ei, Some(800));
        assert_eq!(roll_text(&r, Field::Stock), "Portra 400");
        assert_eq!(r.roll.shot_from, None, "an unfinished date is not stored");
        set_roll_text(&mut r, Field::Shot, "2026-04-12");
        assert_eq!(r.roll.shot_from.as_deref(), Some("2026-04-12"));
        assert_eq!(roll_text(&r, Field::Location), "Lisbon");
        set_roll_text(&mut r, Field::Location, "");
        assert_eq!(r.roll.location, None);
        set_roll_text(&mut r, Field::Ei, "fast");
        assert_eq!(r.roll.ei, None);
    }
}
