//! A scanner on another machine (#206): the saved scanner hosts in Settings > Connect, each
//! with a name, a location, an address and a secret (#549), and connecting to one. The host is `flexctl serve` next to the scanner. Hosts on the local
//! network are found from the start (mDNS) and listed in the toolbar and in Settings, and
//! pairing by the code a host shows fills in its secret (#286). The pairing sheet
//! ([`Workspace::pairing_body`]) stands alone, so other flows (first-run setup) can show it.

use std::time::Duration;

use flexdrum_session::remote::discovery::{Browser, FoundHost, Seen};
use flexdrum_session::remote::pairing::{self, CODE_DIGITS, Paired, PairingCode};
use flexdrum_session::remote::wake::{Mac, WAKE_TIME};
use flexdrum_session::remote::wire::LinkError;
use flexdrum_session::remote::{MIN_SECRET, RemoteHost, Secret};
use flextight::model::Model;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::status::outcome;
use crate::icons::IconName;
use crate::session::{Command, Source};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::status::{Status, status_caption};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button, switch};
use crate::workspace::help_panel::help_area;
use crate::workspace::saved_scanners::same_host;
use crate::workspace::testid::tid;
use crate::workspace::{SavedScanner, Sheet, Workspace};

/// How often the window looks for changes in the hosts found.
const FOUND_POLL: Duration = Duration::from_secs(1);

/// The fields of the saved scanner open in Settings, the pairing code field, and the hosts
/// found on the network.
pub(in crate::workspace) struct NetworkInputs {
    name: Entity<InputState>,
    location: Entity<InputState>,
    address: Entity<InputState>,
    secret: Entity<InputState>,
    code: Entity<InputState>,
    /// The saved scanner the fields edit (0 for none).
    editing: u32,
    browser: Browser,
    /// The browser's change count last drawn.
    drawn: u64,
    /// A pairing is under way.
    pairing: bool,
    /// The host the pairing sheet pairs with.
    pair_with: Option<FoundHost>,
    /// Why the last pairing from the sheet failed.
    pair_error: Option<String>,
    /// Why the last save of the secret to the credential store failed (None when it worked).
    secret_note: Option<String>,
    /// The host just paired connects now and its secret is not saved: the connected status,
    /// which replaces the pairing's, says so too.
    say_unsaved: bool,
    _watch: Task<()>,
}

/// The browser the app uses: real mDNS, or nothing but injected hosts in UI-test builds (no
/// multicast, no firewall prompt).
fn browser() -> Browser {
    #[cfg(feature = "ui-test")]
    {
        Browser::idle()
    }
    #[cfg(not(feature = "ui-test"))]
    {
        Browser::start().unwrap_or_else(|e| {
            log::warn!("cannot look for scanner hosts on the network: {e}");
            Browser::idle()
        })
    }
}

/// The scanner that a found host has: what it announces, else what its saved scanner had last.
pub(in crate::workspace) fn found_model(
    h: &FoundHost,
    s: &super::prefs::NetworkSettings,
) -> Option<String> {
    match h.model {
        Some(m) if h.simulated => Some(t!("prefs-scanner-model-simulated", model = m.name())),
        Some(m) => Some(m.name().to_string()),
        None => saved_for(h, s).and_then(saved_model),
    }
}

/// The scanner that `e` had at the last connection.
fn saved_model(e: &SavedScanner) -> Option<String> {
    Model::from_key(&e.model).map(|m| m.name().to_string())
}

/// The parts that are known, as one line: "Flextight 848 · 192.168.1.20".
fn in_one_line(parts: &[&str]) -> String {
    let known = parts.iter().map(|s| s.trim()).filter(|s| !s.is_empty());
    known.collect::<Vec<_>>().join(" · ")
}

/// How a found host is listed.
pub(in crate::workspace) fn found_label(h: &FoundHost) -> String {
    use flexdrum_session::remote::compat::Update;
    let state = if let Some(update) = h.update() {
        match update {
            Update::Host => "host-old",
            Update::App => "app-old",
        }
    } else if !h.compatible() {
        "other-version"
    } else if h.pairing {
        "pairing"
    } else {
        "ready"
    };
    t!(
        "network-found",
        name = h.name.as_str(),
        address = h.address.to_string(),
        state = state
    )
}

/// What a found host's toolbar button does when clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum HostAction {
    /// Its address and a usable secret are in the settings: connect.
    Connect,
    /// It works with this app but has no secret here: pair first.
    Pair,
    /// It speaks another protocol version: one end needs an update.
    Update,
}

/// The saved scanner for a found host, if one is saved.
pub(in crate::workspace) fn saved_for<'a>(
    h: &FoundHost,
    s: &'a super::prefs::NetworkSettings,
) -> Option<&'a SavedScanner> {
    s.find_for(&h.address, &h.name).and_then(|id| s.get(id))
}

/// What clicking a found host does, given the saved scanners and their secrets.
pub(in crate::workspace) fn host_action(
    h: &FoundHost,
    s: &super::prefs::NetworkSettings,
) -> HostAction {
    if h.update().is_some() || (h.version.is_some() && !h.compatible()) {
        HostAction::Update
    } else if saved_for(h, s).is_some_and(|e| Secret::parse(&e.secret).is_some()) {
        HostAction::Connect
    } else {
        HostAction::Pair
    }
}

