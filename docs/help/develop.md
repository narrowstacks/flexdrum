---
title: Develop a scan
description: The tools of Edit, from film type to dust repair and setups.
section: film
order: 10
elements: tool-sets, find-tool, bend-curve, tool-eye, tools-off, inspector, inspector-edge, tools-rail, section-film, section-conversion, section-light, section-balance, section-levels, section-outputlevels, section-curves, section-lut, section-noise, section-sharpening, section-dust, setups, develop-shelf, history
---
In [Edit](help:modes), the tools in the inspector change how Flexdrum turns the scan data into a picture. The changes apply to the selected pictures. They do not change the scan data, so you can change them again at any time.

![The Edit window: the picture in the middle, the tools Curves and Color balance at its right, and the rail with all tools at the right edge.](img/edit.webp)

The rail on the right side of the inspector has all tools. Click a tool to open it. It replaces the tool that was open before. Click it again to close it.

- **Film** has the film type and the conversion.
- **Light** has the exposure, the contrast and the tone sliders.
- **Balance** has the color balance and the saturation.
- **Levels** has the levels of the **FlexColor** and **Print** conversions, and the output levels of **FlexColor**.
- **Curves** has the tone curves.
- **Color** has the selective color correction of **FlexColor**.
- **Negative** and **LUT** are for negatives with **Print** or **Flat**.
- **Noise**, **Sharpen** and **Dust** have the noise reduction, the sharpening and the dust repair.
- **Info** has no adjustments. It shows the details of the scan, the density range and the roll.

A dot next to an icon tells you that the tool has changes on the selected picture. A tool that looks dimmer has nothing to change on this picture. Put the pointer on it to see why.

To use the rail with the keyboard, press Shift+Tab until it has the focus. Press the up and down arrow keys to move, and press Enter to open or close a tool.

### Find a tool by its name

1. Click **Find a tool** in the toolbar, select **View > Find a Tool**, or press **⌘K** (**Ctrl+K** on Windows and Linux).
2. Type a part of a name. The list shows the tools, the sliders and the menu commands that match.
3. Press the up or down arrow key to go to a result, and press Enter to open it. You can also click it.

A tool opens in Edit, and the inspector scrolls to a slider and marks it for a moment. The list also knows some names of FlexColor. For example, "gradation" finds **Curves** and "texture" finds **Sharpening**. A dimmed result does nothing now, and the list shows why. Press Esc to close the list.

### Make the inspector wider

Drag the left edge of the inspector to make it wider or narrower. A wide inspector has longer sliders, and the curve gets larger. Double-click the edge for the normal width. With the keyboard, press Shift+Tab until the edge has the focus, then press the left or right arrow key. Hold Shift for larger steps.

In a small window, the inspector becomes narrower so that the picture has more room. When you make the window larger, your width comes back.

### Use several tools at once

A tool can stay open when you open a different one. Use the two buttons at the end of its title:

- The pin keeps the tool open at the top of the tools. Click it again to let the tool go. A click on the tool in the rail also closes it. You can pin more than one tool, and you can drag a title to change their order.
- The card button moves the tool to a card over the picture. Drag the title of the card to move it. To put the tool back in the inspector, click the button in the title of the card.

![Curves and Color balance are pinned in the inspector, and Light is in a card over the picture.](img/edit-cards.webp)

Click the title of a tool to fold it, also when it is pinned or in a card. Flexdrum keeps your pinned tools and cards when you close it. The cards show in Edit only, and **View > Hide Panels** hides them too.

When you scroll the tools, the name of the section at the top stays in view. Click it to go back to the start of that section.

Under the tools, a shelf stays in view when you scroll:

- **Reset** sets all adjustments of the selected pictures back to the look of a new scan. The arrow next to it resets one part only, or everything. The section **Reset** below explains each one.
- **Copy**, **Paste** and **Paste some...** copy the adjustments of one picture to other pictures. **Paste some...** lets you select the groups to paste. These are also in the **Edit** menu.

Each slider shows its label and its value on one row. A reset button shows at the end of the row when the value is changed, or when the pointer is on the row. Click the reset button, or double-click the slider, to set it back to its start value. To type an exact value, click the value, type the number and press Enter. Press Esc to keep the old value. Some FlexColor values can go past the end of the slider when you type them: the selective colors (-500 to 500), the unsharp mask amount (-200 to 999) and Auto % (-50 to 95).

### Save sets of tools

A set opens the tools for one job together and closes the others. It changes only which tools show. It never changes the picture.

