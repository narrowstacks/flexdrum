//! What the driver plans for a Flextight X1, against recordings of FlexColor 4.8.13 on a real one.
//! The recordings are from the X1-Scan-ARM project (MIT): `tests/fixtures/x1-flexcolor/README.md`
//! names their source. They show what FlexColor sends, not that this driver has scanned with an X1.

use std::path::Path;

use flextight::cdb::Window;
use flextight::frames::Frame;
use flextight::holders::{Detection, decode_strip, open_light, resolve_for};
use flextight::model::{Model, f848};
use flextight::optics::Calibration;
use flextight::pages;
use flextight::scanner::{ScanPlan, ScanRequest, plan_scan};
use serde_json::Value;

fn fixture(name: &str) -> Value {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/x1-flexcolor");
    serde_json::from_str(&std::fs::read_to_string(dir.join(name)).unwrap()).unwrap()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().unwrap()
}

fn hex(s: &str) -> Vec<u8> {
    s.split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect()
}

/// The longest answer to a MODE SENSE of `page` in the recorded preview.
fn page(page: u8) -> Vec<u8> {
    list(&fixture("preview-sequence.json"), "exchanges")
        .iter()
        .filter(|e| hex(e["cdb"].as_str().unwrap()).starts_with(&[0x5A, 0, page]))
        .filter_map(|e| e["response"].as_str().map(hex))
        .max_by_key(Vec::len)
        .unwrap()
}

/// The recorded X1's own factory calibration.
fn calibration() -> Calibration {
    let ccd = pages::parse_ccd(&page(pages::CCD)).unwrap();
    let points = pages::parse_focus(&page(pages::FOCUS)).unwrap();
    Calibration::from_focus_page(Model::X1, &points, ccd.x_center).unwrap()
}

/// The frame of the holder that FlexColor showed.
fn frame_named(shown: &str) -> Frame {
    let shown = shown.split(" (").next().unwrap();
    let name = match shown.split(',').next().unwrap() {
        "6×7" => "60x70",
        "6×6 / 6×4.5" => "60x60 / 60x45",
        "6×6×2" => "60x60x2",
        "6×9" => "60x90",
        "4×5" => "4\"x5\"",
        "24×36" | "24×36 / 36×24" => "24x36 / 36x24",
        "24×36×4" => "24x36x4",
        "24×36×6" => "24x36x6",
        other => panic!("holder {other}"),
    };
    flextight::frames::by_name(Model::X1, name).unwrap()
}

/// One recorded preview or scan: the window of its image, and of its focus sweep.
struct Recorded {
    holder: String,
    focus: Option<Window>,
    image: Window,
}

impl Recorded {
    fn plan(&self, cal: &Calibration) -> ScanPlan {
        let mut r = ScanRequest::whole_frame(frame_named(&self.holder));
        r.preview = true;
        plan_scan(&r, cal).unwrap()
    }
}

fn recorded() -> Vec<Recorded> {
    let mut out = Vec::new();
    for day in ["18", "19"] {
        let file = fixture(&format!("scan-windows-2026-11-{day}.json"));
        for c in list(&file, "captures") {
            for s in list(c, "sessions") {
                let (mut last, mut focus, mut image) = (None, None, None);
                for e in list(s, "events") {
                    if let Some(w) = e["window"].as_str() {
                        last = Window::decode(&hex(w));
                    } else if let Some(cdb) = e["cdb"].as_str() {
                        // SCAN 6 is the focus sweep, SCAN 0 with option 1 the image.
                        if cdb.starts_with("1b 00 08 06") {
                            focus = last;
                        } else if cdb.starts_with("1b 00 00 01") {
                            image = last;
                        }
                    }
                }
                if let Some(image) = image {
                    out.push(Recorded {
                        holder: c["holder_shown"].as_str().unwrap().to_owned(),
                        focus,
                        image,
                    });
                }
            }
        }
    }
    out
}

fn near(a: u32, b: u32) -> bool {
    a.abs_diff(b) <= 1
}

#[test]
fn previews_have_flexcolors_optics_and_length() {
    let cal = calibration();
    let mut holders = std::collections::BTreeSet::new();
    for r in recorded().iter().filter(|r| r.focus.is_none()) {
        let (p, w) = (r.plan(&cal), &r.image);
        assert!(
            near(p.ccd_pos, w.ccd_pos) && near(p.optic_pos, w.optic_pos),
            "{}: planned {} and {}, FlexColor sent {} and {}",
            r.holder,
            p.ccd_pos,
            p.optic_pos,
            w.ccd_pos,
            w.optic_pos
        );
        assert_eq!((p.width, p.take), (w.width, w.take), "{}", r.holder);
        // FlexColor takes a third of the lines, and a few more for the gap of the color rows.
        let cm = (w.lines - 4) as f32 / (w.resolution as f32 / 10000.0) * 2.54;
        let height = frame_named(&r.holder).height;
        assert!((cm - height).abs() < 0.05, "{}: {cm} cm", r.holder);
        holders.insert(frame_named(&r.holder).name);
    }
    assert_eq!(holders.len(), 8, "{holders:?}");
}

#[test]
fn scans_have_flexcolors_optics() {
    let cal = calibration();
    let k = cal.constants();
    let mut checked = 0;
    for r in recorded() {
        let Some(focus) = &r.focus else { continue };
        // The X1 takes 5/3 of the lines it delivers, so its window says 5/3 of the resolution.
        let dpi = r.image.resolution as f32 / 10000.0 * 3.0 / 5.0 * f32::from(r.image.take);
        // The steps the driver takes off for this frame, whatever its magnification.
        let p = r.plan(&cal);
        let closer = k.ccd_pos(p.take_one_dpi) - p.ccd_pos;
        // The sweep starts 10000 steps past the plan. The image has the focus found there.
        let sent = (focus.ccd_pos - 10000, focus.optic_pos - 10000);
        let ours = (k.ccd_pos(dpi) - closer, k.optic_pos(dpi) - closer);
        assert!(
            near(ours.0, sent.0) && near(ours.1, sent.1),
            "{} at {dpi} dpi: {ours:?}, FlexColor sent {sent:?}",
            r.holder
        );
        checked += 1;
    }
    assert!(checked > 20, "{checked} scans");
}

/// Bytes of standard base64.
fn base64(s: &str) -> Vec<u8> {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for b in s.bytes().filter(|&b| b != b'=') {
        acc = acc << 6 | ABC.iter().position(|&a| a == b).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

#[test]
fn holder_code_lines_name_the_holder() {
    let file = fixture("holder-code-lines.json");
    let lines = list(&file, "lines");
    assert_eq!(lines.len(), 8);
    for l in lines {
        let shown = l["format_shown"].as_str().unwrap();
        let take = l["binning"].as_u64().unwrap() as u8;
        let samples = base64(l["samples"].as_str().unwrap());
        let green: Vec<u16> = samples
            .as_chunks::<6>()
            .0
            .iter()
            .skip(f848::special_pixels(take) as usize)
            .map(|p| u16::from_le_bytes([p[2], p[3]]))
            .collect();
        let read = decode_strip(&green, open_light(&green));
        assert!(matches!(read, Detection::Code(_)), "{shown}: {read:?}");
        let frame = resolve_for(Model::X1, &read, &[]).unwrap();
        assert_eq!(frame.name, frame_named(shown).name, "{read:x?}");
    }
}
