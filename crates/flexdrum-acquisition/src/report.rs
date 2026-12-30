//! What a scanner says about itself: identity, FPGAs, optics, usage counters, service state and,
//! against a firmware folder, what would need loading. `flexctl info` prints it as JSON or text;
//! the app shows the same facts in the scanner prefs.

use std::fmt;

use flextight::firmware::FirmwareSet;
use flextight::model::Protocol;
use flextight::optics::Calibration;
use flextight::scanner::Scanner;
use flextight::usage::{Date, Maintenance, ServiceState, Usage};
use serde::{Serialize, Serializer};

#[derive(Clone, Debug, PartialEq)]
pub struct ScannerReport {
    pub identity: Identity,
    /// Main and CCD FPGA ids, when the extended configuration page could be read.
    pub fpgas: Option<(u8, u8)>,
    /// None when the optics were not read (the app reads only the usage log).
    pub optics: Option<Optics>,
    pub usage: Result<Usage, String>,
    /// FlexColor's service verdict; None without a valid service record.
    pub maintenance: Option<Maintenance>,
    /// Set when read against a firmware folder.
    pub firmware_files: Option<FirmwareFiles>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub vendor: String,
    pub product: String,
    /// The driver's model, e.g. "F848".
    pub model: String,
    /// Firmware revision from the inquiry, e.g. "R185".
    pub firmware: String,
    pub serial: Result<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Optics {
    /// The scanner holds usable factory calibration.
    Factory,
    /// FlexColor's defaults: the scanner holds the same values, or none that are usable.
    Defaults,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirmwareFiles {
    pub os: Option<u16>,
    pub main_fpga: u8,
    pub ccd_fpga: u8,
    /// What would need loading: "nothing", or the firmware state.
    pub needs: String,
}

impl ScannerReport {
    /// Reads the report from `s` (read-only): the configuration pages, the firmware state
    /// against `firmware` when given, the optics calibration and the usage log, in that order.
    pub fn read(
        s: &mut Scanner,
        firmware: Option<&FirmwareSet>,
        today: Date,
    ) -> flextight::Result<ScannerReport> {
        let serial = match s.model.protocol() {
            Protocol::Two => s.conf().map(|c| c.scanner_id).map_err(|e| e.to_string()),
            // It came with the calibration when the connection was opened.
            Protocol::One => Ok(s.identity().1.to_owned()),
        };
        let fpgas = s.ext_conf().ok().map(|x| (x.main_fpga_id, x.ccd_fpga_id));
        let firmware_files = match firmware {
            Some(set) => {
                let st = s.firmware_state(set)?;
                Some(FirmwareFiles {
                    os: set.os_version(),
                    main_fpga: set.main_fpga_version(),
                    ccd_fpga: set.ccd_fpga_version(),
                    needs: if st.up_to_date() {
                        "nothing".into()
                    } else {
                        format!("{st:?}")
                    },
                })
            }
            None => None,
        };
        let optics = if s.load_calibration()? != Calibration::for_model(s.model) {
            Optics::Factory
        } else {
            Optics::Defaults
        };
        let usage = s.usage().map_err(|e| e.to_string());
        let maintenance = usage.as_ref().ok().and_then(|u| u.maintenance(today));
        Ok(ScannerReport {
            identity: Identity {
                vendor: s.inquiry.vendor(),
                product: s.inquiry.product(),
                model: format!("{:?}", s.model),
                firmware: s.inquiry.revision(),
                serial,
            },
            fpgas,
            optics: Some(optics),
            usage,
            maintenance,
            firmware_files,
        })
    }

    /// The report from what the app already holds after connecting: identity and the usage log.
    /// Nothing else is read, so the FPGAs, optics and firmware files stay absent, and the vendor
    /// and product are empty (`model` carries the scanner's display name).
    pub fn from_known(
        model: &str,
        firmware: &str,
        serial: &str,
        usage: Result<Usage, String>,
        today: Date,
    ) -> ScannerReport {
        let maintenance = usage.as_ref().ok().and_then(|u| u.maintenance(today));
        ScannerReport {
            identity: Identity {
                vendor: String::new(),
                product: String::new(),
                model: model.into(),
                firmware: firmware.into(),
                serial: Ok(serial.into()),
            },
            fpgas: None,
            optics: None,
            usage,
            maintenance,
            firmware_files: None,
        }
    }

    /// The scanner's counters as labelled rows, as FlexColor's Scanner Info shows them. Rows for
    /// reflective, flatbed and feeder use appear only once the scanner has been used that way.
    pub fn usage_facts(&self) -> Vec<Fact> {
        let Ok(u) = &self.usage else {
            return Vec::new();
        };
        let l = &u.log;
        let n = |v: u32| count(u64::from(v));
        let mut v = vec![
            Fact::new(
                "power-on",
                "Power-on time",
                n(l.power_on_time),
                Some(format!(
                    "{}. From the scanner's own log, which service can reset; FlexColor shows these times without a unit, and the unit is not confirmed yet.",
                    plural(u64::from(l.power_ups), "power-up", "power-ups")
                )),
            ),
            Fact::new(
                "film-scans",
                "Film scans",
                n(l.transmission_scans),
                Some(format!(
                    "Light on for film: {}. FlexColor's \"Transm. light on\": time spent scanning film, the closest the scanner keeps to lamp hours.",
                    n(l.transmission_time)
                )),
            ),
        ];
        if l.reflective_scans > 0 || l.reflective_time > 0 {
            v.push(Fact::new(
                "reflective-scans",
                "Reflective scans",
                n(l.reflective_scans),
                Some(format!(
                    "Light on for reflectives: {}.",
                    n(l.reflective_time)
                )),
            ));
        }
        if l.flatbed_transmission_scans > 0 || l.flatbed_reflective_scans > 0 {
            v.push(Fact::new(
                "flatbed-scans",
                "Flatbed scans",
                format!(
                    "{} film, {} reflective",
                    n(l.flatbed_transmission_scans),
                    n(l.flatbed_reflective_scans)
                ),
                Some(format!(
                    "Light on: {} film, {} reflective.",
                    n(l.flatbed_transmission_time),
                    n(l.flatbed_reflective_time)
                )),
            ));
        }
        if l.frame_feeder_scans > 0 || l.slide_feeder_scans > 0 {
            v.push(Fact::new(
                "feeder-scans",
                "Feeder scans",
                format!(
                    "{} batch feeder, {} slide feeder",
                    n(l.frame_feeder_scans),
                    n(l.slide_feeder_scans)
                ),
                None,
            ));
        }
        v
    }

    /// Last service and FlexColor's verdict on it. None when the usage log could not be read.
    pub fn service_fact(&self) -> Option<Fact> {
        let u = self.usage.as_ref().ok()?;
        let (Some(svc), Some(m)) = (u.service.filter(|s| s.valid()), self.maintenance) else {
            return Some(Fact::new(
                "service",
                "Last service",
                "Not recorded".into(),
                Some("The scanner holds no valid service date. FlexColor would write a fresh one; Flexdrum only reads it.".into()),
            ));
        };
        let date =
            chrono::NaiveDate::from_ymd_opt(svc.year.into(), svc.month.into(), svc.day.into())
                .map_or(svc.date().to_string(), |d| {
                    d.format("%b %-d, %Y").to_string()
                });
        let verdict = match m.state {
            ServiceState::Ok => "Not due yet",
            ServiceState::Recommended => "Service is recommended: a year has passed",
            ServiceState::Due => "Due for preventive maintenance",
            ServiceState::Overdue => "Overdue for preventive maintenance",
        };
        let days = match m.days_left {
            Some(d) if d >= 0 => format!(
                ", {} to the yearly service",
                plural(d as u64, "day", "days")
            ),
            Some(d) => format!(
                ", the yearly service was due {} ago",
                plural(d.unsigned_abs(), "day", "days")
            ),
            None => String::new(),
        };
        let mut scans = plural(
            (m.scans_without_feeder + m.scans_with_feeder).max(0) as u64,
            "scan",
            "scans",
        );
        if m.scans_with_feeder > 0 {
            scans += &format!(" ({} with a feeder)", count(m.scans_with_feeder as u64));
        }
        Some(Fact::new(
            "service",
            "Last service",
            format!("{date}: {verdict}"),
            Some(format!(
                "{scans} since, {} % of the service interval{days}. FlexColor's rule: due over 91 %, overdue over 100 % or after a year.",
                m.percent
            )),
        ))
    }
}

/// One labelled fact with an optional explanation, for a settings row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    /// Stable key, e.g. "film-scans".
    pub key: &'static str,
    pub label: &'static str,
    pub value: String,
    pub note: Option<String>,
}

impl Fact {
    fn new(key: &'static str, label: &'static str, value: String, note: Option<String>) -> Fact {
        Fact {
            key,
            label,
            value,
            note,
        }
    }
}

/// "1,234" for counts.
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 scan", "2 scans", with a thousands separator.
pub fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", count(n), if n == 1 { one } else { many })
}

