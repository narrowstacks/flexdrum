//! The scanner's own usage log and service record, and FlexColor's preventive-maintenance rule
//! (docs/re/scsi-commands.md §2.4). Both are only read: FlexColor rewrites an invalid service
//! record when it connects (`ResetServiceValues`), Flexdrum never does.

/// LOG SENSE page with the usage counters (`CLogPageInfo`).
pub const LOG_PAGE: u8 = 0x30;
/// Bytes FlexColor asks for: a 4-byte header and twelve LE32 counters.
pub const LOG_LEN: u16 = 0x34;
/// NVRAM address of the service record's first byte (`ReadServiceValues` 0x3986d0).
pub const SERVICE_ADDR: u8 = 4;
/// Service record size: four LE32 scan counts, day, month, LE16 year, LE16 postponed days.
pub const SERVICE_LEN: usize = 22;

/// Scans in one service interval: Imacon's "every 25,000 scans or every 12 months", or 15,000
/// with a feeder. FlexColor weighs feeder scans 5/3 so both reach 100 %.
pub const SERVICE_SCANS: u32 = 25_000;
pub const SERVICE_FEEDER_SCANS: u32 = 15_000;
/// Days between services (`PreventiveMaintenanceServiceDateExpiredWarning` 0x4aa3a).
pub const SERVICE_DAYS: i64 = 365;

fn le32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

/// LOG SENSE page 0x30, the counters the scanner keeps itself. Times are raw: FlexColor shows
/// them without a unit, and the unit is not confirmed on hardware yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsageLog {
    /// Light on while scanning film ("Transm. light on" in FlexColor).
    pub transmission_time: u32,
    /// Light on while scanning reflective originals ("Reflective light on").
    pub reflective_time: u32,
    pub transmission_scans: u32,
    pub reflective_scans: u32,
    pub power_ups: u32,
    pub power_on_time: u32,
    pub flatbed_transmission_time: u32,
    pub flatbed_reflective_time: u32,
    pub flatbed_transmission_scans: u32,
    pub flatbed_reflective_scans: u32,
    pub frame_feeder_scans: u32,
    pub slide_feeder_scans: u32,
}

impl UsageLog {
    /// Field offsets from the `CLogPageInfo` getters (0x32fd7a..0x32ff48). FlexColor ignores the
    /// header (bytes 0..3).
    pub fn parse(b: &[u8]) -> crate::Result<UsageLog> {
        if b.len() < LOG_LEN as usize {
            return Err(crate::Error::Protocol(format!(
                "usage log too short ({} < {LOG_LEN})",
                b.len()
            )));
        }
        let f = |i: usize| le32(b, 4 + 4 * i);
        Ok(UsageLog {
            transmission_time: f(0),
            reflective_time: f(1),
            transmission_scans: f(2),
            reflective_scans: f(3),
            power_ups: f(4),
            power_on_time: f(5),
            flatbed_transmission_time: f(6),
            flatbed_reflective_time: f(7),
            flatbed_transmission_scans: f(8),
            flatbed_reflective_scans: f(9),
            frame_feeder_scans: f(10),
            slide_feeder_scans: f(11),
        })
    }

