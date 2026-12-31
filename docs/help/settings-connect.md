---
title: Settings: Connect
description: What each setting in the Connect pane does.
section: settings
order: 100
---
Go to **Settings > Connect**.

## Network scanner

- **On this network**: These are scanner hosts that started with `flexctl serve --lan`. Click a host to save it, or to open its saved scanner.
- **Saved scanners**: Pairing with a host saves it here. The toolbar shows a saved scanner when its host is on this network, and always shows the one that you used last. Remove also deletes the secret.
- **Name**: If you do not type a name, Flexdrum shows the name of the host.
- **Location**: Where the scanner is, for example Darkroom or Lab 204. The toolbar shows it when you hold the pointer on the button.
- **Host**: The host is a computer next to the scanner that runs `flexctl serve`. Type its name or address. If its port is not 48848, add the port, for example scanpc.local:5000.
- **Secret**: The host shows its secret when it starts. The connection is encrypted. The host refuses all connections without the secret.
- **Pairing code**: Pairing sets the secret for you. Start the host with `flexctl serve --lan --pair`, then type the code that the host shows.

## Your scanners

- **Models**: Flexdrum shows the correct holders and resolutions for the scanners that you select here, and makes sure that it has their firmware. When it finds a scanner on this computer, it selects that scanner for you. Until you connect a scanner, the holders and resolutions are for the first one that you selected. If you connect another scanner, Flexdrum adds it to the list. One scanner always stays selected. The note below each name tells you if Flexdrum can scan with it.

## Scanner firmware

- **Firmware**
- **Scanner host firmware**

## Scanner

- **Model**
- **Model**
- **Serial number**
- **Connection**
- **Calibration**
- **Scanner counters**
- **Holders**
- **Resolutions**
