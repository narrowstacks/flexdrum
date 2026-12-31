---
title: Scan, Library and Edit
description: The three modes of the Flexdrum window, and how scans continue in the background.
section: scanning
order: 5
elements: mode-scan, library, mode-edit, job-pill, stack-unstack, lib-folders, lib-locate, lib-remove
---
The tabs at the left of the toolbar change the mode of the window. Each mode shows only the tools for its work.

- **Scan** (Cmd+1 on a Mac, Ctrl+1 on Windows and Linux): the holder, the preview, the crops and the scan settings. The **Film** section sets the film type before the scan. The filmstrip shows only the previews and scans that you made since you started Flexdrum. Files that you open from the disk or the Library show only in **Edit**.
- **Library** (Cmd+2 or Ctrl+2): all the scans in your library. Search, filter, rate and open them. To make the thumbnails smaller or larger, click the minus and plus buttons above them. You can also press Cmd+minus and Cmd+plus on a Mac, or Ctrl+minus and Ctrl+plus on Windows and Linux. Flexdrum keeps the size. To change the order of the scans, use the menu above the thumbnails. The panel at the right shows the selected scan, with the full path of its file. Click **Show in Finder** (**Show in folder** on Windows and Linux) to find the file, or **Copy Path** to put the path on the clipboard. Times from today and yesterday show as **Today** or **Yesterday** with the clock time. At the bottom of the left panel, **Contact sheet...** (also **File > Contact Sheet...**) puts small pictures of all the scans shown on a PDF or JPEG page. The **Archive** line below it shows how many files are correct. A green check means that all files were checked and are correct. A red cross means that there are problems. Click it to check the files and to add backup folders.
- **Edit** (Cmd+3 or Ctrl+3): the viewer with the [tools](help:develop) that change the picture. In **Edit**, the crops of a preview show only as thin lines. Click a crop to show its histogram. To add, move or remove a crop of a preview, go to **Scan**. To crop a finished scan, use the crop button in the viewer's bar ([The viewer](help:viewer)). **Reset Crops** and **Reset Everything** under the tools also remove the crops. If no picture is open, Edit shows **Go to Library** and **Open...**. The filmstrip shows the previews and the other open files first, then the scans of the Library in the Library order. Click a Library scan in the filmstrip to open it. The scan stays in its position in the filmstrip. **Info** on the rail of tools shows **Scan details** (the scanner, its firmware, the resolution and the calibration of the scan) and **Roll**. Flexdrum keeps each section open or closed as you set it. When you open an export that has a link to its scan, **Info** shows the link and **Update Export**.

To give a rating, press 1 to 5. Press 0 to remove the rating. In **Library**, the keys rate the selected scans. In **Edit**, they rate the selected pictures that are in the library. The **Image > Rating** menu has the same commands.

You can also select a mode in the **View** menu. When you open a file or a Library scan, Flexdrum goes to **Edit**.

## Scans continue in the background

A preview or a scan continues when you go to **Library** or **Edit**. While it runs, a small indicator in the toolbar shows the progress, for example "Scan 2 of 6". Click it to go back to **Scan**. If a scan fails, the indicator shows the number of failed scans.

The scan shows only in **Scan**. In **Edit**, the viewer continues to show the picture that you selected, and a new preview does not change your selection. When you change modes, a preview stays selected in **Scan** and a file that you opened stays selected in **Edit**. A scan that you select in **Scan** stays selected when you go to **Edit**.

## Virtual copies in stacks

In **Library**, the virtual copies of a scan stay under the scan as a stack. A stack shows paper edges and the number of copies.

1. Click a stack to open it. The scan and its copies show above the grid.
2. Click a scan to show its details. Double-click a scan to open it in **Edit**.
3. Click **Show in grid** to show the copies as separate scans in the grid until you restart Flexdrum.
4. Push Esc, click **Close** or click outside the stack to close it.

A stack opens with a short animation. To stop all animations in Flexdrum, set **Settings > Application > Animations** to off. Flexdrum also stops them when your system is set to reduce motion.

## New, moved and missing files

Flexdrum follows the folders that you import with **Import...**, and the folders in them. On Windows and Linux, **Import...** selects files. Click the folder button next to it to import a folder. **Folders** in the left panel shows the list.

- A new 3F file in a followed folder joins the Library a few seconds after the copy or the scan is complete. New TIFF files do not join, because exports are also TIFF files. To add TIFF scans, use **Import...**.
- When you rename or move a scan in the followed folders, the scan keeps its edits, rating and snapshots.
- A copy of a scan that is already in the Library does not join. Files in a backup folder and 3F files that you save from an open scan do not join.
- When Flexdrum starts, it finds the changes that you made while it was closed.

Some network drives do not report the changes that other computers make. Flexdrum finds these changes when it starts again.

On Windows, close Flexdrum before you remove a drive with a followed folder. Windows can say that the drive is in use.

