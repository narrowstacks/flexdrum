//! A scanner on another machine (#206): the host's address and secret in Settings > Scanning,
//! and connecting to it. The host is `flexctl serve` next to the scanner. Hosts on the local
//! network are listed there (mDNS), and pairing by the code a host shows fills in its secret
//! (#286).

use std::time::Duration;

use flexdrum_session::remote::discovery::{Browser, FoundHost, Seen};
use flexdrum_session::remote::pairing::{self, CODE_DIGITS, Paired, PairingCode};
use flexdrum_session::remote::wire::LinkError;
use flexdrum_session::remote::{MIN_SECRET, RemoteHost, Secret};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::session::{Command, Source};
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable, button};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

/// How often the Settings view looks for changes in the hosts found.
const FOUND_POLL: Duration = Duration::from_secs(1);

/// The address, secret and pairing code fields, and the hosts found on the network.
pub(in crate::workspace) struct NetworkInputs {
    address: Entity<InputState>,
    secret: Entity<InputState>,
    code: Entity<InputState>,
    browser: Browser,
    /// The browser's change count last drawn.
    drawn: u64,
    /// A pairing is under way.
    pairing: bool,
    /// Why the last save of the secret to the credential store failed (None when it worked).
    secret_note: Option<String>,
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

/// How a found host is listed.
fn found_label(h: &FoundHost) -> String {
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

/// The host in the settings, or why it cannot be used. None when no address is set.
pub(in crate::workspace) fn remote_host(
    s: &super::prefs::NetworkSettings,
) -> Option<Result<RemoteHost, String>> {
    let address = s.address.trim();
    if address.is_empty() {
        return None;
    }
    Some(
        Secret::parse(&s.secret)
            .map(|secret| RemoteHost {
                address: address.to_string(),
                secret,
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
        let net = self.settings.network.clone();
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
        let address = make(
            net.address,
            &t!("network-address-placeholder"),
            false,
            window,
            cx,
        );
        let secret = make(
            net.secret,
            "XXXXX-XXXXX-XXXXX-XXXXX-XXXXX",
            true,
            window,
            cx,
        );
        let code = make(String::new(), "1234 5678", false, window, cx);
        let subs = [
            cx.subscribe_in(
                &address,
                window,
                |this: &mut Self, i, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        this.settings.network.address = i.read(cx).value().trim().to_string();
                        this.save_settings(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &secret,
                window,
                |this: &mut Self, i, ev: &InputEvent, _, cx| {
                    if let InputEvent::Change = ev {
                        let secret = i.read(cx).value().trim().to_string();
                        let saved = crate::secrets::store_network_secret(
                            &mut this.settings.network,
                            secret.clone(),
                            crate::secrets::default_store(),
                        );
                        if let Some(n) = this.network_inputs.as_mut() {
                            n.secret_note = crate::secrets::save_failure_note(&secret, &saved);
                        }
                        this.save_settings(cx);
                    }
                },
            ),
        ];
        self._subscriptions.extend(subs);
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
            address,
            secret,
            code,
            browser: browser(),
            drawn: 0,
            pairing: false,
            secret_note: None,
            _watch: watch,
        });
    }

    /// Uses a host found on the network: its address goes in the Host field.
    fn use_found_host(&mut self, address: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(n) = &self.network_inputs {
            n.address
                .update(cx, |st, cx| st.set_value(address.clone(), window, cx));
        }
        self.settings.network.address = address;
        self.save_settings(cx);
        cx.notify();
    }

    /// Pairs with the host in the Host field by the code typed: the secret it hands over is
    /// kept (credential store) and fills the Secret field.
    fn pair_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = &mut self.network_inputs else {
            return;
        };
        if n.pairing {
            return;
        }
        let address = self.settings.network.address.trim().to_string();
        let Some(code) = PairingCode::parse(&n.code.read(cx).value()) else {
            self.status = t!("network-type-code", digits = CODE_DIGITS);
            cx.notify();
            return;
        };
        if address.is_empty() {
            self.status = t!("network-pick-host");
            cx.notify();
            return;
        }
        n.pairing = true;
        self.status = t!("network-pairing-with", address = address.as_str());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let to = address.clone();
            let r = cx
                .background_executor()
                .spawn(async move { pairing::pair(&to, &code) })
                .await;
            let _ = this.update_in(cx, |w, window, cx| w.paired(&address, r, window, cx));
        })
        .detach();
    }

    fn paired(
        &mut self,
        address: &str,
        r: Result<Paired, LinkError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status = paired_status(address, &r);
        let ok = r.is_ok();
        if let Some(n) = &mut self.network_inputs {
            n.pairing = false;
            if let Ok(p) = &r {
                let secret = p.secret.display();
                let saved = crate::secrets::store_network_secret(
                    &mut self.settings.network,
                    secret.clone(),
                    crate::secrets::default_store(),
                );
                n.secret_note = crate::secrets::save_failure_note(&secret, &saved);
                if saved.is_err() {
                    self.status.push_str(&t!("network-secret-not-saved"));
                }
                n.secret
                    .update(cx, |st, cx| st.set_value(secret.clone(), window, cx));
                n.code.update(cx, |st, cx| st.set_value("", window, cx));
                self.settings.network.address = address.to_string();
                self.save_settings(cx);
            }
        }
        self.setup_paired(ok, cx);
        cx.notify();
    }