/// A saved scanner's tooltip: where it is, and its address.
fn saved_tooltip(e: &SavedScanner) -> String {
    let location = e.location.trim();
    if location.is_empty() {
        t!("toolbar-host-tooltip", address = e.address.as_str())
    } else {
        t!(
            "toolbar-host-location-tooltip",
            location = location,
            address = e.address.as_str()
        )
    }
}

/// The status line after a pairing.
fn paired_status(address: &str, r: &Result<Paired, LinkError>) -> String {
    match r {
        Ok(p) => t!(
            "network-paired",
            host = p.host.to_string(),
            address = address
        ),
        Err(e) => t!(
            "network-pair-failed",
            address = address,
            error = e.to_string()
        ),
    }
}

/// The scanner used last, or why it cannot be used. None when it has no address.
pub(in crate::workspace) fn remote_host(
    s: &super::prefs::NetworkSettings,
) -> Option<Result<RemoteHost, String>> {
    let e = s.current_scanner()?;
    let address = e.address.trim();
    if address.is_empty() {
        return None;
    }
    Some(
        Secret::parse(&e.secret)
            .map(|secret| RemoteHost {
                address: address.to_string(),
                secret,
                wake: e.wake.then(|| Mac::parse(&e.mac)).flatten(),
            })
            .ok_or_else(|| t!("network-secret-needed", min = MIN_SECRET)),
    )
}

