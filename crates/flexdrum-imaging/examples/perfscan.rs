//! perfscan FILE OUTDIR [skew=DEG] [turn=N] [print] [dust] op...
use flexdrum_imaging::ScanDocumentExt;
use flexdrum_imaging::develop::{self, Dust, DustDetector, EngineKind, FitHints};
use flexdrum_imaging::document::{ExportOptions, Flavor, ScanDocument};
use flexdrum_imaging::export::{ExportSpec, Format};
use flexdrum_imaging::orient::Orient;
use flexdrum_imaging::settings::ImageSetting;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn mb(k: &str) -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let l = s.lines().find(|l| l.starts_with(k)).unwrap();
    l.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() / 1024
}

fn cpu() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap();
    let v: Vec<&str> = s.rsplit(')').next().unwrap().split_whitespace().collect();
    (v[11].parse::<f64>().unwrap() + v[12].parse::<f64>().unwrap()) / 100.0
}

fn run<T>(name: &str, f: impl FnOnce() -> T) -> T {
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    let (r0, c0, t) = (mb("VmRSS"), cpu(), Instant::now());
    let out = f();
    let (w, c) = (t.elapsed().as_secs_f64(), cpu() - c0);
    let peak = mb("VmHWM").saturating_sub(r0);
    println!(
        "{name:<12} wall {w:7.2}s  cpu {c:7.2}s  cores {:4.1}  before {r0:5} MB  peak +{peak:5} MB",
        c / w
    );
    out
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = PathBuf::from(&a[1]);
    let mut doc = run("open", || ScanDocument::open(Path::new(&a[0])).unwrap());
    let img = doc.image.load().unwrap();
    println!(
        "{} x {}, {} MB",
        img.width,
        img.height,
        (img.data.len() * 2) >> 20
    );
    for op in &a[2..] {
        let mut s = doc.current();
        let mut set = |s: ImageSetting| *doc.settings.current_mut().unwrap() = s;
        if let Some(v) = op.strip_prefix("skew=") {
            develop::set_skew(&mut s, v.parse().unwrap());
            set(s);
            continue;
        }
        if let Some(v) = op.strip_prefix("turn=") {
            set(Orient {
                turns: v.parse().unwrap(),
                mirror: false,
            }
            .apply_to(s));
            continue;
        }
        if op == "print" {
            let v = img.downscale(2400);
            set(develop::fit_with(s, EngineKind::Print, &v, true, FitHints::default()).unwrap());
            continue;
        }
        if op == "dust" {
            let d = Dust {
                on: true,
                level: 50,
                grain: false,
                detector: DustDetector::Auto,
                fill: None,
            };
            develop::set_dust(&mut s, &d);
            set(s);
            continue;
        }
        let p = dir.join(format!("o-{op}"));
        let export = |format: Format, bits: u16, compress: bool, optimize_jpeg: bool| {
            let opts = ExportOptions {
                compress,
                optimize_jpeg,
                ..Default::default()
            };
            let spec = ExportSpec {
                format,
                bits,
                ..Default::default()
            };
            run(op, || doc.export(&p, &spec, &opts).map(|_| ()).unwrap())
        };
        match op.as_str() {
            "tiff16" => export(Format::Tiff, 16, true, true),
            "tiff8" => export(Format::Tiff, 8, true, true),
            "tiffraw" => export(Format::Tiff, 16, false, true),
            "png16" => export(Format::Png, 16, true, true),
            "png8" => export(Format::Png, 8, true, true),
            "jpeg" => export(Format::Jpeg, 8, true, true),
            "jpegstream" => export(Format::Jpeg, 8, true, false),
            "webp" => export(Format::WebP, 8, true, true),
            "avif" => export(Format::Avif, 8, true, true),
            "jxl" => export(Format::Jxl, 16, true, true),
            "dng" => export(Format::Dng, 16, true, true),
            "save" => drop(run(op, || doc.save(&p, Flavor::Flexdrum).unwrap())),
            "saveflex" => drop(run(op, || doc.save(&p, Flavor::FlexColor).unwrap())),
            "view" => drop(run(op, || black_box(img.downscale(2400)))),
            "focus" => {
                let v = img.downscale(2400);
                drop(run(op, || {
                    black_box(flexdrum_imaging::sharpness::FocusMap::measure_peaks(
                        &img, v.width, v.height,
                    ))
                }))
            }
            "dustfind" => drop(run(op, || {
                black_box(flexdrum_imaging::dust::detect_marks(&img, doc.dpi, 50.0))
            })),
            "viewrender" => {
                let v = img.downscale(2400);
                let s = doc.current();
                run(op, || {
                    for _ in 0..10 {
                        black_box(develop::develop(&v, &s, 0.0, doc.dpi, true));
                    }
                })
            }
            o => panic!("{o}"),
        }
        if let Ok(m) = std::fs::metadata(&p) {
            println!("             file {} MB", m.len() >> 20);
            if std::env::var_os("KEEP").is_none() {
                std::fs::remove_file(&p).unwrap();
            }
        }
    }
}
