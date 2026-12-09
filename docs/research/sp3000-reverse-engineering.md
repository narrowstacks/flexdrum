# Fujifilm Frontier SP-3000: reverse engineering plan

Status: research and plan only, 2026-12-09. Nothing here has touched a scanner. Each claim is tagged
**known** (read in a manual or a primary source), **reported** (someone else says so, not checked by
us) or **inferred** (our reasoning, needs proof).

## 1. What the system actually is

The service manual pages (20.2.1, 20.3.2, 9.2.1) and the open-frontier docs together give this picture:

```
Scanner head (top of cabinet)            Image processing box (middle shelf)        Controller PC(s)
 CCD23   CCD + output amp  ──────────────► GIA23  A/D, CCD correction, light IF
 LED23 / CLE23  LED source + control ────► GIA23
 CPZ23  pixel shift  ─┐                    GSR23  mechanical control IF ──► CYA23/CYB23 carriers
 CTB23  mechanics  ───┴──────────────────► GSR23
                                           GPA23  image processing (DSP), 2nd GPA23 optional
                                           GOA23  expanded processing (optional)
                                           GIE23  IEEE 1394 ──────────────► "Main Control Unit"
                                           all on GMB23 (CPU motherboard)     = Toshiba scanner PC
                                                                              (Win 2000, EZPC00)
                                                                                  │ Ethernet, SMB1
                                                                              Front-end server
                                                                              (C4/C5, S2, MS01)
```

- **known** (manual): the only link between the image box and the PC is GIE23, an IEEE 1394 board.
  All A/D, CCD correction and "image processing" boards sit in the image box, not the PC.
- **known** (manual): GMB23 is a CPU board, so the image box is its own computer. The service docs talk
  about DIMM and PCI boards in the box, which suggests a PC-like backplane (**inferred**).
- **reported** (open-frontier, Reddit owner report): link is 1394a S400; the Toshiba has two FireWire
  ports, one to each of two MCUs, and powering the PC switches the scanner on through the link.
- **reported** (Sprocket, via open-frontier): the RAW files the scanner PC writes to its spool are
  already 8-bit RGB with the Frontier rendering baked in (`DR` header, 32 bytes, then w*h*3).
