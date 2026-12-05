//! Minimal baseline TIFF reader and writer: chunky strips, either byte order, any private tags,
//! uncompressed or Deflate with the horizontal predictor. Enough for 3F files (always
//! uncompressed) and plain exports.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::{Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteOrder {
    Big,
    Little,
}

impl ByteOrder {
    pub fn u16(self, v: u16) -> [u8; 2] {
        match self {
            ByteOrder::Big => v.to_be_bytes(),
            ByteOrder::Little => v.to_le_bytes(),
        }
    }
    pub fn u32(self, v: u32) -> [u8; 4] {
        match self {
            ByteOrder::Big => v.to_be_bytes(),
            ByteOrder::Little => v.to_le_bytes(),
        }
    }
    pub fn read_u16(self, b: &[u8]) -> u16 {
        let a = [b[0], b[1]];
        match self {
            ByteOrder::Big => u16::from_be_bytes(a),
            ByteOrder::Little => u16::from_le_bytes(a),
        }
    }
    pub fn read_u32(self, b: &[u8]) -> u32 {
        let a = [b[0], b[1], b[2], b[3]];
        match self {
            ByteOrder::Big => u32::from_be_bytes(a),
            ByteOrder::Little => u32::from_le_bytes(a),
        }
    }
}

pub mod tag {
    pub const NEW_SUBFILE_TYPE: u16 = 0xFE;
    pub const IMAGE_WIDTH: u16 = 0x100;
    pub const IMAGE_LENGTH: u16 = 0x101;
    pub const BITS_PER_SAMPLE: u16 = 0x102;
    pub const COMPRESSION: u16 = 0x103;
    pub const PREDICTOR: u16 = 0x13D;
    pub const PHOTOMETRIC: u16 = 0x106;
    pub const IMAGE_DESCRIPTION: u16 = 0x10E;
    pub const STRIP_OFFSETS: u16 = 0x111;
    pub const SAMPLES_PER_PIXEL: u16 = 0x115;
    pub const ROWS_PER_STRIP: u16 = 0x116;
    pub const STRIP_BYTE_COUNTS: u16 = 0x117;
    pub const X_RESOLUTION: u16 = 0x11A;
    pub const Y_RESOLUTION: u16 = 0x11B;
    pub const PLANAR_CONFIG: u16 = 0x11C;
    pub const RESOLUTION_UNIT: u16 = 0x128;
    pub const SOFTWARE: u16 = 0x131;
    pub const DATE_TIME: u16 = 0x132;
    pub const IPTC: u16 = 0x83BB;
    pub const IPTC_KODAK: u16 = 0x8568;
    pub const PHOTOSHOP: u16 = 0x8649;
    pub const ICC_PROFILE: u16 = 0x8773;
    pub const SOURCE_INFO: u16 = 0xB4C7;
    pub const SETTINGS_BINARY: u16 = 0xB4C5;
    pub const SETTINGS_XML: u16 = 0xC519;
    pub const THUMBNAIL: u16 = 0xC51A;
    pub const THUMBNAIL_LEGACY: u16 = 0xB4C1;
}

pub mod ty {
    pub const BYTE: u16 = 1;
    pub const ASCII: u16 = 2;
    pub const SHORT: u16 = 3;
    pub const LONG: u16 = 4;
    pub const RATIONAL: u16 = 5;
    pub const UNDEFINED: u16 = 7;
}

fn type_size(t: u16) -> usize {
    match t {
        ty::SHORT => 2,
        ty::LONG => 4,
        ty::RATIONAL => 8,
        _ => 1,
    }
}

/// A tag value already encoded in the file's byte order.
#[derive(Clone, Debug)]
pub struct Entry {
    pub tag: u16,
    pub ty: u16,
    pub count: u32,
    pub bytes: Vec<u8>,
}

