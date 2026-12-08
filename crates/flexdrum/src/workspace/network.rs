//! A scanner on another machine (#206): the host's address and secret in Settings > Scanning,
//! and connecting to it. The host is `flexctl serve` next to the scanner.

use flexdrum_session::remote::{MIN_SECRET, RemoteHost, Secret};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use crate::session::{Command, Source};
use crate::workspace::Workspace;
use crate::workspace::testid::tid;

/// The address and secret fields.
pub(in crate::workspace) struct NetworkInputs {
    address: Entity<InputState>,
    secret: Entity<InputState>,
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
            .ok_or_else(|| {
                format!(
                    "Enter the scanner host's secret in Settings > Scanning (at least \
                     {MIN_SECRET} letters and digits; flexctl serve prints it)."
                )
            }),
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
            "scanpc.local or 192.168.1.20",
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
                        crate::secrets::store_network_secret(
                            &secret,
                            crate::secrets::default_store(),
                        );
                        this.settings.network.secret = secret;
                        this.save_settings(cx);
                    }
                },
            ),
        ];
        self._subscriptions.extend(subs);
        self.network_inputs = Some(NetworkInputs { address, secret });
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
        div()
            .v_flex()
            .child(Self::pref_group("Network scanner", cx))
            .child(Self::pref_row(
                "Host",
                field("pref-net-address", inputs.map(|n| &n.address), false),
                Some(Self::note(
                    "A computer next to the scanner running flexctl serve. Its name or address, \
                     with :port if it is not the default.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Secret",
                field("pref-net-secret", inputs.map(|n| &n.secret), true),
                Some(Self::note(
                    "The secret the host prints when it starts. The connection is encrypted and \
                     the host refuses anyone without it.",
                    cx,
                )),
                cx,
            ))
    }

    /// Connects the scanner host in the settings.
    pub(in crate::workspace) fn connect_network(&mut self, cx: &mut Context<Self>) {
        match remote_host(&self.settings.network) {
            Some(Ok(host)) => {
                self.status = format!("Connecting to {}...", host.address);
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
            format!(" on {}", self.settings.network.address)
        } else {
            String::new()
        }
    }

    /// Test hook: sets the host address (the UI test's host listens on a port of its own).
    pub fn set_network_address(&mut self, address: &str, cx: &mut Context<Self>) {
        self.settings.network.address = address.to_string();
        cx.notify();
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
        format!(
            "network: address={:?} remote={} secret={}\n",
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