Click **Sets** below the rail and select a set. Flexdrum has two sets at the start: **Color** has **Curves** and **Color balance**, and **Cleanup** has **Dust**, **Noise reduction** and **Sharpening**. A check mark shows the set that is open now.

To make your own set:

1. Open the tools that you use together. Pin them, or move them to cards.
2. Click **Sets** and select **Save open tools...**.
3. Type a name and press Enter.

The menu also has **Replace with open tools**, **Rename** and **Delete** for each set.

### See the picture without one tool

Click the eye in the title of a tool to see what the tool does to the picture. The viewer then shows the picture without that tool. Click the eye again to show the tool. You can turn off more than one tool.

This changes only what you see. The file, the history, exports and thumbnails stay the same. The status bar shows the names of the tools that are off, and a click there shows them all again. The tools also come back when you select another picture or leave Edit. If you change a tool that is off, it comes back at once.

**Levels** and **Curves** also have a switch below the title. That switch is different: it changes the file and your exports.

## Reset

**Reset** sets the sliders, the levels, the curves, the color, the sharpening and the dust settings back to the look of a new scan. If you have a setup for new previews, the look includes it. The other parts of the picture stay as they are. To reset them, click the arrow next to **Reset**:

- **Reset Crops** removes the crops of a preview, or the crop of a scan.
- **Reset Rotation** removes the turns and flips of a preview. A scan goes back to the rotation that it had after the scan.
- **Reset Film Type** and **Reset Conversion** go back to the film type or the conversion that the picture started with. If one of them changes, Flexdrum makes a new fit, and the adjustments also go back to the start.
- **Reset Dust Marks** removes the marks of the dust brush.
- **Reset Roll Fit** gives the picture its own fit, not the fit that it shares with a roll or a batch.
- **Reset Everything** does all of these and also resets the adjustments.

If you open a file that is not in the library, its start is how it was when you opened it. The commands are also in **Image > Reset**. Each one is one step for **Edit > Undo**.

## Film

Select the film type: **Positive**, **Color negative**, **B&W negative** or **B&W positive**. **Auto** selects the film type from each preview. It looks for an orange film base and for neutral film. If Auto is not sure, the film type does not change.

## Conversion

The conversion turns the scan data into a positive picture.

- **FlexColor**: the correction of FlexColor 4.8, as in the original app.
- **Print**: on negatives, removes the film base in density space and gives contrast like a print. A color negative with low contrast stays a little soft, so its colors do not become too strong. On positives, it sets the white balance in linear light and keeps the hue of soft highlights. Nothing clips.
- **Flat**: a flat positive with no clipping, for work in other software. On negatives, the clear film around the picture stays a little lighter than black, but not with a roll fit.

For negatives, **Sample neutral** sets the color balance from a gray or white in the picture. **Fit roll** makes one fit for the frames of a roll, so that they match. It uses the scans that you marked in the filmstrip. If you marked only one, it uses all open scans of that roll, but not the scans with **Use roll fit** off. **Match reference** fits exposure, balance and contrast to a lab scan or a photo of the same frame. The match is a start point. It takes a LUT off the picture, because the LUT would change the matched colors.

**Auto** gives a scan its own fit, but the scan stays on its roll. To go back to the fit of the roll, select **Use roll fit**. If you change the conversion, the scan also stays on its roll. After a change from **Print** to **Flat**, click **Fit roll** to make a new fit for **Flat**. It keeps more of the darkest and lightest tones. The **FlexColor** conversion does not use the roll fit, but **Print** and **Flat** use it again when you change back.

When you change back to **FlexColor**, the picture gets the last **FlexColor** settings that it had. These can be the levels and curves from the FlexColor file. To fit the levels again, click **Auto**.

After a match, **Strength** sets how much of it applies. Changes that you make after the match stay. **Auto** and a new roll fit end the match, and then the slider goes away. **Compare with reference** shows the reference on the left of the viewer and the picture on the right. Move the divider to compare the same place in the two. Flexdrum does not save the reference, so after you close the picture, match it again to compare.

**Export look as LUT** saves the color and tone of this develop as a .cube 3D LUT, for Resolve, Photoshop, darktable and other applications. A LUT does not contain sharpening or dust repair.

## Light

**Exposure** and **Contrast** change the whole picture. **Auto** fits the levels to the selected crop or to the whole picture. On color negatives, it ignores the film holder in the crop. A new preview already has this fit, so **Auto** does not change it. With **Print** and **Flat**, if a preview of one negative has only one crop, its scan keeps the fit of the preview. The colors then match the preview. Click **Auto** or **Reset** to fit that scan again on its own. The button then shows a check mark until the next change. **Auto** keeps your exposure, contrast, tone and color changes. On negatives, it fits the film base and the ranges. On color negatives, it also looks for the grays in the picture and makes them neutral. If the picture has no grays, a color cast can stay: use **Sample neutral** or the color sliders.

