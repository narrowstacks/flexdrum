//! Share this scanner (Settings > Connect and the welcome guide, #952): a menu bar or tray program
//! (`crates/flexdrum-host`) runs the scanner host, so other computers can scan while Flexdrum is
//! closed. This module starts and stops it, shows what it does, and lets this copy of the app use
//! the scanner through it, without pairing. Nothing here is a setting of the app: whether the
//! scanner is shared is whether that program runs.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flexdrum_session::remote::control::{self, Kind, Problem, Request, Status as Host};
use flexdrum_session::remote::discovery::{FoundHost, announced};
use flexdrum_session::remote::pairing::CODE_DIGITS;
use flexdrum_session::remote::serve::SECRET_FILE;
use flexdrum_session::remote::share::Shared;
use flexdrum_session::remote::{RemoteHost, Secret};
use flextight::model::Model;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::icons::IconName;
use crate::session::{Command, Source};
use crate::t;
use crate::theme::{TextRoleExt, icon};
use crate::widgets::{ButtonKind, ButtonSize, Status, Unavailable, button, status_line, switch};

/// How often the app looks at the host. It reads one small file, and asks over loopback when that
/// file names a host.
const TICK: Duration = Duration::from_secs(1);
/// Looks between two at what starts at login, which runs a program on Windows.
const LOGIN_TICKS: u32 = 5;
/// How long the host may take to start or to stop.
const PATIENCE: Duration = Duration::from_secs(20);
/// GNOME shows tray icons with this extension.
const TRAY_EXTENSION: &str = "https://extensions.gnome.org/extension/615/appindicator-support/";

/// What runs now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Starting,
    Stopping,
}

#[derive(Default)]
pub(super) struct Sharing {
    /// The host on this computer, also `flexctl serve`.
    host: Option<Host>,
    /// The sharing program starts when the person logs in.
    at_login: bool,
    /// The desktop shows no tray icons.
    no_tray: bool,
    work: Option<Work>,
    /// Why the last change failed.
    error: Option<String>,
    /// To stop needs a yes: another computer uses the scanner.
    confirm: bool,
    /// The app's last connection went through the host on this computer.
    pub(super) used: bool,
    name: Option<Entity<InputState>>,
}

/// One look at this computer.
struct Look {
    host: Option<Host>,
    /// At login, and no tray icons; only looked at now and then.
    rest: Option<(bool, bool)>,
}

impl Look {
    /// Blocking.
    fn take(config: &Path, rest: bool) -> Look {
        Look {
            host: control::status(config).map(coarse),
            rest: rest.then(|| (program::at_login(), program::tray_missing())),
        }
    }
}

/// The status in steps that a person sees, so that a running clock draws nothing new.
fn coarse(mut s: Host) -> Host {
    s.fraction = (s.fraction * 100.0).floor() / 100.0;
    if let Some(p) = &mut s.pairing {
        p.left = p.left.div_ceil(60);
    }
    s
}

impl Sharing {
    /// The sharing program runs.
    pub(super) fn on(&self) -> bool {
        self.host.as_ref().is_some_and(|h| h.kind == Kind::Helper)
    }

    /// Somebody uses the scanner through the host, so nothing else may look for it.
    pub(super) fn in_use(&self) -> bool {
        self.host.as_ref().is_some_and(Host::in_use)
    }

    /// `h` is the host on this computer, which the network shows too.
    pub(super) fn is_own(&self, h: &FoundHost) -> bool {
        self.host.as_ref().is_some_and(|s| {
            let here = h
                .address
                .parse::<SocketAddr>()
                .is_ok_and(|a| a.port() == s.port && is_here(a.ip()));
            here && announced(&s.name) == h.name
        })
    }
}

/// `ip` is an address of this computer: only those can be bound.
fn is_here(ip: IpAddr) -> bool {
    UdpSocket::bind((ip, 0)).is_ok()
}

/// Another computer uses the scanner of this one through the host, so a search would disturb it.
/// Blocking.
pub(super) fn scanner_in_use() -> bool {
    control::status(&config()).is_some_and(|h| h.in_use())
}

