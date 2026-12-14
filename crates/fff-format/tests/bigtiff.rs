//! BigTIFF and large scans: our BigTIFF files decode with an independent reader (the `tiff`
//! crate, and libtiff's `tiffinfo` when installed), and scans past FlexColor's 3F limits are saved
//! in readable strips.
//!
//! One test writes 4.3 GB and only runs on request:
//!
//!   cargo test -p fff-format --test bigtiff -- --ignored --nocapture

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;

use fff_format::document::{
    FLEXCOLOR_MAX_LINES, Flavor, SaveOptions, ScanDocument, SourceInfo, Uncorrected,
};
use fff_format::image::Image;
use fff_format::settings::{ImageCorrection, ImageSetting, ScanMetadata};
use fff_format::tiff::{self, ByteOrder, IfdSpec, TiffFile, TiffKind, tag};

/// Deletes a file when dropped, so a failing test does not leave gigabytes behind.
struct Removed(PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fd-bigtiff-it-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn doc_from(img: Image) -> ScanDocument {
    let meta = ScanMetadata {
        dpi: 3200.0,
        ..Default::default()
    };
    ScanDocument::new(
        img,
        3200.0,
        ImageSetting::new("Scan", ImageCorrection::positive()),
        meta,
        SourceInfo::scanner_848(3200.0, 3, 2.0, "SIM", "fff-format test"),
    )
}

/// `tiffinfo` output when libtiff's tools are installed.
fn tiffinfo(path: &Path) -> Option<String> {
    let out = Command::new("tiffinfo").arg(path).output().ok()?;
    assert!(
        out.status.success(),
        "tiffinfo failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn bigtiff_decodes_with_the_tiff_crate_and_libtiff() {
    use ::tiff::decoder::{Decoder, DecodingResult};
    for (deflate, order) in [(false, ByteOrder::Little), (true, ByteOrder::Big)] {
        let (w, h) = (37u32, 23u32);
        let px: Vec<u16> = (0..w * h * 3).map(|v| (v * 211 % 65536) as u16).collect();
        let data: Vec<u8> = px.iter().flat_map(|v| order.u16(*v)).collect();
        let path = temp(&format!("big-{deflate}.tif"));
        tiff::write_as(
            &path,
            order,
            TiffKind::Big,
            vec![IfdSpec {
                width: w,
                height: h,
                bits: 16,
                samples: 3,
                photometric: 2,
                entries: vec![],
                pixels: Box::new(move |wr| wr.write_all(&data)),
                rows_per_strip: Some(5),
                planar_config: true,
                deflate,
                children: Vec::new(),
            }],
        )
        .unwrap();
        let mut d =
            Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap())).unwrap();
        assert_eq!(d.dimensions().unwrap(), (w, h));
        match d.read_image().unwrap() {
            DecodingResult::U16(v) => assert_eq!(v, px),
            _ => panic!("unexpected sample type"),
        }
        assert_eq!(&std::fs::read(&path).unwrap()[2..4], order.u16(43));
        if let Some(info) = tiffinfo(&path) {
            assert!(info.contains("Image Width: 37 Image Length: 23"), "{info}");
        }
        std::fs::remove_file(&path).ok();
    }
}

#[test]
fn scans_past_flexcolor_limits_save_in_strips() {
    // Too many lines for FlexColor, yet small: 20 px wide.
    let (w, h) = (20, FLEXCOLOR_MAX_LINES);
    let mut img = Image::new(w, h);
    for (i, v) in img.data.iter_mut().enumerate() {
        *v = (i % 16384) as u16;
    }
    let doc = doc_from(img);
    let strict = temp("strict.3f");
    assert!(
        doc.write_3f(
            &strict,
            Flavor::FlexColor,
            SaveOptions::default(),
            &Uncorrected
        )
        .is_err()
    );

    let ours = temp("ours.3f");
    doc.write_3f(
        &ours,
        Flavor::Flexdrum,
        SaveOptions::default(),
        &Uncorrected,
    )
    .unwrap();
    let t = TiffFile::open(&ours).unwrap();
    assert_eq!(t.kind, TiffKind::Classic);
    let strips = t.ifds[0].u64s(t.order, tag::STRIP_OFFSETS).unwrap().len();
    assert_eq!(
        strips,
        h.div_ceil(tiff::strip_rows(w as u32, 3, 16) as usize)
    );
    let back = ScanDocument::open(&ours).unwrap();
    assert_eq!(back.image.load().unwrap(), doc.image.load().unwrap());

    // Within the limits the Flexdrum flavor keeps FlexColor's single strip.
    let small = doc_from(Image::new(20, 10));
    small
        .write_3f(
            &ours,
            Flavor::Flexdrum,
            SaveOptions::default(),
            &Uncorrected,
        )
        .unwrap();
    let t = TiffFile::open(&ours).unwrap();
    assert_eq!(
        t.ifds[0].u64s(t.order, tag::STRIP_OFFSETS).unwrap().len(),
        1
    );
    std::fs::remove_file(&ours).ok();
}

/// Streams a 4.3 GB uncompressed TIFF without holding it: the writer must pick BigTIFF, and the
/// last row must sit past 4 GiB where its strip offset says.
#[test]
#[ignore = "writes 4.3 GB to the temp dir"]
fn over_4_gib_streams_as_bigtiff() {
    let (w, h) = (24_000u32, 30_000u32);
    let row = (w * 6) as usize;
    let fill = |y: u32| -> Vec<u8> {
        let v = (y % 65536) as u16;
        v.to_le_bytes().repeat(row / 2)
    };
    let path = temp("huge.tif");
    let _cleanup = Removed(path.clone());
    let kind = tiff::write(
        &path,
        ByteOrder::Little,
        vec![IfdSpec {
            width: w,
            height: h,
            bits: 16,
            samples: 3,
            photometric: 2,
            entries: vec![],
            pixels: Box::new(move |wr| {
                for y in 0..h {
                    wr.write_all(&fill(y))?;
                }
                Ok(())
            }),
            rows_per_strip: Some(tiff::strip_rows(w, 3, 16)),
            planar_config: true,
            deflate: false,
            children: Vec::new(),
        }],
    )
    .unwrap();
    assert_eq!(kind, TiffKind::Big);
    let len = std::fs::metadata(&path).unwrap().len();
    assert!(len > u64::from(u32::MAX), "{len}");
    let t = TiffFile::open(&path).unwrap();
    let offsets = t.ifds[0].u64s(t.order, tag::STRIP_OFFSETS).unwrap();
    let rps = u64::from(tiff::strip_rows(w, 3, 16));
    let last = *offsets.last().unwrap();
    assert!(last > u64::from(u32::MAX));
    // The last row of the image.
    let rows_before = (offsets.len() as u64 - 1) * rps;
    let at = last + (u64::from(h) - 1 - rows_before) * row as u64;
    let mut f = std::fs::File::open(&path).unwrap();
    f.seek(SeekFrom::Start(at)).unwrap();
    let mut buf = vec![0u8; row];
    f.read_exact(&mut buf).unwrap();
    assert_eq!(buf, fill(h - 1));
    if let Some(info) = tiffinfo(&path) {
        assert!(
            info.contains("Image Width: 24000 Image Length: 30000"),
            "{info}"
        );
    }
}
