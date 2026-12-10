//! Mode pages (docs/re/scsi-commands.md §3). Buffer layout: 11-byte header, fields from 0x0B.
//! All multi-byte fields little-endian.

pub const HEADER: usize = 0x0B;

pub const MAINBOARD: u8 = 0x20;
pub const CCD: u8 = 0x21;
pub const DRUM: u8 = 0x22;
pub const FOCUS: u8 = 0x23;
pub const MOTOR_CONV: u8 = 0x24;
pub const EXT_CONF: u8 = 0x25;
pub const CONF: u8 = 0x26;
pub const SCANNER_STATUS: u8 = 0x27;
pub const TIMING: u8 = 0x28;
pub const REGISTRY: u8 = 0x29;

/// Page selector for MODE SENSE byte 3 (FlexColor's `eFlashPageSelect`, meaning inferred).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    Live = 0,
    User = 1,
    Factory = 2,
}

/// Fixed page sizes (whole buffer incl. header) and whether the page is variable length.
pub fn fixed_len(page: u8) -> Option<u16> {
    Some(match page {
        MAINBOARD => 0x21,
        DRUM => 0x63,
        MOTOR_CONV => 0x1F,
        EXT_CONF => 0x17,
        CONF => 0x37,
        SCANNER_STATUS => 0x14,
        TIMING => 0x1D,
        REGISTRY => 0x0E,
        _ => return None,
    })
}

fn u16le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn i16le(b: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([b[off], b[off + 1]])
}
fn u32le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}
fn text(b: &[u8], off: usize, n: usize) -> String {
    String::from_utf8_lossy(&b[off..off + n])
        .trim_end_matches(['\0', ' '])
        .to_string()
}