/// What the host does, in one line.
fn state_line(h: &Host) -> (Status, String) {
    if h.busy {
        let percent = (h.fraction * 100.0) as u32;
        return (Status::Busy, t!("host-scanning", percent = percent));
    }
    if let Some(ip) = h.other_client() {
        let address = ip.to_canonical().to_string();
        return (Status::Ok, t!("host-in-use", address = address));
    }
    if h.client.is_some() {
        return (Status::Ok, t!("host-in-use-here"));
    }
    match &h.problem {
        Some(Problem::NoScanner) => (Status::Warn, t!("host-no-scanner")),
        Some(Problem::NoFirmware) => (Status::Warn, t!("share-needs-firmware")),
        Some(Problem::PortTaken) => (Status::Error, t!("host-port-taken")),
        Some(Problem::Other(e)) => (Status::Error, t!("host-failed", error = e.as_str())),
        None => (Status::Ok, t!("share-ready", name = h.name.as_str())),
    }
}

/// Starts the sharing program and opens its first pairing mode, because the person turns sharing
/// on to use the scanner from another computer. Blocking.
fn start(config: &Path) -> Result<(), String> {
    program::start(config)?;
    if control::wait_running(config, PATIENCE).is_none() {
        return Err(t!("share-no-answer"));
    }
    // It answers before it listens.
    for _ in 0..30 {
        match control::ask(config, Request::Pair) {
            Some(Err(_)) => std::thread::sleep(Duration::from_millis(100)),
            _ => break,
        }
    }
    Ok(())
}

/// Ends the sharing program, and no longer starts it at login. Blocking.
fn stop(config: &Path, force: bool) -> Result<(), String> {
    if let Some(Err(e)) = control::ask(config, Request::Stop { force }) {
        return Err(match e {
            control::Refusal::Busy => t!("share-scans"),
            e => e.to_string(),
        });
    }
    if !control::wait_gone(config, PATIENCE) {
        return Err(t!("share-no-answer"));
    }
    program::set_at_login(config, false)
}

/// After an update of the app: the sharing program still is the old one. Starts the new one, but
/// not while somebody uses the scanner. Blocking.
fn renew(config: &Path) {
    let old = control::status(config).filter(|h| {
        h.kind == Kind::Helper
            && h.version != env!("CARGO_PKG_VERSION")
            && !h.in_use()
            && h.kept == 0
    });
    if old.is_none() {
        return;
    }
    log::info!("starting the sharing program of this version");
    if let Some(Ok(_)) = control::ask(config, Request::Stop { force: false })
        && control::wait_gone(config, PATIENCE)
        && let Err(e) = program::start(config)
    {
        log::warn!("{e}");
    }
}

fn config() -> PathBuf {
    flexdrum_library::ConfigDir::resolve().root().to_path_buf()
}