impl Entry {
    pub fn shorts(o: ByteOrder, tag: u16, v: &[u16]) -> Entry {
        Entry {
            tag,
            ty: ty::SHORT,
            count: v.len() as u32,
            bytes: v.iter().flat_map(|x| o.u16(*x)).collect(),
        }
    }
    pub fn longs(o: ByteOrder, tag: u16, v: &[u32]) -> Entry {
        Entry {
            tag,
            ty: ty::LONG,
            count: v.len() as u32,
            bytes: v.iter().flat_map(|x| o.u32(*x)).collect(),
        }
    }
    pub fn rational(o: ByteOrder, tag: u16, num: u32, den: u32) -> Entry {
        let mut bytes = o.u32(num).to_vec();
        bytes.extend(o.u32(den));
        Entry {
            tag,
            ty: ty::RATIONAL,
            count: 1,
            bytes,
        }
    }
    pub fn ascii(tag: u16, s: &str) -> Entry {
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        Entry {
            tag,
            ty: ty::ASCII,
            count: bytes.len() as u32,
            bytes,
        }
    }
    pub fn bytes(tag: u16, ty: u16, b: Vec<u8>) -> Entry {
        let count = (b.len() / type_size(ty)) as u32;
        Entry {
            tag,
            ty,
            count,
            bytes: b,
        }
    }
}

/// Streams the pixel bytes of one IFD, already encoded in the file's byte order.
pub type PixelWriter<'a> = Box<dyn FnMut(&mut dyn Write) -> io::Result<()> + 'a>;

pub struct IfdSpec<'a> {
    pub width: u32,
    pub height: u32,
    pub bits: u16,
    pub samples: u16,
    pub photometric: u16,
    /// Extra tags (resolution, private tags, ...). Image structure tags are added here.
    pub entries: Vec<Entry>,
    pub pixels: PixelWriter<'a>,
    /// Rows per strip; `None` = one strip, which FlexColor writes and expects.
    pub rows_per_strip: Option<u32>,
    /// Write PlanarConfiguration (chunky, 1). It is the TIFF default, and FlexColor omits it.
    pub planar_config: bool,
    /// Compress each strip with Deflate (Adobe, compression 8) after the horizontal predictor
    /// (predictor 2, per row and per sample, 16-bit aware). Never for 3F IFD0: FlexColor's reader
    /// expects uncompressed data.
    pub deflate: bool,
}

/// COMPRESSION value for Adobe-style Deflate.
const DEFLATE: u32 = 8;
/// The older, equivalent code some writers emit.
const DEFLATE_OLD: u32 = 32946;

/// Horizontal differencing of one row in place (predictor 2). 16-bit samples are differenced as
/// 16-bit values in the file's byte order, not byte by byte.
fn predict_row(o: ByteOrder, bits: u16, samples: usize, row: &mut [u8]) {
    if bits == 16 {
        let mut prev = vec![0u16; samples];
        for px in row.chunks_exact_mut(2 * samples) {
            for (c, p) in prev.iter_mut().enumerate() {
                let v = o.read_u16(&px[2 * c..]);
                px[2 * c..2 * c + 2].copy_from_slice(&o.u16(v.wrapping_sub(*p)));
                *p = v;
            }
        }
    } else {
        for i in (samples..row.len()).rev() {
            row[i] = row[i].wrapping_sub(row[i - samples]);
        }
    }
}

/// Inverse of [`predict_row`].
fn unpredict_row(o: ByteOrder, bits: u16, samples: usize, row: &mut [u8]) {
    if bits == 16 {
        let mut acc = vec![0u16; samples];
        for px in row.chunks_exact_mut(2 * samples) {
            for (c, a) in acc.iter_mut().enumerate() {
                *a = a.wrapping_add(o.read_u16(&px[2 * c..]));
                px[2 * c..2 * c + 2].copy_from_slice(&o.u16(*a));
            }
        }
    } else {
        for i in samples..row.len() {
            row[i] = row[i].wrapping_add(row[i - samples]);
        }
    }
}

