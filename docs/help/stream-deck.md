---
title: Stream Deck
description: Control Flexdrum with the keys and dials of an Elgato Stream Deck.
section: scanners-help
order: 40
platforms: macos, windows
---
The Flexdrum plugin for Stream Deck puts commands, sliders and setups on the keys and dials of an Elgato Stream Deck. It needs the Stream Deck app 7.1 or later. Flexdrum must run on the same computer.

Nobody has tested the plugin with a real Stream Deck yet.

The plugin is not part of the Flexdrum download. This page tells you how to build and install it:

[The plugin on GitHub](https://github.com/narrowstacks/flexdrum/tree/main/integrations/streamdeck)

## Add a key or a dial

1. Open Flexdrum.
2. In the Stream Deck app, find **Flexdrum** in the list of actions.
3. Drag an action to a key or a dial.
4. Select the command, the slider or the setup below the keys.

## The actions

- **Command** does a command of the Flexdrum menus. The key has two corners in amber while the command has a check mark in the menu. The icon is dim when the command does nothing now.
- **Adjust slider** moves a slider of the selected picture. Turn the dial to move the slider, and press the dial to reset it. On a key, select **Increase**, **Decrease** or **Reset**. Hold the key to continue.
- **Apply setup** applies a setup to the selected pictures.
- **Scan** starts a scan or a preview. During a scan, the key shows the progress, and a press does nothing.

**Undo** brings back the value from before a turn of the dial. If you stop for a moment, the next turn is a new undo step.

## If a key shows a warning sign

Flexdrum cannot do the action now. Make sure that:

- Flexdrum is open.
- A picture is selected, for a slider or a setup.
- No dialog is open in Flexdrum.