impl Workspace {
    /// Follows the host on this computer from now on.
    pub(super) fn follow_sharing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = Shared::load(&config()).name;
        let input = cx.new(|cx| {
            let mut st =
                InputState::new(window, cx).placeholder(flexdrum_session::remote::computer::name());
            st.set_value(name, window, cx);
            st
        });
        let saves = cx.subscribe_in(&input, window, |_, i, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                let name = i.read(cx).value().trim().to_string();
                if let Err(e) = (Shared { name }).save(&config()) {
                    log::warn!("the name of the shared scanner is not saved: {e}");
                }
            }
        });
        self._subscriptions.push(saves);
        self.sharing.name = Some(input);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async { renew(&config()) })
                .await;
            let mut n = 0;
            while let Ok(shown) = this.update(cx, |w, _| w.sharing_shown()) {
                let rest = shown && n % LOGIN_TICKS == 0;
                // The first look after the page opens is a whole one.
                n = if shown { n + 1 } else { 0 };
                let look = cx
                    .background_executor()
                    .spawn(async move { Look::take(&config(), rest) })
                    .await;
                if this.update(cx, |w, cx| w.sharing_looked(look, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(TICK).await;
            }
        })
        .detach();
    }

    /// A page with the sharing is open.
    fn sharing_shown(&self) -> bool {
        self.connect_pane_open() || (self.setup_at_sharing())
    }

    fn sharing_looked(&mut self, look: Look, cx: &mut Context<Self>) {
        let s = &mut self.sharing;
        let was = s.host.as_ref().map(|h| (h.kind, h.name.clone(), h.port));
        let now = look.host.as_ref().map(|h| (h.kind, h.name.clone(), h.port));
        let mut changed = s.host != look.host;
        s.host = look.host;
        if let Some((at_login, no_tray)) = look.rest {
            changed |= (s.at_login, s.no_tray) != (at_login, no_tray);
            (s.at_login, s.no_tray) = (at_login, no_tray);
        }
        if !s.on() {
            s.confirm = false;
        }
        // The toolbar only shows that there is one.
        if was != now || (changed && self.sharing_shown()) {
            cx.notify();
        }
    }

    /// Test hook: the look that the clock starts in the app; the tests' clock stands still.
    pub fn look_at_sharing(&mut self, cx: &mut Context<Self>) {
        self.sharing_work(None, |_| Ok(()), cx);
    }

    /// The app uses a scanner on another computer.
    pub(super) fn on_network(&self) -> bool {
        self.session.is_remote() && !self.sharing.used
    }

    /// Runs `job` in the background, then looks again.
    fn sharing_work(
        &mut self,
        work: Option<Work>,
        job: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.sharing.work = work;
        self.sharing.error = None;
        self.sharing.confirm = false;
        let done = cx.background_executor().spawn(async move {
            let config = config();
            let r = job(&config);
            (r, Look::take(&config, true))
        });
        cx.spawn(async move |this, cx| {
            let (r, look) = done.await;
            let _ = this.update(cx, |w, cx| {
                w.sharing.work = None;
                w.sharing.error = r.err();
                w.sharing_looked(look, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The switch.
    fn share_scanner(&mut self, on: bool, force: bool, cx: &mut Context<Self>) {
        if self.sharing.work.is_some() {
            return;
        }
        let real = self.connected.is_some() && !self.simulated;
        if on {
            if self.busy && real {
                self.sharing.error = Some(t!("share-scans"));
                return cx.notify();
            }
            // The app gives the scanner to the sharing program.
            if (real && !self.on_network()) || self.lost.is_some() {
                self.session.send(Command::Disconnect);
            }
            self.sharing_work(Some(Work::Starting), start, cx);
        } else {
            let other = (self.sharing.host.as_ref())
                .is_some_and(|h| h.has_scans() || h.other_client().is_some());
            if other && !force {
                self.sharing.confirm = true;
                return cx.notify();
            }
            if self.sharing.used && self.session.is_remote() {
                self.session.send(Command::Disconnect);
            }
            self.sharing_work(Some(Work::Stopping), move |c| stop(c, force), cx);
        }
    }

    /// Connects the scanner of this computer through the host that shares it. With `real`, not to
    /// a simulated one. False when no host fits, and the app opens the scanner itself.
    pub(super) fn connect_shared(&mut self, real: bool, cx: &mut Context<Self>) -> bool {
        let Some(port) = self
            .sharing
            .host
            .as_ref()
            .filter(|h| h.port != 0 && h.usual_secret && !(real && h.simulated))
            .map(|h| h.port)
        else {
            return false;
        };
        let secret = match Secret::load_or_create(&config().join(SECRET_FILE), false) {
            Ok((s, _)) => s,
            Err(e) => {
                log::warn!("the secret of the shared scanner: {e}");
                return false;
            }
        };
        self.status = t!("share-connecting");
        // The host reports its own firmware.
        self.fw.host = None;
        self.host_access(None);
        self.search.connecting = true;
        self.sharing.used = true;
        self.session
            .send(Command::Connect(Source::Remote(RemoteHost {
                address: format!("127.0.0.1:{port}"),
                secret,
                wake: None,
            })));
        cx.notify();
        true
    }

    /// Connect for a shared scanner that this app did not find itself: an SCSI scanner before a
    /// search, or the simulator of `flexctl serve`.
    pub(super) fn shared_toolbar_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let host = (self.sharing.host.as_ref()).filter(|h| h.port != 0 && h.usual_secret)?;
        if self.devices.iter().any(|d| !d.simulated) {
            return None;
        }
        let model = host.scanner.as_deref().and_then(Model::from_key);
        let name = model.map_or(host.name.clone(), |m| m.name().to_string());
        Some(tid(
            "dev-shared",
            button("dev-shared", ButtonKind::Primary, ButtonSize::Small, cx)
                .icon(icon(IconName::Cable))
                .label(t!("toolbar-connect", scanner = name.as_str()))
                .tooltip(t!("share-connect-tooltip"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.connect_shared(false, cx);
                })),
        ))
    }

    /// Settings > Connect, Scanner sharing. The welcome guide shows the same rows.
    pub(super) fn sharing_rows(&self, cx: &mut Context<Self>) -> Div {
        div()
            .v_flex()
            .child(Self::pref_group(&t!("share-title"), cx))
            .child(self.sharing_controls(cx))
    }

    pub(super) fn sharing_controls(&self, cx: &mut Context<Self>) -> Div {
        let s = &self.sharing;
        let other = s.host.as_ref().filter(|h| h.kind != Kind::Helper);
        let on = match s.work {
            Some(w) => w == Work::Starting,
            None => s.on(),
        };
        let mut rows =
            div().v_flex().child(Self::pref_row_info(
                &t!("share-scanner"),
                Some(t!("share-scanner", "info")),
                div()
                    .w_full()
                    .v_flex()
                    .items_start()
                    .gap_2()
                    .child(tid(
                        "pref-share",
                        switch("pref-share", cx)
                            .label(t!("share-switch"))
                            .checked(on)
                            .disabled(s.work.is_some() || other.is_some())
                            .on_click(cx.listener(|this, on: &bool, _, cx| {
                                this.share_scanner(*on, false, cx)
                            })),
                    ))
                    .children(self.sharing_state_line(cx))
                    .children(s.confirm.then(|| self.sharing_confirm(cx))),
                None,
                cx,
            ));
        if s.on() && s.work.is_none() {
            rows = rows
                .child(self.sharing_login_row(cx))
                .child(Self::pref_row_info(
                    &t!("share-name"),
                    Some(t!("share-name", "info")),
                    div().max_w(px(320.)).children(
                        s.name
                            .as_ref()
                            .map(|i| tid("pref-share-name", Input::new(i).small())),
                    ),
                    None,
                    cx,
                ));
        }
        if s.work.is_none() && s.host.as_ref().is_some_and(|h| h.lan && h.port != 0) {
            rows = rows.child(self.sharing_pair_row(cx));
        }
        rows
    }

    /// What the host does, or why it does not run.
    fn sharing_state_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = &self.sharing;
        let (status, text) = match (s.work, &s.error, &s.host) {
            (Some(Work::Starting), ..) => (Status::Busy, t!("share-starting")),
            (Some(Work::Stopping), ..) => (Status::Busy, t!("share-stopping")),
            (None, Some(e), _) => (Status::Error, e.clone()),
            (None, None, Some(h)) if h.kind == Kind::Serve => (Status::Ok, t!("share-by-serve")),
            (None, None, Some(h)) if h.kind == Kind::Service => {
                (Status::Ok, t!("share-by-service"))
            }
            (None, None, Some(h)) => state_line(h),
            (None, None, None) => return None,
        };
        let line = tid("pref-share-state", status_line(status, text, cx));
        // The icon is missing, but everything works from here.
        let tray = (s.no_tray && s.on()).then(|| {
            div()
                .v_flex()
                .items_start()
                .gap_1()
                .child(tid("pref-share-no-tray", div()).child(Self::note(t!("share-no-tray"), cx)))
                .child(
                    button(
                        "pref-share-tray-link",
                        ButtonKind::Secondary,
                        ButtonSize::Small,
                        cx,
                    )
                    .icon(icon(IconName::ExternalLink))
                    .label(t!("share-tray-link"))
                    .on_click(cx.listener(|_, _, _, cx| cx.open_url(TRAY_EXTENSION))),
                )
        });
        // One search for each click: the host does not search by itself.
        let missing = |h: &Host| h.problem == Some(Problem::NoScanner) && !h.in_use();
        let look = (s.work.is_none() && s.host.as_ref().is_some_and(missing)).then(|| {
            tid(
                "pref-share-look",
                button(
                    "pref-share-look",
                    ButtonKind::Secondary,
                    ButtonSize::Small,
                    cx,
                )
                .icon(icon(IconName::ScanSearch))
                .label(t!("action-find-scanners"))
                .on_click(cx.listener(|this, _, _, cx| {
                    let look = |c: &Path| {
                        control::ask(c, Request::Look);
                        Ok(())
                    };
                    this.sharing_work(None, look, cx)
                })),
            )
        });
        let all = (div().v_flex().items_start().gap_2())
            .child(line)
            .children(look)
            .children(tray);
        Some(all.into_any_element())
    }

    fn sharing_confirm(&self, cx: &mut Context<Self>) -> Div {
        let small = |id: &'static str, kind, cx: &mut Context<Self>| {
            button(id, kind, ButtonSize::Small, cx)
        };
        // A finished scan that nobody collected yet is the less obvious loss.
        let waits = (self.sharing.host.as_ref()).is_some_and(|h| h.kept > 0 && !h.in_use());
        let why = if waits {
            t!("share-confirm-kept")
        } else {
            t!("share-confirm")
        };
        div()
            .v_flex()
            .gap_2()
            .child(status_line(Status::Warn, why, cx))
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(tid(
                        "pref-share-stop",
                        small("pref-share-stop", ButtonKind::Secondary, cx)
                            .label(t!("share-stop-anyway"))
                            .on_click(
                                cx.listener(|this, _, _, cx| this.share_scanner(false, true, cx)),
                            ),
                    ))
                    .child(tid(
                        "pref-share-keep",
                        small("pref-share-keep", ButtonKind::Ghost, cx)
                            .label(t!("share-keep"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sharing.confirm = false;
                                cx.notify();
                            })),
                    )),
            )
    }

    fn sharing_login_row(&self, cx: &mut Context<Self>) -> Div {
        let login = switch("pref-share-login", cx)
            .label(t!("share-login-switch"))
            .checked(self.sharing.at_login)
            .on_click(cx.listener(|this, on: &bool, _, cx| {
                let on = *on;
                // At once; the look after it says what the system did.
                this.sharing.at_login = on;
                this.sharing_work(None, move |c| program::set_at_login(c, on), cx)
            }));
        Self::pref_row_info(
            &t!("share-login"),
            Some(t!("share-login", "info")),
            tid("pref-share-login", login),
            None,
            cx,
        )
    }

    /// The pairing code for the other computer, large, and New Code.
    fn sharing_pair_row(&self, cx: &mut Context<Self>) -> Div {
        let host = self.sharing.host.as_ref();
        let pairing = host.and_then(|h| h.pairing.as_ref());
        let paired = host.is_some_and(|h| h.paired) && pairing.is_none();
        let new = button(
            "pref-share-pair",
            ButtonKind::Secondary,
            ButtonSize::Small,
            cx,
        )
        .icon(icon(IconName::KeyRound))
        .label(t!("share-new-code"))
        .unavailable(self.sharing.work.is_some())
        .on_click(cx.listener(|this, _, _, cx| {
            let pair = |c: &Path| match control::ask(c, Request::Pair) {
                Some(Ok(_)) => Ok(()),
                Some(Err(e)) => Err(e.to_string()),
                None => Err(t!("share-no-answer")),
            };
            this.sharing_work(None, pair, cx)
        }));
        let code = pairing.map(|p| {
            tid(
                "pref-share-code",
                div()
                    .text_size(px(26.))
                    .font_semibold()
                    .numeric()
                    .child(p.code.clone()),
            )
        });
        let note = match (pairing, host) {
            (Some(p), Some(h)) => Some(t!(
                "share-code-note",
                name = h.name.as_str(),
                digits = CODE_DIGITS,
                minutes = p.left
            )),
            _ => None,
        };
        let done = paired.then(|| {
            tid(
                "pref-share-paired",
                status_line(Status::Ok, t!("share-paired"), cx),
            )
        });
        Self::pref_row_info(
            &t!("share-pairing"),
            Some(t!("share-pairing", "info")),
            div()
                .w_full()
                .v_flex()
                .items_start()
                .gap_1()
                .children(code)
                .children(note.map(|n| div().pb_1().child(Self::note(n, cx))))
                .children(done)
                .child(tid("pref-share-pair", new)),
            None,
            cx,
        )
    }

    /// The `sharing:` line of the test state.
    pub(super) fn sharing_state(&self) -> String {
        let s = &self.sharing;
        let host = s.host.as_ref();
        format!(
            "sharing: {} work={:?} login={} tray={} code={} client={} used={} confirm={} error={:?}\n",
            host.map_or("off".into(), |h| format!("{:?}", h.kind).to_lowercase()),
            s.work,
            s.at_login,
            !s.no_tray,
            host.is_some_and(|h| h.pairing.is_some()),
            host.is_some_and(|h| h.client.is_some()),
            s.used && self.session.is_remote(),
            s.confirm,
            s.error,
        )
    }
}

