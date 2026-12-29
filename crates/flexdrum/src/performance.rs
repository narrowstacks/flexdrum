//! The performance profile (Auto, Full, Reduced): one setting that makes Flexdrum lighter on
//! older and low-end computers, and the settings it sets. Each is a setting of its own the user can
//! still change; changing one after picking a profile keeps that change and shows the profile
//! as Custom.
//!
//! Auto picks Reduced on an Intel machine with 8 GB or less, or 4 cores or fewer, and Full
//! everywhere else ([`auto`]), from the facts `platform::machine` reports once at startup. Full
//! is the app as it always ran. Reduced, setting by setting:
//!
//! - working size: the view's working copy at 1600 px instead of 2400, drafts half that;
//! - tile cache: 32 full-resolution tiles kept instead of 96, no prefetch ring, and no
//!   whole-scan dust repair ahead of a zoom (the fit view keeps its own repair);
//! - scan memory: a sixteenth of RAM for full pixels kept resident instead of an eighth;
//! - threads: half the cores in the worker pool, all at background priority, and long jobs
//!   the user need not wait for (the contact sheet) at background priority too;
//! - live view: at most 4 live renders a second instead of 10;
//! - animation: no Scan button pulse, and no decorative animation while the window is not key;
//! - JPEG: the standard Huffman tables, streamed, instead of tables made for the picture (which
//!   hold the whole picture in the encoder);
//! - and the existing settings: light live effects, no glow around the scan line, the standard
//!   preview color accuracy.

use std::num::NonZeroUsize;
use std::time::Duration;

use flexdrum_imaging::icc::ViewAccuracy;

use crate::memory_budget::Budget;
use crate::platform::Machine;
use crate::workspace::{AppSettings, EffectsQuality};

/// The profile chosen in Settings > Application.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Profile {
    /// Reduced or Full by the machine ([`auto`]).
    #[default]
    Auto,
    Full,
    Reduced,
    /// One of its settings was changed after a profile was picked: they are the user's.
    Custom,
}

impl Profile {
    /// The profiles the user picks (Custom comes from changing one of its settings).
    pub(crate) const CHOICES: [Profile; 3] = [Profile::Auto, Profile::Full, Profile::Reduced];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Profile::Auto => "Auto",
            Profile::Full => "Full",
            Profile::Reduced => "Reduced",
            Profile::Custom => "Custom",
        }
    }

    /// The level this profile sets each of its settings to on `m`; None for Custom.
    fn level(self, m: &Machine) -> Option<Level> {
        match self {
            Profile::Auto => Some(auto(m)),
            Profile::Full => Some(Level::Full),
            Profile::Reduced => Some(Level::Reduced),
            Profile::Custom => None,
        }
    }
}

/// Where a profile setting is: as the app always ran, or lighter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Level {
    #[default]
    Full,
    Reduced,
}

impl Level {
    pub(crate) const ALL: [Level; 2] = [Level::Full, Level::Reduced];
}

/// Auto's choice for a machine: Reduced on Intel with 8 GB or less (or memory unknown), or 4
/// cores or fewer; Full on Apple silicon and larger Intel machines.
pub(crate) fn auto(m: &Machine) -> Level {
    const SMALL_RAM: u64 = 8 << 30;
    const FEW_CORES: usize = 4;
    let small = m.ram.is_none_or(|r| r <= SMALL_RAM) || m.cores <= FEW_CORES;
    if !m.arm && small {
        Level::Reduced
    } else {
        Level::Full
    }
}

/// The profile and the settings it sets that live nowhere else (the effects and the preview
/// color accuracy are settings of their own). Each one's values are read here and nowhere else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Performance {
    pub profile: Profile,
    /// The long side of the working copy the viewer renders, histograms and clip maps read.
    pub working_size: Level,
    /// Full-resolution tiles kept, and the ring around the view rendered ahead.
    pub tile_cache: Level,
    /// The share of memory for full pixels kept resident (`memory_budget`).
    pub scan_memory: Level,
    /// The worker pool's size and priority.
    pub threads: Level,
    /// How often the live scan develops the rows that came in.
    pub live_rate: Level,
    /// The Scan button's pulse, and decorative animation while the window is not key.
    pub animation: Level,
    /// JPEG Huffman tables made for the picture, or the standard ones streamed.
    pub jpeg: Level,
}