- **unknown, and the single most important question**: where the rendering runs. Either the GPA23
  DSPs do it and send finished RGB over FireWire, or the image box sends corrected linear data and
  the Toshiba software (Fuji's processing executable) renders it, or it is split.

Note that "the Acer/Toshiba machine" is usually two machines: the Toshiba is the scanner PC on FireWire;
the front-end (often an Acer or Dell) only reads the Toshiba's spool over the network. Retiring the
front-end is easy and already done by others; retiring the Toshiba is the real project.

## 2. Prior work (check before building anything)

| Project | What it does | State |
|---|---|---|
| [open-frontier](https://github.com/brtrombin/open-frontier) (GPL-2.0, Go) | Aims to drive the SP-3000 from one Linux/Windows 10 PC over FireWire | Spool decode written; all FireWire phases "not started" as of 2026-11-26 |
| Sprocket (Boutique Film Lab) | Replacement front-end; decodes MS11 RAW/INF spool files | Commercial; says its decode matches SSI output |
| fujisan | Python clone of the F-DIA client, 2016 to 2019 | Old, no license |
| Jack Chauvel guide | Runs the Toshiba's software in a VM on ESXi with a passed-through PCIe FireWire card (VIA chipset worked, another VIA card did not) | Working, but still the Fuji software |
| Adre Lanine prototype | Said to replace both PCs with one computer | **Unpublished**, claim only |

The fastest path is probably to contribute to open-frontier or contact the Lanine prototype author
rather than start a third effort. Recommendation: open an issue on open-frontier and ask.

## 3. The two hard questions

### 3a. Can we emulate the Frontier look in software?

It depends on where it runs (section 1), and the answer changes the whole plan:

- **If the GPA23 DSPs render it:** we get the look for free by keeping the image box and only replacing
  the Toshiba. The project shrinks to "speak the FireWire protocol". This is the cheapest outcome.
- **If the Toshiba software renders it:** the algorithm is in an x86 Windows binary we can decompile,
  exactly as Flexdrum did with FlexColor (`docs/re/`). Ghidra plus me reading decompiled C is a proven
  method in this repo. The look then becomes a documented, portable pipeline.
- **If DSP firmware renders it but the PC uploads that firmware and its tables at start-up:** the DSP
  code and LUTs are files on the Toshiba disk. We keep the hardware and replay the upload.

A black-box fallback exists regardless: scan the same negatives on the SP-3000 and capture linear data
(from the box, or a camera scan), then fit a model. Be realistic about it: a static 3D LUT captures the
film curve and colour palette, but Frontier output also has per-frame auto density and colour balance and
"Hypertone" local contrast compression, which a LUT cannot reproduce. Expect "close, not identical" from
this route. Products like Trichroma Lab and film-emulation packs live here.

### 3b. Do we need custom USB circuitry?

My recommendation: **no, not at first.** Reasons:

1. FireWire 400 carries roughly 40 MB/s in practice. A 135 frame at full Frontier resolution is in the
   tens of MB, and the SP-3000 is rated in the region of 1,000+ frames an hour; that is well under the
   link (**inferred**; measure it in phase 2). The bottleneck is more likely the CCD, pixel shift and
   carrier mechanics than the wire. A faster bus would not make scans faster.
2. Modern hosts can still speak 1394 cheaply: a PCIe OHCI card with a **TI or LSI/Agere** chipset in a
   Linux box (VIA chipsets are hit and miss per forum reports). Linux `firewire-cdev` gives user-space
   async and isochronous access, so the driver can be a Rust program with no kernel module.
3. **known**: macOS 26 Tahoe removed FireWire entirely, even through Thunderbolt adapters. Windows 10/11
   needs a kernel driver for raw 1394. So the host for this work is Linux (a mini PC with a PCIe slot,
   or a Thunderbolt chassis). A Mac can be the UI over the network.
4. Replacing GIE23 with a USB 3 board means reverse engineering the GMB23 backplane bus instead of a
   documented standard (1394). That is far harder and riskier than a 1394 protocol, and gains nothing
   until the protocol is known anyway.

If USB is wanted later for convenience (one cable to a laptop), the sane design is a **small Linux
bridge box**: a Raspberry Pi CM4/CM5 or similar with a PCIe OHCI 1394 chip on a carrier board, which
speaks 1394 to the scanner and USB 3 / Ethernet to the host. That is a PCB with one standard chip, not
a custom FPGA. Only consider tapping the backplane if the protocol turns out to be unusable.

## 4. Plan of action

Each phase has a gate: do not start the next until the gate is met. Safety rules from open-frontier
apply throughout: never send a write, motion, calibration or flash command we have not first observed
the Fuji software send; never hot-plug FireWire; keep the original disks untouched.

### Phase 0: preserve (you, one afternoon)
1. Image both PC disks (Toshiba and front-end) with `dd`/Clonezilla before anything else. Calibration
   data and DSP firmware may exist only there.
2. Photograph every board, label and jumper in the image box, especially GMB23, GIE23 and GPA23 chip
   markings (DSP part numbers, FPGA/CPLD, 1394 link/PHY chips, flash/EEPROM).
3. Scan a reference set on the untouched system: a few negatives of different stocks, a blank leader,
   a step wedge if you have one. Keep the RAW/INF and the final JPEG/TIFF. These are the ground truth for
   every later phase.

Gate: disk images verified, reference set archived.

### Phase 1: static analysis of the Toshiba disk (mostly me)
You give me the disk image (or just the Fuji program folders and drivers). I:
1. Inventory executables, drivers (`.sys`), DLLs and data files; find the FireWire driver and the
   process that talks to it.
2. Search for firmware blobs and tables: DSP code, LUTs, colour matrices, gamma tables, per-machine
   calibration. Their presence answers question 3a quickly.
3. Decompile the 1394 driver and its user-space caller in Ghidra; write `protocol.md` with the command
   set, CSR addresses and transfer types, tagged known/inferred like `docs/re/scsi-commands.md`.
4. Decompile the image path in the scanner software to see whether it renders colour or only receives it.

Gate: a draft protocol map plus a clear answer to "who renders the look".

### Phase 2: observe the real link (you with hardware, me on the data)
Options, cheapest first:
1. **Read-only enumeration:** boot a Linux live USB on a PC with a TI-chipset 1394 card, plug in with
   the scanner off, power on, and read the config ROM of each node (`/sys/bus/firewire/devices`). This
   sends nothing that changes state.
2. **VM capture:** run the Toshiba image under QEMU/KVM with the 1394 card passed through (VFIO), as
   the Chauvel ESXi guide proves is possible with the right card. Trace the guest's MMIO and DMA to the
   OHCI controller from the host. Heavier to set up, but needs no special hardware and sees everything.
3. **Bus sniffer:** a TI PCILynx card with Linux `nosy` or a used hardware 1394 analyzer sees the wire
   directly. Best evidence, but the parts are rare.

I write the parsers and diff tools, match captured transactions against the Phase 1 map, and flag
anything unexplained.

Gate: a capture of a full start-up, one preview and one full scan, fully explained.

### Phase 3: replay (together, carefully)
A Rust user-space client on Linux (`firewire-cdev`) that replays the observed start-up, then status
reads, then a single scan. Status reads first; motion only after a capture shows the exact sequence.
Compare received data byte-for-byte with what the Fuji software received in Phase 2.

Gate: one frame received on the new host that matches the original system's data for the same frame.

### Phase 4: image pipeline
- If the box sends rendered RGB: write the RAW/INF-compatible output and stop. Done.
- If the PC renders: port the decompiled pipeline, then diff against the Phase 0 reference scans until
  the error is within JPEG noise.
- In both cases, also record the un-rendered data if the box can send it: a linear, pixel-shift-merged
  scan is valuable for people who want their own inversion.

### Phase 5: product
Carrier control (NC100AY, MFC10AY), queue, export, UI. Whether this lives in Flexdrum, open-frontier or a
new tool is a decision for later; the protocol and pipeline crates should be standalone either way.

## 5. Division of labour

| You | Me (Claude) |
|---|---|
| Physical access, disk imaging, photos, cabling | Ghidra decompile reading and protocol write-ups |
| Running captures and test scans | Capture parsers, diff and replay tools |
| Approving every step that could move hardware | Rust `firewire-cdev` client and image pipeline |
| Buying a TI-chipset PCIe 1394 card and a Linux host | Comparing outputs against reference scans |
| Contacting open-frontier / prototype authors | Keeping docs tagged known / reported / inferred |

I cannot touch the hardware or see the bus live; every hardware step goes through you, and anything I
infer from a binary needs a capture to confirm it before we act on it.

## 6. Risks
- The image box may need per-machine calibration uploaded at start-up; losing the Toshiba disk before
  Phase 0 could make this unrecoverable. Image the disk first.
- Some DSP work could depend on licensed Fuji code we can study but not redistribute; keep the project
  to protocol and clean-room descriptions.
- Hardware is 20+ years old; budget for capacitor and power-supply failures independent of this work.

## Sources
- Service manual pages supplied by the user (20.2.1, 20.3.2, 9.2.1)
- https://github.com/brtrombin/open-frontier (README, docs/protocol.md, docs/sources.md, docs/plan-review.md)
- https://sprocket.boutiquefilmlab.com/ (not readable from this session; facts relayed via open-frontier)
- https://www.jackchauvel.com.au/guide-to-virtualising-a-fuji-frontier-sp3000/
- https://www.minilabhelp.com/ (SP-3000 FireWire card and GPA23 threads)
- https://tidbits.com/2025/09/19/support-for-firewire-removed-from-macos-26-tahoe/
