//! Checks an export on disk before anything relies on it (batch export deletes its source 3F
//! only after this passes): the file is there, not empty, its header reads as the format, it
//! names a picture of non-zero size, and it is not cut short (the image data the header points
//! at, or the format's end marker, lies inside the file).
//!
//! Reads only headers and directories, never the pixel data, so it is quick on multi-GB files.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::export::Format;

/// Width and height of a written export, after checking it as above.
pub fn check_written(path: &Path, format: Format) -> Result<(u32, u32), String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("not written: {e}"))?
        .len();
    if len == 0 {
        return Err("the file is empty".into());
    }
    let mut f = File::open(path).map_err(|e| format!("cannot read it back: {e}"))?;
    let size = match format {
        Format::Tiff | Format::Dng => tiff(&mut f, len)?,
        Format::Png => png(&mut f, len)?,
        Format::Jpeg => jpeg(&mut f, len)?,
        Format::WebP => webp(&mut f, len)?,
        Format::Avif => avif(&mut f, len)?,
        Format::Jxl => jxl(path)?,
    };
    if size.0 == 0 || size.1 == 0 {
        return Err("the header names an empty picture".into());
    }
    Ok(size)
}

/// JPEG XL: the header libjxl reads, and the whole file decodes.
fn jxl(path: &Path) -> Result<(u32, u32), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read it back: {e}"))?;
    let d = crate::jxl::decode(&bytes, true).map_err(|e| e.to_string())?;
    Ok((d.width as u32, d.height as u32))
}

fn read_at(f: &mut File, at: u64, n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0; n];
    f.seek(SeekFrom::Start(at))
        .and_then(|_| f.read_exact(&mut b))
        .map_err(|_| "cut short".to_string())?;
    Ok(b)
}

/// TIFF and BigTIFF: IFD0's size, and every strip or tile of it inside the file.
fn tiff(f: &mut File, len: u64) -> Result<(u32, u32), String> {
    let h = read_at(f, 0, 16.min(len as usize))?;
    let le = match h.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return Err("not a TIFF".into()),
    };
    let u16_ = |b: &[u8]| {
        if le {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    };
    let u32_ = |b: &[u8]| {
        let a = [b[0], b[1], b[2], b[3]];
        if le {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        }
    };
    let u64_ = |b: &[u8]| {
        let a: [u8; 8] = b[..8].try_into().unwrap_or_default();
        if le {
            u64::from_le_bytes(a)
        } else {
            u64::from_be_bytes(a)
        }
    };
    if h.len() < 8 {
        return Err("not a TIFF".into());
    }
    let big = match u16_(&h[2..]) {
        42 => false,
        43 if h.len() >= 16 => true,
        _ => return Err("not a TIFF".into()),
    };
    let ifd = if big {
        u64_(&h[8..])
    } else {
        u64::from(u32_(&h[4..]))
    };
    let (count_len, entry_len) = if big { (8, 20) } else { (2, 12) };
    if ifd + count_len > len {
        return Err("cut short: no image directory".into());
    }
    let c = read_at(f, ifd, count_len as usize)?;
    let n = if big { u64_(&c) } else { u64::from(u16_(&c)) };
    if n == 0 || ifd + count_len + n * entry_len > len {
        return Err("cut short: image directory".into());
    }
    let entries = read_at(f, ifd + count_len, (n * entry_len) as usize)?;
    let mut width = 0;
    let mut height = 0;
    let mut offsets = None;
    let mut counts = None;
    for e in entries.chunks_exact(entry_len as usize) {
        let tag = u16_(e);
        let ty = u16_(&e[2..]);
        let (count, value_at) = if big {
            (u64_(&e[4..]), 12)
        } else {
            (u64::from(u32_(&e[4..])), 8)
        };
        let item = match ty {
            3 => 2,
            4 => 4,
            16 => 8,
            _ => 0,
        };
        let read_values = |f: &mut File| -> Result<Vec<u64>, String> {
            let bytes = count * item;
            let inline = if big { 8 } else { 4 };
            let raw = if bytes <= inline {
                e[value_at..value_at + bytes as usize].to_vec()
            } else {
                let at = if big {
                    u64_(&e[value_at..])
                } else {
                    u64::from(u32_(&e[value_at..]))
                };
                if at + bytes > len {
                    return Err("cut short: tag data".into());
                }
                read_at(f, at, bytes as usize)?
            };
            Ok(raw
                .chunks_exact(item as usize)
                .map(|v| match item {
                    2 => u64::from(u16_(v)),
                    4 => u64::from(u32_(v)),
                    _ => u64_(v),
                })
                .collect())
        };
        if item == 0 {
            continue;
        }
        match tag {
            256 => width = read_values(f)?.first().copied().unwrap_or(0) as u32,
            257 => height = read_values(f)?.first().copied().unwrap_or(0) as u32,
            273 | 324 => offsets = Some(read_values(f)?),
            279 | 325 => counts = Some(read_values(f)?),
            _ => {}
        }
    }
    let (Some(offsets), Some(counts)) = (offsets, counts) else {
        return Err("no image data in the directory".into());
    };
    if offsets.len() != counts.len() {
        return Err("damaged image directory".into());
    }
    let end = offsets
        .iter()
        .zip(&counts)
        .map(|(o, c)| o + c)
        .max()
        .unwrap_or(0);
    if end > len {
        return Err(format!("cut short: image data runs to byte {end} of {len}"));
    }
    Ok((width, height))
}