    /// The page as the scanner sends it, with a SCSI log page header (simulator, tests).
    pub fn encode(&self) -> [u8; LOG_LEN as usize] {
        let mut b = [0u8; LOG_LEN as usize];
        b[0] = LOG_PAGE;
        b[3] = (LOG_LEN - 4) as u8;
        let fields = [
            self.transmission_time,
            self.reflective_time,
            self.transmission_scans,
            self.reflective_scans,
            self.power_ups,
            self.power_on_time,
            self.flatbed_transmission_time,
            self.flatbed_reflective_time,
            self.flatbed_transmission_scans,
            self.flatbed_reflective_scans,
            self.frame_feeder_scans,
            self.slide_feeder_scans,
        ];
        for (i, v) in fields.iter().enumerate() {
            b[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        b
    }
}

/// A calendar date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// Days since 1970-01-01 (proleptic Gregorian).
    fn days(self) -> i64 {
        let (y, m, d) = (
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        );
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = (m + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
}

impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// The service record in the scanner's NVRAM: the counters as they were at the last service,
/// its date, and days the yearly warning was put off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServiceRecord {
    pub transmission_scans: u32,
    pub reflective_scans: u32,
    pub frame_feeder_scans: u32,
    pub slide_feeder_scans: u32,
    pub day: u8,
    pub month: u8,
    pub year: u16,
    /// FlexColor's "Postpone the automatic warning for another month" (`PostponeService`).
    pub postponed_days: u16,
}

impl ServiceRecord {
    pub fn parse(b: &[u8]) -> crate::Result<ServiceRecord> {
        if b.len() < SERVICE_LEN {
            return Err(crate::Error::Protocol(format!(
                "service record too short ({} < {SERVICE_LEN})",
                b.len()
            )));
        }
        Ok(ServiceRecord {
            transmission_scans: le32(b, 0),
            reflective_scans: le32(b, 4),
            frame_feeder_scans: le32(b, 8),
            slide_feeder_scans: le32(b, 12),
            day: b[16],
            month: b[17],
            year: u16::from_le_bytes([b[18], b[19]]),
            postponed_days: u16::from_le_bytes([b[20], b[21]]),
        })
    }

    /// The NVRAM bytes (simulator, tests). The layout `WriteServiceValues` 0x397aca writes.
    pub fn encode(&self) -> [u8; SERVICE_LEN] {
        let mut b = [0u8; SERVICE_LEN];
        b[0..4].copy_from_slice(&self.transmission_scans.to_le_bytes());
        b[4..8].copy_from_slice(&self.reflective_scans.to_le_bytes());
        b[8..12].copy_from_slice(&self.frame_feeder_scans.to_le_bytes());
        b[12..16].copy_from_slice(&self.slide_feeder_scans.to_le_bytes());
        b[16] = self.day;
        b[17] = self.month;
        b[18..20].copy_from_slice(&self.year.to_le_bytes());
        b[20..22].copy_from_slice(&self.postponed_days.to_le_bytes());
        b
    }

    /// FlexColor's validity check in `PreventiveMaintenanceNeeded`: no erased counter, a real
    /// day and month, a year from 2005 to 2100. FlexColor overwrites a record that fails it.
    pub fn valid(&self) -> bool {
        [
            self.transmission_scans,
            self.reflective_scans,
            self.frame_feeder_scans,
            self.slide_feeder_scans,
        ]
        .iter()
        .all(|&v| v != u32::MAX)
            && (1..=31).contains(&self.day)
            && (1..=12).contains(&self.month)
            && (2005..=2100).contains(&self.year)
    }

    pub fn date(&self) -> Date {
        Date {
            year: self.year,
            month: self.month,
            day: self.day,
        }
    }
}

/// FlexColor's verdict, as its Preventive Maintenance window words it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceState {
    /// Nothing due.
    Ok,
    /// A year has passed since the service before the scans ran out: "Service is recommended!".
    Recommended,
    /// Over 91 % of the scans: "The scanner is due for preventive maintenance!".
    Due,
    /// Over 100 % of the scans, or over 91 % and the year is up: "The scanner is overdue for
    /// preventive maintenance!".
    Overdue,
}

/// Where the scanner stands against its service interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Maintenance {
    /// Scans since the last service without the feeder ("Scans without feeder").
    pub scans_without_feeder: i64,
    /// Scans since the last service that went through a feeder ("Scans with feeder").
    pub scans_with_feeder: i64,
    /// Share of the scan interval used, FlexColor's integer percent.
    pub percent: i64,
    /// Days to the yearly service; negative when past. None when the service date is not in
    /// the past (FlexColor then skips the date check).
    pub days_left: Option<i64>,
    pub state: ServiceState,
}

impl Maintenance {
    /// `PreventiveMaintenanceScans` 0x3988aa and `PreventiveMaintenanceNeeded` 0x398c72, with
    /// the messages of `TPreventiveMaintenanceWindow::IPreventiveMaintenanceWindow` 0xd0ec8.
    /// `today` is the local date. The record should be [`ServiceRecord::valid`].
    pub fn assess(log: &UsageLog, svc: &ServiceRecord, today: Date) -> Maintenance {
        // A baseline that is erased or above the counter (the log was reset) counts from now.
        let base = |b: u32, now: u32| {
            let (b, now) = (i64::from(b as i32), i64::from(now as i32));
            if b < 0 || now < b { now } else { b }
        };
        let tr = i64::from(log.transmission_scans as i32);
        let rf = i64::from(log.reflective_scans as i32);
        let ff = i64::from(log.frame_feeder_scans as i32);
        let sf = i64::from(log.slide_feeder_scans as i32);
        let scans = tr + rf
            - base(svc.transmission_scans, log.transmission_scans)
            - base(svc.reflective_scans, log.reflective_scans);
        let fed = ff + sf
            - base(svc.frame_feeder_scans, log.frame_feeder_scans)
            - base(svc.slide_feeder_scans, log.slide_feeder_scans);
        let with_feeder = fed.min(scans);
        let without = scans - with_feeder;
        // C division truncates toward zero, as Rust's does.
        let percent = (with_feeder * 5 / 3 + without) / 250;

        let since = today.days() - svc.date().days();
        let days_left = (since > 0 && today.year <= 2100).then_some(SERVICE_DAYS - since);
        // FlexColor's warning on connect also honors `postponed_days`; its maintenance window,
        // which this follows, does not.
        let year_up = days_left.is_some_and(|d| d < 1);
        let state = if percent > 91 {
            if percent > 100 || year_up {
                ServiceState::Overdue
            } else {
                ServiceState::Due
            }
        } else if year_up {
            ServiceState::Recommended
        } else {
            ServiceState::Ok
        };
        Maintenance {
            scans_without_feeder: without,
            scans_with_feeder: with_feeder,
            percent,
            days_left,
            state,
        }
    }
}

