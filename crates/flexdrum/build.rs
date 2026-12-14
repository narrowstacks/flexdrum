//! Records the commit the app is built from (`FLEXDRUM_COMMIT`) for Settings > Developer's
//! diagnostics; "unknown" outside a git checkout. On Windows, also embeds the program icon.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// Embeds every help topic (`docs/help/*.md`), the section list and every help picture
/// (`docs/help/img/*`) through a generated `help_sources.rs`, so a new file needs no code change.
fn embed_help() {
    use std::fmt::Write as _;
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let dir = std::path::Path::new(&manifest).join("../../docs/help");
    let dir = dir.canonicalize().expect("docs/help exists");
    // A directory: Cargo looks at every file under it.
    println!("cargo:rerun-if-changed={}", dir.display());
    let sorted = |d: &std::path::Path| -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(d)
            .map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        v.sort();
        v
    };
    let mut out = String::from("const SOURCES: &[(&str, &str)] = &[\n");
    for path in sorted(&dir) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".md") {
            writeln!(
                out,
                "    ({id:?}, include_str!({:?})),",
                path.display().to_string()
            )
            .unwrap();
        }
    }
    out.push_str("];\n\n");
    writeln!(
        out,
        "const SECTIONS_SRC: &str = include_str!({:?});\n",
        dir.join("sections.txt").display().to_string()
    )
    .unwrap();
    out.push_str("const IMAGES: &[(&str, &[u8])] = &[\n");
    for path in sorted(&dir.join("img")) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with(".webp") || name.ends_with(".png") {
            writeln!(
                out,
                "    (\"img/{name}\", include_bytes!({:?})),",
                path.display().to_string()
            )
            .unwrap();
        }
    }
    out.push_str("];\n");
    let dest =
        std::path::Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("help_sources.rs");
    std::fs::write(dest, out).expect("writing help_sources.rs");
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
    embed_help();
    // The program icon Explorer, the taskbar and the installer's shortcuts show.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows/flexdrum.rc");
        println!("cargo:rerun-if-changed=../../packaging/icons/flexdrum.ico");
        embed_resource::compile("windows/flexdrum.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("compiling the Windows resources");
    }
}
