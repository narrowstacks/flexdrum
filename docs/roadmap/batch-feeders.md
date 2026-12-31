# Batch feeder and slide feeder

Status: Proposed for 0.3.0 ([#954](https://github.com/narrowstacks/flexdrum/issues/954)) | Size: L | Group: Scanning and hardware
Depends on: a tester with a feeder, hardware-bring-up-848, batch-queue

## Goal

Load the feeder, choose a range of slots, and let Flexdrum scan all of them unattended to raw 3F.
The batch feeder (10 holders; 848, 949, X5) comes first. The slide feeder (50 slides; 949, X5)
follows.

## Background

- [`../re/feeders.md`](../re/feeders.md) has the commands, FlexColor's behavior and the open
  questions. FlexColor's code is clear about what it sends, but nothing has been tried on hardware.
- Only the 848 of these models has run with Flexdrum. The 949 and X5 run in their simulators only,
  so the slide feeder needs a tester for the scanner and for the feeder.

What exists:

| Part | Today |
|---|---|
| Feeder type | parsed (`pages.rs`), written to state dumps, not shown |
| Motor and position commands | `cdb.rs` `move_motor`, `motor_position`. Motor 8 is sent by mistake for two drum moves (below) |
| Sense codes 0x0930 to 0x0932 | done, with what to do |
| Feeder scan counts, service interval | done |
| `FeederPosition` in 3F | read and written, always 1 |
| Holder read before a job | done (holder check) |
| Slide feeder frame 44 | left out of `frames.rs` |
| Simulator | no feeder |

With a feeder attached, Flexdrum does not know about it: it loads nothing and expects a holder put
in by hand.

### Fix first: two drum moves go to the feeder's motor

`scanner.rs` sends motor 8 for two moves that are drum moves (motor 1) in FlexColor:

- the drum home move before a second dark read (`move_motor(8, 5, 0)`)
- the 2500-step moves between tries at the holder code (`move_motor(8, 3, 0)`)

The comments say that motor 1 is 8 on the 848. FlexColor's `MoveMotor` (0x396c62) swaps 1 for 8 only
for flatbed frames on base 2 models (2848, Progression), and the 848 is base 0. So:

- **Without a feeder** these moves probably do nothing on the 848, and the holder code tries all read
  the same place (**inferred**; no recording has either move). This also matters for
  [`holder-detection-verification.md`](holder-detection-verification.md).
- **With a feeder** they would move the feeder's motor to a drum position. Nobody must connect a
  feeder to a scanner that Flexdrum controls before this is fixed.

## Implementation ideas

In order, after the motor fix above. Each step can be its own PR, and steps 1 to 5 need no hardware
to build.

1. **Detect.** Add a `Feeder` type (none, batch, slide) with its slots, from the status page and a
   per-model table. Show it in Settings > Connect and `flexctl info`. Refuse a slide feeder on an
   848.
2. **Simulate.** A feeder in `sim.rs`: a holder or nothing per slot, motor 8 for `E0` and `E1`,
   moves that take time, and faults (holder does not go back, 0x0930, 0x0932).
3. **Load a slot.** One driver function that ports `SetFeederPosition`, with the check that the
   holder is gone and the slide feeder's step back. Every holder read, preview, calibration and scan
   goes through it. `E0` must never be repeated blindly after a transport error (`retry.rs` already
   excludes it): read the position with `E1` first.
4. **Measure the offset.** Port `FindDrumStartOffset`. Unlike FlexColor, consider measuring once per
   loaded holder and using it for the preview too, so that crops match.
5. **`flexctl`.** `--slot N`, a range for batches, and unload. This is the first thing a tester runs.
6. **Jobs and network.** Add the slot to `ScanJob` and to the remote wire format, with the version
   check for older hosts. Group jobs by slot, so that each holder loads once.
7. **App.** A Feeder section only when a feeder is connected: slot field, Unload, and From and To for
   a run. Show the slot in the queue, the log and the file name tokens. Save it as `FeederPosition`.
8. **Slide feeder.** Frame 44, no holder recognition, autofocus always on, and the empty slot rule.
9. **Mount and unmount guide.** See the decisions below.

### Suggested scope for 0.3.0

Steps 1 to 7 for the batch feeder. Steps 8 and 9 only if a tester with that hardware appears.

### Batch rules

Follow FlexColor, except where it stops too early:

- An error in one slot is logged with its number, and the run continues.
- A holder that does not go back stops the whole run at once. Never load another holder.
- FlexColor ends a batch feeder run at the first empty slot. With a range that the user chose,
  skipping it and going on is more useful, if the hardware reports an empty slot cleanly.
- The holder check ("holder changed" stops the batch) must compare per slot, because a change of
  holder is normal here.
- Put the last holder back at the end, after a cancel, and before quitting.

## Decisions for the owner

1. **Mounting**: a full guide in the app moves the drum to positions that nobody has checked, but the
   manuals say to always use a guided procedure. Suggestion for 0.3.0: tell users to mount and
   unmount with FlexColor, and build the guide after a tester has checked the positions.
2. **Empty slots**: skip them (suggested), or stop like FlexColor.
3. **Release rule**: ship the batch feeder as "not tested on hardware", or hold it back until
   somebody has run it. Suggestion: hold back the app part, and ship `flexctl` for testers.

## Open questions and risks

- **Mechanical damage.** This is the first feature where a wrong command can jam or drop a holder.
  Stop on any unexpected answer, never retry a move without reading the position, and keep the
  first hardware session short, with someone at the power switch.
- **Cancel and lost connections** in the middle of a slot change. The reconnect path sends STOP,
  and what that does with a feeder is unknown.
- **Film lost inside.** If the holder stays in, tell the user which slot it belongs to.
- **Unattended runs**: disk space for 10 holders must be checked before the start.
- The questions in [`feeders.md`](../re/feeders.md), section 10.

## How to test

- A driver test that no command goes to motor 8 while no feeder is connected.
- Driver tests against the simulator: load, change, unload, same slot twice, each fault, cancel at
  every stage, a transport error in the middle of a move.
- An offscreen UI test: three slots, the second empty, the third with a fault.
- Hardware, in this order: read the status page; read the position; load and unload slot 1 with an
  empty holder; all 10 slots; one preview; one scan; a run of three; cancel; a pulled cable.
- Best before any of this: a SCSI trace of FlexColor with a feeder, to compare with the driver's
  commands.

## Acceptance criteria

- In the simulator, 10 slots scan unattended to raw 3F. An empty slot and a failed scan do not stop
  the rest, and a holder that does not go back stops everything with a clear message.
- Each 3F has the right `FeederPosition`, and the queue and log show the slot.
- Without a feeder, the commands sent to the scanner do not change.
- The app and docs claim batch feeder support only for the models somebody has tested.
