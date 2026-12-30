# Changelog

All notable changes to Flexdrum. Versions follow [Semantic Versioning](https://semver.org).

## [Unreleased]

### Changed

- Double-click a slider in Edit to set it back to its start value. Slider handles no longer touch the names next to them, such as **Shadow depth** ([#912](https://github.com/narrowstacks/flexdrum/pull/912)).
- When a preview of a negative has only one crop, with **Print** or **Flat**, its scan keeps the automatic color fit of the preview. Before, it got a new fit from the crop alone and could look cooler or darker than the preview ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- Text across the app is shorter and clearer. Warnings about files, exports and linked scans say what you can lose, and errors say what to do next ([#858](https://github.com/narrowstacks/flexdrum/pull/858)).
- `flexctl inspect` now reads only the file information and the previews it needs, so it can check large 3F files faster ([#577](https://github.com/narrowstacks/flexdrum/issues/577)).
- **Auto** and a change of conversion keep a scan on its roll. After **Auto**, select **Use roll fit** to go back to the fit of the roll. With one scan marked, **Fit roll** now uses all open scans of its roll ([#578](https://github.com/narrowstacks/flexdrum/issues/578)).
- The **Flat positive** export preset and `flexctl --flat` now also give slides a flat picture with no clipping. Before, slides went out as developed ([#315](https://github.com/narrowstacks/flexdrum/issues/315)).
- **Auto** dust removal keeps small real things that it used to erase, such as stage lights, lamps, reflections, microphone stands and cables, and it finds more long fibers ([#219](https://github.com/narrowstacks/flexdrum/issues/219)).
- The histogram behind the curve stays the same while you change the curve, so you always see the original tones. Drag the two end points to set the black point and the white point ([#822](https://github.com/narrowstacks/flexdrum/pull/822)).
- Click a curve point and press the arrow keys to move it, with Shift for bigger steps. **Save** below the curve keeps the curves alone as a setup, to apply them to other pictures ([#211](https://github.com/narrowstacks/flexdrum/issues/211)).
- The smaller, less sharp picture that shows while you move a slider has no dust repair now, so fine detail no longer goes away and comes back. You can see dust in it until you release the slider ([#823](https://github.com/narrowstacks/flexdrum/pull/823)).
- After you click **Auto**, the button shows a check mark until the next change. A new preview already has the automatic fit, so **Auto** does not change it, and Flexdrum now says so ([#818](https://github.com/narrowstacks/flexdrum/pull/818)).
- A Library with many scans scrolls more smoothly, and the picture follows the sliders faster for pictures that use **Print** or **Flat**. The pictures look the same as before ([#815](https://github.com/narrowstacks/flexdrum/pull/815)).
- The preview of a film strip shows from left to right, so its frames are much larger on the screen. **Strip** in the viewer's bar changes it back to **Vertical**. The crops and the files stay as they were ([#751](https://github.com/narrowstacks/flexdrum/issues/751)).
- In Scan, the holder and the resolution stay at the top of the panel and do not scroll. **Film**, **Crops** and **Roll** come next, above the other scan options, and the histogram starts as one line with a small plot. Click it to open it ([#712](https://github.com/narrowstacks/flexdrum/issues/712)).
- **Print** and **Flat** give color negatives more neutral grays: a blue sky or a brown shadow no longer tints the whole picture as much. Pictures that you already have keep their look until you click **Auto** ([#578](https://github.com/narrowstacks/flexdrum/issues/578)).
- Buttons that show a panel or a view tool, such as the four at the top right, are quieter when they are on: the icon has the accent color on a gray tile, so **Scan** is the brightest button. The filmstrip and inspector buttons show their keys in the tooltip ([#747](https://github.com/narrowstacks/flexdrum/issues/747)).
- The bar in the viewer is shorter, so it covers less of the picture: zoom, rotate, flip, before/after and the clipping overlays stay, and focus map, grid, histogram and densitometer are in its new menu (the three dots) ([#748](https://github.com/narrowstacks/flexdrum/issues/748)).
- History is a tab in the Edit inspector, next to Develop and Info, so it takes no space from the picture. The clock button in the toolbar and **View > History** show the tab and go back again ([#725](https://github.com/narrowstacks/flexdrum/issues/725)).
- Help in the main window shows the topic title at its top, also when you scroll the topic ([#743](https://github.com/narrowstacks/flexdrum/issues/743)).
- The Library sidebar is shorter: the contact sheet options moved to their own window (**Contact sheet...** or **File > Contact Sheet...**), and the archive health is one line, such as "Archive: 6 of 6 OK", that opens the details ([#731](https://github.com/narrowstacks/flexdrum/issues/731)).
- The histogram corners show a warning sign only when that end is clipped, with the percentage of clipped pixels, such as "Shadows 0.6 %" ([#745](https://github.com/narrowstacks/flexdrum/issues/745)).
- In light themes, the gray histogram of B&W film is dark enough to see ([#746](https://github.com/narrowstacks/flexdrum/issues/746)).
- **Check focus**, **Scan detail** and **Preview and scan** look like buttons now. When one of them or **Paste** is not available, it is clearly dimmer, and its tooltip tells you why ([#713](https://github.com/narrowstacks/flexdrum/issues/713)).
- Crop labels show on one line next to the crop, not inside it, and the turn and flip buttons stay outside the selected crop, so they cover none of the picture in the crop. Only the selected crop's label shows its size in pixels ([#719](https://github.com/narrowstacks/flexdrum/issues/719)).
- Edit shows the crops of a preview only as thin lines, with no handles, labels or crop tools, and a drag there no longer adds a crop ([#720](https://github.com/narrowstacks/flexdrum/issues/720)).
- With the Print and Flat conversions, the Tone group says that Levels is only for the FlexColor conversion. The curve shows the histogram of the picture behind it and the input and output values under the pointer ([#723](https://github.com/narrowstacks/flexdrum/issues/723)).
- The Info tab opens with its first section, now called Scan details, open, so the tab no longer looks empty ([#726](https://github.com/narrowstacks/flexdrum/issues/726)).
- With no scanner connected and no preview, the Scan panel shows one line instead of a holder, size and time that nobody set ([#708](https://github.com/narrowstacks/flexdrum/issues/708)).
- The Export window shows the folder and file name before you click **Export...**, with **Change...** to use a different folder, shows about how large TIFF, PNG and raw files are without compression, shows preset notes in full on two lines, and calls the first preset **Default (from Settings)** ([#740](https://github.com/narrowstacks/flexdrum/issues/740)).
- The firmware import copies the firmware for all Flextight scanners from FlexColor at the same time, not only for the scanners that you selected. If you use another scanner later, you do not import again ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- **Open Welcome Guide** moved from **Settings > Connect** to **Settings > Application**, and **Connect** shows the holders as a count with **Show list** instead of one long line of names ([#742](https://github.com/narrowstacks/flexdrum/issues/742)).
- Switches are easier to read: a switch that is on is bright with a dark knob, and a switch that is off is a dark groove, in every theme ([#744](https://github.com/narrowstacks/flexdrum/issues/744)).
- An empty filmstrip is now a thin bar with its hint in the center, so the viewer gets more space ([#711](https://github.com/narrowstacks/flexdrum/issues/711)).
- The Library shows the full path of the selected scan with **Show in Finder** and **Copy Path** buttons, and shows times as a clock time ("Today 08:12") instead of "now" ([#732](https://github.com/narrowstacks/flexdrum/issues/732)).
- The queue counts are correct after a batch with a failed scan: crops that are already scanned are no longer counted as ready, failed scans are counted, **Scan** scans only the crops that do not have a scan yet, and the status bar button is named **Queue** ([#736](https://github.com/narrowstacks/flexdrum/issues/736)).
- The queue popover no longer covers docked Help: it opens over the viewer, left of Help ([#737](https://github.com/narrowstacks/flexdrum/issues/737)).
- A crop whose scan failed now shows a warning triangle in the filmstrip, so it no longer looks like the close button ([#738](https://github.com/narrowstacks/flexdrum/issues/738)).
- When the connection to the scanner is lost, the toolbar no longer shows **Use simulator** next to **Reconnect** ([#739](https://github.com/narrowstacks/flexdrum/issues/739)).
- A crop that is small on screen, such as a frame of a 35 mm strip, shows only its number, next to the crop, so the label does not cover the frame ([#718](https://github.com/narrowstacks/flexdrum/issues/718)).
- The film type shortcuts moved to Ctrl+Cmd+1 to 5 on a Mac and Ctrl+Shift+1 to 5 on Windows and Linux, because Cmd+1, 2 and 3 now select the modes ([#684](https://github.com/narrowstacks/flexdrum/issues/684)).
- The Develop tab now shows one group of tools at a time (Basic, Tone, Color, Detail), puts each slider on one row, keeps Setups and Copy / Paste in a bar at the bottom ([#686](https://github.com/narrowstacks/flexdrum/pull/686)).
- The long explanations under **Negative**, **Sharpening**, **Show dust mask** and the **Densitometer** moved into their info cards (the ⓘ button), so the controls are no longer pushed down the panel ([#721](https://github.com/narrowstacks/flexdrum/issues/721)).
- **Detect Frames** finds the full picture when one side of it is as clear as the film base, such as water or deep shadow, and no longer cuts off a dark band that is at the same edge of every frame of a strip. It also no longer takes the edge of the film for the edge of the picture. Half frames and panoramic pictures stay whole in a holder for a different picture size ([#292](https://github.com/narrowstacks/flexdrum/issues/292)).

### Added

- The Welcome Guide starts with a notice: Flexdrum is beta software, it is not official Hasselblad software, and you use it at your own risk. Two boxes let you agree, and a button opens the GitHub page where you can report problems. If you used an earlier version, only the notice shows, one time ([#894](https://github.com/narrowstacks/flexdrum/pull/894)).
- On Linux, when Flexdrum was installed with Homebrew or as an AppImage and the setup for scanner access was not done, the toolbar, the welcome guide and **Settings > Connect** show the command that does it, with **Copy Command** ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- Flexdrum can scan with a Flextight Photo. It is tested with a real scanner on Linux, with the app and with `flexctl` ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- On Linux, Flexdrum and `flexctl` find a SCSI scanner that you turned on after the computer, with no restart: click **Find Scanners**. With the `.deb` package this needs no password. Other versions ask for it, until you run the setup command in **Problems and solutions** one time ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- The welcome guide and **Settings > Connect** ask which Flextights you plan to use, select the ones that are plugged in and turned on, show which of them Flexdrum can scan with, and import the firmware for each of them from one FlexColor download ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- The Library stays in step with the files: while Flexdrum runs, new 3F files in the folders that you imported join the Library, and renamed or moved scans keep their edits. For a missing file, **Locate...** lets you select the file at its new place, and **Remove from library...** removes scans from the Library but not from the disk ([#592](https://github.com/narrowstacks/flexdrum/issues/592)).
- When the archive check in the Library finds a damaged or changed scan, **Restore from Backup...** replaces it with a good copy from a backup folder and keeps the old file. **Problems only** shows just the scans with a problem. In `flexctl`, use `library restore` and `library list --problems` ([#593](https://github.com/narrowstacks/flexdrum/issues/593)).
- The Library shows all your scans, not only the first 500. A new menu above the thumbnails sorts them by roll, scan date, file name or rating. The arrow keys, **Home** and **End** move through the scans, Shift with an arrow key selects a range, **Select All** selects all of them and **Enter** opens a scan ([#592](https://github.com/narrowstacks/flexdrum/issues/592)).
- **LUT**, in the Color group of the Develop tab, puts the look of a .cube LUT file on color negatives that use **Print** or **Flat**. **Strength** sets how much of it applies ([#588](https://github.com/narrowstacks/flexdrum/issues/588)).
- **Scanner > Make Scanner Profile** makes a color profile for your own scanner from the scan of an IT8 target and its reference file. It shows the color error next to that of the profile in use, and exports now record which scanner profile they used ([#295](https://github.com/narrowstacks/flexdrum/issues/295)).
- One export can write several files, for example a full TIFF and a web JPEG: select the checkbox of each preset in **Export** or in **Export Marked** ([#584](https://github.com/narrowstacks/flexdrum/issues/584)).
- **Dark detail** in **Adjust**, for slides with **Print**, shows the detail in the darkest parts of a slide and changes the scanner noise as little as possible. In `flexctl`, use `--dark-detail` ([#315](https://github.com/narrowstacks/flexdrum/issues/315)).
- After **Match reference**, the new **Strength** slider makes the match weaker, and **Compare with reference** shows the reference and your picture next to each other in the viewer ([#581](https://github.com/narrowstacks/flexdrum/issues/581)).
- **Noise reduction** in Edit > Detail: with **Print** and **Flat**, new sliders make film grain and color noise weaker and keep the detail. The **Color noise filter** and the **Grain filter** of the **FlexColor** conversion are now also in this section, and the grain filter works with **Remove dust** off ([#826](https://github.com/narrowstacks/flexdrum/pull/826)).
- The densitometer (**View > Densitometer** or D) has a card in the viewer that tells you what each point reads, such as "Midtone, more green", and what you can do with it: **Make Neutral**, **Set Black**, **Set White**, **Show on Curve** or **Use as Film Base**. Drag a point to move it. Each picture has its own points, and a saved scan has them again when you open it ([#580](https://github.com/narrowstacks/flexdrum/issues/580)).
- The **FlexColor** conversion has the controls of the original that were missing: **Output levels** for each channel, a neutral point slider for each channel, switches to turn off the levels, the curves or the contrast sliders, and the full range of values for saturation, selective color, the unsharp mask and Auto % ([#829](https://github.com/narrowstacks/flexdrum/pull/829)).
- Put the pointer on a setup in the Develop tab, and the viewer shows the selected picture with it before you apply it ([#274](https://github.com/narrowstacks/flexdrum/issues/274)).
- A film stock can have its own setup: select a setup, then click the short name of the stock (for example **P400**), and new pictures on this film start from the setup. The **Positive** and **Negative** setups now also apply to crops that have their own film type or conversion. `flexctl --preset` also accepts the name of a setup ([#275](https://github.com/narrowstacks/flexdrum/issues/275)).
- **Print** has four new sliders in **Adjust**, on negatives and on positives: **Highlights**, **Shadows**, **Whites** and **Blacks**. Each one makes one part of the tones brighter or darker ([#827](https://github.com/narrowstacks/flexdrum/pull/827)).
- You can crop a finished scan in Edit without scanning again: click the crop button in the viewer's bar, or press C. The file keeps the full scan, and exports show only the crop ([#122](https://github.com/narrowstacks/flexdrum/issues/122)).
- Right-click a scan in the Library for a menu to open, rate, flag, copy, find or remove it. With several scans selected, the menu works on all of them ([#918](https://github.com/narrowstacks/flexdrum/pull/918)).
- Right-click a picture in the filmstrip for a menu to rotate, flip, export, reset or close it and to copy and paste its adjustments. With several pictures selected, the menu works on all of them ([#821](https://github.com/narrowstacks/flexdrum/pull/821)).
- **Reset** at the bottom of the **Develop** tab sets all adjustments of the selected pictures back to the look of a new scan. The menu next to it resets only the crops, rotation, film type, conversion, dust marks or roll fit, or everything. **Image > Reset** has the same commands, and **Undo** brings the edits back ([#819](https://github.com/narrowstacks/flexdrum/pull/819)).
- **View > Survey** (N) shows 2 to 4 scans side by side, so you can compare frames or virtual copies and rate, flag or reject each one. In the Library, Shift-click and Cmd-click (Ctrl-click on Windows and Linux) now select more than one scan, and the rating and flag keys change all of them ([#759](https://github.com/narrowstacks/flexdrum/issues/759)).
- **Use Last Crops** in the Crops section puts the crops of your last scan on the preview of the next holder of the same type ([#753](https://github.com/narrowstacks/flexdrum/issues/753)).
- **File > Open Recent** lists the last 10 files that you opened or saved, with **Clear Menu**. Edit with no picture open lists them too, to open again with one click ([#754](https://github.com/narrowstacks/flexdrum/issues/754)).
- The Library thumbnails have four sizes. Change them with the minus and plus buttons above the grid or with the zoom keys. Flexdrum keeps the size ([#756](https://github.com/narrowstacks/flexdrum/issues/756)).
- Tab (or **View > Hide Panels**) hides the inspector, filmstrip, help and histogram together, and Tab again shows them, to see the picture at full size. In Scan mode, Preview and Scan float at the bottom right of the picture ([#758](https://github.com/narrowstacks/flexdrum/issues/758)).
- You can select which crops to scan: Shift-click crops on the preview, or Cmd/Ctrl-click them in the filmstrip, and **Select All Crops** (Shift+Cmd/Ctrl+A) selects them all again ([#787](https://github.com/narrowstacks/flexdrum/issues/787)).
- **Help > Keyboard Shortcuts** has a search field that finds actions by name, menu or keys, and a **Customize...** button that opens **Settings > Shortcuts** with the same search ([#741](https://github.com/narrowstacks/flexdrum/issues/741)).
- When you scroll the inspector, the name of the section at the top stays in view, so you can see which tool a slider is for. Click it to go back to the start of the section ([#727](https://github.com/narrowstacks/flexdrum/issues/727)).
- You can type an exact value for a slider: click its value, type the number and press Enter ([#749](https://github.com/narrowstacks/flexdrum/issues/749)).
- Press Z to zoom to the selected crop, and ] or [ to go to the next or previous crop at the same zoom. The small map shows the crops ([#750](https://github.com/narrowstacks/flexdrum/issues/750)).
- Press 1 to 5 to rate the selected scan in Library or the selected pictures in Edit, and 0 to remove the rating ([#730](https://github.com/narrowstacks/flexdrum/issues/730)).
- In Library, press P to flag a scan, X to reject it and U to remove the flag. Rejected scans show dark, and the new **Flag** filter shows only flagged or only rejected scans ([#757](https://github.com/narrowstacks/flexdrum/issues/757)).
- The toolbar has a **Help** button. Help opens again at the next start if it was open when you quit, and F1 shows help for more parts of the window, such as the mode buttons, **Export** and the Library stacks ([#228](https://github.com/narrowstacks/flexdrum/issues/228)).
- When the network to a scanner host stops during a scan, Flexdrum keeps the rows that it received. If the host does not come back, you can save them as a partial scan. `flexctl serve` has new options `--hold-hours`, `--hold-memory` and `--hold-clients` for the scans that it keeps for an app ([#307](https://github.com/narrowstacks/flexdrum/issues/307)).
- **Settings > Connect** keeps a list of network scanners. Each saved scanner has its own name, an optional location and its own secret, so you can change between scanners without pairing again. Pairing with a host saves it, and the toolbar and the status line show the saved name ([#549](https://github.com/narrowstacks/flexdrum/issues/549)).
- The toolbar has three modes: **Scan** for the holder, the preview and the scan settings, **Library** for all your scans, and **Edit** for the Develop and Info tabs and History (Cmd+1, 2 and 3 on a Mac, Ctrl+1, 2 and 3 elsewhere). A preview or a scan continues while you are in Library or Edit, and a small indicator in the toolbar shows its progress. In Edit, the filmstrip also shows the scans of the Library in their Library order; in Scan, it shows only the previews and scans of this session ([#684](https://github.com/narrowstacks/flexdrum/issues/684)).
- In the Library, the virtual copies of a scan stay under it as a stack. Click the stack to see the scan and its copies, or click **Show in grid** to show them as separate scans ([#685](https://github.com/narrowstacks/flexdrum/issues/685)).
- **Settings > Application > Animations** turns off all animations in Flexdrum ([#685](https://github.com/narrowstacks/flexdrum/issues/685)).
- Previews stay at the left end of the filmstrip, so you can select a preview when the scans are scrolled ([#678](https://github.com/narrowstacks/flexdrum/pull/678)).
- The Welcome Guide has a new last step, **Appearance**: select the theme, **Flat** or **Rich**, the effect on the unscanned area during a scan, and the glow around the scan line, with a live preview that runs a sample scan ([#670](https://github.com/narrowstacks/flexdrum/pull/670)).
- In **Print** and **Flat**, the Develop tab has **Temperature** and **Tint** sliders to set the white balance in kelvin, and a **Saturation** slider. The **Cyan / Red**, **Magenta / Green** and **Yellow / Blue** sliders move with Temperature and Tint, and reach further ([#680](https://github.com/narrowstacks/flexdrum/pull/680)).
- Click the status line, or **Details** on a failed scan in the queue, to see all of a message that is too long for its line, with the scanner, the holder and the time. **Copy details** puts it on the clipboard for a bug report ([#755](https://github.com/narrowstacks/flexdrum/issues/755)).
- The Scan panel has a **Roll** row that shows the roll new scans go on, with its film, camera and next frame number. **Change...** opens the roll fields in Scan, so you do not have to go to **Edit > Info** before you scan ([#752](https://github.com/narrowstacks/flexdrum/issues/752)).
- A new **System** theme uses Dark or Light, as your computer does. New installations start with it; your theme does not change when you update ([#670](https://github.com/narrowstacks/flexdrum/pull/670)).
- **Best resolution** in the **Info** tab measures a scan and tells you the lowest dpi that keeps all its detail, so you can scan the other frames of that film faster and with smaller files. `flexctl resolve` does the same ([#571](https://github.com/narrowstacks/flexdrum/issues/571)).
- The bar in the viewer has the buttons **Fit** and **100%**, to see all of the picture or its actual pixels with one click ([#896](https://github.com/narrowstacks/flexdrum/pull/896)).

### Fixed

- **File > Open Recent**: when you click a file that is not found, Flexdrum asks you to select it at its new place, then opens it and corrects the list. Before, the click only showed an error ([#802](https://github.com/narrowstacks/flexdrum/issues/802)).
- **Update Export** and `flexctl update-export` no longer use a different scan that was saved over the source scan of an export. Before, they could put a different picture in the export ([#903](https://github.com/narrowstacks/flexdrum/issues/903)).
- On Windows and Linux, you can select files to import into the Library and into the setups, and select an application to open exports with. A new button next to **Import...** selects a folder. Before, the window showed only folders ([#905](https://github.com/narrowstacks/flexdrum/issues/905)).
- On Linux, headings and other bold text show in bold again when the system font is one file for all weights, such as Adwaita Sans on GNOME. Flexdrum then uses its own font, IBM Plex Sans ([#915](https://github.com/narrowstacks/flexdrum/issues/915)).
- Some scanners can report the name of a different model. Flexdrum now shows the model that it finds in the full reply of the scanner, and plans the scans for it. This is not tested with a real Progression or Precision ([#906](https://github.com/narrowstacks/flexdrum/issues/906)).
- 3F files that Flexdrum saves always say if **Remove dust** is on or off, so FlexColor does not have to assume it ([#830](https://github.com/narrowstacks/flexdrum/issues/830)).
- On Windows, a scan that you rename in a followed folder keeps its edits every time ([#870](https://github.com/narrowstacks/flexdrum/issues/870)).
- On Windows and Linux, the firmware import lets you select a file: the FlexColor .zip, the installer or one firmware file. Before, it showed only folders. A new button, **Select folder...**, selects a folder. In a folder, Flexdrum uses the firmware files that are there before it opens a .zip or an installer ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- When the source scan of a linked export is missing and you select a different scan with **Locate Scan...**, Flexdrum now asks before it uses that scan. Before, **Update Export** could put a different picture in the export ([#862](https://github.com/narrowstacks/flexdrum/issues/862)).
- `flexctl update-export --source` stops when the file is not the scan that the export was made from. Before, it could put a different picture in the export. `--any-source` uses the file anyway ([#900](https://github.com/narrowstacks/flexdrum/issues/900)).
- When a backup folder is not available, the archive check in the Library now names the folder. If you stop the search for backup copies, the status says so ([#863](https://github.com/narrowstacks/flexdrum/issues/863)).
- **Detect Frames** no longer removes your crops when it finds no frames ([#861](https://github.com/narrowstacks/flexdrum/issues/861)).
- The dust brush, its sizes and the orientation of a contact sheet no longer change when you click them while they show in gray ([#864](https://github.com/narrowstacks/flexdrum/issues/864)).
- After you pair with a scanner host from the toolbar, the status line tells you when the secret is not saved ([#865](https://github.com/narrowstacks/flexdrum/issues/865)).
- The count of failed files after a batch export no longer includes failures of earlier batches ([#865](https://github.com/narrowstacks/flexdrum/issues/865)).
- When Flexdrum is too old for the scanner host and the build cannot update itself, the message no longer tells you to click a button that is not there ([#865](https://github.com/narrowstacks/flexdrum/issues/865)).
- The tooltip of the button that closes the help shows the shortcut that you set ([#865](https://github.com/narrowstacks/flexdrum/issues/865)).
- The log file now contains the messages of the **Batch** area about the scanner connection, such as a reconnect ([#869](https://github.com/narrowstacks/flexdrum/issues/869)).
- **Settings > Notifications** shows the **Dock icon** switch only on macOS. On Windows and Linux it did nothing ([#891](https://github.com/narrowstacks/flexdrum/issues/891)).
- With the **Privacy** option on, the diagnostics bundle, **Copy diagnostics** and **Copy details** no longer contain the serial number of your scanner. The bundle never contains a network secret ([#859](https://github.com/narrowstacks/flexdrum/issues/859)).
- When you quit Flexdrum in **Library** or **Edit**, the scans of the library show again when you start it. Before, the Library looked empty until you changed the mode ([#592](https://github.com/narrowstacks/flexdrum/issues/592)).
- **Print** keeps the color of bright, strong colors on slides, such as yellow in sunlight. Before, they became almost white ([#838](https://github.com/narrowstacks/flexdrum/issues/838)).
- A crop with a fine rotation now gives a scan with the aspect ratio that you select ([#833](https://github.com/narrowstacks/flexdrum/issues/833)).
- The **Color noise filter** switch now goes into files as FlexColor writes it. FlexColor reads the switch from Flexdrum files, and Flexdrum reads it from FlexColor files. If a FlexColor file has the switch off, the filter is now off, also when you set its strength in an older version of Flexdrum. The strength goes up to 5 px, as in FlexColor ([#826](https://github.com/narrowstacks/flexdrum/pull/826)).
- New previews on the **Print** and **Flat** engines now get the look of the **Positive** or **Negative** setup. Before, most of the setup had no effect on them ([#275](https://github.com/narrowstacks/flexdrum/issues/275)).
- With the **FlexColor** conversion, **Auto** on the preview of a negative strip reads the pictures only. Before, the holder and the gaps between the frames also changed the levels ([#818](https://github.com/narrowstacks/flexdrum/pull/818)).
- After a preview, once you draw crops, the status line names the Scan button (for example "2 crops. Click Scan 2 crops.") and no longer tells you to draw crops ([#714](https://github.com/narrowstacks/flexdrum/issues/714)).
- The color balance sliders show their two colors at the two ends of the track, so "Magenta / Green" no longer wraps and pushes the last slider out of view. These sliders, Temperature and Tint show their colors on the track ([#722](https://github.com/narrowstacks/flexdrum/issues/722)).
- In Scan, a line under the histogram now ends it, so the controls that scroll up under it no longer look half drawn under the card ([#728](https://github.com/narrowstacks/flexdrum/issues/728)).
- After No Scanner Now, the Welcome Guide ends with "Ready to open files." and shows a dash, not an open circle, for the steps that path does not need ([#709](https://github.com/narrowstacks/flexdrum/issues/709)).
- The Welcome Guide counts 4 steps after No Scanner Now, and Use This Folder is at the bottom right with the other step buttons ([#710](https://github.com/narrowstacks/flexdrum/issues/710)).
- **Edit** with no picture open shows **Go to Library** and **Open...**, not the scanner start card, and the Develop tools are disabled until a picture is open ([#707](https://github.com/narrowstacks/flexdrum/issues/707)).
- When a scanner error stops a scan, the queue and the status line show what to do first and the error code last, so a short line still shows the instruction. The status line names the crop, for example "Crop 1 (60x60-60x45 1) not scanned", not a job number ([#734](https://github.com/narrowstacks/flexdrum/issues/734), [#735](https://github.com/narrowstacks/flexdrum/issues/735)).
- The **Resolution** menu no longer shows the same dpi two times. It has two groups, **Fixed resolution** and **Percent of native**, and the line under it no longer breaks in the middle of a value ([#715](https://github.com/narrowstacks/flexdrum/issues/715), [#716](https://github.com/narrowstacks/flexdrum/issues/716)).
- When you scanned all the crops with the same settings, the button shows **Scan 2 crops again** and the queue does not count them as ready ([#717](https://github.com/narrowstacks/flexdrum/issues/717)).
- When **Remove dust** is off, its detector and fill choices show in gray, not in the accent color ([#724](https://github.com/narrowstacks/flexdrum/issues/724)).
- The Library details show the engine as **FlexColor**, not "Classic" ([#729](https://github.com/narrowstacks/flexdrum/issues/729)).
- After Flexdrum reads the code on a holder, the scanner sends the holder back out. Before, the holder stayed in the scanner when no scan came after the read ([#555](https://github.com/narrowstacks/flexdrum/issues/555)).
- On Windows, when you disconnect the FireWire cable during a scan, Flexdrum now shows that the scanner disconnected at the first error and shows **Reconnect** ([#146](https://github.com/narrowstacks/flexdrum/issues/146)).
- Setups such as **Vivid** and the sharpening setups now change the picture on the **Print** and **Flat** engines: their contrast, saturation and sharpening become the engine's own, and the setup box shows the parts that the engine does not use. Positives on Print and Flat can now be sharpened. A mouse wheel over the setups list scrolls the list, not the whole Develop tab ([#681](https://github.com/narrowstacks/flexdrum/pull/681)).
- The filmstrip scrolls to the left and right when it has more previews and scans than it can show, also with a mouse wheel. It shows the document that you select, and new scans come into view ([#677](https://github.com/narrowstacks/flexdrum/pull/677)).
- **Auto** dust removal no longer removes power lines and other wires that cross the sky on a negative, also where they go through an insulator or in front of a roof ([#676](https://github.com/narrowstacks/flexdrum/pull/676)).
- The **Scan** button no longer changes width while the scan percent counts up ([#669](https://github.com/narrowstacks/flexdrum/pull/669)).
- **Stop and Quit** now saves every scan that has arrived before Flexdrum quits, however long that takes. Before, a scan that had just arrived was lost ([#860](https://github.com/narrowstacks/flexdrum/issues/860)).
- If a scan could not be saved, for example because the disk is full, Flexdrum now asks before you quit or close the scan. Before, it quit without a question and the scan was lost ([#867](https://github.com/narrowstacks/flexdrum/issues/867)).
- A scan that arrives when the output folder is not available, for example because its drive was unplugged, now opens as not saved, and **Save As 3F** can save it to a different folder. Before, the scan was lost ([#871](https://github.com/narrowstacks/flexdrum/issues/871)).

## [0.1.2] - 2026-12-14

### Added

- Info cards in the inspector and in Settings now end with **More in Help**, which opens the help topic that tells more ([#653](https://github.com/narrowstacks/flexdrum/pull/653)).
- New help topics: **Develop a scan**, **Color and color management**, one topic for each Settings pane, and a full list of keyboard shortcuts for macOS, Windows and Linux ([#653](https://github.com/narrowstacks/flexdrum/pull/653)).
- Settings > Application has a **Style** choice again. **Rich** has a new, quieter look: soft shadows only on cards that float, thin light edges, a tinted selection and a ring on **Scan** while it scans. **Flat** stays the default ([#660](https://github.com/narrowstacks/flexdrum/pull/660)).
- In the **Theme** menu, the Up and Down arrow keys now show each theme, as the pointer does. Press Return to keep the theme ([#662](https://github.com/narrowstacks/flexdrum/pull/662)).

### Changed

- Turning a scan 90° left or right is now about 8 times faster ([#654](https://github.com/narrowstacks/flexdrum/pull/654)).
- Auto, and the fit of negatives in **Print** and **Flat**, are now 5 to 14 times faster ([#655](https://github.com/narrowstacks/flexdrum/pull/655)).
- Help has Back and Forward buttons, and its search field is always at the top. In the help window, the topic list is in a sidebar beside the topic ([#649](https://github.com/narrowstacks/flexdrum/pull/649)).
- **Open on the Website** at the end of each help topic is now a clear button, and links to other topics show as rows with an arrow ([#649](https://github.com/narrowstacks/flexdrum/pull/649)).

### Fixed

- The help window can be moved again, and its title no longer covers the macOS window buttons. On Windows and Linux it now has window buttons ([#649](https://github.com/narrowstacks/flexdrum/pull/649)).
- macOS: Quick Look previews and Finder thumbnails of 3F files now show the scan turned, mirrored and straightened as you set it in Flexdrum ([#650](https://github.com/narrowstacks/flexdrum/issues/650)).
- Linux: Flexdrum no longer asks you to make a new keyring or KeePassXC database when it starts. If the credential store has no default keyring, Settings now tells you how to make one ([#469](https://github.com/narrowstacks/flexdrum/issues/469)).

## [0.1.1] - 2026-12-14

### Added

- Help: topics are grouped in sections and have a search field. 14 topics cover install, first scan, network scanning, export and more. Each topic has **Open on the Website** ([#553](https://github.com/narrowstacks/flexdrum/pull/553)).
- Help can open in a window of its own. Click the pop-out button in the help panel; Flexdrum remembers the choice ([#634](https://github.com/narrowstacks/flexdrum/pull/634)).
- Help now names FireWire cards that work (cards with a TI chip, and the StarTech PCIe card) ([#634](https://github.com/narrowstacks/flexdrum/pull/634)).
- Twelve included themes: Catppuccin (Latte, Frappé, Macchiato, Mocha), Dracula, Gruvbox Dark and Light, Nord, Rosé Pine, Solarized Dark and Light, and Tokyo Night. They never change the viewer or the colors of your pictures ([#643](https://github.com/narrowstacks/flexdrum/pull/643)).
- **Settings > Application** now has one **Theme** menu for the built-in, included and custom themes. Hover over a theme to preview it; close the menu to go back ([#643](https://github.com/narrowstacks/flexdrum/pull/643)).
- A new **Themes** help topic tells how to select a theme and make your own theme file ([#643](https://github.com/narrowstacks/flexdrum/pull/643)).

### Fixed

- Linux: Flexdrum no longer crashes at start on a system with no fonts installed. It uses a built-in font instead ([#552](https://github.com/narrowstacks/flexdrum/issues/552)).
- Linux: no more font warnings in the log at every start ([#467](https://github.com/narrowstacks/flexdrum/issues/467)).
- The Scan section no longer warns about low disk space for scans it will skip because their files already exist ([#523](https://github.com/narrowstacks/flexdrum/issues/523)).
- Retry failed now keeps each scan's own film type, conversion and setting when you retry failed scans from different batches together ([#522](https://github.com/narrowstacks/flexdrum/issues/522)).
- The shared roll fit at the end of a batch now uses the batch's own Print or Flat output, not the first frame's ([#442](https://github.com/narrowstacks/flexdrum/issues/442)).
- macOS: Finder thumbnails of 3F files without saved previews are now turned the right way, and negatives show as positives. 3F files also get a document icon ([#240](https://github.com/narrowstacks/flexdrum/issues/240)).
- Linux: when no Secret Service (GNOME Keyring, KWallet or KeePassXC) is running, Settings now says what to install to save the network secret ([#469](https://github.com/narrowstacks/flexdrum/issues/469)).
- macOS 11 (Big Sur): Flexdrum can update itself again. Flexdrum 0.1.0 cannot update itself on macOS 11, so download this version once from the website ([#646](https://github.com/narrowstacks/flexdrum/pull/646)).
- The update window shows the release notes with headings, lists and links. A link opens in your browser. On Windows, the notes no longer show as one long paragraph ([#646](https://github.com/narrowstacks/flexdrum/pull/646)).

## [0.1.0]

- Initial release.
- Known limit: local FireWire scanning on macOS 26 and later is not tested and not supported yet ([#520](https://github.com/narrowstacks/flexdrum/issues/520)). Network scanning works on these macOS versions.
