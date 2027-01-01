---
title: Problems and solutions
description: What to do when Flexdrum does not find the scanner, the firmware, the host or disk space.
section: scanners-help
order: 20
elements: access-button
---
## Flexdrum does not find the scanner

1. Make sure that the scanner is on and ready.
2. Make sure that the FireWire cable and adapters are connected. See [connect a FireWire scanner](help:connect-firewire).
3. Select **Scanner > Find Scanners**.
4. On Windows, look in **Settings > Connect**. If it shows **Add the scanner driver**, do that step. See [connect a FireWire scanner](help:connect-firewire).

## A SCSI scanner that you turned on after the computer

Linux looks for SCSI scanners only when the computer starts. Flexdrum can tell Linux to look again:

1. Turn on the scanner. Wait until the scanner is ready.
2. Select **Scanner > Find Scanners**. The search can take some seconds.
3. If Linux asks for the password of an administrator, type the password.

With the .deb package, Linux does not ask for a password. If you installed Flexdrum in a different way, type the command in the next section one time. Then Linux does not ask again.

If Linux does not ask for the password, and Flexdrum does not find the scanner:

1. Type this command in a terminal:

   ```sh
   echo "- - -" | sudo tee $(ls /sys/class/spi_host | sed 's|.*|/sys/class/scsi_host/&/scan|')
   ```

2. Select **Scanner > Find Scanners**.

## Your user account has no permission to use the scanner

On Linux, the .deb package gives you this permission. If you installed Flexdrum in a different way, for example with Homebrew, the toolbar shows **Set up scanner access**. The Welcome Guide and **Settings > Connect** show it too. Click **Copy Command**, or type this command in a terminal one time:

```sh
curl -fsSL https://raw.githubusercontent.com/narrowstacks/flexdrum/main/packaging/linux/scanner-access.sh | sudo sh
```

Then select **Scanner > Find Scanners**.

## No firmware

The scanner cannot start without its firmware. Import the FlexColor download in **Settings > Connect**. See [scanner firmware](help:firmware).

## The holder is not found

Remove the holder carefully and make sure that its code strip is clean. Put the holder in again and make the preview again. Or select the frame manually in the **Holder** menu.

## A scan fails with a scanner error

The queue and the status line show what to do first. The name and the code of the error come last, for example "Switch error (scanner error 0931)". The status line names the scan by its crop, for example "Crop 1 (60x60-60x45 1)". In the filmstrip, a crop whose scan failed shows a red warning triangle, and a canceled scan shows a dash. Do the step, then click **Retry** in the queue. To open the queue, click **Queue** at the right end of the status bar. The line under the tabs counts the scans, for example "1 ready · 1 done · 1 failed". A crop that already has a scan with these settings is under **Done**, not under **Ready to scan**, and **Scan** does not scan it again. When all crops have a scan, **Scan** says "again" and scans all of them.

Sometimes a message is too long for its line. To see all of it, click the status line, or click **Details** on the failed scan in the queue. A card shows all of the message, the scanner, the holder and the time. **Copy details** puts the text on the clipboard, for a bug report. **Show log** opens the batch log, and **Retry** scans the crop again.

## Not enough disk space

Make some space free, select a different output folder in **Settings > Export**, or scan fewer crops or at a lower resolution.

## The output folder is not available

If Flexdrum cannot write to the output folder, for example because its drive was unplugged, the finished scan opens as **NOT SAVED** in the filmstrip. Select it and use **File > Save As 3F** to save it to a different folder. Do this before you quit, because the scan is only in memory.

The other scans of the batch do not start. Connect the drive or select a different output folder in **Settings > Export**, then click **Scan** again.

## The scanner host does not connect

See [pair with a scanner host](help:pair-network-scanner).

## Report a problem

1. Go to **Settings > Developer** and click **Copy Diagnostics**.
2. Open an issue on the [issue tracker](https://github.com/narrowstacks/flexdrum/issues). Write what you did, what you expected and what occurred. Add the diagnostics, and the text from **Copy details** if a scan failed.

If Flexdrum closed suddenly, start it again and click **Save Diagnostics Bundle...** in **Settings > Developer**. Add that file to the issue too. Its log usually shows where an error in the code of Flexdrum occurred.
