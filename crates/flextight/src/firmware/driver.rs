//! Hasselblad's Windows scanner driver, from the same FlexColor download as the firmware.
//!
//! The Windows installer of FlexColor has an INF file and a signed catalog that make Windows
//! attach its own scanner driver to a Flextight ([`flextight_transport::driver`]). The firmware
//! import keeps them on a 64-bit Windows, so that nobody has to install FlexColor for them. Like
//! the firmware they come from the user's own download, and Flexdrum does not include them.

use std::io;
use std::path::{Path, PathBuf};

use flextight_transport::driver::{Install, catalog_name, flextight_ids, install};
use serde::{Deserialize, Serialize};

use super::import::{base_name, sha256_hex};
use crate::{Error, Result};

const FOLDER: &str = "windows-driver";
const MANIFEST: &str = "manifest.json";

/// Largest INF or catalog taken (Hasselblad's are a few KB).
pub(super) const MAX_FILE: u64 = 1 << 20;
/// INF files and catalogs for a Flextight kept in one import.
const MAX_FILES: usize = 256;

/// The INF files for a Flextight and the catalogs that an import comes across.
#[derive(Default)]
pub(super) struct Seen(Vec<Entry>);

struct Entry {
    name: String,
    origin: String,
    data: Vec<u8>,
}

/// Whether a file called `name` can be part of the package.
pub(super) fn wanted(name: &str) -> bool {
    let name = base_name(name).to_ascii_lowercase();
    // The name goes into a file path and a command line.
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ');
    (name.ends_with(".inf") || name.ends_with(".cat")) && name.chars().all(plain)
}

fn is_inf(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".inf")
}

/// Whether a catalog, which has its text as UTF-16, names a Flextight.
fn catalog_lists_flextight(data: &[u8]) -> bool {
    let id: Vec<u8> = b"flextight".iter().flat_map(|c| [*c, 0]).collect();
    data.windows(id.len()).any(|w| w.eq_ignore_ascii_case(&id))
}

impl Seen {
    pub(super) fn add(&mut self, name: &str, origin: String, data: Vec<u8>) {
        // A folder can have hundreds of other drivers. A catalog lists the hardware ids of its INF.
        let useful = match is_inf(name) {
            true => flextight_ids(&data) > 0,
            false => catalog_lists_flextight(&data),
        };
        if useful && self.0.len() < MAX_FILES {
            self.0.push(Entry {
                name: name.into(),
                origin,
                data,
            });
        }
    }

