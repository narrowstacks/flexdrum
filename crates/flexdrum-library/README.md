# flexdrum-library

The scan library: rolls, scans, their files, thumbnails and edit history in one SQLite database,
shared by the app and `flexctl library`. Part of [Flexdrum](../../README.md).

The scan files stay the source of truth for pixels. The library indexes them, keeps each scan's
settings history (an edit never rewrites the file), and finds moved files again by content hash.
The database is `library.sqlite` in the config folder, next to `settings.json`; set
`FLEXDRUM_CONFIG_DIR` to use another folder (tests and the UI harness do).

One connection sits behind a mutex and is held only for short statements, so long imports run
outside the lock. WAL mode lets the app and `flexctl` use the file at the same time.

| Module | What |
|---|---|
| `config`, `cache`, `settings` | The config and cache folders, and the parts of `settings.json` other programs read (name presets, export choices) |
| import, scans, rolls | Folder import (tags only, no pixel decode), browsing with search and filters, ratings, thumbnails, rolls |
| history, scan_history | Settings history, named snapshots and virtual copies |
| `export` | The one export path for the app's single and batch exports and `flexctl`: it links, records and verifies |
| fixity | Re-hashes library files and tells damage from outside edits |
| restore | Replaces a damaged file with a verified backup copy and keeps the old file |
| roundtrip | Finds the source scan and setting of an export |
| contact_sheet, `exposure`, `stats` | Contact sheets, roll exposure reports and scanner usage statistics |
| `fixtures` | Small made-up 3F files for tests, the benchmark and the UI harness |

Schema versions are SQLite's `user_version`, migrated forward on open (`schema`).

## Tests

```sh
cargo test -p flexdrum-library
```

## License

GPL-3.0-or-later: see [LICENSE](../../LICENSE).
