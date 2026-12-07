//! CDB builders for the Flextight protocol-2 command set (docs/re/scsi-commands.md §1).
//!
//! Group 0 and 6 opcodes (0x00-0x1F, 0xC0-0xDF) are 6 bytes, everything else 10 bytes
//! (`CHWInterfaceSCSITaskMac::SendCommand` 0x438d4). Vendor CDB payload fields are
//! little-endian; the generic 10-byte helper fields are big-endian.

/// Data direction of a command as FlexColor decides it (`CHWInterface::CommandDirectionOut`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    None,
    In(usize),
    Out(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cdb {
    pub bytes: Vec<u8>,
    pub dir: Dir,
}

fn cdb6(op: u8, b1: u8, b2: u8, b3: u8, b4: u8, dir: Dir) -> Cdb {
    Cdb {
        bytes: vec![op, b1, b2, b3, b4, 0],
        dir,
    }
}

/// The generic 10-byte form: `[op, b1, p3 BE32, len BE24, 0]`.
fn cdb10(op: u8, b1: u8, p3: u32, len: u32, dir: Dir) -> Cdb {
    let p = p3.to_be_bytes();
    let l = len.to_be_bytes();
    Cdb {
        bytes: vec![op, b1, p[0], p[1], p[2], p[3], l[1], l[2], l[3], 0],
        dir,
    }
}

pub fn inquiry() -> Cdb {
    cdb6(0x12, 0, 0, 0, 0x60, Dir::In(0x60))
}

/// Vendor 0xDF: 2-byte status. Ready when byte 0 == 0 (`UnitReady` 0x391f34).
pub fn status() -> Cdb {
    cdb6(0xDF, 0, 0, 0, 2, Dir::In(2))
}

/// MODE SENSE(10) with the raw page code and FlexColor's page selector in byte 3.
pub fn mode_sense(page: u8, select: u8, len: u16) -> Cdb {
    cdb10(
        0x5A,
        0,
        (u32::from(page) << 24) | (u32::from(select) << 16),
        u32::from(len),
        Dir::In(len as usize),
    )
}

/// MODE SELECT(10). Not used by default: writing pages changes scanner state and select 2 is flash.
pub fn mode_select(select: u8, len: u16) -> Cdb {
    cdb10(
        0x55,
        0x01,
        u32::from(select) << 16,
        u32::from(len),
        Dir::Out(len as usize),
    )
}

/// SET WINDOW, 68-byte payload on protocol 2.
pub fn set_window() -> Cdb {
    cdb10(0x24, 0, 0, 0x44, Dir::Out(0x44))
}

/// SCAN (vendor use of 0x1B): `1B 00 opt cmd 01 00`, 2 bytes in (`ScanCommand` 0x39474c).
pub fn scan(cmd: u8, opt: u8) -> Cdb {
    cdb6(0x1B, 0, opt, cmd, 0x01, Dir::In(2))
}

/// Abort/stop scan (vendor 0xDB).
pub fn stop() -> Cdb {
    cdb6(0xDB, 0, 0, 0, 0, Dir::None)
}

/// READ(10) of scan data: `28 00 type lines_hi lines_lo flag len BE24 00` (`ReadData` 0x390ca4).
/// `flag` is 0 for image reads, 1 for synchronous calibration reads.
pub fn read_lines(data_type: u8, lines: u16, flag: u8, bytes: u32) -> Cdb {
    let l = lines.to_be_bytes();
    let n = bytes.to_be_bytes();
    Cdb {
        bytes: vec![0x28, 0, data_type, l[0], l[1], flag, n[1], n[2], n[3], 0],
        dir: Dir::In(bytes as usize),
    }
}

/// WRITE(10) to a download buffer: `2A 00 id 00 00 01 len BE24 00` (`DownloadP8000Firmware`).
pub fn write_buffer(id: u8, len: u32) -> Cdb {
    cdb10(
        0x2A,
        0,
        (u32::from(id) << 24) | 1,
        len,
        Dir::Out(len as usize),
    )
}

/// Vendor 0xD0: start the downloaded code in buffer `id` (6 = OS code). The scanner reboots.
pub fn boot(id: u8) -> Cdb {
    cdb6(0xD0, 0, 0, id, 0, Dir::None)
}

/// Vendor 0xF0 scan mode: `F0 00 sub>>1 mode sub&1 flag 00 00 02 00`, 2 zero bytes out.
pub fn scan_mode(mode: u8, sub: u8, flag: bool) -> Cdb {
    Cdb {
        bytes: vec![0xF0, 0, sub >> 1, mode, sub & 1, u8::from(flag), 0, 0, 2, 0],
        dir: Dir::Out(2),
    }
}

/// Vendor 0xD4 lamp: `D4 00 lamp off 00 00`. lamp 1 = film, 2 = reflective.
pub fn lamp(lamp: u8, on: bool) -> Cdb {
    cdb6(0xD4, 0, lamp, u8::from(!on), 0, Dir::None)
}

/// Vendor 0xE0 move motor; payload is the LE32 target.
pub fn move_motor(motor: u8, opt: u8, p4: u8) -> Cdb {
    Cdb {
        bytes: vec![0xE0, 0, opt, motor, p4, 0, 0, 0, 4, 0],
        dir: Dir::Out(4),
    }
}

/// Vendor 0xE1 read motor position, 4 bytes LE32 in.
pub fn motor_position(motor: u8, flag: u8) -> Cdb {
    Cdb {
        bytes: vec![0xE1, 0, 0, 0, flag, motor, 0, 0, 4, 0],
        dir: Dir::In(4),
    }
}

/// Vendor 0xE4 register list write (CCD shutter). Payload is `n` 4-byte records.
pub fn write_registers(n: u8) -> Cdb {
    Cdb {
        bytes: vec![0xE4, 0, 0, 0, 1, 0, 0, 0, 4 * n, 0],
        dir: Dir::Out(4 * n as usize),
    }
}

/// LOG SENSE(10) as `CLogPage::Read` 0x32fcca sends it: `4D 00 page 00 00 00 00 len BE16 00`
/// (PC bits 0).
pub fn log_sense(page: u8, len: u16) -> Cdb {
    let l = len.to_be_bytes();
    Cdb {
        bytes: vec![0x4D, 0, page, 0, 0, 0, 0, l[0], l[1], 0],
        dir: Dir::In(len as usize),
    }
}

/// Vendor 0xEE read of one NVRAM byte (`ReadServiceValues` 0x3986d0):
/// `EE 00 00 00 01 addr 00 00 01 00`. Byte 3 is 0 (1 writes), so this never changes anything.
pub fn nvram_read(addr: u8) -> Cdb {
    Cdb {
        bytes: vec![0xEE, 0, 0, 0, 1, addr, 0, 0, 1, 0],
        dir: Dir::In(1),
    }
}

/// Bytes of a 68-byte protocol-2 SET WINDOW payload (`SendSCSISetWindow` 0x39d738).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// Scan resolution in 1/10000 dpi.
    pub resolution: u32,
    /// Start pixel, in take-binned CCD pixels.
    pub x: u32,
    /// Start line at the scan resolution.
    pub y: u32,
    /// Width in pixels, excluding the dark reference pixels.
    pub width: u32,
    /// Lines to scan (FlexColor adds 1 + the line-gap ring).
    pub lines: u32,
    pub transmissive: bool,
    /// Binning factor 1..4.
    pub take: u8,
    /// 0 = keep the scanner's integration time.
    pub integration: u32,
    pub ccd_pos: u32,
    pub optic_pos: u32,
    pub drum_pos: u32,
}

