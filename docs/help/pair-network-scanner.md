---
title: Pair with a scanner host
description: Connect Flexdrum to a scanner host on your network with a pairing code.
section: network
order: 10
elements:
---
Pairing gives Flexdrum the secret of the scanner host. You pair one time. After that, Flexdrum connects without a code. The connection is encrypted.

## Pair

1. On the scanner host, start `flexctl serve --lan --pair`. See [scan from another computer](help:network-host).
2. In Flexdrum, find the host in the toolbar. Flexdrum shows hosts that it finds on the network.
3. Click **Pair With** and the name of the host.
4. Type the code that the host shows. Then click **Pair**.
5. Click **Connect**.

You can also pair in **Settings > Connect**, at **Network scanner**. Type the address of the host if Flexdrum does not find it, for example `scanpc.local` or `192.168.1.20`.

## If pairing does not work

- **No hosts found:** make sure that the host runs `flexctl serve --lan`, and that both computers are on the same network.
- **Not in pairing mode:** on the host, start `flexctl serve --lan --pair` again. Pairing mode stops after five minutes.
- **Too old:** the application and the host must have versions that work together. Flexdrum tells you which one to update, and how.

Without pairing, you can type the secret of the host in **Settings > Connect**. `flexctl serve` shows the secret when it starts.

## Keep the secret on Linux

Flexdrum keeps the secret in the system credential store. On Linux, this is a Secret Service, for example GNOME Keyring, KWallet or KeePassXC. If no Secret Service runs, Flexdrum uses the secret until you quit, and Settings shows a note. Then do one of these steps:

- **GNOME Keyring:** install `gnome-keyring` (Arch, Debian, Ubuntu and Fedora use this name). GNOME starts it when you log in.
- **KWallet:** in the KWallet settings, turn on the Secret Service.
- **KeePassXC:** in the KeePassXC settings, turn on **Secret Service Integration**, then select a database group for it. Unlock the database before you start Flexdrum.
- **A window manager without a desktop (Sway, Hyprland, i3):** start the keyring when you log in, for example with `gnome-keyring-daemon --start --components=secrets`. To unlock it when you log in, add `pam_gnome_keyring.so` to the PAM file of your login.

Flexdrum is tested with GNOME Keyring on Ubuntu. The other Secret Services, and `pass-secret-service` and `oo7-daemon`, are not tested yet.
