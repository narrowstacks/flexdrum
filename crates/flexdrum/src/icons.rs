//! The app's icons: a hand-picked set of Lucide icons (ISC license) on top of the component
//! library's own, so the binary carries only what the UI draws.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

pub use gpui_kit::assets::IconName;

gpui_kit::assets::icon_assets!(
    AppIcons,
    [
        Aperture,
        Bookmark,
        BookmarkPlus,
        ArrowDownToLine,
        ArrowUpToLine,
        Cable,
        ChartColumn,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        ChevronUp,
        CircleCheck,
        CircleX,
        Clipboard,
        ClipboardPaste,
        Clock,
        Columns2,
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
        Hand,
        HardDriveDownload,
        Image,
        ImageDown,
        Info,
        Keyboard,
        Layers,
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
        SquareDashed,
        Trash,
        TriangleAlert,
        Undo2,
        Unplug,
        WandSparkles,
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
