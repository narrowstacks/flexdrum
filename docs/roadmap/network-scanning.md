# Network scanning (Proposed)

Status: Proposed | Size: L | Group: Scanning and hardware
Depends on: hardware-bring-up-848, robust-transport; windows-backend for a Windows host

## Goal

Drive a scanner attached to one machine from Flexdrum on another: for example the 848 on a
Windows PC (or an old Mac kept for FireWire) and the app on a newer Mac. Previews, calibration,
batch scans and the live scan display work as if the scanner were local.

## Background

- Flextight scanners connect over SCSI or FireWire (`crates/flextight-transport`, one backend per
  OS). FireWire on current Macs needs ASFireWire and SCSITaskUserClient (project note), so a
  second machine that already talks to the scanner is a practical host.
- The app already talks to the scanner through a message boundary: `crates/flexdrum/src/session.rs`
  runs scanning on a worker and exchanges `Command` (in) and `Event` (out, including `RowBand`
  batches for the live display) over channels. That is the natural place to split the app from
  the machine the scanner is on.
- FlexColor has no network scanning: a search of the decompile (`re/`) finds no socket,
  CFSocket or Open Transport endpoint calls (confirmed by search, 2026-12-05).

## Implementation ideas

Two possible seams; the session level is the recommended one.

1. **Session level (recommended).** A headless host, `flexctl serve` (or a small `flexdrum-host`
   binary), owns the scanner, firmware, calibration cache and holder profiles, and runs the same
   `Session` worker. The app gets a `RemoteSession` with the same `Command`/`Event` API, serialized
   over the network. Raw 14-bit lines stream back in `RowBand`-sized chunks; the 3F is assembled
   on the client, so files land on the client machine.
   - Latency only affects commands, not the scan loop: the host keeps reading lines at the
     scanner's pace and buffers, so a slow network can never stall the drum mid-scan.
   - Bandwidth: a 35 mm frame at 8000 dpi is about 0.54 GB of 16-bit RGB; on 1 Gb Ethernet that
     is about 5 s, well under the scan time. Wi-Fi works but may trail the live display. Optional
     lossless compression (zstd) of line chunks.
2. **SCSI level (debug only).** Forward `ScsiDevice::execute` (CDB, data phase, timeout) over a
   socket as a remote `ScsiDevice`. Generic and small, but every command pays a round trip and a
   dropped connection mid-read leaves the scanner in an unknown state. Useful for tracing and
   bring-up (`scsi-trace-record-replay`), not for daily scanning.

Details for the session-level design:

- Transport: TCP with TLS (rustls), or QUIC; length-prefixed messages with a versioned schema
  (serde + bincode or CBOR). Reject mismatched protocol versions with a clear message.
- Discovery: Bonjour/mDNS (`_flexdrum._tcp`) so hosts show up in the app's device list next to
  local scanners (`device-enumeration`), plus manual host:port entry.
- Pairing and security: first connection shows a short code on the host to type on the client;
  store the host's certificate fingerprint (trust on first use). LAN only by default; no
  unauthenticated control of the scanner.
- One controller at a time: the host locks the scanner to one client session; others see it as
  busy, with who holds it.
- Disconnects: the host finishes or stops the current scan safely (always sends STOP, as
  `scanner.rs` already does), keeps finished lines for a short time, and lets the same client
  reconnect and fetch them; cancel from the client maps to the existing cancel token.
- Firmware and calibration stay on the host (the firmware is proprietary and is imported there,
  `firmware-import-onboarding`); the client only sees model, holder and status.
- Host UI: a tray/menu-bar status or a console log is enough at first; the full app can also act
  as a host ("Share this scanner").

## Old Macs as hosts (2009 to 2010 iMacs)

Requirement (owner, 2026-12-05): the host must not have to be an old machine, but it must run on
one. A 2009 or 2010 iMac on its last supported macOS should work as a scanner host, so an old
iMac with built-in FireWire 800 can sit next to the 848 while the app runs on a current Mac.

- Last supported systems (Apple's compatibility lists): Early 2009 iMac (iMac9,1) ends at OS X
  10.11 El Capitan; Late 2009 (iMac10,1) and Mid 2010 (iMac11,x) end at macOS 10.13 High Sierra.
  All are 64-bit Intel (Core 2 Duo or Core i3/i5/i7), 4 to 16 GB RAM.
- Toolchain: the project toolchain (Rust 1.100.1) builds `x86_64-apple-darwin` binaries for
  macOS 10.12 and later (checked 2026-12-05: `MACOSX_DEPLOYMENT_TARGET=10.13` gives minos 10.13;
  10.11 is refused, rustc's minimum is 10.12). So High Sierra iMacs are covered by the normal
  toolchain; El Capitan (the Early 2009 iMac) would need the host built with an older pinned
  toolchain (Rust 1.73 was the last to target 10.7) or is best-effort only. Decide when building.
- Keep the host small and separate from the GUI: a `flexdrum-host` binary (or `flexctl serve`)
  that depends on `flextight`, `flextight-transport` and the protocol crate only, never GPUI, built
  x86_64 with `MACOSX_DEPLOYMENT_TARGET=10.13`. GPUI and the full app are not targeted at these
  machines.
- Dependencies of the host (TLS, async runtime, mDNS, compression) must run on 10.13: check each
  for minimum-macOS assumptions, prefer the system `dns-sd`/Bonjour API over a newer framework, and
  run the host's tests on a real High Sierra machine or VM before claiming support.
- Transport on these Macs: FireWire 800 is built in, and High Sierra still has Apple's own
  FireWire SCSI stack, so the existing IOKit SCSITask backend (`macos.rs`) should work without
  ASFireWire (inferred; verify on hardware).
- Resource limits: buffer scan lines to disk when RAM is short (a 2.6 GB scan on a 4 GB iMac),
  keep compression optional (Core 2 Duo CPUs), and make the host runnable as a login item or
  launchd agent with no UI.
- Bonus: the same iMac can run FlexColor 4.8 (Intel build), which covers the manual check in
  `flexcolor-3f-compatibility` (opening Flexdrum's strict 3F files in FlexColor itself).

## Open questions and risks

- Windows host depends on the Windows backend (`windows-backend`, in progress) and the scanner
  being reachable there (SCSI card or FireWire on Windows).
- Large batch scans over Wi-Fi: decide whether the host also writes a local copy as a safety net.
- Firewall prompts on macOS and Windows; document the port.
- Keep the simulator usable as a host so this can be built and tested before hardware bring-up.

## How to test

- Unit: message round trips for every `Command`/`Event`; version mismatch rejected.
- Loopback integration: `flexctl serve --sim` plus the app's `RemoteSession` on localhost runs the
  existing batch-scan and live-preview UI scripts unchanged (`tools/ui-test.sh`), with injected
  latency, bandwidth limits and a dropped connection mid-scan.
- Hardware: the 848 on one machine, the app on another, a full roll batch over Ethernet and Wi-Fi.

## Acceptance criteria

- A remote scanner appears in the device list, pairs once, and previews and batch-scans with the
  same results (byte-identical raw data) as a local one.
- Pulling the network mid-scan never wedges the scanner; reconnecting recovers the finished lines
  or reports exactly what was lost.
- Works macOS to macOS, Windows host to macOS client, and macOS host to Windows client.
- A Late 2009 or 2010 iMac on macOS 10.13 runs the host with the 848 on FireWire and serves a
  current Mac; the Early 2009 iMac on 10.11 either works or is documented as unsupported.
