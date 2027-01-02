---
title: Make a scanner profile
description: Make a color profile for your own scanner from the scan of an IT8 target.
section: film
order: 25
elements: target-card
---
A scanner profile tells Flexdrum which color the scanner sees. No two scanners are the same, and their lamps change with time. If you have an IT8.7/1 target, you can make a profile for your own scanner.

The FlexColor conversion and all slides use the scanner profile. Negatives with **Print** or **Flat** do not use it.

Without your own profile, Flexdrum uses the FlexColor profiles for your type of scanner. They come with the [firmware import](help:firmware).

## What you need

- An IT8.7/1 target on slide film. The target has 22 columns and 12 rows of color patches, and a gray scale below them.
- The reference file of the target. The file is a text file with the measured colors. It comes with the target, or from the website of its maker. The number on the target must agree with the file.

## Make the profile

1. Scan the target as a positive. Make sure that the crop contains all the patches and the gray scale.
2. Select the scan. Then select **Scanner > Make Scanner Profile**.
3. Click **Select file...** and select the reference file.
4. Drag the six marks to the centers of patches A1, A22, L1, L22, GS0 and GS23. GS0 is the lightest patch of the gray scale. Zoom in to see more. The arrow keys move the selected mark in small steps.
5. Make sure that each outline is fully inside its patch.
6. Read the color error. Then type a name and click **Save and Use**.

## Read the color error

The card shows Delta E 2000, a number for the difference between two colors. A difference of 1 is almost too small to see. Flexdrum keeps one color patch in four out of the calculation, and uses these patches to measure the error. The card shows the new profile and the profile in use, measured on the same patches.

- If the error is too large, a mark is on the wrong patch or the reference file is for a different target.
- If one patch has a much larger error than the others, look for dust on it.
- If patches are clipped, the scan has no detail in one or more colors there. Their colors are not correct, and they make the profile less accurate.

## One profile for each film

A target is made on one type of film, for example Ektachrome. The profile is for that film. For other films, it is approximate. You can make a profile for each film that you have a target for.

To change the profile, go to **Settings > Color > Scanner profile** and select one from the menu. The files are in the **Profiles/Scanner** folder of the configuration folder.

An export with roll details, a credit, or a link to its scan contains the name and the SHA-256 hash of the scanner profile. Thus you can find which profile the file has.
