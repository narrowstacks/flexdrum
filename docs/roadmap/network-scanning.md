# Network scanning

Status: done-partly (simulator-verified on localhost; buffering the live queue on disk and
hardware runs are follow-ups) | Size: L | Group: Scanning and hardware
Depends on: hardware-bring-up-848, robust-transport; windows-backend for a Windows host

Implemented (2026-12-07, #206): the session-level seam. `flexctl serve` runs the existing scanner
`Session` next to the scanner; the app's `Session` sends the same `Command`s to it and gets the
same `Event`s back (`Source::Remote`). Code: `crates/flexdrum-session` (GPL: the session worker,
moved there from the app so the host can run it without GPUI, and `src/remote/` with `host.rs`
and `held.rs`, its rows past a memory bound in files through `src/spill.rs`, which the app's held
partial scans share since #351) and `crates/flextight-remote` (MIT since #330: the session's messages, `wire.rs`
protocol, `client.rs`, `discovery.rs`, `pairing.rs` and `RemoteSession`, a blocking scan API that
the `flextight` Python package wraps; `flexdrum-session` re-exports it at the old paths). #288 (protocol 2): the host finishes a scan the network cut short and
keeps it for the app to collect when it reconnects. #286: hosts are found on the LAN (mDNS,
`discovery.rs`) and an app pairs by a short code the host shows (SPAKE2, `pairing.rs`).

## Design

### Pieces

