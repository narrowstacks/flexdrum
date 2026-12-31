---
title: Install on Linux
description: Install Flexdrum on Linux as an AppImage, a .deb package or with Homebrew.
section: get-started
order: 12
web-only: true
platforms: linux
---
Flexdrum for Linux is in development. The scanner connection on Linux is tested with a Flextight 848.

## AppImage

1. Download `Flexdrum-<version>-linux-<arch>.AppImage` from the [releases page](https://github.com/narrowstacks/flexdrum/releases/latest).
2. Make the file executable:

   ```sh
   chmod +x Flexdrum-*.AppImage
   ```

3. Open the file.

## Debian and Ubuntu

1. Download `flexdrum_<version>_<arch>.deb` from the releases page.
2. Install the package:

   ```sh
   sudo apt install ./flexdrum_*.deb
   ```

## Homebrew

With Homebrew 6.0 or later, type this command. Homebrew installs the AppImage.

```sh
brew install --cask narrowstacks/flexdrum/flexdrum
```

## Permission to use the scanner

The .deb package lets your user account use a scanner that is connected to this computer. After a different installation, Flexdrum shows a command that you run one time in a terminal. See [problems and solutions](help:troubleshooting).

## Next

- [The Welcome Guide](help:welcome-guide)
