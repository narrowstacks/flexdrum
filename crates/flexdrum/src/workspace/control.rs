//! Does what programs ask over the control connection (`crate::control`), by the same rules as
//! the menus and the sliders, and tells those that watch what changed.

use std::sync::Arc;
use std::time::Duration;

use async_channel::Sender;
use flexdrum_imaging::knobs::{KNOBS, Knob, KnobId, Section, knob};
use flexdrum_imaging::workflow::EngineKind;
use gpui_kit::*;

use super::tools::Tool;
use super::{Workspace, find, main_window, shortcuts};
use crate::control::{
    self, Call, Catalog, Message, Named, PROTOCOL, Refusal, Request, ScanNow, SliderNow, State,
};
use crate::t;

/// How often a change goes out at most: as often as a Stream Deck may redraw a key.
const TICK: Duration = Duration::from_millis(100);

/// Sliders that do the same job on the two engines. A program sees the first, and it moves the one
/// that the picture has.
const TWINS: [(KnobId, KnobId); 5] = [
    (KnobId::Contrast, KnobId::PrintContrast),
    (KnobId::Saturation, KnobId::PrintSaturation),
    (KnobId::UsmAmount, KnobId::ModernAmount),
    (KnobId::UsmRadius, KnobId::ModernRadius),
    (KnobId::UsmThreshold, KnobId::ModernGrain),
];

/// The programs that watch, and what they were told last.
#[derive(Default)]
struct Watching {
    to: Vec<Sender<Arc<str>>>,
    /// The app changed since the last look.
    dirty: bool,
    /// The workspace that `dirty` follows; another one after the window was closed and opened.
    follows: Option<(EntityId, [Subscription; 2])>,
    catalog: Option<Arc<str>>,
    state: Option<Arc<str>>,
    ticking: bool,
}

impl Global for Watching {}

impl Watching {
    /// One that does not read its lines is dropped.
    fn send(&mut self, lines: &[Arc<str>]) {
        for line in lines {
            self.to.retain(|to| to.try_send(line.clone()).is_ok());
        }
    }
}

/// Starts the control connection. The app works without it, so a failure only goes in the log.
pub fn serve_control(config_root: std::path::PathBuf, cx: &mut App) {
    let (tx, rx) = async_channel::unbounded();
    let listening = cx
        .background_executor()
        .spawn(async move { control::serve(&config_root, tx) });
    cx.spawn(async move |cx| {
        if let Err(e) = listening.await {
            log::warn!("control: not listening: {e}");
        }
        while let Ok(call) = rx.recv().await {
            cx.update(|cx| match call {
                Call::Do(request, reply) => {
                    // Fails only when the program is gone.
                    let _ = reply.try_send(perform(&request, cx));
                }
                Call::Watch(to) => watch(to, cx),
            });
        }
    })
    .detach();
}

/// Does one request in the main window.
pub fn perform(request: &Request, cx: &mut App) -> Result<(), Refusal> {
    let (Some(ws), Some(window)) = (main_window::workspace(cx), main_window::window(cx)) else {
        return Err(Refusal::NoWindow);
    };
    window
        .update(cx, |_, window, cx| {
            ws.update(cx, |w, cx| w.perform(request, window, cx))
        })
        .unwrap_or(Err(Refusal::NoWindow))
}

fn watch(to: Sender<Arc<str>>, cx: &mut App) {
    // Those that watch already get what changed since the last tick.
    let changed = look(cx);
    let watching = cx.default_global::<Watching>();
    watching.send(&changed);
    for line in [&watching.catalog, &watching.state].into_iter().flatten() {
        let _ = to.try_send(line.clone());
    }
    watching.to.push(to);
    if std::mem::replace(&mut watching.ticking, true) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(TICK).await;
            let go_on = cx.update(|cx| {
                let watching = cx.default_global::<Watching>();
                watching.to.retain(|to| !to.is_closed());
                if watching.to.is_empty() {
                    // Nobody watches: follow nothing, so the app does no work for it.
                    *watching = Watching::default();
                    return false;
                }
                let changed = look(cx);
                cx.default_global::<Watching>().send(&changed);
                true
            });
            if !go_on {
                return;
            }
        }
    })
    .detach();
}

