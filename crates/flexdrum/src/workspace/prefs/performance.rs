//! The Performance pane of Settings: the performance profile and, under it, every setting it
//! sets (`crate::performance`). Changing one keeps it and shows the profile as Custom.

use gpui_kit::component::StyledExt;
use gpui_kit::*;

use crate::performance::{self, Level, Performance, Profile};
use crate::widgets::{segment, segmented};
use crate::workspace::Workspace;

/// One setting of the profile that lives nowhere else: its labels at Full and Reduced.
struct ProfileSetting {
    id: &'static str,
    title: &'static str,
    labels: [&'static str; 2],
    get: fn(&Performance) -> Level,
    set: fn(&mut Performance, Level),
    note: &'static str,
}

const PROFILE_SETTINGS: [ProfileSetting; 7] = [
    ProfileSetting {
        id: "working",
        title: "Working size",
        labels: ["2400 px", "1600 px"],
        get: |p| p.working_size,
        set: |p, l| p.working_size = l,
        note: "The copy of each scan the viewer develops, with its histogram and clipping; \
               drafts while dragging are half of it. 1600 px renders about twice as fast. \
               Applies to scans opened or scanned from now on.",
    },
    ProfileSetting {
        id: "tiles",
        title: "Zoom tiles",
        labels: ["96, ahead", "32"],
        get: |p| p.tile_cache,
        set: |p, l| p.tile_cache = l,
        note: "Full-resolution tiles kept when zoomed in (about 1 MB each), and whether the \
               tiles just outside the view are rendered ahead of a pan.",
    },
    ProfileSetting {
        id: "memory",
        title: "Scan memory",
        labels: ["1/8 of RAM", "1/16 of RAM"],
        get: |p| p.scan_memory,
        set: |p, l| p.scan_memory = l,
        note: "Full pixels of open scans kept in memory. Past it, saved scans viewed least \
               recently let theirs go and read them back from the file when shown again. Held \
               partial scans follow it from the next launch.",
    },
    ProfileSetting {
        id: "threads",
        title: "Threads",
        labels: ["All cores", "Half, background"],
        get: |p| p.threads,
        set: |p, l| p.threads = l,
        note: "The workers that develop, export and finish scans. Half, at background \
               priority, leaves room for the window and the system; the contact sheet runs in \
               the background too.",
    },
    ProfileSetting {
        id: "live",
        title: "Live scan",
        labels: ["10 a second", "4 a second"],
        get: |p| p.live_rate,
        set: |p, l| p.live_rate = l,
        note: "How often a scan in progress develops the rows that came in.",
    },
    ProfileSetting {
        id: "animation",
        title: "Animation",
        labels: ["Full", "Reduced"],
        get: |p| p.animation,
        set: |p, l| p.animation = l,
        note: "Full pulses the Scan button when a batch starts and, on Apple silicon, keeps \
               the live effects moving while another app is in front. Reduced holds the glow \
               still and pauses the effects in the background.",
    },
    ProfileSetting {
        id: "jpeg",
        title: "JPEG",
        labels: ["Optimized", "Streamed"],
        get: |p| p.jpeg,
        set: |p, l| p.jpeg = l,
        note: "Optimized tables make JPEG exports a few percent smaller, but the encoder holds \
               the whole picture (about 3 times its 8-bit size). Streamed writes it as it \
               renders.",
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
                    p.label(),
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
        let auto = match performance::auto(&m) {
            Level::Full => "Full",
            Level::Reduced => "Reduced",
        };
        let machine = format!(
            "{}, {}, {} cores",
            if m.arm { "Apple silicon" } else { "Intel" },
            m.ram
                .map_or("memory unknown".into(), |r| format!("{} GB", r >> 30)),
            m.cores
        );
        let profile_note = format!(
            "Auto chooses {auto} on this machine ({machine}): Reduced on Intel with 8 GB or \
             less, or 4 cores or fewer. Full is Flexdrum as it always ran. Changing a setting \
             below keeps it and makes the profile Custom."
        );

        let mut pane = div()
            .v_flex()
            .child(Self::pref_group("Profile", cx))
            .child(Self::pref_row(
                "Profile",
                profile,
                Some(Self::note(profile_note, cx)),
                cx,
            ))
            .child(Self::pref_group("What it sets", cx));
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
                        label,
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
            pane = pane.child(Self::pref_row(
                k.title,
                control,
                Some(Self::note(k.note, cx)),
                cx,
            ));
        }
        pane.child(Self::pref_row(
            "Effects quality",
            self.effects_quality_control(cx),
            Some(Self::note(
                "Reduced sets Light: no blurred glows, 30 fps (also in Viewer > Live scan).",
                cx,
            )),
            cx,
        ))
        .child(Self::pref_row(
            "Scan line",
            self.glow_line_switch(cx),
            Some(Self::note("Reduced turns the glow off.", cx)),
            cx,
        ))
        .child(Self::pref_row(
            "Preview color accuracy",
            self.view_accuracy_control(cx),
            Some(Self::note(
                "Both profiles set Standard, the faster one (also in Viewer > Color).",
                cx,
            )),
            cx,
        ))
    }
}
