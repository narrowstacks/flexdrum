//! Which Flextights the person plans to use (Settings > Connect and the welcome guide ask), and
//! what the app does with the answer: the model that the frames, resolutions and scan plans are
//! for, the simulators it offers, and the firmware the import needs. The rules are plain
//! functions, so they test without GPUI.

use flextight::frames::{self, Frame};
use flextight::model::{Model, Protocol, Support};
use flextight::optics::Calibration;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::Workspace;
use super::prefs::AppSettings;
use super::testid::tid;
use crate::icons::IconName;
use crate::session::{Command, Source};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Status, button, checkbox, status_line};

/// The models `keys` ([`Model::key`]) name, in the order they were chosen. Keys of a newer
/// version are left out.
fn named(keys: &[String]) -> Vec<Model> {
    let mut models = Vec::new();
    for m in keys.iter().filter_map(|k| Model::from_key(k)) {
        if !models.contains(&m) {
            models.push(m);
        }
    }
    models
}

/// `models` with `model` chosen, or not chosen when it was. One always stays.
/// A model that the app cannot scan with goes out only.
fn toggled(models: &[Model], model: Model) -> Vec<Model> {
    let mut out = models.to_vec();
    match out.iter().position(|m| *m == model) {
        Some(_) if out.len() == 1 => {}
        Some(i) => {
            out.remove(i);
        }
        None if model.is_supported() => out.push(model),
        None => {}
    }
    out
}

/// Those of `models` that nobody has scanned with yet.
pub(super) fn unproven(models: &[Model]) -> Vec<Model> {
    let untested = |m: &Model| m.support() == Support::Untested;
    models.iter().copied().filter(untested).collect()
}

pub(super) fn model_list(models: &[Model]) -> String {
    let names: Vec<&str> = models.iter().map(|m| m.name()).collect();
    names.join(", ")
}

/// The name to show for a scanner that reports `name`: that name, unless it stands for another model
/// than the driver found (issue 906).
pub(super) fn scanner_name(name: String, model: Option<Model>) -> String {
    match model {
        Some(m) if Model::from_name(&name).is_some_and(|n| n != m) => {
            log::info!(
                "the scanner reports the name {name}, but it is a {}",
                m.name()
            );
            m.name().to_string()
        }
        _ => name,
    }
}

/// The model to plan for: the connected scanner's, else the first chosen one whose frames are
/// known, else the 848. The driver's word comes before the name that the scanner reports, which can
/// stand for another model (issue 906); an older scanner host sends only the name.
fn current(connected: Option<(&str, Option<Model>)>, chosen: &[Model]) -> Model {
    connected
        .and_then(|(name, model)| model.or_else(|| Model::from_name(name)))
        .or_else(|| {
            let known = |m: &Model| !frames::for_model(*m).is_empty();
            chosen.iter().copied().find(known)
        })
        .unwrap_or(Model::F848)
}

/// The standard frames of `model`; the 848's while its own are not known.
pub(super) fn standard_frames(model: Model) -> &'static [Frame] {
    match frames::for_model(model) {
        [] => frames::for_model(Model::F848),
        own => own,
    }
}

/// The frame of `model` to start with: 60x60 (FlexColor's id 1), else its first.
pub(super) fn first_frame(model: Model) -> Frame {
    let all = standard_frames(model);
    all.iter().find(|f| f.id == 1).copied().unwrap_or(all[0])
}

/// `frame` for a scanner that offers `frames`: the same standard frame in its size there, else
/// `first`. A frame of a custom holder stays.
fn frame_in(frames: &[Frame], first: Frame, frame: Frame) -> Frame {
    if frames::by_id(frame.id).is_none() {
        return frame;
    }
    frames
        .iter()
        .find(|f| f.id == frame.id)
        .or_else(|| frames.iter().find(|f| f.name == frame.name))
        .copied()
        .unwrap_or(first)
}

/// The simulators to offer: of the `chosen` models with a driver, else the 848's.
fn simulators(chosen: &[Model], supported: impl Fn(Model) -> bool) -> Vec<Model> {
    let mut out: Vec<Model> = chosen.iter().copied().filter(|m| supported(*m)).collect();
    if out.is_empty() {
        out.push(Model::F848);
    }
    out
}