    /// A pairing is under way.
    pub(in crate::workspace) fn network_pairing(&self) -> bool {
        self.network_inputs.as_ref().is_some_and(|n| n.pairing)
    }

    /// The welcome guide's pairing question: the hosts found, each with Pair, and the code.
    pub(in crate::workspace) fn guide_pairing_rows(&self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let inputs = self.network_inputs.as_ref();
        let found = inputs.map(|n| n.browser.hosts()).unwrap_or_default();
        let chosen = self.settings.network.address.trim().to_string();
        let pairing = inputs.is_some_and(|n| n.pairing);
        let mut list = div().v_flex().gap_2();
        if found.is_empty() {
            list = list.child(Self::note(t!("setup-pair-none-found"), cx));
        }
        for (i, h) in found.into_iter().enumerate() {
            let id = SharedString::from(format!("setup-host-{i}"));
            let address = h.address.clone();
            let on = address == chosen;
            list = list.child(
                div()
                    .h_flex()
                    .gap_3()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if on { p.accent } else { p.border })
                    .bg(p.raised)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_role(TextRole::Body, cx)
                            .child(found_label(&h)),
                    )
                    .child(tid(
                        id.clone(),
                        button(id, ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(t!("network-pair"))
                            .unavailable(!h.compatible())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.use_found_host(address.clone(), window, cx)
                            })),
                    )),
            );
        }
        let code_row = div()
            .h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .w(px(140.))
                    .children(inputs.map(|n| tid("setup-pair-code", Input::new(&n.code).small()))),
            )
            .child(tid(
                "setup-pair",
                button("setup-pair", ButtonKind::Primary, ButtonSize::Small, cx)
                    .label(t!("network-pair"))
                    .unavailable(pairing || chosen.is_empty())
                    .on_click(cx.listener(|this, _, window, cx| this.pair_network(window, cx))),
            ));
        div()
            .v_flex()
            .gap_3()
            .child(list)
            .when(!chosen.is_empty(), |d| {
                d.child(Self::note(
                    t!("setup-pair-code-note", address = chosen.as_str()),
                    cx,
                ))
                .child(code_row)
            })
    }

    /// Settings > Scanning, Network scanner: the host's address and secret.
    pub(in crate::workspace) fn network_rows(&self, cx: &mut Context<Self>) -> Div {
        let field = |id: &'static str, input: Option<&Entity<InputState>>, masked: bool| {
            div().max_w(px(320.)).children(input.map(|i| {
                let input = Input::new(i).small();
                tid(id, if masked { input.mask_toggle() } else { input })
            }))
        };
        let inputs = self.network_inputs.as_ref();
        let found = inputs.map(|n| n.browser.hosts()).unwrap_or_default();
        let found_list = if found.is_empty() {
            div().child(Self::note(t!("network-none-found"), cx))
        } else {
            div()
                .max_w(px(320.))
                .v_flex()
                .gap_1()
                .children(found.into_iter().enumerate().map(|(i, h)| {
                    let id = SharedString::from(format!("pref-net-found-{i}"));
                    let address = h.address.clone();
                    div().child(tid(
                        id.clone(),
                        button(id, ButtonKind::Secondary, ButtonSize::Small, cx)
                            .label(found_label(&h))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.use_found_host(address.clone(), window, cx)
                            })),
                    ))
                }))
        };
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
    }

    /// Connects the scanner host in the settings.
    pub(in crate::workspace) fn connect_network(&mut self, cx: &mut Context<Self>) {
        match remote_host(&self.settings.network) {
            Some(Ok(host)) => {
                self.status = t!("network-connecting", address = host.address.as_str());
                self.session.send(Command::Connect(Source::Remote(host)));
            }
            Some(Err(why)) => self.status = why,
            None => {}
        }
        cx.notify();
    }

    /// " on <host>" while a scanner host is the scanner, for the status line.
    pub(in crate::workspace) fn network_note(&self) -> String {
        if self.session.is_remote() {
            let address = self.settings.network.address.as_str();
            t!("scanner-on-host", address = address)
        } else {
            String::new()
        }
    }

    /// Test hook: sets the host address (the UI test's host listens on a port of its own).
    pub fn set_network_address(&mut self, address: &str, cx: &mut Context<Self>) {
        self.settings.network.address = address.to_string();
        cx.notify();
    }

    /// Test hook: as if mDNS found a scanner host (Settings must have been opened once).
    pub fn inject_found_host(&self, name: &str, address: std::net::SocketAddr, pairing: bool) {
        if let Some(n) = &self.network_inputs {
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
                ],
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
        let n = &self.settings.network;
        let found = self
            .network_inputs
            .as_ref()
            .map_or(0, |i| i.browser.hosts().len());
        format!(
            "network: address={:?} remote={} secret={} found={found}\n",
            n.address,
            self.session.is_remote(),
            if Secret::parse(&n.secret).is_some() {
                "set"
            } else {
                "none"
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use flexdrum_session::remote::Secret;
    use flexdrum_session::remote::discovery::FoundHost;
    use flexdrum_session::remote::pairing::Paired;
    use flexdrum_session::remote::wire::LinkError;

    use super::{found_label, paired_status};

    #[test]
    fn found_hosts_say_when_they_pair_or_cannot_be_used() {
        let mut h = FoundHost {
            name: "Scan PC".into(),
            address: "192.168.1.20:48848".into(),
            version: Some(flexdrum_session::remote::wire::VERSION),
            pairing: true,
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