To stop this for a folder, click **Folders**, then click **Remove** next to the folder. Its scans stay in the Library.

If Flexdrum cannot find the file of a scan, the scan shows **MISSING**. To see all these scans, click **Missing files only**.

1. Select the scan, then click **Locate...** in the panel at the right.
2. Select the file at its new place. The file must have the same picture.
3. Flexdrum also finds the other missing files that moved with this file.

If you do not know where the files are, click **Find moved files...** and select a folder to search.

To remove scans from the Library, select them and click **Remove from library...**. The files stay on the disk, but the library deletes the edits, the ratings, the snapshots and the virtual copies. The scans do not join again automatically. To add them again, use **Import...** or open the file.

## Sort the scans

The menu above the thumbnails in **Library** shows the order of the scans. Click it to select a different order:

- **Roll and frame**: the newest roll first, and its frames in sequence.
- **Newest scan first** or **Oldest scan first**: by the date and time of the scan.
- **File name**: a number in a name counts as a number, so "scan 2" comes before "scan 10".
- **Highest rating first**: the scans with the most stars first.

The filmstrip in **Edit** and the contact sheet use the same order. A stack goes to the position of its scan. Flexdrum keeps the order.

## Select scans with the keyboard

In **Library**, the arrow keys select the next scan in that direction, and the grid scrolls to it.

- Hold Shift and press an arrow key to select a range of scans.
- Press Home to go to the first scan, or End to go to the last scan.
- Press Cmd+A on a Mac, or Ctrl+A on Windows and Linux, to select all the scans that the grid shows.
- Press Enter to open the selected scan in **Edit**. If the selected scan is a stack, Enter opens the stack.

If you type in the search field, click a scan first. Then the keys go to the grid.

## Use the right-click menu

In **Library**, right-click a scan to open a menu for it. You can open, rate, flag or reject the scan and make a virtual copy. **Export...** exports the scan with its current edits, and you do not have to open it first ([Export and presets](help:export-presets)). You can also show the file, copy its path or remove the scan from the library. If the scan has virtual copies, **Open Stack** shows them. If its file is missing, **Locate...** lets you select the file at its new place.

If you selected more than one scan, right-click one of them to use the menu on all of them. This menu has only **Survey**, the ratings, the flags, **Export...** and **Remove from Library...**.

## Flag and reject scans

In **Library**, a flag shows which scans to keep and which not to keep. Select one or more scans, then press P to flag them, X to reject them or U to remove the flag. The **Image** menu has the same commands. A rejected scan shows dark in the grid. To show only the flagged scans or only the rejected scans, use **Flag** in the sidebar.

X rejects a scan only in **Library** and in a survey. In **Scan** and **Edit**, X changes the orientation of the crop.

## Check the archive and restore a damaged scan

A disk can damage a file and give no warning. Flexdrum can find the damage, because the library has a record of each file.

1. In **Library**, click the **Archive** line at the bottom of the left panel.
2. Click **Add backup folder...** and select a folder that has copies of your scans.
3. Click **Check all files**. Flexdrum reads each file and compares it with the record. The list shows the files with problems.

When a backup folder is not available, for example because its disk is not connected, the status bar shows the name of the folder. Connect the disk and check again. The number of backup copies includes the copies that Flexdrum found there before.

To show only these scans in the grid, click **Problems only**. The filter shows files that are missing, damaged or changed by another application.

If a damaged or changed file has a good backup copy, you can restore it:

1. If the scan is open in **Edit**, close it.
2. Click the restore button next to the file in the list. You can also select the scan and click **Restore from Backup...** in the panel at the right.
3. Look at the file and the backup copy in the window, then click **Restore**.

Flexdrum checks the copy before and after it writes the file. If the copy is not good, your file does not change. The old file stays in the same folder, with `.before-restore` at the end of its name. When you are sure that the restored scan is correct, you can delete the old file.

If you changed a file with another application and want to keep the change, click the check mark next to the file instead. After that, Flexdrum cannot restore the old version from a backup.

## Compare scans side by side

A survey shows 2 to 4 scans side by side at the same size. Use it to compare the frames of a roll or the virtual copies of a scan.

1. In **Library**, click the first scan. Then hold Cmd on a Mac, or Ctrl on Windows and Linux, and click each of the other scans. To select a range of scans, hold Shift and click the last scan.
2. Press N, or click **Survey** above the thumbnails. The **View** menu has the same command.
3. Click a scan to put the outline around it. The arrow keys also move the outline.
4. Press 1 to 5 to rate the scan with the outline. Press P to flag it, X to reject it or U to remove the flag. A rejected scan becomes darker.
5. Press N or Esc to go back.

Double-click a scan to open it in **Edit**. In **Edit**, select 2 to 4 open pictures in the filmstrip in the same way, then press N. The survey shows only the pictures that are in the library.

When more than one scan is selected in **Library**, the rating keys and the flag keys change all of them.