With **Print**, on negatives and on positives, four more sliders change one part of the tones each. At 0 a slider changes nothing. A positive value makes its tones brighter, and a negative value makes them darker.

- **Highlights** changes the bright tones. Pure white does not change.
- **Shadows** changes the dark tones. Pure black does not change.
- **Whites** changes the brightest tones, up to pure white. If the brightest parts are white with no detail, set a negative value. If the scan has detail there, it comes back.
- **Blacks** changes the darkest tones, down to pure black. If the darkest parts are black with no detail, set a positive value.

For positives with **Print**, **Dark detail** makes the detail in the darkest parts of a slide easier to see. It does not change the bright and middle tones. It measures the noise of the scan and starts above it, so it changes a scan with much noise less. To make the noise weaker, use **Noise**. At 0 % it changes nothing.

With **FlexColor**, the sliders are the ones of the original application. The switch **Contrast, brightness, shadow depth** turns these three sliders off and keeps their values, so that you can compare. When you move one of the sliders, the switch turns on again.

## Color balance

Color balance is for pictures with color. Its name on the rail is **Balance**.

With **Print** and **Flat**, a pad shows above the sliders. Drag its point to the left to make the picture cooler, or to the right to make it warmer. Drag it up to add magenta, or down to add green. Double-click the pad to reset it. After a click on the pad, press an arrow key to move the point one step. Hold Shift to move it ten steps.

The pad changes **Temperature** and **Tint** together. These are the sliders:

- **Saturation** makes the colors stronger or weaker. At 100 % you get the colors of the film. At 0 % the picture is gray. Grays and whites do not change.
- **Temperature** is the color of the light, in kelvin. The fit starts at 5500 K, the daylight that color film is made for. If the light was warm, for example a tungsten lamp at about 3200 K, set a lower value to make the picture cooler. Set a higher value to make the picture warmer.
- **Tint** corrects a green or magenta cast. If the light was green, for example from fluorescent tubes, set a positive value to add magenta. Set a negative value to add green.
- The three color sliders (**Red** to **Cyan**, **Green** to **Magenta** and **Blue** to **Yellow**) set the balance of each color. The two colors show at the two ends of each slider, and the slider shows the colors from one end to the other. Move it toward the color that you want more of. The **Temperature** slider goes from blue to amber and the **Tint** slider from green to magenta. They change the same balance as Temperature and Tint, so all five sliders move together. Use them for a cast that Temperature and Tint do not correct.

The fit already balances the colors of each frame, so a fitted picture shows 5500 K, whatever the light was. Temperature and Tint are corrections from the fit, not measurements of the light. **Sample neutral** also moves Temperature and Tint.

To remove a color cast, click **Sample neutral** and then click a gray or a white in the picture. **Save neutral** keeps this balance as a preset for other pictures.

With **FlexColor**, Color balance has **Saturation**, **Sample neutral** and the presets. The levels of each channel are in Levels.

## Levels

Levels shows when **Conversion** is **FlexColor** or **Print**. **Flat** has no levels, but it can use Curves.

The histogram shows the tones before the levels, on the FlexColor scale of 0 to 255. It stays the same while you change the levels. The three handles below it are:

- The black handle, **Shadow**: this level and the darker levels become black.
- The gray handle, **Midtone**: move it to the left to make the middle tones lighter, or to the right to make them darker. Black and white do not change.
- The white handle, **Highlight**: this level and the lighter levels become white.

Drag a handle, or use the sliders below the histogram. Double-click a handle to reset it. The button with the round arrow next to the pickers resets all the levels.

The levels change the picture first, and the curves then change the result. Thus the histogram behind the curve shows the tones after the levels.

With **FlexColor**, **Auto** sets Shadow and Highlight from the histogram of the selected crop. With **Print**, the conversion fits the picture before the levels. Thus the levels start at 0 and 255, and **Auto** keeps the levels that you set. **Sample neutral** gives all channels the same levels, because different levels would put a color cast back. A match to a reference removes the levels.

When you change the conversion, the levels start again. A change back to **FlexColor** brings back its last levels.

Select **Red**, **Green** or **Blue** to set the levels of one channel. The gray handle is then the **Neutral point**: it sets the gray of that channel. With **FlexColor**, the **Gray** picker sets the same value.

