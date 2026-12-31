//! Minimal baseline TIFF reader and writer: chunky strips, either byte order, any private tags,
//! uncompressed or Deflate with the horizontal predictor. Enough for 3F files (always
//! uncompressed) and plain exports.
//!
//! Files that would pass 4 GiB are written as BigTIFF (64-bit offsets); everything else stays
//! classic TIFF, which every reader opens. The reader takes both.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::hash::{FileHasher, FileHashes};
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
    pub fn u64(self, v: u64) -> [u8; 8] {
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
    pub fn read_u64(self, b: &[u8]) -> u64 {
        let mut a = [0u8; 8];
        a.copy_from_slice(&b[..8]);
        match self {
            ByteOrder::Big => u64::from_be_bytes(a),
            ByteOrder::Little => u64::from_le_bytes(a),
        }
    }
}

/// Classic TIFF (32-bit offsets, magic 42) or BigTIFF (64-bit offsets, magic 43).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TiffKind {
    Classic,
    Big,
}

impl TiffKind {
    /// Where the header ends, past the pointer to the first IFD.
    fn header_end(self) -> u64 {
        match self {
            TiffKind::Classic => 8,
            TiffKind::Big => 16,
        }
    }

    /// Size of an offset, and of the value field of an IFD entry.
    fn field(self) -> usize {
        match self {
            TiffKind::Classic => 4,
            TiffKind::Big => 8,
        }
    }
}

/// Estimated files above this are written as BigTIFF. The margin leaves room for what the estimate
/// does not count exactly (alignment, Deflate overhead on incompressible strips).
const CLASSIC_LIMIT: u64 = u32::MAX as u64 - (16 << 20);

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
    pub const SUB_IFDS: u16 = 0x14A;
    pub const ORIENTATION: u16 = 0x112;
    pub const MAKE: u16 = 0x10F;
    pub const MODEL: u16 = 0x110;
    pub const RESOLUTION_UNIT: u16 = 0x128;
    pub const SOFTWARE: u16 = 0x131;
    pub const DATE_TIME: u16 = 0x132;
    pub const ARTIST: u16 = 0x13B;
    pub const COPYRIGHT: u16 = 0x8298;
    pub const XMP: u16 = 0x2BC;
    pub const EXIF_IFD: u16 = 0x8769;
    pub const GPS_IFD: u16 = 0x8825;
    pub const IPTC: u16 = 0x83BB;
    pub const IPTC_KODAK: u16 = 0x8568;
    pub const PHOTOSHOP: u16 = 0x8649;
    pub const ICC_PROFILE: u16 = 0x8773;
    pub const SOURCE_INFO: u16 = 0xB4C7;
    pub const SETTINGS_BINARY: u16 = 0xB4C5;
    pub const SETTINGS_LEGACY: u16 = 0xB4C0;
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
    pub const SSHORT: u16 = 8;
    pub const SLONG: u16 = 9;
    pub const SRATIONAL: u16 = 10;
    pub const FLOAT: u16 = 11;
    pub const DOUBLE: u16 = 12;
    pub const IFD: u16 = 13;
    /// BigTIFF only.
    pub const LONG8: u16 = 16;
    pub const SLONG8: u16 = 17;
    pub const IFD8: u16 = 18;
}

