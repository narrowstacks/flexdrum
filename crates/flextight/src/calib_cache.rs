//! Calibration reuse and the black-offset timer (docs/re/scanner-lifecycle.md §4.1, §4.2).
//!
//! FlexColor skips dark/white calibration when `ReuseBlackAndWhite` holds, and re-runs the ADC
//! black-offset calibration on a back-off timer that invalidates the cached data. Time comes from
//! a [`Clock`] so tests can move it.

use std::time::{Duration, Instant};

/// Monotonic time source, as an offset from an arbitrary start.
pub trait Clock: Send {
    fn now(&self) -> Duration;
    /// Waits `d`; a test clock moves itself forward instead.
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// The real clock.
pub struct SystemClock(Instant);

impl SystemClock {
    pub fn new() -> SystemClock {
        SystemClock(Instant::now())
    }
}

impl Default for SystemClock {
    fn default() -> SystemClock {
        SystemClock::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// What `ReuseBlackAndWhite` compares: take, dpi, adaptive light (and the model, which is fixed
/// per `Scanner`). Transmissive is included because the reflective path loads a fixed white.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalKey {
    pub take: u8,
    /// Window resolution in dpi x 10000, the value the scanner is given.
    pub resolution: u32,
    pub transmissive: bool,
    /// Adaptive light percentage. The driver does not apply adaptive light yet, so it is 0.
    pub adaptive: i16,
}

/// Cached calibration for one key. Gains are rebuilt per scan because the white target is a
/// per-request choice.
#[derive(Clone, Debug)]
pub struct CalData {
    pub key: CalKey,
    pub dark: Vec<i32>,
    pub white: Vec<f32>,
    pub integration: u32,
    pub shutter: u8,
    /// Clock reading when dark and white were measured (set by `CalCache::store`).
    pub taken: Duration,
}

/// Reuse policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CalPolicy {
    /// Calibrate on every scan instead of reusing (FlexColor reuses, so the default is false).
    pub calibrate_every_scan: bool,
    /// The cache is dropped when unused for longer than this: the 848 has no lamp calibration, so
    /// a cold lamp must not be trusted after a long pause.
    pub idle_limit: Duration,
}

impl Default for CalPolicy {
    fn default() -> CalPolicy {
        CalPolicy {
            calibrate_every_scan: false,
            idle_limit: Duration::from_secs(10 * 60),
        }
    }
}

/// One cached calibration, like FlexColor's single RAM snapshot.
#[derive(Default)]
pub struct CalCache {
    entry: Option<CalData>,
    last_used: Duration,
}

impl CalCache {
    /// Returns the cached data when it matches `key` and was used within the idle limit.
    pub fn lookup(&mut self, key: &CalKey, now: Duration, policy: &CalPolicy) -> Option<&CalData> {
        if policy.calibrate_every_scan {
            return None;
        }
        if now.saturating_sub(self.last_used) > policy.idle_limit {
            self.entry = None;
        }
        let hit = self.entry.as_ref().filter(|e| e.key == *key)?;
        self.last_used = now;
        Some(hit)
    }

    pub fn store(&mut self, mut data: CalData, now: Duration) {
        data.taken = now;
        self.entry = Some(data);
        self.last_used = now;
    }

    pub fn invalidate(&mut self) {
        self.entry = None;
    }

    pub fn is_empty(&self) -> bool {
        self.entry.is_none()
    }
}

/// `UpdateBlackOffset` timer 3: the first check always recalibrates, then the interval backs off
/// 1, 2, 4, 8, then 15 minutes.
#[derive(Default)]
pub struct BlackOffsetTimer {
    minutes: u32,
    deadline: Option<Duration>,
}

impl BlackOffsetTimer {
    /// True on the first call and whenever the timer has expired.
    pub fn due(&self, now: Duration) -> bool {
        self.deadline.is_none_or(|d| now >= d)
    }

    /// Records a recalibration at `now` and arms the next deadline (`n = min(15, n ? 2n : 1)`).
    pub fn refreshed(&mut self, now: Duration) {
        self.minutes = if self.minutes == 0 {
            1
        } else {
            (self.minutes * 2).min(15)
        };
        self.deadline = Some(now + Duration::from_secs(u64::from(self.minutes) * 60));
    }

    /// Current interval in minutes (0 before the first refresh).
    pub fn interval_minutes(&self) -> u32 {
        self.minutes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(take: u8) -> CalKey {
        CalKey {
            take,
            resolution: 8_000_000,
            transmissive: true,
            adaptive: 0,
        }
    }

    fn data(k: CalKey) -> CalData {
        CalData {
            key: k,
            dark: vec![1],
            white: vec![2.0],
            integration: 5,
            shutter: 0,
            taken: Duration::ZERO,
        }
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn key_must_match_every_field() {
        let p = CalPolicy::default();
        let mut c = CalCache::default();
        c.store(data(key(4)), secs(0));
        assert!(c.lookup(&key(4), secs(1), &p).is_some());
        assert!(c.lookup(&key(2), secs(2), &p).is_none());
        for other in [
            CalKey {
                resolution: 4_000_000,
                ..key(4)
            },
            CalKey {
                transmissive: false,
                ..key(4)
            },
            CalKey {
                adaptive: 10,
                ..key(4)
            },
        ] {
            assert!(c.lookup(&other, secs(3), &p).is_none());
        }
        assert!(c.lookup(&key(4), secs(4), &p).is_some());
    }

    #[test]
    fn idle_gap_drops_the_entry_but_use_extends_it() {
        let p = CalPolicy::default();
        let mut c = CalCache::default();
        c.store(data(key(4)), secs(0));
        // Each use within the limit renews it, so a long run of scans keeps the cache.
        assert!(c.lookup(&key(4), secs(500), &p).is_some());
        assert!(c.lookup(&key(4), secs(1000), &p).is_some());
        assert!(c.lookup(&key(4), secs(1000 + 601), &p).is_none());
        assert!(c.is_empty());
    }

    #[test]
    fn calibrate_every_scan_never_hits() {
        let p = CalPolicy {
            calibrate_every_scan: true,
            ..CalPolicy::default()
        };
        let mut c = CalCache::default();
        c.store(data(key(4)), secs(0));
        assert!(c.lookup(&key(4), secs(1), &p).is_none());
    }

    #[test]
    fn black_offset_schedule_is_1_2_4_8_15_minutes() {
        let mut t = BlackOffsetTimer::default();
        let mut now = secs(100);
        assert!(t.due(now), "first check always runs");
        let mut seen = Vec::new();
        for _ in 0..7 {
            t.refreshed(now);
            seen.push(t.interval_minutes());
            let wait = u64::from(t.interval_minutes()) * 60;
            assert!(!t.due(now + secs(wait - 1)));
            assert!(t.due(now + secs(wait)));
            now += secs(wait);
        }
        assert_eq!(seen, [1, 2, 4, 8, 15, 15, 15]);
    }
}
