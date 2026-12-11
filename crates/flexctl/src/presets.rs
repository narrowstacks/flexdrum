//! `flexctl presets`: the export presets `--export-preset` takes, built-in and the app's, with what
//! each one writes.

use clap::Args;
use flexdrum_library::presets::ExportPreset;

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
            p.describe()
        );
    }
    Ok(())
}
