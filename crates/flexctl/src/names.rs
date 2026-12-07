//! File name presets on the command line (`flexdrum_imaging::naming`): `--name-preset` or
//! `--name-template` on `scan` and `convert` make every output path a folder and name the file in
//! it, with the preset's conflict policy; `flexctl names` lists presets and variables and shows
//! the names files would get. Presets come from the app's settings file, counters from the
//! counters file next to it, shared with the app under a lock.

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::naming::{
    Conflict, Counters, NameFields, NamePreset, NamePresets, Target, Template, VARS, reserve,
};

use flexdrum_library::ConfigDir;

use crate::Result;

#[derive(Clone, Copy, ValueEnum)]
pub enum ConflictArg {
    /// Keep the existing file and add a number to the new one.
    Counter,
    /// Write nothing when the file exists.
    Skip,
    /// Replace the existing file.
    Overwrite,
}

/// Naming options shared by `scan`, `convert` and `names show`.
#[derive(Args, Clone, Default)]
pub struct NameArgs {
    /// Name outputs with this preset from the app's Settings (see `flexctl names list`); every
    /// output path given (-o, --export, --tiff, ...) is then a folder.
    #[arg(long, conflicts_with = "name_template")]
    pub name_preset: Option<String>,
    /// Name outputs with this template, e.g. "{roll}_{frame_no:2}" (see `flexctl names vars`);
    /// every output path given is then a folder.
    #[arg(long)]
    pub name_template: Option<String>,
    /// When the named file exists (default: the preset's policy, else counter). A preset's
    /// "overwrite" only applies when given here too.
    #[arg(long, value_enum)]
    pub conflict: Option<ConflictArg>,
}

fn load_presets() -> NamePresets {
    let bytes = std::fs::read(ConfigDir::resolve().settings()).unwrap_or_default();
    NamePresets::from_settings_json(&bytes)
}

/// Names outputs from a preset or template.
pub struct Namer {
    label: String,
    template: Template,
    conflict: Conflict,
}

impl Namer {
    /// None without --name-preset or --name-template: paths are used as given.
    pub fn new(a: &NameArgs) -> Result<Option<Namer>> {
        let preset = match (&a.name_preset, &a.name_template) {
            (Some(name), _) => load_presets()
                .get(name)
                .ok_or_else(|| format!("no name preset \"{name}\" (see `flexctl names list`)"))?,
            (None, Some(t)) => NamePreset::new("--name-template", t),
            (None, None) => return Ok(None),
        };
        let template = Template::parse(&preset.template).map_err(|errs| {
            let list: Vec<String> = errs.iter().map(|e| e.to_string()).collect();
            format!("template {:?}: {}", preset.template, list.join("; "))
        })?;
        let conflict = match a.conflict {
            Some(ConflictArg::Counter) => Conflict::Counter,
            Some(ConflictArg::Skip) => Conflict::Skip,
            Some(ConflictArg::Overwrite) => Conflict::Overwrite,
            // Replacing files needs saying so on the command line.
            None if preset.conflict == Conflict::Overwrite => {
                eprintln!(
                    "note: the preset replaces existing files; add --conflict overwrite to allow \
                     it here (adding a number instead)"
                );
                Conflict::Counter
            }
            None => preset.conflict,
        };
        Ok(Some(Namer {
            label: preset.name,
            template,
            conflict,
        }))
    }

