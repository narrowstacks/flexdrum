# Releasing and updates

How a Flexdrum release is built, signed and delivered, and how installed copies update. The
layout follows the user's other apps (deep-field, stenobar): same secret names, same
one-item-appcast-per-release model.

## What a release contains

| OS | Package | Updates |
|---|---|---|
| macOS 11+ (universal) | `Flexdrum-<v>-macos.dmg`: `Flexdrum.app` with `flexctl`, the sharing program (`Contents/Helpers/Flexdrum Host.app`), Quick Look extensions and Sparkle inside | Sparkle 2, from `appcast.xml` |
| Windows 10 1809+ (x64, arm64) | `Flexdrum-<v>-windows-<arch>-setup.exe` (Inno Setup 7, per-user by default) | WinSparkle, from `appcast-windows.xml` |
| Linux x86_64, aarch64 | `Flexdrum-<v>-linux-<arch>.AppImage` and `flexdrum_<v>_<arch>.deb` | the app checks `appcast-linux.xml` and links to the release; it installs nothing |
| macOS 10.13+, Windows, Linux | `flexctl-<v>-<platform>.zip`: `flexctl` alone, for machines without the app (platform `macos`, `windows-x64`, `windows-arm64`, `linux-x86_64`, `linux-aarch64`) | `flexctl self-update`, from `flexctl.json` |
| For developers | `symbols-<v>-<platform>.zip`: the function names of the programs, to read crash reports (below) | none |

Every release also carries `SHA256SUMS`, and the install scripts `install.sh` and `install.ps1`
(from `packaging/install/`) that the one-line commands in `docs/cli.md` run. The `.deb` installs the udev rule
(`packaging/linux/60-flexdrum.rules`) that lets the logged-in user reach the scanner; and what
finds a SCSI scanner that was turned on late. For the other installs,
`packaging/linux/scanner-access.sh` installs the same files.

## How updates work

- Each OS has its own appcast, as Sparkle recommends ("We recommend using separate appcast feeds for
  macOS and Windows versions of your app", Sparkle's publishing guide; a mixed feed has only partial
  support). Each is a one-item feed for that release, attached to the release.
- The apps read `https://github.com/narrowstacks/flexdrum/releases/latest/download/<appcast>`.
  `latest` redirects to the newest published, non-prerelease release, so the address never changes
  and drafts and prereleases are invisible to installed copies. This needs the repository to be
  public.
- One Ed25519 key pair signs every OS's downloads. The public half is `FLEXDRUM_UPDATE_KEY` in
  `packaging/update.env`; the private half is only in the `SPARKLE_ED_PRIVATE_KEY` secret and the
  release manager's keychain.
- The feed base and public key are compiled in by the release scripts (`option_env!` in
  `crates/flexdrum-update`, shared by the app and `flexctl`) and, on macOS, also written to `Info.plist` (`SUFeedURL`,
  `SUPublicEDKey`), where Sparkle reads them. A plain `cargo build` has neither, so development
  builds never offer to replace themselves.
- Sparkle and WinSparkle are loaded at run time (`platform/macos.rs`, `platform/windows.rs`) from
  the installed app, so the binary does not link them.
- macOS compares the bundle version, which releases set to the commit count
  (`git rev-list --count HEAD`), with the appcast's `sparkle:version`. Windows and Linux compare the
  version itself.
- About Flexdrum has Check for Updates and "Check for updates automatically" (the
  `check_updates` setting, on by default, passed to Sparkle and WinSparkle at launch, so neither
  asks for permission). Flexdrum > Check for Updates is the same on macOS.
- WinSparkle runs the installer with `/SILENT /SP- /SUPPRESSMSGBOXES /NORESTART
  /CLOSEAPPLICATIONS` (progress only) after asking the app to quit through its usual quit guard.
