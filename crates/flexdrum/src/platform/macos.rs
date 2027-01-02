//! macOS: the window's screen via AppKit (objc2), the system accent color.

use gpui_kit::Window;
use objc2_app_kit::{NSColor, NSColorSpace, NSView};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub use super::posix::{
    INSTALL_FLEXCTL, become_host, claim_instance, home_bin, listen_control, path_from_bytes,
    path_to_bytes, physical_memory, process_cpu_time, shell_finds, thread_cpu_time,
};

pub const DEFAULT_APP_IN_OS_SETTINGS: bool = false;

pub const MAC: bool = true;

/// The OS always has a UI font.
pub const FALLBACK_FONTS: &[&[u8]] = &[];

/// `.SystemUIFont` is the OS's own UI font.
pub const SYSTEM_UI_FAMILY: Option<&str> = None;

/// The folders that `path_helper` gives each login shell, and Homebrew's.
pub fn more_terminal_dirs() -> Vec<std::path::PathBuf> {
    let mut lists = vec![std::path::PathBuf::from("/etc/paths")];
    if let Ok(entries) = std::fs::read_dir("/etc/paths.d") {
        lists.extend(entries.flatten().map(|e| e.path()));
    }
    let listed = lists.iter().filter_map(|l| std::fs::read_to_string(l).ok());
    let mut dirs: Vec<std::path::PathBuf> = listed
        .flat_map(|l| l.lines().map(|d| d.trim().into()).collect::<Vec<_>>())
        .collect();
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(Into::into));
    dirs
}

/// A link to the copy in the application, which then stays as new as the application. A copy that
/// runs from a disk image or a temporary place gets the installer in its place, because a link
/// there breaks.
pub fn flexctl_command() -> String {
    let own = std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("flexctl"));
    match own
        .as_deref()
        .filter(|p| p.is_file())
        .and_then(|p| p.to_str())
    {
        Some(p) if !p.starts_with("/Volumes/") && !p.contains("/AppTranslocation/") => {
            // In single quotes, for a path with spaces.
            let p = p.replace('\'', r"'\''");
            format!("sudo mkdir -p /usr/local/bin && sudo ln -sf '{p}' /usr/local/bin/flexctl")
        }
        _ => INSTALL_FLEXCTL.into(),
    }
}

/// `open -a <app> <file>`, or `open <file>` for the default app.
pub fn open_command(app: Option<&std::path::Path>) -> std::process::Command {
    let mut c = std::process::Command::new("open");
    if let Some(app) = app {
        c.arg("-a").arg(app);
    }
    c
}

/// Child programs open no window here; nothing to do.
pub fn no_console_window(_cmd: &mut std::process::Command) {}

pub const DONE_SOUND: (&str, &[&str]) = ("afplay", &["/System/Library/Sounds/Glass.aiff"]);

pub fn resident_memory() -> Option<u64> {
    let mut info: libc::mach_task_basic_info = unsafe { std::mem::zeroed() };
    let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
    // SAFETY: `info` and `count` are valid out pointers sized for MACH_TASK_BASIC_INFO.
    // mach_task_self is deprecated in libc only in favor of the mach2 crate.
    #[allow(deprecated)]
    let r = unsafe {
        libc::task_info(
            libc::mach_task_self(),
            libc::MACH_TASK_BASIC_INFO,
            (&raw mut info).cast(),
            &mut count,
        )
    };
    (r == libc::KERN_SUCCESS).then_some(info.resident_size)
}

/// Moves `path` to the Trash with `NSFileManager`, so Finder's Put Back works.
pub fn move_to_trash(path: &std::path::Path) -> Result<(), String> {
    use objc2_foundation::{NSFileManager, NSURL};
    let url = NSURL::from_file_path(path)
        .ok_or_else(|| format!("{}: not a file path", path.display()))?;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|e| e.localizedDescription().to_string())
}

pub fn os_version() -> String {
    let v = std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    format!("macOS {v}").trim_end().to_string()
}

/// GPUI's live NSView for the window.
fn ns_view(window: &Window) -> Option<&NSView> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI hands out its live NSView, and window callbacks run on the main thread.
    // The view lives as long as the window the borrow comes from.
    Some(unsafe { h.ns_view.cast::<NSView>().as_ref() })
}

/// ICC data of the window's color space (that of the screen it is on).
pub fn display_icc(window: &Window) -> Option<Vec<u8>> {
    let data = ns_view(window)?.window()?.colorSpace()?.ICCProfileData()?;
    Some(data.to_vec())
}