/// Collects the pixel stream into strips, predicts and deflates each, and writes it out.
struct StripEncoder<'a, W: Write + Seek> {
    w: &'a mut W,
    order: ByteOrder,
    bits: u16,
    samples: usize,
    row_bytes: usize,
    strip_bytes: usize,
    buf: Vec<u8>,
    offsets: Vec<u32>,
    counts: Vec<u32>,
}

impl<W: Write + Seek> StripEncoder<'_, W> {
    fn emit(&mut self, mut strip: Vec<u8>) -> io::Result<()> {
        for row in strip.chunks_mut(self.row_bytes) {
            predict_row(self.order, self.bits, self.samples, row);
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&strip)?;
        let packed = z.finish()?;
        self.offsets.push(self.w.stream_position()? as u32);
        self.counts.push(packed.len() as u32);
        self.w.write_all(&packed)
    }

    fn finish(mut self) -> io::Result<(Vec<u32>, Vec<u32>)> {
        if !self.buf.is_empty() {
            let rest = std::mem::take(&mut self.buf);
            self.emit(rest)?;
        }
        Ok((self.offsets, self.counts))
    }
}

impl<W: Write + Seek> Write for StripEncoder<'_, W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        while self.buf.len() >= self.strip_bytes {
            let rest = self.buf.split_off(self.strip_bytes);
            let strip = std::mem::replace(&mut self.buf, rest);
            self.emit(strip)?;
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl IfdSpec<'_> {
    fn row_bytes(&self) -> u64 {
        u64::from(self.width) * u64::from(self.samples) * u64::from(self.bits) / 8
    }
}

fn align2<W: Write + Seek>(w: &mut W) -> io::Result<u64> {
    let p = w.stream_position()?;
    if p % 2 == 1 {
        w.write_all(&[0])?;
        return Ok(p + 1);
    }
    Ok(p)
}

