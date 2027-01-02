use std::cell::OnceCell;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use objc2::MainThreadMarker;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{NSAlert, NSApplication, NSApplicationActivationPolicy, NSEventMask};
use objc2_foundation::{
    NSActivityOptions, NSDate, NSDefaultRunLoopMode, NSProcessInfo, NSString, ns_string,
};
use tray_icon::menu::{MenuEvent, MenuEventReceiver};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// The menu bar colors the icon itself.
pub const TEMPLATE_ICON: bool = true;
/// It would be text beside the icon.
pub const TITLE: Option<&str> = None;
/// A click opens the menu.
pub const CLICK_OPENS_APP: bool = false;

pub fn with_icon(b: TrayIconBuilder, icon: Icon) -> TrayIconBuilder {
    b.with_icon_templated(icon)
}

pub fn set_icon(tray: &TrayIcon, icon: Option<Icon>) -> tray_icon::Result<()> {
    tray.set_icon_templated(icon)
}

thread_local! {
    static AWAKE: OnceCell<Retained<ProtocolObject<dyn NSObjectProtocol>>> = const { OnceCell::new() };
}

fn app() -> Retained<NSApplication> {
    NSApplication::sharedApplication(MainThreadMarker::new().expect("runs on the main thread"))
}

pub fn init() {
    let app = app();
    // No Dock icon and no menus of its own.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.finishLaunching();
    // App Nap slows a program without windows down, and with it the scan that it sends. The
    // computer may still sleep while nobody uses the scanner.
    let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        ns_string!("Shares the scanner"),
    );
    AWAKE.with(|a| a.set(activity).ok());
}

/// Runs the app's events, which the icon and its menu need, until a click or `time` is over.
pub fn next_event(menu: &MenuEventReceiver, time: Duration) -> Option<MenuEvent> {
    autoreleasepool(|_| {
        let app = app();
        let mut until = NSDate::dateWithTimeIntervalSinceNow(time.as_secs_f64());
        loop {
            // SAFETY: a constant of the system.
            let mode = unsafe { NSDefaultRunLoopMode };
            let event = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&until),
                mode,
                true,
            );
            let Some(event) = event else { break };
            app.sendEvent(&event);
            // Only what is there already.
            until = NSDate::distantPast();
        }
    });
    menu.try_recv().ok()
}

pub fn tell(title: &str, text: &str) {
    let mtm = MainThreadMarker::new().expect("runs on the main thread");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(text));
    // `activate` needs macOS 14.
    #[allow(deprecated)]
    app().activateIgnoringOtherApps(true);
    alert.runModal();
}

/// This program is in `Flexdrum.app/Contents/Helpers/Flexdrum Host.app/Contents/MacOS`.
pub fn app_command(exe: &Path) -> Command {
    let mut c = Command::new("/usr/bin/open");
    match exe
        .ancestors()
        .skip(4)
        .find(|a| a.extension().is_some_and(|e| e == "app"))
    {
        Some(app) => c.arg(app),
        None => c.args(["-b", "org.flexdrum.app"]),
    };
    c
}
