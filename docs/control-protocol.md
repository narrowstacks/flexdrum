# The control connection

Programs on the same computer can run Flexdrum's commands, move its sliders and see what it shows. The [Stream Deck plugin](../integrations/streamdeck/README.md) works this way. The code is in `crates/flexdrum/src/control.rs` (messages and connections) and `crates/flexdrum/src/workspace/control.rs` (what they do).

## Who can connect

Flexdrum listens on a Unix socket, or a named pipe on Windows. Only the same user on the same computer can connect: there is no network port, so other computers and web pages cannot. A program that connects can do what the menus can do, such as start a scan or close a document. It gets no pictures.

Flexdrum listens while it runs, and does no work for it until a program connects.

## Connect

Read `control.json` in the config folder: `{"protocol":1,"address":"..."}`. The folder is `$FLEXDRUM_CONFIG_DIR`, or else:

- macOS: `~/Library/Application Support/Flexdrum`
- Windows: `%APPDATA%\Flexdrum`
- Linux: `~/.config/Flexdrum`

Connect to `address`. The file stays when Flexdrum closes, so a connection that fails means that Flexdrum does not run. `protocol` goes up when a program written for the old messages would misread the new ones. New fields can come without that.

## Requests

Each message is one line of JSON. Flexdrum answers each request with one line, before it reads the next.

| Request | What it does |
| --- | --- |
| `{"do":"command","name":"Scan"}` | A command of the menus |
| `{"do":"step","slider":"exp","steps":-2}` | Moves a slider of the selected picture by whole steps. Steps with less than 0.6 seconds between them are one undo step |
| `{"do":"reset","slider":"exp"}` | Sets the slider to its start |
| `{"do":"setup","id":"flexdrum/vivid"}` | Applies a setup to the selected pictures |
| `{"do":"watch"}` | Sends what there is and what shows, now and after each change |

The answer is `{"ok":true}` or `{"error":"..."}`:

- `not-now`: it does nothing now, like a dimmed menu command
- `unknown`: there is no such command, slider or setup
- `no-window`: the main window is closed
- `bad-request`: the line is not a request

Contrast, Saturation and three sharpening sliders are different sliders in the FlexColor conversion and in Print and Flat. They have one id here, and it moves the one that the picture has.

## Watch

After `watch`, the connection only sends. Use a second one for requests. It sends at most ten times a second:

```json
{"catalog":{"protocol":1,"commands":[{"id":"Scan","name":"Scan","group":"Scanner"}],"sliders":[...],"setups":[...]}}
{"state":{"window":true,"off":["Undo"],"on":["ToggleGrid"],"sliders":{"exp":{"value":"+0.25 EV","at":0.56}},"scan":{"busy":true,"percent":42,"caption":"1/2 · 3 min left"}}}
```

- `name` and `group` are in the app's language. Keep the `id`.
- `off` has the commands that do nothing now, and `on` those with a check mark.
- `sliders` has those that work on the selected picture, with the handle's place from 0 to 1. It is empty when there is no picture to change.
- `percent` is null when no scan runs.

A program that does not read its messages is disconnected.
