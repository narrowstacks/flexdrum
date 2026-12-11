//! JPEG XL through libjxl (`jxl-sys`, vendored and linked statically): the encoder for
//! [`crate::export::Format::Jxl`] exports, and a small decoder that reads back what was written
//! (the size for `verify`, the pixels and profile for tests).
//!
//! The export's own ICC profile is embedded, so a lossless file holds exactly the samples of a
//! TIFF of the same render. Lossy files are coded in libjxl's XYB space from that profile, so the
//! picture decodes close to the render in the same space. Quality 100 is lossless; below that,
//! libjxl's own quality to distance mapping (about what JPEG's quality means).
//!
//! The encoder takes the whole picture, like WebP and AVIF, as 8 or 16-bit samples.

use std::ffi::c_void;
use std::ptr;

use jxl_sys::*;

use crate::{Error, Result};

/// Samples for the encoder: one or three channels, interleaved.
pub enum Samples<'a> {
    U8(&'a [u8]),
    U16(&'a [u16]),
}

/// What goes into a JPEG XL file besides its pixels.
#[derive(Default)]
pub struct Boxes<'a> {
    pub icc: Option<&'a [u8]>,
    /// A TIFF-form EXIF block (starting with the byte order mark).
    pub exif: Option<&'a [u8]>,
    pub xmp: Option<&'a [u8]>,
}

fn err(what: &str) -> Error {
    Error::Format(format!("JPEG XL: {what}"))
}

/// An encoder and its thread pool, destroyed together.
struct Enc {
    enc: *mut JxlEncoder,
    runner: *mut c_void,
}

impl Drop for Enc {
    fn drop(&mut self) {
        // SAFETY: both were created by libjxl and are destroyed once, here.
        unsafe {
            JxlEncoderDestroy(self.enc);
            if !self.runner.is_null() {
                JxlThreadParallelRunnerDestroy(self.runner);
            }
        }
    }
}

fn ok(s: JxlEncoderStatus, what: &str) -> Result<()> {
    if s == JxlEncoderStatus::JXL_ENC_SUCCESS {
        Ok(())
    } else {
        Err(err(what))
    }
}

/// Encodes a `width` x `height` picture of `channels` (1 or 3) channels. `quality` is 1 to 100;
/// 100 is lossless.
pub fn encode(
    samples: Samples<'_>,
    (width, height): (usize, usize),
    channels: u32,
    quality: u8,
    boxes: &Boxes<'_>,
) -> Result<Vec<u8>> {
    let (bits, data_type, bytes, len) = match &samples {
        Samples::U8(s) => (
            8,
            JxlDataType::JXL_TYPE_UINT8,
            s.as_ptr().cast::<c_void>(),
            s.len(),
        ),
        Samples::U16(s) => (
            16,
            JxlDataType::JXL_TYPE_UINT16,
            s.as_ptr().cast::<c_void>(),
            s.len() * 2,
        ),
    };
    if len != width * height * channels as usize * (bits / 8) {
        return Err(err("the pixel buffer does not match the size"));
    }
    let lossless = quality >= 100;
    // SAFETY: every pointer handed to libjxl lives until the call returns (`samples` and `boxes`
    // until the end of this function); the encoder and runner are owned by `e` and destroyed
    // once; the output buffer grows as libjxl asks and is never read past what it wrote.
    unsafe {
        let enc = JxlEncoderCreate(ptr::null());
        if enc.is_null() {
            return Err(err("could not create the encoder"));
        }
        let threads = JxlThreadParallelRunnerDefaultNumWorkerThreads();
        let e = Enc {
            enc,
            runner: JxlThreadParallelRunnerCreate(ptr::null(), threads),
        };
        if !e.runner.is_null() {
            ok(
                JxlEncoderSetParallelRunner(e.enc, Some(JxlThreadParallelRunner), e.runner),
                "threads",
            )?;
        }
        let has_boxes = boxes.exif.is_some() || boxes.xmp.is_some();
        if has_boxes {
            ok(JxlEncoderUseBoxes(e.enc), "metadata boxes")?;
        }
        let mut info = std::mem::MaybeUninit::<JxlBasicInfo>::uninit();
        JxlEncoderInitBasicInfo(info.as_mut_ptr());
        let mut info = info.assume_init();
        info.xsize = width as u32;
        info.ysize = height as u32;
        info.bits_per_sample = bits as u32;
        info.num_color_channels = channels;
        // Lossless keeps the samples in the file's own profile; lossy codes in XYB.
        info.uses_original_profile = i32::from(lossless);
        ok(JxlEncoderSetBasicInfo(e.enc, &info), "image header")?;
        match boxes.icc {
            Some(icc) => ok(
                JxlEncoderSetICCProfile(e.enc, icc.as_ptr(), icc.len()),
                "color profile",
            )?,
            None => {
                let mut c = std::mem::MaybeUninit::<JxlColorEncoding>::uninit();
                JxlColorEncodingSetToSRGB(c.as_mut_ptr(), i32::from(channels == 1));
                let c = c.assume_init();
                ok(JxlEncoderSetColorEncoding(e.enc, &c), "color encoding")?;
            }
        }
        let fs = JxlEncoderFrameSettingsCreate(e.enc, ptr::null());
        if fs.is_null() {
            return Err(err("could not create frame settings"));
        }
        if lossless {
            ok(JxlEncoderSetFrameLossless(fs, 1), "lossless")?;
            ok(JxlEncoderSetFrameDistance(fs, 0.0), "distance")?;
        } else {
            let d = JxlEncoderDistanceFromQuality(f32::from(quality.max(1)));
            ok(JxlEncoderSetFrameDistance(fs, d), "distance")?;
        }
        let format = JxlPixelFormat {
            num_channels: channels,
            data_type,
            endianness: JxlEndianness::JXL_NATIVE_ENDIAN,
            align: 0,
        };
        if let Some(exif) = boxes.exif {
            // The Exif box starts with the offset of the TIFF header within it: 0.
            let mut b = vec![0u8; 4];
            b.extend_from_slice(exif);
            ok(
                JxlEncoderAddBox(e.enc, c"Exif".as_ptr(), b.as_ptr(), b.len(), 0),
                "EXIF",
            )?;
        }
        if let Some(xmp) = boxes.xmp {
            ok(
                JxlEncoderAddBox(e.enc, c"xml ".as_ptr(), xmp.as_ptr(), xmp.len(), 0),
                "XMP",
            )?;
        }
        if has_boxes {
            JxlEncoderCloseBoxes(e.enc);
        }
        ok(
            JxlEncoderAddImageFrame(fs, &format, bytes, len),
            "the encoder refused the pixels",
        )?;
        JxlEncoderCloseInput(e.enc);
        let mut out = vec![0u8; 64 * 1024];
        let mut used = 0;
        loop {
            let mut next = out.as_mut_ptr().add(used);
            let mut avail = out.len() - used;
            let s = JxlEncoderProcessOutput(e.enc, &mut next, &mut avail);
            used = out.len() - avail;
            match s {
                JxlEncoderStatus::JXL_ENC_SUCCESS => break,
                JxlEncoderStatus::JXL_ENC_NEED_MORE_OUTPUT => out.resize(out.len() * 2, 0),
                _ => return Err(err("encoding failed")),
            }
        }
        out.truncate(used);
        drop(e);
        Ok(out)
    }
}