impl Performance {
    /// Long side of the working copy, pixels.
    pub(crate) fn working_side(&self) -> usize {
        match self.working_size {
            Level::Full => 2400,
            Level::Reduced => 1600,
        }
    }

    /// Long side of the draft a slider drag renders: half the working copy (4x fewer pixels).
    pub(crate) fn draft_side(&self) -> usize {
        self.working_side() / 2
    }

    /// Full-resolution tiles kept per document (about 1 MB each); those in view stay when
    /// there are more.
    pub(crate) fn tiles_kept(&self) -> usize {
        match self.tile_cache {
            Level::Full => 96,
            Level::Reduced => 32,
        }
    }

    /// Tiles in a ring around the view are rendered ahead, in the background.
    pub(crate) fn prefetch_tiles(&self) -> bool {
        self.tile_cache == Level::Full
    }

    /// The whole scan's dust repair is made in the background once a dust setting renders, so
    /// zooming in does not wait for it and the fit view shows that repair (`full_dust`).
    pub(crate) fn prepare_full_dust(&self) -> bool {
        self.tile_cache == Level::Full
    }

    /// The worker pool on `m`: how many threads work on one call at once, and whether its
    /// workers run everything at background priority.
    pub(crate) fn pool(&self, m: &Machine) -> (NonZeroUsize, bool) {
        let (n, all_background) = match self.threads {
            Level::Full => (m.cores, false),
            Level::Reduced => (m.cores / 2, true),
        };
        (
            NonZeroUsize::new(n).unwrap_or(NonZeroUsize::MIN),
            all_background,
        )
    }

    /// Runs `f`, a long job the user started but need not wait for (the contact sheet): at
    /// background priority under Reduced threads, as the user's own work otherwise.
    pub(crate) fn long_job<R>(&self, f: impl FnOnce() -> R) -> R {
        match self.threads {
            Level::Full => f(),
            Level::Reduced => flexdrum_pool::background(f),
        }
    }

    /// The shortest time between two live scan renders; rows that arrive meanwhile wait for
    /// the next. Full renders as often as the rows come.
    pub(crate) fn live_refresh(&self) -> Duration {
        match self.live_rate {
            Level::Full => crate::session::LIVE_INTERVAL,
            Level::Reduced => Duration::from_millis(250),
        }
    }

    /// How many times the Scan button's glow pulses when a batch starts (none: it holds still).
    pub(crate) fn pulse_cycles(&self) -> u32 {
        match self.animation {
            Level::Full => 3,
            Level::Reduced => 0,
        }
    }

    /// Decorative animation (the live effects) runs while another app is in front, on `m`:
    /// under Full on Apple silicon only (an Intel Mac's GPU would redraw the whole window for
    /// effects nobody watches), never under Reduced.
    pub(crate) fn animates_in_background(&self, m: &Machine) -> bool {
        self.animation == Level::Full && m.arm
    }

    /// JPEG exports get Huffman tables made for the picture (`ExportOptions::optimize_jpeg`).
    pub(crate) fn optimize_jpeg(&self) -> bool {
        self.jpeg == Level::Full
    }
}

/// At startup, once the settings are read: sets the profile settings of `s` (Auto chooses on
/// `m`), sizes the worker pool, says in the log which profile runs on which machine (for bug
/// reports), and returns the memory budget.
pub(crate) fn start(s: &mut AppSettings, m: &Machine) -> Budget {
    settle(s, m);
    log::info!("performance: {:?} on {m:?}", s.performance);
    apply(&s.performance, m)
}

/// After a setting changed: the profile turns Custom if one of its settings moved off it, and
/// the worker pool and the memory budget (returned) follow the settings.
pub(crate) fn changed(s: &mut AppSettings, m: &Machine) -> Budget {
    note_change(s, m);
    apply(&s.performance, m)
}