/// What the list says about how well a model works, and whether that is a caution.
fn support_note(support: Support) -> (String, bool) {
    match support {
        Support::Tested => (t!("scanner-models-tested"), false),
        Support::Untested => (t!("scanner-models-untested"), true),
        Support::Planned => (t!("scanner-models-planned"), true),
    }
}

impl AppSettings {
    /// The scanners the person chose; the 848 when they chose none.
    pub(super) fn scanner_models(&self) -> Vec<Model> {
        let models = self.named_scanners();
        if models.is_empty() {
            return vec![Model::F848];
        }
        models
    }

    /// The scanners the person chose, possibly none yet.
    pub(super) fn named_scanners(&self) -> Vec<Model> {
        named(&self.scanners)
    }

    pub(super) fn set_scanner_models(&mut self, models: &[Model]) {
        self.scanners = models.iter().map(|m| m.key().to_string()).collect();
        // A guess that the person took out is none.
        self.scanners_guessed.retain(|k| self.scanners.contains(k));
    }

    /// Adds a scanner in use to the chosen ones; whether it was not there.
    pub(super) fn add_scanner(&mut self, model: Model) -> bool {
        let mut models = self.named_scanners();
        if models.contains(&model) {
            return false;
        }
        models.push(model);
        self.set_scanner_models(&models);
        true
    }
}

impl Workspace {
    /// The scanner model that frames, resolutions and scan plans are for.
    pub(super) fn model(&self) -> Model {
        let connected =
            (self.connected.as_ref()).map(|(name, _)| (name.as_str(), self.search.model));
        current(connected, &self.settings.scanner_models())
    }

    /// The optics to plan scans with. A scan uses the scanner's own calibration.
    pub(super) fn calibration(&self) -> Calibration {
        Calibration::for_model(self.model())
    }

    /// Automatic holder detection is on and the scanner can read holders.
    pub(super) fn detects_holder(&self) -> bool {
        self.settings.auto_detect_holder && self.model().reads_holder_code()
    }

    /// Autofocus before each scan is on and the scanner has it.
    pub(super) fn autofocuses(&self) -> bool {
        self.settings.autofocus && self.model().has_autofocus()
    }

    /// The lens zooms to a crop: the person turned it on and the scanner can.
    pub(super) fn zooms(&self) -> bool {
        self.zoom && self.model().zooms_to_crop()
    }

    /// A scanner connected or the chosen ones changed: the frame and the resolution follow the
    /// model.
    pub(super) fn follow_model(&mut self) {
        self.set_frame_model(self.model());
    }

    pub(super) fn set_frame_model(&mut self, model: Model) {
        self.frame = frame_in(standard_frames(model), first_frame(model), self.frame);
        self.keep_resolution_offered();
    }

    /// The simulators to offer. `FLEXDRUM_SIM_MODEL` selects one for a test.
    fn simulators(&self) -> Vec<Model> {
        if std::env::var_os("FLEXDRUM_SIM_MODEL").is_some() {
            return vec![crate::session::sim_model()];
        }
        simulators(&self.settings.scanner_models(), Model::is_supported)
    }

    /// Connects the simulator of the first chosen scanner, and returns which one that is.
    pub(super) fn connect_simulator(&mut self) -> Model {
        let model = self.simulators()[0];
        self.simulate(model);
        model
    }

    fn simulate(&mut self, model: Model) {
        self.session
            .send(Command::Connect(Source::Simulator(model)));
    }