With **FlexColor**, **Shadow** and **Highlight** below **Auto %** set how much of the histogram **Auto** cuts off at each end. A negative value keeps free space at that end instead.

The switch **Levels and midtone** turns off the levels, Midtone, the neutral point and the output levels, and keeps their values.

## Output levels

Output levels shows only with the **FlexColor** conversion. **Minimum** and **Maximum** are the values that Shadow and Highlight get in the picture, from 0 to 255. For example, set Maximum to 245 to keep detail in paper white. You can set all channels together, or one channel.

The two rows below the sliders set what occurs to tones outside Shadow and Highlight. They change the picture only when Minimum is more than 0, or Maximum is less than 255.

- **Cut-off**: the tones stay at Minimum or Maximum.
- **Round-off**: the tones spread evenly between Minimum and black, or between Maximum and white.
- **Force black** and **Force white**: the tones become fully black or fully white.

## Curves

The FlexColor gradation curves, from 0 to 255. The histogram of the picture before the curves shows behind the curve. It stays the same while you change the curve, so you always see the original tones. R, G and B show the histogram of their channel. C, M and Y show the histogram of the opposite channel. When you move the pointer over the curve, the input and the output show below it.

1. Click the curve to add a point. A curve can have up to 10 points.
2. Drag a point to move it.
3. Double-click a point to remove it.

The two end points are the black point and the white point. To make the dark tones black, drag the lower left point to the right. To make the bright tones white, drag the upper right point to the left. To make black lighter or white darker, drag an end point up or down. Double-click an end point to put it back in its corner.

To change a tone where you see it in the picture, click **Bend on picture** below the curve. The pointer changes to an arrow that points up and down. Then press on the picture and drag up or down: the curve moves at that tone. If the curve has a point near the tone, that point moves. If not, the curve gets a new point. A click with no drag only marks the tone on the curve. To stop, press Esc or click the button again. While it is on, the mouse wheel still zooms, and a drag with the middle button or with Alt held still moves the picture.

To move a point one level at a time, click it and press an arrow key. Hold Shift to move it 10 levels.

**RGB** changes all the channels together. The switch **Use the curves** turns all the curves off and keeps their points.

**Save** keeps all the curves of the picture as a setup, without the other adjustments. To use these curves on a different picture, click **Setups**, select the setup and click **Apply**. To write the setup as a FlexColor file, click **Export...** in the list. The curve files of FlexColor (its Gradation Curves folder) show in the same list after you import them.

## Color

See [Color and color management](help:color).

## LUT

A LUT is a file (.cube) that contains a look, for example one from a video or photo application. **LUT** puts this look on the finished picture, after all the other adjustments. It is available for color negatives with **Print** and **Flat**.

1. Click the menu in the **LUT** section and select **Load LUT file...**.
2. Select the .cube file. Flexdrum keeps a copy of it, so the LUT stays in the menu.
3. Set how much of the look applies with **Strength**.

To remove the LUT, select **None** in the menu.

Use LUTs that are made for sRGB or Rec.709 pictures. A LUT for log video from a camera gives wrong colors. Only 3D LUTs work.

A scan file contains the name of its LUT, not the LUT itself. If you open the scan on a different computer, load the same .cube file there. Until then, the picture shows without the LUT, and Flexdrum does not export it. A flat positive for other editors does not contain the LUT. FlexColor does not read it.

## Noise reduction

Film grain and color specks are easiest to see at 100%. Set the noise reduction in that view.

With **Print** and **Flat**, all changes start with these sliders:

- **Grain** makes the grain in the brightness weaker. **Color noise** makes color specks weaker and does not change the brightness. At 0%, each one is off.
- **Grain size** and **Color size** set how large the grain and the specks can be. The sizes are in microns on the film, so the result is the same at all resolutions. If large grain or color spots stay, increase the size.
- **Keep detail** protects edges from the grain reduction. If edges become soft, increase the value.
- **Highlights / Shadows** moves the effect to the light tones or to the dark tones. In the center, all tones get the same effect.

In a small view, the grain is too small to see, and the noise reduction does not change the picture. The noise reduction comes before the sharpening, so the sharpening does not bring back the grain.

With **FlexColor**, this section has the **Color noise filter** of FlexColor. **Strength** is the size of the filter in pixels, from 0 to 5. At 0, the filter does nothing. The filter does not work in small previews. Files keep these settings as FlexColor does, so FlexColor can read them.

**Grain filter** is also from FlexColor. The filter works on the scan data before the conversion, with all three conversions. In FlexColor, this filter works only with dust removal on. In Flexdrum, the filter also works when **Remove dust** is off. FlexColor does not save the grain filter in its files, so a file that you save for FlexColor does not contain it.