/// Sizes the worker pool as `p` says on `m`, with the platform's thread priority, and returns
/// the memory budget.
fn apply(p: &Performance, m: &Machine) -> Budget {
    let (threads, all_background) = p.pool(m);
    flexdrum_pool::configure(
        Some(threads),
        all_background,
        crate::platform::set_thread_background,
    );
    Budget::new(m.ram, p.scan_memory)
}

/// Every setting a profile sets: its own, then the effects quality, the scan line glow and the
/// preview color accuracy.
type Values = (Performance, EffectsQuality, bool, ViewAccuracy);

/// What `level` sets each profile setting to (the profile itself left as Custom).
fn preset(level: Level) -> Values {
    let full = level == Level::Full;
    let own = Performance {
        profile: Profile::Custom,
        working_size: level,
        tile_cache: level,
        scan_memory: level,
        threads: level,
        live_rate: level,
        animation: level,
        jpeg: level,
    };
    let quality = if full {
        EffectsQuality::Auto
    } else {
        EffectsQuality::Light
    };
    (own, quality, full, ViewAccuracy::Standard)
}

/// The profile settings' values in `s` (the profile itself as Custom), to compare with a
/// [`preset`].
fn values(s: &AppSettings) -> Values {
    let own = Performance {
        profile: Profile::Custom,
        ..s.performance
    };
    (own, s.effects_quality, s.glow_line, s.view_accuracy)
}

/// The profile settings of `s` are those `level` sets.
fn follows(level: Level, s: &AppSettings) -> bool {
    values(s) == preset(level)
}

/// Sets the profile settings of `s` to its profile's on `m` (Auto chooses on this machine);
/// Custom keeps them. Run once the settings are read.
fn settle(s: &mut AppSettings, m: &Machine) {
    let profile = s.performance.profile;
    if let Some(level) = profile.level(m) {
        let (own, quality, glow, accuracy) = preset(level);
        s.performance = Performance { profile, ..own };
        s.effects_quality = quality;
        s.glow_line = glow;
        s.view_accuracy = accuracy;
    }
}

/// The user picks `profile`: its settings replace the user's.
pub fn pick(s: &mut AppSettings, profile: Profile, m: &Machine) {
    s.performance.profile = profile;
    settle(s, m);
}

/// After a setting changed: a profile setting no longer at its profile's value makes the
/// profile Custom.
fn note_change(s: &mut AppSettings, m: &Machine) {
    if let Some(level) = s.performance.profile.level(m)
        && !follows(level, s)
    {
        s.performance.profile = Profile::Custom;
    }
}

