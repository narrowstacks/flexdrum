---
title: Settings: Developer
description: What each setting in the Developer pane does.
section: settings
order: 109
---
Go to **Settings > Developer**.

## Performance

- **Overlay**: Shows the frame rate and the frame times of the viewer, in its top-left corner. Full also shows tiles, GPU images, memory and background jobs.
- **Slow frames**

## Viewer

- **Tiles**: A tile is white when it is ready and red while it renders. Tiles show only when you zoom in past the resolution of the view.
- **Redraws**

## Log

- **Level**: The log always keeps errors and warnings. If Flexdrum closes because of an error in its code, the log usually shows where the error occurred. Debug and Trace make the file large quickly. At 5 MB, the log starts a new file.
- **Detail for**: An area that is off keeps only warnings and errors.
- **SCSI**: The log gets one line for each command, with the length of the reply. The log never keeps image lines.
- **File**

## Bug reports

- **Privacy**
- **Diagnostics**: Diagnostics contain the version, the system, the scanner, the main settings and the recent log. The bundle also contains the settings file and all the logs. Diagnostics contain no image data.
- **Scanner state**: When a scanner connects, Flexdrum reads its calibration and settings pages. Flexdrum never writes them. When the pages change, Flexdrum keeps a copy, with one folder for each serial number. For a first connection, record a full session with `flexctl bringup run` and send it with your bug report.
- **Recording**: Flexdrum writes each command to the scanner and each reply to a folder, for a developer who looks into a problem. A change of this setting starts with the next connection: to stop a recording, disconnect the scanner. A recording of a preview is about 75 MB, and a recording of a scan is about as large as its 3F file. A recording contains the pictures and the serial number of the scanner. The setting goes off when you quit Flexdrum.