impl Workspace {
    /// Creates the network fields the first time Settings opens.
    pub(in crate::workspace) fn ensure_network_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.network_inputs.is_some() {
            return;
        }
        let editing = self
            .settings
            .network
            .current_scanner()
            .or(self.settings.network.scanners.first())
            .cloned()
            .unwrap_or_default();
        let make =
            |v: String, ph: &str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
                let ph = ph.to_string();
                cx.new(|cx| {
                    let mut st = InputState::new(window, cx).placeholder(ph);
                    st.set_value(v, window, cx);
                    if masked {
                        st.set_masked(true, window, cx);
                    }
                    st
                })
            };
        let name = make(
            editing.name.clone(),
            &t!("network-name-placeholder"),
            false,
            window,
            cx,
        );
        let location = make(
            editing.location.clone(),
            &t!("network-location-placeholder"),
            false,
            window,
            cx,
        );
        let address = make(
            editing.address.clone(),
            &t!("network-address-placeholder"),
            false,
            window,
            cx,
        );
        let secret = make(
            editing.secret.clone(),
            "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX",
            true,
            window,
            cx,
        );
        let code = make(String::new(), "1234 5678", false, window, cx);
        // Each text field writes to the saved scanner open in Settings.
        fn edits(
            field: fn(&mut SavedScanner) -> &mut String,
        ) -> impl Fn(
            &mut Workspace,
            &Entity<InputState>,
            &InputEvent,
            &mut Window,
            &mut Context<Workspace>,
        ) {
            move |this, i, ev, _, cx| {
                if let InputEvent::Change = ev {
                    let v = i.read(cx).value().trim().to_string();
                    let id = this.network_editing();
                    if let Some(e) = this.settings.network.get_mut(id)
                        && *field(e) != v
                    {
                        let address = e.address.clone();
                        *field(e) = v;
                        if e.address != address {
                            e.forget_host();
                        }
                        this.save_settings(cx);
                        cx.notify();
                    }
                }
            }
        }
        let subs = [
            cx.subscribe_in(&name, window, edits(|e| &mut e.name)),
            cx.subscribe_in(&location, window, edits(|e| &mut e.location)),
            cx.subscribe_in(&address, window, edits(|e| &mut e.address)),
            cx.subscribe_in(
                &secret,
                window,
                |this: &mut Self, i, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let secret = i.read(cx).value().trim().to_string();
                        let id = this.network_editing();
                        if this
                            .settings
                            .network
                            .get(id)
                            .is_none_or(|e| e.secret == secret)
                        {
                            return;
                        }
                        let saved = crate::secrets::store_network_secret(
                            &mut this.settings.network,
                            id,
                            secret.clone(),
                            crate::secrets::default_store(),
                        );
                        if let Some(n) = this.network_inputs.as_mut() {
                            n.secret_note = crate::secrets::save_failure_note(
                                &secret,
                                &saved,
                                crate::platform::secret_store_state,
                            );
                        }
                        this.save_settings(cx);
                    }
                },
            ),
        ];
        self._subscriptions.extend(subs);
        // Enter in the pairing sheet pairs.
        let enter = cx.subscribe_in(
            &code,
            window,
            |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) && this.sheet == Some(Sheet::Pair) {
                    this.pair_from_sheet(window, cx);
                }
            },
        );
        self._subscriptions.push(enter);
        let watch = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FOUND_POLL).await;
                let alive = this.update(cx, |w, cx| {
                    if let Some(n) = w.network_inputs.as_mut() {
                        let now = n.browser.changes();
                        if now != n.drawn {
                            n.drawn = now;
                            cx.notify();
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        self.network_inputs = Some(NetworkInputs {
            name,
            location,
            address,
            secret,
            code,
            editing: editing.id,
            browser: browser(),
            drawn: 0,
            pairing: false,
            pair_with: None,
            pair_error: None,
            secret_note: None,
            say_unsaved: false,
            _watch: watch,
        });
    }

    /// The saved scanner open in Settings (0 for none).
    pub(in crate::workspace) fn network_editing(&self) -> u32 {
        self.network_inputs.as_ref().map_or(0, |n| n.editing)
    }

    /// Opens saved scanner `id` in Settings: its fields fill the Name, Location, Host and
    /// Secret fields.
    fn edit_saved(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let e = self.settings.network.get(id).cloned().unwrap_or_default();
        let Some(n) = &mut self.network_inputs else {
            return;
        };
        n.editing = e.id;
        n.secret_note = None;
        for (input, v) in [
            (&n.name, e.name),
            (&n.location, e.location),
            (&n.address, e.address),
            (&n.secret, e.secret),
        ] {
            input.update(cx, |st, cx| st.set_value(v, window, cx));
        }
        cx.notify();
    }

    /// Add Scanner: a new, empty saved scanner, open in Settings.
    fn add_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.settings.network.add("", "");
        self.save_settings(cx);
        self.edit_saved(id, window, cx);
        if let Some(n) = &self.network_inputs {
            n.name.update(cx, |st, cx| st.focus(window, cx));
        }
    }

    /// Removes saved scanner `id` and its secret.
    fn remove_saved(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let r = crate::secrets::forget_scanner(
            &mut self.settings.network,
            id,
            crate::secrets::default_store(),
        );
        self.save_settings(cx);
        if self.network_editing() == id {
            let next = self
                .settings
                .network
                .current_scanner()
                .or(self.settings.network.scanners.first())
                .map_or(0, |e| e.id);
            self.edit_saved(next, window, cx);
        }
        if let Some(n) = &mut self.network_inputs {
            n.secret_note =
                crate::secrets::save_failure_note("", &r, crate::platform::secret_store_state);
        }
        cx.notify();
    }

    /// Makes saved scanner `id` the scanner and connects it.
    fn connect_saved(&mut self, id: u32, cx: &mut Context<Self>) {
        self.settings.network.current = id;
        self.save_settings(cx);
        self.connect_network(cx);
    }

    /// Connects a found host that is saved with its secret: its saved scanner becomes the
    /// scanner, at the address the host has now.
    pub(in crate::workspace) fn connect_found(&mut self, host: &FoundHost, cx: &mut Context<Self>) {
        let Some(id) = self.settings.network.find_for(&host.address, &host.name) else {
            return;
        };
        if let Some(e) = self.settings.network.get_mut(id) {
            e.address = host.address.clone();
        }
        self.connect_saved(id, cx);
    }

    /// Uses a host found on the network in Settings: opens its saved scanner, or saves a new
    /// one for it.
    fn use_found_host(&mut self, host: FoundHost, window: &mut Window, cx: &mut Context<Self>) {
        let net = &mut self.settings.network;
        let id = match net.find_for(&host.address, &host.name) {
            Some(id) => id,
            None => net.add(&host.address, &host.name),
        };
        self.save_settings(cx);
        self.edit_saved(id, window, cx);
    }

    /// Pairs with the host of the saved scanner open in Settings.
    fn pair_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self
            .settings
            .network
            .get(self.network_editing())
            .map(|e| e.address.trim().to_string())
            .unwrap_or_default();
        self.pair_with(address, false, window, cx);
    }

    /// Pairs with the pairing sheet's host, and connects it when the pairing works.
    fn pair_from_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(address) = self
            .network_inputs
            .as_ref()
            .and_then(|n| n.pair_with.as_ref())
            .map(|h| h.address.clone())
        else {
            return;
        };
        self.pair_with(address, true, window, cx);
    }

    /// Pairs with the host at `address` by the code typed: the secret it hands over is kept
    /// (credential store) and fills the Secret field. With `connect`, the host then becomes
    /// the scanner and the pairing sheet closes.
    fn pair_with(
        &mut self,
        address: String,
        connect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = &mut self.network_inputs else {
            return;
        };
        if n.pairing {
            return;
        }
        let Some(code) = PairingCode::parse(&n.code.read(cx).value()) else {
            let why = t!("network-type-code", digits = CODE_DIGITS);
            if connect {
                n.pair_error = Some(why.clone());
            }
            self.status = why;
            cx.notify();
            return;
        };
        if address.is_empty() {
            self.status = t!("network-pick-host");
            cx.notify();
            return;
        }
        n.pairing = true;
        n.pair_error = None;
        self.status = t!("network-pairing-with", address = address.as_str());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let to = address.clone();
            let r = cx
                .background_executor()
                .spawn(async move { pairing::pair(&to, &code) })
                .await;
            let _ = this.update_in(cx, |w, window, cx| {
                w.paired(&address, r, connect, window, cx)
            });
        })
        .detach();
    }

    fn paired(
        &mut self,
        address: &str,
        r: Result<Paired, LinkError>,
        connect: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mark = outcome(&r);
        self.status = paired_status(address, &r);
        self.mark_status(mark);
        let (mut connect_now, mut unsaved) = (false, false);
        if let Some(n) = &mut self.network_inputs {
            n.pairing = false;
            if let Err(e) = &r
                && connect
            {
                n.pair_error = Some(t!(
                    "network-pair-failed",
                    address = address,
                    error = e.to_string()
                ));
            }
            if let Ok(p) = &r {
                // From Settings the open entry takes the pairing; from the sheet, the host's.
                let prefer = (!connect).then_some(n.editing);
                let id = self
                    .settings
                    .network
                    .record_pairing(address, &p.host, prefer);
                n.editing = id;
                let secret = p.secret.display();
                let saved = crate::secrets::store_network_secret(
                    &mut self.settings.network,
                    id,
                    secret.clone(),
                    crate::secrets::default_store(),
                );
                n.secret_note = crate::secrets::save_failure_note(
                    &secret,
                    &saved,
                    crate::platform::secret_store_state,
                );
                unsaved = saved.is_err();
                if unsaved {
                    self.status.push_str(&t!("network-secret-not-saved"));
                }
                n.code.update(cx, |st, cx| st.set_value("", window, cx));
                n.pair_with = None;
                let note = n.secret_note.take();
                if connect {
                    self.settings.network.current = id;
                }
                self.save_settings(cx);
                connect_now = connect;
                self.edit_saved(id, window, cx);
                if let Some(n) = &mut self.network_inputs {
                    n.secret_note = note;
                }
            }
        }
        if unsaved {
            self.mark_status(Status::Warn);
        }
        if connect_now {
            if self.sheet == Some(Sheet::Pair) {
                self.close_sheet(window, cx);
            }
            self.connect_network(cx);
            if let Some(n) = &mut self.network_inputs {
                n.say_unsaved = unsaved;
            }
        }
        self.setup_paired(connect_now, cx);
        cx.notify();
    }

    /// A pairing is under way.
    pub(in crate::workspace) fn network_pairing(&self) -> bool {
        self.network_inputs.as_ref().is_some_and(|n| n.pairing)
    }

    /// Selects `host` for the pairing body ([`Self::pairing_body`]) without opening a sheet: the
    /// welcome guide shows the body in its own page.
    pub(in crate::workspace) fn select_pair_host(
        &mut self,
        host: FoundHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_network_inputs(window, cx);
        if let Some(n) = &mut self.network_inputs {
            n.pair_with = Some(host);
            n.pair_error = None;
            n.code.update(cx, |st, cx| {
                st.set_value("", window, cx);
                st.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// The host the pairing body pairs with, if one is selected.
    pub(in crate::workspace) fn pair_host(&self) -> Option<&FoundHost> {
        self.network_inputs.as_ref()?.pair_with.as_ref()
    }

    /// The scanner hosts found on the network, by name, without the one on this computer.
    pub(in crate::workspace) fn found_hosts(&self) -> Vec<FoundHost> {
        let mut hosts = self
            .network_inputs
            .as_ref()
            .map(|n| n.browser.hosts())
            .unwrap_or_default();
        hosts.retain(|h| !self.sharing.is_own(h));
        hosts
    }

    /// Opens the pairing sheet for `host`. The sheet asks for the code the host shows, pairs,
    /// and connects.
    pub(in crate::workspace) fn open_pairing(
        &mut self,
        host: FoundHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_pair_host(host, window, cx);
        self.open_sheet(Sheet::Pair, window, cx);
    }

    /// A found host's toolbar button was clicked: connect it, pair with it, or say which end
    /// to update.
    fn use_network_host(&mut self, host: FoundHost, window: &mut Window, cx: &mut Context<Self>) {
        match host_action(&host, &self.settings.network) {
            HostAction::Connect => self.connect_found(&host, cx),
            HostAction::Pair => self.open_pairing(host, window, cx),
            HostAction::Update => {
                self.status = found_label(&host);
                cx.notify();
            }
        }
    }

    /// The toolbar buttons for the scanner hosts found on the network, and for the host in
    /// the settings when it is not one of them.
    pub(in crate::workspace) fn network_toolbar_buttons(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let found = self.found_hosts();
        let mut out = Vec::new();
        let net = &self.settings.network;
        for (i, h) in found.iter().enumerate() {
            let action = host_action(h, net);
            let saved = saved_for(h, net);
            let id = SharedString::from(format!("dev-host-{i}"));
            let name = saved.map_or(h.name.as_str(), |e| e.display_name());
            let b = button(
                id.clone(),
                if action == HostAction::Connect {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Secondary
                },
                ButtonSize::Small,
                cx,
            )
            .icon(icon(IconName::Wifi));
            let b = match action {
                HostAction::Connect => {
                    b.label(t!("toolbar-connect", scanner = name))
                        .tooltip(saved.map_or_else(
                            || t!("toolbar-host-tooltip", address = h.address.as_str()),
                            saved_tooltip,
                        ))
                }
                HostAction::Pair => b
                    .label(t!("toolbar-pair", host = name))
                    .tooltip(t!("toolbar-pair-tooltip", host = name)),
                HostAction::Update => b
                    .label(name.to_string())
                    .unavailable(true)
                    .tooltip(found_label(h)),
            };
            let host = h.clone();
            out.push(
                div()
                    .occlude()
                    .child(tid(
                        id,
                        b.on_click(cx.listener(move |this, _, window, cx| {
                            this.use_network_host(host.clone(), window, cx)
                        })),
                    ))
                    .into_any_element(),
            );
        }
        // The scanner used last, when the network does not show it (another subnet, a VPN,
        // mDNS blocked). Other saved scanners connect from Settings, so the toolbar stays short.
        if let Some(e) = net.current_scanner()
            && !e.address.trim().is_empty()
            && !found
                .iter()
                .any(|h| net.find_for(&h.address, &h.name) == Some(e.id))
        {
            let tooltip = if e.location.trim().is_empty() {
                t!("toolbar-connect-network-tooltip")
            } else {
                saved_tooltip(e)
            };
            out.push(
                div()
                    .occlude()
                    .child(tid(
                        "dev-net",
                        help_area(
                            "dev-net",
                            button("dev-net", ButtonKind::Primary, ButtonSize::Small, cx)
                                .icon(icon(IconName::Wifi))
                                .label(t!("toolbar-connect", scanner = e.display_name()))
                                .tooltip(tooltip)
                                .on_click(cx.listener(|this, _, _, cx| this.connect_network(cx))),
                        ),
                    ))
                    .into_any_element(),
            );
        }
        out
    }

    /// The pairing sheet: the host, the code field and Pair.
    pub(in crate::workspace) fn pairing_sheet(&self, cx: &mut Context<Self>) -> Div {
        let buttons = div()
            .h_flex()
            .justify_end()
            .gap_2()
            .pt_2()
            .child(tid(
                "pair-cancel",
                button("pair-cancel", ButtonKind::Secondary, ButtonSize::Small, cx)
                    .label(t!("pair-sheet-cancel"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_sheet(window, cx))),
            ))
            .child(self.pair_button(cx));
        div()
            .v_flex()
            .gap_3()
            .pt_2()
            .child(self.pairing_body(cx))
            .child(buttons)
    }

    /// The Pair button of the pairing sheet.
    pub(in crate::workspace) fn pair_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.network_inputs.as_ref();
        let pairing = n.is_some_and(|n| n.pairing);
        tid(
            "pair-go",
            button("pair-go", ButtonKind::Primary, ButtonSize::Small, cx)
                .icon(icon(IconName::KeyRound))
                .label(if pairing {
                    t!("network-pairing")
                } else {
                    t!("pair-sheet-pair")
                })
                .unavailable(pairing || n.and_then(|n| n.pair_with.as_ref()).is_none())
                .on_click(cx.listener(|this, _, window, cx| this.pair_from_sheet(window, cx))),
        )
    }

    /// The pairing sheet without its buttons: which host, what to do on it, and the code
    /// field. Other sheets (first-run setup) can show it with [`Self::pair_button`] after
    /// [`Self::open_pairing`] picked the host.
    pub(in crate::workspace) fn pairing_body(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let Some(n) = self.network_inputs.as_ref() else {
            return div();
        };
        let Some(target) = n.pair_with.as_ref() else {
            return div();
        };
        // The host as the network last announced it (it can enter pairing mode while the
        // sheet is open).
        let host = n
            .browser
            .hosts()
            .into_iter()
            .find(|h| same_host(&h.address, &target.address))
            .unwrap_or_else(|| target.clone());
        let model = found_model(&host, &self.settings.network);
        let step = if host.pairing {
            t!("pair-sheet-type-code", digits = CODE_DIGITS)
        } else {
            t!("pair-sheet-start-pairing")
        };
        div()
            .v_flex()
            .gap_3()
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.))
                    .bg(p.raised)
                    .child(
                        div()
                            .size(px(32.))
                            .flex_shrink_0()
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(p.accent.opacity(0.18))
                            .text_color(p.accent)
                            .child(icon(IconName::Wifi)),
                    )
                    .child(
                        div()
                            .v_flex()
                            .min_w_0()
                            .child(
                                tid("pair-host-name", div())
                                    .text_role(TextRole::Body, cx)
                                    .font_semibold()
                                    .child(host.name.clone()),
                            )
                            .child(
                                div()
                                    .text_role(TextRole::Caption, cx)
                                    .text_color(p.muted)
                                    .child(in_one_line(&[
                                        model.as_deref().unwrap_or_default(),
                                        &host.address,
                                    ])),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        tid("pair-host-state", div())
                            .flex_shrink_0()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .text_role(TextRole::Caption, cx)
                            .when(host.pairing, |d| {
                                d.bg(p.ok.opacity(0.18))
                                    .text_color(p.ok)
                                    .child(t!("pair-sheet-state-ready"))
                            })
                            .when(!host.pairing, |d| {
                                d.bg(p.warn.opacity(0.18))
                                    .text_color(p.warn)
                                    .child(t!("pair-sheet-state-waiting"))
                            }),
                    ),
            )
            .child(
                tid("pair-step", div())
                    .text_role(TextRole::Body, cx)
                    .child(step),
            )
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .child(t!("network-pairing-code")),
                    )
                    .child(
                        div()
                            .w(px(180.))
                            .child(tid("pair-code", Input::new(&n.code))),
                    ),
            )
            .when_some(n.pair_error.clone(), |d, why| {
                d.child(tid("pair-error", div()).child(status_caption(Status::Error, why, cx)))
            })
    }

    /// One saved scanner in Settings: its name, location and address, whether it has a
    /// secret, and Connect, Edit and Remove.
    fn saved_row(&self, i: usize, e: &SavedScanner, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let open = self.network_editing() == e.id;
        let net = &self.settings.network;
        let used = net.current == e.id && self.on_network();
        // What its host announces now, when it is on this network.
        let hosts = self.found_hosts();
        let host = (hosts.iter()).find(|h| net.find_for(&h.address, &h.name) == Some(e.id));
        let model = host.map_or_else(|| saved_model(e), |h| found_model(h, net));
        let place = in_one_line(&[&e.location, &e.address]);
        let paired = Secret::parse(&e.secret).is_some();
        let id = e.id;
        let small = |name: String, kind: ButtonKind, cx: &mut Context<Self>| {
            let sid = SharedString::from(name);
            (sid.clone(), button(sid, kind, ButtonSize::Small, cx))
        };
        let (connect_id, connect) =
            small(format!("pref-net-connect-{i}"), ButtonKind::Secondary, cx);
        let (edit_id, edit) = small(format!("pref-net-edit-{i}"), ButtonKind::Ghost, cx);
        let (remove_id, remove) = small(format!("pref-net-remove-{i}"), ButtonKind::Ghost, cx);
        div()
            .h_flex()
            .gap_2()
            .px_2()
            .py_1p5()
            .rounded(px(6.))
            .border_1()
            .border_color(if open { p.accent } else { p.border })
            .bg(p.raised)
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        tid(SharedString::from(format!("pref-net-saved-{i}")), div())
                            .text_role(TextRole::Body, cx)
                            .font_semibold()
                            .truncate()
                            .child(if e.display_name().is_empty() {
                                t!("network-unnamed")
                            } else {
                                e.display_name().to_string()
                            }),
                    )
                    .children(model.map(|model| {
                        tid(format!("pref-net-model-{i}"), div())
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .truncate()
                            .child(model)
                    }))
                    .when(!place.is_empty(), |d| {
                        d.child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.muted)
                                .truncate()
                                .child(place),
                        )
                    })
                    .when(!paired, |d| {
                        d.child(
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(p.warn)
                                .child(t!("network-saved-no-secret")),
                        )
                    }),
            )
            .child(tid(
                connect_id,
                connect
                    .label(if used {
                        t!("network-saved-connected")
                    } else {
                        t!("network-saved-connect")
                    })
                    .unavailable(used || !paired || e.address.trim().is_empty())
                    .on_click(cx.listener(move |this, _, _, cx| this.connect_saved(id, cx))),
            ))
            .child(tid(
                edit_id,
                edit.label(t!("network-saved-edit"))
                    .unavailable(open)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.edit_saved(id, window, cx)),
                    ),
            ))
            .child(tid(
                remove_id,
                remove.label(t!("network-saved-remove")).on_click(
                    cx.listener(move |this, _, window, cx| this.remove_saved(id, window, cx)),
                ),
            ))
    }

    /// Settings > Connect, Network scanner: the hosts found, the saved scanners, and the
    /// fields of the one open.
    pub(in crate::workspace) fn network_rows(&self, cx: &mut Context<Self>) -> Div {
        let field = |id: &'static str, input: Option<&Entity<InputState>>, masked: bool| {
            div().max_w(px(320.)).children(input.map(|i| {
                let input = Input::new(i).small();
                tid(id, if masked { input.mask_toggle() } else { input })
            }))
        };
        let inputs = self.network_inputs.as_ref();
        let found = self.found_hosts();
        let found_list = if found.is_empty() {
            div().child(Self::note(t!("network-none-found"), cx))
        } else {
            div()
                .max_w(px(420.))
                .v_flex()
                .gap_1()
                .children(found.into_iter().enumerate().map(|(i, h)| {
                    let id = SharedString::from(format!("pref-net-found-{i}"));
                    let host = h.clone();
                    div().child(tid(
                        id.clone(),
                        button(id, ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(in_one_line(&[
                                &found_label(&h),
                                found_model(&h, &self.settings.network)
                                    .as_deref()
                                    .unwrap_or_default(),
                            ]))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.use_found_host(host.clone(), window, cx)
                            })),
                    ))
                }))
        };
        let saved = &self.settings.network.scanners;
        let saved_list = div()
            .max_w(px(420.))
            .v_flex()
            .gap_1()
            .when(saved.is_empty(), |d| {
                d.child(Self::note(t!("network-saved-none"), cx))
            })
            .children(
                saved
                    .iter()
                    .enumerate()
                    .map(|(i, e)| self.saved_row(i, e, cx)),
            )
            .child(
                div().h_flex().child(tid(
                    "pref-net-add",
                    button("pref-net-add", ButtonKind::Secondary, ButtonSize::Small, cx)
                        .icon(icon(IconName::Plus))
                        .label(t!("network-saved-add"))
                        .on_click(cx.listener(|this, _, window, cx| this.add_saved(window, cx))),
                )),
            );
        let pairing = inputs.is_some_and(|n| n.pairing);
        let pair_row = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .w(px(120.))
                    .children(inputs.map(|n| tid("pref-net-code", Input::new(&n.code).small()))),
            )
            .child(tid(
                "pref-net-pair",
                button(
                    "pref-net-pair",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .label(if pairing {
                    t!("network-pairing")
                } else {
                    t!("network-pair")
                })
                .on_click(cx.listener(|this, _, window, cx| this.pair_network(window, cx))),
            ));
        let editing = self.settings.network.get(self.network_editing()).is_some();
        div()
            .v_flex()
            .child(Self::pref_group(&t!("network-title"), cx))
            .child(Self::pref_row_info(
                &t!("network-on-lan"),
                Some(t!("network-on-lan", "info")),
                found_list,
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("network-saved"),
                Some(t!("network-saved", "info")),
                saved_list,
                None,
                cx,
            ))
            .when(editing, |d| {
                d.child(Self::pref_row_info(
                    &t!("network-name"),
                    Some(t!("network-name", "info")),
                    field("pref-net-name", inputs.map(|n| &n.name), false),
                    None,
                    cx,
                ))
                .child(Self::pref_row_info(
                    &t!("network-location"),
                    Some(t!("network-location", "info")),
                    field("pref-net-location", inputs.map(|n| &n.location), false),
                    None,
                    cx,
                ))
                .child(Self::pref_row_info(
                    &t!("network-host"),
                    Some(t!("network-host", "info")),
                    field("pref-net-address", inputs.map(|n| &n.address), false),
                    None,
                    cx,
                ))
                .child(Self::pref_row_info(
                    &t!("network-secret"),
                    Some(t!("network-secret", "info")),
                    field("pref-net-secret", inputs.map(|n| &n.secret), true),
                    inputs.and_then(|n| n.secret_note.clone()).map(|why| {
                        tid(
                            "pref-net-secret-note",
                            div()
                                .text_role(TextRole::Caption, cx)
                                .text_color(palette(cx).warn)
                                .child(why),
                        )
                        .into_any_element()
                    }),
                    cx,
                ))
                .child(Self::pref_row_info(
                    &t!("network-pairing-code"),
                    Some(t!("network-pairing-code", "info")),
                    pair_row,
                    None,
                    cx,
                ))
                .child(self.wake_row(cx))
            })
    }

    /// The switch that wakes the host of the saved scanner open in Settings.
    fn wake_row(&self, cx: &mut Context<Self>) -> Div {
        let id = self.network_editing();
        let (on, known) = (self.settings.network.get(id))
            .map_or((false, false), |e| (e.wake, Mac::parse(&e.mac).is_some()));
        let wake = tid(
            "pref-net-wake",
            switch("pref-net-wake", cx)
                .label(t!("network-wake-switch"))
                .checked(on)
                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                    if let Some(e) = this.settings.network.get_mut(id) {
                        e.wake = *on;
                    }
                    this.save_settings(cx);
                    cx.notify();
                })),
        );
        Self::pref_row_info(
            &t!("network-wake"),
            Some(t!("network-wake", "info")),
            wake,
            (on && !known).then(|| {
                tid("pref-net-wake-note", div())
                    .child(Self::note(t!("network-wake-unknown"), cx))
                    .into_any_element()
            }),
            cx,
        )
    }

    /// Connects the scanner used last.
    pub(in crate::workspace) fn connect_network(&mut self, cx: &mut Context<Self>) {
        if let Some(n) = &mut self.network_inputs {
            n.say_unsaved = false;
        }
        self.sharing.used = false;
        match remote_host(&self.settings.network) {
            Some(Ok(host)) => {
                self.status = t!("network-connecting", address = host.address.as_str());
                if host.wake.is_some() {
                    self.status += &t!("network-waking", seconds = WAKE_TIME.as_secs());
                }
                // The new host reports its own firmware.
                self.fw.host = None;
                self.host_access(None);
                self.search.connecting = true;
                self.session.send(Command::Connect(Source::Remote(host)));
            }
            Some(Err(why)) => {
                self.access.failed = Some(why.clone());
                self.access.no_scanner = false;
                self.tell_failed(why);
            }
            None => {}
        }
        cx.notify();
    }

    /// " on <host>" while a scanner host is the scanner, for the status line.
    pub(in crate::workspace) fn network_note(&self) -> String {
        if self.on_network() {
            let host = self
                .settings
                .network
                .current_scanner()
                .map_or("", |e| e.display_name());
            t!("scanner-on-host", address = host)
        } else {
            String::new()
        }
    }

    /// "The secret is not saved", once, for the connection that follows a pairing whose secret
    /// the credential store refused.
    pub(in crate::workspace) fn take_unsaved_note(&mut self) -> Option<String> {
        let n = self.network_inputs.as_mut()?;
        (std::mem::take(&mut n.say_unsaved) && self.session.is_remote())
            .then(|| t!("network-secret-not-saved"))
    }

    /// Test hook: sets the address of the scanner used last, saving one if there is none (the
    /// UI test's host listens on a port of its own).
    pub fn set_network_address(&mut self, address: &str, cx: &mut Context<Self>) {
        let net = &mut self.settings.network;
        match net.current_scanner().map(|e| e.id) {
            Some(id) => net.get_mut(id).unwrap().address = address.to_string(),
            None => net.current = net.add(address, ""),
        }
        if let Some(n) = &mut self.network_inputs
            && n.editing == 0
        {
            n.editing = self.settings.network.current;
        }
        cx.notify();
    }

    /// Test hook: as if mDNS found a scanner host.
    pub fn inject_found_host(
        &self,
        name: &str,
        address: std::net::SocketAddr,
        pairing: bool,
        model: Option<&str>,
    ) {
        if let Some(n) = &self.network_inputs {
            let model = model.map(|m| ("model".to_string(), m.to_string()));
            n.browser.inject(Seen::Resolved {
                fullname: format!("{name}.{}", flexdrum_session::remote::discovery::SERVICE),
                addresses: vec![address.ip()],
                port: address.port(),
                txt: vec![
                    (
                        "v".into(),
                        flexdrum_session::remote::wire::VERSION.to_string(),
                    ),
                    ("name".into(), name.into()),
                    ("pair".into(), if pairing { "1" } else { "0" }.into()),
                ]
                .into_iter()
                .chain(model)
                .collect(),
            });
        }
    }

    /// Test hook: cuts the connection to the scanner host as a network failure would.
    pub fn sever_network(&self) {
        self.session.sever_remote();
    }

    /// The simulator's speed (the UI test runs its host's simulator at the same pace).
    pub fn sim_speed_value(&self) -> f32 {
        self.session.sim_speed().get()
    }

    /// The `network:` line of the test state: the host set, whether it is the scanner, and
    /// whether the secret is usable (never the secret itself).
    pub(in crate::workspace) fn network_state(&self) -> String {
        let net = &self.settings.network;
        let n = net.current_scanner().cloned().unwrap_or_default();
        let found = self
            .network_inputs
            .as_ref()
            .map_or(0, |i| i.browser.hosts().len());
        format!(
            "network: address={:?} remote={} secret={} found={found} saved={} wake={}{}\n",
            n.address,
            self.session.is_remote(),
            if Secret::parse(&n.secret).is_some() {
                "set"
            } else {
                "none"
            },
            net.scanners.len(),
            n.wake,
            if n.mac.is_empty() { "" } else { " mac" },
        )
    }
}