/// The lines for what changed since the last look.
fn look(cx: &mut App) -> Vec<Arc<str>> {
    let ws = main_window::workspace(cx);
    let id = ws.as_ref().map(|w| w.entity_id());
    let watching = cx.default_global::<Watching>();
    let same = watching.follows.as_ref().map(|f| f.0) == id;
    if same && !watching.dirty && watching.state.is_some() {
        return Vec::new();
    }
    watching.dirty = false;
    if !same {
        let follows = ws.as_ref().map(|ws| {
            let progress = ws.read(cx).progress.clone();
            let changed = |cx: &mut App| cx.default_global::<Watching>().dirty = true;
            (
                ws.entity_id(),
                [
                    cx.observe(ws, move |_, cx| changed(cx)),
                    cx.observe(&progress, move |_, cx| changed(cx)),
                ],
            )
        });
        cx.default_global::<Watching>().follows = follows;
    }
    // With no window the catalog stays as it was.
    let (catalog, state) = match &ws {
        Some(ws) => {
            let (c, s) = ws.read(cx).control_view(cx);
            (Some(Message::Catalog(&c).line()), s)
        }
        None => (None, State::default()),
    };
    let state = Message::State(&state).line();
    let watching = cx.default_global::<Watching>();
    let mut out = Vec::new();
    if catalog.is_some() && catalog != watching.catalog {
        out.extend(catalog.clone());
        watching.catalog = catalog;
    }
    if watching.state.as_ref() != Some(&state) {
        out.push(state.clone());
        watching.state = Some(state);
    }
    out
}

/// The slider with this id and its twin. Sliders for one color of Selective color are left out:
/// there are 36.
fn sliders(id: &str) -> Option<[KnobId; 2]> {
    let k = offered().find(|k| k.test_id == id)?;
    let twin = TWINS.iter().find(|t| t.0 == k.id).map_or(k.id, |t| t.1);
    Some([k.id, twin])
}

fn offered() -> impl Iterator<Item = &'static Knob> {
    KNOBS.iter().filter(|k| {
        !matches!(k.id, KnobId::ColorCorr(_)) && !TWINS.iter().any(|(_, second)| *second == k.id)
    })
}

fn named(k: &Knob) -> Named {
    let channel = find::levels_tab(k)
        .and_then(|tab| ["", "R", "G", "B"].get(tab))
        .filter(|c| !c.is_empty());
    Named {
        id: k.test_id.to_string(),
        name: match channel {
            Some(c) => format!("{} {c}", k.label),
            None => k.label.to_string(),
        },
        group: match k.section {
            Section::OutputLevels => t!("section-output-levels"),
            _ => Tool::of_knob(k, EngineKind::Classic).title(),
        },
    }
}

