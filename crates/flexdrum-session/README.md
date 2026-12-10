# flexdrum-session

The scanner session and network scanning. Part of [Flexdrum](../../README.md).

- **`Session`:** a worker thread that owns the scanner, driven by `Command`s and reporting
  `Event`s on a channel. The app runs one; scans, previews, holder reads, focus checks and the
  detail view all go through it. `Session::start_with` runs the simulator at a chosen speed.
- **`remote`:** the same session on another machine. `remote::host::Host` runs a `Session` next
  to the scanner and serves it to one client at a time; it is what `flexctl serve` runs. A scan
  the network cut short is finished and held until its client reconnects (`remote::held`). The
  client side and the protocol are the MIT
  [`flextight-remote`](../flextight-remote/README.md) crate, whose messages are re-exported here.
- **`spill`:** holds finished or partial scans past a memory bound in files under the cache
  folder, for the host and the app.

## Tests

```sh
cargo test -p flexdrum-session     # includes host and client on localhost, simulator on both ends
```

## License

GPL-3.0-or-later: see [LICENSE](../../LICENSE).