## Sharpening

The FlexColor sharpening works as in FlexColor 4.8: **Grain limit** protects fine grain, and **Dark limit** protects the shadows. The modern sharpening works on the brightness in linear light. Its radius is on the film, so the result is the same at all resolutions. To judge the sharpening, view the picture at 100%.

## Dust

When **Remove dust** is off, the **Detector** and **Fill** choices show in gray, and you cannot change them. The FlexColor detector finds specks that are different from the area around them. **Auto** finds dust and scratches of all sizes. Dust is on the film, so its edges are sharp. The lens of the camera makes the edges of small things in the picture softer. **Auto** keeps these things, for example lamps, reflections, stands and cables. It also keeps wires that go through an insulator or in front of a roof. **Texture** repairs from the film nearby, with its grain.

### AI dust detector

The AI detector is an optional 12 MB download for negatives. It finds hairs and lint that the other detectors can miss, and it adds the scratches that **Auto** finds. To get it, click **Download** in the **Dust** section, in the Welcome Guide or in **Settings > Application**. If you click **Hide** in the **Dust** section, the detector is still available in **Settings > Application**. You can also remove it there.

1. Open the scan of a negative and turn on **Remove dust**.
2. Set **Detector** to **AI**. Flexdrum reads the scan in the background, and a bar shows how far it is. This can take some minutes for a large scan. Until then, you see the marks from **Auto**. You also see them for a short time after you change **Level**.
3. To see what the detector found, select **Show dust mask**. Click a spot to reject it.

Flexdrum keeps the result, so a change of **Level** or a brush stroke does not start the detector again. An export waits for the detector if the scan has no result yet. The detector works on your computer and sends nothing.

The AI detector can mark small bright things in the picture, such as lamps. Look at the marks before you export. On slides and previews, **Auto** finds the dust. If you open the scan on a computer without the download, **Auto** finds the dust there too, and Flexdrum tells you after an export.

The detector is [film-dust](https://github.com/gradusnikov/film-dust) by gradusnikov, with the MIT license.

### Dust in the picture while you edit

While you move a slider, Flexdrum shows a smaller, less sharp picture without dust repair, so you can see dust in it. The repair shows again when you release the slider. The **Dust** sliders show the repair while you move them.

## History

**History** shows the steps of the selected picture, with the newest step at the top. The name of a step says what changed, for example "Saturation 120%". Click a step to go back to it. **Snapshot** keeps the current adjustments with a name, and **Virtual copy** makes a second version of the picture. Only pictures in the library have a history.

Click **History** in the toolbar or select **View > History** to show it in a panel over the picture, next to the inspector. The tools stay in view. To close the panel, click **History** again or press Esc.

## Setups

A setup is a named group of settings that you apply to the selected pictures. You can import the setups of FlexColor. FlexColor setups develop with the FlexColor conversion.

Click **Setups** in the toolbar to show the list in a panel over the picture. It opens in the same place as **History**, and only one of them is open at a time. To close it, click **Setups** again or press Esc.

A tool setup changes only one tool, for example the sharpening or the sliders. Tool setups contain FlexColor values. With the Print and Flat conversions, Flexdrum changes these values into the values of the conversion: the contrast becomes the Print contrast, the saturation becomes the saturation of the conversion, and the unsharp mask becomes the sharpening of the conversion. Curves apply to all conversions. The Print and Flat conversions do not use brightness, levels or color correction from a setup. When you select a setup, its box shows the parts that the conversion of the picture does not use.

To see a setup on the selected picture before you apply it, put the pointer on the setup in the list or on **Apply**. The viewer shows the picture with the setup and the name of the setup. The histogram does not change. When you move the pointer away, the picture shows as before. Click **Apply** to keep the setup.

New pictures can start from a setup. Select a setup, then click a button in its box:

- **Positive** or **Negative**: new positive or negative pictures start from this setup. The list marks it with **+** or **-**.
- The short name of a film stock, for example **P400**: new pictures on this film stock start from this setup. The list marks it with the short name. This button shows when the current roll has a film stock that Flexdrum knows. The setup of the film stock is used before the **+** and **-** setups.

A new preview starts from its setup, and so does the scan of a crop that has its own film type or conversion. The other crops use the adjustments of the preview. The film type and the conversion stay as you selected them for the scan. **Use film defaults** in **Roll** also applies the setup of the film stock to the selected picture.

When the list of setups is longer than its box, the wheel scrolls the list.
