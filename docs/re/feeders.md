# The batch feeder and the slide feeder

How FlexColor finds, moves and scans with the two feeders. **Flexdrum supports neither, and nobody
has run any command here from Flexdrum on a real feeder.** The plan is in
[`../roadmap/batch-feeders.md`](../roadmap/batch-feeders.md).

Sources: FlexColor 4.8.13 (Mac, i386 addresses) and 4.0.3 (Windows, 0x70... addresses), and
Hasselblad's guides for the [batch feeder](https://www.manualslib.com/manual/66535/Hasselblad-848.html)
("BF guide", ManualsLib page numbers) and the
[slide feeder](https://hasselbladrepair.com/wp-content/uploads/2016/12/Slidefeeder.pdf) ("SF guide").
**C** = confirmed from code or data, **I** = inferred. The RF's roll feeder is a different device
and is not covered.

## 1. The two feeders

| | Batch feeder | Slide feeder |
|---|---|---|
| Feeder type (page 0x27, byte 0x0D) | 1 | 2 |
| Slots (`FeederSlots` 0x391b54, 0x7028d020) | 10 | 50 |
| Holds | 10 normal holders, each fitted with a special plastic rail (BF guide p. 4, 14) | 50 mounted 35 mm slides in a removable magazine (SF guide p. 3, 18) |
| What moves into the scanner | the holder in the slot | one slide, pulled into a slide holder that stays in the scanner |
| Holder code | read for each holder, as without a feeder | 0x7716, always frame 44 |
| Models in the guides | 848, 949 (a later edition adds the X5) | 949, X5 |

### Which model takes which

`FeederConnected` 0x391bc6 returns the feeder type only if the model has option bit 4, and
`SlideFeederFrame` 0x391af2 needs option bit 8. The options are at +0x08 in `_kModelProperties`
(0x4fb100). **C**

| Model | Options | Batch feeder | Slide feeder |
|---|---|---|---|
| 848 | 0x07 | yes | no |
| 949 | 0x0F | yes | yes |
| X5 | 0x1F | yes | yes |
| X1 | 0x12 | no | no |
| 646, 2848 | 0x01 | no | no |
| 343, RF | 0x00 | no | no |
| All protocol 1 models | | no | no |

4.0.3 has no option bits here and accepts both feeders on models 5 (848) and 12 (949). The guide and
the model mask of holder code 0x7716 (0x4800, 949 and X5) agree with 4.8.13, so treat a slide
feeder on an 848 as unsupported.

## 2. Commands

All are protocol 2 commands that [`scsi-commands.md`](scsi-commands.md) already lists. The feeder is
**motor 8**; the drum is motor 1. (On the 2848 and Progression, motor 8 replaces the drum for
flatbed frames, which is unrelated. On the 848, 949 and X5 the drum is always motor 1. Flexdrum
sends motor 8 for two drum moves, which is wrong: see the
[plan](../roadmap/batch-feeders.md#fix-first-two-drum-moves-go-to-the-feeders-motor).)

### Move: `E0` (`MoveMotor(motor, pos, opt, p4)` 0x396c62)

`E0 00 oo 08 pp 00 00 00 04 00`, then the LE32 position. **C** for the bytes and the values sent.

| `oo` | Position is | Used for |
|---|---|---|
| 3 | motor steps | tray displacement and alignment |
| 5 | 0 | feeder home |
| 7 | a slot number, 0 to 10 or 50 | load a slot. Slot 0 puts the holder back and loads nothing |

| `pp` | Sent when | Meaning (**I**) |
|---|---|---|
| 0 | normal moves | load or unload |
| 1 | a second or third try at slot 0 | try harder to put the holder back |
| 4 | mounting, maintenance, and the slide feeder's step back (below) | move the magazine without loading |

### Position: `E1` (`CurrentMotorPos(8, flag)` 0x3956ee)

`E1 00 00 00 ff 08 00 00 04 00` returns an LE32: the slot number with `ff` = 1, steps with 0. **C**

### Wait

After each move FlexColor polls `DF` until it returns 0, then checks the sense codes. **C**

### Switches: `E3` register 0x31C (`TestFeederSwitches` 0x3a3d66)

A service test only. FlexColor reads the register and inverts bits 4 and 5. Bits 3 to 6 say whether a
feeder is there and whether the holder and the magazine are home. The exact bits: **I**. For the
slide feeder it first lights LEDs 5 and 6 (`CF`), which light the sensors (**I**).

### Mode page fields

- Page 0x27 (status): 0x0D feeder type.
- Page 0x22 (drum): 0x1F FeederHome, 0x3B SlideFeederLoad, 0x3F SlideFeederLoadOffset
  (0xFFFFFFFF = not set). The service window can write them to the scanner. **Do not copy that.**
- Page 0x24 (gearing): 0x17/0x19 feeder. Only the flatbed path uses it.

### Sense codes

| Code | Meaning | What the SF guide says to check (p. 15) |
|---|---|---|
| 0x0930 | cannot find the magazine position | magazine pressed into the drawer, then feeder home |
| 0x0931 | switch error | not covered |
| 0x0932 | cannot find the frame position | holder straight and in the clasp, drum home, no light shining into the scanner, alignment |

## 3. Loading a slot

`SetFeederPosition(slot)` 0x3a4a0c (0x70281180) is the one function that changes the slot. **C**
except where marked.

1. Wait until the scanner is ready.
2. Slot 0xFF: feeder home (`opt 5`), done.
3. Read the current slot with `E1`. If it is above 0 and below the last slot, remember it as the
   loaded slot.
4. If the wanted slot is loaded already, or nothing is loaded, go to step 6.
5. Put the loaded holder back: slot 0, `opt 7`.
   - Slide feeder: go to step 6.
   - Batch feeder: check that the holder is really gone (section 4), up to 3 times. Between tries,
     send slot 0 again with `pp` = 1. If the value at +0x49C, the
     [firmware version](scanner-lifecycle.md), is below 162, first move to the loaded slot again.
   - Still there after 3 tries: move the drum to `DrumHome + FeederHome` (-122500 if they are not
     set), tell the user to remove the holder by hand, send scan mode 4, and return -2.
6. Move to the wanted slot (`MoveFeederMotorToSlot` 0x3a48c6). When the slide feeder goes
   **backwards**, it first goes to the slot before the wanted one with `pp` = 4 (and to home for
   slot 1), so that it always arrives from the same side.

A sense error on the way returns -1. The last slot is a special case in step 3 (`<`, not `<=`);
whether that is a bug or deliberate is unknown.

FlexColor calls it (through `CheckFeederPosition` 0x3a505e, with the image's own slot) before it
reads a holder code, finds crops, calibrates, or prepares a preview or scan. So the slot is a
property of the image, and any action loads the right holder first.

## 4. Is the holder gone?

`FrameUnmounted` 0x3a144e looks for the holder with the CCD, because the feeder cannot tell. **C**

- Drum home, scan mode 2, read one line.
- Compare the light around the centre with the light at 1.5, 2.2 and 5.5 cm to each side.
- If it is not clear, move the drum 1000 steps and read again, up to 5 reads.

`VerifyUnmount` 0x3a4650 and `SlideUnmounted` 0x3b5c9e do similar work, but nothing in 4.8.13 calls
them directly.

## 5. Holders do not land in the same place

A holder that the feeder loads can sit further in or out than one put in by hand. Before each final
scan with a feeder, FlexColor measures this (`FindDrumStartOffset` 0x3a1b66). **C**

1. Set the optics as for a holder read.
2. Move the drum in steps of 2500, up to about 5000, until the code strip shows. Then move in steps
   of 200, up to 10000, to its edge (`FrameIDEdgePosition` 0x3a18e2).
3. If the edge is between 1 and 9999, `offset = edge - 2835` steps. Add it to the drum start position
   of the scan.

Previews do not do this. A crop drawn on the preview can therefore be off by the offset in the scan
(**I**).

## 6. When the holder goes back

- `StopScan` 0x3a4d1a loads slot 0 after a final scan, but not after a preview.
- A 3F scan of several pictures on one holder sets a flag (+0x458) that keeps the holder in until the
  last picture.
- At the end of a batch, slot 0 again.

## 7. Batch scanning

### Several slots to 3F

`CCaptureFlow`, near 0x294d00. The Scan 3F window has From Position and To Position (0 = last slot),
and a check box that limits the run to the current slot. For each slot: **C**

1. Set the image's slot and load it. A failure ends the run.
2. Read the holder code, find the crops, and scan each picture.
3. Look at the result:

| Result | Batch feeder | Slide feeder |
|---|---|---|
| Canceled | ends the run | ends the run |
| No holder | ends the run | ends the run |
| No picture in the slot | logged | skipped. A second empty slot in a row ends the run |
| Any other error | logged with the slot number, run continues | same |

The batch feeder turns automatic holder recognition on for the run, and the slide feeder turns it
off. The SF guide states the empty slot rule for users: leave two empty slots between batches,
and single empty slots are ignored (p. 10).

### Previewing one slot at a time

The Batch Scan window has a Position field with Unload and Home buttons (SF guide p. 14). The user
sets the position, previews, and adds the image to the list. Each list entry keeps its slot.

The slot is stored with the image settings as `FeederPosition` (default 1), so 3F files have it
([`3f-format.md`](3f-format.md)). Flexdrum already reads and writes the key, always as 1 for its own
scans.

## 8. What a connected feeder changes elsewhere

All **C** unless marked.

- **Frames**: with a slide feeder only frame 44 is allowed (`FrameAllowed` 0x393676,
  `GetDefaultFrame` 0x2dbc04). Without one, frame 44 is refused (`CheckFrameLegality` 0x391c0c).
- **Slide table**: the slide position check runs only without a feeder.
- **Scan button** (X1, X5): off, and no polling.
- **Secure for transport**: refused until the feeder is unmounted (0x396d24).
- **Focus calibration**: the menu command is off.
- **Autofocus**: the SF guide says to always use it for slides, because mounts differ in thickness
  (p. 14).
- **Usage log**: the scanner counts feeder scans itself (page 0x30). Service is due after 15,000 of
  them instead of 25,000. Flexdrum shows this already.

## 9. Mounting and unmounting

**Both guides say never to attach or detach a feeder while the scanner is on**, and always to use
the guided procedure, because it puts the drum and magazine in a safe position first. That
position matters: a wrong one can damage the scanner or the feeder.

`TFeederMountingWindow` 0xa18a8 and `TFeederMaintenanceWindow` 0x9fc3e. **C**

| Step | Mount | Unmount |
|---|---|---|
| 1 | user removes any holder | batch: feeder home. Slide: slot 28, `pp` = 4 |
| 2 | drum home (`E0`, motor 1, `opt 5`) | slide only: user opens the drawer, drum to `DrumHome - 110000`, user takes the slide holder out |
| 3 | power down: `E4` with payload `07 03 00 01` | drum to `DrumHome - 35000`, then the same power down |
| 4 | user attaches the feeder, turns the power on | user detaches the feeder, turns the power on |
| 5 | FlexColor reconnects and reads the feeder type | |
| 6 | slide only: slot 6 with `pp` = 4, drum to `DrumHome - 110000`, user puts the slide holder in, drum and feeder home | |

So the feeder type cannot change without a reconnect. LEDs 3 and 4 show the user where to work.

Alignment (batch feeder): motor 8 to 50000 steps, drum to `DrumHome - 110000`, and the user centres
the feeder with a tool. The feeder test loads slots 1 to 10 in turn and shows how far each holder is
from the expected edge (section 5).

## 10. Open questions

Each needs a real feeder, or a trace of FlexColor with one:

1. What `pp` = 1 and 4 do, and whether `opt 7` with slot 0 is safe with nothing loaded.
2. What the scanner reports for an empty batch feeder slot: a sense code, or only a holder read that
   finds nothing.
3. How large the offset in section 5 is in practice, and whether previews need it too.
4. The bits of register 0x31C.
5. How long a slot change takes, and what happens if it is interrupted (cancel, lost connection,
   power loss) with a holder half way.
6. Whether STOP after a holder read, which returns the holder on an 848 without a feeder, works
   when a feeder loaded it.
7. What `E1` returns after power-on with a holder still in the scanner.

A trace of these four, made with `tools/re/scsiscan-trace` on Windows, would answer most of it:
connect with a feeder mounted, preview slot 2, scan 3F from slot 1 to 3 with slot 3 empty, and Unload.