pub fn screen_fps(window: &Window) -> Option<u32> {
    let screen = ns_view(window)?.window()?.screen()?;
    // `maximumFramesPerSecond` is macOS 12+: on 11 the call raises an Objective-C exception
    // that AppKit swallows, leaving the app without a window or menus.
    if !screen.respondsToSelector(objc2::sel!(maximumFramesPerSecond)) {
        return None;
    }
    u32::try_from(screen.maximumFramesPerSecond()).ok()
}

/// `NSColor.controlAccentColor` in sRGB.
pub fn system_accent() -> Option<u32> {
    let c = NSColor::controlAccentColor();
    let c = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    Some(ch(c.redComponent()) << 16 | ch(c.greenComponent()) << 8 | ch(c.blueComponent()))
}

/// English key; `platform::trash_label` gives the shown name.
pub fn trash_label() -> &'static str {
    "Trash"
}

// ---- job notifications --------------------------------------------------------------------

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, define_class};
use objc2_app_kit::{NSApplication, NSRequestUserAttentionType};
use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use super::{Delivery, NotificationEvent};
use crate::notify::{Kind, Notification};

type Events = (
    async_channel::Sender<NotificationEvent>,
    async_channel::Receiver<NotificationEvent>,
);

fn events() -> &'static Events {
    static EVENTS: OnceLock<Events> = OnceLock::new();
    EVENTS.get_or_init(async_channel::unbounded)
}

pub fn notification_events() -> Option<async_channel::Receiver<NotificationEvent>> {
    Some(events().1.clone())
}

fn problem(text: String) {
    log::warn!("notifications: {text}");
    let _ = events().0.try_send(NotificationEvent::Problem(text));
}

define_class!(
    /// Shows our banners while Flexdrum is frontmost too, and reports clicks.
    #[unsafe(super(NSObject))]
    #[name = "FlexdrumNotificationDelegate"]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &block2::DynBlock<
                dyn Fn(objc2_user_notifications::UNNotificationPresentationOptions),
            >,
        ) {
            use objc2_user_notifications::UNNotificationPresentationOptions as P;
            handler.call((P::Banner | P::List | P::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            let _ = events()
                .0
                .try_send(NotificationEvent::Clicked(parse_job(&id)));
            handler.call(());
        }
    }
);

/// The job in a request identifier (`flexdrum:job-7:3` or `flexdrum:queue:4`).
fn parse_job(id: &str) -> Option<u64> {
    id.split(':').nth(1)?.strip_prefix("job-")?.parse().ok()
}

/// Whether the process is an app bundle: `UNUserNotificationCenter` raises an exception (which
/// would abort) in a bare executable such as a `cargo run` build.
fn bundled() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

/// Sets the delegate and asks for permission, once.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    static SETUP: std::sync::Once = std::sync::Once::new();
    if !bundled() {
        return None;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    SETUP.call_once(|| {
        let delegate: Retained<NotificationDelegate> =
            unsafe { objc2::msg_send![NotificationDelegate::alloc(), init] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The center holds its delegate weakly: keep ours for the life of the process.
        std::mem::forget(delegate);
        let done = RcBlock::new(|granted: Bool, error: *mut NSError| {
            // SAFETY: the system passes null or a live NSError.
            if let Some(e) = unsafe { error.as_ref() } {
                problem(format!(
                    "permission request failed: {}",
                    e.localizedDescription()
                ));
            } else if !granted.as_bool() {
                problem("notifications are turned off for Flexdrum in System Settings".into());
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &done,
        );
    });
    Some(center)
}

/// Asks for permission the first time a batch starts (not at launch).
pub fn prepare_notifications() {
    if MainThreadMarker::new().is_some() {
        let _ = center();
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn post_notification(n: &Notification, sound: bool) -> Delivery {
    let Some(mtm) = MainThreadMarker::new() else {
        return Delivery::Unavailable("not on the main thread".into());
    };
    let Some(center) = center() else {
        // A dev binary has no bundle identifier, which the notification center requires.
        let kind = match n.kind {
            Kind::BatchDone => NSRequestUserAttentionType::InformationalRequest,
            _ => NSRequestUserAttentionType::CriticalRequest,
        };
        NSApplication::sharedApplication(mtm).requestUserAttention(kind);
        return Delivery::Fallback(
            "not running as an app bundle: bounced the Dock icon instead".into(),
        );
    };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&n.title));
    content.setBody(&NSString::from_str(&n.body));
    if sound {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let id = match n.job {
        Some(j) => format!("flexdrum:job-{j}:{seq}"),
        None => format!("flexdrum:queue:{seq}"),
    };
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&id),
        &content,
        None,
    );
    let done = RcBlock::new(|error: *mut NSError| {
        // SAFETY: the system passes null or a live NSError.
        if let Some(e) = unsafe { error.as_ref() } {
            problem(format!(
                "could not show a notification: {}",
                e.localizedDescription()
            ));
        }
    });
    center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
    Delivery::Posted
}

/// The failed-job count on the Dock icon; 0 clears it.
pub fn set_badge(failed: u32) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let label = (failed > 0).then(|| NSString::from_str(&failed.to_string()));
    NSApplication::sharedApplication(mtm)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

/// The Keychain service all of the app's secrets are filed under.
const KEYCHAIN_SERVICE: &str = "Flexdrum";
/// errSecItemNotFound.
const NOT_FOUND: i32 = -25300;

pub fn secret_get(account: &str) -> Result<Option<String>, String> {
    use security_framework::passwords::get_generic_password;
    match get_generic_password(KEYCHAIN_SERVICE, account) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|e| format!("keychain: {e}")),
        Err(e) if e.code() == NOT_FOUND => Ok(None),
        Err(e) => Err(format!("keychain: {e}")),
    }
}