fn need(b: &[u8], n: usize, what: &str) -> crate::Result<()> {
    if b.len() < n {
        return Err(crate::Error::Protocol(format!(
            "{what} page too short ({} < {n})",
            b.len()
        )));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mainboard {
    pub black_pixels: i16,
    pub shutter: [i16; 3],
    pub black_offset: [i16; 3],
    pub common_gain: i16,
    pub integration_time: u32,
    pub buffer_lines: u16,
}

impl Mainboard {
    pub fn parse(b: &[u8]) -> crate::Result<Self> {
        need(b, 0x21, "Mainboard")?;
        Ok(Mainboard {
            black_pixels: i16le(b, 0x0B),
            shutter: [i16le(b, 0x0D), i16le(b, 0x0F), i16le(b, 0x11)],
            black_offset: [i16le(b, 0x13), i16le(b, 0x15), i16le(b, 0x17)],
            common_gain: i16le(b, 0x19),
            integration_time: u32le(b, 0x1B),
            buffer_lines: u16le(b, 0x1F),
        })
    }
    /// 0x800 on all channels means the ADC offset was never calibrated.
    pub fn offsets_uncalibrated(&self) -> bool {
        self.black_offset.iter().all(|&o| o == 0x800)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtConf {
    pub sdram_size: u16,
    pub mainboard_id: u8,
    pub ccd_board_id: u8,
    pub main_fpga_id: u8,
    pub ccd_fpga_id: u8,
    pub main_fpga_hw_id: u8,
    pub sensor_id: u8,
    pub line_gap: u8,
    pub ccd_temperature: u8,
    pub outside_temperature: u8,
}

impl ExtConf {
    pub fn parse(b: &[u8]) -> crate::Result<Self> {
        need(b, 0x17, "ExtConf")?;
        Ok(ExtConf {
            sdram_size: u16le(b, 0x0B),
            mainboard_id: b[0x0D],
            ccd_board_id: b[0x0E],
            main_fpga_id: b[0x0F],
            ccd_fpga_id: b[0x10],
            main_fpga_hw_id: b[0x11],
            sensor_id: b[0x12],
            line_gap: b[0x13],
            ccd_temperature: b[0x14],
            outside_temperature: b[0x15],
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conf {
    pub imacon_id: String,
    /// The scanner serial number.
    pub scanner_id: String,
    pub mainboard_id: String,
    pub ccd_board_id: String,
}

impl Conf {
    pub fn parse(b: &[u8]) -> crate::Result<Self> {
        need(b, 0x37, "Conf")?;
        Ok(Conf {
            imacon_id: text(b, 0x0B, 11),
            scanner_id: text(b, 0x16, 10),
            mainboard_id: text(b, 0x21, 11),
            ccd_board_id: text(b, 0x2C, 11),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ScannerStatus {
    pub table_down: bool,
    pub slide_mode: bool,
    pub feeder_type: u8,
    pub drawer_state: u8,
    pub zoom_box_state: u8,
    pub foil_mounted: bool,
    pub bottom_drawer_out: bool,
}

impl ScannerStatus {
    pub fn parse(b: &[u8]) -> crate::Result<Self> {
        need(b, 0x14, "ScannerStatus")?;
        Ok(ScannerStatus {
            table_down: b[0x0B] == 1,
            slide_mode: b[0x0C] == 1,
            feeder_type: b[0x0D],
            drawer_state: b[0x0E],
            zoom_box_state: b[0x0F],
            foil_mounted: b[0x10] == 1,
            bottom_drawer_out: b[0x11] == 1,
        })
    }
}

/// One factory focus calibration point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusPoint {
    pub ccd_pos: u32,
    pub optic_pos: u32,
    /// dpi x 100.
    pub dpi_x100: u32,
}

pub fn parse_focus(b: &[u8]) -> crate::Result<Vec<FocusPoint>> {
    need(b, 0x0C, "Focus")?;
    let n = b[0x0B] as usize;
    need(b, 0x0C + 12 * n, "Focus")?;
    Ok((0..n)
        .map(|i| {
            let o = 0x0C + 12 * i;
            FocusPoint {
                ccd_pos: u32le(b, o),
                optic_pos: u32le(b, o + 4),
                dpi_x100: u32le(b, o + 8),
            }
        })
        .collect())
}

/// CCD page: optical center and the per-channel defective CCD columns (the "imprint").
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CcdPage {
    pub x_center: u16,
    pub y_center: u16,
    /// Per channel (R, G, B): (column, level) pairs. The column indexes a full take-1 line,
    /// counting its dark reference pixels; the level is a signed value FlexColor stores with
    /// it (its flash format writes `"%4i\t%+3i"`) but never uses to repair. An 848 lists
    /// levels near +5700 and -150.
    pub bad: [Vec<(i16, i16)>; 3],
}

impl CcdPage {
    /// The defective columns per channel, for [`crate::lines::window_bad_columns`].
    pub fn bad_columns(&self) -> [Vec<u16>; 3] {
        self.bad.each_ref().map(|pairs| {
            pairs
                .iter()
                .filter_map(|&(col, _)| u16::try_from(col).ok())
                .collect()
        })
    }
}

pub fn parse_ccd(b: &[u8]) -> crate::Result<CcdPage> {
    need(b, 0x15, "CCD")?;
    let counts = [i16le(b, 0x0F), i16le(b, 0x11), i16le(b, 0x13)];
    let mut page = CcdPage {
        x_center: u16le(b, 0x0B),
        y_center: u16le(b, 0x0D),
        ..Default::default()
    };
    let mut o = 0x15;
    for c in 0..3 {
        need(b, o + 4, "CCD")?;
        o += 4; // a_c, b_c (meaning unknown)
        for _ in 0..counts[c].max(0) {
            need(b, o + 4, "CCD")?;
            page.bad[c].push((i16le(b, o), i16le(b, o + 2)));
            o += 4;
        }
    }
    Ok(page)
}

/// Drum motor steps per mm of film, from the MotorConv page (0x24): the u16 at 0x0D divided by
/// the u16 at 0x0B, in integers, as FlexColor's `FocusCorrection` turns the focus line into a
/// drum position (FlexColor.dll 4.8.9.1 0x70354e81). An 848 reads `01 00 6e 04`: 1134.
pub fn drum_steps_per_mm(b: &[u8]) -> Option<u32> {
    if b.len() < 0x0F {
        return None;
    }
    let (per, steps) = (u16le(b, 0x0B), u16le(b, 0x0D));
    (per != 0 && per != u16::MAX && steps != u16::MAX && steps >= per)
        .then(|| u32::from(steps / per))
}

pub fn drum_home(b: &[u8]) -> Option<u32> {
    (b.len() >= 0x0F)
        .then(|| u32le(b, 0x0B))
        .filter(|&v| v != u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn reads_the_defective_columns_of_an_848() {
        // The user CCD page (select 1) of an 848, read 2026-12-08.
        let b = unhex(concat!(
            "6b00000000000000216000b80f00000600070005006c010000f1053eff530759167a0a6416",
            "480ea51685103e164114a2166f010000a70061ffd30878ff15098716f60c73ffd20f5cff01",
            "1467ffe61973ffdc020000fc0183ff951eab16a11e8615aa1e53ffb11e8fff00000116210a",
            "aa16f60ca8",
        ));
        let page = parse_ccd(&b).unwrap();
        assert_eq!(page.x_center, 4024);
        assert_eq!(page.bad[0][0], (1521, -194));
        assert_eq!(page.bad[0][1], (1875, 5721));
        assert_eq!(
            page.bad_columns(),
            [
                vec![1521, 1875, 2682, 3656, 4229, 5185],
                vec![167, 2259, 2325, 3318, 4050, 5121, 6630],
                vec![508, 7829, 7841, 7850, 7857],
            ]
        );
    }

    #[test]
    fn negative_columns_are_not_columns() {
        let page = CcdPage {
            bad: [vec![(-3, 0), (12, 5)], vec![], vec![]],
            ..Default::default()
        };
        assert_eq!(page.bad_columns(), [vec![12], vec![], vec![]]);
    }
}