/// Writes a TIFF with one IFD per spec, chained in order.
pub fn write(path: &Path, order: ByteOrder, ifds: Vec<IfdSpec<'_>>) -> Result<()> {
    let mut w = BufWriter::new(File::create(path)?);
    let magic: &[u8] = if order == ByteOrder::Big {
        b"MM"
    } else {
        b"II"
    };
    w.write_all(magic)?;
    w.write_all(&order.u16(42))?;
    w.write_all(&[0; 4])?;
    let mut next_ptr_at = 4u64;

    for mut spec in ifds {
        let total = spec.row_bytes() * u64::from(spec.height);
        if total > u64::from(u32::MAX) - 0x0100_0000 {
            return Err(Error::Format(format!(
                "image of {total} bytes needs BigTIFF, not supported yet"
            )));
        }
        let rps = spec.rows_per_strip.unwrap_or(spec.height.max(1)).max(1);
        let data_at = align2(&mut w)?;
        let (offsets, counts) = if spec.deflate {
            let mut enc = StripEncoder {
                w: &mut w,
                order,
                bits: spec.bits,
                samples: usize::from(spec.samples),
                row_bytes: spec.row_bytes() as usize,
                strip_bytes: (u64::from(rps) * spec.row_bytes()) as usize,
                buf: Vec::new(),
                offsets: Vec::new(),
                counts: Vec::new(),
            };
            (spec.pixels)(&mut enc)?;
            enc.finish()?
        } else {
            (spec.pixels)(&mut w)?;
            let written = w.stream_position()? - data_at;
            if written != total {
                return Err(Error::Format(format!(
                    "pixel writer produced {written} bytes, expected {total}"
                )));
            }
            let strips = spec.height.div_ceil(rps).max(1);
            let mut offsets = Vec::new();
            let mut counts = Vec::new();
            for s in 0..strips {
                let rows = rps.min(spec.height - s * rps);
                offsets.push((data_at + u64::from(s * rps) * spec.row_bytes()) as u32);
                counts.push((u64::from(rows) * spec.row_bytes()) as u32);
            }
            (offsets, counts)
        };

        let o = order;
        let mut entries = spec.entries;
        entries.push(Entry::longs(o, tag::IMAGE_WIDTH, &[spec.width]));
        entries.push(Entry::longs(o, tag::IMAGE_LENGTH, &[spec.height]));
        entries.push(Entry::shorts(
            o,
            tag::BITS_PER_SAMPLE,
            &vec![spec.bits; spec.samples as usize],
        ));
        let compression = if spec.deflate { DEFLATE as u16 } else { 1 };
        entries.push(Entry::shorts(o, tag::COMPRESSION, &[compression]));
        if spec.deflate {
            entries.push(Entry::shorts(o, tag::PREDICTOR, &[2]));
        }
        entries.push(Entry::shorts(o, tag::PHOTOMETRIC, &[spec.photometric]));
        entries.push(Entry::longs(o, tag::STRIP_OFFSETS, &offsets));
        entries.push(Entry::shorts(o, tag::SAMPLES_PER_PIXEL, &[spec.samples]));
        entries.push(Entry::longs(o, tag::ROWS_PER_STRIP, &[rps]));
        entries.push(Entry::longs(o, tag::STRIP_BYTE_COUNTS, &counts));
        if spec.planar_config {
            entries.push(Entry::shorts(o, tag::PLANAR_CONFIG, &[1]));
        }
        entries.sort_by_key(|e| e.tag);
        entries.dedup_by_key(|e| e.tag);

        // Out-of-line payloads, word aligned.
        let mut value_fields = Vec::with_capacity(entries.len());
        for e in &entries {
            if e.bytes.len() <= 4 {
                let mut v = e.bytes.clone();
                v.resize(4, 0);
                value_fields.push(v);
            } else {
                let at = align2(&mut w)?;
                w.write_all(&e.bytes)?;
                value_fields.push(o.u32(at as u32).to_vec());
            }
        }
        let ifd_at = align2(&mut w)?;
        w.write_all(&o.u16(entries.len() as u16))?;
        for (e, v) in entries.iter().zip(&value_fields) {
            w.write_all(&o.u16(e.tag))?;
            w.write_all(&o.u16(e.ty))?;
            w.write_all(&o.u32(e.count))?;
            w.write_all(v)?;
        }
        let this_next = w.stream_position()?;
        w.write_all(&[0; 4])?;
        let end = w.stream_position()?;
        w.seek(SeekFrom::Start(next_ptr_at))?;
        w.write_all(&o.u32(ifd_at as u32))?;
        w.seek(SeekFrom::Start(end))?;
        next_ptr_at = this_next;
    }
    w.flush()?;
    Ok(())
}

/// One parsed IFD: raw tag values in file byte order.
#[derive(Clone, Debug, Default)]
pub struct Ifd {
    pub entries: Vec<Entry>,
}

impl Ifd {
    pub fn get(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|e| e.tag == tag)
    }

    /// Integer values of a SHORT or LONG tag.
    pub fn uints(&self, o: ByteOrder, tag: u16) -> Option<Vec<u32>> {
        let e = self.get(tag)?;
        Some(match e.ty {
            ty::SHORT => e
                .bytes
                .chunks_exact(2)
                .map(|b| u32::from(o.read_u16(b)))
                .collect(),
            ty::LONG => e.bytes.chunks_exact(4).map(|b| o.read_u32(b)).collect(),
            ty::BYTE | ty::UNDEFINED => e.bytes.iter().map(|b| u32::from(*b)).collect(),
            _ => return None,
        })
    }

    pub fn uint(&self, o: ByteOrder, tag: u16) -> Option<u32> {
        self.uints(o, tag)?.first().copied()
    }

    pub fn rational(&self, o: ByteOrder, tag: u16) -> Option<f64> {
        let e = self
            .get(tag)
            .filter(|e| e.ty == ty::RATIONAL && e.bytes.len() >= 8)?;
        let (n, d) = (o.read_u32(&e.bytes[0..4]), o.read_u32(&e.bytes[4..8]));
        (d != 0).then(|| f64::from(n) / f64::from(d))
    }
}

