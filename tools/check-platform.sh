#!/bin/sh
# Type-checks the app's per-OS code (crates/flexdrum/src/platform) and imaging's
# (crates/flexdrum-imaging/src/host) for Windows and Linux from any machine, so an OS file that
# drifts from the interface in platform/mod.rs fails here instead of on the other OS. The app
# crate itself cannot be checked for those targets from a Mac (its C and GPUI dependencies need
# the target's toolchain), so this builds the two modules alone, with stubs for the app types
# they name.
#
# Needs the targets: rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
dir=$(mktemp -d "${TMPDIR:-/tmp}/flexdrum-platform-check.XXXXXX")
trap 'rm -rf "$dir"' EXIT

mkdir -p "$dir/gpui_kit/src" "$dir/src"
cat >"$dir/gpui_kit/Cargo.toml" <<'EOF'
[package]
name = "gpui-kit"
version = "0.0.0"
edition = "2024"

[dependencies]
raw-window-handle = "0.6"
EOF
cat >"$dir/gpui_kit/src/lib.rs" <<'EOF'
pub struct Window;
impl raw_window_handle::HasWindowHandle for Window {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::Unavailable)
    }
}
EOF

# Same dependencies as crates/flexdrum/Cargo.toml uses for these files.
cat >"$dir/Cargo.toml" <<'EOF'
[package]
name = "flexdrum-platform-check"
version = "0.0.0"
edition = "2024"

[workspace]

[dependencies]
gpui-kit = { path = "gpui_kit" }
log = "0.4"
async-channel = "2"

[target.'cfg(unix)'.dependencies]
libc = "0.2"

[target.'cfg(target_os = "linux")'.dependencies]
oo7 = { version = "0.6", default-features = false, features = ["async-std", "native_crypto"] }
futures-lite = "2"

[target.'cfg(target_os = "windows")'.dependencies]
raw-window-handle = "0.6"
windows-sys = { version = "0.101", features = [
    "Wdk_System_SystemServices",
    "Win32_Foundation",
    "Win32_Graphics_Gdi",
    "Win32_Security",
    "Win32_Security_Credentials",
    "Win32_Storage_FileSystem",
    "Win32_System_IO",
    "Win32_System_LibraryLoader",
    "Win32_System_Pipes",
    "Win32_System_ProcessStatus",
    "Win32_System_Registry",
    "Win32_System_SystemInformation",
    "Win32_System_Threading",
    "Win32_System_WindowsProgramming",
    "Win32_UI_ColorSystem",
    "Win32_UI_Shell",
    "Win32_UI_WindowsAndMessaging",
] }
EOF
cat >"$dir/src/lib.rs" <<EOF
pub mod notify {
    pub struct Notification {
        pub title: String,
        pub body: String,
        pub job: Option<u64>,
    }
}
#[path = "$root/crates/flexdrum/src/platform/mod.rs"]
pub mod platform;
#[path = "$root/crates/flexdrum-imaging/src/host/mod.rs"]
pub mod host;
EOF
cp "$root/Cargo.lock" "$dir/"

for target in x86_64-pc-windows-msvc x86_64-unknown-linux-gnu; do
    echo "== $target"
    cargo check --quiet --manifest-path "$dir/Cargo.toml" --target "$target"
done
echo "platform code checks for Windows and Linux"
