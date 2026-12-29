//! Finds the Flextights plugged in to this computer and selects them among the scanners the
//! person plans to use. The app looks once at its start; while a page shows the list of scanners
//! (the welcome guide's question, Settings > Connect) it keeps looking, so one that is turned on
//! there appears by itself. Looking sends only INQUIRY, which needs no firmware. Connecting
//! stays the person's choice.

use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use flextight::discovery::{Candidate, Discovery, ScsiSource};
use flextight::firmware::Kit;
use flextight::model::{Model, Protocol};
use flextight::sim::SimConfig;
use flextight::transport::Rescan;
use gpui_kit::*;

use super::prefs::{AppSettings, SettingsPane};
use super::{Sheet, Workspace};
use crate::session::{Command, Source};
use crate::t;

/// How often to look while a page shows the list of scanners.
const LOOK_EVERY: Duration = Duration::from_secs(3);

/// Every how many of those looks also search the SCSI bus, which takes some seconds.
const RESCAN_EVERY: usize = 5;

#[derive(Default)]
pub(super) struct ScannerSearch {
    /// Looking again and again, for a page that shows the list.
    running: bool,
    /// A scanner on this computer connects: nothing else may talk to it, because an older one
    /// takes its firmware now.
    pub(super) connecting: bool,
    /// The scanner in use, or the last one, is on a scanner host.
    pub(super) remote: bool,
    /// Held while a search has scanners open. Opening one is exclusive on macOS and Windows, so
    /// searches wait for each other, and a connection waits for the search.
    gate: Arc<Mutex<()>>,
    /// What the last search could not open.
    errors: Vec<String>,
    /// Test hook: the scanners that are plugged in, in place of what the system finds.
    plugged_in: Option<Vec<Candidate>>,
}

/// An older scanner that waits for its firmware tells only its family, not its model, and its
/// name is that of the boot loader.
fn is_guess(c: &Candidate) -> bool {
    c.model.protocol() == Protocol::One && Model::from_name(&c.name).is_none()
}

fn same_family(a: Model, b: Model) -> bool {
    Kit::of(a) == Kit::of(b)
}

/// Whether two searches found the same scanners.
fn same_devices(a: &[Candidate], b: &[Candidate]) -> bool {
    let key = |c: &Candidate| (c.id.clone(), c.name.clone(), c.model);
    a.iter().map(key).eq(b.iter().map(key))
}

impl AppSettings {
    /// Notes that `model` was plugged in; whether that is new.
    fn note_found(&mut self, model: Model) -> bool {
        let new = !self.scanners_found.iter().any(|k| k == model.key());
        if new {
            self.scanners_found.push(model.key().into());
        }
        new
    }

    /// Selects `model`, unless it is a guess and one of its family is selected.
    fn select_plugged_in(&mut self, model: Model, guess: bool) -> bool {
        let known = guess && (self.named_scanners().iter()).any(|m| same_family(*m, model));
        let added = !known && self.add_scanner(model);
        if added && guess {
            self.scanners_guessed.push(model.key().into());
        }
        added
    }

    /// The connected scanner is a `model`: it joins the others. On this computer (`local`) it
    /// takes the place of the guess for its family.
    fn select_connected(&mut self, model: Model, local: bool) -> bool {
        let mut models = self.named_scanners();
        let guess = |m: &Model| {
            local && same_family(*m, model) && self.scanners_guessed.iter().any(|k| k == m.key())
        };
        let Some(i) = models.iter().position(guess) else {
            return self.add_scanner(model);
        };
        let guessed = models[i];
        self.scanners_guessed.retain(|k| k != guessed.key());
        if guessed != model && models.contains(&model) {
            models.remove(i);
        } else {
            models[i] = model;
        }
        self.set_scanner_models(&models);
        true
    }
}

impl Workspace {
    pub(super) fn set_devices(&mut self, found: Discovery, cx: &mut Context<Self>) {
        for e in &found.errors {
            log::warn!("finding scanners: {e}");
        }
        if self.connected.is_none() {
            self.status = match (found.candidates.len(), found.errors.first()) {
                (0, None) => match found.rescan {
                    Some(Rescan::NotAllowed) => t!("scanner-none-late"),
                    Some(Rescan::NoAccess) => t!("scanner-none-access"),
                    _ => t!("scanner-none"),
                },
                (0, Some(e)) => t!("scanner-none-error", error = e.to_string()),
                (n, _) => t!("scanner-found", count = n),
            };
        }
        self.search.errors = found.errors.iter().map(|e| e.to_string()).collect();
        self.devices = found.candidates;
        self.select_found(cx);
        self.setup_found();
        cx.notify();
    }