#[cfg(test)]
mod tests {
    use flexdrum_session::remote::Secret;
    use flexdrum_session::remote::discovery::FoundHost;
    use flexdrum_session::remote::pairing::Paired;
    use flexdrum_session::remote::wake::Mac;
    use flexdrum_session::remote::wire::LinkError;

    use flextight::model::Model;

    use super::{HostAction, found_label, found_model, host_action, paired_status, remote_host};
    use crate::workspace::prefs::NetworkSettings;

    #[test]
    fn a_found_host_connects_only_with_its_secret_here() {
        let h = FoundHost {
            name: "Scan PC".into(),
            address: "192.168.1.20:48848".into(),
            version: Some(flexdrum_session::remote::wire::VERSION),
            pairing: false,
            model: None,
            simulated: false,
        };
        let secret = Secret::generate().display();
        let mut s = NetworkSettings::default();
        // Nothing saved: pair first.
        assert_eq!(host_action(&h, &s), HostAction::Pair);
        // Saved, but no secret: pair.
        let id = s.add("192.168.1.20:48848", "");
        assert_eq!(host_action(&h, &s), HostAction::Pair);
        // Saved with its secret: connect.
        s.get_mut(id).unwrap().secret = secret.clone();
        assert_eq!(host_action(&h, &s), HostAction::Connect);
        // A secret saved for another host does not count.
        s.get_mut(id).unwrap().address = "192.168.1.30:48848".into();
        assert_eq!(host_action(&h, &s), HostAction::Pair);
        // ...unless that entry paired as this host, which only moved (DHCP).
        s.get_mut(id).unwrap().host_name = "Scan PC".into();
        assert_eq!(host_action(&h, &s), HostAction::Connect);
        // Its scanner: as saved, until the host says it.
        assert_eq!(found_model(&h, &s), None);
        s.current = id;
        assert!(s.note_model(Model::F848) && !s.note_model(Model::F848));
        assert_eq!(found_model(&h, &s).as_deref(), Some("Flextight 848"));
        let says = FoundHost {
            model: Some(Model::X5),
            ..h.clone()
        };
        assert_eq!(found_model(&says, &s).as_deref(), Some("Flextight X5"));
        // A host of another protocol version: update first.
        let old = FoundHost {
            version: Some(1),
            ..h.clone()
        };
        assert_eq!(host_action(&old, &s), HostAction::Update);
        // A host that did not say its version can still be tried.
        let quiet = FoundHost { version: None, ..h };
        assert_eq!(host_action(&quiet, &s), HostAction::Connect);
    }