- Sparkle's Install and Relaunch goes through the same guard: the updater delegate in
  `platform/macos.rs` postpones the relaunch and asks the app to quit. When the guard lets it
  quit, the app hands Sparkle its install block, and Sparkle quits, installs and relaunches. If the
  person keeps the app open, the update waits for their next quit.
- While there is an update, the status bar has a green Update available badge. On macOS and Windows
  the updater's callbacks set it (`platform::UpdaterEvent`), Skip This Version removes it, and a
  click opens the updater's window, also for a Homebrew install (the cask has `auto_updates`). On
  Linux our own check sets it, and a click opens a sheet with the steps for how this copy was
  installed (`updates::steps`): Homebrew, the `.deb` or the AppImage, else the release page. The
  steps build the `.deb`'s address from the AppImage's, so both must stay in the same release with
  the names from `tools/release/linux.sh`.

## Reading a crash report

The programs ship without function names, to be smaller. The names, files and lines are in
`symbols-<v>-<platform>.zip`, which the release scripts take from the same build. They stop when the
two do not match, because names from a different build can be wrong. Download the zip of the exact version, then:

- **macOS.** The zip has a `.dSYM` per architecture and program. In a `.ips` report, take the load
  address of the `flexdrum` image and the addresses of its frames:
  `atos -arch arm64 -o aarch64-apple-darwin/flexdrum.dSYM -l <load address> <address ...>`
  (for Intel, `-arch x86_64` and `x86_64-apple-darwin`). `dwarfdump --uuid` shows the UUID, which must
  be the one in the report.
- **Windows.** Put `flexdrum.pdb` in a folder and add it to the symbol path of WinDbg or Visual
  Studio (`.sympath+ <folder>`), then open the crash dump.
- **Linux.** `addr2line -Cfipe flexdrum.debug <offset ...>`, with the offsets that `coredumpctl info` or
  the backtrace gives for `flexdrum`. For gdb, put the `.debug` file next to the program.

## Changelog

`CHANGELOG.md` has a `## [version]` section per release, as in deep-field.
`tools/release/notes.sh <version>` prints a section; the GitHub release shows it as Markdown and
the update windows (Sparkle, WinSparkle) as HTML through `tools/release/notes_html.py`
(headings, lists, links, code and bold; issue numbers such as #552 link to the issue). Both
windows open a clicked link in the default browser. `tools/release/notes_html.py --test` checks
the converter. Until there is a second release the file says
only "Initial release." and its known limits for 0.1.0; from then on, user-facing notes go under `## [Unreleased]` as
changes land, and that heading is renamed to the version when it ships.

## One-time setup

1. **Update key.** On the release Mac:
   ```sh
   sparkle=$(tools/release/fetch-sparkle.sh)
   "$sparkle/bin/generate_keys" --account flexdrum            # prints the public key
   "$sparkle/bin/generate_keys" --account flexdrum -x key.txt # export the private key once
   ```
   Put the public key in `packaging/update.env` (`FLEXDRUM_UPDATE_KEY=`) and commit it. Save
   `key.txt` as the `SPARKLE_ED_PRIVATE_KEY` secret and in the password manager, then delete it.
   Losing the private key means installed copies can never update again; do not rotate it casually.
2. **Apple.** Developer ID Application certificate exported as .p12 → `APPLE_DEVELOPER_ID_P12_B64`
   (base64) and `APPLE_DEVELOPER_ID_P12_PASSWORD`. An App Store Connect API key (Developer role) →
   `APPLE_NOTARY_API_KEY_B64` (the .p8, base64), `APPLE_NOTARY_API_KEY_ID`,
   `APPLE_NOTARY_API_ISSUER_ID`. Locally, `xcrun notarytool store-credentials flexdrum` and
   `NOTARY_PROFILE=flexdrum` instead.
3. **Windows.** Either a code-signing certificate → `WINDOWS_SIGN_PFX_B64`,
   `WINDOWS_SIGN_PFX_PASSWORD`, or Azure Artifact Signing → `AZURE_SIGNING_ENDPOINT`,
   `AZURE_SIGNING_ACCOUNT`, `AZURE_SIGNING_PROFILE`, `AZURE_TENANT_ID`, `AZURE_CLIENT_ID`,
   `AZURE_CLIENT_SECRET`. `tools/release/sign.ps1` signs both programs, and Inno Setup calls it to
   sign the setup and its uninstaller. `windows.ps1` also signs
   `install.ps1`, which the release publishes in place of the unsigned copy. Unsigned installers work but SmartScreen warns.
4. **Make the repository public** before the first release that should update, or the apps get 404
   from `releases/latest`.

Every part is optional: without a secret its step is skipped and the package is unsigned (macOS:
ad-hoc, not notarised; no appcast without the update key).

## Cutting a release

1. Bump `version` in the root `Cargo.toml` (`[workspace.package]`) and add its section to
   `CHANGELOG.md` (`## [0.2.0] - <date>`; the release refuses a version without one), commit, merge.
2. Tag `v<version>` on main and push the tag. The Release workflow builds macOS, Windows (x64,
   arm64) and Linux (x86_64, aarch64), signs, notarises, writes the three appcasts and opens a
   **draft** release whose notes are the version's `CHANGELOG.md` section. A `-beta.N` suffix makes it a prerelease.
3. Check the draft (download a package per OS, look at the appcasts), then publish it. Publishing
   is what moves `releases/latest` and so what installed copies see.
4. Publishing also starts the Website and Homebrew workflows. Website pushes
   `chore: ship Flexdrum <v> [deploy]` to narrowstacks/flexdrum-website's main, with this tag's
   `CHANGELOG.md` copied to its `src/data/CHANGELOG.md` and this tag's user docs (`docs/help/`
   and `docs/cli.md`) copied to its `src/content/help/`, so Vercel rebuilds the site with the new
   downloads and docs (see below).