- **Host**: `flexctl serve [--sim] [--lan] [--pair] [--port N] [--secret-file F] [--new-secret]
  [--name N] [--no-remote-update] [--no-remote-firmware]` (`remote::host::Host`). It owns one `Session` for its lifetime and serves one client
  at a time. With `--sim` it serves the simulator, otherwise the first Flextight
  `flextight::discover` finds when the client connects (firmware and calibration stay on the
  host; the app can send the host its firmware, see [Firmware](#firmware)). It uses only std networking, `flextight` and the session crate, no GPUI and no
  OS-specific code, so it builds for Windows and for old Intel Macs.
- **Sharing (#952)**: `remote::serve::Serving` runs the `Host` for `flexctl serve`, for the entry of
  `flexctl service install` and for `flexdrum-host`, the menu bar or tray program that the app's
  Share this scanner starts. One of them runs per computer and user: it writes where to reach it to
  `host-control.json`, and the others ask it over loopback (`remote::control`). `remote::startup`
  has the entry at login of each OS.
- **Client**: `Session::send(Command::Connect(Source::Remote(RemoteHost { address, secret, wake })))`.
  From then on the session's commands, `cancel`, `skip` and `reorder` go to the host until the
  user disconnects or connects a local scanner. Connecting a host first disconnects a local
  scanner that is connected or being waited for. The app keeps its one event loop: the host's
  events join the session's own queue.
- **App**: the app looks for hosts on the network from the start. While no scanner is
  connected, each host found has a button in the toolbar's device list: "Connect HOST" when its
  address and a secret are in the settings, else "Pair With HOST", which opens the pairing sheet
  (host, pairing state, code field; Pair connects at once). A host of another protocol version is
  listed but unavailable, with which end to update in its tooltip. The host in the settings gets a
  "Connect HOST" button of its own when it is not found on the network. Settings > Scanning starts
  with Network scanner: the hosts found (click one to use it), the host (name or address, `:port`
  optional), the secret (masked field) and a pairing code field with Pair, which fills in the
  secret. The status line says "Connected to ... on HOST".

### Protocol (major version 6)

One TCP connection per client session, default port 48848.

1. **Hello** (plain): each side sends 8 bytes, `FXDR`, the protocol's major version (u16
   big-endian) and a status. The client's status is 0 to connect, 2 to pair by code or 5 for
   Update Host (see Compatibility). A host that speaks another major version answers with status
   1, then one frame with its `HostInfo` (flexctl version and install kind, JSON), and closes.
   The app then says which end is older and how to update it. A host not in
   pairing mode answers a pairing hello with 3, one busy with another pairing with 4. Anything
   else on the port fails at the magic bytes.
2. **Handshake**: Noise `NNpsk0_25519_ChaChaPoly_SHA256` (the `snow` crate), with both hellos as the
   prologue and SHA-256 of the shared secret as the pre-shared key. Frames are a 2-byte length and
   the bytes. The host answers the client's first message with a status byte (0 accept, 1 refuse)
   and its handshake reply. Both ends then hold an encrypted, authenticated channel with fresh
   ephemeral keys (forward secrecy).
3. **Messages**: each message is a JSON header plus an optional raw payload, sent as encrypted
   frames of at most 65535 bytes. The plaintext starts with the message's total length and its
   header length (u32 each). Client to host (`ToHost`): Identify (first, the client's random
   id, one per app session), Connect (the host picks its scanner), Reconnect, Disconnect,
   Preview, Scan (the jobs), SetCalPolicy, ReadUsage, Cancel, Skip, Reorder, Received (a job's
   result arrived whole), Ping. Host to client (`ToClient`): Welcome (with the host's name and
   the jobs it kept for this client), Finishing (before Welcome, while the host finishes this
   client's scan), Busy, Event (every `Event` but `Rows`, without pixels; Preview, Scanned and
   Partial carry the image's size), Rows (a header and the rows as little-endian u16), Ping.
   Version 2 added Identify, Received, Finishing and Welcome's job list; a version 1 app and a
   version 2 host refuse each other at the hello with both numbers. Version 3 (#334) sends
   failures typed: `JobFailed` carries a `JobFailure` and `Error` a `Step` and a `StepError`,
   their scanner errors as `WireError` (a copy of the driver's error), so nothing parses error
   text back. A version 3 end and a version 2 end refuse each other the same way.
   Version 6 adds the features and versions after the handshake (below).
4. **Images**: rows travel only once. Live bands go out as `Rows { live: true }` in pieces of at
   most 4 MiB; when a preview or scan finishes, the host sends whatever rows were not sent live
   (`live: false`) and then the event with the image's width and height. The client assembles
   the image from the rows it received and checks every row arrived in order. A missing row
   fails the job ("the image did not arrive whole from the scanner host") instead of saving a
   wrong file. 3F files are assembled and written on the client; the host never writes scan
   files.

### Compatibility

The user updates the app or the host only when they truly no longer fit (`flextight-remote`'s
`compat` module):

- The major version goes up only for a change an older end cannot work with: the hello, the
  handshake, or a message changed or removed.
- An addition (a new command, event or field) leaves it alone. A new command or event gets a
  name in `compat::FEATURES`; the client's `Identify` and the host's `Welcome` carry each end's
  version and feature list, and an end sends the new message only to a peer that lists it
  (`ToHost::feature`). A command the host lacks fails at once with `StepError::Incompatible`.
  New fields are `#[serde(default)]`; serde skips fields it does not know.
- On a major mismatch the app shows the Update Needed sheet. Host older: the command for the
  host's install kind (`flexctl self-update`, `brew upgrade --cask flexctl`), the app's Check for
  Updates on the host, or the releases page. App older: Check for Updates (Sparkle,
  WinSparkle, or the Linux check).
- **Update Host** (hello status 5): a host takes this hello from any major version from 6 on,
  so its steps never change. The host answers 5 and runs a Noise handshake with the secret
  (prologue `flexdrum-update` and both hellos as sent), or 6 and a JSON `Refused` (why: off,
  managed or busy, and its `HostInfo`). After the handshake it runs `flexctl self-update`
  (signed releases only), sends `Working` every 2 s and then `Done`, and starts again on the
  new binary with the same arguments (`exec` on macOS and Linux). Only a standalone flexctl,
  only with no client connected, and never with `serve --no-remote-update`.

### Firmware

The host keeps its own scanner firmware (the Firmware folder of its config folder, as `flexctl
firmware import` stores it). The client needs none to scan through a host. The `firmware`
feature (no major version change) lets an app set up a host that has none:

- The host's `Welcome` carries `firmware`: its stored set's manifest (or none), why the set is
  damaged, and whether it takes a set from apps. The field is left out when the host keeps no
  firmware (tests), and an older client skips it. The app shows the host's set in the firmware
  sheet and in Settings > Scanning, and opens the sheet when the host's real scanner connects
  and the host has no set.
- `SendFirmware { source, files: [{ role, len }] }` carries the three files as the payload, one
  after the other. It goes only to a host that lists the feature, only over a connection that
  proved the secret. The host checks the files as an import does (`import::receive`: the same
  structural checks and known hashes), stores them atomically, and answers `ToClient::Firmware`
  with its new state or why it refused: `serve --no-remote-firmware`, a scan running, a broken
  or missing file, or a verified set that a set of unknown files would replace.
- A real scanner on a host scans when the host has a set, or when the host says nothing (an
  older host). The app's own set does not matter then.

`Frame` names travel as text; the host keeps a standard frame's own name and interns a custom
holder's (`frames::intern_name`, each distinct name once).

### Security

- The host listens on 127.0.0.1 unless started with `--lan` (then every interface). Nothing is
  reachable from another machine without that explicit choice.
- Every connection must prove the shared secret in the handshake before the host reads a single
  command; a wrong secret is refused after a 0.5 s pause. The secret is 25 random characters
  (125 bits) the host creates on first run and keeps in `host-secret` in the config folder
  (owner-only on Unix); `flexctl serve` prints it. Typed secrets ignore case, spaces and dashes
  and need at least 16 letters and digits. A random secret of this size makes the offline guess a
  passive listener could try against a recorded handshake hopeless.
- **Pairing by code** (#286): `flexctl serve --pair` shows an 8-digit code (uniformly random) and
  is in pairing mode for 5 minutes, until one app pairs, or after 3 wrong codes, whichever comes
  first; one attempt runs at a time. After the pairing hello the app sends its SPAKE2 message
  (Ed25519, RustCrypto `spake2`, identities "flexdrum app" and "flexdrum scanner host"), the
  host answers with its own, and both run the same Noise NNpsk0 handshake as a connection with
  SHA-256 of the SPAKE2 key as the pre-shared key and the hellos and both SPAKE2 messages as the
  prologue. A wrong code fails that handshake (refused after 0.5 s); a right one gets the host's
  name and its long-term secret over the encrypted link. The app keeps the secret in the
  credential store (#287) and connects with it as before; the host's secret stays in its
  `host-secret` file. SPAKE2 messages reveal nothing about the code, so a recorded pairing
  allows no offline guessing; each online guess costs one of the 3 tries. An attempt counts
  from the moment the host sends its SPAKE2 message, so leaving before the key check does not
  avoid the limit.
- The client never sends a file path: the host has no command that writes or reads a file the
  client names. Scans come back as pixels.
- Every size is bounded before allocation: handshake frames 1 KiB, frames 65535 bytes, messages 8
  MiB (row data is sent in pieces of 4 MiB), the JSON parser's own nesting limit. A message over
  the limit ends the connection.
- Only well-known crates do cryptography: `snow` (Noise), which uses RustCrypto's
  `chacha20poly1305`, `sha2` and `curve25519-dalek`; `getrandom` for the secret; RustCrypto's
  `spake2` for pairing (#286). Messages use `serde_json`, already in the tree; discovery uses
  `mdns-sd` (no cryptography).
- `RemoteHost` and the app's network settings print their address only, never the secret.
  The app keeps the secret in the OS credential store (macOS Keychain, Windows Credential Manager, the Secret Service on Linux; without one running it lasts for the session), never in settings.json; an older plain-text secret is moved there on first start (#287).

### Latency, bandwidth and buffering

- The scan loop never waits for the network. The host's session puts events on an unbounded
  queue; a separate writer thread drains it to the socket. A slow or stalled client only makes
  the queue (memory) grow; the drum keeps its pace and the driver sends STOP as usual.
- Commands pay one round trip; there are few of them. Cancel goes straight to the host session's
  cancel flag.
- Both ends send a Ping after 2 s with nothing else to send. An end that hears nothing at all,
  not even part of a message, for 10 s counts the connection as lost. A write that cannot hand
  data to the network for 30 s ends the connection.
- Bandwidth: rows are raw 16-bit RGB (an 8000 dpi 35 mm frame is about 0.54 GB, about 5 s on
  gigabit Ethernet). No compression yet.

### Failure behaviour

- **Connection lost (client side)**: the client ends the work it sent the way a lost local
  scanner does (#222, #267): the running job fails with "the connection to the scanner host was
  lost: ...", then `Disconnected { reason: "Lost the connection to the scanner host HOST: ...",
  watching: false }`, then the queued jobs fail with `JobFailure::NotScanned`, then Idle. The app shows
  Reconnect; commands without a connection answer "No scanner connected. <why>". Reconnect dials
  again and connects the host's scanner; its `Connected` comes marked as a reconnect.
- **Client gone (host side)** (#288): the host finishes the batch job that is scanning and drops
  the queued ones (the client already failed them with `JobFailure::NotScanned`); a preview is canceled.
  It keeps, for that client id, the finished scan (or the partial scan and failure, when the
  scanner was lost meanwhile) and every job result the client had not confirmed with Received
  (a result sent just as the link died). Then it disconnects the scanner and waits for the next
  client. Kept scans past 256 MiB in memory wait in files (`flexdrum-held-*.rows` in the cache
  folder's `Spill` subfolder, shared with the app's partial scans through one `Spill`), so a
  host short of RAM keeps a whole 848 scan. They are dropped when the client confirms them,
  after 12 hours, or when more than 4 clients have scans kept (the oldest go); `flexctl serve
  --hold-memory`, `--hold-hours` and `--hold-clients` change the three limits (#307). A host that ends
  deletes its files, and one that starts (like the app) deletes files older than 24 hours left
  by a process that was killed.
- **Host gone for good** (#307): a host with the `job-scanning` feature sends `JobScanning`
  (the job's name and `ScanInfo`) when a batch job's image read begins, only to a client that
  lists the feature. When the link drops mid-scan, the client turns the rows it received into
  an `Event::Partial` before the job fails with `HostLost`, so the app offers "Save partial scan"
  even if the host never comes back. If it does, the whole scan replaces the kept rows.
- **Reconnecting** (#288): the same app session (same client id) gets the kept scans right after
  Welcome: all rows, then the event, as for a live scan. They arrive as the job's ordinary
  `Scanned` (or `Partial` and `JobFailed`) after its earlier failure; the app saves them as usual
  (`finish_scan`), keeps a job's plan (turn, skew, catalog) after a network failure for this, and
  says "Scan N finished on the scanner host while the network was down". A result that arrives
  twice is ignored. Reconnecting while the host still scans waits, showing the host's progress
  (`Finishing`), then collects. When the host is gone, Reconnect fails as before and the job stays
  failed.
- **One client at a time**: a second client from another machine gets Busy with the address of the
  one using the scanner. A new connection from the same machine or the same client id as the
  current client replaces it (the app reconnecting before the host noticed the old connection
  drop).
- **Scanner trouble on the host** (lost scanner, power cycle, holder changed) arrives as the same
  events as locally, so the app's existing handling applies. A scanner lost mid-scan on the host
  sends its partial scan (#148): the rows not yet sent go first, then `Partial` with the image's
  size, and the app offers "Save partial scan" as for a local scanner.
- **Discovery failure**: "Could not connect to HOST: <why>" (connection refused, timeout after 5 s,
  wrong secret, busy, other protocol version).

### Discovery

A host started with `--lan` advertises `_flexdrum._tcp` over mDNS/DNS-SD (`mdns-sd`, pure Rust on
std sockets; no Bonjour SDK, so the same code runs on macOS, Windows and old Intel Macs) with
TXT `v` (major protocol version), `name`, `pair` (1 while in pairing mode; flexctl re-announces 0
when pairing ends), and once the host found its scanner `model` (the model's key, such as `848`) and
`sim` (1 for the simulator). Without `--lan` it does not advertise. The app browses while running once
Settings has been opened and lists each host with its address (a routable IPv4 address first,
then IPv6, never link-local), marked "pairing", "update flexctl on the host" or "update Flexdrum". Manual entry stays.
UI-test builds never browse; the harness injects hosts (`net-found`). Firewalls: mDNS is UDP 5353
multicast; Windows Defender Firewall asks to allow flexctl on first `--lan` start (it already
had to for the TCP port), and macOS asks for Local Network access for the app the first time it
browses (the bundle's Info.plist explains why: `NSLocalNetworkUsageDescription`,
`NSBonjourServices`).

### Crates and licenses

The client side is MIT so programs outside Flexdrum (the `flextight` Python package, and through
it NegPy) can scan through a host: `crates/flextight-remote` depends only on the MIT crates
`flextight` and `fff-format` (whose `Image` the scan events carry). The host and the session
worker it runs stay GPL in `crates/flexdrum-session`.

`RemoteSession` (`flextight_remote`) gives a host's scanner the calls of a local
`flextight::api::Session`: `capabilities` (the reported model's), `detect_holder` and
`scan(&ScanSpec, &mut dyn Observer) -> LinearScan`. A scan is built by `ScanSpec::request`, the
same path a local session takes, sent as a one-job batch, and returned through
`LinearScan::from_driver`. The protocol has no holder-only call, so `detect_holder` asks for a
preview with detection and cancels it once the holder is known. The host sends failures as
text; `RemoteSession` reads the driver's messages back into `flextight::Error`, so retryable,
canceled and lost classify as on a local session, and a refused, busy or unreachable host gets
its own kind. Firmware stays the host's job (the app can send it its set: [Firmware](#firmware)). The Python package's `Session.connect(address,
secret)`, `pair(address, code)` and `list_hosts(timeout)` wrap this.

### Tests

- `crates/flextight-remote`: the protocol's bytes pinned (each message's JSON, the message layout,
  the hellos, the Noise prologue, the keys from a secret and from a pairing), so a change that
  would break an older host or app fails a test; host-error messages classified as the driver's
  errors.
- `crates/flexdrum-session/src/remote/tests.rs` and `crates/flextight-remote/src/tests.rs`, the
  simulator on both ends over localhost: every message round trip; the size limit both ways; another protocol version refused on both
  ends; a wrong secret refused (and a non-Flexdrum client); preview and a two-job batch whose
  images are byte-identical to a local simulator's, with live rows in order; a connection cut by
  the client and by the host mid-scan (running job, Disconnected, queued jobs, Idle; the
  host finishing job 1 alone, Reconnect collecting it byte-identical to an uninterrupted scan from
  a spill file that is then deleted, and a fresh scan); reconnecting while the host still scans
  (progress, then the scan); kept scans expiring with their files; a host deleting its files when
  it ends and stale ones when it starts; the scanner lost on the host after the network dropped
  (the partial scan, the first rows of an uninterrupted scan, offered on reconnect); a throttled
  proxy (slow,
  delayed network) delivering the same scan; cancel over the network; the scanner unplugged on
  the host mid-scan, whose partial scan reaches the app byte-identical to a local one;
  `RemoteSession` scanning the same pixels as a local session, canceling, and a wrong secret.
- `crates/flextight-py/tests/test_remote.py`: the Python package against `flexctl serve --sim`
  on localhost (connect, capabilities, holder, a scan equal to a local one, cancel, a wrong secret,
  no host, pairing by code).
- Pairing (`tests.rs`): the right code hands over the secret, which then connects; wrong codes
  are refused after a pause and end pairing mode after 3 (the right code is then too late, normal
  connections unaffected); leaving after the host's SPAKE2 message still counts; a host not in
  pairing mode says so; a recorded pairing contains neither the code nor the secret. Pairing
  mode's rules (`pairing.rs`) and the discovery list from injected browse results
  (`discovery.rs`) test without the network; a real advertise-and-browse round trip is an
  `#[ignore]`d test to run by hand.
- `tests/ui/network-pairing.txt`: found hosts listed, one picked, a wrong code refused, the right
  one fills in the secret, then the app connects.
- `tests/ui/network-scan.txt`: the app against a host in the harness (`host-start`, then the
  `sim-*` commands act on the host's simulator): missing and wrong secret, connect, preview, a
  batch with the live display held mid-scan, a dropped connection mid-scan (`host-drop`), and
  Reconnect collecting and saving the scan the host finished.

## Follow-ups

- Found hosts in the toolbar's device list next to local scanners (they are in Settings now);
  more than one paired host (one secret per host in the credential store).
- Discovery and pairing on a real LAN with a Windows host and a 10.13 host (only loopback and
  same-machine mDNS are verified).
- Spilling the live event queue to disk on hosts short of RAM while a slow client reads (kept
  scans already spill, #288); optional zstd for rows.
- `Share this scanner` in the app (the app acting as host), a host status UI or login item.
- Hardware: the 848 on one machine and the app on another; Windows host; High Sierra iMac host.

## Goal

Drive a scanner attached to one machine from Flexdrum on another: for example the 848 on a
Windows PC (or an old Mac kept for FireWire) and the app on a newer Mac. Previews, calibration,
batch scans and the live scan display work as if the scanner were local.

## Background

- Flextight scanners connect over SCSI or FireWire (`crates/flextight-transport`, one backend per
  OS). FireWire on current Macs needs ASFireWire and SCSITaskUserClient (project note), so a
  second machine that already talks to the scanner is a practical host.
- The app already talks to the scanner through a message boundary: `crates/flexdrum-session/src/session.rs`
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
  `firmware-import-onboarding`, or sent from the app's own import: [Firmware](#firmware)); the
  client only sees model, holder and status.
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
- Bonus: the same iMac can run FlexColor 4.8 (Intel build), which can finish the manual check in
  `flexcolor-3f-compatibility` (strict 3F files open in FlexColor for Windows; how their previews,
  settings and crops look there is still to compare).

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
