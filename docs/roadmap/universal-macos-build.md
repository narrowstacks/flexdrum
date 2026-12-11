# Universal macOS build, signing and notarisation

Status: done-partly | Size: S | Group: Platform and distribution
Depends on: nothing

## Progress

- 2026-12-10: `tools/release/macos.sh` signs (hardened runtime, Sparkle and the Quick Look
  extensions inside out), notarises and staples the app and a DMG, and embeds Sparkle for updates;
  the Release workflow runs it on a tag. See `docs/releasing.md`.
- 2026-12-11: the two architectures build in parallel on separate runners
  (`tools/release/macos-slice.sh`, #465). A manual dry run of the Release workflow signed the app
  with the Developer ID certificate, and notarisation was accepted and stapled. Left: the first
  tagged release and the CI checks below (smoke run per slice, `spctl --assess`).

## Goal

Every macOS release is universal (arm64 + x86_64), verified with `lipo`, signed, notarised and
installable without Gatekeeper warnings.

## Background

- Owner requirement: always ship arm64 + x86_64 and verify (project note "Universal build
  required").
- `tools/build-universal.sh` builds both targets with `MACOSX_DEPLOYMENT_TARGET` 11.0, merges with
  `lipo`, fails if a slice is missing, and wraps `dist/Flexdrum.app`.
- FlexColor 4.8.13 itself is i386 + PPC (`re/FlexColor.i386`, `re/FlexColor.ppc`), so it cannot
  run on macOS 10.15 and later (32-bit removed) or on Apple silicon at all (inferred from the
  architectures; Rosetta 2 does not run 32-bit code). This is the main reason Flexdrum exists.

## Implementation ideas

- CI job on macOS: run the script, then `lipo -archs` check (already in the script) and a smoke
  run of each slice (`arch -x86_64 dist/flexctl --version` under Rosetta, native for arm64).
- Signing: Developer ID Application certificate, hardened runtime, `codesign --options runtime`;
  entitlements only if needed for device access (none expected for SCSITask user clients; verify).
- Notarisation with `notarytool`, staple the ticket; produce a DMG.
- Document type and UTI for `.fff` (`com.imacon.fff` or our own) in Info.plist so Finder opens 3F
  files with the app.
- Minimum macOS: 11 per the script; confirm the ASFireWire path needs only what macOS 26 provides
  and the old SCSITask path still works on 11 to 15.

## How to test

- CI: universal check and smoke run per slice; `spctl --assess` on the signed app.
- Manual: install on an Intel Mac and an Apple-silicon Mac.

## Acceptance criteria

- Every release artifact is universal, signed, notarised; CI fails if any slice is missing.
