# Bundled fonts

`IBMPlexSans-Regular.ttf` and `IBMPlexSans-SemiBold.ttf` are IBM Plex Sans 1.1.0, unchanged, from
<https://github.com/IBM/plex/releases> (`ibm-plex-sans.zip`, `fonts/complete/ttf`). They are
licensed under the SIL Open Font License 1.1 (`OFL.txt`).

Only the Linux build embeds them. The app loads them when none of GPUI's UI font families is
installed (a bare container or a minimal window-manager install), so it can start instead of
panicking (#552), and when the family it would use is a variable font such as Adwaita Sans, which
GPUI draws with no bold on Linux (#915). IBM Plex Sans is the family GPUI's `.SystemUIFont` names on Linux.
