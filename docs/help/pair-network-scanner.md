---
title: Pair with a scanner host
description: Connect Flexdrum to a scanner host on your network with a pairing code.
section: network
order: 10
elements: dev-net
---
Pairing gives Flexdrum the secret of the scanner host. You pair one time. After that, Flexdrum connects without a code. The connection is encrypted.

## Pair

1. On the scanner host, turn on **Share this scanner** in **Settings > Connect**. If it is on, click **New Code** there. See [scan from another computer](help:network-host).
2. In Flexdrum, find the host in the toolbar. Flexdrum shows hosts that it finds on the network. **Settings > Connect** and the Welcome Guide also show the model of the scanner on each host. An older host does not send the model, so you see it after the first connection.
3. Click **Pair With** and the name of the host.
4. Type the code that the host shows. Then click **Pair**.
5. Click **Connect**.

Pairing saves the host in **Settings > Connect**, at **Saved scanners**. The next time, click **Connect** and the name of the scanner.

You can also pair in **Settings > Connect**. Click a host at **On this network**. If Flexdrum does not find the host, click **Add Scanner** and type its address, for example `scanpc.local` or `192.168.1.20`. Then type the code at **Pairing code** and click **Pair**.

## More than one scanner

Flexdrum keeps each scanner that you pair with. Each saved scanner has its own secret.

1. Go to **Settings > Connect**.
2. At **Saved scanners**, click **Edit** on a scanner.
3. Type a **Name**, for example `Darkroom 848`, and a **Location**, for example `Darkroom`. The toolbar and the status line show the name. The toolbar shows the location when you hold the pointer on the button.

To use a different scanner, click **Connect** on it in **Settings > Connect**. The toolbar shows a button for each scanner host on the network, and for the scanner that you used last.

To forget a scanner and its secret, click **Remove**.

If the address of a host changes, Flexdrum still finds its saved scanner by the name of the host.

## Wake a sleeping host

Flexdrum can wake the host when you click **Connect**. It sends a Wake on LAN packet, then waits up to 90 seconds until the host answers.

1. Connect to the host one time while it is on. Flexdrum then knows its network address for the packet.
2. On your computer, go to **Settings > Connect** and click **Edit** on the scanner.
3. At **Sleeping host**, turn on **Wake it when I connect**.
4. On the host, let the network wake the computer:
   - **macOS:** in **System Settings > Battery** or **Energy**, turn on **Wake for network access**.
   - **Windows:** in Device Manager, open the network adapter. On the **Power Management** tab, select **Allow this device to wake the computer**.
   - **Linux:** type `sudo ethtool -s eth0 wol g`, with the name of your network adapter in place of `eth0`. Some distributions need it again after each restart.

Some computers also have a Wake on LAN setting in the BIOS. Most computers wake only through a network cable, not through Wi-Fi. The packet stays on your local network, so it does not go through a VPN. The sharing must start again after the computer wakes: a computer that was turned off also needs **Start when I log in**, and somebody must log in.

## If pairing does not work

- **No hosts found:** make sure that **Share this scanner** is on at the host, or that it runs `flexctl serve --lan`. Make sure that both computers are on the same network. If the host is on a different network, see [scan from outside your network](help:network-host).
- **Not in pairing mode:** on the host, click **New Code**, or type `flexctl service pair`. Pairing mode stops after five minutes.
- **Too old:** the application and the host must have versions that work together. Flexdrum tells you which one to update, and how.

Without pairing, you can type the secret of the host at **Secret** in **Settings > Connect**. `flexctl serve` shows the secret when it starts.

## Keep the secret on Linux

Flexdrum keeps the secret in the system credential store. On Linux, this is a Secret Service, for example GNOME Keyring, KWallet or KeePassXC. If no Secret Service runs, Flexdrum uses the secret until you quit, and Settings shows a note. Then do one of these steps:

- **GNOME Keyring:** install `gnome-keyring` (Arch, Debian, Ubuntu and Fedora use this name). GNOME starts it when you log in.
- **KWallet:** in the KWallet settings, turn on the Secret Service.
- **KeePassXC:** in the KeePassXC settings, turn on **Secret Service Integration**, then select a database group for it. Unlock the database before you start Flexdrum.
- **A window manager without a desktop (Sway, Hyprland, i3):** start the keyring when you log in, for example with `gnome-keyring-daemon --start --components=secrets`. To unlock it when you log in, add `pam_gnome_keyring.so` to the PAM file of your login.

If Settings says that the credential store has no default keyring, the store runs but has no place to keep the secret. This occurs when GNOME Keyring starts without PAM, or when KeePassXC has no database group for the Secret Service. Do one of these steps:

- **GNOME Keyring:** open Passwords and Keys (`seahorse`), add a password keyring, and set it as the default.
- **KeePassXC:** in the database settings, select a group for the Secret Service.

Flexdrum is tested with GNOME Keyring: unlocked, locked, and with no default keyring. KeePassXC is tested with no database group. KWallet, `pass-secret-service` and `oo7-daemon` are not tested yet.
