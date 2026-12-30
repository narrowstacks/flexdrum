//! Bounded waits on the scanner. FlexColor resends a busy READ forever and polls for ready until
//! the user cancels (docs/re/scsi-commands.md §2); every loop here that waits on the scanner goes
//! through [`RetryPolicy::run`] instead, which backs off, checks for cancel and gives up at a
//! deadline.
//!
//! Only answers that say the scanner did nothing are retried: status BUSY, a DF status poll that
//! is not idle, and a READ payload starting `FF FF FF FF` ("line not ready"). A timeout is never
//! retried, since the command may have been carried out. Which commands may be resent at all is
//! in [`resend_safe`].

use std::time::Duration;

use crate::calib_cache::Clock;
use crate::scanner::Observer;
use crate::{Error, Result};

/// How a loop waits for the scanner: the first delay doubles up to `max` between attempts, and
/// the loop fails once `deadline` has passed since it started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    pub first: Duration,
    pub max: Duration,
    pub deadline: Duration,
}

/// Shortest deadline for busy READs, however fast the scan.
pub const BUSY_FLOOR: Duration = Duration::from_secs(10);
/// A busy READ fails after this many times the time the read should take.
pub const BUSY_FACTOR: u32 = 20;

impl RetryPolicy {
    /// Busy answers: 30 ms, doubling to 500 ms (FlexColor waits 2 ticks, about 33 ms, forever).
    pub fn busy(deadline: Duration) -> RetryPolicy {
        RetryPolicy {
            first: Duration::from_millis(30),
            max: Duration::from_millis(500),
            deadline,
        }
    }

    /// Ready polling at FlexColor's fixed 250 ms (`WaitUnitReady`).
    pub fn poll(deadline: Duration) -> RetryPolicy {
        RetryPolicy {
            first: Duration::from_millis(250),
            max: Duration::from_millis(250),
            deadline,
        }
    }

    /// The pause after failed attempt `n` (from 0).
    pub fn delay(&self, n: u32) -> Duration {
        self.first
            .checked_mul(1u32.checked_shl(n.min(31)).unwrap_or(u32::MAX))
            .unwrap_or(self.max)
            .min(self.max)
    }

    /// Calls `attempt` until it returns `Some`, sleeping on `clock` between tries. Fails with
    /// [`Error::Canceled`] when `obs` cancels (checked before every attempt) and [`Error::NotResponding`] past the deadline;
    /// errors from `attempt` end the loop as they are.
    pub fn run<T>(
        &self,
        clock: &dyn Clock,
        obs: &dyn Observer,
        what: &str,
        mut attempt: impl FnMut() -> Result<Option<T>>,
    ) -> Result<T> {
        let start = clock.now();
        let mut n = 0u32;
        loop {
            if obs.canceled() {
                return Err(Error::Canceled);
            }
            if let Some(t) = attempt()? {
                return Ok(t);
            }
            let waited = clock.now().saturating_sub(start);
            if waited >= self.deadline {
                return Err(Error::NotResponding(format!(
                    "{what}: still busy after {:.1} s",
                    waited.as_secs_f32()
                )));
            }
            clock.sleep(self.delay(n).min(self.deadline - waited));
            n = n.saturating_add(1);
        }
    }
}

/// Deadline for a busy READ of `lines` raw lines of `samples` samples: [`BUSY_FACTOR`] times
/// the time the scanner should need (integration in microseconds per line plus the transfer),
/// at least [`BUSY_FLOOR`]. Real busy times are unknown until bring-up logs them.
pub fn read_deadline(lines: u32, integration_us: u32, samples: usize) -> Duration {
    let expected = crate::sim::timing::read(lines, integration_us, samples as u32);
    (expected * BUSY_FACTOR).max(BUSY_FLOOR)
}