/// What a JPEG XL file holds, decoded.
pub struct Decoded {
    pub width: usize,
    pub height: usize,
    pub channels: u32,
    pub bits: u32,
    /// The samples as 16-bit values (0..65535), interleaved; empty when only the header was read.
    pub pixels: Vec<u16>,
    /// The profile of the decoded samples (the file's own for lossless).
    pub icc: Vec<u8>,
}

struct Dec(*mut JxlDecoder);

impl Drop for Dec {
    fn drop(&mut self) {
        // SAFETY: created by libjxl and destroyed once, here.
        unsafe { JxlDecoderDestroy(self.0) }
    }
}

/// Decodes `bytes`; with `pixels` false only the header (size, channels, depth) is read.
pub fn decode(bytes: &[u8], pixels: bool) -> Result<Decoded> {
    // SAFETY: `bytes` and the output buffer outlive the decoder's use of them (the decoder is
    // destroyed before this returns); the buffer has the size libjxl asked for.
    unsafe {
        let d = JxlDecoderCreate(ptr::null());
        if d.is_null() {
            return Err(err("could not create the decoder"));
        }
        let d = Dec(d);
        let mut events = JxlDecoderStatus::JXL_DEC_BASIC_INFO as i32;
        if pixels {
            events |= JxlDecoderStatus::JXL_DEC_COLOR_ENCODING as i32
                | JxlDecoderStatus::JXL_DEC_FULL_IMAGE as i32;
        }
        if JxlDecoderSubscribeEvents(d.0, events) != JxlDecoderStatus::JXL_DEC_SUCCESS {
            return Err(err("decoder events"));
        }
        JxlDecoderSetInput(d.0, bytes.as_ptr(), bytes.len());
        JxlDecoderCloseInput(d.0);
        let mut out = Decoded {
            width: 0,
            height: 0,
            channels: 0,
            bits: 0,
            pixels: Vec::new(),
            icc: Vec::new(),
        };
        let mut format = JxlPixelFormat {
            num_channels: 3,
            data_type: JxlDataType::JXL_TYPE_UINT16,
            endianness: JxlEndianness::JXL_NATIVE_ENDIAN,
            align: 0,
        };
        loop {
            match JxlDecoderProcessInput(d.0) {
                JxlDecoderStatus::JXL_DEC_BASIC_INFO => {
                    let mut info = std::mem::MaybeUninit::<JxlBasicInfo>::uninit();
                    if JxlDecoderGetBasicInfo(d.0, info.as_mut_ptr())
                        != JxlDecoderStatus::JXL_DEC_SUCCESS
                    {
                        return Err(err("unreadable header"));
                    }
                    let info = info.assume_init();
                    out.width = info.xsize as usize;
                    out.height = info.ysize as usize;
                    out.channels = info.num_color_channels;
                    out.bits = info.bits_per_sample;
                    format.num_channels = info.num_color_channels;
                    if !pixels {
                        return Ok(out);
                    }
                }
                JxlDecoderStatus::JXL_DEC_COLOR_ENCODING => {
                    let target = JxlColorProfileTarget::JXL_COLOR_PROFILE_TARGET_DATA;
                    let mut n = 0;
                    if JxlDecoderGetICCProfileSize(d.0, target, &mut n)
                        == JxlDecoderStatus::JXL_DEC_SUCCESS
                    {
                        out.icc = vec![0; n];
                        JxlDecoderGetColorAsICCProfile(d.0, target, out.icc.as_mut_ptr(), n);
                    }
                }
                JxlDecoderStatus::JXL_DEC_NEED_IMAGE_OUT_BUFFER => {
                    let mut n = 0;
                    JxlDecoderImageOutBufferSize(d.0, &format, &mut n);
                    out.pixels = vec![0u16; n / 2];
                    if JxlDecoderSetImageOutBuffer(d.0, &format, out.pixels.as_mut_ptr().cast(), n)
                        != JxlDecoderStatus::JXL_DEC_SUCCESS
                    {
                        return Err(err("output buffer"));
                    }
                }
                JxlDecoderStatus::JXL_DEC_FULL_IMAGE => {}
                JxlDecoderStatus::JXL_DEC_SUCCESS => return Ok(out),
                JxlDecoderStatus::JXL_DEC_NEED_MORE_INPUT => {
                    return Err(err("the file is cut short"));
                }
                _ => return Err(err("not a valid JPEG XL file")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(w: usize, h: usize) -> Vec<u16> {
        (0..w * h * 3).map(|i| ((i * 977) % 65536) as u16).collect()
    }

    #[test]
    fn lossless_16_bit_round_trips_exactly_with_its_profile() {
        let (w, h) = (37, 21);
        let px = ramp(w, h);
        let icc = crate::icc::output_profile(crate::icc::OutputSpace::ProPhoto).unwrap();
        let bytes = encode(
            Samples::U16(&px),
            (w, h),
            3,
            100,
            &Boxes {
                icc: Some(&icc),
                ..Boxes::default()
            },
        )
        .unwrap();
        // A bare codestream or a container: both start with JPEG XL's signatures.
        assert!(
            bytes.starts_with(&[0xff, 0x0a])
                || bytes.starts_with(&[0, 0, 0, 0x0c, b'J', b'X', b'L', b' '])
        );
        let d = decode(&bytes, true).unwrap();
        assert_eq!((d.width, d.height, d.channels, d.bits), (w, h, 3, 16));
        assert_eq!(d.pixels, px);
        assert_eq!(&d.icc[..], &icc[..]);
        let head = decode(&bytes, false).unwrap();
        assert_eq!((head.width, head.height), (w, h));
        assert!(head.pixels.is_empty());
    }

    #[test]
    fn lossy_8_bit_is_close_and_smaller_with_boxes() {
        let (w, h) = (64, 48);
        let xmp = b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>";
        let boxes = Boxes {
            icc: None,
            exif: Some(b"II*\0\x08\0\0\0\0\0"),
            xmp: Some(xmp),
        };
        // A smooth picture decodes close to what went in.
        let smooth: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i % w * 4) as u8, (i / w * 5) as u8, 128])
            .collect();
        let lossy = encode(Samples::U8(&smooth), (w, h), 3, 90, &boxes).unwrap();
        assert!(lossy.windows(4).any(|b| b == b"xml "));
        let d = decode(&lossy, true).unwrap();
        assert_eq!((d.width, d.height, d.bits), (w, h, 8));
        let err: f64 = d
            .pixels
            .iter()
            .zip(&smooth)
            .map(|(a, b)| f64::from((i32::from(*a >> 8) - i32::from(*b)).abs()))
            .sum::<f64>()
            / smooth.len() as f64;
        assert!(err < 2.0, "mean error {err}");
        // Grain, like a scan: lossy is smaller than lossless.
        let mut seed = 1u32;
        let grainy: Vec<u8> = smooth
            .iter()
            .map(|v| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                v.saturating_add((seed >> 27) as u8)
            })
            .collect();
        let lossy = encode(Samples::U8(&grainy), (w, h), 3, 90, &boxes).unwrap();
        let lossless = encode(Samples::U8(&grainy), (w, h), 3, 100, &boxes).unwrap();
        assert!(
            lossy.len() < lossless.len(),
            "{} {}",
            lossy.len(),
            lossless.len()
        );
    }

    #[test]
    fn gray_and_bad_input() {
        let px = vec![1000u16; 10 * 10];
        let bytes = encode(Samples::U16(&px), (10, 10), 1, 100, &Boxes::default()).unwrap();
        let d = decode(&bytes, true).unwrap();
        assert_eq!(d.channels, 1);
        assert!(encode(Samples::U16(&px), (11, 10), 1, 100, &Boxes::default()).is_err());
        assert!(decode(b"not a picture", false).is_err());
    }
}
