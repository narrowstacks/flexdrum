//! The app's icons: a hand-picked set of Lucide icons (ISC license) on top of the component
//! library's own, so the binary carries only what the UI draws.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

pub use gpui_kit::assets::IconName;

gpui_kit::assets::icon_assets!(
    AppIcons,
    [
        Aperture,
        Bell,
        Blend,
        Box,
        Bookmark,
        BookmarkPlus,
        Bug,
        ArrowDownToLine,
        ArrowUpDown,
        ArrowUpToLine,
        Cable,
        ChartColumn,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        CircleCheck,
        CircleQuestionMark,
        CircleX,
        Clipboard,
        ClipboardPaste,
        Clock,
        Columns2,
        Contrast,
        Copy,
        CopyPlus,
        Cpu,
        Crop,
        Ellipsis,
        Eye,
        EyeOff,
        Film,
        FlipHorizontal2,
        FolderCog,
        FolderInput,
        FolderOpen,
        Frame,
        Grip,
        Grid3x3,
        Hand,
        HardDriveDownload,
        Image,
        ImageDown,
        Info,
        KeyRound,
        Keyboard,
        Layers,
        LayoutList,
        LibraryBig,
        Link,
        ListOrdered,
        LoaderCircle,
        Lock,
        LockOpen,
        Maximize2,
        Minus,
        Palette,
        PanelBottom,
        PanelLeft,
        PanelRight,
        PictureInPicture2,
        Pin,
        Pipette,
        Plus,
        RectangleHorizontal,
        RectangleVertical,
        Redo2,
        RefreshCw,
        RotateCcw,
        RotateCcwSquare,
        RotateCw,
        RotateCwSquare,
        Save,
        Scan,
        ScanLine,
        ScanSearch,
        Search,
        Settings,
        SlidersHorizontal,
        Spline,
        Sun,
        SquareArrowOutUpRight,
        SquareDashed,
        Trash,
        TriangleAlert,
        Undo2,
        Unplug,
        WandSparkles,
        Wifi,
        X,
        ZoomIn,
        ZoomOut,
    ]
);

/// The app's icons first, then the component library's defaults.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = AppIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(AppIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every icon the app draws is Lucide at its stroke 2 (the component library's own window
    /// controls aside).
    #[test]
    fn icons_are_lucide_stroke_2() {
        let paths = Assets.list("icons/").unwrap();
        assert!(paths.len() > 100);
        for path in paths {
            if path.starts_with("icons/window-") || path.as_ref() == "icons/github.svg" {
                continue;
            }
            let svg = Assets.load(&path).unwrap().unwrap();
            let svg = std::str::from_utf8(&svg).unwrap();
            assert!(svg.contains(r#"stroke-width="2""#), "{path}");
        }
    }
}