pub struct TiffFile {
    file: BufReader<File>,
    pub order: ByteOrder,
    pub ifds: Vec<Ifd>,
}

/// Decoded pixels of one IFD.
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub samples: usize,
    pub bits: u16,
    /// Samples in native order (8-bit values are widened to u16 unchanged).
    pub data: Vec<u16>,
}

impl TiffFile {
    pub fn open(path: &Path) -> Result<TiffFile> {
        let mut file = BufReader::new(File::open(path)?);
        let mut h = [0u8; 8];
        file.read_exact(&mut h)?;
        let order = match &h[0..2] {
            b"MM" => ByteOrder::Big,
            b"II" => ByteOrder::Little,
            _ => return Err(Error::Format("not a TIFF file".into())),
        };
        if order.read_u16(&h[2..4]) != 42 {
            return Err(Error::Format(
                "not a classic TIFF (BigTIFF is not supported)".into(),
            ));
        }
        let len = file.get_ref().metadata()?.len();
        let mut next = u64::from(order.read_u32(&h[4..8]));
        let mut ifds = Vec::new();
        while next != 0 && ifds.len() < 16 {
            if next + 2 > len {
                return Err(Error::Format("IFD offset past end of file".into()));
            }
            file.seek(SeekFrom::Start(next))?;
            let mut nb = [0u8; 2];
            file.read_exact(&mut nb)?;
            let n = order.read_u16(&nb) as usize;
            let mut raw = vec![0u8; n * 12 + 4];
            file.read_exact(&mut raw)?;
            let mut ifd = Ifd::default();
            for e in raw[..n * 12].chunks_exact(12) {
                let tag = order.read_u16(&e[0..2]);
                let t = order.read_u16(&e[2..4]);
                let count = order.read_u32(&e[4..8]);
                let size = type_size(t) as u64 * u64::from(count);
                let bytes = if size <= 4 {
                    e[8..8 + size as usize].to_vec()
                } else {
                    let at = u64::from(order.read_u32(&e[8..12]));
                    if at + size > len {
                        log::warn!("tag {tag:#06x} payload past end of file, skipped");
                        continue;
                    }
                    let pos = file.stream_position()?;
                    file.seek(SeekFrom::Start(at))?;
                    let mut b = vec![0u8; size as usize];
                    file.read_exact(&mut b)?;
                    file.seek(SeekFrom::Start(pos))?;
                    b
                };
                ifd.entries.push(Entry {
                    tag,
                    ty: t,
                    count,
                    bytes,
                });
            }
            next = u64::from(order.read_u32(&raw[n * 12..]));
            ifds.push(ifd);
        }
        if ifds.is_empty() {
            return Err(Error::Format("TIFF has no image directory".into()));
        }
        Ok(TiffFile { file, order, ifds })
    }

