# Flexdrum for Stream Deck

A plugin for Elgato's Stream Deck app (7.1 or later, macOS and Windows) that controls the Flexdrum on the same computer. Elgato has no Stream Deck app for Linux.

| Action | On | What it does |
| --- | --- | --- |
| Command | key | Any command of Flexdrum's menus. The key lights up while the command has a check mark |
| Adjust slider | dial, key | Turn to move a slider, press to reset it. On a key: increase, decrease or reset |
| Apply setup | key | Applies a setup to the selected pictures |
| Scan | key | Starts a scan or a preview, and shows how far the scan is |

It is tested with the simulator and a stand-in for the Stream Deck app, on Linux. Nobody has used it with a real Stream Deck yet.

## Build and install

With Node 22.18 or later:

```sh
just streamdeck
```

This checks, tests and packs the plugin as `dist/org.flexdrum.streamdeck.streamDeckPlugin`. Double-click the file to install it. Flexdrum must be a version that has the [control connection](../../docs/control-protocol.md).

To work on the plugin, link its folder and restart it after each build:

```sh
npx streamdeck link org.flexdrum.streamdeck.sdPlugin
npm run build && npx streamdeck restart org.flexdrum.streamdeck
```

## Code

- `src/flexdrum.ts`: the connection to Flexdrum
- `src/actions.ts`: the four actions
- `src/faces.ts`: what the keys look like, with the same [Lucide](https://lucide.dev) icons as the app. `npm run images` writes the plugin's own images from them
- `org.flexdrum.streamdeck.sdPlugin`: the manifest, the images and the settings page (`ui/`)
- `test/`: runs the built plugin between a stand-in Stream Deck app and a stand-in Flexdrum