/// What the scanner says about its own use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Usage {
    pub log: UsageLog,
    /// None when the record could not be read or is not valid (never serviced, or erased).
    pub service: Option<ServiceRecord>,
}

impl Usage {
    pub fn maintenance(&self, today: Date) -> Option<Maintenance> {
        self.service
            .filter(ServiceRecord::valid)
            .map(|s| Maintenance::assess(&self.log, &s, today))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(year: u16, month: u8, day: u8) -> Date {
        Date { year, month, day }
    }

    /// Fixture bytes built by hand from the `CLogPageInfo` getter offsets.
    #[test]
    fn parses_the_log_page_at_flexcolors_offsets() {
        let mut b = vec![0u8; 0x34];
        b[0] = 0x30;
        let put = |b: &mut Vec<u8>, off: usize, v: u32| {
            b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        };
        put(&mut b, 0x04, 1001); // GetTransmissionTime
        put(&mut b, 0x08, 1002); // GetReflectiveTime
        put(&mut b, 0x0C, 1003); // GetTransmissionScans
        put(&mut b, 0x10, 1004); // GetReflectiveScans
        put(&mut b, 0x14, 1005); // GetTotalPowerUps
        put(&mut b, 0x18, 0x0102_0304); // GetPowerOnTime
        put(&mut b, 0x1C, 1007); // GetFlatbedTransmissionTime
        put(&mut b, 0x20, 1008); // GetFlatbedReflectiveTime
        put(&mut b, 0x24, 1009); // GetFlatbedTransmissionScans
        put(&mut b, 0x28, 1010); // GetFlatbedReflectiveScans
        put(&mut b, 0x2C, 1011); // GetFrameFeederScans
        put(&mut b, 0x30, 1012); // GetSlideFeederScans
        let log = UsageLog::parse(&b).unwrap();
        assert_eq!(log.transmission_time, 1001);
        assert_eq!(log.reflective_time, 1002);
        assert_eq!(log.transmission_scans, 1003);
        assert_eq!(log.reflective_scans, 1004);
        assert_eq!(log.power_ups, 1005);
        // Little-endian: the getter reads byte 0x1B first and shifts it to the top.
        assert_eq!(&b[0x18..0x1C], &[4, 3, 2, 1]);
        assert_eq!(log.power_on_time, 0x0102_0304);
        assert_eq!(log.flatbed_transmission_time, 1007);
        assert_eq!(log.flatbed_reflective_time, 1008);
        assert_eq!(log.flatbed_transmission_scans, 1009);
        assert_eq!(log.flatbed_reflective_scans, 1010);
        assert_eq!(log.frame_feeder_scans, 1011);
        assert_eq!(log.slide_feeder_scans, 1012);
        assert_eq!(UsageLog::parse(&log.encode()).unwrap(), log);
        assert!(UsageLog::parse(&b[..0x33]).is_err());
    }

    #[test]
    fn parses_the_service_record() {
        let mut b = [0u8; 22];
        b[0..4].copy_from_slice(&12_000u32.to_le_bytes());
        b[4..8].copy_from_slice(&40u32.to_le_bytes());
        b[8..12].copy_from_slice(&300u32.to_le_bytes());
        b[12..16].copy_from_slice(&0u32.to_le_bytes());
        // `ResetServiceValues` packs day, month, then the LE16 year.
        b[16] = 14;
        b[17] = 3;
        b[18..20].copy_from_slice(&2025u16.to_le_bytes());
        b[20..22].copy_from_slice(&5u16.to_le_bytes());
        let s = ServiceRecord::parse(&b).unwrap();
        assert_eq!(s.transmission_scans, 12_000);
        assert_eq!(s.reflective_scans, 40);
        assert_eq!(s.frame_feeder_scans, 300);
        assert_eq!(s.date(), d(2025, 3, 14));
        assert_eq!(s.postponed_days, 5);
        assert!(s.valid());
        assert_eq!(s.encode(), b);
        assert_eq!(s.date().to_string(), "2025-03-14");
        let erased = ServiceRecord::parse(&[0xFF; 22]).unwrap();
        assert!(!erased.valid());
        assert!(!ServiceRecord { month: 13, ..s }.valid());
        assert!(!ServiceRecord { year: 2004, ..s }.valid());
    }

    #[test]
    fn date_arithmetic() {
        assert_eq!(d(1970, 1, 1).days(), 0);
        assert_eq!(d(2000, 3, 1).days(), 11_017);
        assert_eq!(d(2025, 3, 14).days() + 365, d(2026, 3, 14).days());
        assert_eq!(d(2024, 2, 28).days() + 2, d(2024, 3, 1).days());
    }

    fn log(film: u32, feeder: u32) -> UsageLog {
        UsageLog {
            transmission_scans: film,
            frame_feeder_scans: feeder,
            ..Default::default()
        }
    }

    fn served(on: Date) -> ServiceRecord {
        ServiceRecord {
            day: on.day,
            month: on.month,
            year: on.year,
            ..Default::default()
        }
    }

    #[test]
    fn scans_since_service_weigh_feeder_scans_five_thirds() {
        let svc = served(d(2026, 1, 1));
        let today = d(2026, 2, 1);
        // 25,000 manual scans, or 15,000 through the feeder, are one interval.
        let m = Maintenance::assess(&log(25_000, 0), &svc, today);
        assert_eq!((m.scans_without_feeder, m.scans_with_feeder), (25_000, 0));
        assert_eq!(m.percent, 100);
        assert_eq!(m.state, ServiceState::Due);
        let m = Maintenance::assess(&log(15_000, 15_000), &svc, today);
        assert_eq!((m.scans_without_feeder, m.scans_with_feeder), (0, 15_000));
        assert_eq!(m.percent, 100);
        // 92 % is due, over 100 % overdue, 91 % fine.
        assert_eq!(
            Maintenance::assess(&log(22_750, 0), &svc, today).state,
            ServiceState::Ok
        );
        assert_eq!(
            Maintenance::assess(&log(23_000, 0), &svc, today).state,
            ServiceState::Due
        );
        assert_eq!(
            Maintenance::assess(&log(25_250, 0), &svc, today).state,
            ServiceState::Overdue
        );
        assert_eq!(m.days_left, Some(365 - 31));
    }

    #[test]
    fn counts_start_at_the_service_and_restart_after_a_log_reset() {
        let svc = ServiceRecord {
            transmission_scans: 10_000,
            frame_feeder_scans: 2_000,
            slide_feeder_scans: u32::MAX,
            ..served(d(2026, 1, 1))
        };
        let m = Maintenance::assess(&log(12_500, 2_500), &svc, d(2026, 1, 2));
        assert_eq!((m.scans_without_feeder, m.scans_with_feeder), (2_000, 500));
        // The log was reset below the baseline: counting starts again from zero.
        let m = Maintenance::assess(&log(100, 0), &svc, d(2026, 1, 2));
        assert_eq!((m.scans_without_feeder, m.scans_with_feeder), (0, 0));
    }

    #[test]
    fn a_year_after_the_service_it_is_recommended() {
        let svc = served(d(2025, 3, 14));
        let m = Maintenance::assess(&log(500, 0), &svc, d(2026, 3, 13));
        assert_eq!((m.days_left, m.state), (Some(1), ServiceState::Ok));
        let m = Maintenance::assess(&log(500, 0), &svc, d(2026, 3, 14));
        assert_eq!((m.days_left, m.state), (Some(0), ServiceState::Recommended));
        // Due by scans and the year is up: overdue.
        let m = Maintenance::assess(&log(23_000, 0), &svc, d(2026, 12, 7));
        assert_eq!(m.state, ServiceState::Overdue);
        // On the service day itself, or before it, there is no date check.
        let m = Maintenance::assess(&log(0, 0), &svc, d(2025, 3, 14));
        assert_eq!((m.days_left, m.state), (None, ServiceState::Ok));
    }

    #[test]
    fn a_postponement_does_not_change_the_window_state() {
        let mut svc = served(d(2025, 1, 1));
        svc.postponed_days = 30;
        let m = Maintenance::assess(&log(0, 0), &svc, d(2025, 12, 22));
        assert_eq!((m.days_left, m.state), (Some(10), ServiceState::Ok));
        let m = Maintenance::assess(&log(0, 0), &svc, d(2026, 1, 1));
        assert_eq!(m.state, ServiceState::Recommended);
    }
}
