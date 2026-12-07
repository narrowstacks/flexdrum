//! A small PDF 1.4 writer for contact sheets: one page per sheet page, each frame a JPEG image
//! (DCTDecode) in an ICCBased color space with the sheet's output profile, and text in the
//! embedded built-in font (TrueType, WinAnsiEncoding). Content streams and the font are
//! deflated.

use std::fmt::Write as _;
use std::io::Write as _;

use super::font::{self, PDF_NAME};
use super::{Mark, SheetFrame, SheetOptions, SheetPlan, frame_jpeg};
use crate::Result;

const CATALOG: usize = 1;
const PAGES: usize = 2;
const FONT: usize = 3;
const FONT_DESCRIPTOR: usize = 4;
const FONT_FILE: usize = 5;
const ICC: usize = 6;
const INFO: usize = 7;
/// The first frame image; pages and their contents follow the images.
const FIRST_IMAGE: usize = 8;

struct Writer {
    out: Vec<u8>,
    /// Byte offset of each object, by number (0 unused).
    offsets: Vec<usize>,
}

impl Writer {
    fn object(&mut self, id: usize, dict: &str, stream: Option<&[u8]>) {
        if self.offsets.len() <= id {
            self.offsets.resize(id + 1, 0);
        }
        self.offsets[id] = self.out.len();
        let _ = write!(self.out, "{id} 0 obj\n{dict}\n");
        if let Some(s) = stream {
            self.out.extend_from_slice(b"stream\n");
            self.out.extend_from_slice(s);
            self.out.extend_from_slice(b"\nendstream\n");
        }
        self.out.extend_from_slice(b"endobj\n");
    }
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(data);
    z.finish().unwrap_or_default()
}

/// A number for a content stream: at most three decimals, no trailing zeros.
fn num(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// A PDF literal string of printable text in WinAnsi bytes.
fn literal(s: &str) -> String {
    let mut out = String::from("(");
    for c in s.chars() {
        let b = font::win_ansi(c).unwrap_or(b'?');
        match b {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(b));
            }
            0x20..=0x7E => out.push(char::from(b)),
            _ => {
                let _ = write!(out, "\\{b:03o}");
            }
        }
    }
    out.push(')');
    out
}

/// A text string for the document information (UTF-16BE with a byte order mark, in hex).
fn text_string(s: &str) -> String {
    let mut out = String::from("<FEFF");
    for u in s.encode_utf16() {
        let _ = write!(out, "{u:04X}");
    }
    out.push('>');
    out
}

fn content(marks: &[Mark], page_h: f32) -> String {
    let mut c = String::new();
    for m in marks {
        match m {
            Mark::Image { frame, rect } => {
                let _ = writeln!(
                    c,
                    "q {} 0 0 {} {} {} cm /Im{frame} Do Q",
                    num(rect.w),
                    num(rect.h),
                    num(rect.x),
                    num(page_h - rect.y - rect.h)
                );
            }
            Mark::Text {
                x,
                y,
                size,
                gray,
                text,
            } => {
                if text.is_empty() {
                    continue;
                }
                let _ = writeln!(
                    c,
                    "BT /F1 {} Tf {} g 1 0 0 1 {} {} Tm {} Tj ET",
                    num(*size),
                    num(*gray),
                    num(*x),
                    num(page_h - y),
                    literal(text)
                );
            }
            Mark::Rule { rect, gray } => {
                let _ = writeln!(
                    c,
                    "{} g {} {} {} {} re f",
                    num(*gray),
                    num(rect.x),
                    num(page_h - rect.y - rect.h),
                    num(rect.w),
                    num(rect.h)
                );
            }
        }
    }
    c
}