A Windows or Linux build failure does not stop the release: the draft is made without that OS's
files and its appcast, and those users hear of the next release instead. Running the workflow by
hand is a dry run that keeps everything as workflow artifacts.

## Publishing the libraries

The MIT crates are meant for other programs: `flexdrum-pool`, `fff-format`, `flextight-transport`,
`flextight` and `flextight-remote` on crates.io, and the `flextight` Python package
(`crates/flextight-py`) on PyPI. The other crates are part of the app and say `publish = false`.
Both are published by hand-run workflows, never on a tag.

- **Versions.** Each library has its own `version` and follows semver for its API, apart from the
  app. Bump a library only when it changes, and bump its `version = "..."` in
  `[workspace.dependencies]` with it. The libraries never stamp files with their own version:
  the app passes "Flexdrum <app version>" in (`flexdrum_imaging::document::SOFTWARE`), and
  another program passes its own name.
- **Order.** A crate can only be published after the crates it uses: `flexdrum-pool`,
  `fff-format`, `flextight-transport`, `flextight`, `flextight-remote`.
  `cargo publish --workspace --dry-run` checks them all in that order.
- **crates.io.** Actions > Publish crates > Run workflow (`publish-crates.yml`). Unticked, it
  is a dry run. List crates to publish only those (each version can be published once). It
  uses crates.io trusted publishing (`rust-lang/crates-io-auth-action`), with no stored token:
  each crate trusts this repository's `publish-crates.yml`. A new crate is the exception:
  crates.io takes its first version only with an API token, so publish that one by hand
  (`cargo publish -p <crate>`), then add the trusted publisher on its crates.io settings page.
- **PyPI.** Actions > Python wheels > Run workflow with "publish" ticked. It builds every wheel and
  the sdist, tests them, then uploads in the `pypi` environment through PyPI trusted publishing
  (project `flextight`, workflow `python-wheels.yml`, environment `pypi`). A pre-release is a
  Cargo version like `0.1.0-alpha.1`, which becomes `0.1.0a1` on PyPI.