/// Commands that may be sent again after a BUSY answer: they only read, or (READ) a busy answer
/// delivered no data. Everything else changes scanner state (SCAN, STOP, SCAN MODE, SET WINDOW,
/// motor moves, register writes, downloads, boot) and is sent once; FlexColor's own retries of
/// MODE SELECT, flash commands and FPGA downloads are not used by Flexdrum.
pub fn resend_safe(opcode: u8) -> bool {
    matches!(
        opcode,
        0x12 // INQUIRY
            | 0x28 // READ(10), only after a busy answer
            | 0x3C // READ BUFFER
            | 0x4D // LOG SENSE(10)
            | 0x5A // MODE SENSE(10)
            | 0xDF // vendor status
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A clock that only moves when slept on, recording every sleep.
    #[derive(Default)]
    struct FakeClock {
        now: Mutex<Duration>,
        sleeps: Mutex<Vec<Duration>>,
    }

    impl Clock for FakeClock {
        fn now(&self) -> Duration {
            *self.now.lock().unwrap()
        }
        fn sleep(&self, d: Duration) {
            *self.now.lock().unwrap() += d;
            self.sleeps.lock().unwrap().push(d);
        }
    }

    struct CancelAfter(std::cell::Cell<u32>);

    impl Observer for CancelAfter {
        fn canceled(&self) -> bool {
            let n = self.0.get();
            self.0.set(n.saturating_sub(1));
            n == 0
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn busy_backoff_doubles_from_30_ms_to_500_ms() {
        let p = RetryPolicy::busy(Duration::from_secs(10));
        let d: Vec<Duration> = (0..7).map(|n| p.delay(n)).collect();
        assert_eq!(
            d,
            [ms(30), ms(60), ms(120), ms(240), ms(480), ms(500), ms(500)]
        );
        assert_eq!(p.delay(u32::MAX), ms(500));
        assert_eq!(RetryPolicy::poll(BUSY_FLOOR).delay(9), ms(250));
    }

    #[test]
    fn gives_up_at_the_deadline_on_the_injected_clock() {
        let clock = FakeClock::default();
        let p = RetryPolicy::busy(Duration::from_secs(2));
        let mut tries = 0;
        let r: Result<()> = p.run(&clock, &(), "reading lines", || {
            tries += 1;
            Ok(None)
        });
        let Err(Error::NotResponding(m)) = r else {
            panic!("{r:?}")
        };
        assert!(m.contains("reading lines") && m.contains("2.0 s"), "{m}");
        // 30+60+120+240+480 = 930 ms, then 500 ms steps; the last sleep is cut to the deadline.
        let sleeps = clock.sleeps.lock().unwrap().clone();
        assert_eq!(sleeps.iter().sum::<Duration>(), Duration::from_secs(2));
        assert_eq!(
            sleeps,
            [
                ms(30),
                ms(60),
                ms(120),
                ms(240),
                ms(480),
                ms(500),
                ms(500),
                ms(70)
            ]
        );
        assert_eq!(tries, sleeps.len() + 1);
    }

    #[test]
    fn returns_as_soon_as_an_attempt_succeeds() {
        let clock = FakeClock::default();
        let mut left = 3;
        let v = RetryPolicy::busy(Duration::from_secs(5))
            .run(&clock, &(), "x", || {
                left -= 1;
                Ok((left == 0).then_some(7))
            })
            .unwrap();
        assert_eq!(v, 7);
        assert_eq!(clock.now(), ms(90));
    }

    #[test]
    fn cancel_and_errors_end_the_loop() {
        let clock = FakeClock::default();
        let p = RetryPolicy::busy(Duration::from_secs(60));
        let r: Result<()> = p.run(&clock, &CancelAfter(std::cell::Cell::new(2)), "x", || {
            Ok(None)
        });
        assert!(matches!(r, Err(Error::Canceled)), "{r:?}");
        assert_eq!(clock.sleeps.lock().unwrap().len(), 2);
        // Canceled before the first attempt: nothing is sent.
        let mut tries = 0;
        let r: Result<()> = p.run(&clock, &CancelAfter(std::cell::Cell::new(0)), "x", || {
            tries += 1;
            Ok(None)
        });
        assert!(matches!(r, Err(Error::Canceled)) && tries == 0);
        let r: Result<()> = p.run(&clock, &(), "x", || Err(Error::Disconnected("gone".into())));
        assert!(matches!(r, Err(Error::Disconnected(_))));
    }

    #[test]
    fn read_deadline_scales_with_the_line_time() {
        assert_eq!(read_deadline(1, 0, 100), BUSY_FLOOR);
        // 20 lines at a quarter second each: 5 s expected, so 100 s.
        let slow = read_deadline(20, 250_000, 3 * 8000);
        assert!(
            slow > Duration::from_secs(100) && slow < Duration::from_secs(105),
            "{slow:?}"
        );
    }

    #[test]
    fn only_read_only_commands_are_resent() {
        for op in [0x12, 0x28, 0x4D, 0x5A, 0xDF] {
            assert!(resend_safe(op));
        }
        for op in [
            0x1B, 0x24, 0x2A, 0x3B, 0x55, 0xD0, 0xD8, 0xDB, 0xE0, 0xE4, 0xEE, 0xF0,
        ] {
            assert!(!resend_safe(op), "{op:#04x}");
        }
    }
}