/// The OS always has its credential store.
pub fn secret_store_state() -> super::SecretStoreState {
    super::SecretStoreState::Ready
}

pub fn secret_set(account: &str, secret: &str) -> Result<(), String> {
    security_framework::passwords::set_generic_password(
        KEYCHAIN_SERVICE,
        account,
        secret.as_bytes(),
    )
    .map_err(|e| format!("keychain: {e}"))
}

pub fn secret_delete(account: &str) -> Result<(), String> {
    match security_framework::passwords::delete_generic_password(KEYCHAIN_SERVICE, account) {
        Err(e) if e.code() != NOT_FOUND => Err(format!("keychain: {e}")),
        _ => Ok(()),
    }
}

thread_local! {
    /// The QoS class this thread had before it was lowered.
    static QOS_BEFORE: std::cell::Cell<Option<libc::qos_class_t>> =
        const { std::cell::Cell::new(None) };
}

pub fn set_thread_background(on: bool) {
    use libc::qos_class_t::{QOS_CLASS_UNSPECIFIED, QOS_CLASS_USER_INITIATED, QOS_CLASS_UTILITY};
    let class = if on {
        if QOS_BEFORE.get().is_none() {
            let (mut class, mut relative) = (QOS_CLASS_UNSPECIFIED, 0);
            // SAFETY: both are valid out pointers, for the calling thread.
            unsafe {
                libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut relative)
            };
            QOS_BEFORE.set(Some(class));
        }
        QOS_CLASS_UTILITY
    } else {
        match QOS_BEFORE.take() {
            None | Some(QOS_CLASS_UNSPECIFIED) => QOS_CLASS_USER_INITIATED,
            Some(class) => class,
        }
    };
    // SAFETY: plain call on the calling thread; a refusal leaves its priority as it was.
    unsafe { libc::pthread_set_qos_class_self_np(class, 0) };
}

// Sparkle 2, loaded from Contents/Frameworks at run time so the binary does not link it (a dev
// build has no framework and no updater). The feed and key are read by Sparkle from Info.plist
// (`SUFeedURL`, `SUPublicEDKey`, written by tools/release/macos.sh).
//
// Install and Relaunch would have Sparkle's installer quit the app at once, past the quit guard.
// The updater delegate postpones that: it keeps Sparkle's install block and asks the app to quit
// with `UpdaterEvent::Quit` (the guard). When the guard lets the app quit, `updater_install_now` runs the
// block and Sparkle quits and relaunches the app itself. If the person keeps the app open, the
// block waits for their next quit. Sparkle also installs a ready update at any normal quit.

use std::cell::RefCell;

use block2::DynBlock;
use objc2::msg_send;
use objc2::runtime::{AnyClass, AnyObject};

use super::UpdaterEvent;