    pub(super) fn find_scanners(&mut self, cx: &mut Context<Self>) {
        if self.search.connecting {
            self.setup_found();
            return;
        }
        self.status = t!("scanner-looking");
        self.discover_devices(true, cx);
        cx.notify();
    }

    /// Looks for scanners once ([`Self::look`]).
    pub(super) fn discover_devices(&self, rescan: bool, cx: &mut Context<Self>) {
        let look = self.look(rescan, cx);
        cx.spawn(async move |this, cx| {
            let found = look.await;
            let _ = this.update(cx, |w, cx| w.set_devices(found, cx));
        })
        .detach();
    }

    /// One search in the background: probing SCSI targets can take a moment. With `rescan` it also
    /// finds a SCSI scanner that was turned on after the computer.
    fn look(&self, rescan: bool, cx: &App) -> Task<Discovery> {
        if let Some(candidates) = self.search.plugged_in.clone() {
            return Task::ready(Discovery {
                candidates,
                ..Discovery::default()
            });
        }
        let gate = self.search.gate.clone();
        cx.background_executor().spawn(async move {
            let _open = gate.lock().unwrap_or_else(|e| e.into_inner());
            match rescan {
                true => flextight::discover_rescanning(),
                false => flextight::discover(&[&ScsiSource]),
            }
        })
    }

    /// Connects `scanner` once no search has it open.
    pub(super) fn connect_when_free(&mut self, scanner: Candidate, cx: &mut Context<Self>) {
        // No search starts from here on.
        self.search.connecting = true;
        let connect = Command::Connect(Source::Device(scanner));
        let gate = self.search.gate.clone();
        if !matches!(gate.try_lock(), Err(TryLockError::WouldBlock)) {
            self.session.send(connect);
            return;
        }
        let free = cx
            .background_executor()
            .spawn(async move { drop(gate.lock()) });
        cx.spawn(async move |this, cx| {
            free.await;
            let _ = this.update(cx, |w, _| w.session.send(connect));
        })
        .detach();
    }