    #[test]
    fn found_hosts_say_when_they_pair_or_cannot_be_used() {
        let mut h = FoundHost {
            name: "Scan PC".into(),
            address: "192.168.1.20:48848".into(),
            version: Some(flexdrum_session::remote::wire::VERSION),
            pairing: true,
            model: None,
            simulated: false,
        };
        assert_eq!(found_label(&h), "Scan PC (192.168.1.20:48848) - pairing");
        // An older host: update its flexctl. A newer one: update this app.
        h.version = Some(1);
        assert!(found_label(&h).ends_with("update flexctl on the host"));
        h.version = Some(flexdrum_session::remote::wire::VERSION + 1);
        assert!(found_label(&h).ends_with("update Flexdrum"));
        // A host that did not say its version.
        h.version = None;
        assert!(found_label(&h).ends_with("another Flexdrum version"));
    }

    #[test]
    fn only_a_scanner_that_should_wake_is_woken() {
        let mut s = NetworkSettings::default();
        let id = s.add("scanpc.local", "");
        s.current = id;
        s.get_mut(id).unwrap().secret = Secret::generate().display();
        let mac = Mac::parse("02:00:00:00:00:01").unwrap();
        assert!(s.note_mac(mac));
        let wake = |s: &NetworkSettings| remote_host(s).unwrap().ok().unwrap().wake;
        // Off until the person turns it on.
        assert_eq!(wake(&s), None);
        s.get_mut(id).unwrap().wake = true;
        assert_eq!(wake(&s), Some(mac));
        // The host never said its address.
        s.get_mut(id).unwrap().mac.clear();
        assert_eq!(wake(&s), None);
    }

    #[test]
    fn pairing_reports_the_host_or_why_not() {
        let ok = Ok(Paired {
            host: "Scan PC".into(),
            secret: Secret::generate(),
        });
        assert!(paired_status("scanpc", &ok).starts_with("Paired with Scan PC at scanpc."));
        let err = paired_status("scanpc", &Err(LinkError::NotPairing));
        assert!(err.contains("not in pairing mode"), "{err}");
    }
}