    /// The INF for the most scanners whose catalog is there too. The catalog can have the same
    /// name in another folder: one beside the INF comes first.
    pub(super) fn package(&self, source: &str) -> Option<Package> {
        let folder = |e: &Entry| {
            e.origin
                .rsplit_once(['/', '\\'])
                .map(|(d, _)| d.to_string())
        };
        let (inf, cat) = (self.0.iter())
            .filter(|e| is_inf(&e.name))
            .filter_map(|inf| {
                let name = catalog_name(&inf.data)?;
                let cat = (self.0.iter())
                    .filter(|e| e.name.eq_ignore_ascii_case(&name))
                    .max_by_key(|e| folder(e) == folder(inf))?;
                Some((inf, cat))
            })
            .max_by_key(|(inf, _)| flextight_ids(&inf.data))?;
        let record = |e: &Entry| DriverFile {
            name: e.name.clone(),
            origin: e.origin.clone(),
            size: e.data.len() as u64,
            sha256: sha256_hex(&e.data),
        };
        Some(Package {
            manifest: DriverManifest {
                source: source.into(),
                inf: record(inf),
                catalog: record(cat),
            },
            inf: inf.data.clone(),
            catalog: cat.data.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DriverFile {
    pub name: String,
    /// Where it was in the source.
    pub origin: String,
    pub size: u64,
    pub sha256: String,
}

/// What is stored next to the two files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DriverManifest {
    /// File or folder name the user imported from.
    pub source: String,
    pub inf: DriverFile,
    pub catalog: DriverFile,
}

/// A package found in a download.
#[derive(Debug)]
pub struct Package {
    pub manifest: DriverManifest,
    inf: Vec<u8>,
    catalog: Vec<u8>,
}

/// Keeps `package` in `root`, the folder of the firmware sets, in place of an earlier one.
pub fn store(package: &Package, root: &Path) -> Result<()> {
    let m = &package.manifest;
    let json = serde_json::to_vec_pretty(m)
        .map_err(|e| Error::Firmware(format!("driver manifest: {e}")))?;
    super::import::replace_folder(
        root,
        FOLDER,
        &[
            (&m.inf.name, &package.inf),
            (&m.catalog.name, &package.catalog),
            (MANIFEST, &json),
        ],
    )
}

/// A stored package, after checking that its files are still the imported ones.
#[derive(Clone, Debug)]
pub struct Stored {
    pub dir: PathBuf,
    pub manifest: DriverManifest,
}

/// The package under `root`, if one was imported. Errors when it is there but damaged.
pub fn stored(root: &Path) -> Result<Option<Stored>> {
    let dir = root.join(FOLDER);
    let bytes = match std::fs::read(dir.join(MANIFEST)) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let manifest: DriverManifest = serde_json::from_slice(&bytes)
        .map_err(|e| Error::Firmware(format!("{}: {e}", dir.join(MANIFEST).display())))?;
    for f in [&manifest.inf, &manifest.catalog] {
        if !wanted(&f.name) || base_name(&f.name) != f.name {
            return Err(Error::Firmware(format!("{} is not a driver file", f.name)));
        }
        if sha256_hex(&std::fs::read(dir.join(&f.name))?) != f.sha256 {
            return Err(Error::Firmware(format!(
                "{} changed since it was imported; import it again",
                f.name
            )));
        }
    }
    Ok(Some(Stored { dir, manifest }))
}

/// Registers the package under `root` with Windows, which asks for the permission of an
/// administrator and checks Hasselblad's signature.
pub fn register(root: &Path) -> Result<Install> {
    let stored = stored(root)?.ok_or_else(|| {
        Error::Firmware(
            "no scanner driver on this computer; import the Windows FlexColor download first"
                .into(),
        )
    })?;
    Ok(install(&stored.dir.join(&stored.manifest.inf.name))?)
}

/// A made-up INF and catalog that Windows would refuse. For tests and the UI harness only.
#[doc(hidden)]
pub fn write_synthetic(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(
        dir.join("SCANNER_64BIT.INF"),
        "[Version]\nCatalogFile.NTamd64=scanner_amd64.cat\n[Manufacturer]\n%M%=Models,NTamd64\n\
         [Models.NTamd64]\n%A%=S, SBP2\\Imacon__&Flextight_848___&CMDSETID104D8\n\
         %B%=S, SBP2\\Imacon__&Flextight_X5____&CMDSETID104D8\n",
    )?;
    std::fs::write(
        dir.join("SCANNER_AMD64.CAT"),
        "flextight"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firmware::import;
    use crate::model::Model;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flextight-drv-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_import_keeps_the_driver_beside_the_firmware() {
        let (src, root) = (tmp("src"), tmp("root"));
        import::write_synthetic_848(&src, 185).unwrap();
        write_synthetic(&src.join("Drivers")).unwrap();
        // One for a camera, and one for 32-bit Windows.
        std::fs::write(src.join("CAMERA.INF"), "[Version]\nCatalogFile=c.cat\n").unwrap();
        let run =
            |driver| import::import_with(&src, &root, &[Model::F848], driver, &mut |_: &str| {});
        // Only a computer that can use the driver keeps it.
        run(false).unwrap();
        assert!(stored(&root).unwrap().is_none());
        let done = run(true).unwrap();
        assert_eq!((done.sets.len(), done.driver_error.is_none()), (1, true));
        let kept = stored(&root).unwrap().unwrap();
        assert_eq!(kept.manifest.inf.name, "SCANNER_64BIT.INF");
        assert_eq!(kept.manifest.catalog.name, "SCANNER_AMD64.CAT");
        assert!(kept.dir.join("SCANNER_64BIT.INF").exists());
        // The Mac download has no driver: the stored one stays.
        std::fs::remove_dir_all(src.join("Drivers")).unwrap();
        run(true).unwrap();
        assert!(stored(&root).unwrap().is_some());
        // A changed file is not given to Windows.
        std::fs::write(kept.dir.join("SCANNER_64BIT.INF"), "changed").unwrap();
        assert!(stored(&root).is_err());
        assert!(register(&root).is_err());
        for d in [src, root] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// The firmware is complete before the Windows installer is read: the import reads on.
    #[test]
    fn the_driver_can_be_in_a_later_archive() {
        use std::io::Write;
        let (src, drv) = (tmp("later"), tmp("later-drv"));
        import::write_synthetic_all(&src, 185).unwrap();
        write_synthetic(&drv).unwrap();
        for (name, with) in [("a.zip", false), ("b.zip", true)] {
            let mut z = zip::ZipWriter::new(std::fs::File::create(src.join(name)).unwrap());
            for f in ["SCANNER_64BIT.INF", "SCANNER_AMD64.CAT"] {
                if with {
                    z.start_file(f, zip::write::SimpleFileOptions::default())
                        .unwrap();
                    z.write_all(&std::fs::read(drv.join(f)).unwrap()).unwrap();
                }
            }
            z.finish().unwrap();
        }
        let (_, package) = import::look(&src, &[], true, &mut |_: &str| {}).unwrap();
        let origin = package.unwrap().manifest.inf.origin;
        assert!(origin.ends_with("b.zip/SCANNER_64BIT.INF"), "{origin}");
        for d in [src, drv] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn an_inf_without_its_catalog_is_no_package() {
        let src = tmp("nocat");
        write_synthetic(&src).unwrap();
        let read = |n: &str| std::fs::read(src.join(n)).unwrap();
        let (inf, cat) = (read("SCANNER_64BIT.INF"), read("SCANNER_AMD64.CAT"));
        let mut seen = Seen::default();
        seen.add("a.inf", "x/a.inf".into(), inf.clone());
        seen.add("other.cat", "x/other.cat".into(), cat.clone());
        assert!(seen.package("x").is_none());
        // The catalog beside the INF is the one it was made with.
        let mut seen = Seen::default();
        for dir in ["x/1", "x/2", "x/3"] {
            seen.add(
                "scanner_amd64.cat",
                format!("{dir}/scanner_amd64.cat"),
                cat.clone(),
            );
        }
        seen.add("a.inf", "x/2/a.inf".into(), inf);
        let p = seen.package("x").unwrap();
        assert_eq!(p.manifest.catalog.origin, "x/2/scanner_amd64.cat");
        let _ = std::fs::remove_dir_all(src);
    }

    /// Reads the real installer when it has been extracted locally (tools/re/extract.sh).
    /// FlexColor's HASSELBLAD_64BIT.INF names no catalog, so it is unsigned: the signed one is
    /// HASSELBLAD.INF, for both processors.
    #[test]
    fn the_real_installer_has_a_signed_driver() {
        let vendor = std::env::var_os("FLEXDRUM_VENDOR_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor"));
        for source in ["win/files", "win/setup/fc/FlexColor_v4891_Installer.exe"] {
            let source = vendor.join(source);
            if !source.exists() {
                continue;
            }
            let (_, package) = import::look(&source, &[], true, &mut |_: &str| {}).unwrap();
            let m = package.expect("a driver").manifest;
            assert_eq!(m.inf.name.to_lowercase(), "hasselblad.inf");
            assert_eq!(m.catalog.name.to_lowercase(), "hasselblad_amd64.cat");
            assert_eq!(
                m.inf.sha256,
                "d76764268a3a539d37975d3e87fb910f060365669c8eb93b6c10f5194ee87ca3"
            );
            assert_eq!(
                m.catalog.sha256,
                "64f2ca536e867a1441e4f9bcd02f5d5f075b814b21b93a55e14d079aa160b939"
            );
        }
    }

    #[test]
    fn only_plain_names_are_taken() {
        assert!(wanted("fc/Drivers/HASSELBLAD_64BIT.INF"));
        assert!(wanted("hasselblad_amd64.cat"));
        for n in ["a\".inf", "a:b.inf", "%x%.cat", "driver.sys"] {
            assert!(!wanted(n), "{n}");
        }
    }
}