/// The JSON shape `flexctl info --json` has always printed.
#[derive(Serialize)]
struct Wire<'a> {
    vendor: &'a str,
    product: &'a str,
    model: &'a str,
    firmware: &'a str,
    serial: Option<&'a str>,
    serial_error: Option<&'a str>,
    fpgas: Option<WireFpgas>,
    optics: Option<&'static str>,
    usage: Option<WireUsage>,
    usage_error: Option<&'a str>,
    maintenance: Option<WireMaintenance>,
    firmware_files: Option<WireFiles<'a>>,
}

#[derive(Serialize)]
struct WireFpgas {
    main: u8,
    ccd: u8,
}

#[derive(Serialize)]
struct WireUsage {
    power_on_time_raw: u32,
    power_ups: u32,
    transmission_scans: u32,
    transmission_time_raw: u32,
    reflective_scans: u32,
    reflective_time_raw: u32,
    flatbed_transmission_scans: u32,
    flatbed_reflective_scans: u32,
    frame_feeder_scans: u32,
    slide_feeder_scans: u32,
    last_service: Option<String>,
}

#[derive(Serialize)]
struct WireMaintenance {
    scans_without_feeder: i64,
    scans_with_feeder: i64,
    percent: i64,
    days_left: Option<i64>,
    state: String,
}