    /// The file in folder `dir` for `doc` with extension `ext`, reserved under the policy (the
    /// counters advance when one is used); None when skipped.
    pub fn place(
        &self,
        doc: &ScanDocument,
        name: &str,
        dir: &Path,
        ext: &str,
    ) -> Result<Option<PathBuf>> {
        let mut f = fields(doc, name);
        let roll = f.catalog.as_ref().map(|c| c.roll_id.clone());
        let none = |_: &Path| false;
        let t = Counters::update(&ConfigDir::resolve().counters(), |c| {
            f.counters = c.values(roll.as_deref(), f.now.date(), 0);
            let e = self.template.expand(&f);
            if !e.missing.is_empty() {
                eprintln!(
                    "note: no value for {} in {}",
                    e.missing
                        .iter()
                        .map(|m| format!("{{{m}}}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    self.label
                );
            }
            let r = reserve(dir, &e, ext, self.conflict, &none);
            if matches!(r, Ok(Target::New(_) | Target::Replace(_))) && self.template.uses_counters()
            {
                c.advance(roll.as_deref(), f.now.date());
            }
            r
        })??;
        Ok(match t {
            Target::Skipped(p) => {
                eprintln!("skipped {}: it exists", p.display());
                None
            }
            Target::Replace(p) => {
                eprintln!("replacing {}", p.display());
                Some(p)
            }
            Target::New(p) => Some(p),
        })
    }
}

/// What `doc` is named from (`{rotation}` included).
fn fields(doc: &ScanDocument, name: &str) -> NameFields {
    NameFields::of_document(doc, &doc.current(), name, None)
}

/// `p` as given without a namer, else the named file in folder `p` (None when skipped).
pub fn place(
    namer: Option<&Namer>,
    doc: &ScanDocument,
    name: &str,
    p: &Path,
    ext: &str,
) -> Result<Option<PathBuf>> {
    match namer {
        None => Ok(Some(p.to_path_buf())),
        Some(n) => n.place(doc, name, p, ext),
    }
}

#[derive(Args)]
pub struct NamesArgs {
    #[command(subcommand)]
    cmd: NamesCmd,
}

#[derive(Subcommand)]
enum NamesCmd {
    /// List the presets (built-in and the app's), their templates and conflict policies.
    List,
    /// List the template variables.
    Vars,
    /// Print the names files would get, without writing anything.
    Show {
        files: Vec<PathBuf>,
        #[command(flatten)]
        naming: NameArgs,
        /// File name extension to show.
        #[arg(long, default_value = "tif")]
        ext: String,
    },
}

pub fn run(args: NamesArgs) -> Result<()> {
    match args.cmd {
        NamesCmd::List => {
            let p = load_presets();
            for preset in p.all() {
                let mut tags = Vec::new();
                if NamePresets::is_built_in(&preset.name) {
                    tags.push("built-in");
                }
                if preset.name == p.scan_preset().name {
                    tags.push("scans");
                }
                if preset.name == p.export_preset().name {
                    tags.push("exports");
                }
                println!(
                    "{:<20} {:<40} {:<9} {}",
                    preset.name,
                    preset.template,
                    preset.conflict.id(),
                    tags.join(", ")
                );
            }
        }
        NamesCmd::Vars => {
            for v in VARS {
                println!("{:<8} {{{}}}  {}", v.group, v.name, v.help);
            }
        }
        NamesCmd::Show { files, naming, ext } => {
            let naming = if naming.name_preset.is_none() && naming.name_template.is_none() {
                NameArgs {
                    name_preset: Some(load_presets().export_preset().name),
                    ..naming
                }
            } else {
                naming
            };
            let Some(namer) = Namer::new(&naming)? else {
                return Ok(());
            };
            let counters = Counters::load(&ConfigDir::resolve().counters());
            for (i, f) in files.iter().enumerate() {
                let doc = ScanDocument::open(f)?;
                let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned());
                let mut nf = fields(&doc, &stem.unwrap_or_default());
                let roll = nf.catalog.as_ref().map(|c| c.roll_id.clone());
                let ahead = if namer.template.uses_counters() {
                    i as u64
                } else {
                    0
                };
                nf.counters = counters.values(roll.as_deref(), nf.now.date(), ahead);
                let e = namer.template.expand(&nf);
                let missing = if e.missing.is_empty() {
                    String::new()
                } else {
                    format!(
                        "  (no value: {})",
                        e.missing
                            .iter()
                            .map(|m| format!("{{{m}}}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                println!("{}\t{}{missing}", f.display(), e.display(&ext));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexdrum_imaging::develop::Film;
    use flexdrum_imaging::image::Image;
    use flexdrum_imaging::orient::Orient;
    use flexdrum_imaging::workflow::{self, ScanDetails};

    #[test]
    fn a_rotated_document_is_named_with_its_rotation() {
        let details = ScanDetails {
            dpi: 400.0,
            frame_name: "Test".into(),
            ..Default::default()
        };
        let mut doc = workflow::document_from_scan(
            Image::new(40, 30),
            &details,
            workflow::default_setting(Film::ColorNegative),
        );
        let t = Template::parse("{name}_{rotation}").unwrap();
        assert_eq!(t.expand(&fields(&doc, "a")).display(""), "a_");
        let turned = Orient::IDENTITY.rotated(1).apply_to(doc.current());
        *doc.settings.current_mut().unwrap() = turned;
        assert_eq!(t.expand(&fields(&doc, "a")).display(""), "a_r90");
    }
}