/// The sharing program and its entry at login. Blocking.
#[cfg(not(feature = "ui-test"))]
mod program {
    use super::*;
    use crate::platform;
    use flexdrum_session::remote::share;
    use flexdrum_session::remote::startup::{self, Entry};

    fn helper() -> Result<startup::Program, String> {
        let path = platform::host_program(share::HELPER);
        match path.is_file() {
            true => Ok(share::helper(&path)),
            false => Err(t!("share-program-missing")),
        }
    }

    pub fn start(_config: &Path) -> Result<(), String> {
        let p = helper()?;
        platform::start_host(&p.path, &p.args)
    }

    pub fn at_login() -> bool {
        startup::installed(Entry::Helper)
    }

    pub fn set_at_login(config: &Path, on: bool) -> Result<(), String> {
        if on {
            let log = config.join("Logs").join("host.log");
            startup::install(Entry::Helper, &helper()?, &log)
        } else {
            startup::remove(Entry::Helper).map(|_| ())
        }
    }

    pub fn tray_missing() -> bool {
        platform::tray_missing()
    }
}

/// For the UI tests: the same host with the simulator, inside the app, and no entry at login on
/// the computer that runs the tests.
#[cfg(feature = "ui-test")]
mod program {
    use super::*;
    use flexdrum_session::remote::compat::{HostInfo, Install};
    use flexdrum_session::remote::host::HostSource;
    use flexdrum_session::remote::serve::{Options, Serving};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    static SERVING: Mutex<Option<Serving>> = Mutex::new(None);
    static AT_LOGIN: AtomicBool = AtomicBool::new(false);