    pub fn read_pixels(&mut self, index: usize) -> Result<Pixels> {
        let o = self.order;
        let ifd = self
            .ifds
            .get(index)
            .ok_or_else(|| Error::Format(format!("no IFD {index}")))?;
        let need = |t: u16| {
            ifd.uint(o, t)
                .ok_or_else(|| Error::Format(format!("missing tag {t:#06x}")))
        };
        let width = need(tag::IMAGE_WIDTH)? as usize;
        let height = need(tag::IMAGE_LENGTH)? as usize;
        let samples = ifd.uint(o, tag::SAMPLES_PER_PIXEL).unwrap_or(1) as usize;
        let bits = ifd.uint(o, tag::BITS_PER_SAMPLE).unwrap_or(1) as u16;
        let compression = ifd.uint(o, tag::COMPRESSION).unwrap_or(1);
        let deflate = compression == DEFLATE || compression == DEFLATE_OLD;
        if compression != 1 && !deflate {
            return Err(Error::Format(format!(
                "TIFF compression {compression} is not supported"
            )));
        }
        let predictor = ifd.uint(o, tag::PREDICTOR).unwrap_or(1);
        if predictor != 1 && predictor != 2 {
            return Err(Error::Format(format!(
                "TIFF predictor {predictor} is not supported"
            )));
        }
        if ifd.uint(o, tag::PLANAR_CONFIG).unwrap_or(1) != 1 {
            return Err(Error::Format("planar TIFF data is not supported".into()));
        }
        if bits != 8 && bits != 16 {
            return Err(Error::Format(format!(
                "{bits}-bit samples are not supported"
            )));
        }
        let offsets = ifd
            .uints(o, tag::STRIP_OFFSETS)
            .ok_or_else(|| Error::Format("no strips".into()))?;
        let counts = ifd
            .uints(o, tag::STRIP_BYTE_COUNTS)
            .ok_or_else(|| Error::Format("no strip sizes".into()))?;
        let rps = ifd
            .uint(o, tag::ROWS_PER_STRIP)
            .map_or(height, |r| (r as usize).clamp(1, height.max(1)));
        let row_bytes = width * samples * usize::from(bits / 8);
        let total = row_bytes * height;
        let mut raw = Vec::with_capacity(total);
        for (s, (&off, &cnt)) in offsets.iter().zip(&counts).enumerate() {
            if raw.len() >= total {
                break;
            }
            self.file.seek(SeekFrom::Start(u64::from(off)))?;
            if deflate {
                let rows = rps.min(height.saturating_sub(s * rps));
                let want = rows * row_bytes;
                let mut packed = vec![0u8; cnt as usize];
                self.file.read_exact(&mut packed)?;
                let mut strip = Vec::with_capacity(want);
                flate2::read::ZlibDecoder::new(&packed[..])
                    .take(want as u64)
                    .read_to_end(&mut strip)
                    .map_err(|e| Error::Format(format!("bad Deflate strip: {e}")))?;
                if strip.len() != want {
                    return Err(Error::Format("image data is truncated".into()));
                }
                if predictor == 2 {
                    for row in strip.chunks_mut(row_bytes) {
                        unpredict_row(o, bits, samples, row);
                    }
                }
                raw.extend(strip);
            } else {
                let take = (cnt as usize).min(total - raw.len());
                let start = raw.len();
                raw.resize(start + take, 0);
                self.file.read_exact(&mut raw[start..])?;
            }
        }
        if raw.len() < total {
            return Err(Error::Format("image data is truncated".into()));
        }
        let data = if bits == 16 {
            raw.chunks_exact(2).map(|b| o.read_u16(b)).collect()
        } else {
            raw.into_iter().map(u16::from).collect()
        };
        Ok(Pixels {
            width,
            height,
            samples,
            bits,
            data,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_both_orders() {
        let dir = std::env::temp_dir().join(format!("fc-tiff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for order in [ByteOrder::Big, ByteOrder::Little] {
            let path = dir.join(format!("{order:?}.tif"));
            let px: Vec<u16> = (0..4 * 3 * 3).map(|v| v * 1000).collect();
            let data: Vec<u8> = px.iter().flat_map(|v| order.u16(*v)).collect();
            let private = Entry::bytes(tag::SETTINGS_XML, ty::BYTE, b"hello world".to_vec());
            write(
                &path,
                order,
                vec![IfdSpec {
                    width: 4,
                    height: 3,
                    bits: 16,
                    samples: 3,
                    photometric: 2,
                    entries: vec![private],
                    pixels: Box::new(move |w| w.write_all(&data)),
                    rows_per_strip: Some(2),
                    planar_config: true,
                    deflate: false,
                }],
            )
            .unwrap();
            let mut t = TiffFile::open(&path).unwrap();
            assert_eq!(t.order, order);
            assert_eq!(
                t.ifds[0].get(tag::SETTINGS_XML).unwrap().bytes,
                b"hello world"
            );
            let p = t.read_pixels(0).unwrap();
            assert_eq!((p.width, p.height, p.samples), (4, 3, 3));
            assert_eq!(p.data, px);
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
