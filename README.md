# Flexdrum

Free, open source scanning software for Hasselblad and Imacon Flextight film scanners.

FlexColor, the software that came with these scanners, was made for much older computers and does not
run on current versions of macOS. Flexdrum is a modern alternative that runs on macOS, Windows and
Linux.

Flexdrum also comes with `flexctl`, a small command line tool that can do the whole job, from scan to
finished file. It can also share a scanner over your network: an older computer with FireWire or SCSI
stays connected to the scanner, and you control it from Flexdrum on a newer one.

**It works with your FlexColor files, in both directions.** Flexdrum opens the 3F files that
FlexColor made, with their settings. It can also save 3F files that FlexColor 4.8 can open. See
[how to open and save FlexColor files](https://flexdrum.narrowstacks.dev/docs/open-3f-files).

**[Download](https://github.com/narrowstacks/flexdrum/releases/latest)** ·
**[Guides](https://flexdrum.narrowstacks.dev/docs/)** ·
**[Report a problem](https://github.com/narrowstacks/flexdrum/issues)**

![Edit mode with a color negative converted to a positive: a wooden building behind a street sign, with the Curves and Color balance tools open on the right and the list of tools beside them](docs/img/app-edit.webp)

> **Flexdrum is in an early but usable stage.** It is tested with a real Flextight 848 and a real
> Flextight Photo, but not with the other models. See
> [Will it work with my scanner?](#will-it-work-with-my-scanner)

## What it does

**Scan.** Make a preview, mark the pictures you want, and scan them all in one go. Flexdrum can
find the frames on the film for you. You see each picture appear as it is scanned, and you can edit
finished scans while the others continue.

![Scan mode partway through a scan: the finished part shows a wave under a blue sky, and the part below the amber line is still the blurred preview](docs/img/app-scan.webp)

**Convert and edit.** Turn color and black and white negatives into positives, or work with slides.
Crop, adjust color and tone, sharpen, and remove dust and scratches. You can undo every change, and
use the same settings on a whole roll.

**Organize and export.** Keep your rolls in a library that you can search and filter. Export to
TIFF, JPEG, JPEG XL, DNG and other formats, with presets for the settings you use often.

| Library | Export |
|---|---|
| ![Library mode: filters on the left, a grid of six scans in the middle, and details of the selected scan on the right](docs/img/app-library.webp) | ![The Export window with two presets selected, and the names and sizes of the two files it will write](docs/img/app-export.webp) |

**Scan over your network.** If your new computer has no FireWire port, leave the scanner connected
to an older one and [scan from the new one](https://flexdrum.narrowstacks.dev/docs/network-host).

The screenshots show version 0.2.0. The scan in progress uses the built-in simulator. For
everything else Flexdrum can do, see [features in detail](docs/features.md) and the
[comparison with FlexColor](docs/flexcolor-feature-parity.md).

## Will it work with my scanner?

| Scanner | Status |
|---|---|
| Flextight 848 | Tested on Windows, Linux and macOS 11 |
| Flextight Photo | SCSI-only scanner. Tested on Linux |
| Flextight 343, 646, 949, 2848, X1 and X5 | Not tested on a real scanner yet |
| Flextight Precision and Progression models | Not tested on a real scanner yet |
| Flextight RF | Cannot scan yet |

**On macOS 26 and later,** a scanner connected directly to the Mac by FireWire is not tested yet
([#520](https://github.com/narrowstacks/flexdrum/issues/520)). Scan over the network instead.

If you have a scanner that is not tested, you can help:
[tell us what works](https://github.com/narrowstacks/flexdrum/issues). You can also try Flexdrum
without a scanner, because it has a simulator.

## Get started

1. Download Flexdrum from the
   [releases page](https://github.com/narrowstacks/flexdrum/releases/latest) and install it. The
   guides have the steps for [macOS](https://flexdrum.narrowstacks.dev/docs/install-macos) (11 or
   later), [Windows](https://flexdrum.narrowstacks.dev/docs/install-windows) (10 or 11) and
   [Linux](https://flexdrum.narrowstacks.dev/docs/install-linux).
2. Download FlexColor from Hasselblad. The scanner needs a small piece of Hasselblad's own software,
   its [firmware](https://flexdrum.narrowstacks.dev/docs/firmware), each time it starts. We cannot
   include it, so Flexdrum copies it from your FlexColor download.
3. Open Flexdrum. The Welcome Guide helps you import the firmware and connect the scanner.
4. Make your [first scan](https://flexdrum.narrowstacks.dev/docs/first-scan).

If you use [Homebrew](https://brew.sh) on macOS or Linux, you can install Flexdrum with one command:

```sh
brew install --cask narrowstacks/flexdrum/flexdrum
```

## For Developers

Flexdrum is written in Rust, with GPUI and GPUI Kit for the window.

- [Build and test Flexdrum](docs/building.md)
- [Code layout](docs/code-layout.md): the crates and folders
- [`flexctl`](docs/cli.md), the command line tool, with [scripting examples](docs/cli-examples.md)
- [Python bindings](crates/flextight-py/README.md) and the [Rust driver](crates/flextight/README.md),
  to use a scanner from your own programs
- [Roadmap](docs/roadmap/ROADMAP.md)
- [Contributing](CONTRIBUTING.md)

## Related Projects

Other people also work on software for these scanners and their files. These projects are not part of
Flexdrum, and we have not tested them.

- [X1-Scan-ARM](https://github.com/balyves/X1-Scan-ARM): scanning software for the Flextight X1 on
  Macs with Apple silicon. It is a research project, so read its warnings before you connect a scanner.
  Flexdrum's driver tests use its recordings of FlexColor with a real X1.
- [Virtual Drum Stack](https://github.com/eigenshell/flextight-shenanigans): scan from a web browser,
  with a server that runs on Linux, Windows or a Raspberry Pi Pico 2 W. It started with a Flextight
  Precision II.
- [FlexColor Reborn](https://github.com/zhoumengyang17/FlexColor-Reborn): opens, converts and edits 3F
  files on Windows and macOS. It simulates a scanner and uses Flexdrum's
  [notes on FlexColor](docs/re) as one of its sources.
- [fcusb](https://github.com/aidanc/fcusb): lets FlexColor 4.0.3 use a Flextight Precision II through an
  Adaptec USB2Xchange adapter on Windows 10 and 11. It is experimental and for advanced users.
- [X5 Crop](https://github.com/rrriiicccooo/X5-Crop): cuts TIFF scans of whole film holders from the
  Flextight X5 into single pictures.

## Credits

Two optional features use AI models that other people made. Both have the MIT license, and Flexdrum
downloads them only when you ask for them.

- AI dust detector: [film-dust](https://github.com/gradusnikov/film-dust) by gradusnikov
- Automatic rotation:
  [Deep Image Orientation](https://github.com/duartebarbosadev/deep-image-orientation-detection) by
  Duarte Barbosa

For everything else that Flexdrum uses, see **Credits** in **About Flexdrum**, or read
[all the licenses](THIRD-PARTY-LICENSES.txt).

## License

The app is free software under the [GNU General Public License](LICENSE), version 3 or later. The
scanner driver and file format crates use the [MIT license](LICENSE-MIT), so other tools can use
them. [Code layout](docs/code-layout.md#licenses) lists which is which.

Hasselblad, Imacon, Flextight and FlexColor are trademarks of their respective owners. Flexdrum is
an independent project. It is not affiliated with, made by or endorsed by Hasselblad. The names
are used only to say which scanners and files Flexdrum works with.
