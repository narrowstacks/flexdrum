# Pico SCSI bridge

Firmware that turns a Raspberry Pi Pico 2 and a BlueSCSI v2 Desktop board into a USB to SCSI adapter
for one program at a time. The computer sends a SCSI command over USB, the Pico runs it on the bus, and the
data, status and sense come back. It is meant for the Flextight scanners that have only SCSI.

**Status: not tried on real hardware yet.** It builds, and its tests pass against a simulated device.
Flexdrum can't use it yet.

## Credit

The part that drives the SCSI bus is by eigenshell, from
[flextight-shenanigans](https://github.com/eigenshell/flextight-shenanigans), which runs whole scans on the
Pico with its own web page. [upstream/UPSTREAM.md](upstream/UPSTREAM.md) lists the files and the one change to
them.

## License

GPL-2.0-or-later, as the bus code: see [LICENSE](LICENSE). This folder stands alone. It uses nothing
from the rest of Flexdrum, and no MIT crate may take code from it.

## Hardware

- A BlueSCSI v2 **Desktop** board. It must be able to act as the computer on the bus (initiator mode).
- A Pico 2 or Pico 2 W. The radio is not used. The image does not run on a first generation Pico.

## Build and flash

It needs CMake, the Arm GNU toolchain (`arm-none-eabi-gcc`) and the
[pico-sdk](https://github.com/raspberrypi/pico-sdk) 2.2.0 with its `lib/tinyusb` submodule.

    cmake -S . -B build -DPICO_SDK_PATH=<the pico-sdk>
    cmake --build build

Hold BOOTSEL while you plug in the Pico, and copy `build/pico_scsi_bridge.uf2` to the drive that appears.

## First try with a scanner

    pip install pyusb
    python3 host/pico_scsi_bridge.py info
    python3 host/pico_scsi_bridge.py find

`find` sends only INQUIRY, which moves nothing. The scanner should show up with its name at one of the IDs.
On Linux, run it with `sudo` or add a udev rule for USB device `1209:0001`.

## Tests

    make -C test test        # needs pytest
    make -C test sanitize

They run the bridge, eigenshell's bus code and the Python client together against a simulated device, plus
eigenshell's own tests of the bus code.

## Known limits

- **Speed is not measured.** A Flextight Photo sends about 506 KB/s, and USB full speed carries about
  1 MB/s at best. The bridge sends data on while the scanner still sends it, to use as much of that as it can.
- **The bus can lock up in the middle of a line.** eigenshell saw this on a Precision II. Their fixes are
  in the code here, but they now also use a patched microcode file, so nobody knows yet if the fixes are
  enough with the original one. The bridge reports a held bus, and tries to free it before the next command.
- **No bus reset.** The board can't drive that line in this mode. If the scanner waits for data that
  never came, turn it off and on.
- **After a short reply, wait before you ask again.** eigenshell's program waits 1 to 25 ms between
  reads when the scanner has no line ready. The bridge does not do this for you.
- **The USB number `1209:0001` is for private tests.** A release needs its own.

[PROTOCOL.md](PROTOCOL.md) describes the USB protocol.
