# Changelog

All notable changes to Flexdrum. Versions follow [Semantic Versioning](https://semver.org).

## [Unreleased]

### Added

- A plugin for the Elgato Stream Deck puts commands, sliders, setups and the progress of a scan on its keys and dials. Flexdrum must run on the same computer. The **Stream Deck** help topic tells you how to get the plugin ([#986](https://github.com/narrowstacks/flexdrum/pull/986)).
- **Share this scanner** in **Settings > Connect** and the Welcome Guide lets other computers on your network scan with the scanner of this computer, with no terminal. A small program in the menu bar or the system tray shares it while Flexdrum is closed, and it can start when you log in. For computers without the app, `flexctl service install` and `flexctl service remove` do the same ([#952](https://github.com/narrowstacks/flexdrum/issues/952)).
- **Wake it when I connect**, a new option of a saved network scanner, wakes the sleeping computer of the scanner with Wake on LAN when you click **Connect** ([#963](https://github.com/narrowstacks/flexdrum/issues/963)).
- New effect for the area not scanned yet: **Ridgelines** draws the rows that arrive as hills that roll out from the scan line. Select it in **Settings > View > Unscanned area** ([#983](https://github.com/narrowstacks/flexdrum/pull/983)).

### Changed

- Flexdrum saves a 3F several times faster after a scan. The file stays the same ([#961](https://github.com/narrowstacks/flexdrum/pull/961)).

### Fixed

- **Preview and Scan** no longer scans the full frame when **Detect frames after each preview** is on and Flexdrum finds no frames or is not sure of them. It stops after the preview, and the status line tells you why ([#973](https://github.com/narrowstacks/flexdrum/issues/973)).

## [0.2.0] - 2027-01-01

### Before you update

- This version updates the library file when it first starts, and Flexdrum 0.1.2 and earlier cannot open the updated library. Flexdrum first saves a backup copy next to it ([#757](https://github.com/narrowstacks/flexdrum/issues/757)).
- The film type shortcuts moved to Ctrl+Cmd+1 to 5 on a Mac and Ctrl+Shift+1 to 5 on Windows and Linux, because Cmd/Ctrl+1, 2 and 3 now select the modes ([#684](https://github.com/narrowstacks/flexdrum/issues/684)).
- **Settings > Scan** has **Default photo engine**: the conversion that new previews and scans start with. It replaces **Film type** and **Negative conversion**. If you had set **Negative conversion**, Flexdrum keeps your choice and now uses it for slides too ([#953](https://github.com/narrowstacks/flexdrum/pull/953)).
- The **Flat positive** export preset and `flexctl --flat` now also give slides a flat picture with no clipping. Before, slides went out as developed ([#315](https://github.com/narrowstacks/flexdrum/issues/315)).
- The **Flat positive** export of a color negative is no longer much too flat when the scan shows the holder. Negatives that use the **FlexColor** conversion no longer get a blue cast in it. In **Flat**, the clear film around the picture now stays lighter than black. Pictures that you already have keep their **Flat** look until you click **Auto** ([#917](https://github.com/narrowstacks/flexdrum/pull/917)).
- **Auto** dust removal finds more small dust on smooth parts of a picture, such as a wall or the sky, when the middle of the picture has much detail. Pictures that use **Auto** get the new marks when you open them ([#919](https://github.com/narrowstacks/flexdrum/pull/919)).
- `flexctl update-export --source` stops when the file is not the scan that the export was made from. Before, it could put a different picture in the export. `--any-source` uses the file anyway ([#900](https://github.com/narrowstacks/flexdrum/issues/900)).
- FlexColor and Flexdrum now read the **Color noise filter** switch from each other's files. If a FlexColor file has the switch off, the filter is now off, also when you set its strength in an older version of Flexdrum ([#826](https://github.com/narrowstacks/flexdrum/pull/826)).

### Highlights

- The toolbar has three modes: **Scan** for the holder, the preview and the scan settings, **Library** for all your scans, and **Edit** to develop a picture (Cmd+1, 2 and 3 on a Mac, Ctrl+1, 2 and 3 elsewhere). A preview or a scan continues while you are in Library or Edit, and the toolbar shows its progress ([#684](https://github.com/narrowstacks/flexdrum/issues/684)).
- Flexdrum can scan with a Flextight Photo. It is tested with a real scanner on Linux, with the app and with `flexctl` ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- On Windows, you no longer install FlexColor to get the scanner driver. When you import the FlexColor download for the firmware, Flexdrum keeps the Hasselblad driver too, and **Add driver** in **Settings > Connect** adds it to Windows ([#635](https://github.com/narrowstacks/flexdrum/issues/635)).
- Edit has one rail with all tools and a dot at each tool that changed the picture, in place of the **Develop** and **Info** tabs ([#936](https://github.com/narrowstacks/flexdrum/pull/936)).
- Edit can keep several tools open at once. The pin in the title of a tool keeps it at the top of the inspector, and the button next to it moves the tool to a card over the picture ([#935](https://github.com/narrowstacks/flexdrum/pull/935)).
- Click **Bend on picture** in **Curves**, then drag up or down on the picture to move the curve at that tone ([#944](https://github.com/narrowstacks/flexdrum/pull/944)).
- When you open a large scan for the first time, a smaller picture shows at once while the full scan loads. Loading is also several times faster, and Flexdrum keeps a working copy, so the scan opens quickly the next time ([#957](https://github.com/narrowstacks/flexdrum/pull/957)).
- Flexdrum can turn new scans upright. When it is not sure which side is up, the scan stays as it is, and **Undo Rotation** in Edit turns a scan back. It is an optional 77 MB download from Edit, the Welcome Guide or **Settings > Application**, and it works on your computer ([#929](https://github.com/narrowstacks/flexdrum/pull/929)).
- An optional AI dust detector finds hairs and lint on negatives that the other detectors can miss. It is a 12 MB download from the Dust section, the Welcome Guide or **Settings > Application**, and it works on your computer ([#928](https://github.com/narrowstacks/flexdrum/pull/928)).
- **Print** and **Flat** give color negatives more neutral grays: a blue sky or a brown shadow no longer tints the whole picture as much. Pictures that you already have keep their look until you click **Auto** ([#578](https://github.com/narrowstacks/flexdrum/issues/578)).
- You can crop a finished scan in Edit without scanning again: click the crop button in the viewer's bar, or press C, and press Enter to accept the crop. The file keeps the full scan, and exports show only the crop ([#122](https://github.com/narrowstacks/flexdrum/issues/122)).
- **Noise reduction** in Edit: with **Print** and **Flat**, new sliders make film grain and color noise weaker and keep the detail. The two noise filters of the **FlexColor** conversion are now also in this section, and the grain filter works with **Remove dust** off ([#826](https://github.com/narrowstacks/flexdrum/pull/826)).
- **Levels** in Edit has a histogram with handles for the shadow, the midtone and the highlight, for all channels together or for one channel. It works with **FlexColor** and now also with **Print**, together with the curves ([#923](https://github.com/narrowstacks/flexdrum/pull/923)).
- **Print** has four new sliders in **Light**, on negatives and on positives: **Highlights**, **Shadows**, **Whites** and **Blacks** ([#827](https://github.com/narrowstacks/flexdrum/pull/827)).
- **LUT** in Edit puts the look of a .cube LUT file on color negatives that use **Print** or **Flat**. **Strength** sets how much of it applies ([#588](https://github.com/narrowstacks/flexdrum/issues/588)).
- **Scanner > Make Scanner Profile** makes a color profile for your own scanner from the scan of an IT8 target and its reference file. Exports now record which scanner profile they used ([#295](https://github.com/narrowstacks/flexdrum/issues/295)).
- One export can write several files, for example a full TIFF and a web JPEG: select the checkbox of each preset in **Export** or in **Export Marked** ([#584](https://github.com/narrowstacks/flexdrum/issues/584)).
- The Library shows all your scans, not only the first 500. A new menu above the thumbnails sorts them. The arrow keys, **Home** and **End** move through the scans, Shift with an arrow key selects a range, and **Enter** opens a scan ([#592](https://github.com/narrowstacks/flexdrum/issues/592)).
- While Flexdrum runs, new 3F files in the folders that you imported join the Library, and renamed or moved scans keep their edits. For a missing file, **Locate...** lets you select the file at its new place, and **Remove from library...** removes scans from the Library but not from the disk ([#592](https://github.com/narrowstacks/flexdrum/issues/592)).
- When the archive check in the Library finds a damaged or changed scan, **Restore from Backup...** replaces it with a good copy from a backup folder and keeps the old file. **Problems only** shows just the scans with a problem. In `flexctl`, use `library restore` and `library list --problems` ([#593](https://github.com/narrowstacks/flexdrum/issues/593)).
- When the network to a scanner host stops during a scan, Flexdrum keeps the rows that it received. If the host does not come back, you can save them as a partial scan. `flexctl serve` has new options `--hold-hours`, `--hold-memory` and `--hold-clients` for the scans that it keeps ([#307](https://github.com/narrowstacks/flexdrum/issues/307)).

### Added

- The Welcome Guide and **Settings > Connect** ask which Flextights you plan to use, select the ones that are plugged in and turned on, show which of them Flexdrum can scan with, and import the firmware for all Flextights from one FlexColor download ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- On Linux, Flexdrum and `flexctl` find a SCSI scanner that you turned on after the computer, with no restart: click **Find Scanners**. With the `.deb` package this needs no password. Other versions ask for it, until you run the setup command in **Problems and solutions** one time ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- On Linux, when Flexdrum was installed with Homebrew or as an AppImage and the setup for scanner access was not done, the toolbar, the Welcome Guide and **Settings > Connect** show the command that does it, with **Copy Command** ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- A scanner host on Linux can run `flexctl serve` over SSH or as a service, and find a SCSI scanner that you turn on after the computer, after you run a command one time on the host. When Linux does not let the host search for the scanner or use it, Flexdrum now says so and shows the command ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- **Reset** below the tools in Edit sets all adjustments of the selected pictures back to the look of a new scan. The menu next to it resets only one part, such as the crops or the rotation, or everything. **Undo** brings the edits back ([#819](https://github.com/narrowstacks/flexdrum/pull/819)).
- **Dark detail** in **Light**, for slides with **Print**, shows the detail in the darkest parts of a slide and changes the scanner noise as little as possible. In `flexctl`, use `--dark-detail` ([#315](https://github.com/narrowstacks/flexdrum/issues/315)).
- The **FlexColor** conversion has the controls of the original that were missing: **Output levels** and a neutral point slider for each channel, switches to turn off the levels, the curves or the contrast sliders, and the full range of values for saturation, selective color, the unsharp mask and Auto % ([#829](https://github.com/narrowstacks/flexdrum/pull/829)).
- After **Match reference**, the new **Strength** slider makes the match weaker, and **Compare with reference** shows the reference and your picture next to each other in the viewer ([#581](https://github.com/narrowstacks/flexdrum/issues/581)).
- The densitometer has a card in the viewer that tells you what each point reads, such as "Midtone, more green", and what you can do with it, such as **Make Neutral**, **Set Black** or **Set White**. Each picture keeps its own points ([#580](https://github.com/narrowstacks/flexdrum/issues/580)).
- Put the pointer on a setup in **Setups**, and the viewer shows the selected picture with it before you apply it ([#274](https://github.com/narrowstacks/flexdrum/issues/274)).
- A film stock can have its own setup: select a setup, then click the short name of the stock (for example **P400**), and new pictures on this film start from the setup. `flexctl --preset` also accepts the name of a setup ([#275](https://github.com/narrowstacks/flexdrum/issues/275)).
- In Edit, press Cmd+K on a Mac or Ctrl+K on Windows and Linux, or click **Find a tool** in the toolbar, and type a name to go to a tool, a slider or a menu command. FlexColor's names, such as "gradation", work too ([#942](https://github.com/narrowstacks/flexdrum/pull/942)).
- Click the eye in the title of a tool in Edit to see the picture without that tool. Your files and exports do not change ([#943](https://github.com/narrowstacks/flexdrum/pull/943)).
- **Sets** below the tools in Edit opens the tools for a job with one click. **Color** and **Cleanup** are there at the start, and you can save your own ([#945](https://github.com/narrowstacks/flexdrum/pull/945)).
- You can move the selected curve point with the arrow keys, with Shift for bigger steps. **Save** below the curve keeps the curves alone as a setup, to apply them to other pictures ([#211](https://github.com/narrowstacks/flexdrum/issues/211)).
- **Best resolution** in **Info** measures a scan and tells you the lowest dpi that keeps all its detail, so you can scan the other frames of that film faster and with smaller files. `flexctl resolve` does the same ([#571](https://github.com/narrowstacks/flexdrum/issues/571)).
- Right-click a picture in the filmstrip for a menu to rotate, flip, export, reset or close it and to copy and paste its adjustments. With several pictures selected, the menu works on all of them ([#821](https://github.com/narrowstacks/flexdrum/pull/821)).
- Right-click a scan in the Library for a menu to open, rate, flag, copy, export, find or remove it. You do not have to open a scan to export it. With several scans selected, the menu works on all of them ([#918](https://github.com/narrowstacks/flexdrum/pull/918)).
- **Settings > Connect** keeps a list of network scanners, each with its own name, optional location and secret, so you can change between scanners without pairing again ([#549](https://github.com/narrowstacks/flexdrum/issues/549)).
- Help tells how to scan from outside your local network with a VPN, such as Tailscale or WireGuard, and why we do not recommend port forwarding ([#967](https://github.com/narrowstacks/flexdrum/pull/967)).
- In **Print** and **Flat**, **Color balance** has **Temperature** and **Tint** sliders for the white balance, and a **Saturation** slider ([#680](https://github.com/narrowstacks/flexdrum/pull/680)).
- You can select which crops to scan: Shift-click crops on the preview, or Cmd/Ctrl-click them in the filmstrip. **Select All Crops** (Shift+Cmd/Ctrl+A) selects them all again ([#787](https://github.com/narrowstacks/flexdrum/issues/787)).
- **Use Last Crops** in the Crops section puts the crops of your last scan on the preview of the next holder of the same type ([#753](https://github.com/narrowstacks/flexdrum/issues/753)).
- **View > Survey** (N) shows 2 to 4 scans side by side, so you can compare frames or virtual copies and rate, flag or reject each one ([#759](https://github.com/narrowstacks/flexdrum/issues/759)).
- In the Library, Shift-click and Cmd/Ctrl-click select more than one scan, and the rating and flag keys change all of them ([#759](https://github.com/narrowstacks/flexdrum/issues/759)).
- Press 1 to 5 to rate the selected scan in Library or the selected pictures in Edit, and 0 to remove the rating ([#730](https://github.com/narrowstacks/flexdrum/issues/730)).
- In Library, press P to flag a scan, X to reject it and U to remove the flag. The new **Flag** filter shows only flagged or only rejected scans ([#757](https://github.com/narrowstacks/flexdrum/issues/757)).
- In the Library, the virtual copies of a scan stay under it as a stack. Click the stack to see them, or click **Show in grid** to show them as separate scans ([#685](https://github.com/narrowstacks/flexdrum/issues/685)).
- The Library thumbnails have four sizes. Change them with the minus and plus buttons above the grid or with the zoom keys ([#756](https://github.com/narrowstacks/flexdrum/issues/756)).
- **File > Open Recent** lists the last 10 files that you opened or saved. If a file is not found, you can select it at its new place ([#754](https://github.com/narrowstacks/flexdrum/issues/754), [#802](https://github.com/narrowstacks/flexdrum/issues/802)).
- Tab (or **View > Hide Panels**) hides all the panels to show the picture at full size, and Tab again shows them ([#758](https://github.com/narrowstacks/flexdrum/issues/758)).
- Press Z to zoom to the selected crop, and ] or [ to go to the next or previous crop at the same zoom ([#750](https://github.com/narrowstacks/flexdrum/issues/750)).
- You can type an exact value for a slider: click its value, type the number and press Enter ([#749](https://github.com/narrowstacks/flexdrum/issues/749)).
- The Scan panel has a **Roll** row that shows the roll that new scans go on, with its film, camera and next frame number. **Change...** opens the roll fields ([#752](https://github.com/narrowstacks/flexdrum/issues/752)).
- Click the status line, or **Details** on a failed scan in the queue, to see all of a long message. **Copy details** puts it on the clipboard for a bug report ([#755](https://github.com/narrowstacks/flexdrum/issues/755)).
- If Flexdrum closes because of an error in its code, the log now usually shows where the error occurred. Add the log to your report ([#964](https://github.com/narrowstacks/flexdrum/pull/964)).
- **Settings > Developer > Recording** records the commands to the scanner and its replies, for a developer who looks into a problem with your scanner ([#631](https://github.com/narrowstacks/flexdrum/issues/631)).
- When there is a new version, a green **Update available** button shows at the bottom right of the window. On macOS and Windows, it opens the updater. On Linux, it shows how to update for the way that you installed Flexdrum: Homebrew, the .deb package or the AppImage ([#934](https://github.com/narrowstacks/flexdrum/pull/934)).
- **Settings > Application** tells you if a terminal finds `flexctl`, and shows the command that installs or updates it ([#953](https://github.com/narrowstacks/flexdrum/pull/953)).
- The Welcome Guide has a step for the log, and asks you to turn on the scanner log if nobody tested your scanner yet ([#953](https://github.com/narrowstacks/flexdrum/pull/953)).
- Each scanner host on the network shows its scanner in the Welcome Guide and in **Settings > Connect** ([#953](https://github.com/narrowstacks/flexdrum/pull/953)).
- **About Flexdrum** has a **Credits** list with the projects that Flexdrum uses, such as the AI dust detector, automatic rotation and Sparkle. **All Licenses** opens a file with their licenses, and `flexctl licenses` prints it. The icon there is now the app's own ([#958](https://github.com/narrowstacks/flexdrum/pull/958)).
- **Help > Keyboard Shortcuts** has a search field, and a **Customize...** button that opens **Settings > Shortcuts** ([#741](https://github.com/narrowstacks/flexdrum/issues/741)).
- The toolbar has a **Help** button. Help opens again at the next start if it was open when you quit, and F1 shows help for more parts of the window ([#228](https://github.com/narrowstacks/flexdrum/issues/228)).
- A new **System** theme uses Dark or Light, as your computer does. New installations start with it; your theme does not change when you update ([#670](https://github.com/narrowstacks/flexdrum/pull/670)).
- The Welcome Guide has a new step, **Appearance**, for the theme, the style and the scan effects, with a live preview ([#670](https://github.com/narrowstacks/flexdrum/pull/670)).
- The Welcome Guide starts with a notice: Flexdrum is beta software, it is not official Hasselblad software, and you use it at your own risk. If you used an earlier version, only the notice shows, one time ([#894](https://github.com/narrowstacks/flexdrum/pull/894)).
- **Settings > Application > Animations** turns off all animations in Flexdrum ([#685](https://github.com/narrowstacks/flexdrum/issues/685)).

### Changed

- **Print** no longer gives color negatives with low contrast too much contrast and color. Pictures that you already have keep their look until you click **Auto** ([#913](https://github.com/narrowstacks/flexdrum/pull/913)).
- **Autofocus before each scan** is on for new installs. On a real Flextight 848 it made scans sharper or left them the same. If you used an earlier version, your setting stays as it was ([#558](https://github.com/narrowstacks/flexdrum/issues/558)).
- **Auto** dust removal keeps small real things that it used to erase, such as stage lights, reflections, microphone stands and cables, and it finds more long fibers ([#219](https://github.com/narrowstacks/flexdrum/issues/219)).
- **Detect Frames** finds the full picture when one side of it is as clear as the film base, such as water or deep shadow, and no longer cuts off a dark band at the same edge of every frame of a strip. Half frames and panoramic pictures stay whole in a holder for a different picture size ([#292](https://github.com/narrowstacks/flexdrum/issues/292)).
- **Auto** and a change of conversion keep a scan on its roll. After **Auto**, select **Use roll fit** to go back to the fit of the roll. With one scan marked, **Fit roll** now uses all open scans of its roll ([#578](https://github.com/narrowstacks/flexdrum/issues/578)).
- The app and `flexctl` take up much less disk space, and the downloads are smaller ([#962](https://github.com/narrowstacks/flexdrum/pull/962)).
- Compressed TIFF exports are about three times as fast on a computer with four cores. The files stay the same ([#959](https://github.com/narrowstacks/flexdrum/pull/959)).
- The export of a picture with a fine rotation uses much less memory. The picture stays the same ([#960](https://github.com/narrowstacks/flexdrum/pull/960)).
- A Library with many scans scrolls more smoothly, and the picture follows the sliders faster in **Print** and **Flat** ([#815](https://github.com/narrowstacks/flexdrum/pull/815)).
- The preview of a film strip shows from left to right, so its frames are much larger on the screen. **Strip** in the viewer's bar changes it back to **Vertical**. The crops and the files stay as they were ([#751](https://github.com/narrowstacks/flexdrum/issues/751)).
- In Scan, the holder and the resolution stay at the top of the panel and do not scroll. **Film**, **Crops** and **Roll** come next, and the histogram starts closed. Click it to open it ([#712](https://github.com/narrowstacks/flexdrum/issues/712)).
- After you click **Auto**, the button shows a check mark until the next change. A new preview already has the automatic fit, so **Auto** does not change it, and Flexdrum now says so ([#818](https://github.com/narrowstacks/flexdrum/pull/818)).
- When the connection to the scanner stops during a preview or a scan and then comes back, Flexdrum tells the scanner to return the film holder ([#147](https://github.com/narrowstacks/flexdrum/issues/147)).
- Length fields, such as the crop size, also accept a decimal comma, for example "2,5" ([#479](https://github.com/narrowstacks/flexdrum/issues/479)).
- Double-click a slider in Edit to set it back to its start value. Slider handles no longer touch the names next to them, such as **Shadow depth** ([#912](https://github.com/narrowstacks/flexdrum/pull/912)).
- **Color balance** is now a tool of its own in Edit. It has a pad to set the temperature and the tint together. **Exposure**, **Contrast** and the other tone sliders are in **Light** ([#933](https://github.com/narrowstacks/flexdrum/pull/933)).
- **Setups** and **History** are buttons in the toolbar in Edit, and each opens a panel over the picture, so the tools stay in view ([#725](https://github.com/narrowstacks/flexdrum/issues/725), [#938](https://github.com/narrowstacks/flexdrum/pull/938)).
- The histogram in Edit is a slim strip, so the tools have more room. Click its bars to show the full histogram ([#939](https://github.com/narrowstacks/flexdrum/pull/939)).
- Drag the left edge of the inspector to make it wider or narrower, for longer sliders and a bigger curve. Double-click the edge for the normal width ([#940](https://github.com/narrowstacks/flexdrum/pull/940)).
- The panels are quieter, so the picture and the values stand out: section titles have no icon, a selected option is gray and not in the accent color, and the reset button of a slider shows only when you can use it ([#941](https://github.com/narrowstacks/flexdrum/pull/941)).
- **History** names more steps: saturation, crosstalk, sharpening, dust, curves, levels, LUT, **Auto** and roll fits. Before, many edits, most of all with **Flat**, showed only as "Edit" ([#925](https://github.com/narrowstacks/flexdrum/pull/925)).
- The bar in the viewer is shorter. Focus map, grid, histogram and densitometer are in its new menu (the three dots) ([#748](https://github.com/narrowstacks/flexdrum/issues/748)).
- The bar in the viewer has a **100%** button, to see the actual pixels with one click. The arrows icon is now a **Fit** button ([#896](https://github.com/narrowstacks/flexdrum/pull/896)).
- The contact sheet options moved from the Library sidebar to their own window (**File > Contact Sheet...**), and the archive health is one line that opens the details ([#731](https://github.com/narrowstacks/flexdrum/issues/731)).
- The Export window shows the folder and file name before you export, with **Change...** to use a different folder, and the approximate size of TIFF, PNG and raw files ([#740](https://github.com/narrowstacks/flexdrum/issues/740)).
- The Library shows the full path of the selected scan, with **Show in Finder** and **Copy Path** buttons ([#732](https://github.com/narrowstacks/flexdrum/issues/732)).
- **Open Welcome Guide** moved from **Settings > Connect** to **Settings > Application** ([#742](https://github.com/narrowstacks/flexdrum/issues/742)).
- Crop labels and the turn and flip buttons are next to the crop, not on the picture in it. A small crop shows only its number ([#718](https://github.com/narrowstacks/flexdrum/issues/718), [#719](https://github.com/narrowstacks/flexdrum/issues/719)).
- The tone curve shows the histogram of the picture behind it, which stays the same while you change the curve, and the values under the pointer. Drag the two end points to set the black point and the white point ([#723](https://github.com/narrowstacks/flexdrum/issues/723), [#822](https://github.com/narrowstacks/flexdrum/pull/822)).
- The histogram corners show a warning sign only when that end is clipped, with the percentage of clipped pixels ([#745](https://github.com/narrowstacks/flexdrum/issues/745)).
- The color balance sliders show their colors on the track ([#722](https://github.com/narrowstacks/flexdrum/issues/722)).
- When you scroll the inspector, the name of the section at the top stays in view ([#727](https://github.com/narrowstacks/flexdrum/issues/727)).
- The long explanations under **Negative**, **Sharpening** and **Show dust mask** moved into their info cards (the ⓘ button) ([#721](https://github.com/narrowstacks/flexdrum/issues/721)).
- Headings in Help are larger than the text and have more space above them, so you can find a part of a topic quickly. File names and commands show in a fixed-width font, and a box with a command shows a copy button when you point at it ([#916](https://github.com/narrowstacks/flexdrum/pull/916)).
- Previews stay at the left end of the filmstrip when you scroll the scans ([#678](https://github.com/narrowstacks/flexdrum/pull/678)).
- Results are easier to see: messages in the status bar, the archive check in the Library, scan warnings and the holder list show a green check, an amber triangle or a red cross next to the text. After the connection to a scanner breaks, the status bar says **Connection lost** ([#956](https://github.com/narrowstacks/flexdrum/pull/956)).
- Switches are easier to read in every theme, and panel buttons that are on are quieter, so **Scan** is the brightest button ([#744](https://github.com/narrowstacks/flexdrum/issues/744), [#747](https://github.com/narrowstacks/flexdrum/issues/747)).
- When **Check focus**, **Scan detail**, **Preview and scan** or **Paste** is not available, it is clearly dimmer, and its tooltip tells you why ([#713](https://github.com/narrowstacks/flexdrum/issues/713)).
- The smaller, less sharp picture that shows while you move a slider has no dust repair now, so fine detail no longer goes away and comes back. You can see dust in it until you release the slider ([#823](https://github.com/narrowstacks/flexdrum/pull/823)).
- **Conversion** is now the only name for what makes a picture from the scan (**FlexColor**, **Print** or **Flat**). Some places said "engine" ([#948](https://github.com/narrowstacks/flexdrum/pull/948)).
- In a narrow window, all buttons stay in the toolbar: some show only their icon. The main window has a minimum size ([#948](https://github.com/narrowstacks/flexdrum/pull/948)).
- Text across the app is shorter and clearer. Warnings about files, exports and linked scans say what you can lose, and errors say what to do next ([#858](https://github.com/narrowstacks/flexdrum/pull/858)).
- `flexctl inspect` reads only the file information and the previews it needs, so it checks large 3F files faster ([#577](https://github.com/narrowstacks/flexdrum/issues/577), [#852](https://github.com/narrowstacks/flexdrum/pull/852) by [@AngelaDMerkel](https://github.com/AngelaDMerkel)).

### Fixed

- **Stop and Quit** saves every scan that has arrived before Flexdrum quits, however long that takes. Before, a scan that had just arrived was lost ([#860](https://github.com/narrowstacks/flexdrum/issues/860)).
- If a scan could not be saved, for example because the disk is full, Flexdrum asks before you quit or close the scan. Before, it quit without a question and the scan was lost ([#867](https://github.com/narrowstacks/flexdrum/issues/867)).
- A scan that arrives when the output folder is not available, for example because its drive was unplugged, opens as not saved, and **Save As 3F** can save it to a different folder. Before, the scan was lost ([#871](https://github.com/narrowstacks/flexdrum/issues/871)).
- When the source scan of a linked export is missing and you select a different scan with **Locate Scan...**, Flexdrum asks before it uses that scan. Before, **Update Export** could put a different picture in the export ([#862](https://github.com/narrowstacks/flexdrum/issues/862)).
- **Update Export** and `flexctl update-export` no longer use a different scan that was saved over the source scan of an export. Before, they could put a different picture in the export ([#903](https://github.com/narrowstacks/flexdrum/issues/903)).
- **Detect Frames** no longer removes your crops when it finds no frames ([#861](https://github.com/narrowstacks/flexdrum/issues/861)).
- With the **Privacy** option on, the diagnostics bundle, **Copy diagnostics** and **Copy details** no longer contain the serial number of your scanner. The bundle never contains a network secret ([#859](https://github.com/narrowstacks/flexdrum/issues/859)).
- A crop with a fine rotation gives a scan with the aspect ratio that you select ([#833](https://github.com/narrowstacks/flexdrum/issues/833)).
- **Print** keeps the color of bright, strong colors on slides, such as yellow in sunlight. Before, they became almost white ([#838](https://github.com/narrowstacks/flexdrum/issues/838)).
- When a preview of a negative has only one crop, with **Print** or **Flat**, its scan keeps the automatic color fit of the preview. Before, it got a new fit from the crop alone and could look cooler or darker than the preview ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- New previews in **Print** and **Flat** get the look of the **Positive** or **Negative** setup. Before, most of the setup had no effect on them ([#275](https://github.com/narrowstacks/flexdrum/issues/275)).
- After Flexdrum reads the code on a holder, the scanner sends the holder back out. Before, the holder stayed in the scanner when no scan came after the read ([#555](https://github.com/narrowstacks/flexdrum/issues/555)).
- On Windows, when you disconnect the FireWire cable during a scan, Flexdrum shows at once that the scanner disconnected, with **Reconnect** ([#146](https://github.com/narrowstacks/flexdrum/issues/146)).
- **Auto** dust removal no longer removes power lines and other wires that cross the sky on a negative ([#676](https://github.com/narrowstacks/flexdrum/pull/676)).
- Setups such as **Vivid** and the sharpening setups now change the picture in **Print** and **Flat**, and positives in Print and Flat can be sharpened ([#681](https://github.com/narrowstacks/flexdrum/pull/681)).
- With the **FlexColor** conversion, **Auto** on the preview of a negative strip no longer uses the holder and the gaps between the frames to set the levels ([#818](https://github.com/narrowstacks/flexdrum/pull/818)).
- After a batch with a failed scan, the queue counts are correct, and **Scan** scans only the crops that do not have a scan yet ([#736](https://github.com/narrowstacks/flexdrum/issues/736)).
- When you scanned all the crops with the same settings, the button shows **Scan 2 crops again** and the queue does not count them as ready ([#717](https://github.com/narrowstacks/flexdrum/issues/717)).
- When a scanner error stops a scan, the message names the crop and shows first what to do ([#734](https://github.com/narrowstacks/flexdrum/issues/734), [#735](https://github.com/narrowstacks/flexdrum/issues/735)).
- After you draw crops, the status line tells you to click **Scan**. It no longer tells you to draw crops ([#714](https://github.com/narrowstacks/flexdrum/issues/714)).
- The **Resolution** menu no longer shows the same dpi two times ([#715](https://github.com/narrowstacks/flexdrum/issues/715), [#716](https://github.com/narrowstacks/flexdrum/issues/716)).
- The filmstrip scrolls when it has more pictures than it can show, also with a mouse wheel, and new scans come into view ([#677](https://github.com/narrowstacks/flexdrum/pull/677)).
- A crop whose scan failed shows a warning triangle in the filmstrip, so its mark no longer looks like the close button ([#738](https://github.com/narrowstacks/flexdrum/issues/738)).
- When the connection to the scanner is lost, the toolbar no longer shows **Use simulator** next to **Reconnect** ([#739](https://github.com/narrowstacks/flexdrum/issues/739)).
- With no scanner connected and no preview, the Scan panel no longer shows a holder, size and time that nobody set ([#708](https://github.com/narrowstacks/flexdrum/issues/708)).
- The queue no longer covers docked Help ([#737](https://github.com/narrowstacks/flexdrum/issues/737)).
- Help in the main window shows the topic title, also when you scroll the topic ([#743](https://github.com/narrowstacks/flexdrum/issues/743)).
- After **No Scanner Now**, the Welcome Guide ends with "Ready to open files." and counts only the steps that you need ([#709](https://github.com/narrowstacks/flexdrum/issues/709), [#710](https://github.com/narrowstacks/flexdrum/issues/710)).
- In light themes, the gray histogram of B&W film is dark enough to see ([#746](https://github.com/narrowstacks/flexdrum/issues/746)).
- When **Remove dust** is off, its choices show in gray, not in the accent color ([#724](https://github.com/narrowstacks/flexdrum/issues/724)).
- The Library details show the conversion as **FlexColor**, not "Classic" ([#729](https://github.com/narrowstacks/flexdrum/issues/729)).
- The unit in **Settings > View > Units** now applies to all crop sizes: also the labels on the picture, the crop list, the filmstrip and **Info**, which always showed centimeters ([#948](https://github.com/narrowstacks/flexdrum/pull/948)).
- With the **FlexColor** conversion, the reset button of a slider goes back to the value that a new picture starts with, and it shows only when the value is different ([#948](https://github.com/narrowstacks/flexdrum/pull/948)).
- A message about one mode or picture, such as "Preview ready", goes away from the status bar when you go to another mode or picture ([#948](https://github.com/narrowstacks/flexdrum/pull/948)).
- When you resize or move the window, an open sheet such as **Settings** no longer closes ([#947](https://github.com/narrowstacks/flexdrum/pull/947)).
- When you scroll in Settings or the Welcome Guide, the picture and the panels behind the window no longer move or zoom ([#953](https://github.com/narrowstacks/flexdrum/pull/953)).
- When you open the firmware import from Settings, Flexdrum goes back to Settings after it ([#953](https://github.com/narrowstacks/flexdrum/pull/953)).
- The **Scan** button no longer changes width while the scan percent counts up ([#669](https://github.com/narrowstacks/flexdrum/pull/669)).
- **Settings > Notifications** shows the **Dock icon** switch only on macOS. On Windows and Linux it did nothing ([#891](https://github.com/narrowstacks/flexdrum/issues/891)).
- On Windows and Linux, the firmware import lets you select a file: the FlexColor .zip, the installer or one firmware file. Before, it showed only folders. A new button, **Select folder...**, selects a folder. In a folder, Flexdrum uses the firmware files that are there before it opens a .zip or an installer ([#851](https://github.com/narrowstacks/flexdrum/issues/851)).
- On Windows and Linux, you can select files to import into the Library and into the setups, and select an application to open exports with. A new button next to **Import...** selects a folder. Before, the window showed only folders ([#905](https://github.com/narrowstacks/flexdrum/issues/905)).
- On Linux, headings and other bold text show in bold again when the system font is one file for all weights, such as Adwaita Sans on GNOME. Flexdrum then uses its own font, IBM Plex Sans ([#915](https://github.com/narrowstacks/flexdrum/issues/915)).
- 3F files that Flexdrum saves always say if **Remove dust** is on or off, so FlexColor does not have to assume it ([#830](https://github.com/narrowstacks/flexdrum/issues/830)).
- When a backup folder is not available, the archive check in the Library names the folder. If you stop the search for backup copies, the status says so ([#863](https://github.com/narrowstacks/flexdrum/issues/863)).
- The dust brush, its sizes and the orientation of a contact sheet no longer change when you click them while they show in gray ([#864](https://github.com/narrowstacks/flexdrum/issues/864)).
- After you pair with a scanner host from the toolbar, the status line tells you when the secret is not saved ([#865](https://github.com/narrowstacks/flexdrum/issues/865)).
- The count of failed files after a batch export no longer includes failures of earlier batches ([#865](https://github.com/narrowstacks/flexdrum/issues/865)).
- An empty filmstrip is a thin bar, so the viewer gets more space ([#711](https://github.com/narrowstacks/flexdrum/issues/711)).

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