    /// A button that connects the simulator, and then closes the sheet it is in (`closes`). With
    /// more than one simulator to offer, it opens a list of them.
    pub(super) fn simulator_button(
        &self,
        id: &'static str,
        kind: ButtonKind,
        label: String,
        closes: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let trigger = button(id, kind, ButtonSize::Small, cx)
            .icon(icon(IconName::Cpu))
            .label(label);
        let models = self.simulators();
        if let [model] = models[..] {
            let trigger = trigger.on_click(cx.listener(move |this, _, window, cx| {
                this.simulate(model);
                if closes {
                    // To the main window, also when Settings opened this sheet.
                    this.sheet_returns = false;
                    this.close_sheet(window, cx);
                }
                cx.notify();
            }));
            return tid(id, trigger).into_any_element();
        }
        let this = cx.entity().downgrade();
        let trigger = trigger.dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            for &model in &models {
                let this = this.clone();
                menu = menu.item(
                    PopupMenuItem::element(move |_, cx| {
                        let p = palette(cx);
                        tid(
                            format!("{id}-{}", model.key()),
                            div().text_role_with(TextRole::Body, &p).child(model.name()),
                        )
                    })
                    .on_click(move |_, window, cx| {
                        this.update(cx, |this, cx| {
                            this.simulate(model);
                            if closes {
                                // To the main window, also when Settings opened this sheet.
                                this.sheet_returns = false;
                                this.close_sheet(window, cx);
                            }
                            cx.notify();
                        })
                        .ok();
                    }),
                );
            }
            menu
        });
        tid(id, div().child(trigger)).into_any_element()
    }

    /// The person's answer: the frame, the resolution and the firmware follow it.
    fn choose_scanners(&mut self, models: &[Model], cx: &mut Context<Self>) {
        self.settings.set_scanner_models(models);
        self.follow_model();
        self.save_settings(cx);
    }

    /// Every Flextight as a list to choose from, with `chosen` checked: the welcome guide's
    /// question and Settings > Connect.
    pub(super) fn scanner_model_list(&self, chosen: &[Model], cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let groups = [
            (Protocol::Two, t!("scanner-models-group-numbered")),
            (Protocol::One, t!("scanner-models-group-older")),
        ];
        div()
            .v_flex()
            .gap_3()
            .children(groups.map(|(protocol, title)| {
                let rows: Vec<AnyElement> = Model::ALL
                    .into_iter()
                    .filter(|m| m.protocol() == protocol)
                    .map(|m| self.scanner_model_row(m, chosen, cx))
                    .collect();
                div()
                    .v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(title),
                    )
                    .child(div().grid().grid_cols(2).gap_1p5().children(rows))
            }))
    }

    /// The warning for the chosen scanners that nobody has scanned with yet.
    pub(super) fn unproven_note(
        &self,
        chosen: &[Model],
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let models = unproven(chosen);
        (!models.is_empty()).then(|| {
            let text = t!(
                "scanner-models-warning",
                count = models.len(),
                names = model_list(&models)
            );
            let line = status_line(Status::Warn, text, cx);
            tid(
                "scanner-models-warning",
                line.p_3().rounded(px(8.)).bg(palette(cx).raised),
            )
        })
    }

    fn scanner_model_row(
        &self,
        model: Model,
        chosen: &[Model],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let id = SharedString::from(format!("scanner-model-{}", model.key()));
        let on = chosen.contains(&model);
        let (note, caution) = support_note(model.support());
        let found = self.is_plugged_in(model);
        // One that was chosen before can still go out.
        let can_choose = on || model.is_supported();
        let next = toggled(chosen, model);
        let on_card = next.clone();
        tid(
            id.clone(),
            div()
                .id(id.clone())
                .v_flex()
                .map(|d| match can_choose {
                    true => (d.cursor_pointer().hover(|d| d.bg(p.hover))).on_click(
                        cx.listener(move |this, _, _, cx| this.choose_scanners(&on_card, cx)),
                    ),
                    false => d.opacity(0.55),
                })
                .px_2p5()
                .py_1p5()
                .rounded(px(8.))
                .border_1()
                .border_color(if on { p.accent } else { p.border })
                .bg(p.raised)
                .child(
                    // The box takes the keyboard; a click anywhere on the row does the same.
                    checkbox((id, 0))
                        .label(model.name())
                        .checked(on)
                        .disabled(!can_choose)
                        .on_click(cx.listener(move |this, _: &bool, _, cx| {
                            cx.stop_propagation();
                            this.choose_scanners(&next, cx)
                        })),
                )
                .child(
                    div()
                        .pl(px(24.))
                        .h_flex()
                        .flex_wrap()
                        .gap_x_2()
                        .text_role(TextRole::Caption, cx)
                        .text_color(p.muted)
                        .when(caution && on, |d| d.text_color(p.warn))
                        .child(note)
                        .when(found, |d| {
                            d.child(tid(
                                format!("scanner-found-{}", model.key()),
                                div().text_color(p.fg).child(t!("scanner-models-found")),
                            ))
                        }),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AppSettings, Frame, Model, current, first_frame, frame_in, frames, simulators,
        standard_frames, toggled,
    };

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn no_answer_means_the_848() {
        let mut s = AppSettings::default();
        assert!(s.named_scanners().is_empty());
        assert_eq!(s.scanner_models(), [Model::F848]);
        s.scanners = keys(&["x5", "from-a-newer-version", "photo", "x5"]);
        assert_eq!(s.scanner_models(), [Model::X5, Model::Photo]);
    }

    #[test]
    fn a_scanner_in_use_joins_the_chosen_ones_once() {
        // The person did not answer the question: only the scanner in use is theirs.
        let mut s = AppSettings::default();
        assert!(s.add_scanner(Model::Photo));
        assert!(!s.add_scanner(Model::Photo));
        assert_eq!(s.scanners, ["photo"]);
        assert!(s.add_scanner(Model::F848));
        assert_eq!(s.scanners, ["photo", "848"]);
    }

    #[test]
    fn one_scanner_always_stays_chosen() {
        let one = toggled(&[], Model::Photo);
        assert_eq!(one, [Model::Photo]);
        assert_eq!(toggled(&one, Model::Photo), one);
        let two = toggled(&one, Model::X1);
        assert_eq!(two, [Model::Photo, Model::X1]);
        assert_eq!(toggled(&two, Model::Photo), [Model::X1]);
    }

    #[test]
    fn a_scanner_that_cannot_scan_yet_goes_out_only() {
        let planned = (Model::ALL.into_iter()).find(|m| !m.is_supported());
        let planned = planned.expect("a planned model");
        assert_eq!(toggled(&[Model::F848], planned), [Model::F848]);
        assert_eq!(toggled(&[Model::F848, planned], planned), [Model::F848]);
        // The warning is for the others: these cannot be chosen.
        assert_eq!(super::unproven(&[Model::F848, planned]), []);
        assert_eq!(super::unproven(&[Model::F848, Model::X5]), [Model::X5]);
    }

    #[test]
    fn the_connected_scanner_decides_the_model() {
        let chosen = [Model::F848, Model::Photo];
        for m in Model::ALL {
            let name = format!("Imacon {}", m.product());
            assert_eq!(current(Some((&name, None)), &chosen), m);
        }
        assert_eq!(current(Some(("Unknown", None)), &chosen), Model::F848);
        // Names that stand for another model (issue 906): the driver knows better.
        for (name, m) in [
            ("Imacon FlexTight Prg", Model::Progression),
            ("Imacon FlexTight II", Model::Precision),
        ] {
            assert_ne!(Model::from_name(name), Some(m));
            assert_eq!(current(Some((name, Some(m))), &chosen), m);
            assert_eq!(super::scanner_name(name.into(), Some(m)), m.name());
            assert_eq!(super::scanner_name(name.into(), None), name);
        }
        assert_eq!(current(None, &chosen), Model::F848);
        assert_eq!(current(None, &[]), Model::F848);
        // The first one with known frames, whichever models have them.
        for m in Model::ALL {
            let known = !frames::for_model(m).is_empty();
            let want = if known { m } else { Model::F848 };
            assert_eq!(current(None, &[m, Model::F848]), want);
        }
    }

    #[test]
    fn a_frame_follows_the_model() {
        let all = frames::for_model(Model::F848);
        let mut other = all[1..4].to_vec();
        other[1].width_mode1 = 5.0;
        let first = other[0];
        assert_eq!(frame_in(&other, first, all[2]).width_mode1, 5.0);
        assert_eq!(frame_in(&other, first, all[0]), first);
        assert_eq!(first_frame(Model::F848).name, "60x60");
        let custom = Frame { id: -77, ..all[0] };
        assert_eq!(frame_in(&other, first, custom), custom);
        for m in Model::ALL {
            assert!(!standard_frames(m).is_empty());
        }
    }

    #[test]
    fn only_simulators_with_a_driver_are_offered() {
        let chosen = [Model::Photo, Model::X1, Model::F848];
        let not_x1 = |m| m != Model::X1;
        assert_eq!(simulators(&chosen, not_x1), [Model::Photo, Model::F848]);
        assert_eq!(simulators(&chosen, |_| false), [Model::F848]);
    }
}