impl Workspace {
    fn perform(
        &mut self,
        request: &Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Refusal> {
        match request {
            Request::Command { name } => {
                let mut found = None;
                self.each_command(|_, _, action, state| {
                    if action_id(action) == name && found.is_none() {
                        found = Some((action.boxed_clone(), state.disabled));
                    }
                });
                match found {
                    Some((action, false)) => window.dispatch_action(action, cx),
                    Some((_, true)) => return Err(Refusal::NotNow),
                    None => return Err(Refusal::Unknown),
                }
            }
            Request::Step { slider, steps } => {
                let id = self.slider_now(slider)?;
                self.step_knob(id, *steps, window, cx);
            }
            Request::Reset { slider } => {
                let id = self.slider_now(slider)?;
                self.end_nudge(cx);
                self.reset_knob(id, window, cx);
            }
            Request::Setup { id } => {
                if !self.all_setups().any(|s| s.id == *id) {
                    return Err(Refusal::Unknown);
                }
                if !self.edits_now() {
                    return Err(Refusal::NotNow);
                }
                self.end_nudge(cx);
                self.apply_setup(id, cx);
                cx.notify();
            }
            // The connection answers it.
            Request::Watch => return Err(Refusal::BadRequest),
        }
        Ok(())
    }

    /// A picture shows: not the Library, a sheet or the holder editor.
    fn edits_now(&self) -> bool {
        self.selected.is_some()
            && self.mode().shows_viewer()
            && self.sheet.is_none()
            && self.editor.is_none()
    }

    /// The slider of the selected picture that `id` moves now.
    fn slider_now(&self, id: &str) -> Result<KnobId, Refusal> {
        let ids = sliders(id).ok_or(Refusal::Unknown)?;
        let i = self
            .selected
            .filter(|_| self.edits_now())
            .ok_or(Refusal::NotNow)?;
        let setting = self.docs[i].setting();
        ids.into_iter()
            .find(|id| knob(*id).shows(&setting))
            .ok_or(Refusal::NotNow)
    }

    /// What a program can ask for, and what shows now.
    fn control_view(&self, cx: &App) -> (Catalog, State) {
        let mut commands: Vec<Named> = Vec::new();
        let mut state = State {
            window: true,
            ..State::default()
        };
        self.each_command(|menu, _, action, now| {
            let id = action_id(action);
            if !shortcuts::is_action(id) || commands.iter().any(|c| c.id == id) {
                return;
            }
            if now.disabled {
                state.off.push(id.to_string());
            }
            if now.checked {
                state.on.push(id.to_string());
            }
            commands.push(Named {
                id: id.to_string(),
                name: shortcuts::label(id).to_string(),
                group: menu.to_string(),
            });
        });
        if let Some(i) = self.selected.filter(|_| self.edits_now()) {
            let setting = self.docs[i].setting();
            for first in offered() {
                let Some(ids) = sliders(first.test_id) else {
                    continue;
                };
                let shown = ids.into_iter().map(knob).find(|k| k.shows(&setting));
                let Some((k, v)) = shown.and_then(|k| Some((k, k.get(&setting)?))) else {
                    continue;
                };
                let now = SliderNow {
                    value: k.format.show(v),
                    at: ((v - k.min) / (k.max - k.min)).clamp(0.0, 1.0),
                };
                state.sliders.insert(first.test_id.to_string(), now);
            }
        }
        let batch = self.batch_progress(cx);
        state.scan = ScanNow {
            busy: self.busy,
            percent: batch.as_ref().map(|b| (b.fraction * 100.0) as u8),
            caption: batch.map(|b| b.caption()).unwrap_or_default(),
        };
        let setups = self.all_setups().map(|s| Named {
            id: s.id.clone(),
            name: s.name.clone(),
            group: s.folder.clone(),
        });
        let catalog = Catalog {
            protocol: PROTOCOL,
            commands,
            sliders: offered().map(named).collect(),
            setups: setups.collect(),
        };
        (catalog, state)
    }
}

fn action_id(action: &dyn Action) -> &str {
    action.name().trim_start_matches("flexdrum::")
}

#[cfg(test)]
mod tests {
    // By name: a glob also brings GPUI's `test` macro.
    use super::{KnobId, Named, named, offered, sliders};

    #[test]
    fn slider_ids_and_names_are_unique() {
        let all: Vec<Named> = offered().map(named).collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[..i] {
                assert_ne!(a.id, b.id);
                assert_ne!((&a.name, &a.group), (&b.name, &b.group));
            }
        }
    }

    #[test]
    fn a_twin_goes_by_the_first_name() {
        assert_eq!(
            sliders("con"),
            Some([KnobId::Contrast, KnobId::PrintContrast])
        );
        assert_eq!(sliders("pcon"), None);
        assert_eq!(sliders("exp"), Some([KnobId::Exposure; 2]));
    }
}