## Website

`.github/workflows/website.yml` runs when a full release is published (prereleases are skipped,
as the site shows only full releases). The website reads the releases from the GitHub API at build
time, and Vercel builds it only for a main commit whose subject has `[deploy]`. So the workflow
makes one commit there through the API: `chore: ship Flexdrum <v> [deploy]`, which also refreshes
the site's fallback changelog and replaces its `/docs` content with this tag's help topics. It needs `WEBSITE_DEPLOY_TOKEN`, a fine-grained token with Contents
read and write on narrowstacks/flexdrum-website only; without it the job only leaves a notice. If
it fails (for example because the site's main moved during the run), run it by hand (Actions >
Website, with the tag), or push an empty `chore: ship [deploy]` commit to the site.

## Building locally

The `just` recipes in the `release` group run these scripts (`just release-macos`,
`just release-linux`, `just release-windows x64`, `just notes 0.2.0`, `just homebrew ...`):

```sh
tools/release/macos.sh                       # dist/Flexdrum-<v>-macos.dmg
tools/release/linux.sh                       # on Linux: AppImage and .deb for this architecture
pwsh tools\release\windows.ps1 -Arch x64     # on Windows: the installer
SPARKLE_ED_PRIVATE_KEY=... tools/release/appcast.py macos --version <v> --build <n> dist/Flexdrum-<v>-macos.dmg
```

`macos.sh` signs with `CODESIGN_IDENTITY` and notarises with `NOTARY_PROFILE` (or
`NOTARY_KEY_PATH`, `NOTARY_KEY_ID`, `NOTARY_ISSUER_ID`) when set. A test build with a throwaway
key: `FLEXDRUM_UPDATE_KEY=<base64 public key> tools/release/macos.sh` (the environment wins over
`update.env`).

The scripts build with the `dist` profile, which is smaller and slower to link than `release`
(`docs/perf/binary-size.md`).

The Release workflow builds the two Mac architectures at once on separate runners
(`tools/release/macos-slice.sh <target>`, which writes `dist/slices/<target>/`) and runs
`macos.sh` with `UNIVERSAL_SLICES=dist/slices`, so it merges those instead of building.

Pinned third-party downloads (Sparkle, WinSparkle, appimagetool) are in `tools/release/pins.env`
with their SHA-256 and cached in `target/release-deps`. After a version change there, copy the
license file of the new version to `packaging/licenses/` and run `just licenses`, which writes
`THIRD-PARTY-LICENSES.txt` (in every package, About and `flexctl licenses`). CI fails when a new
crate is not in that file.

## The sharing program

`flexdrum-host` runs Share this scanner while the app is closed, so it can run during an update. On
Windows, which cannot replace a running program, the installer ends it (`--stop-for-update`, which
refuses during a scan and then stops the setup) and starts it again after (`--after-update`). On
macOS and Linux the files are replaced under it, and the new app restarts an older one when nobody
uses the scanner. The uninstaller on Windows also removes its entry at login.
`just test-host` tries the startup entries for real; CI runs it on macOS and Windows.

## flexctl on its own

Each build script also zips `flexctl` alone: the Mac's is the signed, universal copy from the app
(x86_64 part for 10.13), notarised as a zip. In the publish job `tools/release/flexctl.py` adds
`flexctl.sig` to each zip (the binary's Ed25519 signature, same key and `sign_update` as the
appcasts) and writes `flexctl.json`, one line per platform with the zip's name, size and SHA-256.

- `install.sh` / `install.ps1` read `flexctl.json`, download this machine's zip, check its
  SHA-256, run the binary once and install it (see `docs/cli.md`, "Installing and updating").
- `flexctl self-update` (`crates/flexctl/src/self_update.rs`) checks the zip's signature against
  the compiled-in key, which is what makes `--from` (a zip from a USB stick or a mirror) safe, then
  runs the new binary and swaps it in. It refuses copies the app, Homebrew, the `.deb` or the
  Windows installer own.