thread_local! {
    /// The `SPUStandardUpdaterController`, created once on the main thread.
    static SPARKLE: std::cell::OnceCell<Retained<AnyObject>> = const { std::cell::OnceCell::new() };
    /// Sparkle's install block, kept while the quit guard decides.
    static PENDING_INSTALL: RefCell<Option<RcBlock<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Who hears the updater's events, from `updater_start`.
static UPDATER_TELL: OnceLock<fn(UpdaterEvent)> = OnceLock::new();

fn updater_tell(event: UpdaterEvent) {
    if let Some(tell) = UPDATER_TELL.get() {
        tell(event);
    }
}

/// `SPUUserUpdateChoiceSkip`, from Sparkle's SPUUserUpdateState.h.
const CHOICE_SKIP: isize = 0;

define_class!(
    /// Sends Sparkle's Install and Relaunch through the app's quit guard, and tells the app what
    /// its checks find.
    #[unsafe(super(NSObject))]
    #[name = "FlexdrumUpdaterDelegate"]
    struct UpdaterDelegate;

    unsafe impl NSObjectProtocol for UpdaterDelegate {}

    // SPUUpdaterDelegate's methods; Sparkle asks with respondsToSelector:, so the protocol need
    // not be declared.
    impl UpdaterDelegate {
        #[unsafe(method(updater:shouldPostponeRelaunchForUpdate:untilInvokingBlock:))]
        fn should_postpone_relaunch(
            &self,
            _updater: &AnyObject,
            _item: &AnyObject,
            install: &DynBlock<dyn Fn()>,
        ) -> Bool {
            if UPDATER_TELL.get().is_none() {
                return Bool::NO;
            }
            PENDING_INSTALL.with(|p| *p.borrow_mut() = Some(install.copy()));
            updater_tell(UpdaterEvent::Quit);
            Bool::YES
        }

        #[unsafe(method(updater:didFindValidUpdate:))]
        fn did_find_update(&self, _updater: &AnyObject, _item: &AnyObject) {
            updater_tell(UpdaterEvent::Found);
        }

        #[unsafe(method(updaterDidNotFindUpdate:))]
        fn did_not_find_update(&self, _updater: &AnyObject) {
            updater_tell(UpdaterEvent::NotFound);
        }

        #[unsafe(method(updater:userDidMakeChoice:forUpdate:state:))]
        fn user_made_choice(
            &self,
            _updater: &AnyObject,
            choice: isize,
            _item: &AnyObject,
            _state: &AnyObject,
        ) {
            if choice == CHOICE_SKIP {
                updater_tell(UpdaterEvent::NotFound);
            }
        }
    }
);

fn sparkle() -> Option<Retained<AnyObject>> {
    SPARKLE.with(|s| s.get().cloned())
}

pub const APPCAST: &str = "appcast.xml";

pub fn updater_start(_feed: &str, _public_key: &str, auto: bool, tell: fn(UpdaterEvent)) -> bool {
    if MainThreadMarker::new().is_none() || sparkle().is_some() {
        return sparkle().is_some();
    }
    let Some(frameworks) = NSBundle::mainBundle().privateFrameworksPath() else {
        return false;
    };
    let path = format!("{frameworks}/Sparkle.framework");
    let Some(bundle) = NSBundle::bundleWithPath(&NSString::from_str(&path)) else {
        return false;
    };
    // SAFETY: loading Sparkle runs only its own initializers; the framework is the one shipped
    // inside this signed app.
    if let Err(e) = unsafe { bundle.loadAndReturnError() } {
        log::warn!(
            "updates: could not load Sparkle: {}",
            e.localizedDescription()
        );
        return false;
    }
    let Some(class) = AnyClass::get(c"SPUStandardUpdaterController") else {
        log::warn!("updates: Sparkle has no SPUStandardUpdaterController");
        return false;
    };
    let _ = UPDATER_TELL.set(tell);
    // SAFETY: NSObject's plain `init` on a fresh allocation of this class.
    let delegate: Retained<UpdaterDelegate> = unsafe { msg_send![UpdaterDelegate::alloc(), init] };
    let none: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: the documented designated initializer of Sparkle 2's controller, on the main
    // thread; the updater delegate answers only the SPUUpdaterDelegate methods it defines, and a
    // nil user driver delegate is allowed.
    let controller: Option<Retained<AnyObject>> = unsafe {
        let alloc: objc2::rc::Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![alloc, initWithStartingUpdater: Bool::YES, updaterDelegate: &*delegate, userDriverDelegate: none]
    };
    let Some(controller) = controller else {
        log::warn!("updates: Sparkle did not start");
        return false;
    };
    // The updater holds its delegate weakly: keep ours for the life of the process.
    std::mem::forget(delegate);
    SPARKLE.with(|s| s.set(controller).ok());
    updater_set_auto(auto);
    true
}

pub fn updater_check() {
    if let Some(c) = sparkle() {
        let none: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: `checkForUpdates:` is the controller's menu action; any sender works.
        let _: () = unsafe { msg_send![&*c, checkForUpdates: none] };
    }
}

pub fn updater_set_auto(on: bool) {
    if let Some(c) = sparkle() {
        // SAFETY: `updater` is the controller's SPUUpdater; the property is a BOOL.
        unsafe {
            let updater: Option<Retained<AnyObject>> = msg_send![&*c, updater];
            if let Some(u) = updater {
                let _: () = msg_send![&*u, setAutomaticallyChecksForUpdates: Bool::new(on)];
            }
        }
    }
}

pub fn updater_install_now() -> bool {
    let Some(install) = PENDING_INSTALL.with(|p| p.borrow_mut().take()) else {
        return false;
    };
    // Sparkle's block resumes its installer, which then asks the app to quit and relaunches it.
    install.call(());
    true
}

pub fn updater_stop() {}

// The app for 3F scans: LaunchServices' default handler for both scan types, which the app
// bundle declares in CFBundleDocumentTypes (tools/build-universal.sh). The LS calls are
// deprecated since macOS 12 but still work, and NSWorkspace's replacement needs macOS 12.

/// ".fff" (the system's type) and ".3f" (declared by the app bundle).
const SCAN_TYPES: [&str; 2] = ["com.hasselblad.fff-raw-image", "org.flexdrum.3f-scan"];
/// kLSRolesAll: viewer, editor and shell.
const LS_ROLES_ALL: u32 = 0xFFFF_FFFF;

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSSetDefaultRoleHandlerForContentType(
        content_type: *const std::ffi::c_void,
        role: u32,
        handler: *const std::ffi::c_void,
    ) -> i32;
    fn LSCopyDefaultRoleHandlerForContentType(
        content_type: *const std::ffi::c_void,
        role: u32,
    ) -> *mut std::ffi::c_void;
}

