//! Records the commit the app is built from (`FLEXDRUM_COMMIT`) for Settings > Developer's
//! diagnostics; "unknown" outside a git checkout. On Windows, also embeds the program icon.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn main() {
    let commit = git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=FLEXDRUM_COMMIT={commit}");
    // Build again when HEAD moves: the worktree's HEAD, the branch it points at, packed refs.
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        println!("cargo:rerun-if-changed={dir}/HEAD");
    }
    if let Some(common) = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]) {
        println!("cargo:rerun-if-changed={common}/packed-refs");
        if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
            println!("cargo:rerun-if-changed={common}/{branch}");
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    // The program icon Explorer, the taskbar and the installer's shortcuts show.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows/flexdrum.rc");
        println!("cargo:rerun-if-changed=../../packaging/icons/flexdrum.ico");
        embed_resource::compile("windows/flexdrum.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("compiling the Windows resources");
    }
}
