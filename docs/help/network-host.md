---
title: Scan from another computer
description: Run flexctl serve on the computer with the scanner, and scan from Flexdrum on another computer.
section: network
order: 0
elements:
---
The scanner can stay on one computer, the scanner host, while you use Flexdrum on a different computer. The scanner host runs `flexctl`, the Flexdrum command line tool. The scans go to the computer with Flexdrum, not to the host.

This is useful when a new computer has no FireWire. An old Mac with FireWire can be the scanner host. `flexctl` runs on macOS 10.13 and later, Windows and Linux.

## On the scanner host

1. Install `flexctl`. On macOS or Linux, type this command in a terminal:

   ```sh
   curl -fsSL https://github.com/narrowstacks/flexdrum/releases/latest/download/install.sh | sh
   ```

   On Windows, type this command in PowerShell:

   ```powershell
   irm https://github.com/narrowstacks/flexdrum/releases/latest/download/install.ps1 | iex
   ```

2. Connect the scanner and turn it on.
3. Start the host:

   ```sh
   flexctl serve --lan --pair
   ```

4. If a firewall asks, let `flexctl` accept connections on port 48848.

`flexctl serve` shows a code for pairing. The host stays in pairing mode for five minutes, or until one computer pairs.

## A Linux host that you use over SSH or as a service

Linux lets only the person at the computer use the scanner. If you start `flexctl serve` over SSH or as a service, Linux can refuse the use of the scanner. It can also refuse the search for a SCSI scanner that you turned on after the computer. Flexdrum then shows **Set up the scanner host**.

Do this one time on the scanner host:

1. Type this command in a terminal. It asks for your password:

   ```sh
   curl -fsSL https://raw.githubusercontent.com/narrowstacks/flexdrum/main/packaging/linux/scanner-access.sh | sudo sh -s -- --host
   ```

2. Restart the computer.
3. Start `flexctl serve` again as the same user.

If a different user runs the service, add `--user` and the name of that user after `--host`.

Then you can turn the scanner on at any time. Each time Flexdrum connects, the host looks for the scanner. The host never asks for a password, and Flexdrum never sends one.

## On your computer

[Pair with the scanner host](help:pair-network-scanner).

## Scan from outside your network

Flexdrum can use a scanner host on a different network, for example when the scanner is in your studio and you are at home.

We recommend a virtual private network (VPN), for example [Tailscale](https://tailscale.com) or [WireGuard](https://www.wireguard.com). A VPN puts your computers on one private network. Port 48848 then stays closed to the internet.

1. Set up the VPN on the scanner host and on the computer with Flexdrum.
2. On the scanner host, start `flexctl serve --lan --pair`. Without `--lan`, the host does not accept connections from the VPN.
3. In Flexdrum, go to **Settings > Connect** and click **Add Scanner**. Flexdrum finds hosts only on the local network, so a host on the VPN does not show in the list.
4. At **Host**, type the name or the address that the scanner host has on the VPN.
5. Type the code at **Pairing code**. Then click **Pair**.

Some scanner hosts are too old for the VPN. Tailscale, for example, needs a newer macOS than `flexctl`. Then set up the VPN on a newer computer on the same network as the scanner host. Tailscale calls this computer a [subnet router](https://tailscale.com/docs/features/subnet-routers). At **Host**, type the local address of the scanner host.

Scans are large: a 35 mm frame at 8000 dpi is approximately 0.5 GB. On a slow internet connection, each scan takes longer to arrive. The scanner does not wait for the network.

We do not recommend port forwarding. If you forward port 48848 on your router, all of the internet can try to connect to the scanner host. The connection is encrypted and needs the secret of the host. But a scanner host is often an old computer that does not get security updates. Do not open an old computer to the internet.

## Firmware for the host

The scanner host needs the [scanner firmware](help:firmware). If the host has no firmware, Flexdrum sends its own copy:

1. Go to **Settings > Connect**.
2. At **Scanner host firmware**, click **Send to Host**.

The host checks the files before it keeps them. The host does not accept firmware during a scan.

## If the connection stops

If the network stops during a scan, the host completes the scan and keeps it for 12 hours. When Flexdrum connects again, it gets the scan.

Flexdrum also keeps the rows that it received before the network stopped. If the host does not come back, click **Save partial scan** on the failed job in the queue. Flexdrum saves the rows as a 3F that is marked partial. If the host comes back with the full scan, Flexdrum saves the full scan and discards the rows.

To change how long the host keeps a scan, start it with `--hold-hours`, for example `flexctl serve --lan --hold-hours 24`.