/// PNG: the signature, IHDR's size and the IEND chunk at the end.
fn png(f: &mut File, len: u64) -> Result<(u32, u32), String> {
    let h = read_at(f, 0, 24).map_err(|_| "not a PNG".to_string())?;
    if &h[..8] != b"\x89PNG\r\n\x1a\n" || &h[12..16] != b"IHDR" {
        return Err("not a PNG".into());
    }
    if len < 12 || read_at(f, len - 8, 4)? != b"IEND" {
        return Err("cut short: no end chunk".into());
    }
    let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    Ok((be(&h[16..]), be(&h[20..])))
}

/// JPEG: the start marker, a frame header's size and the end marker.
fn jpeg(f: &mut File, len: u64) -> Result<(u32, u32), String> {
    if read_at(f, 0, 2)? != [0xFF, 0xD8] {
        return Err("not a JPEG".into());
    }
    if read_at(f, len - 2, 2)? != [0xFF, 0xD9] {
        return Err("cut short: no end marker".into());
    }
    let mut at = 2;
    while at + 4 <= len {
        let m = read_at(f, at, 4)?;
        if m[0] != 0xFF {
            return Err("damaged JPEG header".into());
        }
        let seg = u64::from(u16::from_be_bytes([m[2], m[3]]));
        // Baseline, extended, progressive and lossless frame headers.
        if matches!(m[1], 0xC0..=0xC3) {
            let s = read_at(f, at + 4, 5)?;
            let h = u16::from_be_bytes([s[1], s[2]]);
            let w = u16::from_be_bytes([s[3], s[4]]);
            return Ok((u32::from(w), u32::from(h)));
        }
        at += 2 + seg;
    }
    Err("no frame header".into())
}

/// WebP: the RIFF size against the file's, and the canvas size of a VP8X, VP8 or VP8L chunk.
fn webp(f: &mut File, len: u64) -> Result<(u32, u32), String> {
    let h = read_at(f, 0, 30).map_err(|_| "not a WebP".to_string())?;
    if &h[..4] != b"RIFF" || &h[8..12] != b"WEBP" {
        return Err("not a WebP".into());
    }
    let riff = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
    if riff + 8 > len {
        return Err("cut short".into());
    }
    let le24 = |b: &[u8]| u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16;
    match &h[12..16] {
        b"VP8X" => Ok((le24(&h[24..]) + 1, le24(&h[27..]) + 1)),
        b"VP8 " => Ok((
            u32::from(u16::from_le_bytes([h[26], h[27]]) & 0x3FFF),
            u32::from(u16::from_le_bytes([h[28], h[29]]) & 0x3FFF),
        )),
        b"VP8L" => {
            let b = u32::from_le_bytes([h[21], h[22], h[23], h[24]]);
            Ok(((b & 0x3FFF) + 1, ((b >> 14) & 0x3FFF) + 1))
        }
        _ => Err("unknown WebP chunk".into()),
    }
}

/// AVIF: an `ftyp` box with the avif brand, top-level boxes that add up to the file, and the
/// size in the `ispe` property.
fn avif(f: &mut File, len: u64) -> Result<(u32, u32), String> {
    let h = read_at(f, 0, 12).map_err(|_| "not an AVIF".to_string())?;
    if &h[4..8] != b"ftyp" || &h[8..12] != b"avif" {
        return Err("not an AVIF".into());
    }
    let mut at = 0;
    let mut meta = None;
    while at < len {
        let b = read_at(f, at, 8)?;
        let size = u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        if size < 8 {
            return Err("damaged AVIF box".into());
        }
        if &b[4..8] == b"meta" {
            meta = Some((at, size));
        }
        at += size;
    }
    if at != len {
        return Err("cut short".into());
    }
    let (m, size) = meta.ok_or("no meta box")?;
    let body = read_at(f, m, size as usize)?;
    let i = body
        .windows(4)
        .position(|w| w == b"ispe")
        .ok_or("no image size")?;
    let be = |o: usize| {
        body.get(o..o + 4)
            .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    Ok((be(i + 8), be(i + 12)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{ExportOptions, ScanDocument};
    use crate::export::ExportSpec;
    use crate::image::Image;

    fn doc() -> ScanDocument {
        let mut img = Image::new(64, 48);
        for (i, v) in img.data.iter_mut().enumerate() {
            *v = ((i * 37) % 16000) as u16;
        }
        crate::workflow::document_from_scan(
            img,
            &Default::default(),
            crate::workflow::default_setting(crate::develop::Film::Positive),
            crate::document::DateTime::from_unix(0),
        )
    }

    #[test]
    fn every_format_reads_back_and_a_cut_file_fails() {
        let dir = std::env::temp_dir().join(format!("flexdrum-verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = doc();
        for format in Format::ALL {
            let p = dir.join(format!("x.{}", format.extension()));
            let spec = ExportSpec {
                format,
                ..ExportSpec::default()
            };
            crate::export::export(&d, &p, &spec, &ExportOptions::default()).unwrap();
            let (w, h) = check_written(&p, format).unwrap_or_else(|e| panic!("{format:?}: {e}"));
            assert!(w > 0 && h > 0, "{format:?}");
            if format != Format::Dng {
                assert_eq!((w, h), (64, 48), "{format:?}");
            }
            // Cut off the last tenth: every format notices.
            let bytes = std::fs::read(&p).unwrap();
            std::fs::write(&p, &bytes[..bytes.len() * 9 / 10]).unwrap();
            assert!(
                check_written(&p, format).is_err(),
                "{format:?} cut short passed"
            );
            std::fs::write(&p, b"").unwrap();
            assert!(check_written(&p, format).is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
