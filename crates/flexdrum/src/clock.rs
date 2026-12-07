//! The app's wall clock. An event (a scan finished, an export started, a window action) reads it
//! once and passes the value down, so a scan's file name, log line, library row and 3F header
//! carry one time. Everything below the event takes a [`Now`] instead of reading the clock.

use chrono::{DateTime, Local};

/// The local time of one event.
pub type Now = DateTime<Local>;

/// The time of an event that is starting. Only outermost callers use this.
pub fn now() -> Now {
    Local::now()
}

/// The 3F header's UTC time for `now`.
pub fn header_time(now: Now) -> flexdrum_imaging::document::DateTime {
    flexdrum_imaging::document::DateTime::from_unix(now.timestamp())
}
