---
title: Settings: Scan
description: What each setting in the Scan pane does.
section: settings
order: 101
---
Go to **Settings > Scan**.

## New documents

- **Holder**
- **Batch**: Flexdrum reads the holder before each job. If the holder changed or is not in the scanner, the batch stops.
- **Default photo engine**: The conversion that new previews and scans start with. Automatic uses Print for negatives and FlexColor for slides. You can change the conversion of each picture in Edit > Film.

## Calibration

- **Every scan**: When this is off, Flexdrum uses the last calibration again, as FlexColor does.
- **Recalibrate after idle**

## Negatives

- **Batch fit**: When this is off, Flexdrum fits all frames of a Print or Flat batch together as one roll, after the batch. If a preview of one picture has only one crop, its scan keeps the fit of the preview. When this is on, each scan gets its own fit. A roll fit that you made on the preview always applies.

## Frame detection

- **After preview**: Flexdrum crops each frame that it finds, ready to scan. If detection is not sure, the preview stays without crops and the status line tells you. Preview and Scan then stops after the preview.
- Flexdrum measures the pictures on the film itself. Thus, a strip can have a different number of pictures, or pictures of a different size, than the name of the holder shows. For example, you can put four 6x4.5 pictures in the 60x60x3 holder.
- **Keep film base**: The film base to keep around each detected frame. A value below zero cuts into the picture.
- **Skew**: Skewed frames are straight in Flexdrum and in its exports. Save for FlexColor keeps them skewed, because FlexColor cannot store the angle.

## Simulator

- **Speed**