fn type_size(t: u16) -> usize {
    match t {
        ty::SHORT | ty::SSHORT => 2,
        ty::LONG | ty::SLONG | ty::FLOAT | ty::IFD => 4,
        ty::RATIONAL | ty::SRATIONAL | ty::DOUBLE | ty::LONG8 | ty::SLONG8 | ty::IFD8 => 8,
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
    /// LONG8 values (BigTIFF only).
    pub fn long8s(o: ByteOrder, tag: u16, v: &[u64]) -> Entry {
        Entry {
            tag,
            ty: ty::LONG8,
            count: v.len() as u32,
            bytes: v.iter().flat_map(|x| o.u64(*x)).collect(),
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
    /// RATIONAL values (numerator, denominator).
    pub fn rationals(o: ByteOrder, tag: u16, v: &[(u32, u32)]) -> Entry {
        Entry {
            tag,
            ty: ty::RATIONAL,
            count: v.len() as u32,
            bytes: v
                .iter()
                .flat_map(|(n, d)| [o.u32(*n), o.u32(*d)])
                .flatten()
                .collect(),
        }
    }
    /// SRATIONAL values (numerator, denominator).
    pub fn srationals(o: ByteOrder, tag: u16, v: &[(i32, i32)]) -> Entry {
        Entry {
            tag,
            ty: ty::SRATIONAL,
            count: v.len() as u32,
            bytes: v
                .iter()
                .flat_map(|(n, d)| [o.u32(*n as u32), o.u32(*d as u32)])
                .flatten()
                .collect(),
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
    /// Rows per strip; `None` = one strip, which FlexColor writes and expects. Everything else
    /// should use [`strip_rows`].
    pub rows_per_strip: Option<u32>,
    /// Write PlanarConfiguration (chunky, 1). It is the TIFF default, and FlexColor omits it.
    pub planar_config: bool,
    /// Compress each strip with Deflate (Adobe, compression 8) after the horizontal predictor
    /// (predictor 2, per row and per sample, 16-bit aware). Never for 3F IFD0: FlexColor's reader
    /// expects uncompressed data.
    pub deflate: bool,
    /// Child IFDs without pixels that a pointer tag in this IFD refers to (Exif 34665, GPS
    /// 34853): (pointer tag, the child's entries). Written before this IFD.
    pub children: Vec<(u16, Vec<Entry>)>,
}

/// Target size of one uncompressed strip, so readers can stream instead of loading one huge strip.
pub const STRIP_BYTES: u64 = 1 << 20;

/// Rows per strip for strips of about [`STRIP_BYTES`] (at least one row).
pub fn strip_rows(width: u32, samples: u16, bits: u16) -> u32 {
    let row = u64::from(width) * u64::from(samples) * u64::from(bits / 8).max(1);
    (STRIP_BYTES / row.max(1)).clamp(1, u64::from(u32::MAX)) as u32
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

/// Collects the pixel stream into strips, predicts and deflates a batch of them at a time on the
/// pool, and writes them out in order. The file is the same whatever the pool's size.
struct StripEncoder<'a, W: Write + Seek> {
    w: &'a mut W,
    order: ByteOrder,
    bits: u16,
    samples: usize,
    row_bytes: usize,
    strip_bytes: usize,
    buf: Vec<u8>,
    offsets: Vec<u64>,
    counts: Vec<u64>,
}

impl<W: Write + Seek> StripEncoder<'_, W> {
    /// Packs and writes the first `len` bytes of the buffer: whole strips, or the end of the
    /// pixels.
    fn emit(&mut self, len: usize) -> io::Result<()> {
        let (order, bits, samples, row_bytes) =
            (self.order, self.bits, self.samples, self.row_bytes);
        let strips = self.buf[..len].chunks_mut(self.strip_bytes);
        let packed = flexdrum_pool::map(strips, |strip| {
            for row in strip.chunks_mut(row_bytes) {
                predict_row(order, bits, samples, row);
            }
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(strip)?;
            z.finish()
        });
        self.buf.drain(..len);
        for strip in packed {
            let strip = strip?;
            self.offsets.push(self.w.stream_position()?);
            self.counts.push(strip.len() as u64);
            self.w.write_all(&strip)?;
        }
        Ok(())
    }

    fn finish(mut self) -> io::Result<(Vec<u64>, Vec<u64>)> {
        if !self.buf.is_empty() {
            self.emit(self.buf.len())?;
        }
        Ok((self.offsets, self.counts))
    }
}

impl<W: Write + Seek> Write for StripEncoder<'_, W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        let strips = self.buf.len() / self.strip_bytes;
        // Two strips a thread, so that a slow one does not leave the others waiting for long.
        if strips >= 2 * flexdrum_pool::threads() {
            self.emit(strips * self.strip_bytes)?;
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

/// Estimated file size of `ifds` written uncompressed: pixels, tag payloads and IFDs.
pub fn estimated_size(ifds: &[IfdSpec<'_>]) -> u64 {
    16 + ifds
        .iter()
        .map(|s| {
            let pixels = s.row_bytes() * u64::from(s.height);
            let rps = u64::from(s.rows_per_strip.unwrap_or(s.height).max(1));
            let strips = u64::from(s.height).div_ceil(rps).max(1);
            let tags: u64 = s.entries.iter().map(|e| e.bytes.len() as u64 + 2).sum();
            // Strip tables (two of them, 8 bytes per strip in a BigTIFF) and a 40-entry IFD.
            pixels + tags + strips * 16 + 40 * 20 + 16
        })
        .sum::<u64>()
}

/// The kind [`write`] picks: classic TIFF unless the file could pass 4 GiB.
pub fn kind_for(ifds: &[IfdSpec<'_>]) -> TiffKind {
    if estimated_size(ifds) > CLASSIC_LIMIT {
        TiffKind::Big
    } else {
        TiffKind::Classic
    }
}

/// Writes a TIFF with one IFD per spec, chained in order: BigTIFF when the file could pass
/// 4 GiB, classic otherwise. Returns the kind written.
pub fn write(path: &Path, order: ByteOrder, ifds: Vec<IfdSpec<'_>>) -> Result<TiffKind> {
    let kind = kind_for(&ifds);
    write_as(path, order, kind, ifds)?;
    Ok(kind)
}

/// [`write`] with an explicit kind. A classic file whose offsets would not fit fails.
pub fn write_as(
    path: &Path,
    order: ByteOrder,
    kind: TiffKind,
    ifds: Vec<IfdSpec<'_>>,
) -> Result<()> {
    check_fits(kind, &ifds)?;
    write_chain(Writer::create(path, order, kind, None)?, ifds)?;
    Ok(())
}

/// [`write`], hashing the file as it is written: the same [`FileHashes`] that reading the file
/// back through a [`FileHasher`] gives, without that read. Every IFD must be uncompressed and
/// without children, so the file is written front to back.
pub fn write_hashed(path: &Path, order: ByteOrder, ifds: Vec<IfdSpec<'_>>) -> Result<FileHashes> {
    let kind = kind_for(&ifds);
    check_fits(kind, &ifds)?;
    if ifds.iter().any(|s| s.deflate || !s.children.is_empty()) {
        return Err(Error::Format(
            "a hashed TIFF write takes only uncompressed IFDs without children".into(),
        ));
    }
    // The scan data hash covers IFD0's strips, which are known before anything is written.
    let ranges = ifds.first().map(|s| {
        let (offsets, counts) = strips(s, data_start(kind.header_end()));
        offsets.into_iter().zip(counts).collect()
    });
    let w = Writer::create(path, order, kind, Some(FileHasher::new(ranges)))?;
    let hash = write_chain(w, ifds)?;
    Ok(hash.expect("the writer hashes"))
}

/// Writes `ifds` chained in order after the header. The pointer to an IFD is written in place
/// when its directory's position is known beforehand (an uncompressed IFD without children),
/// else as zero and filled in once the directory is written.
fn write_chain(mut w: Writer, mut ifds: Vec<IfdSpec<'_>>) -> Result<Option<FileHashes>> {
    let mut plan = match ifds.first_mut() {
        Some(s) => w.plan(s, w.kind.header_end())?,
        None => None,
    };
    w.pointer(plan.as_ref().map(|p| p.ifd_at))?;
    let mut rest = ifds.into_iter();
    let mut cur = rest.next();
    while let Some(spec) = cur.take() {
        let entries = match plan.take() {
            Some(p) => w.planned_data(spec, p)?,
            None => w.data(spec)?,
        };
        cur = rest.next();
        let end = w.layout(&entries, w.w.pos)?.end;
        plan = match cur.as_mut() {
            Some(s) => w.plan(s, end)?,
            None => None,
        };
        let next = match (&cur, &plan) {
            (None, _) => Some(0),
            (Some(_), p) => p.as_ref().map(|p| p.ifd_at),
        };
        w.chain(entries, next)?;
    }
    w.finish()
}

/// One IFD with child IFDs (tag SubIFDs, 330), as DNG files use: `main` is the first IFD of the
/// file and `subs` hang off it. The children are written first, so their offsets are known when
/// `main` is.
pub fn write_with_sub_ifds(
    path: &Path,
    order: ByteOrder,
    kind: TiffKind,
    mut main: IfdSpec<'_>,
    subs: Vec<IfdSpec<'_>>,
) -> Result<()> {
    check_fits(kind, std::slice::from_ref(&main))?;
    if kind == TiffKind::Classic && estimated_size(&subs) > u64::from(u32::MAX) {
        return Err(Error::Format(
            "image too large for classic TIFF (over 4 GiB)".into(),
        ));
    }
    let mut w = Writer::create(path, order, kind, None)?;
    w.pointer(None)?;
    let mut offsets = Vec::with_capacity(subs.len());
    for spec in subs {
        let entries = w.data(spec)?;
        offsets.push(w.directory(entries, Some(0))?);
    }
    main.entries.push(match kind {
        TiffKind::Classic => Entry {
            tag: tag::SUB_IFDS,
            ty: ty::LONG,
            count: offsets.len() as u32,
            bytes: offsets
                .iter()
                .map(|v| w.offset(*v))
                .collect::<Result<Vec<_>>>()?
                .concat(),
        },
        TiffKind::Big => Entry {
            tag: tag::SUB_IFDS,
            ty: ty::IFD8,
            count: offsets.len() as u32,
            bytes: offsets.iter().flat_map(|v| order.u64(*v)).collect(),
        },
    });
    let entries = w.data(main)?;
    w.chain(entries, Some(0))?;
    w.finish()?;
    Ok(())
}

fn check_fits(kind: TiffKind, ifds: &[IfdSpec<'_>]) -> Result<()> {
    if kind == TiffKind::Classic && estimated_size(ifds) > u64::from(u32::MAX) {
        return Err(Error::Format(
            "image too large for classic TIFF (over 4 GiB)".into(),
        ));
    }
    Ok(())
}

/// Where an IFD's data starts when the file is at `pos`: the next word boundary.
fn data_start(pos: u64) -> u64 {
    pos + pos % 2
}

/// The strips (offsets, byte counts) of an uncompressed IFD whose data starts at `data_at`.
fn strips(spec: &IfdSpec<'_>, data_at: u64) -> (Vec<u64>, Vec<u64>) {
    let rps = spec.rows_per_strip.unwrap_or(spec.height.max(1)).max(1);
    let strips = spec.height.div_ceil(rps).max(1);
    let mut offsets = Vec::new();
    let mut counts = Vec::new();
    for s in 0..strips {
        let rows = rps.min(spec.height - s * rps);
        offsets.push(data_at + u64::from(s * rps) * spec.row_bytes());
        counts.push(u64::from(rows) * spec.row_bytes());
    }
    (offsets, counts)
}

/// The file being written: its position, and the hasher that sees every byte in file order.
struct Out {
    w: BufWriter<File>,
    pos: u64,
    hash: Option<FileHasher>,
}

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.w.write(buf)?;
        if let Some(h) = &mut self.hash {
            h.update(&buf[..n]);
        }
        self.pos += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}

impl Seek for Out {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        if to == SeekFrom::Current(0) {
            return Ok(self.pos);
        }
        if self.hash.is_some() {
            return Err(io::Error::other("a hashed TIFF write cannot go back"));
        }
        self.pos = self.w.seek(to)?;
        Ok(self.pos)
    }
}

/// Where an uncompressed IFD without children lands, worked out before any of it is written.
struct Plan {
    data_at: u64,
    /// Its directory's entries, structure tags included.
    entries: Vec<Entry>,
    ifd_at: u64,
}

/// Where a directory and its out-of-line payloads land.
struct Layout {
    /// The value field of each entry: the value itself, or the offset of its payload.
    values: Vec<Vec<u8>>,
    /// Where each out-of-line payload goes.
    payload_at: Vec<Option<u64>>,
    ifd_at: u64,
    /// Just past the directory's next pointer.
    end: u64,
}

/// Writes IFDs one after another and links the ones in the main chain.
struct Writer {
    w: Out,
    o: ByteOrder,
    kind: TiffKind,
    /// A zero pointer to the next chained IFD, waiting for that IFD's position.
    pending: Option<u64>,
}

impl Writer {
    /// Starts the file: the header up to the pointer to the first IFD.
    fn create(
        path: &Path,
        order: ByteOrder,
        kind: TiffKind,
        hash: Option<FileHasher>,
    ) -> Result<Writer> {
        let mut w = Out {
            w: BufWriter::new(File::create(path)?),
            pos: 0,
            hash,
        };
        let magic: &[u8] = if order == ByteOrder::Big {
            b"MM"
        } else {
            b"II"
        };
        w.write_all(magic)?;
        match kind {
            TiffKind::Classic => w.write_all(&order.u16(42))?,
            TiffKind::Big => {
                w.write_all(&order.u16(43))?;
                w.write_all(&order.u16(8))?;
                w.write_all(&order.u16(0))?;
            }
        }
        Ok(Writer {
            w,
            o: order,
            kind,
            pending: None,
        })
    }

    /// Writes a pointer to the next chained IFD: `Some` when its position is known, else zero,
    /// filled in by the next [`Writer::chain`].
    fn pointer(&mut self, to: Option<u64>) -> Result<()> {
        if to.is_none() {
            self.pending = Some(self.w.pos);
        }
        let v = self.offset(to.unwrap_or(0))?;
        self.w.write_all(&v)?;
        Ok(())
    }

    /// An offset or count in the file's offset size.
    fn offset(&self, v: u64) -> Result<Vec<u8>> {
        Ok(match self.kind {
            TiffKind::Classic => self
                .o
                .u32(
                    u32::try_from(v)
                        .map_err(|_| Error::Format("file passed 4 GiB; it needs BigTIFF".into()))?,
                )
                .to_vec(),
            TiffKind::Big => self.o.u64(v).to_vec(),
        })
    }

    fn strip_table(&self, tag: u16, v: &[u64]) -> Result<Entry> {
        Ok(match self.kind {
            TiffKind::Classic => {
                let mut bytes = Vec::with_capacity(v.len() * 4);
                for x in v {
                    bytes.extend(self.offset(*x)?);
                }
                Entry {
                    tag,
                    ty: ty::LONG,
                    count: v.len() as u32,
                    bytes,
                }
            }
            TiffKind::Big => Entry::long8s(self.o, tag, v),
        })
    }

    fn finish(mut self) -> Result<Option<FileHashes>> {
        self.w.flush()?;
        Ok(self.w.hash.take().map(FileHasher::finish))
    }

    /// The layout of an uncompressed IFD without children whose data starts at the next word
    /// boundary from `pos`; `None` for any other IFD. Takes the spec's entries.
    fn plan(&self, spec: &mut IfdSpec<'_>, pos: u64) -> Result<Option<Plan>> {
        if spec.deflate || !spec.children.is_empty() {
            return Ok(None);
        }
        let data_at = data_start(pos);
        let (offsets, counts) = strips(spec, data_at);
        let entries = self.entries(spec, &offsets, &counts)?;
        let layout = self.layout(
            &entries,
            data_at + spec.row_bytes() * u64::from(spec.height),
        )?;
        Ok(Some(Plan {
            data_at,
            entries,
            ifd_at: layout.ifd_at,
        }))
    }

    /// Writes a planned IFD's pixels; returns its directory's entries.
    fn planned_data(&mut self, mut spec: IfdSpec<'_>, plan: Plan) -> Result<Vec<Entry>> {
        align2(&mut self.w)?;
        debug_assert_eq!(self.w.pos, plan.data_at);
        let total = spec.row_bytes() * u64::from(spec.height);
        (spec.pixels)(&mut self.w)?;
        let written = self.w.pos - plan.data_at;
        if written != total {
            return Err(Error::Format(format!(
                "pixel writer produced {written} bytes, expected {total}"
            )));
        }
        Ok(plan.entries)
    }

    /// Writes an IFD's pixels and child directories; returns its directory's entries.
    fn data(&mut self, mut spec: IfdSpec<'_>) -> Result<Vec<Entry>> {
        let (o, kind) = (self.o, self.kind);
        let rps = spec.rows_per_strip.unwrap_or(spec.height.max(1)).max(1);
        let data_at = align2(&mut self.w)?;
        let (offsets, counts) = if spec.deflate {
            let mut enc = StripEncoder {
                w: &mut self.w,
                order: o,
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
            let total = spec.row_bytes() * u64::from(spec.height);
            (spec.pixels)(&mut self.w)?;
            let written = self.w.pos - data_at;
            if written != total {
                return Err(Error::Format(format!(
                    "pixel writer produced {written} bytes, expected {total}"
                )));
            }
            strips(&spec, data_at)
        };
        let mut entries = self.entries(&mut spec, &offsets, &counts)?;
        for (pointer, child) in std::mem::take(&mut spec.children) {
            let at = self.directory(child, Some(0))?;
            entries.push(match kind {
                TiffKind::Classic => Entry {
                    tag: pointer,
                    ty: ty::LONG,
                    count: 1,
                    bytes: self.offset(at)?,
                },
                TiffKind::Big => Entry {
                    tag: pointer,
                    ty: ty::IFD8,
                    count: 1,
                    bytes: o.u64(at).to_vec(),
                },
            });
        }
        Ok(entries)
    }

    /// The spec's own entries followed by the image structure tags for its strips. Takes the
    /// spec's entries.
    fn entries(
        &self,
        spec: &mut IfdSpec<'_>,
        offsets: &[u64],
        counts: &[u64],
    ) -> Result<Vec<Entry>> {
        let o = self.o;
        let rps = spec.rows_per_strip.unwrap_or(spec.height.max(1)).max(1);
        let mut entries = std::mem::take(&mut spec.entries);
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
        entries.push(self.strip_table(tag::STRIP_OFFSETS, offsets)?);
        entries.push(Entry::shorts(o, tag::SAMPLES_PER_PIXEL, &[spec.samples]));
        entries.push(Entry::longs(o, tag::ROWS_PER_STRIP, &[rps]));
        entries.push(self.strip_table(tag::STRIP_BYTE_COUNTS, counts)?);
        if spec.planar_config {
            entries.push(Entry::shorts(o, tag::PLANAR_CONFIG, &[1]));
        }
        Ok(entries)
    }

    /// Where a directory of `entries` (sorted, and the first of each tag kept, as
    /// [`Writer::directory`] writes it) and its payloads land when written from `pos`:
    /// out-of-line payloads first, word aligned, then the directory, word aligned.
    fn layout(&self, entries: &[Entry], mut pos: u64) -> Result<Layout> {
        let field = self.kind.field();
        let entries = sorted(entries);
        let mut values = Vec::with_capacity(entries.len());
        let mut payload_at = Vec::with_capacity(entries.len());
        for e in &entries {
            if e.bytes.len() <= field {
                let mut v = e.bytes.clone();
                v.resize(field, 0);
                values.push(v);
                payload_at.push(None);
            } else {
                let at = data_start(pos);
                values.push(self.offset(at)?);
                payload_at.push(Some(at));
                pos = at + e.bytes.len() as u64;
            }
        }
        let ifd_at = data_start(pos);
        let (count, entry) = match self.kind {
            TiffKind::Classic => (2, 12),
            TiffKind::Big => (8, 20),
        };
        let end = ifd_at + count + entry * entries.len() as u64 + field as u64;
        Ok(Layout {
            values,
            payload_at,
            ifd_at,
            end,
        })
    }

    /// Writes the directory of the next IFD in the main chain (see [`Writer::directory`]) and
    /// points a pointer left waiting by the IFD before it here.
    fn chain(&mut self, entries: Vec<Entry>, next: Option<u64>) -> Result<u64> {
        let waiting = self.pending.take();
        let at = self.directory(entries, next)?;
        if let Some(slot) = waiting {
            let ptr = self.offset(at)?;
            let here = self.w.pos;
            self.w.seek(SeekFrom::Start(slot))?;
            self.w.write_all(&ptr)?;
            self.w.seek(SeekFrom::Start(here))?;
        }
        Ok(at)
    }

    /// Writes a directory of `entries` at the current position (see [`Writer::layout`]), with
    /// `next` as its pointer to the next chained IFD (`None`: not known yet). Returns where the
    /// directory starts.
    fn directory(&mut self, entries: Vec<Entry>, next: Option<u64>) -> Result<u64> {
        let o = self.o;
        let layout = self.layout(&entries, self.w.pos)?;
        let entries = sorted(&entries);
        for (e, at) in entries.iter().zip(&layout.payload_at) {
            if let Some(at) = at {
                align2(&mut self.w)?;
                debug_assert_eq!(self.w.pos, *at);
                self.w.write_all(&e.bytes)?;
            }
        }
        align2(&mut self.w)?;
        debug_assert_eq!(self.w.pos, layout.ifd_at);
        match self.kind {
            TiffKind::Classic => self.w.write_all(&o.u16(entries.len() as u16))?,
            TiffKind::Big => self.w.write_all(&o.u64(entries.len() as u64))?,
        }
        for (e, v) in entries.iter().zip(&layout.values) {
            self.w.write_all(&o.u16(e.tag))?;
            self.w.write_all(&o.u16(e.ty))?;
            match self.kind {
                TiffKind::Classic => self.w.write_all(&o.u32(e.count))?,
                TiffKind::Big => self.w.write_all(&o.u64(u64::from(e.count)))?,
            }
            self.w.write_all(v)?;
        }
        self.pointer(next)?;
        debug_assert_eq!(self.w.pos, layout.end);
        Ok(layout.ifd_at)
    }
}

/// Entries sorted by tag, the first of each tag kept: a caller's entry wins over the writer's.
fn sorted(entries: &[Entry]) -> Vec<&Entry> {
    let mut e: Vec<&Entry> = entries.iter().collect();
    e.sort_by_key(|e| e.tag);
    e.dedup_by_key(|e| e.tag);
    e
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

    /// Integer values of a SHORT, LONG or LONG8 tag.
    pub fn u64s(&self, o: ByteOrder, tag: u16) -> Option<Vec<u64>> {
        let e = self.get(tag)?;
        Some(match e.ty {
            ty::SHORT => e
                .bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u64::from(o.read_u16(b)))
                .collect(),
            ty::LONG | ty::IFD => e
                .bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u64::from(o.read_u32(b)))
                .collect(),
            ty::LONG8 | ty::IFD8 => e
                .bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|b| o.read_u64(b))
                .collect(),
            ty::BYTE | ty::UNDEFINED => e.bytes.iter().map(|b| u64::from(*b)).collect(),
            _ => return None,
        })
    }

    /// [`Ifd::u64s`] when every value fits 32 bits.
    pub fn uints(&self, o: ByteOrder, tag: u16) -> Option<Vec<u32>> {
        self.u64s(o, tag)?
            .into_iter()
            .map(|v| u32::try_from(v).ok())
            .collect()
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
    pub kind: TiffKind,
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
        let mut h = [0u8; 16];
        file.read_exact(&mut h[..8])?;
        let order = match &h[0..2] {
            b"MM" => ByteOrder::Big,
            b"II" => ByteOrder::Little,
            _ => return Err(Error::Format("not a TIFF file".into())),
        };
        let (kind, first) = match order.read_u16(&h[2..4]) {
            42 => (TiffKind::Classic, u64::from(order.read_u32(&h[4..8]))),
            43 => {
                if order.read_u16(&h[4..6]) != 8 || order.read_u16(&h[6..8]) != 0 {
                    return Err(Error::Format("unsupported BigTIFF offset size".into()));
                }
                file.read_exact(&mut h[8..16])?;
                (TiffKind::Big, order.read_u64(&h[8..16]))
            }
            _ => return Err(Error::Format("not a TIFF file (bad magic)".into())),
        };
        let mut t = TiffFile {
            file,
            order,
            kind,
            ifds: Vec::new(),
        };
        let mut next = first;
        while next != 0 && t.ifds.len() < 16 {
            let (ifd, n) = t.read_ifd(next)?;
            t.ifds.push(ifd);
            next = n;
        }
        if t.ifds.is_empty() {
            return Err(Error::Format("TIFF has no image directory".into()));
        }
        Ok(t)
    }

    /// Parses the IFD at `at`; returns it and the offset of the next one (0 at the end).
    fn read_ifd(&mut self, at: u64) -> Result<(Ifd, u64)> {
        let (order, kind) = (self.order, self.kind);
        let field = kind.field();
        // Entry size, and the size of the entry count before the entries.
        let (entry_len, count_len) = match kind {
            TiffKind::Classic => (12, 2),
            TiffKind::Big => (20, 8),
        };
        let file = &mut self.file;
        let len = file.get_ref().metadata()?.len();
        if at + count_len as u64 > len {
            return Err(Error::Format("IFD offset past end of file".into()));
        }
        file.seek(SeekFrom::Start(at))?;
        let mut nb = [0u8; 8];
        file.read_exact(&mut nb[..count_len])?;
        let n = match kind {
            TiffKind::Classic => u64::from(order.read_u16(&nb)),
            TiffKind::Big => order.read_u64(&nb),
        };
        if n * entry_len as u64 > len {
            return Err(Error::Format("IFD entry count past end of file".into()));
        }
        let n = n as usize;
        let mut raw = vec![0u8; n * entry_len + field];
        file.read_exact(&mut raw)?;
        let mut ifd = Ifd::default();
        for e in raw[..n * entry_len].chunks_exact(entry_len) {
            let tag = order.read_u16(&e[0..2]);
            let t = order.read_u16(&e[2..4]);
            let (count, value) = match kind {
                TiffKind::Classic => (u64::from(order.read_u32(&e[4..8])), &e[8..12]),
                TiffKind::Big => (order.read_u64(&e[4..12]), &e[12..20]),
            };
            let size = (type_size(t) as u64).saturating_mul(count);
            let bytes = if size <= field as u64 {
                value[..size as usize].to_vec()
            } else {
                let at = match kind {
                    TiffKind::Classic => u64::from(order.read_u32(value)),
                    TiffKind::Big => order.read_u64(value),
                };
                if at.saturating_add(size) > len {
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
            let Ok(count) = u32::try_from(count) else {
                log::warn!("tag {tag:#06x} count too large, skipped");
                continue;
            };
            ifd.entries.push(Entry {
                tag,
                ty: t,
                count,
                bytes,
            });
        }
        let next = match kind {
            TiffKind::Classic => u64::from(order.read_u32(&raw[n * entry_len..])),
            TiffKind::Big => order.read_u64(&raw[n * entry_len..]),
        };
        Ok((ifd, next))
    }

    /// The child IFDs (tag SubIFDs) of chained IFD `index`, as in DNG files.
    pub fn sub_ifds(&mut self, index: usize) -> Result<Vec<Ifd>> {
        let o = self.order;
        let offsets = self
            .ifds
            .get(index)
            .and_then(|i| i.u64s(o, tag::SUB_IFDS))
            .unwrap_or_default();
        offsets
            .into_iter()
            .map(|at| self.read_ifd(at).map(|(ifd, _)| ifd))
            .collect()
    }

    pub fn read_pixels(&mut self, index: usize) -> Result<Pixels> {
        let ifd = self
            .ifds
            .get(index)
            .ok_or_else(|| Error::Format(format!("no IFD {index}")))?
            .clone();
        self.read_ifd_pixels(&ifd)
    }

    /// Decodes the pixels of any IFD of this file (a chained one or a sub IFD).
    pub fn read_ifd_pixels(&mut self, ifd: &Ifd) -> Result<Pixels> {
        let o = self.order;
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
            .u64s(o, tag::STRIP_OFFSETS)
            .ok_or_else(|| Error::Format("no strips".into()))?;
        let counts = ifd
            .u64s(o, tag::STRIP_BYTE_COUNTS)
            .ok_or_else(|| Error::Format("no strip sizes".into()))?;
        let rps = ifd
            .uint(o, tag::ROWS_PER_STRIP)
            .map_or(height, |r| (r as usize).clamp(1, height.max(1)));
        let bytes_per = usize::from(bits / 8);
        let row_bytes = width * samples * bytes_per;
        let total = row_bytes * height;
        let layout = StripLayout {
            order: o,
            bits,
            samples,
            row_bytes,
            predict: predictor == 2,
        };
        let data = if deflate {
            self.read_deflate(&layout, &offsets, &counts, rps, height)?
        } else {
            self.read_plain(&layout, &offsets, &counts, total)?
        };
        if data.len() * bytes_per < total {
            return Err(Error::Format("image data is truncated".into()));
        }
        Ok(Pixels {
            width,
            height,
            samples,
            bits,
            data,
        })
    }

    /// The samples of uncompressed strips, `total` bytes of them at most. A 3F keeps the whole scan
    /// in one strip, so strips are read in pieces, never a second full-size copy, and the pool
    /// decodes each piece.
    fn read_plain(
        &mut self,
        l: &StripLayout,
        offsets: &[u64],
        counts: &[u64],
        total: usize,
    ) -> Result<Vec<u16>> {
        let bytes_per = usize::from(l.bits / 8);
        // What the strips can fill, so a damaged header does not ask for more than the file has.
        let stored = self.file.get_ref().metadata()?.len();
        let held = (counts.iter())
            .fold(0u64, |a, &c| a.saturating_add(c))
            .min(stored);
        if held < total as u64 {
            return Err(Error::Format("image data is truncated".into()));
        }
        let mut data = vec![0u16; total / bytes_per];
        let mut buf = vec![0u8; PLAIN_PIECE_BYTES.min(total)];
        let mut done = 0;
        for (&off, &cnt) in offsets.iter().zip(counts) {
            if done >= data.len() {
                break;
            }
            self.file.seek(SeekFrom::Start(off))?;
            // Whole samples only, as a strip holds them.
            let mut left = (cnt as usize / bytes_per).min(data.len() - done);
            while left > 0 {
                let n = left.min(buf.len() / bytes_per);
                let bytes = &mut buf[..n * bytes_per];
                self.file.read_exact(bytes)?;
                let per = n.div_ceil(flexdrum_pool::threads()).max(PLAIN_MIN_SAMPLES);
                let parts = data[done..done + n]
                    .chunks_mut(per)
                    .zip(bytes.chunks(per * bytes_per));
                flexdrum_pool::map(parts, |(dst, src)| l.samples_into(src, dst));
                done += n;
                left -= n;
            }
        }
        data.truncate(done);
        Ok(data)
    }

    /// The samples of Deflate strips of `rps` rows. Strips are read in batches and each batch
    /// is inflated on every core, straight into place.
    fn read_deflate(
        &mut self,
        l: &StripLayout,
        offsets: &[u64],
        counts: &[u64],
        rps: usize,
        height: usize,
    ) -> Result<Vec<u16>> {
        let line = l.row_bytes / usize::from(l.bits / 8);
        if line == 0 || height == 0 {
            return Ok(Vec::new());
        }
        let strips = height.div_ceil(rps);
        let have = strips.min(offsets.len()).min(counts.len());
        let threads = flexdrum_pool::threads();
        let mut data = vec![0u16; line * height];
        let mut dst = data.chunks_mut(rps * line);
        let mut s = 0;
        while s < have {
            let mut batch: Vec<(Vec<u8>, &mut [u16])> = Vec::new();
            let mut bytes = 0;
            while s < have && (batch.is_empty() || bytes < DEFLATE_BATCH_BYTES) {
                self.file.seek(SeekFrom::Start(offsets[s]))?;
                let mut packed = vec![0u8; counts[s] as usize];
                self.file.read_exact(&mut packed)?;
                bytes += packed.len();
                batch.push((packed, dst.next().expect("a strip per chunk")));
                s += 1;
            }
            let per = batch.len().div_ceil(threads);
            let decode = |group: &mut [(Vec<u8>, &mut [u16])]| {
                group.iter_mut().try_for_each(|(p, d)| l.inflate(p, d))
            };
            flexdrum_pool::map(batch.chunks_mut(per), decode)
                .into_iter()
                .collect::<Result<()>>()?;
        }
        if have < strips {
            return Err(Error::Format("image data is truncated".into()));
        }
        Ok(data)
    }
}

/// Bytes of uncompressed strips read before they are decoded together.
const PLAIN_PIECE_BYTES: usize = 16 << 20;
/// Samples worth a thread of their own.
const PLAIN_MIN_SAMPLES: usize = 1 << 18;

/// Compressed bytes of Deflate strips read before they are inflated together.
const DEFLATE_BATCH_BYTES: usize = 64 << 20;

/// How the strips of one IFD are laid out.
struct StripLayout {
    order: ByteOrder,
    bits: u16,
    samples: usize,
    row_bytes: usize,
    /// Rows are horizontally differenced (predictor 2).
    predict: bool,
}

impl StripLayout {
    /// Decodes strip bytes into `dst`, as many samples as it holds.
    fn samples_into(&self, strip: &[u8], dst: &mut [u16]) {
        if self.bits == 16 {
            for (d, b) in dst.iter_mut().zip(strip.as_chunks::<2>().0) {
                *d = self.order.read_u16(b);
            }
        } else {
            for (d, &b) in dst.iter_mut().zip(strip) {
                *d = u16::from(b);
            }
        }
    }

    /// Inflates one Deflate strip into `dst`, exactly as many samples as it holds.
    fn inflate(&self, packed: &[u8], dst: &mut [u16]) -> Result<()> {
        let want = dst.len() * usize::from(self.bits / 8);
        let mut strip = Vec::with_capacity(want);
        flate2::read::ZlibDecoder::new(packed)
            .take(want as u64)
            .read_to_end(&mut strip)
            .map_err(|e| Error::Format(format!("bad Deflate strip: {e}")))?;
        if strip.len() != want {
            return Err(Error::Format("image data is truncated".into()));
        }
        if self.predict {
            for row in strip.chunks_mut(self.row_bytes) {
                unpredict_row(self.order, self.bits, self.samples, row);
            }
        }
        self.samples_into(&strip, dst);
        Ok(())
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
                    children: Vec::new(),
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

    fn spec<'a>(
        order: ByteOrder,
        data: &'a [u8],
        rows_per_strip: Option<u32>,
        deflate: bool,
    ) -> IfdSpec<'a> {
        IfdSpec {
            width: 5,
            height: 7,
            bits: 16,
            samples: 3,
            photometric: 2,
            entries: vec![
                Entry::bytes(
                    tag::SETTINGS_XML,
                    ty::BYTE,
                    b"a longer private payload".to_vec(),
                ),
                Entry::longs(order, tag::NEW_SUBFILE_TYPE, &[0]),
            ],
            pixels: Box::new(move |w| w.write_all(data)),
            rows_per_strip,
            planar_config: true,
            deflate,
            children: Vec::new(),
        }
    }

    #[test]
    fn bigtiff_round_trip() {
        let dir = std::env::temp_dir().join(format!("fd-bigtiff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for order in [ByteOrder::Big, ByteOrder::Little] {
            for (rps, deflate) in [(None, false), (Some(2), false), (Some(3), true)] {
                let path = dir.join(format!("{order:?}-{deflate}.tif"));
                let px: Vec<u16> = (0..5 * 7 * 3).map(|v| v * 611).collect();
                let data: Vec<u8> = px.iter().flat_map(|v| order.u16(*v)).collect();
                // A second, 8-bit IFD checks the chain of 64-bit next-IFD pointers.
                let small = vec![9u8; 2 * 2 * 3];
                let mut second = spec(order, &small, None, false);
                (second.width, second.height, second.bits) = (2, 2, 8);
                write_as(
                    &path,
                    order,
                    TiffKind::Big,
                    vec![spec(order, &data, rps, deflate), second],
                )
                .unwrap();
                let head = std::fs::read(&path).unwrap();
                assert_eq!(order.read_u16(&head[2..4]), 43);
                assert_eq!(order.read_u16(&head[4..6]), 8);

                let mut t = TiffFile::open(&path).unwrap();
                assert_eq!((t.order, t.kind, t.ifds.len()), (order, TiffKind::Big, 2));
                let ifd = &t.ifds[0];
                assert_eq!(ifd.get(tag::STRIP_OFFSETS).unwrap().ty, ty::LONG8);
                let strips = ifd.u64s(order, tag::STRIP_OFFSETS).unwrap().len();
                assert_eq!(strips, 7usize.div_ceil(rps.unwrap_or(7) as usize));
                assert_eq!(
                    ifd.get(tag::SETTINGS_XML).unwrap().bytes,
                    b"a longer private payload"
                );
                assert_eq!(ifd.uint(order, tag::NEW_SUBFILE_TYPE), Some(0));
                assert_eq!(t.read_pixels(0).unwrap().data, px);
                let p1 = t.read_pixels(1).unwrap();
                assert_eq!((p1.width, p1.bits, p1.data), (2, 8, vec![9; 12]));
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Hashing while writing gives what hashing the written file gives, and the file reads
    /// back: a chain of IFDs, the first in strips.
    #[test]
    fn a_hashed_write_hashes_the_file_it_writes() {
        let dir = std::env::temp_dir().join(format!("fd-hashed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for order in [ByteOrder::Big, ByteOrder::Little] {
            for rps in [None, Some(2), Some(3)] {
                let path = dir.join(format!("{order:?}-{rps:?}.tif"));
                let px: Vec<u16> = (0..5 * 7 * 3).map(|v| v * 611).collect();
                let data: Vec<u8> = px.iter().flat_map(|v| order.u16(*v)).collect();
                // Odd-sized 8-bit pixels put the next IFD off a word boundary.
                let small = vec![9u8; 3 * 3];
                let mut second = spec(order, &small, None, false);
                (second.width, second.height, second.bits) = (3, 1, 8);
                let third = spec(order, &data, None, false);
                let hashes = write_hashed(
                    &path,
                    order,
                    vec![spec(order, &data, rps, false), second, third],
                )
                .unwrap();

                let mut t = TiffFile::open(&path).unwrap();
                assert_eq!(t.ifds.len(), 3);
                assert_eq!(t.read_pixels(0).unwrap().data, px);
                assert_eq!(t.read_pixels(1).unwrap().data, vec![9; 9]);
                assert_eq!(t.read_pixels(2).unwrap().data, px);
                let ifd = &t.ifds[0];
                let offs = ifd.u64s(order, tag::STRIP_OFFSETS).unwrap();
                let lens = ifd.u64s(order, tag::STRIP_BYTE_COUNTS).unwrap();
                assert_eq!(offs.len(), 7usize.div_ceil(rps.unwrap_or(7) as usize));
                let mut read_back = FileHasher::new(Some(offs.into_iter().zip(lens).collect()));
                read_back.update(&std::fs::read(&path).unwrap());
                assert_eq!(hashes, read_back.finish());
            }
        }
        // Deflate strips are sized only once written: not a hashed write.
        let data = vec![0u8; 5 * 7 * 6];
        assert!(
            write_hashed(
                &dir.join("deflate.tif"),
                ByteOrder::Big,
                vec![spec(ByteOrder::Big, &data, Some(2), true)]
            )
            .is_err()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn kind_follows_the_estimated_size() {
        let data = Vec::new();
        let small = spec(ByteOrder::Little, &data, None, false);
        assert_eq!(kind_for(std::slice::from_ref(&small)), TiffKind::Classic);
        // 30000 x 30000 RGB16 is 5.4 GB: never written here, only estimated.
        let mut big = spec(ByteOrder::Little, &data, Some(8), true);
        (big.width, big.height) = (30_000, 30_000);
        assert_eq!(kind_for(std::slice::from_ref(&big)), TiffKind::Big);
        // 3F-sized files stay classic: 7992 x 53500 RGB16 is 2.6 GB.
        (big.width, big.height) = (7992, 53_500);
        assert_eq!(kind_for(std::slice::from_ref(&big)), TiffKind::Classic);

        // Forcing classic on a file that cannot fit fails before anything is written.
        (big.width, big.height) = (30_000, 30_000);
        let path = std::env::temp_dir().join(format!("fd-classic-{}.tif", std::process::id()));
        assert!(write_as(&path, ByteOrder::Little, TiffKind::Classic, vec![big]).is_err());
        assert!(!path.exists());
    }

    /// The serial Deflate decode `read_deflate` replaced, kept as the reference: IFD 0 of `t`.
    fn inflate_serially(t: &mut TiffFile) -> Result<Vec<u16>> {
        let (o, ifd) = (t.order, t.ifds[0].clone());
        let width = ifd.uint(o, tag::IMAGE_WIDTH).unwrap() as usize;
        let height = ifd.uint(o, tag::IMAGE_LENGTH).unwrap() as usize;
        let samples = ifd.uint(o, tag::SAMPLES_PER_PIXEL).unwrap() as usize;
        let bits = ifd.uint(o, tag::BITS_PER_SAMPLE).unwrap() as u16;
        let predictor = ifd.uint(o, tag::PREDICTOR).unwrap_or(1);
        let offsets = ifd.u64s(o, tag::STRIP_OFFSETS).unwrap();
        let counts = ifd.u64s(o, tag::STRIP_BYTE_COUNTS).unwrap();
        let rps = ifd
            .uint(o, tag::ROWS_PER_STRIP)
            .map_or(height, |r| (r as usize).clamp(1, height.max(1)));
        let bytes_per = usize::from(bits / 8);
        let row_bytes = width * samples * bytes_per;
        let total = row_bytes * height;
        let mut data: Vec<u16> = Vec::with_capacity(total / bytes_per);
        let mut strip = Vec::new();
        let mut packed = Vec::new();
        for (s, (&off, &cnt)) in offsets.iter().zip(&counts).enumerate() {
            if data.len() * bytes_per >= total {
                break;
            }
            t.file.seek(SeekFrom::Start(off))?;
            strip.clear();
            let want = rps.min(height.saturating_sub(s * rps)) * row_bytes;
            packed.resize(cnt as usize, 0);
            t.file.read_exact(&mut packed)?;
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
            if bits == 16 {
                data.extend(strip.as_chunks::<2>().0.iter().map(|b| o.read_u16(b)));
            } else {
                data.extend(strip.iter().map(|&b| u16::from(b)));
            }
        }
        if data.len() * bytes_per < total {
            return Err(Error::Format("image data is truncated".into()));
        }
        Ok(data)
    }

    /// Smooth gradients with some noise, compressible like a scan.
    fn scan_like(order: ByteOrder, w: usize, h: usize, bits: u16) -> Vec<u8> {
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut out = Vec::with_capacity(w * h * 3 * usize::from(bits / 8));
        for y in 0..h {
            for x in 0..w {
                for c in 0..3 {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    let v =
                        (x * 40_000 / w.max(1) + y * 20_000 / h.max(1) + c * 3000) as u64 + s % 256;
                    if bits == 16 {
                        out.extend(order.u16(v.min(65535) as u16));
                    } else {
                        out.push((v >> 8) as u8);
                    }
                }
            }
        }
        out
    }

    fn write_deflate(path: &Path, order: ByteOrder, w: u32, h: u32, bits: u16, rps: u32) {
        let data = scan_like(order, w as usize, h as usize, bits);
        let mut s = spec(order, &data, Some(rps), true);
        (s.width, s.height, s.bits) = (w, h, bits);
        write(path, order, vec![s]).unwrap();
    }

    /// Strips packed in batches are the bytes that packing them one by one gives, in order,
    /// however the pixels arrive and with a short last strip.
    #[test]
    fn parallel_deflate_matches_strips_packed_one_by_one() {
        let path = std::env::temp_dir().join(format!("fd-deflate-{}.tif", std::process::id()));
        // More strips than several batches hold, and a last one of 2 rows.
        let rps = 3;
        let (w, h) = (7u32, rps * (flexdrum_pool::threads() as u32 * 5 + 1) + 2);
        let row = w as usize * 6;
        for order in [ByteOrder::Big, ByteOrder::Little] {
            let data = scan_like(order, w as usize, h as usize, 16);
            let want: Vec<Vec<u8>> = data
                .chunks(rps as usize * row)
                .map(|strip| {
                    let mut strip = strip.to_vec();
                    for r in strip.chunks_mut(row) {
                        predict_row(order, 16, 3, r);
                    }
                    let mut z =
                        flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                    z.write_all(&strip).unwrap();
                    z.finish().unwrap()
                })
                .collect();
            for piece in [1, 50, row * 10, data.len()] {
                let mut s = spec(order, &data, Some(rps), true);
                (s.width, s.height) = (w, h);
                let data = &data;
                s.pixels =
                    Box::new(move |out| data.chunks(piece).try_for_each(|p| out.write_all(p)));
                write(&path, order, vec![s]).unwrap();
                let file = std::fs::read(&path).unwrap();
                let t = TiffFile::open(&path).unwrap();
                let offs = t.ifds[0].u64s(order, tag::STRIP_OFFSETS).unwrap();
                let lens = t.ifds[0].u64s(order, tag::STRIP_BYTE_COUNTS).unwrap();
                let got: Vec<&[u8]> = offs
                    .iter()
                    .zip(&lens)
                    .map(|(&o, &n)| &file[o as usize..(o + n) as usize])
                    .collect();
                assert!(got == want, "{order:?} pieces of {piece}");
            }
        }
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn parallel_inflate_matches_the_serial_decode() {
        let dir = std::env::temp_dir().join(format!("fd-inflate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for order in [ByteOrder::Big, ByteOrder::Little] {
            for bits in [8, 16] {
                for (w, h, rps) in [(5, 7, 3), (1, 1, 1), (33, 50, 1), (64, 100, 7), (9, 4, 99)] {
                    let path = dir.join(format!("{order:?}-{bits}-{w}x{h}-{rps}.tif"));
                    write_deflate(&path, order, w, h, bits, rps);
                    let mut t = TiffFile::open(&path).unwrap();
                    let want = inflate_serially(&mut t).unwrap();
                    assert_eq!(want.len(), (w * h * 3) as usize);
                    assert_eq!(t.read_pixels(0).unwrap().data, want, "{path:?}");
                }
            }
        }

        // A missing strip and a damaged one fail as before.
        let path = dir.join("damaged.tif");
        write_deflate(&path, ByteOrder::Little, 33, 50, 16, 4);
        let mut t = TiffFile::open(&path).unwrap();
        let o = t.order;
        let full = t.ifds[0].clone();
        let offsets = full.u64s(o, tag::STRIP_OFFSETS).unwrap();
        for e in &mut t.ifds[0].entries {
            if e.tag == tag::STRIP_OFFSETS || e.tag == tag::STRIP_BYTE_COUNTS {
                let size = e.bytes.len() / e.count as usize;
                e.bytes.truncate(e.bytes.len() - size);
                e.count -= 1;
            }
        }
        assert!(t.ifds[0].u64s(o, tag::STRIP_OFFSETS).unwrap().len() < offsets.len());
        assert!(inflate_serially(&mut t).is_err());
        assert!(t.read_pixels(0).is_err());
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[offsets[5] as usize + 4] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        let mut t = TiffFile::open(&path).unwrap();
        assert!(inflate_serially(&mut t).is_err());
        assert!(t.read_pixels(0).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Decode time of a Deflate 16-bit RGB TIFF of a 3F's size. Run with
    /// `cargo test --release -p fff-format inflate_time -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn inflate_time() {
        let path = std::env::temp_dir().join(format!("fd-inflate-time-{}.tif", std::process::id()));
        let (w, h) = (7252, 5532);
        write_deflate(&path, ByteOrder::Little, w, h, 16, strip_rows(w, 3, 16));
        eprintln!("{} MB", std::fs::metadata(&path).unwrap().len() >> 20);
        for _ in 0..2 {
            let mut t = TiffFile::open(&path).unwrap();
            let start = std::time::Instant::now();
            let old = inflate_serially(&mut t).unwrap();
            eprintln!("serial: {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
            let start = std::time::Instant::now();
            let new = t.read_pixels(0).unwrap().data;
            eprintln!("parallel: {:.0} ms", start.elapsed().as_secs_f64() * 1000.0);
            assert!(old == new);
        }
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn strips_are_about_a_megabyte() {
        assert_eq!(strip_rows(7992, 3, 16), 21);
        assert_eq!(strip_rows(1, 1, 8), 1 << 20);
        assert_eq!(strip_rows(1_000_000, 3, 16), 1);
    }
}