    pub fn start(config: &Path) -> Result<(), String> {
        let (secret, _) =
            Secret::load_or_create(&config.join(SECRET_FILE), false).map_err(|e| e.to_string())?;
        let mut options = Options::new(
            Kind::Helper,
            config.into(),
            config.join("host-firmware"),
            config.join("host-spill"),
            secret,
            HostInfo::this(env!("CARGO_PKG_VERSION"), Install::App),
        );
        options.name = Shared::load(config).shown_name();
        options.source = HostSource::Simulator;
        options.announce = false;
        options.port = 0;
        let serving = Serving::start(options, |_| {}).map_err(|e| e.to_string())?;
        *SERVING.lock().unwrap() = Some(serving);
        Ok(())
    }

    pub fn at_login() -> bool {
        AT_LOGIN.load(Ordering::Relaxed)
    }

    pub fn set_at_login(_config: &Path, on: bool) -> Result<(), String> {
        AT_LOGIN.store(on, Ordering::Relaxed);
        Ok(())
    }

    pub fn tray_missing() -> bool {
        std::env::var_os("FLEXDRUM_UITEST_NO_TRAY").is_some()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: the GPUI prelude's `test` attribute would shadow the standard one.
    use flexdrum_session::remote::control::{Kind, Pairing, Problem, Status as Host};
    use flexdrum_session::remote::discovery::FoundHost;

    use super::{Sharing, coarse, state_line};
    use crate::widgets::Status;

    fn host() -> Host {
        Host {
            kind: Kind::Helper,
            version: "1.0.0".into(),
            name: "Studio".into(),
            port: 48848,
            lan: true,
            simulated: false,
            scanner: Some("848".into()),
            client: None,
            busy: false,
            fraction: 0.0,
            pairing: None,
            paired: false,
            problem: None,
            kept: 0,
            usual_secret: true,
        }
    }

    #[test]
    fn a_running_clock_changes_only_what_shows() {
        let at = |left, fraction| {
            coarse(Host {
                pairing: Some(Pairing {
                    code: "1234 5678".into(),
                    left,
                }),
                fraction,
                ..host()
            })
        };
        assert_eq!(at(300, 0.101), at(299, 0.109));
        assert_ne!(at(300, 0.1), at(240, 0.1));
        assert_eq!(at(1, 0.).pairing.unwrap().left, 1);
    }

    #[test]
    fn the_host_here_is_no_other_computer() {
        let s = Sharing {
            host: Some(host()),
            ..Sharing::default()
        };
        let found = |name: &str, address: &str| FoundHost {
            name: name.into(),
            address: address.into(),
            version: None,
            pairing: false,
            model: None,
            simulated: false,
        };
        assert!(s.is_own(&found("Studio", "127.0.0.1:48848")));
        // Another computer with the same name and port; the address is one for documents.
        assert!(!s.is_own(&found("Studio", "192.0.2.20:48848")));
        assert!(!s.is_own(&found("Studio", "127.0.0.1:5000")));
        assert!(!s.is_own(&found("Darkroom", "127.0.0.1:48848")));
        assert!(!Sharing::default().is_own(&found("Studio", "127.0.0.1:48848")));
    }

    #[test]
    fn who_uses_the_scanner_comes_before_a_problem() {
        let problem = Some(Problem::NoScanner);
        let idle = Host { problem, ..host() };
        assert_eq!(state_line(&idle).0, Status::Warn);
        let used = Host {
            client: Some("192.168.1.30".parse().unwrap()),
            ..idle
        };
        assert!(state_line(&used).1.contains("192.168.1.30"));
        assert_eq!(state_line(&host()).0, Status::Ok);
    }
}