#[derive(Serialize)]
struct WireFiles<'a> {
    os: String,
    main_fpga: u8,
    ccd_fpga: u8,
    needs: &'a str,
}

impl Serialize for ScannerReport {
    fn serialize<S: Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        let id = &self.identity;
        Wire {
            vendor: &id.vendor,
            product: &id.product,
            model: &id.model,
            firmware: &id.firmware,
            serial: id.serial.as_deref().ok(),
            serial_error: id.serial.as_ref().err().map(String::as_str),
            fpgas: self.fpgas.map(|(main, ccd)| WireFpgas { main, ccd }),
            optics: self.optics.map(|o| match o {
                Optics::Factory => "factory",
                Optics::Defaults => "defaults",
            }),
            usage: self.usage.as_ref().ok().map(|u| WireUsage {
                power_on_time_raw: u.log.power_on_time,
                power_ups: u.log.power_ups,
                transmission_scans: u.log.transmission_scans,
                transmission_time_raw: u.log.transmission_time,
                reflective_scans: u.log.reflective_scans,
                reflective_time_raw: u.log.reflective_time,
                flatbed_transmission_scans: u.log.flatbed_transmission_scans,
                flatbed_reflective_scans: u.log.flatbed_reflective_scans,
                frame_feeder_scans: u.log.frame_feeder_scans,
                slide_feeder_scans: u.log.slide_feeder_scans,
                last_service: u
                    .service
                    .filter(|s| s.valid())
                    .map(|s| s.date().to_string()),
            }),
            usage_error: self.usage.as_ref().err().map(String::as_str),
            maintenance: self.maintenance.map(|m| WireMaintenance {
                scans_without_feeder: m.scans_without_feeder,
                scans_with_feeder: m.scans_with_feeder,
                percent: m.percent,
                days_left: m.days_left,
                state: format!("{:?}", m.state),
            }),
            firmware_files: self.firmware_files.as_ref().map(|f| WireFiles {
                os: format!("{:?}", f.os),
                main_fpga: f.main_fpga,
                ccd_fpga: f.ccd_fpga,
                needs: &f.needs,
            }),
        }
        .serialize(ser)
    }
}