/// A settings file from before the profile: Auto when its profile settings are Full's (the app
/// as it ran), else Custom, so settings the user changed are kept.
pub(crate) fn migrate(s: &mut AppSettings) {
    s.performance = Performance::default();
    if !follows(Level::Full, s) {
        s.performance.profile = Profile::Custom;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn machine(ram_gb: Option<u64>, cores: usize, arm: bool) -> Machine {
        Machine {
            ram: ram_gb.map(|g| g * GB),
            cores,
            arm,
        }
    }

    #[test]
    fn auto_reduces_small_or_few_core_intel_machines_only() {
        use Level::{Full, Reduced};
        for (ram, cores, arm, want) in [
            // Big Sur iMacs: 8 GB, 4 cores; 4 GB; 16 GB but 4 cores; 8 GB with 8 threads.
            (Some(8), 4, false, Reduced),
            (Some(4), 2, false, Reduced),
            (Some(16), 4, false, Reduced),
            (Some(8), 8, false, Reduced),
            (None, 8, false, Reduced),
            // A larger Intel machine.
            (Some(16), 8, false, Full),
            (Some(32), 12, false, Full),
            // Apple silicon, however small.
            (Some(8), 8, true, Full),
            (Some(8), 4, true, Full),
            (None, 2, true, Full),
        ] {
            let m = machine(ram, cores, arm);
            assert_eq!(auto(&m), want, "{m:?}");
            assert_eq!(Profile::Auto.level(&m), Some(want));
        }
    }

    #[test]
    fn full_is_the_app_as_it_ran_and_reduced_is_lighter_in_every_setting() {
        let m = machine(Some(8), 4, false);
        let full = Performance::default();
        assert_eq!(full.working_side(), 2400);
        assert_eq!(full.draft_side(), 1200);
        assert_eq!((full.tiles_kept(), full.prefetch_tiles()), (96, true));
        assert_eq!(full.pool(&m), (NonZeroUsize::new(4).unwrap(), false));
        assert_eq!(full.live_refresh(), crate::session::LIVE_INTERVAL);
        assert_eq!(full.pulse_cycles(), 3);
        assert!(!full.animates_in_background(&m));
        assert!(full.animates_in_background(&machine(Some(8), 8, true)));
        assert!(full.optimize_jpeg());

        let mut s = AppSettings::default();
        pick(&mut s, Profile::Reduced, &m);
        let r = s.performance;
        assert_eq!(r.profile, Profile::Reduced);
        assert_eq!((r.working_side(), r.draft_side()), (1600, 800));
        assert_eq!((r.tiles_kept(), r.prefetch_tiles()), (32, false));
        assert_eq!(r.pool(&m), (NonZeroUsize::new(2).unwrap(), true));
        assert_eq!(r.pool(&machine(None, 1, false)).0, NonZeroUsize::MIN);
        assert_eq!(r.live_refresh(), Duration::from_millis(250));
        assert_eq!(r.pulse_cycles(), 0);
        assert!(!r.animates_in_background(&machine(Some(8), 8, true)));
        assert!(!r.optimize_jpeg());
        assert_eq!(s.effects_quality, EffectsQuality::Light);
        assert!(!s.glow_line);
        assert_eq!(s.view_accuracy, ViewAccuracy::Standard);

        // Full puts back exactly the defaults: the app as it ran before the profile.
        pick(&mut s, Profile::Full, &m);
        let d = AppSettings::default();
        assert_eq!(values(&s), values(&d));
        assert_eq!(s.performance.profile, Profile::Full);
    }

    #[test]
    fn a_setting_changed_after_a_profile_is_kept_and_the_profile_shows_custom() {
        let m = machine(Some(8), 4, false);
        let mut s = AppSettings::default();
        pick(&mut s, Profile::Reduced, &m);
        // A setting the profile does not set leaves it alone.
        s.show_grid = true;
        note_change(&mut s, &m);
        assert_eq!(s.performance.profile, Profile::Reduced);
        // One it sets makes it Custom, and the change stays when the settings are read again.
        s.performance.working_size = Level::Full;
        note_change(&mut s, &m);
        assert_eq!(s.performance.profile, Profile::Custom);
        settle(&mut s, &m);
        assert_eq!(s.performance.working_side(), 2400);
        assert_eq!(s.performance.threads, Level::Reduced);
        // So does one that is a setting of its own elsewhere.
        pick(&mut s, Profile::Auto, &m);
        assert_eq!(s.performance.working_side(), 1600, "Auto is Reduced here");
        s.glow_line = true;
        note_change(&mut s, &m);
        assert_eq!(s.performance.profile, Profile::Custom);
    }

    #[test]
    fn auto_follows_the_machine_it_runs_on() {
        let mut s = AppSettings::default();
        assert_eq!(s.performance.profile, Profile::Auto);
        settle(&mut s, &machine(Some(8), 4, false));
        assert_eq!(s.performance.working_size, Level::Reduced);
        settle(&mut s, &machine(Some(16), 10, true));
        assert_eq!(s.performance.working_size, Level::Full);
        assert_eq!(s.performance.profile, Profile::Auto);
    }

    #[test]
    fn a_file_from_before_the_profile_keeps_the_users_settings() {
        let mut s: AppSettings = serde_json::from_str(r#"{"collapsed": []}"#).unwrap();
        migrate(&mut s);
        assert_eq!(s.performance.profile, Profile::Auto);
        let mut s: AppSettings =
            serde_json::from_str(r#"{"collapsed": [], "glow_line": false}"#).unwrap();
        migrate(&mut s);
        assert_eq!(s.performance.profile, Profile::Custom);
        settle(&mut s, &machine(Some(16), 10, true));
        assert!(!s.glow_line);
    }
}