## Homebrew

The tap is `narrowstacks/homebrew-flexdrum` (create it, public, with an empty `Casks/`). Its casks
come from the templates in `packaging/homebrew/`. Both run on macOS and on Linux (Homebrew 6.0
and later install casks and AppImages there), with the file for that system:

- `flexdrum`: on macOS the DMG (`auto_updates`, since Sparkle updates the app, and it links
  `flexctl`); on Linux the AppImage for the machine's architecture, moved to `~/Applications` with
  its desktop entry. The Linux app has no updater, so `brew upgrade` updates it there. An AppImage
  cannot link `flexctl`, so on Linux the cask depends on the `flexctl` cask instead.
- `flexctl`: the macOS zip, or the Linux zip for the machine's architecture, alone.

On macOS the two conflict with each other, as both provide `flexctl`. Homebrew on Linux does not
give access to the scanner (that needs root); on Linux both casks print the command that runs
`packaging/linux/scanner-access.sh` from the release's tag.

`.github/workflows/homebrew.yml` runs when a release is published (not on the tag, since releases
start as drafts), skips prereleases, fills in the version and the hashes (the macOS file and both
Linux architectures) from `SHA256SUMS` with `tools/release/homebrew.sh`, and pushes to the tap. It needs `HOMEBREW_TAP_TOKEN`, a fine-grained
token with Contents read and write on the tap only; without it the job only leaves a notice. Run it
by hand (Actions > Homebrew, with a tag) to redo one. CI's Homebrew casks job
(`tools/release/check-homebrew.sh`) fills in the templates with made-up hashes and runs `brew style`
and `brew info` on them, for every OS and architecture, whenever they change. The official `homebrew/cask` needs notability
(75 stars, or 225 when the owner submits), so it comes later.

## Icon

`packaging/icons/flexdrum.svg` is a temporary icon: Lucide's `scan-line` (ISC license, the icon set
the app already uses) on an amber tile. `tools/make-icons.sh` renders the committed `.icns`, `.ico`
and `.png`; the Windows program icon is embedded by `crates/flexdrum/build.rs`.

On macOS 26 and later the icon comes from `packaging/icons/flexdrum.icon` (an Icon Composer
document), compiled to the committed `Assets.car`: a dark mark on amber in light mode, an amber
mark on black in dark mode, and a white mark the system tints in tinted and clear modes. Edit it in
Icon Composer (in Xcode) or by hand, then run `just icons` (`tools/make-icons.sh`) on a Mac with Xcode 26 or
later; it also writes `packaging/icons/checksums.sha256`, which CI (`tools/check-icons.sh`) compares
with the sources and outputs, so an edit without a new run fails. Preview each look with Icon Composer's `ictool`
(`Icon Composer.app/Contents/Executables/ictool flexdrum.icon --export-image --rendition Dark ...`).

## Not done yet

- No tagged release yet. A manual run of the Release workflow (a dry run) has built every
  package: macOS signed, notarised and stapled; Windows x64 and arm64 signed through Azure
  Artifact Signing; Linux x86_64 and aarch64 AppImage and `.deb`. Publishing, the appcasts as
  installed copies read them, and the Homebrew job have not run for real.
- `flexctl self-update` was tested on macOS only (a throwaway key, `--from` with good, tampered
  and unsigned zips). The install scripts ran against a dry run's files on a local server
  (`FLEXCTL_RELEASE_URL`): `install.ps1` on Windows x64, `install.sh` on macOS, Ubuntu and Fedora.
  Neither has run against a published release. The hand smoke test of every package is #481.
- No beta channel: stenobar's `sparkle:channel` approach would add one.
- The AppImage relies on the host's Vulkan, Wayland/X11 and fontconfig libraries, and on at least
  one installed font: with none, the app panics at start (seen in a bare Arch container).
