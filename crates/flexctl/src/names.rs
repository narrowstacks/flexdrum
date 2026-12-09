//! File name presets on the command line (`flexdrum_imaging::naming`): `--name-preset` or
//! `--name-template` on `scan` and `convert` make every output path a folder and name the file in
//! it, with the preset's conflict policy; `flexctl names` lists presets and variables and shows
//! the names files would get. Presets come from the app's settings file, counters from the
//! counters file next to it, shared with the app under a lock (neither with `--no-app-settings`,
//! see `app`).

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::naming::{
    Conflict, Counters, NameFields, NamePreset, NamePresets, Place, Target, Template, VARS,
    reserve, reserve_named,
};

use crate::Result;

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
    #[arg(long, value_parser = crate::choices::conflict())]
    pub conflict: Option<Conflict>,
}

fn load_presets() -> NamePresets {
    crate::app::name_presets()
}

/// Names outputs from a preset or template.
pub struct Namer {
    label: String,
    template: Template,
    conflict: Conflict,
}

/// The preset and its parsed template; None without --name-preset or --name-template. Refuses a
/// template that counts when there are no counters (`--no-app-settings`).
fn preset(a: &NameArgs) -> Result<Option<(NamePreset, Template)>> {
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
    if template.uses_counters() && crate::app::counters().is_none() {
        return Err(format!(
            "{} numbers files with the app's counters, which --no-app-settings leaves alone; use \
             a template without counters",
            preset.name
        )
        .into());
    }
    Ok(Some((preset, template)))
}

/// Checks the naming options before a scan, so a bad one fails before the scanner runs.
pub fn check(a: &NameArgs) -> Result<()> {
    preset(a).map(|_| ())
}

impl Namer {
    /// None without --name-preset or --name-template: paths are used as given.
    pub fn new(a: &NameArgs) -> Result<Option<Namer>> {
        let Some((preset, template)) = preset(a)? else {
            return Ok(None);
        };
        let conflict = match a.conflict {
            Some(c) => c,
            // Replacing files needs saying so on the command line.
            None if preset.conflict == Conflict::Overwrite => {
                eprintln!(
                    "note: the preset replaces existing files; add --conflict overwrite to allow \
                     it here (adding a number instead)"
                );
                Conflict::default()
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
        let none = |_: &Path| false;
        let place = Place {
            dir,
            ext,
            policy: self.conflict,
            protected: &none,
        };
        let (t, e) = match crate::app::counters() {
            Some(counters) => {
                reserve_named(&counters, &self.template, fields(doc, name), None, &place)?
            }
            // No counters file (`Namer::new` refused templates that count).
            None => {
                let e = self.template.expand(&fields(doc, name));
                (reserve(dir, &e, ext, self.conflict, &none)?, e)
            }
        };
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
    let now = chrono::Local::now().naive_local();
    NameFields::of_document(doc, &doc.current(), name, &Default::default(), now)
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
            let counters = crate::app::counters()
                .map(|p| Counters::load(&p))
                .unwrap_or_default();
            for (i, f) in files.iter().enumerate() {
                let doc = crate::open_doc(f)?;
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
            flexdrum_imaging::document::DateTime::from_unix(0),
        );
        let t = Template::parse("{name}_{rotation}").unwrap();
        assert_eq!(t.expand(&fields(&doc, "a")).display(""), "a_");
        let turned = Orient::IDENTITY.rotated(1).apply_to(doc.current());
        *doc.settings.current_mut().unwrap() = turned;
        assert_eq!(t.expand(&fields(&doc, "a")).display(""), "a_r90");
    }
}
