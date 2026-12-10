# flextight-remote

Scan with a Flextight attached to another machine. A scanner host (Flexdrum's `flexctl serve`)
runs the scanner session next to the scanner; this crate is everything a client needs to use it.
Part of [Flexdrum](../../README.md): the app and the Python bindings connect through it.

| Module | What |
|---|---|
| `Command`, `Event` | The scanner session's messages, shared with the host |
| `wire` | The network protocol: Noise (NNpsk0, X25519, ChaChaPoly, SHA-256), authenticated and encrypted by the shared secret |
| `client::Link` | The connection to a host |
| `discovery` | LAN discovery of hosts over mDNS/DNS-SD, pure Rust on std sockets |
| `pairing` | Pairing by a short code shown on the host (SPAKE2), which yields the long secret |
| `RemoteSession` | A blocking scan API over all of it, shaped like `flextight::api::Session` |

```rust
use flextight_remote::{RemoteSession, Secret};

let secret = Secret::parse("abcd-efgh-ijkl-mnop").expect("a secret");
let mut session = RemoteSession::connect("scanner-pc.local:48848", &secret)?;
println!("{} at {}", session.scanner_name(), session.address());
```

A host serves one client at a time and finishes a scan the network cut short, keeping it for
the client to collect when it reconnects. The design and the protocol are in
[`docs/roadmap/network-scanning.md`](../../docs/roadmap/network-scanning.md). The host itself is
GPL and lives in `flexdrum-session`.

## Tests

```sh
cargo test -p flextight-remote
cargo test -p flexdrum-session remote     # simulator on both ends, over localhost
```

## License

MIT: see [LICENSE](LICENSE). Hasselblad, Imacon, Flextight and FlexColor are trademarks of
their respective owners; this crate is not affiliated with or endorsed by Hasselblad.