/// The text `flexctl info` prints, one fact per line.
impl fmt::Display for ScannerReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = &self.identity;
        writeln!(f, "scanner   {} {} ({})", id.vendor, id.product, id.model)?;
        writeln!(f, "firmware  {}", id.firmware)?;
        match &id.serial {
            Ok(s) => writeln!(f, "serial    {s}")?,
            Err(e) => writeln!(f, "serial    unavailable: {e}")?,
        }
        if let Some((m, c)) = self.fpgas {
            writeln!(f, "FPGAs     main {m} ccd {c}")?;
        }
        if let Some(files) = &self.firmware_files {
            writeln!(
                f,
                "files     OS {:?} main {} ccd {}",
                files.os, files.main_fpga, files.ccd_fpga
            )?;
            writeln!(f, "needs     {}", files.needs)?;
        }
        match self.optics {
            Some(Optics::Factory) => writeln!(f, "optics    factory calibration")?,
            Some(Optics::Defaults) => writeln!(f, "optics    FlexColor's default positions")?,
            None => {}
        }
        let u = match &self.usage {
            Ok(u) => u,
            Err(e) => return writeln!(f, "usage     unavailable: {e}"),
        };
        let l = &u.log;
        writeln!(
            f,
            "usage     power-on {} (raw unit), {} power-ups; film {} scans, light on {}; reflective {} scans, light on {}; feeder {} frame {} slide",
            l.power_on_time,
            l.power_ups,
            l.transmission_scans,
            l.transmission_time,
            l.reflective_scans,
            l.reflective_time,
            l.frame_feeder_scans,
            l.slide_feeder_scans
        )?;
        match (u.service.filter(|s| s.valid()), self.maintenance) {
            (Some(svc), Some(m)) => writeln!(
                f,
                "service   last {}; {} scans since ({} with feeder), {} % of the interval; {:?}",
                svc.date(),
                m.scans_without_feeder + m.scans_with_feeder,
                m.scans_with_feeder,
                m.percent,
                m.state
            ),
            _ => writeln!(f, "service   no service record"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flextight::SimSource;
    use flextight::sim::SimConfig;

    fn today() -> Date {
        Date {
            year: 2026,
            month: 12,
            day: 7,
        }
    }

    #[test]
    fn the_simulator_reports_itself_as_json_and_text() {
        let mut s = SimSource::new(SimConfig::default())
            .candidate()
            .open()
            .unwrap();
        let r = ScannerReport::read(&mut s, None, today()).unwrap();
        assert!(r.usage.is_ok());
        let json = serde_json::to_value(&r).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(|k| k.as_str())
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "firmware",
                "firmware_files",
                "fpgas",
                "maintenance",
                "model",
                "optics",
                "product",
                "serial",
                "serial_error",
                "usage",
                "usage_error",
                "vendor",
            ]
        );
        assert_eq!(json["firmware"], r.identity.firmware.as_str());
        assert!(json["usage"]["power_ups"].is_u64());
        let text = r.to_string();
        let heads: Vec<&str> = text.lines().map(|l| &l[..10]).collect();
        assert_eq!(heads[..3], ["scanner   ", "firmware  ", "serial    "]);
        assert!(text.contains("\noptics    "), "{text}");
        assert!(text.contains("\nusage     power-on "), "{text}");
        assert!(
            text.lines().last().unwrap().starts_with("service   "),
            "{text}"
        );
    }

    #[test]
    fn counts_get_thousands_separators() {
        assert_eq!(count(7), "7");
        assert_eq!(count(1234), "1,234");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(plural(1, "scan", "scans"), "1 scan");
        assert_eq!(plural(2, "scan", "scans"), "2 scans");
    }

    #[test]
    fn a_report_from_what_the_app_knows_leaves_unread_fields_absent() {
        let mut s = SimSource::new(SimConfig::default())
            .candidate()
            .open()
            .unwrap();
        let usage = s.usage().map_err(|e| e.to_string());
        let r = ScannerReport::from_known("Sim", "R1", "123", usage, today());
        assert!(r.fpgas.is_none() && r.optics.is_none() && r.firmware_files.is_none());
        let json = serde_json::to_value(&r).unwrap();
        assert!(json["optics"].is_null());
        assert!(!r.to_string().contains("optics"));
        let facts = r.usage_facts();
        assert_eq!(facts[0].key, "power-on");
        assert_eq!(facts[1].label, "Film scans");
        assert_eq!(r.service_fact().unwrap().label, "Last service");
        let failed = ScannerReport::from_known("Sim", "R1", "123", Err("no".into()), today());
        assert!(failed.usage_facts().is_empty() && failed.service_fact().is_none());
    }
}
