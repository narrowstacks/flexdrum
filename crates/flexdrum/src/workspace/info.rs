//! The Info section of the adjustments panel: the selected document's scan provenance.

use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::provenance;
use gpui_kit::component::StyledExt;
use gpui_kit::*;

use super::Workspace;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use flexdrum_imaging::ScanDocumentExt;

impl Workspace {
    /// The selected document's scan provenance, collapsed by default.
    pub(super) fn info_section(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(i) = self.selected else {
            return panel;
        };
        let p = palette(cx);
        let (head, open) = self.header("Info", IconName::Info, None, cx);
        panel = panel.child(head);
        if !open {
            return panel;
        }
        let Some(rows) = info_rows(self.docs[i].doc()) else {
            return panel.child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .text_color(p.muted)
                    .child("No scan information (imported file)"),
            );
        };
        for (n, (key, value)) in rows.into_iter().enumerate() {
            panel = panel.child(
                div()
                    .id(("info-row", n))
                    .h_flex()
                    .items_start()
                    .gap_2()
                    .py_0p5()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .child(
                        div()
                            .w(px(84.))
                            .flex_shrink_0()
                            .text_color(p.muted)
                            .child(key),
                    )
                    .child(div().flex_1().min_w_0().child(value)),
            );
        }
        panel
    }
}

/// Key and value rows for the Info section; None when the document has no provenance.
pub(super) fn info_rows(doc: &ScanDocument) -> Option<Vec<(&'static str, String)>> {
    let v = doc.provenance()?;
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    let mut add = |k: &'static str, val: Option<String>| rows.extend(val.map(|val| (k, val)));
    add("Scanner", v.scanner.clone());
    add("Serial", v.serial.clone());
    add("Firmware", v.firmware.clone());
    add("Optical dpi", Some(format!("{:.0}", v.optical_dpi)));
    add("Output dpi", Some(format!("{:.0}", doc.dpi)));
    add("Take", v.take.map(|t| t.to_string()));
    add("Integration", v.integration_time.map(|t| t.to_string()));
    add("Shutter", v.shutter.map(|t| t.to_string()));
    add("White target", v.white_target.map(|t| format!("{t:.0}")));
    add("Frame", v.frame_name.clone());
    add("Holder code", v.frame_id.map(|c| c.to_string()));
    add(
        "Crop",
        v.crop_cm.map(|c| {
            format!(
                "{:.2} x {:.2} cm at {:.2}, {:.2}",
                c.width, c.height, c.left, c.top
            )
        }),
    );
    add(
        "Calibration",
        v.calibration_reused.map(|reused| {
            if reused {
                let age = v.calibration_age_secs.map_or(String::new(), |s| {
                    format!(", {} old", provenance::age_text(s))
                });
                format!("Reused{age}")
            } else {
                "Measured for this scan".into()
            }
        }),
    );
    add(
        "Autofocus",
        v.focus_offset
            .map(|n| format!("moved the lens {n:+.0} steps")),
    );
    add(
        "Partial",
        v.partial.map(|p| {
            format!(
                "{} of {} rows: the connection was lost",
                p.rows, p.planned_rows
            )
        }),
    );
    add("Scanned", v.scan_time.map(provenance::utc));
    add(
        "Software",
        Some(v.software.clone()).filter(|s| !s.is_empty()),
    );
    Some(rows)
}

#[cfg(test)]
mod tests {
    use super::info_rows;
    use flexdrum_imaging::document::ScanDocument;
    use flexdrum_imaging::workflow::Film;
    use flexdrum_imaging::workflow::{ScanDetails, default_setting, document_from_scan};

    fn doc(serial: &str) -> ScanDocument {
        let image = flexdrum_imaging::image::Image::new(4, 4);
        let d = ScanDetails {
            dpi: 3200.0,
            frame_name: "60x60".into(),
            frame_id: 55,
            take: 1,
            field_width_cm: 5.6,
            integration_time: 6000,
            white_target: 16000.0,
            scanner: "Flextight".into(),
            serial: serial.into(),
            ..Default::default()
        };
        document_from_scan(
            image,
            &d,
            default_setting(Film::ColorNegative),
            flexdrum_imaging::document::DateTime::from_unix(0),
        )
    }

    #[test]
    fn info_rows_list_provenance_and_skip_blanks() {
        let rows = info_rows(&doc("SIM1")).unwrap();
        let get = |k: &str| rows.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("Serial"), Some("SIM1"));
        assert_eq!(get("Optical dpi"), Some("3200"));
        assert_eq!(get("Holder code"), Some("55"));
        assert_eq!(get("Firmware"), None);
        assert_eq!(
            info_rows(&doc(""))
                .unwrap()
                .iter()
                .find(|(n, _)| *n == "Serial"),
            None
        );
    }

    #[test]
    fn a_partial_scan_says_how_much_was_received() {
        let get = |d: &ScanDocument| {
            info_rows(d)
                .unwrap()
                .into_iter()
                .find(|(n, _)| *n == "Partial")
                .map(|(_, v)| v)
        };
        assert_eq!(get(&doc("x")), None);
        let mut d = ScanDetails::default();
        d.driver.partial = Some(flexdrum_imaging::provenance::PartialScan {
            rows: 120,
            planned_rows: 480,
        });
        let partial = document_from_scan(
            flexdrum_imaging::image::Image::new(4, 4),
            &d,
            default_setting(Film::ColorNegative),
            flexdrum_imaging::document::DateTime::from_unix(0),
        );
        assert_eq!(
            get(&partial).as_deref(),
            Some("120 of 480 rows: the connection was lost")
        );
    }

    #[test]
    fn documents_without_provenance_have_no_rows() {
        let mut d = doc("x");
        d.settings.metadata = None;
        assert!(info_rows(&d).is_none());
    }
}
