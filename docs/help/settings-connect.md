---
title: Settings: Connect
description: What each setting in the Connect pane does.
section: settings
order: 100
---
Go to **Settings > Connect**.

## Scanner sharing

- **Share this scanner**: Other computers on your network can then scan with the scanner of this computer. A small program shares it, also while Flexdrum is closed. Its icon is in the menu bar or the system tray. A sleeping computer cannot share its scanner. Flexdrum on this computer uses the shared scanner too, but only one computer can use it at a time.
- **Start at login**: The sharing then starts when you log in to this computer, without Flexdrum. If you turn off Share this scanner, this stops too.
- **Shared name**: Other computers see the scanner with this name. If you do not type a name, they see the name of this computer.
- **Pairing code**: A computer pairs one time, then it connects without a code. Click New Code for each new computer.

## Network scanner

- **On this network**: These are computers that share their scanner. Click a host to save it, or to open its saved scanner.
- **Saved scanners**: Pairing with a host saves it here. The toolbar shows a saved scanner when its host is on this network, and always shows the one that you used last. Remove also deletes the secret.
- **Name**: If you do not type a name, Flexdrum shows the name of the host.
- **Location**: Where the scanner is, for example Darkroom or Lab 204. The toolbar shows it when you hold the pointer on the button.
- **Host**: The host is the computer that has the scanner and shares it. Type its name or address. If its port is not 48848, add the port, for example scanpc.local:5000.
- **Secret**: The host shows its secret when it starts. The connection is encrypted. The host refuses all connections without the secret.
- **Pairing code**: Pairing sets the secret for you. On the host, open Settings > Connect and click New Code. Then type the code that the host shows. A host without Flexdrum uses `flexctl serve --lan --pair`.
- **Sleeping host**: When you click Connect, Flexdrum sends a Wake on LAN packet to the host, then waits until it answers. Turn on Wake on LAN in the settings of the host, or in its BIOS. It usually needs a network cable. It works only on the same network.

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
