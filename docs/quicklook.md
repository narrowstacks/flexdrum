# Finder thumbnails and Quick Look (3F)

Flexdrum ships two Quick Look app extensions inside `Flexdrum.app/Contents/PlugIns`, so Finder
shows thumbnails for `.fff` scans (FlexColor's own and Flexdrum's) and the space bar opens a
preview. FlexColor did the same with a shell handler on Windows and a thumbnail it wrote itself
on the Mac (`docs/re/3f-format.md` section 5).

## How it works

- `crates/flexdrum-quicklook` (Rust, static library plus rlib) reads a 3F's embedded previews
  and never decodes the scan. Requests up to 300 px use the thumbnail tag 0xC51A; larger ones use
  the corrected 8-bit preview in IFD1 (about 800 to 1024 px). A 3F with neither (re-saved by
  another program) falls back to a box-decimated IFD0 with a per-channel stretch, refused above
  24 megapixels to stay inside an extension's memory budget. Measured: a 4000 x 3000 scan
  renders a thumbnail in a few milliseconds (unit test `rendering_is_fast` asserts under 250 ms).
- The extensions are thin Swift shells (`crates/flexdrum-quicklook/macos`): `FlexdrumThumbnail`
  (`QLThumbnailProvider`) and `FlexdrumPreview` (`QLPreviewProvider`, data based, replies with a
  PNG). They call the Rust library through a two-function C ABI (`include/flexdrum_quicklook.h`).
- `tools/build-quicklook.sh <app>` builds both for arm64 and x86_64 (Rust static library per
  target, `swiftc` per architecture, `lipo`, checked), writes the bundles into the app and signs
  them with the app sandbox entitlement macOS requires of extensions. `tools/build-universal.sh`
  calls it when it builds `Flexdrum.app`.
- File types: macOS already declares `.fff` as `com.hasselblad.fff-raw-image` (CoreTypes), so
  the extensions claim that type. The app's Info.plist exports `org.flexdrum.3f-scan` for the
  `.3f` spelling, which has no system type; the extensions claim it too.

## Testing

- `cargo test -p flexdrum-quicklook`: thumbnail and preview selection, FlexColor and Flexdrum
  flavors, the fallback, bad input, and the C ABI.
- `tools/test-quicklook.sh [out.png]`: builds the extensions for the host architecture, registers a throwaway
  app with LaunchServices and PlugInKit, asks `QLThumbnailGenerator` (what Finder uses) for the
  thumbnail of a synthetic 3F, as `.fff` and `.3f` (`cargo run -p flexdrum-quicklook --example synthetic_3f`), checks
  it is not blank, and unregisters. Quick Look's per-user thumbnail agent can hold a stale
  extension list after an app was registered, unregistered and registered again; the script
  restarts that agent (it respawns on demand) if the first tries fail. No real scans are used.
- `qlmanage -t` does not reach third-party thumbnail extensions on current macOS (it renders in
  its own process through ImageIO), so use the script above for thumbnails. `qlmanage -p` shows
  the preview extension.

## Signing and distribution

- Locally an ad-hoc signature (`codesign --sign -`, the default) is enough: register the app
  (open it once, or `lsregister -f -R -trusted`, `pluginkit -a <appex>`), then enable it under
  System Settings > Login Items & Extensions > Quick Look if needed.
- On other Macs the app and both extensions must be signed with a Developer ID Application
  certificate (`CODESIGN_IDENTITY="Developer ID Application: ..." tools/build-universal.sh`) with
  the hardened runtime, and the app notarized, or Gatekeeper and PlugInKit will not load the
  extensions. Sign the extensions first (the script does), then the app; the entitlements file is
  `crates/flexdrum-quicklook/macos/extension.entitlements`. The Release workflow signs and
  notarizes them (`tools/release/macos.sh`).
- If FlexColor or another app also ships Quick Look extensions for the Hasselblad `.fff` type,
  macOS picks one; disable the other in System Settings if Finder shows its thumbnails instead.

## Not done

- A document icon (`3fDocIcon.icns` equivalent).
- Orientation and an inverted-negative fallback for 3F files without embedded previews.
