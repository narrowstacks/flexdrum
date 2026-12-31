---
title: Find the best resolution for a film
description: Measure a scan to find the lowest dpi that keeps all its detail.
section: scanning
order: 5
elements: section-resolution
---
Film has a limit. Above a certain resolution, a scan shows more grain, but no more detail of the picture. The scan is then slower and the file is larger, with no gain. **Best resolution** measures one of your scans and tells you where this limit is.

## Measure a scan

1. Scan one frame at the highest resolution. Use a sharp picture that has fine detail and also a plain area, such as sky or a wall. The plain area must be about as light as the detail.
2. Open the scan in **Edit** and click **Info** on the rail of tools.
3. In **Best resolution**, click **Find Best Resolution**.

Flexdrum shows the lowest dpi that keeps all the detail. Use this resolution for the other frames of the same film. If the scan is not in focus, the result is too low. If the scan has a crop, Flexdrum measures only the crop. The measurement does not change the scan.

## Read the result

The chart shows how strong the detail is above the grain. Coarse detail is at the left and fine detail is at the right. The bars with the accent color are the detail that the resolution in the result keeps.

- If the detail goes on to the limit of the scan, a higher dpi can show more.
- If the scan has no plain area that is about as light as the detail, or not sufficient detail, there is no result. Use a different frame.

The result is a guide, not an exact limit. It is more frequently too high than too low. Grain hides faint detail, and your eyes can see a long line below the grain. Movement of the camera and a soft lens also decrease the detail, so a sharper picture on the same film can have a higher result.

We tested the measurement on scans at 3200 dpi from a Flextight 848. We did not test it on scans at 6300 or 8000 dpi.

On the command line, `flexctl resolve` does the same measurement.