    /// Keeps looking while the page that calls this shows. Drawing the page calls it, so every
    /// way to the page starts the search.
    pub(super) fn search_while_listed(&mut self, cx: &mut Context<Self>) {
        if self.search.running || !self.lists_scanners() {
            return;
        }
        self.search.running = true;
        cx.spawn(async move |this, cx| {
            for n in 0.. {
                let rescan = n % RESCAN_EVERY == 0;
                let look = this.update(cx, |w, cx| w.may_look().then(|| w.look(rescan, cx)));
                let Ok(look) = look else {
                    return;
                };
                if let Some(look) = look {
                    let found = look.await;
                    let _ = this.update(cx, |w, cx| {
                        // The same scanners as before change nothing, the status line included.
                        if w.may_look() && w.is_news(&found) {
                            w.set_devices(found, cx);
                        }
                    });
                }
                cx.background_executor().timer(LOOK_EVERY).await;
                let listed = this.update(cx, |w, _| {
                    w.search.running = w.lists_scanners();
                    w.search.running
                });
                if !listed.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// A page shows the list of scanners for this computer.
    fn lists_scanners(&self) -> bool {
        let settings = self.sheet == Some(Sheet::Preferences)
            && self.settings.settings_pane == SettingsPane::Connect;
        settings || self.setup_lists_scanners()
    }

    /// `found` differs from the last search.
    fn is_news(&self, found: &Discovery) -> bool {
        let errors = found.errors.iter().map(|e| e.to_string());
        !same_devices(&self.devices, &found.candidates) || !errors.eq(self.search.errors.clone())
    }

    /// Nothing else talks to a scanner on this computer, and none was lost: the session looks
    /// for that one itself, and one that stopped answering must be left alone.
    fn may_look(&self) -> bool {
        let free = self.connected.is_none() || self.simulated;
        !self.search.connecting && (self.search.remote || (free && self.lost.is_none()))
    }

    /// `model` is plugged in to this computer. A scanner that tells only its family counts as
    /// the selected ones of that family.
    pub(super) fn is_plugged_in(&self, model: Model) -> bool {
        self.devices.iter().any(|d| {
            if is_guess(d) {
                same_family(d.model, model) && self.settings.named_scanners().contains(&model)
            } else {
                d.model == model
            }
        })
    }

    /// Selects the scanners that are plugged in, each only once: the person can take one out.
    fn select_found(&mut self, cx: &mut Context<Self>) {
        let (mut noted, mut selected) = (false, false);
        for d in &self.devices {
            if self.settings.note_found(d.model) {
                noted = true;
                selected |= self.settings.select_plugged_in(d.model, is_guess(d));
            }
        }
        if selected {
            self.follow_model();
        }
        if noted {
            self.save_settings(cx);
        }
    }

    /// The person connects `scanner`: it is theirs from here on.
    pub(super) fn select_connecting(&mut self, scanner: &Candidate, cx: &mut Context<Self>) {
        if (self.settings).select_plugged_in(scanner.model, is_guess(scanner)) {
            self.save_settings(cx);
        }
    }

    /// A real scanner is connected: it belongs to the chosen ones.
    pub(super) fn use_scanner(&mut self, model: Model, cx: &mut Context<Self>) {
        let noted = self.settings.note_found(model);
        if self.settings.select_connected(model, !self.search.remote) || noted {
            self.save_settings(cx);
        }
    }

    /// Test hook: as if the system found `scanners` and no others. The flag is for one that
    /// waits for its firmware, so it tells only its family.
    pub fn plug_in_scanners(&mut self, scanners: &[(Model, bool)], cx: &mut Context<Self>) {
        let found = scanners.iter().map(|&(model, loader)| {
            let (told, product) = match (loader, Kit::of(model)) {
                (true, Kit::Precision) => (Model::Precision, "SCSI Loader"),
                (true, Kit::Progression) => (Model::Progression, "SCSI Loader (A3)"),
                (true, _) => (model, "SCSI Loader"),
                (false, _) => (model, model.product()),
            };
            let config = SimConfig {
                model,
                ..SimConfig::default()
            };
            Candidate::new(
                told,
                format!("Imacon {product}"),
                format!("test-{}", model.key()),
                false,
                move || flextight::scanner::Scanner::open(config.device()?),
            )
        });
        self.search.plugged_in = Some(found.collect());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{AppSettings, Candidate, Model, is_guess};

    fn found(s: &mut AppSettings, model: Model, guess: bool) -> bool {
        s.note_found(model) && s.select_plugged_in(model, guess)
    }

    #[test]
    fn a_plugged_in_scanner_is_selected_once() {
        let mut s = AppSettings::default();
        assert!(found(&mut s, Model::X5, false));
        assert!(found(&mut s, Model::Photo, false));
        assert_eq!(s.scanners, ["x5", "photo"]);
        // The person takes the X5 out: the next search leaves it out.
        s.set_scanner_models(&[Model::Photo]);
        assert!(!found(&mut s, Model::X5, false));
        assert_eq!(s.scanners, ["photo"]);
        // Connecting it is their choice.
        assert!(s.select_connected(Model::X5, true));
        assert_eq!(s.scanners, ["photo", "x5"]);
    }

    #[test]
    fn one_the_person_chose_and_took_out_stays_out() {
        let mut s = AppSettings::default();
        s.set_scanner_models(&[Model::F848, Model::X1]);
        assert!(!found(&mut s, Model::F848, false));
        s.set_scanner_models(&[Model::X1]);
        assert!(!found(&mut s, Model::F848, false));
        assert_eq!(s.scanners, ["x1"]);
    }

    #[test]
    fn the_connection_corrects_a_guess() {
        let mut s = AppSettings::default();
        assert!(found(&mut s, Model::Precision, true));
        // Neither another family nor a scanner host's scanner replaces it.
        assert!(s.select_connected(Model::F848, true));
        assert!(!s.clone().select_connected(Model::Precision, false));
        assert_eq!(s.scanners, ["precision", "848"]);
        s.set_scanner_models(&[Model::Precision]);
        assert!(s.select_connected(Model::Precision3, true));
        assert_eq!(s.scanners, ["precision3"]);
        // The next cold start tells only the family again.
        assert!(!s.select_plugged_in(Model::Precision, true));
        assert_eq!(s.scanners, ["precision3"]);
        // What the person selected is no guess.
        assert!(s.select_connected(Model::Precision2, true));
        assert_eq!(s.scanners, ["precision3", "precision2"]);
    }

    #[test]
    fn only_a_boot_loader_is_a_guess() {
        let named = |name: &str, model| {
            Candidate::new(model, name, "id", false, || {
                Err(flextight::Error::Protocol("not opened".into()))
            })
        };
        assert!(is_guess(&named("Imacon SCSI Loader", Model::Precision)));
        assert!(!is_guess(&named("Imacon Flextight 346", Model::F343)));
        for m in Model::ALL {
            assert!(!is_guess(&named(&format!("Imacon {}", m.product()), m)));
        }
    }
}
