---
title: The Welcome Guide
description: The first steps after you install Flexdrum: connection, scanner, firmware, folder, files, downloads, appearance and log.
section: get-started
order: 20
elements:
---
The Welcome Guide shows when you open Flexdrum for the first time. It starts with a notice, then asks one question at a time. To open it again, select **Help > Welcome Guide**, or go to **Settings > Application** and click **Open Welcome Guide**.

![The Welcome Guide asks where the scanner is. The Status list at the right shows what is set.](img/welcome-guide.webp)

## The notice

Flexdrum is beta software: it can have errors, and parts of it can change. It is an independent project. Hasselblad did not make or approve it. It has no warranty, and you use it at your own risk.

To continue, read the notice and select the two **I agree** boxes. A click beside the notice does not close it. If you close the guide before you agree, it opens again at the next start.

If you used an earlier version of Flexdrum, only the notice opens after the update.

If you find a problem, click **Open GitHub Issues** and [report it](https://github.com/narrowstacks/flexdrum/issues).

## The steps

1. **Where is your Flextight?** Select **On This Computer** for a FireWire scanner on this computer. Select **On Another Computer** for a [network scanner](help:network-host). Select **No Scanner Now** to open files only.
2. **Which Flextight do you have?** Select each scanner that you plan to use. You cannot select a scanner that Flexdrum cannot scan with yet. If a scanner is connected to this computer and turned on, Flexdrum selects it for you. If you turn on the scanner later, click **Find Scanners**. On Linux, if your user account has no permission to use the scanner, this step shows a command to copy. See [problems and solutions](help:troubleshooting). The note below each name tells you if we tested the scanner, and a warning shows if you select one that we did not test. See [supported scanners](help:supported-scanners). For a network scanner, Flexdrum does not ask this question: the host tells it the model.
3. **Add the scanner firmware.** Select the FlexColor download. Flexdrum imports the files for all scanners. See [scanner firmware](help:firmware).
4. **Connect.** Turn on the scanner and click **Connect**. For a network scanner, this step comes before the firmware: select the scanner host and type its pairing code.
5. **Where do your scans go?** Select the folder for scans and exports, then click **Use This Folder**.
6. **Open .fff and .3f files in Flexdrum?** Then a double-click on a 3F file opens it in Flexdrum.
7. **Machine learning tools: dedusting and image rotation.** These downloads are optional. The AI dust detector (12 MB) finds hairs and lint on negatives. See [Dust](help:develop). Automatic rotation (77 MB) turns new scans upright. See [the viewer](help:viewer). You can always download or remove them in **Settings > Application**.
8. **How do you want Flexdrum to look?** Select a [theme](help:themes), **Flat** or **Rich**, the effect on the **Unscanned area** during a scan, and the glow around the scan line. A small preview above the settings runs a sample scan with your settings, and the window changes too. **Aurora** and **Embers** need full effects: on a computer that uses light effects, the preview shows **Blur** or **Shimmer** in their place, as a real scan does. **Ridgelines** draws the rows that arrive as hills that roll out from the scan line. It works on each computer. To see a theme before you select it, put the pointer on it in the **Theme** menu. **System** is the default: it uses Dark or Light, as your computer does.
9. **Debug logging: help improve Flexdrum.** The log is a file on this computer, and Flexdrum does not send it. If you find a problem, you can add the log to your report. If you selected a scanner that we did not test, turn on the scanner log. It records each command to the scanner, and that helps us find the cause of a problem. To change it later, go to **Settings > Developer**.

You can click **Skip** at each step after the notice. You can do each step later in Settings. The button that goes to the next step is at the bottom right.

After **No Scanner Now**, the guide does not show the scanner, firmware, connection and log steps, so it counts 5 steps, not 8.

The last step has a switch for notifications when a batch ends. Then click **Make a Preview**, **Open a File** or **Try the Simulator**.

In the **Status** list, a check shows a step that is done and an empty circle shows a step that is not done. A dash shows a step that your path does not need: the firmware, the scanner and the log after **No Scanner Now**, and the file and download questions after **Not Now**. After **No Scanner Now**, the last step says **Ready to open files.**
