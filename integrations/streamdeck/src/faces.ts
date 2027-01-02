// What the keys look like: the icon in the app's colors, with two corners of the scan frame
// when a command is switched on. Stream Deck writes the title over the lower half, in the font that the person chose.
import * as lucide from "lucide-static";

const AMBER = "#f2a93b";
const LIGHT = "#ebe7e1";
const DARK = "#17171a";

const COMMANDS: Record<string, string> = {
  Open: lucide.FolderOpen,
  Save: lucide.Save,
  SaveAs: lucide.Save,
  SaveForFlexColor: lucide.Save,
  ExportTiff: lucide.Share,
  ExportToOutput: lucide.Share,
  ExportMarked: lucide.Share,
  UpdateExport: lucide.RefreshCw,
  ContactSheet: lucide.LayoutGrid,
  CloseDocument: lucide.X,
  Undo: lucide.Undo2,
  Redo: lucide.Redo2,
  CopySettings: lucide.Copy,
  PasteSettings: lucide.ClipboardPaste,
  Preferences: lucide.Settings,
  DetectFrames: lucide.Frame,
  AddDetectedFrames: lucide.Frame,
  CropScan: lucide.Crop,
  DeleteCrop: lucide.Trash2,
  ClearCrops: lucide.Trash2,
  CycleAspect: lucide.Proportions,
  SwapCropOrientation: lucide.RotateCwSquare,
  ResolutionUp: lucide.Plus,
  ResolutionDown: lucide.Minus,
  FilmPositive: lucide.Film,
  FilmColorNeg: lucide.Film,
  FilmBw: lucide.Film,
  FilmBwPositive: lucide.Film,
  FilmAuto: lucide.Film,
  EngineClassic: lucide.Blend,
  EnginePrint: lucide.Blend,
  EngineFlat: lucide.Blend,
  Preview: lucide.Eye,
  Scan: lucide.ScanLine,
  PreviewAndScan: lucide.ScanEye,
  Cancel: lucide.CircleStop,
  AutoAdjust: lucide.WandSparkles,
  ResetEdits: lucide.RotateCcw,
  PickScan: lucide.Flag,
  RejectScan: lucide.FlagOff,
  UnflagScan: lucide.Minus,
  RotateLeft: lucide.RotateCcwSquare,
  RotateRight: lucide.RotateCwSquare,
  RotateAllLeft: lucide.RotateCcwSquare,
  RotateAllRight: lucide.RotateCwSquare,
  FlipHorizontal: lucide.FlipHorizontal2,
  RateNone: lucide.StarOff,
  Rate1: lucide.Star,
  Rate2: lucide.Star,
  Rate3: lucide.Star,
  Rate4: lucide.Star,
  Rate5: lucide.Star,
  ModeScan: lucide.ScanLine,
  ModeLibrary: lucide.LayoutGrid,
  ModeEdit: lucide.SlidersHorizontal,
  FindTool: lucide.Search,
  ZoomIn: lucide.ZoomIn,
  ZoomOut: lucide.ZoomOut,
  ZoomFit: lucide.Maximize,
  ZoomActual: lucide.Scan,
  ZoomToCrop: lucide.ScanSearch,
  NextCrop: lucide.ArrowRight,
  PreviousCrop: lucide.ArrowLeft,
  NextDocument: lucide.ArrowRight,
  PreviousDocument: lucide.ArrowLeft,
  ToggleCompare: lucide.SquareSplitHorizontal,
  ToggleHistogram: lucide.ChartArea,
  ToggleClipShadows: lucide.Moon,
  ToggleClipHighlights: lucide.Sun,
  ToggleSurvey: lucide.Columns3,
  ToggleHistory: lucide.History,
  ToggleLeftPanel: lucide.PanelLeft,
  ToggleRightPanel: lucide.PanelRight,
  ToggleFilmstrip: lucide.PanelBottom,
  HidePanels: lucide.Maximize2,
  ToggleHelp: lucide.CircleQuestionMark,
  ResetEverything: lucide.RotateCcw,
  ToggleFocusMap: lucide.Focus,
  ToggleFocusPeaking: lucide.Focus,
  ToggleGrid: lucide.Grid3x3,
  ToggleDensitometer: lucide.Pipette,
  ToggleFullScreen: lucide.Expand,
};

export const OTHER = {
  up: lucide.Plus,
  down: lucide.Minus,
  reset: lucide.RotateCcw,
  slider: lucide.SlidersHorizontal,
  setup: lucide.Palette,
};

export function commandIcon(name: string): string {
  return COMMANDS[name] ?? lucide.Zap;
}

export type Look = {
  icon: string;
  /** Switched on: a check mark in the menu. */
  on?: boolean;
  /** It does nothing now. */
  dim?: boolean;
  /** 0 to 100: a bar along the lower edge. */
  percent?: number | null;
};

export function face({ icon, on = false, dim = false, percent }: Look): string {
  const shapes = icon.slice(icon.indexOf(">", icon.indexOf("<svg")) + 1, icon.lastIndexOf("</svg>"));
  const color = on ? AMBER : LIGHT;
  const corners = on
    ? `<path d="M8 30V16a8 8 0 0 1 8-8h14M114 8h14a8 8 0 0 1 8 8v14" fill="none" stroke="${AMBER}" stroke-width="5" stroke-linecap="round"/>`
    : "";
  const bar =
    percent == null
      ? ""
      : `<rect x="16" y="84" width="112" height="6" rx="3" fill="#3a3a40"/><rect x="16" y="84" width="${Math.max(6, (112 * percent) / 100)}" height="6" rx="3" fill="${AMBER}"/>`;
  return (
    `<svg xmlns="http://www.w3.org/2000/svg" width="144" height="144" viewBox="0 0 144 144">` +
    `<rect width="144" height="144" fill="${DARK}"/>${corners}` +
    `<g transform="translate(45 18) scale(2.25)" opacity="${dim ? 0.35 : 1}" fill="none" stroke="${color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${shapes}</g>` +
    `${bar}</svg>`
  );
}

/** `text` in at most `lines` lines that fit on a key. */
export function wrap(text: string, lines = 2, width = 11): string {
  const out: string[] = [];
  for (const word of text.split(/\s+/).filter(Boolean)) {
    const last = out.at(-1);
    if (last !== undefined && last.length + 1 + word.length <= width) out[out.length - 1] = `${last} ${word}`;
    else out.push(word);
  }
  const cut = (s: string, more: boolean) =>
    s.length > width || more ? `${s.slice(0, width - 1).trimEnd()}\u2026` : s;
  return out
    .slice(0, lines)
    .map((s, i) => cut(s, i === lines - 1 && out.length > lines))
    .join("\n");
}
