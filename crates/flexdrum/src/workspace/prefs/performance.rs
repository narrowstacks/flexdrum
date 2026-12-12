//! The Performance pane of Settings: the performance profile and, under it, every setting it
//! sets (`crate::performance`). Changing one keeps it and shows the profile as Custom.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use crate::performance::{self, Level, Performance, Profile};
use crate::t;
use crate::widgets::{segment, segmented};
use crate::workspace::Workspace;

/// One setting of the profile that lives nowhere else: its labels at Full and Reduced.
struct ProfileSetting {
    id: &'static str,
    title: fn() -> String,
    labels: [fn() -> String; 2],
    get: fn(&Performance) -> Level,
    set: fn(&mut Performance, Level),
    /// The setting's info card.
    info: fn() -> String,
}

const PROFILE_SETTINGS: [ProfileSetting; 7] = [
    ProfileSetting {
        id: "working",
        title: || t!("prefs-performance-working"),
        labels: [
            || t!("prefs-performance-working-full"),
            || t!("prefs-performance-working-reduced"),
        ],
        get: |p| p.working_size,
        set: |p, l| p.working_size = l,
        info: || t!("prefs-performance-working", "info"),
    },
    ProfileSetting {
        id: "tiles",
        title: || t!("prefs-performance-tiles"),
        labels: [
            || t!("prefs-performance-tiles-full"),
            || t!("prefs-performance-tiles-reduced"),
        ],
        get: |p| p.tile_cache,
        set: |p, l| p.tile_cache = l,
        info: || t!("prefs-performance-tiles", "info"),
    },
    ProfileSetting {
        id: "memory",
        title: || t!("prefs-performance-memory"),
        labels: [
            || t!("prefs-performance-memory-full"),
            || t!("prefs-performance-memory-reduced"),
        ],
        get: |p| p.scan_memory,
        set: |p, l| p.scan_memory = l,
        info: || t!("prefs-performance-memory", "info"),
    },
    ProfileSetting {
        id: "threads",
        title: || t!("prefs-performance-threads"),
        labels: [
            || t!("prefs-performance-threads-full"),
            || t!("prefs-performance-threads-reduced"),
        ],
        get: |p| p.threads,
        set: |p, l| p.threads = l,
        info: || t!("prefs-performance-threads", "info"),
    },
    ProfileSetting {
        id: "live",
        title: || t!("prefs-performance-live"),
        labels: [
            || t!("prefs-performance-live-full"),
            || t!("prefs-performance-live-reduced"),
        ],
        get: |p| p.live_rate,
        set: |p, l| p.live_rate = l,
        info: || t!("prefs-performance-live", "info"),
    },
    ProfileSetting {
        id: "animation",
        title: || t!("prefs-performance-animation"),
        labels: [
            || t!("prefs-performance-animation-full"),
            || t!("prefs-performance-animation-reduced"),
        ],
        get: |p| p.animation,
        set: |p, l| p.animation = l,
        info: || t!("prefs-performance-animation", "info"),
    },
    ProfileSetting {
        id: "jpeg",
        title: || t!("prefs-performance-jpeg"),
        labels: [
            || t!("prefs-performance-jpeg-full"),
            || t!("prefs-performance-jpeg-reduced"),
        ],
        get: |p| p.jpeg,
        set: |p, l| p.jpeg = l,
        info: || t!("prefs-performance-jpeg", "info"),
    },
];

impl Workspace {
    pub(super) fn performance_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let current = self.settings.performance.profile;
        let mut profile = segmented(cx);
        let shown = Profile::CHOICES
            .into_iter()
            .chain((current == Profile::Custom).then_some(Profile::Custom));
        for p in shown {
            let custom = p == Profile::Custom;
            profile = profile.child(
                segment(
                    SharedString::from(format!("pref-profile-{}", p.label().to_lowercase())),
                    &profile_name(p),
                    None,
                    current == p,
                    custom,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if custom {
                        return;
                    }
                    performance::pick(&mut this.settings, p, &this.machine);
                    // A fresh choice gets a fresh chance at full effects.
                    this.fx_throttled = false;
                    this.save_settings(cx);
                    this.ensure_live_ticker(cx);
                })),
            );
        }
        let m = self.machine;
        let auto = profile_name(match performance::auto(&m) {
            Level::Full => Profile::Full,
            Level::Reduced => Profile::Reduced,
        });
        let chip = if m.arm {
            t!("prefs-performance-apple-silicon")
        } else {
            t!("prefs-performance-intel")
        };
        let memory = match m.ram {
            Some(r) => {
                let gb = r >> 30;
                t!("prefs-performance-memory-gb", gb = gb)
            }
            None => t!("prefs-performance-memory-unknown"),
        };
        let machine = t!(
            "prefs-performance-machine",
            chip = chip,
            memory = memory,
            cores = m.cores
        );
        let profile_note = t!(
            "prefs-performance-profile-note",
            auto = auto,
            machine = machine
        );

        let mut pane = div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-performance-group-profile"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-performance-profile"),
                Some(t!("prefs-performance-profile", "info")),
                profile,
                Some(Self::note(profile_note, cx)),
                cx,
            ))
            .child(Self::pref_group(
                &t!("prefs-performance-group-what-it-sets"),
                cx,
            ));
        for k in &PROFILE_SETTINGS {
            let mut control = segmented(cx);
            for (level, label) in Level::ALL.into_iter().zip(k.labels) {
                let set = k.set;
                control = control.child(
                    segment(
                        SharedString::from(format!(
                            "pref-perf-{}-{}",
                            k.id,
                            format!("{level:?}").to_lowercase()
                        )),
                        &label(),
                        None,
                        (k.get)(&self.settings.performance) == level,
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        set(&mut this.settings.performance, level);
                        this.save_settings(cx);
                        this.ensure_live_ticker(cx);
                    })),
                );
            }
            pane = pane.child(Self::pref_row_info(
                &(k.title)(),
                Some((k.info)()),
                control,
                None,
                cx,
            ));
        }
        pane.child(Self::pref_row_info(
            &t!("prefs-performance-effects-quality"),
            Some(t!("prefs-performance-effects-quality", "info")),
            self.effects_quality_control(cx),
            None,
            cx,
        ))
        .child(Self::pref_row_info(
            &t!("prefs-performance-scan-line"),
            Some(t!("prefs-performance-scan-line", "info")),
            self.glow_line_switch(cx),
            None,
            cx,
        ))
        .child(Self::pref_row_info(
            &t!("prefs-performance-preview-color-accuracy"),
            Some(t!("prefs-performance-preview-color-accuracy", "info")),
            self.view_accuracy_control(cx),
            None,
            cx,
        ))
    }
}

/// A performance profile's name in Settings.
fn profile_name(p: Profile) -> String {
    match p {
        Profile::Auto => t!("prefs-performance-profile-auto"),
        Profile::Full => t!("prefs-performance-profile-full"),
        Profile::Reduced => t!("prefs-performance-profile-reduced"),
        Profile::Custom => t!("prefs-performance-profile-custom"),
    }
}
