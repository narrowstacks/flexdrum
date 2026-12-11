//! `flexctl presets`: the export presets `--export-preset` takes, built-in and the app's, with what
//! each one writes.

use clap::Args;
use flexdrum_library::presets::{ExportPreset, OutputKind};

use crate::Result;

#[derive(Args)]
pub struct PresetsArgs {
    /// Print JSON: the presets as the app stores them.
    #[arg(long)]
    json: bool,
}

pub fn run(args: PresetsArgs) -> Result<()> {
    let all = crate::app::export_presets();
    if args.json {
        println!("{}", serde_json::to_string_pretty(&all)?);
        return Ok(());
    }
    for p in &all {
        let origin = if ExportPreset::is_builtin(&p.name) {
            "built-in"
        } else {
            "yours"
        };
        println!(
            "{:<20} {:<13} {:<9} {}",
            p.name,
            p.kind.label(),
            origin,
            describe(p)
        );
    }
    Ok(())
}

/// "JPEG 8-bit q85, long edge 2048 px, sRGB".
pub fn describe(p: &ExportPreset) -> String {
    let Some(spec) = p.spec() else {
        return match p.kind {
            OutputKind::File3F { flexcolor: true } => "FlexColor 3F".into(),
            _ => "Flexdrum 3F".into(),
        };
    };
    if !matches!(p.kind, OutputKind::Edited) {
        return "linear DNG, full size".into();
    }
    let mut parts = vec![format!("{} {}-bit", spec.format.label(), spec.bits())];
    if spec.format.has_quality() {
        parts[0].push_str(&format!(" q{}", spec.quality()));
    }
    let mut size = Vec::new();
    if let Some(e) = spec.long_edge {
        size.push(format!("long edge {e} px"));
    }
    if let Some(e) = spec.short_edge {
        size.push(format!("short edge {e} px"));
    }
    if let Some((w, h)) = spec.fit {
        size.push(format!("fit {w}x{h} px"));
    }
    if let Some(pc) = spec.scale_percent {
        size.push(format!("{pc}%"));
    }
    parts.push(if size.is_empty() {
        "full size".into()
    } else {
        size.join(", ")
    });
    if let Some(s) = p.space {
        parts.push(crate::choices::output_space_name(s).into());
    }
    if spec.flat {
        parts.push("flat".into());
    }
    parts.join(", ")
}
