# The USB protocol, version 1

The bridge is a full speed USB device with one vendor interface: bulk OUT endpoint `0x01`, bulk IN
endpoint `0x81`, 64 byte packets. Find it by the product name `Pico SCSI bridge`, and not only by its
USB number, which is a shared test number for now. Windows loads its own WinUSB driver for it.

It is not a USB storage device, although that class also carries SCSI commands: a computer sends
commands of its own to storage devices, and a scanner must get only the ones its program chose.

All numbers are little-endian. One request runs at a time.

## Request (OUT)

A 40 byte header, then the data if the command sends any.

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `FSB1` |
| 4 | 4 | tag: any number, comes back in the answer |
| 8 | 4 | data length in bytes, at most what info says |
| 12 | 4 | timeout in ms, at most 3600000. 0 means 30 s |
| 16 | 1 | 1 = SCSI command, 2 = info |
| 17 | 1 | SCSI ID, 0 to 6 (the bridge is 7) |
| 18 | 1 | 0 = no data, 1 = data in, 2 = data out |
| 19 | 1 | CDB length, 1 to 16 |
| 20 | 1 | bit 0: check the parity of what the device sends |
| 21 | 3 | 0 |
| 24 | 16 | CDB |

For info, only the first 4 bytes, the tag and byte 16 matter.

## Answer (IN)

A stream of chunks. Each has an 8 byte header: kind (1 byte), 0 (1 byte), length of the rest (2
bytes), tag (4 bytes). Packets and chunks do not line up, so read the stream as bytes. Every answer ends
with a short packet.

**Kind 1, data.** A part of the data in, in order. It comes while the device still sends, so it can
turn out to be bad: only the status says if the command worked.

**Kind 2, status.** Always the last chunk of a command, 52 bytes:

| Offset | Size | Field |
|---|---|---|
| 0 | 1 | outcome, see below |
| 1 | 1 | SCSI status, `FF` if there was none |
| 2 | 1 | last message byte, `FF` if there was none |
| 3 | 1 | sense length, 0 to 32 |
| 4 | 4 | data bytes moved |
| 8 | 4 | time on the bus in µs |
| 12 | 4 | bus lines still asserted at the end (`SC_PICO_SCSI_LINE_...`) |
| 16 | 1 | the bus before the command: 0 free, 1 freed by the bridge, 2 the device waits for data, 3 stays busy |
| 17 | 1 | the SCSI status that came while it was freed |
| 18 | 1 | the phases seen while it was freed, one bit each |
| 19 | 1 | 0 |
| 20 | 32 | sense data |

| Outcome | Meaning |
|---|---|
| 0 | The command ran. Look at the SCSI status |
| 1 | No device answered at this ID |
| 2 | Timeout, or the bus was not free |
| 3 | Bad parity |
| 4 | The device moved more data than the request asked for |
| 5 | The device broke the bus protocol |
| 6 | Bad request |
| 128 | Not a request header. The bridge ignores everything until a reset |

After CHECK CONDITION the bridge sends REQUEST SENSE itself, so the sense data is in the same answer.

**Kind 3, info**, 36 bytes: protocol version (4), most data bytes per command (4), longest timeout in ms
(4), firmware version (24, padded with 0).

## Reset

Control request `bmRequestType` `41`, `bRequest` 1, no data. The bridge forgets the request that is under
way. Then read the IN endpoint until nothing comes for 100 ms. Do this when a program opens the bridge, and
after any answer that makes no sense.

A SCSI command that already runs is not stopped, because there is no safe way to stop a scanner in the
middle of a line. The bridge takes the next request when the bus is done.

## How long to wait

A command can take up to its timeout twice (once to free the bus, once to run), 10 s to recover from a
timeout, and about 16 s for REQUEST SENSE. So wait at least twice the timeout plus 30 s for the next bytes.

After a refused request that announced data out, the bridge also waits for a reset (outcome 6).