/// The whole PDF.
pub(super) fn write(
    plan: &SheetPlan,
    pages: &[Vec<Mark>],
    frames: &[SheetFrame],
    opts: &SheetOptions,
    icc: &[u8],
    title: &str,
) -> Result<Vec<u8>> {
    let mut w = Writer {
        out: b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec(),
        offsets: vec![0],
    };
    let page_id = |n: usize| FIRST_IMAGE + frames.len() + 2 * n;
    let (pw, ph) = plan.page;

    w.object(
        CATALOG,
        &format!("<< /Type /Catalog /Pages {PAGES} 0 R >>"),
        None,
    );
    let kids: Vec<String> = (0..pages.len())
        .map(|n| format!("{} 0 R", page_id(n)))
        .collect();
    w.object(
        PAGES,
        &format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        ),
        None,
    );

    // The font: widths of every WinAnsi code in thousandths of the size.
    let f = font::font();
    let per_mille = 1000.0 / f.upem;
    let widths: Vec<String> = (32u8..=255)
        .map(|b| {
            let adv = font::from_win_ansi(b).map_or(0.0, |c| f.advance(c));
            format!("{}", (adv * per_mille).round() as i64)
        })
        .collect();
    w.object(
        FONT,
        &format!(
            "<< /Type /Font /Subtype /TrueType /BaseFont /{PDF_NAME} /FirstChar 32 \
             /LastChar 255 /Widths [{}] /Encoding /WinAnsiEncoding /FontDescriptor \
             {FONT_DESCRIPTOR} 0 R >>",
            widths.join(" ")
        ),
        None,
    );
    let (ascent, descent, cap, bbox) = f.metrics();
    let pm = |v: i16| (f32::from(v) * per_mille).round() as i64;
    w.object(
        FONT_DESCRIPTOR,
        &format!(
            "<< /Type /FontDescriptor /FontName /{PDF_NAME} /Flags 32 /FontBBox [{} {} {} {}] \
             /ItalicAngle 0 /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 \
             {FONT_FILE} 0 R >>",
            pm(bbox[0]),
            pm(bbox[1]),
            pm(bbox[2]),
            pm(bbox[3]),
            pm(ascent),
            pm(descent),
            pm(cap)
        ),
        None,
    );
    let font_data = deflate(font::DATA);
    w.object(
        FONT_FILE,
        &format!(
            "<< /Length {} /Length1 {} /Filter /FlateDecode >>",
            font_data.len(),
            font::DATA.len()
        ),
        Some(&font_data),
    );
    let icc_data = deflate(icc);
    w.object(
        ICC,
        &format!(
            "<< /N 3 /Alternate /DeviceRGB /Length {} /Filter /FlateDecode >>",
            icc_data.len()
        ),
        Some(&icc_data),
    );
    let date = chrono::Utc::now().format("D:%Y%m%d%H%M%SZ");
    w.object(
        INFO,
        &format!(
            "<< /Title {} /Producer {} /Creator {} /CreationDate ({date}) >>",
            text_string(title),
            text_string(crate::document::SOFTWARE),
            text_string("Flexdrum contact sheet"),
        ),
        None,
    );

    for (i, fr) in frames.iter().enumerate() {
        let jpeg = frame_jpeg(&fr.image, opts.quality)?;
        w.object(
            FIRST_IMAGE + i,
            &format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace [/ICCBased {ICC} 0 R] \
                 /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
                fr.image.width,
                fr.image.height,
                jpeg.len()
            ),
            Some(&jpeg),
        );
    }

    for (n, marks) in pages.iter().enumerate() {
        let images: Vec<String> = marks
            .iter()
            .filter_map(|m| match m {
                Mark::Image { frame, .. } => {
                    Some(format!("/Im{frame} {} 0 R", FIRST_IMAGE + frame))
                }
                _ => None,
            })
            .collect();
        let xobjects = if images.is_empty() {
            String::new()
        } else {
            format!(" /XObject << {} >>", images.join(" "))
        };
        w.object(
            page_id(n),
            &format!(
                "<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {} {}] /Resources << /Font \
                 << /F1 {FONT} 0 R >>{xobjects} /ProcSet [/PDF /Text /ImageC] >> /Contents {} \
                 0 R >>",
                num(pw),
                num(ph),
                page_id(n) + 1
            ),
            None,
        );
        let stream = deflate(content(marks, ph).as_bytes());
        w.object(
            page_id(n) + 1,
            &format!("<< /Length {} /Filter /FlateDecode >>", stream.len()),
            Some(&stream),
        );
    }

    let xref = w.out.len();
    let count = w.offsets.len();
    let mut tail = format!("xref\n0 {count}\n0000000000 65535 f \n");
    for &o in &w.offsets[1..] {
        let _ = writeln!(tail, "{o:010} 00000 n ");
    }
    let _ = write!(
        tail,
        "trailer\n<< /Size {count} /Root {CATALOG} 0 R /Info {INFO} 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    );
    w.out.extend_from_slice(tail.as_bytes());
    Ok(w.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_and_numbers_are_written_as_pdf_wants() {
        assert_eq!(literal("a(b)\\c"), "(a\\(b\\)\\\\c)");
        assert_eq!(literal("\u{e9}\u{2013}"), "(\\351\\226)");
        assert_eq!(num(1.5), "1.5");
        assert_eq!(num(2.0), "2");
        assert_eq!(num(-0.0001), "0");
        assert_eq!(text_string("A"), "<FEFF0041>");
    }
}
