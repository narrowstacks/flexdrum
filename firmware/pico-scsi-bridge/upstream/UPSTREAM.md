# The SCSI bus code

The files in this folder are the work of eigenshell. They come from
[flextight-shenanigans](https://github.com/eigenshell/flextight-shenanigans) (Virtual Drum Stack),
commit `7965824bdc3d4ff242206b30fad7f65d5348990e`, under GPL-2.0-or-later.

| File here | File there |
|---|---|
| `sc_pico_scsi.c`, `sc_pico_scsi.h` | `sancho/pico/`, changed as below |
| `sc_pico_scsi_bus.c`, `sc_pico_scsi_gpio.h` | `sancho/pico/`, unchanged |
| `test/test_scsi.c` | `sancho/pico/test/`, unchanged |
| `test/ftest.h` | `libft/test/`, unchanged |

Changed on 2026-12-31, all for one feature: `data_in_progress_or_null` in `sc_pico_scsi_command`.
When it is set, the bus code writes there how many bytes have come in, every 64 bytes. The other core
can then send them over USB while the scanner still sends the rest. With it set, RESTORE POINTERS
after a part of the data is a protocol error, because that part may already be on its way to the
computer. Without it, nothing changes.
