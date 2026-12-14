---
title: Settings: Scan
description: What each setting in the Scan pane does.
section: settings
order: 101
---
Go to **Settings > Scan**.

## New documents

- **Holder**
- **Batch**: Flexdrum reads the holder before each job. If the holder changed or is not in the scanner, the batch stops. FlexColor does not do this check.
- **Film type**
- **Negative conversion**: Positives always use the FlexColor conversion.

## Calibration

- **Every scan**: When this is off, Flexdrum uses the last calibration again, as FlexColor does.
- **Recalibrate after idle**

## Simulator

- **Speed**

## Negatives

- **Batch fit**: When this is off, Flexdrum fits one roll to all frames of a Print or Flat batch after the batch. A roll fit that you made on the preview always applies.

## Frame detection

- **After preview**: Flexdrum crops each frame that it finds, ready to scan. If detection is not sure, the preview stays without crops and the status line tells you.
- **Keep film base**: The film base to keep around each detected frame. A value below zero cuts into the picture.
- **Skew**: Flexdrum 3F and TIFF files are straight. Save for FlexColor keeps the box without the turn.