impl Window {
    pub fn encode(&self) -> [u8; 0x44] {
        let mut b = [0u8; 0x44];
        b[7] = 0x3C;
        let mut put = |off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        put(0x0A, self.resolution);
        put(0x0E, self.x);
        put(0x12, self.y);
        put(0x16, self.width);
        put(0x1A, self.lines);
        put(0x32, self.integration);
        put(0x36, self.ccd_pos);
        put(0x3A, self.optic_pos);
        put(0x3E, self.drum_pos);
        b[0x30] = u8::from(self.transmissive);
        b[0x31] = self.take;
        b
    }

    pub fn decode(b: &[u8]) -> Option<Window> {
        if b.len() < 0x44 {
            return None;
        }
        let get = |off: usize| u32::from_le_bytes(b[off..off + 4].try_into().unwrap());
        Some(Window {
            resolution: get(0x0A),
            x: get(0x0E),
            y: get(0x12),
            width: get(0x16),
            lines: get(0x1A),
            transmissive: b[0x30] != 0,
            take: b[0x31],
            integration: get(0x32),
            ccd_pos: get(0x36),
            optic_pos: get(0x3A),
            drum_pos: get(0x3E),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_cdbs() {
        assert_eq!(inquiry().bytes, [0x12, 0, 0, 0, 0x60, 0]);
        assert_eq!(status().bytes, [0xDF, 0, 0, 0, 2, 0]);
        assert_eq!(set_window().bytes, [0x24, 0, 0, 0, 0, 0, 0, 0, 0x44, 0]);
        assert_eq!(
            scan_mode(1, 2, true).bytes,
            [0xF0, 0, 1, 1, 0, 1, 0, 0, 2, 0]
        );
        assert_eq!(boot(6).bytes, [0xD0, 0, 0, 6, 0, 0]);
        assert_eq!(write_buffer(5, 8).bytes, [0x2A, 0, 5, 0, 0, 1, 0, 0, 8, 0]);
        assert_eq!(scan(1, 0).bytes, [0x1B, 0, 0, 1, 1, 0]);
        assert_eq!(
            mode_sense(0x25, 1, 0x17).bytes,
            [0x5A, 0, 0x25, 1, 0, 0, 0, 0, 0x17, 0]
        );
        assert_eq!(
            log_sense(0x30, 0x34).bytes,
            [0x4D, 0, 0x30, 0, 0, 0, 0, 0, 0x34, 0]
        );
        assert_eq!(nvram_read(4).bytes, [0xEE, 0, 0, 0, 1, 4, 0, 0, 1, 0]);
        assert_eq!(nvram_read(4).dir, Dir::In(1));
        assert_eq!(
            mode_select(1, 0x1F).bytes,
            [0x55, 1, 0, 1, 0, 0, 0, 0, 0x1F, 0]
        );
    }

    #[test]
    fn window_round_trip() {
        let w = Window {
            resolution: 63_000_000,
            x: 1,
            y: 2,
            width: 7992,
            lines: 100,
            transmissive: true,
            take: 1,
            integration: 0,
            ccd_pos: 289000,
            optic_pos: 980000,
            drum_pos: 26500,
        };
        let b = w.encode();
        assert_eq!(b[7], 0x3C);
        assert_eq!(&b[0x0A..0x0E], &63_000_000u32.to_le_bytes());
        assert_eq!(Window::decode(&b), Some(w));
    }
}