/// The bundle id when the app runs from its bundle (not from `cargo run`).
fn bundle_id() -> Option<String> {
    NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|s| s.to_string())
}

/// The default handler's bundle id for one content type, if there is one.
fn scan_handler(uti: &str) -> Option<String> {
    let uti = NSString::from_str(uti);
    // SAFETY: NSString is toll-free bridged to CFString. The result follows the Copy rule, so
    // Retained takes over the one reference it holds.
    unsafe {
        let p = LSCopyDefaultRoleHandlerForContentType(Retained::as_ptr(&uti).cast(), LS_ROLES_ALL);
        Retained::<NSString>::from_raw(p.cast()).map(|s| s.to_string())
    }
}

pub fn opens_scans() -> Option<bool> {
    let me = bundle_id()?;
    Some(
        SCAN_TYPES
            .iter()
            .all(|t| scan_handler(t).is_some_and(|h| h.eq_ignore_ascii_case(&me))),
    )
}

pub fn open_scans_here() -> Result<super::ScanDefault, String> {
    let me = bundle_id().ok_or("Flexdrum does not run from its app bundle")?;
    let handler = NSString::from_str(&me);
    for t in SCAN_TYPES {
        let uti = NSString::from_str(t);
        // SAFETY: two valid NSStrings, bridged to CFString; LaunchServices copies them.
        let err = unsafe {
            LSSetDefaultRoleHandlerForContentType(
                Retained::as_ptr(&uti).cast(),
                LS_ROLES_ALL,
                Retained::as_ptr(&handler).cast(),
            )
        };
        if err != 0 {
            return Err(format!("LaunchServices error {err} for {t}"));
        }
    }
    Ok(super::ScanDefault::Set)
}

/// Inside the app's bundle; beside the program in a build without one.
pub fn host_program(exe: &std::path::Path, name: &str) -> std::path::PathBuf {
    let inside = exe.parent().and_then(|d| d.parent()).map(|contents| {
        contents
            .join("Helpers/Flexdrum Host.app/Contents/MacOS")
            .join(name)
    });
    inside
        .filter(|p| p.is_file())
        .unwrap_or_else(|| exe.with_file_name(name))
}

/// As an application of its own, so that macOS asks for the local network in its name.
pub fn host_command(path: &std::path::Path) -> std::process::Command {
    let bundle = path
        .ancestors()
        .nth(3)
        .filter(|b| b.extension().is_some_and(|e| e == "app"));
    match bundle {
        Some(b) => {
            let mut c = std::process::Command::new("open");
            // `-n`: an older copy that is about to end would count as the one that runs.
            c.args(["-n", "-g"]).arg(b);
            c
        }
        None => std::process::Command::new(path),
    }
}

pub fn tray_missing() -> bool {
    false
}
