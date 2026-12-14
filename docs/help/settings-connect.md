---
title: Settings: Connect
description: What each setting in the Connect pane does.
section: settings
order: 100
---
Go to **Settings > Connect**.

## Network scanner

- **On this network**: These are scanner hosts that started with `flexctl serve --lan`. Click a host to use it.
- **Host**: The host is a computer next to the scanner that runs `flexctl serve`. Type its name or address. If its port is not the default, add :port.
- **Secret**: The host shows its secret when it starts. The connection is encrypted. The host refuses all connections without the secret.
- **Pairing code**: You can pair instead of typing the secret. Start the host with `flexctl serve --lan --pair`, then type the code that the host shows. Pairing then sets the secret.

## Scanner firmware

- **Firmware**
- **Scanner host firmware**
- **Welcome guide**: The welcome guide asks for the scanner connection, the firmware, the output folder and the application for 3F files, one question at a time.

## Scanner

- **Model**
- **Model**
- **Serial number**
- **Connection**
- **Calibration**
- **Scanner counters**
- **Holders**
- **Resolutions**
