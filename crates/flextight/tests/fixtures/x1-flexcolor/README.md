# FlexColor on a real Flextight X1

SCSI recordings of FlexColor 4.8.13 driving a real Flextight X1 (firmware R185), from
[X1-Scan-ARM](https://github.com/balyves/X1-Scan-ARM) by BBH Solutions Visuelles Sàrl, commit
`999768588749927b9fbb2b70107fe97ea9067a31`. MIT license: see [LICENSE](LICENSE) in this folder. The
files are unchanged copies of the ones in its `tests/fixtures/`, whose README describes them.

| File | What it holds |
|---|---|
| `preview-sequence.json` | every command of one preview, with the scanner's pages |
| `scan-windows-2026-11-18.json`, `scan-windows-2026-11-19.json` | the SET WINDOW, mode and scan commands of previews and scans with eight holders |
| `holder-code-lines.json` | the raw sensor line that shows each holder's code |

The project replaced the scanner's serial number, and the files hold no picture.

`tests/recorded_x1.rs` compares them with what the driver works out for an X1. They show what
FlexColor sends. They do not show that Flexdrum has scanned with an X1, which nobody has tried.
