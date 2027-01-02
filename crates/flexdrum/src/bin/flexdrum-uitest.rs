//! Offscreen UI test harness: opens the real Flexdrum window without showing it on any
//! display, plays a script of input events, and writes screenshots rendered directly on the GPU.
//! Works with the screen asleep or locked, so the UI can be tested unattended.
//!
//! Usage: `flexdrum-uitest [--size WxH] [--scale S] [SCRIPT]`  (reads stdin when SCRIPT is
//! omitted or `-`). The window size is fixed at launch: macOS applies resizes on its run loop,
//! which this harness does not spin, so test small layouts with `--size`. `--scale 2` lays the
//! window out for a 2x screen whatever screen it is on, for `bench` (docs/perf/panning.md): the
//! layout and the tiles the viewer asks for are those of a 2x screen, but the GPU still draws
//! into a surface of the screen's own scale, so screenshots are not of the whole window.
//!
//! With FLEXDRUM_UITEST_CHECK_STALE set, every command is followed by a check that the frame
//! drawn from the last one (GPUI Fast reuses views nothing changed) matches a full redraw.
//! With FLEXDRUM_UITEST_TIMES set, each line's run time goes to stderr. With
//! FLEXDRUM_UITEST_ANIMATE set, animations get their frame callbacks and move between draws.
//! Scripts run under the Full performance profile, whatever the machine, unless
//! FLEXDRUM_UITEST_PROFILE says `reduced` or `auto`.
//! FLEXDRUM_UITEST_GUIDE_SEEN starts as someone who saw the welcome guide before its beta notice.
//! FLEXDRUM_UITEST_NO_SECRETS makes the credential store refuse every secret.
//!
//! Script commands, one per line (a lone `#` starts a comment, see `strip_comment`; coordinates are window points
//! of the macOS layout, below the Windows and Linux menu row: see `menu_row`):
//! A line that starts with `[mac] ` runs on macOS only; one that starts with `[not-mac] `
//! runs everywhere else (for what only one platform has, such as the system accent color).
//!
//!   click X Y [MODS]       left click; MODS: any of shift, secondary (cmd/ctrl), alt
//!   click-part ID PERCENT  left click PERCENT of the way across ID (10: near its left edge)
//!   right-click-id ID      right click on ID (opens its context menu)
//!   double-click X Y       left double-click (a click, then a second with a click count of 2)
//!   double-click-id ID [DX]
//!                          double-click DX points right of the center of ID (default 0)
//!   drag X1 Y1 X2 Y2 [MODS]
//!                          left-button drag in 12 steps, MODS held throughout
//!   drag-onto ID TARGET    left-button drag from the center of ID to the center of TARGET, which
//!                          must show without a scroll
//!   move X Y               mouse move
//!   scroll X Y DY          scroll the area under X Y down by DY points (negative: up), as a
//!                          trackpad does (pixel deltas)
//!   scroll-id ID DY        scroll the area under the middle of the visible part of ID down by
//!                          DY points (ID is not scrolled into view first)
//!   wheel X Y LINES        a mouse wheel over X Y, LINES line steps as the platform reports
//!                          them (in the viewer, positive zooms in)
//!   pinch X Y DELTA        trackpad pinch about X Y (0.1: zoom in 10 %, negative: out)
//!   keys KEYSTROKES        e.g. `keys secondary-z escape` (secondary = cmd on macOS, ctrl elsewhere)
//!   type TEXT              typed characters
//!   wait MS                let the app run for MS milliseconds
//!   idle [SECONDS]         wait until nothing is scanning, rendering or saving (default 120 s)
//!   shot PATH.png          screenshot of the window; a relative PATH goes under
//!                          $FLEXDRUM_UITEST_SHOTS or out/ui-shots, folders are created
//!                          (skipped on Windows, where GPUI cannot read the window back)
//!   shot-help PATH.png     the same for the help window, when help is open in its own window
//!   record PATH.mp4 SECONDS [FPS]
//!                          video of the window for SECONDS (default 30 fps) through ffmpeg;
//!                          real-time pacing: a frame that comes late repeats the last one.
//!                          Needs ffmpeg; build the harness with --release for smooth video
//!                          (a debug build captures about 8 fps, release over 150)
//!   state                  print the window's state as text
//!   sim                    connect the simulator and take a preview
//!   sim-hold [FRACTION]    hold the next scan (preview or batch job) right after it sends a
//!                          live band, until `sim-release`: mid-scan states such as
//!                          `live: Preview partial rendered` and `busy: true` then stay put for
//!                          `wait-for` and `expect` instead of racing the scanner. Arm it before
//!                          the command that starts the scan. With FRACTION (0..1) it holds at
//!                          the first band that takes the run (a batch as a whole) that far
//!   sim-fail N             the Nth job (from 1) of the next batch fails when the scanner
//!                          reaches it, with a made-up scanner error
//!   sim-fault SPEC ...     make the simulator misbehave (see `SimFaults::apply`): `unplug`,
//!                          `unplug-after=READS` (image READs, so mid-scan), `replug`, `stall`,
//!                          `stall-after=READS`, `busy=N`, `busy-reads=N`, `busy-status=[OP:]N`
//!                          (N may be `forever`), `sense=[OP:]CODE,...` (hex),
//!                          `holder=CODE|none` (swap the holder in the drum now, CODE in hex),
//!                          `holder-after=READS:CODE|none` (swap it during a scan),
//!                          `slow-lines=N` (scans N lines per command), `line-counter-off`,
//!                          `lit-dark` (dark reads lit until the drum is moved home)
//!   render-hold            keep new renders of the viewer's picture back until `render-release`, to
//!                          see what shows until one is ready (no `idle` in between)
//!   render-release         let held renders land
//!   load-hold              keep the full pixels of scans that open from now on back until
//!                          `load-release`, to see the picture that shows until then (no `idle` in
//!                          between)
//!   load-release           let held pixels land
//!   notify-advance SECS    check the running batch for a stall as if SECS seconds had passed
//!   notify-click N         click the Nth notification (from 1) recorded so far: opens the queue
//!                          on its job. Notifications are only recorded here, never posted; they
//!                          show in `state` as `notify N: kind | title | text | job | outcome`
//!   expect-end LABEL | TAIL  fails unless the state line starting with LABEL ends with TAIL (a
//!                          list whose start is not fixed, like `log order`)
//!   sim-step FRACTION      let a held scan go on and hold it again at FRACTION (a batch as a
//!                          whole): steps through a batch one job at a time, with no gap in
//!                          which a fast scan could run on
//!   sim-release            let a held scan finish (and disarm a hold that has not caught one)
//!   host-start SECRET      start a scanner host (the simulator, at the app's sim speed) on this
//!                          machine with SECRET and put its address in Settings > Connect >
//!                          Network scanner; from then on `sim-hold`, `sim-step`, `sim-release`
//!                          and `sim-fault` act on the host's simulator
//!   host-start SECRET pair=CODE  the same, in pairing mode with CODE (8 digits)
//!   host-start SECRET firmware  the same, keeping scanner firmware (none at first) that the app
//!                          can send it
//!   plug-in [MODEL...]            as if the system found these scanners (`Model::key`s) and no
//!                                 others; `MODEL:loader` one that still waits for its firmware
//!   update-found none|homebrew|deb|appimage|other  as if a check found an update for a copy
//!                                  installed that way (the badge in the status bar)
//!   scanner-access missing|ok     as if Linux has no udev rule for the scanner, or has one (the
//!                                 start: ok, on every OS)
//!   flexctl none|same|broken|V   as if a terminal finds no flexctl, one of the app's version, one
//!                          that does not run, or version V (the default is none)
//!   sharing-look           look at Share this scanner now (the app does it each second)
//!   host-access search|use        as if a connection failed because Linux does not let the
//!                                 scanner host search for its scanner, or use it
//!   scanner-driver missing|refused|fails|ok  as if Windows has no driver for the scanner (what
//!                                 it does with one the app adds: takes it, gets no permission,
//!                                 or fails), or has one
//!   driver-fixture DIR            write a made-up scanner driver to DIR (relative: in the output
//!                                 folder), for import-firmware
//!   net-found NAME ADDRESS [pair] [model=KEY]  as if mDNS found a scanner host NAME at ADDRESS (`host`:
//!                          the one `host-start` started), in pairing mode with `pair`,
//!                          with the scanner KEY (such as x5; an older host does not say it);
//!                          Settings must have been opened once
//!   host-drop              cut the app's connection to the host as a network failure would
//!   open PATH              open a file as if picked in the Open dialog (out:REL: in the output
//!                          folder, like `answer`)
//!   answer [PATH ...]      answer the next file prompt (Open, Choose, Import, Save, ...) with
//!                          PATHs instead of showing the dialog; with none, as if cancelled.
//!                          Queue it before the click that asks; answers are used in order.
//!                          Relative paths are from the working directory, like `open`; an
//!                          `out:` prefix makes one relative to the output folder. Quote a
//!                          path with spaces: `answer "out:my scan.tif"`
//!   import-firmware PATH   import scanner firmware from PATH (relative: in the output folder) as
//!                          if picked in the firmware sheet;
//!                          `wait-for firmware: Checked` (or `Verified`) for the result
//!   firmware-fixture DIR   write made-up firmware files for every model to DIR (relative: in the output
//!                          folder) that pass the structural
//!                          checks (not real firmware), for import-firmware
//!   export PATH            export the selected document to PATH as if picked in the Export
//!                          dialog (format and options from Settings); `wait-for Exported`.
//!                          A relative PATH is in the output folder ($FLEXDRUM_OUTPUT_DIR)
//!   expect-file PATH [MAGIC]
//!                          fail unless PATH exists and is not empty, and (when given) its
//!                          first bytes contain the ASCII text MAGIC (e.g. `PNG`, `WEBP`)
//!   expect-no-file PATH    fail when PATH exists
//!   expect-file-has PATH TEXT
//!                          fail unless the file PATH contains TEXT anywhere (e.g. an XMP
//!                          property such as `<flexdrum:FrameNumber>2</flexdrum:FrameNumber>`)
//!   expect TEXT            fail unless `state` output contains TEXT
//!   expect-not TEXT        fail when `state` output contains TEXT
//!   wait-for TEXT          let the app run until `state` contains TEXT (fails after 30 s)
//!   echo TEXT              print TEXT
//!   library-fixture DIR    write made-up 3F scans on two rolls to DIR (relative: in the output
//!                          folder) for library-import
//!   library-fixture-roll DIR FRAMES
//!                          write a made-up roll of FRAMES 3F scans to DIR (relative: in the
//!                          output folder), for a large library
//!   exposure-fixture DIR   write a roll of synthetic negatives (one stop under, a fogged first
//!                          frame, one frame over) to DIR for the exposure report
//!   checker-fixture PATH   write a positive scan of a gray checker to PATH (relative: in the
//!                          output folder), big enough to zoom into tiles, for
//!                          expect-seamless-tiles
//!   target-fixture DIR     write a made-up IT8 target to DIR (relative: in the output folder):
//!                          its scan, target.fff, and its reference file, target.txt
//!   expect-seamless-tiles  on the checker-fixture picture, fail unless the picture runs on
//!                          across every boundary between two tiles in view: no seam line and
//!                          no step (also fails when no boundary is in view)
//!   library-import PATH    import a file or folder into the library as if picked in its Import
//!                          dialog (relative: in the output folder); `wait-for Library:`
//!   library-watch          follow the imported folders as the app does; `wait-for` what changed.
//!                          The harness does not until a script asks for it
//!   rename SRC DST         move or rename a file or folder (relative: in the output folder)
//!   copy-tree SRC DST      copy a folder of files (relative: in the output folder), for a backup
//!   touch PATH             gives a file the time of now, as another program that saves it does
//!   flip-byte PATH OFFSET  flip one bit of the file at OFFSET (negative: from the end) and put
//!                          its modification time back, as silent bit rot would (relative PATH:
//!                          in the output folder)
//!   delete PATH            remove a file (relative: in the output folder), e.g. a source scan
//!   plant-keyword PATH WORD
//!                          add a keyword and a 5-star rating to a JPEG export's XMP, as another
//!                          program's catalog would (the image data stays as it was)
//!   bench NAME FRAMES KIND [ARGS]
//!                          frame-cost benchmark: FRAMES frames paced at 60 Hz, each one
//!                          feeding KIND's input and then drawing the window (without the
//!                          forced full refresh the other commands use); prints the median and
//!                          p95 (and the slowest) main-thread CPU per frame and the process
//!                          CPU. FLEXDRUM_BENCH_NATURAL draws only when the window is
//!                          dirty, as the app does; FLEXDRUM_BENCH_SPIN waits for the next
//!                          frame busy, so the CPU's clock does not drop between frames
//!                          (docs/perf/frame-budget.md); FLEXDRUM_BENCH_FRAMES prints every
//!                          frame's time to stderr. KIND:
//!                          `still` (no input), `scroll X Y DY` (DY points a frame, reversing
//!                          every 60 frames), `wheel X Y LINES` (a mouse wheel at X Y,
//!                          LINES a frame, in for 60 frames then out: zooms the viewer),
//!                          `hover X Y1 Y2` (pointer sweeps Y1..Y2 and back),
//!                          `drag-id ID DX` (holds ID's center and sweeps DX points either way),
//!                          `sweep-id ID DX DY` (holds ID's center and moves DX DY points in
//!                          even steps, one way: a long pan into parts not seen yet),
//!                          `scan` (connects the simulator and draws while its preview runs).
//!                          A second line gives the work per frame (renders of `Workspace`,
//!                          of the other regions and of the viewer, tile jobs, new images),
//!                          the tiles in view sent to a worker over the run (in the app each
//!                          is missing until its job lands), how many frames resized the
//!                          picture or a tile or lacked a tile in view, and how many took over
//!                          16.7 ms of wall time. The harness runs background tasks to the end
//!                          within the frame, so a tile job never leaves a tile missing here:
//!                          it shows as a slow frame instead.
//!   expect-clipboard TEXT  fail unless the clipboard's text contains TEXT
//!   log LEVEL TEXT         log TEXT at LEVEL (error, warn, info, debug, trace) from the app
//!   expect-log TEXT        fail unless the app's log file (Settings > Developer) contains TEXT
//!   expect-log-not TEXT    fail when it does
//!   restart                close the window and open a new one on the same config and output
//!                          folders, as quitting and relaunching would
//!
//! Element commands address a control by the id it is tagged with in the app (`tid(...)` in
//! crates/flexdrum/src/workspace/testid.rs: `film-bw-pos`, `aspect-4-3`, `section-Info`,
//! `pref-file-names`, ...), so a script survives layout changes. Prefer them to coordinates for
//! anything that is not a gesture on the viewer canvas. The app records each tagged element's
//! bounds in window coordinates while drawing, scrolling included.
//!   click-id ID [MODS]     click the center of element ID; waits up to 10 s for it to be drawn, and
//!                          scrolls its panel first when needed
//!   open-tool ID           open a tool of Edit, or Info, from the rail (`curves`, `info`): click its
//!                          entry, unless it is open (a click would close it)
//!   scroll-to ID           scroll the element's scrollable ancestor until ID is in view
//!   expect-visible ID      fail unless ID is drawn (within 10 s) and its center is inside its clipping panel
//!   expect-whole ID        fail unless ID is drawn and no part of it is cut off by its clipping panel
//!   expect-hidden ID       fail when ID is drawn
//!   expect-same-size A B   fail unless A and B are drawn at the same width and height
//!   style rich|flat        switch the style, as Settings does
//!   save-bounds ID...      remember where these ids are drawn
//!   expect-bounds-same ID...
//!                          fail unless each id is drawn exactly where `save-bounds` saw it
//!   expect-moved ID...     fail if an id is drawn exactly where `save-bounds` saw it
//!   expect-sizes-same ID...
//!                          fail unless each id is drawn at the size `save-bounds` saw (it
//!                          may have moved)
//!   work-mark              start counting the work frames do (see `bench`)
//!   expect-work KIND MAX   fail when more than MAX of KIND happened since `work-mark`; KIND:
//!                          `workspace`, `regions` (other than the viewer), `viewer`,
//!                          `tile-jobs`, `images`, `tiles-rendered`, `tile-develops` (tile
//!                          pictures developed)
//!   expect-left-of A B     fail unless A's right edge is at or left of B's left edge
//!   expect-inset OUTER INNER TOP RIGHT BOTTOM LEFT
//!                          fail unless INNER's edges are these many points inside OUTER's
//!                          (`-` skips an edge)
//!   drag-id ID DX DY [MODS]
//!                          left-button drag from the center of ID by DX DY points (sliders,
//!                          crop handles), MODS held throughout
//!   hold-id ID DX DY       drag-id without letting go: the drag stays under way until `release`
//!   release                let go of what `hold-id` holds
//!   ids                    list every tagged id currently drawn, with its bounds
//!
//! Batch export's "move to the Trash" moves files to $FLEXDRUM_TRASH_DIR, by default `Trash` in
//! the output folder (never the user's Trash).
//! Scans are written to $FLEXDRUM_OUTPUT_DIR, or a fresh temp folder when it is unset; temp
//! folders the harness makes (output and config) are deleted at exit unless
//! $FLEXDRUM_UITEST_KEEP is set.
//! The first-run firmware sheet stays closed unless the script sets
//! `# env: FLEXDRUM_SKIP_ONBOARDING=0`.
//! The simulator runs instantly unless $FLEXDRUM_SIM_SPEED is set (e.g. `# env:
//! FLEXDRUM_SIM_SPEED=8`). A check of a running scan uses `sim-hold`, never the speed: at any
//! speed the scan can finish before the harness looks, more so on a loaded machine.

use std::io::{BufRead, Read};
use std::sync::Arc;
use std::time::{Duration, Instant};

use flexdrum_app::platform::uitest::*;
use flexdrum_app::session::remote::Secret;
use flexdrum_app::session::remote::host::{HoldConfig, Host, HostConfig, HostSource};
use flexdrum_app::session::remote::pairing::PairingCode;
use flexdrum_app::session::spill::{self, Spill};
use flexdrum_app::session::{HoldState, ScanHold};
use flexdrum_app::workspace::Workspace;
use flexdrum_app::workspace::pick;
use flexdrum_app::workspace::testid::{Placed, TestIds};
use gpui_kit::*;

struct Harness {
    cx: UiTestContext,
    window: AnyWindowHandle,
    entity: Entity<Workspace>,
    size: (f32, f32),
    /// `--scale`: the screen scale the window is laid out for, instead of its screen's.
    scale: Option<f32>,
    /// With FLEXDRUM_UITEST_ANIMATE: when the simulated clock last caught up with real time.
    animate: Option<Instant>,
    /// Where `hold-id` left the pressed pointer, for `release`.
    held: Option<Point<Pixels>>,
    /// Bounds `save-bounds` recorded, for `expect-bounds-same`.
    saved: std::collections::HashMap<String, Bounds<Pixels>>,
    /// The work counts at `work-mark`.
    work_mark: [u64; flexdrum_app::perf::KINDS],
    /// The scanner host `host-start` started.
    host: Option<Host>,
    /// Whether this platform can read the window's pixels; `shot` is skipped where it cannot.
    shots: bool,
}

/// Height in points of the menu row that Windows and Linux draw above the toolbar (on macOS the
/// menus are in the system menu bar). Scripts are written for the macOS layout: the window
/// opens this much taller and script coordinates move down by it, so everything under the row
/// is where the scripts expect it on every platform.
fn menu_row() -> f32 {
    if flexdrum_app::platform::MAC {
        0.0
    } else {
        // gpui-kit's TITLE_BAR_HEIGHT, which it does not export; `main` checks it against the
        // row as drawn.
        34.0
    }
}

/// Opens the app's window offscreen at `size` (points, without the menu row: see `menu_row`),
/// laid out for screen `scale` if given.
fn open_window(
    cx: &mut UiTestContext,
    size_pt: (f32, f32),
    scale: Option<f32>,
) -> (AnyWindowHandle, Entity<Workspace>) {
    let slot: std::rc::Rc<std::cell::RefCell<Option<Entity<Workspace>>>> = Default::default();
    let fill = slot.clone();
    let window = cx
        .open_offscreen_window(
            size(px(size_pt.0), px(size_pt.1 + menu_row())),
            move |window, cx| {
                let ws = cx.new(|cx| Workspace::new(window, cx));
                *fill.borrow_mut() = Some(ws.clone());
                // Same root as gpui_kit::open_window, which the component widgets expect.
                cx.new(|cx| gpui_kit::base::Root::new(ws, window, cx))
            },
        )
        .expect("open offscreen window");
    if let Some(s) = scale {
        window
            .update(cx, |_, window, _| window.set_scale_factor(s))
            .expect("set the window's scale");
    }
    let entity = slot.borrow_mut().take().expect("workspace entity");
    (window.into(), entity)
}

/// What `bench` sees of each frame that the timing does not: whether the picture or a tile
/// changed size (a pan should move them whole), and whether tiles in view were missing.
#[derive(Default)]
struct FrameLook {
    sizes: std::collections::HashMap<SharedString, Size<Pixels>>,
    resized: usize,
    holes: usize,
}

impl FrameLook {
    fn frame(&mut self, h: &mut Harness) {
        let mut resized = false;
        for (id, p) in h.cx.read(TestIds::all) {
            if id != "viewer-image" && !id.starts_with("tile-") {
                continue;
            }
            let was = self.sizes.insert(id, p.bounds.size);
            resized |= was.is_some_and(|w| w != p.bounds.size);
        }
        self.resized += resized as usize;
        let state = h.cx.read(|cx| h.entity.read(cx).debug_state(cx));
        let tiles = state.lines().find_map(|l| l.strip_prefix("tiles: "));
        self.holes += tiles.is_some_and(|t| t.contains(" of ")) as usize;
    }
}

impl Harness {
    /// Runs foreground work and lets the scanner thread and background tasks progress.
    fn pump(&mut self, for_ms: u64) {
        let end = Instant::now() + Duration::from_millis(for_ms);
        loop {
            self.cx.run_until_parked();
            self.animation_frame();
            // Draw as the platform's frame callback would, without forcing a full refresh: GPUI
            // Fast then reuses views nothing notified, so stale-view bugs show up in the tests.
            let _ = self
                .cx
                .update_window(self.window, |_, window, cx| window.draw(cx).clear(cx));
            self.cx.run_until_parked();
            if Instant::now() >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// With FLEXDRUM_UITEST_ANIMATE set, keeps the simulated clock with real time and delivers
    /// the frame callbacks animations wait for (the harness has no display link), so they move
    /// between draws: the Scan button's pulse, the spinners. Off by default, so screenshots of
    /// animated controls stay the same and timers never catch a check mid-way.
    fn animation_frame(&mut self) {
        let Some(last) = self.animate else {
            return;
        };
        let now = Instant::now();
        self.cx.advance_clock(now - last);
        self.animate = Some(now);
        let _ = self.cx.update_window(self.window, |_, window, cx| {
            window.simulate_next_frame(cx);
        });
    }

    /// Moves every spring (a switch's knob, a segment's highlight) to where it is heading. The
    /// simulated clock stands still without FLEXDRUM_UITEST_ANIMATE, so a spring set moving
    /// never gets anywhere and a shot shows a switch turned on with its knob still off (#220).
    /// One frame with reduced motion settles them all without moving the clock (no timer
    /// fires); the frame after it, with motion back, draws them at rest.
    fn settle_springs(&mut self) {
        if self.animate.is_some() {
            return;
        }
        let was = self.cx.update(|cx| {
            let was = cx.reduce_motion();
            cx.set_reduce_motion(true);
            was
        });
        let _ = self
            .cx
            .update_window(self.window, |_, window, cx| window.draw(cx).clear(cx));
        self.cx.update(|cx| cx.set_reduce_motion(was));
        let _ = self
            .cx
            .update_window(self.window, |_, window, cx| window.draw(cx).clear(cx));
        self.cx.run_until_parked();
    }

    /// Runs `frames` frames at 60 Hz: `input(self, i)` feeds frame i's events, then the window
    /// is drawn the way the platform's frame callback would. Prints per-frame main-thread CPU
    /// for the input+draw step (median, p95) and the process CPU over the whole run.
    fn bench(
        &mut self,
        name: &str,
        frames: usize,
        mut input: impl FnMut(&mut Self, usize),
    ) -> Result<(), String> {
        use flexdrum_app::perf::Work::TileLate;
        let period = Duration::from_micros(16_667);
        // Leave drawing to the platform's frame callback (draws only when the window is dirty).
        let natural = std::env::var_os("FLEXDRUM_BENCH_NATURAL").is_some();
        // Wait for the next frame busy instead of asleep: the CPU stays at full speed, so a
        // comparison of two builds is not skewed by its clock dropping between light frames.
        let spin = std::env::var_os("FLEXDRUM_BENCH_SPIN").is_some();
        let mut per_frame = Vec::with_capacity(frames);
        let mut walls = Vec::with_capacity(frames);
        let mut look = FrameLook::default();
        let work0 = flexdrum_app::perf::counts();
        let (wall0, cpu0) = (Instant::now(), flexdrum_app::platform::process_cpu_time());
        let mut next = Instant::now();
        for i in 0..frames {
            let t0 = flexdrum_app::platform::thread_cpu_time();
            let w0 = Instant::now();
            input(self, i);
            self.animation_frame();
            self.cx.run_until_parked();
            if !natural {
                self.cx
                    .update_window(self.window, |_, window, cx| window.draw(cx).clear(cx))
                    .map_err(|e| format!("bench: {e}"))?;
            }
            per_frame.push(flexdrum_app::platform::thread_cpu_time() - t0);
            walls.push(w0.elapsed());
            look.frame(self);
            next += period;
            if spin {
                while Instant::now() < next {
                    std::hint::spin_loop();
                }
            } else if let Some(d) = next.checked_duration_since(Instant::now()) {
                std::thread::sleep(d);
            }
        }
        let wall = wall0.elapsed();
        let proc_pct = (flexdrum_app::platform::process_cpu_time() - cpu0).as_secs_f64()
            / wall.as_secs_f64()
            * 100.0;
        let work1 = flexdrum_app::perf::counts();
        if std::env::var_os("FLEXDRUM_BENCH_FRAMES").is_some() {
            let times: Vec<String> = per_frame
                .iter()
                .map(|d| format!("{:.2}", d.as_secs_f64() * 1000.0))
                .collect();
            eprintln!("bench {name} frames_ms: {}", times.join(" "));
        }
        per_frame.sort();
        // The test dispatcher runs background tasks on this thread until they finish, so a
        // tile job lands in the frame that asked for it (no tile is ever missing in view) and
        // shows here as wall time instead: in the app those frames would lack the tiles.
        let late = walls.iter().filter(|&&w| w > period).count();
        let wall_max = walls.iter().max().copied().unwrap_or_default();
        let scale = self
            .cx
            .update_window(self.window, |_, window, _| window.scale_factor())
            .map_err(|e| format!("bench: {e}"))?;
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let pick = |q: f64| per_frame[((per_frame.len() - 1) as f64 * q).round() as usize];
        let per = |k: usize| (work1[k] - work0[k]) as f64 / frames as f64;
        println!(
            "bench {name} frames={frames} median_ms={:.3} p95_ms={:.3} max_ms={:.3} mean_ms={:.3} process_cpu_pct={proc_pct:.1} wall_s={:.2} scale={scale}",
            ms(pick(0.5)),
            ms(pick(0.95)),
            ms(pick(1.0)),
            ms(per_frame.iter().sum::<Duration>()) / frames as f64,
            wall.as_secs_f64(),
        );
        println!(
            "bench {name} per-frame: workspace_renders={:.2} region_renders={:.2} viewer_renders={:.2} tile_jobs={:.2} images={:.2} tiles_late={}; frames with a resized picture or tile={} with tiles missing in view={}; frames over 16.7 ms wall={late} slowest={:.1} ms",
            per(0),
            per(1),
            per(2),
            per(3),
            per(4),
            work1[TileLate as usize] - work0[TileLate as usize],
            look.resized,
            look.holes,
            ms(wall_max),
        );
        Ok(())
    }

    /// Fails when the frame drawn from the last one (views reused) differs from the frame drawn
    /// from scratch: some view did not notice a change. Saves both under the shots folder.
    fn check_fresh(&mut self, line: usize, text: &str) -> Result<(), String> {
        // GPUI Fast holds hover still for 100 ms after a wheel event, then draws again.
        if text.trim_start().starts_with("scroll") {
            self.pump(150);
        }
        // Nothing runs between the two draws, so a scan streaming in cannot change the picture.
        self.cx.run_until_parked();
        // A running scan's effects are drawn from the clock, so any two frames differ.
        if !self.cx.read(|cx| self.entity.read(cx).is_idle()) {
            return Ok(());
        }
        let grab = |h: &mut Self, refresh: bool| {
            h.cx.update_window(h.window, |_, window, cx| {
                if refresh {
                    window.refresh();
                }
                window.draw(cx).clear(cx);
            })
            .map_err(|e| format!("check-stale: {e}"))?;
            h.cx.capture_screenshot(h.window)
                .map_err(|e| format!("check-stale: {e}"))
        };
        let kept = grab(self, false)?;
        let before = flexdrum_app::perf::counts();
        let fresh = grab(self, true)?;
        // The full redraw is the check's work, not the script's: keep it out of `expect-work`.
        let after = flexdrum_app::perf::counts();
        for k in 0..flexdrum_app::perf::KINDS {
            self.work_mark[k] += after[k] - before[k];
        }
        if kept == fresh {
            return Ok(());
        }
        let differ = kept
            .pixels()
            .zip(fresh.pixels())
            .filter(|(a, b)| a != b)
            .count();
        let (a, b) = (
            shot_path(&format!("stale-line{line}-kept.png")),
            shot_path(&format!("stale-line{line}-fresh.png")),
        );
        if let Some(dir) = a.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = kept.save(&a);
        let _ = fresh.save(&b);
        Err(format!(
            "stale frame: {differ} pixels differ from a full redraw ({} vs {})",
            a.display(),
            b.display()
        ))
    }

    /// Captures the window into an H.264 video through ffmpeg, paced in real time.
    fn record(&mut self, path: &str, secs: f32, fps: f32) -> Result<(), String> {
        use std::io::Write;
        let first = self
            .cx
            .capture_screenshot(self.window)
            .map_err(|e| format!("screenshot: {e}"))?;
        let (w, h) = first.dimensions();
        let mut ff = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
            ])
            .args([
                "-s",
                &format!("{w}x{h}"),
                "-framerate",
                &fps.to_string(),
                "-i",
                "-",
            ])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "20", path])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("record: starting ffmpeg: {e}"))?;
        let mut pipe = ff.stdin.take().ok_or("record: no ffmpeg stdin")?;
        let start = Instant::now();
        let mut clock = start;
        let total = (secs * fps).round() as u64;
        let (mut written, mut captured) = (0u64, 0u64);
        let mut last = first.into_raw();
        while written < total {
            // Write the latest frame for every slot that has come due.
            let due = ((start.elapsed().as_secs_f32() * fps) as u64 + 1).min(total);
            while written < due {
                pipe.write_all(&last).map_err(|e| format!("record: {e}"))?;
                written += 1;
            }
            // The test executor's timers follow a simulated clock that only moves when told to.
            // Keep it with real time here, so the live effects' ticker runs as in the app; the
            // scripts leave it still, so timer-driven animations never catch a check mid-way.
            let now = Instant::now();
            self.cx.advance_clock(now - clock);
            clock = now;
            self.pump(1);
            last = self
                .cx
                .capture_screenshot(self.window)
                .map_err(|e| format!("screenshot: {e}"))?
                .into_raw();
            captured += 1;
        }
        drop(pipe);
        let status = ff.wait().map_err(|e| format!("record: {e}"))?;
        if !status.success() {
            return Err(format!("record: ffmpeg {status}"));
        }
        println!(
            "record {path} {total} frames, {captured} captured ({:.1} fps)",
            captured as f32 / start.elapsed().as_secs_f32()
        );
        Ok(())
    }

    /// A script's window point: below the menu row where there is one (see `menu_row`).
    fn point(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y + menu_row()))
    }

    fn modifiers<'a>(words: impl Iterator<Item = &'a str>) -> Result<Modifiers, String> {
        let mut m = Modifiers::default();
        for word in words {
            match word {
                "shift" => m.shift = true,
                "alt" => m.alt = true,
                "secondary" if flexdrum_app::platform::MAC => m.platform = true,
                "secondary" => m.control = true,
                other => return Err(format!("unknown modifier {other}")),
            }
        }
        Ok(m)
    }

    /// A left double-click: a click, then a second with a click count of 2.
    fn double_click_at(&mut self, at: Point<Pixels>) {
        let w = self.window;
        self.cx
            .simulate_mouse_move(w, at, None, Modifiers::default());
        for click_count in [1, 2] {
            self.cx.simulate_event(
                w,
                MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::default(),
                    click_count,
                    first_mouse: false,
                },
            );
            self.cx.simulate_event(
                w,
                MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers: Modifiers::default(),
                    click_count,
                },
            );
        }
        self.pump(50);
    }

    fn click_at(&mut self, at: Point<Pixels>, m: Modifiers) {
        self.cx.simulate_mouse_move(self.window, at, None, m);
        self.cx.simulate_click(self.window, at, m);
        self.pump(50);
    }

    fn drag_between(&mut self, a: Point<Pixels>, b: Point<Pixels>, m: Modifiers) {
        self.press_and_move(a, b, m);
        self.release_at(b, m);
    }

    /// Presses the left button at `a` and moves to `b` in 12 steps with modifiers `m` held,
    /// without letting go.
    fn press_and_move(&mut self, a: Point<Pixels>, b: Point<Pixels>, m: Modifiers) {
        let w = self.window;
        self.cx.simulate_mouse_move(w, a, None, m);
        self.cx.simulate_mouse_down(w, a, MouseButton::Left, m);
        for i in 1..=12 {
            let t = i as f32 / 12.0;
            let p = point(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            self.cx.simulate_mouse_move(w, p, MouseButton::Left, m);
            self.pump(5);
        }
    }

    fn release_at(&mut self, b: Point<Pixels>, m: Modifiers) {
        self.cx
            .simulate_mouse_up(self.window, b, MouseButton::Left, m);
        self.pump(50);
    }

    /// Clears the tagged ids and redraws every view, so each drawn element records its bounds
    /// again (GPUI Fast otherwise reuses views nothing notified, and they record nothing).
    fn redraw_all_ids(&mut self) {
        self.cx.update(TestIds::clear);
        let _ = self
            .cx
            .update_window(self.window, |_, window, _| window.refresh());
        self.pump(30);
    }

    /// Where the tagged element was drawn in the latest frame.
    fn placed(&mut self, id: &str) -> Result<Placed, String> {
        // Forget old frames so an element that is no longer drawn is not found.
        self.redraw_all_ids();
        self.cx.read(|cx| TestIds::get(cx, id)).ok_or_else(|| {
            let mut known: Vec<String> = self
                .cx
                .read(TestIds::all)
                .into_iter()
                .map(|(k, _)| k.to_string())
                .collect();
            known.sort();
            format!(
                "no element tagged {id:?} on screen; tagged: {}",
                known.join(" ")
            )
        })
    }

    /// Checks every boundary between two tiles in view on the screen, for the `checker-fixture`
    /// picture: each boundary runs through the middle of a checker square, so the pixels a few
    /// device pixels either side of it must match (the picture lines up across it) and so must
    /// the two pixels touching it (no seam line). Returns how many boundaries it checked.
    fn tile_seams(&mut self) -> Result<usize, String> {
        self.redraw_all_ids();
        let tiles: Vec<((u32, u32), Placed)> = self
            .cx
            .read(TestIds::all)
            .into_iter()
            .filter_map(|(id, p)| {
                let mut it = id.strip_prefix("tile-")?.split('-').map(str::parse);
                Some(((it.next()?.ok()?, it.next()?.ok()?), p))
            })
            .collect();
        // The navigator and the view controls under it cover the viewer's bottom: skip the
        // strip from the navigator's top down.
        let nav = self.cx.read(|cx| TestIds::get(cx, "navigator"));
        let shot = self
            .cx
            .capture_screenshot(self.window)
            .map_err(|e| format!("screenshot: {e}"))?;
        let s = shot.width() as f32 / self.size.0;
        let dev = |v: Pixels| (f32::from(v) * s).round() as i64;
        let covered = |_x: i64, y: i64| nav.is_some_and(|n| y >= dev(n.bounds.top()) - 4);
        let at = |x: i64, y: i64| shot.get_pixel(x as u32, y as u32).0;
        let differ = |a: [u8; 4], b: [u8; 4]| (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
        const TOL: u8 = 6;
        let mut checked = 0;
        let mut bad = Vec::new();
        for &((c, r), a) in &tiles {
            for (vertical, next) in [(true, (c + 1, r)), (false, (c, r + 1))] {
                let Some(&(_, b)) = tiles.iter().find(|(id, _)| *id == next) else {
                    continue;
                };
                // The boundary, and the span along it both tiles show.
                let clip = a.clip.intersect(&b.clip);
                let (edge, lo, hi) = if vertical {
                    let lo = clip.top().max(a.bounds.top()).max(b.bounds.top());
                    let hi = clip.bottom().min(a.bounds.bottom()).min(b.bounds.bottom());
                    (b.bounds.left(), lo, hi)
                } else {
                    let lo = clip.left().max(a.bounds.left()).max(b.bounds.left());
                    let hi = clip.right().min(a.bounds.right()).min(b.bounds.right());
                    (b.bounds.top(), lo, hi)
                };
                let (edge, lo, hi) = (dev(edge), dev(lo) + 2, dev(hi) - 3);
                let (clip_lo, clip_hi) = if vertical {
                    (dev(clip.left()), dev(clip.right()))
                } else {
                    (dev(clip.top()), dev(clip.bottom()))
                };
                if edge - 3 < clip_lo || edge + 2 >= clip_hi || hi <= lo {
                    continue;
                }
                checked += 1;
                for t in lo..=hi {
                    let p = |d: i64| {
                        let (x, y) = if vertical {
                            (edge + d, t)
                        } else {
                            (t, edge + d)
                        };
                        (!covered(x, y)).then(|| at(x, y))
                    };
                    let (Some(far0), Some(near0), Some(near1), Some(far1)) =
                        (p(-3), p(-1), p(0), p(2))
                    else {
                        continue;
                    };
                    let worst = differ(far0, far1)
                        .max(differ(near0, far0))
                        .max(differ(near1, far1));
                    if worst > TOL {
                        bad.push(format!(
                            "{} boundary of tile {c},{r} at {edge}, {t}: {:?} {:?} | {:?} {:?}",
                            if vertical { "right" } else { "bottom" },
                            &far0[..3],
                            &near0[..3],
                            &near1[..3],
                            &far1[..3]
                        ));
                    }
                }
            }
        }
        if bad.is_empty() {
            Ok(checked)
        } else {
            let n = bad.len();
            bad.truncate(6);
            Err(format!(
                "{n} device pixels along {checked} tile boundaries break the picture (scale {s}):\n  {}",
                bad.join("\n  ")
            ))
        }
    }

    /// Like [`Self::placed`], but gives an element that is not drawn yet a few seconds to appear:
    /// state changes reach the panels through background tasks that a loaded machine delivers
    /// late, so the first frame after a script step can still be the old one.
    fn placed_soon(&mut self, id: &str) -> Result<Placed, String> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            match self.placed(id) {
                Err(e) if Instant::now() > end => return Err(e),
                Err(_) => self.pump(50),
                ok => return ok,
            }
        }
    }

    fn centered_in_view(p: &Placed) -> bool {
        p.clip.contains(&p.bounds.center())
    }

    fn fully_in_view(p: &Placed) -> bool {
        p.clip.contains(&p.bounds.origin) && p.clip.contains(&p.bounds.bottom_right())
    }

    /// Scrolls the element's clipping ancestor until it is in view and returns its placement.
    fn reveal(&mut self, id: &str) -> Result<Placed, String> {
        let mut placed = self.placed_soon(id)?;
        // A wheel over a nested list (the Setups list) moves the list until it reaches its end,
        // and only then the panel: give it a second try before deciding the panel is stuck.
        let mut stuck = 0;
        for _ in 0..12 {
            if Self::fully_in_view(&placed) {
                return Ok(placed);
            }
            let from = placed.bounds.origin;
            // Scroll along an axis only when the element sticks out of the clip on it.
            let axis = |lo: Pixels, hi: Pixels, clip_lo: Pixels, clip_hi: Pixels| {
                if lo < clip_lo || hi > clip_hi {
                    (lo + hi) / 2.0 - (clip_lo + clip_hi) / 2.0
                } else {
                    px(0.0)
                }
            };
            let (b, c) = (placed.bounds, placed.clip);
            let dx = axis(b.left(), b.right(), c.left(), c.right());
            let dy = axis(b.top(), b.bottom(), c.top(), c.bottom());
            let pos = placed.clip.center();
            self.cx
                .simulate_mouse_move(self.window, pos, None, Modifiers::default());
            self.cx.simulate_event(
                self.window,
                ScrollEvent {
                    position: pos,
                    delta: ScrollDelta::Pixels(point(-dx, -dy)),
                    ..Default::default()
                },
            );
            self.pump(50);
            placed = self.placed(id)?;
            if placed.bounds.origin != from {
                stuck = 0;
            } else if stuck == 1 {
                // The panel cannot scroll further.
                break;
            } else {
                stuck += 1;
            }
        }
        if Self::centered_in_view(&placed) {
            Ok(placed)
        } else {
            Err(format!(
                "cannot scroll {id} into view: at {:?}, clipped to {:?}",
                placed.bounds, placed.clip
            ))
        }
    }

    /// The simulator's hold: the host's once `host-start` ran, else the app's.
    fn hold(&self) -> ScanHold {
        match &self.host {
            Some(h) => h.session().hold().clone(),
            None => self.cx.read(|cx| self.entity.read(cx).scan_hold().clone()),
        }
    }

    /// A scan is waiting on `sim-release`.
    fn held(&self) -> bool {
        self.hold().state() == HoldState::Holding
    }

    /// The simulator runs instantly in tests unless the script asks for a speed.
    fn instant_sim(&mut self) {
        if std::env::var_os("FLEXDRUM_SIM_SPEED").is_none() {
            let e = self.entity.clone();
            self.cx
                .update(|cx| e.update(cx, |w, cx| w.set_sim_speed(0.0, cx)));
        }
    }

    fn run(&mut self, line: &str) -> Result<(), String> {
        let mut line = strip_comment(line);
        // `[mac] COMMAND` runs on macOS only, `[not-mac] COMMAND` everywhere else.
        for (tag, here) in [
            ("[mac] ", flexdrum_app::platform::MAC),
            ("[not-mac] ", !flexdrum_app::platform::MAC),
        ] {
            if let Some(rest) = line.strip_prefix(tag) {
                if !here {
                    return Ok(());
                }
                line = rest.trim_start();
            }
        }
        if line.is_empty() {
            return Ok(());
        }
        let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
        let nums = || -> Result<Vec<f32>, String> {
            rest.split_whitespace()
                .map(|n| n.parse::<f32>().map_err(|e| format!("{n}: {e}")))
                .collect()
        };
        let w = self.window;
        match cmd {
            "click" => {
                let mut parts = rest.split_whitespace();
                let mut n = [0f32; 2];
                for v in &mut n {
                    *v = parts
                        .next()
                        .ok_or("click X Y")?
                        .parse()
                        .map_err(|e| format!("click: {e}"))?;
                }
                let m = Self::modifiers(parts)?;
                self.click_at(Self::point(n[0], n[1]), m);
            }
            "click-id" => {
                let mut parts = rest.split_whitespace();
                let id = parts.next().ok_or("click-id ID [MODS]")?;
                let m = Self::modifiers(parts)?;
                let placed = self.reveal(id)?;
                self.click_at(placed.bounds.center(), m);
            }
            "click-part" => {
                let (id, part) = rest.trim().split_once(' ').ok_or("click-part ID PERCENT")?;
                let part: f32 = part.parse().map_err(|e| format!("click-part: {e}"))?;
                let b = self.reveal(id)?.bounds;
                let at = point(b.left() + b.size.width * (part / 100.), b.center().y);
                self.click_at(at, Modifiers::default());
            }
            "open-tool" => {
                let id = rest.trim();
                let open = self
                    .cx
                    .read(|cx| self.entity.read(cx).rail_entry_open(id))
                    .ok_or_else(|| format!("open-tool: no entry {id}"))?;
                if !open {
                    let at = self.reveal(&format!("rail-{id}"))?.bounds.center();
                    self.click_at(at, Modifiers::default());
                }
            }
            "right-click-id" => {
                let at = self.reveal(rest.trim())?.bounds.center();
                self.cx
                    .simulate_mouse_move(w, at, None, Modifiers::default());
                self.cx
                    .simulate_mouse_down(w, at, MouseButton::Right, Modifiers::default());
                self.cx
                    .simulate_mouse_up(w, at, MouseButton::Right, Modifiers::default());
                self.pump(50);
            }
            "scroll-to" => {
                self.reveal(rest.trim())?;
            }
            "expect-visible" => {
                let id = rest.trim();
                let placed = self.placed_soon(id)?;
                if !Self::centered_in_view(&placed) {
                    return Err(format!(
                        "{id} is drawn at {:?} but clipped to {:?}",
                        placed.bounds, placed.clip
                    ));
                }
            }
            "expect-whole" => {
                let id = rest.trim();
                let placed = self.placed_soon(id)?;
                if !Self::fully_in_view(&placed) {
                    return Err(format!(
                        "{id} is cut off: drawn at {:?} but clipped to {:?}",
                        placed.bounds, placed.clip
                    ));
                }
            }
            "expect-left-of" => {
                let usage = "expect-left-of A B";
                let mut ids = rest.split_whitespace();
                let (a, b) = (ids.next().ok_or(usage)?, ids.next().ok_or(usage)?);
                let (pa, pb) = (self.placed(a)?.bounds, self.placed(b)?.bounds);
                if pa.right() > pb.left() {
                    return Err(format!(
                        "{a} ends at x={:.1}, past {b}'s left edge at x={:.1}",
                        pa.right().as_f32(),
                        pb.left().as_f32()
                    ));
                }
            }
            "expect-inset" => {
                let usage = "expect-inset OUTER INNER TOP RIGHT BOTTOM LEFT";
                let mut parts = rest.split_whitespace();
                let outer = parts.next().ok_or(usage)?;
                let inner = parts.next().ok_or(usage)?;
                let (o, i) = (self.placed(outer)?.bounds, self.placed(inner)?.bounds);
                let gaps = [
                    ("top", i.top() - o.top()),
                    ("right", o.right() - i.right()),
                    ("bottom", o.bottom() - i.bottom()),
                    ("left", i.left() - o.left()),
                ];
                for (edge, gap) in gaps {
                    let want = parts.next().ok_or(usage)?;
                    if want == "-" {
                        continue;
                    }
                    let want: f32 = want.parse().map_err(|e| format!("expect-inset: {e}"))?;
                    if (gap.as_f32() - want).abs() > 0.5 {
                        return Err(format!(
                            "{inner} is {:.1} from {outer}'s {edge} edge, not {want}",
                            gap.as_f32()
                        ));
                    }
                }
            }
            "expect-same-size" => {
                let usage = "expect-same-size A B";
                let mut ids = rest.split_whitespace();
                let (a, b) = (ids.next().ok_or(usage)?, ids.next().ok_or(usage)?);
                let (pa, pb) = (self.placed(a)?.bounds.size, self.placed(b)?.bounds.size);
                if pa != pb {
                    return Err(format!("{a} is {pa:?} but {b} is {pb:?}"));
                }
            }
            "style" => {
                let style = match rest.trim() {
                    "rich" => flexdrum_app::theme::Style::Rich,
                    "flat" => flexdrum_app::theme::Style::Flat,
                    other => return Err(format!("style rich|flat, not {other:?}")),
                };
                let e = self.entity.clone();
                self.cx
                    .update(|cx| e.update(cx, |w, cx| w.test_set_style(style, cx)));
                self.pump(30);
            }
            "save-bounds" => {
                for id in rest.split_whitespace() {
                    let b = self.placed(id)?.bounds;
                    self.saved.insert(id.to_string(), b);
                }
            }
            "expect-sizes-same" => {
                for id in rest.split_whitespace() {
                    let was = self
                        .saved
                        .get(id)
                        .ok_or(format!("{id} was not saved with save-bounds"))?
                        .size;
                    let now = self.placed(id)?.bounds.size;
                    if was != now {
                        return Err(format!("{id} changed size from {was:?} to {now:?}"));
                    }
                }
            }
            "work-mark" => self.work_mark = flexdrum_app::perf::counts(),
            "expect-work" => {
                let usage = "expect-work KIND MAX";
                let mut a = rest.split_whitespace();
                let kind = a.next().ok_or(usage)?;
                let max: u64 = a
                    .next()
                    .ok_or(usage)?
                    .parse()
                    .map_err(|e| format!("expect-work: {e}"))?;
                let k = [
                    "workspace",
                    "regions",
                    "viewer",
                    "tile-jobs",
                    "images",
                    "tiles-rendered",
                    "tile-develops",
                ]
                .iter()
                .position(|n| *n == kind)
                .ok_or(format!("expect-work: unknown kind {kind}"))?;
                let n = flexdrum_app::perf::counts()[k] - self.work_mark[k];
                if n > max {
                    return Err(format!(
                        "{n} {kind} since work-mark, at most {max} expected"
                    ));
                }
            }
            "expect-bounds-same" => {
                for id in rest.split_whitespace() {
                    let was = *self
                        .saved
                        .get(id)
                        .ok_or(format!("{id} was not saved with save-bounds"))?;
                    let now = self.placed(id)?.bounds;
                    if was != now {
                        return Err(format!("{id} moved from {was:?} to {now:?}"));
                    }
                }
            }
            "expect-moved" => {
                for id in rest.split_whitespace() {
                    let was = *self
                        .saved
                        .get(id)
                        .ok_or(format!("{id} was not saved with save-bounds"))?;
                    if self.placed(id)?.bounds == was {
                        return Err(format!("{id} did not move from {was:?}"));
                    }
                }
            }
            "expect-hidden" => {
                let id = rest.trim();
                if self.placed(id).is_ok() {
                    return Err(format!("{id} is drawn"));
                }
            }
            "drag-id" | "hold-id" => {
                let mut parts = rest.split_whitespace();
                let id = parts.next().ok_or("drag-id ID DX DY [MODS]")?;
                let mut d = [0f32; 2];
                for v in &mut d {
                    *v = parts
                        .next()
                        .ok_or("drag-id ID DX DY [MODS]")?
                        .parse()
                        .map_err(|e| format!("drag-id: {e}"))?;
                }
                let m = Self::modifiers(parts)?;
                let from = self.reveal(id)?.bounds.center();
                let to = point(from.x + px(d[0]), from.y + px(d[1]));
                if cmd == "hold-id" {
                    self.press_and_move(from, to, m);
                    self.held = Some(to);
                } else {
                    self.drag_between(from, to, m);
                }
            }
            "drag-onto" => {
                let (id, target) = rest.split_once(' ').ok_or("drag-onto ID TARGET")?;
                let from = self.reveal(id)?.bounds.center();
                let to = self.placed(target.trim())?.bounds.center();
                self.drag_between(from, to, Modifiers::default());
            }
            "release" => {
                let at = self.held.take().ok_or("release: nothing held")?;
                self.release_at(at, Modifiers::default());
            }
            "ids" => {
                self.redraw_all_ids();
                let mut all = self.cx.read(TestIds::all);
                all.sort_by(|a, b| a.0.cmp(&b.0));
                for (id, p) in all {
                    println!("{id} {:?}", p.bounds);
                }
            }
            "hover-id" => {
                let placed = self.reveal(rest.trim())?;
                self.cx
                    .simulate_mouse_move(w, placed.bounds.center(), None, Modifiers::default());
                self.pump(20);
            }
            "move" => {
                let n = nums()?;
                self.cx
                    .simulate_mouse_move(w, Self::point(n[0], n[1]), None, Modifiers::default());
                self.pump(20);
            }
            "drag" => {
                let mut parts = rest.split_whitespace();
                let mut n = [0f32; 4];
                for v in &mut n {
                    *v = parts
                        .next()
                        .ok_or("drag X1 Y1 X2 Y2 [MODS]")?
                        .parse()
                        .map_err(|e| format!("drag: {e}"))?;
                }
                let m = Self::modifiers(parts)?;
                self.drag_between(Self::point(n[0], n[1]), Self::point(n[2], n[3]), m);
            }
            // Files from another application: "file-drag X Y PATH..." enters the window with
            // them (paths under the output folder), "file-drop X Y" releases them, "file-leave"
            // takes them out again.
            "file-drag" => {
                let mut parts = rest.split_whitespace();
                let mut n = [0f32; 2];
                for v in &mut n {
                    *v = parts
                        .next()
                        .ok_or("file-drag X Y PATH...")?
                        .parse()
                        .map_err(|e| format!("file-drag: {e}"))?;
                }
                let paths: Vec<_> = parts.map(output_path).collect();
                let position = Self::point(n[0], n[1]);
                self.cx.simulate_event(
                    w,
                    FileDropEvent::Entered {
                        position,
                        paths: ExternalPaths(paths.into()),
                    },
                );
                self.cx
                    .simulate_event(w, FileDropEvent::Pending { position });
                self.pump(20);
            }
            "file-drop" => {
                let n = nums()?;
                let position = Self::point(n[0], n[1]);
                self.cx
                    .simulate_event(w, FileDropEvent::Submit { position });
                self.pump(50);
            }
            "file-leave" => {
                self.cx.simulate_event(w, FileDropEvent::Exited);
                self.pump(20);
            }
            "double-click" => {
                let n = nums()?;
                self.double_click_at(Self::point(n[0], n[1]));
            }
            "double-click-id" => {
                let mut parts = rest.split_whitespace();
                let id = parts.next().ok_or("double-click-id ID [DX]")?;
                let dx: f32 = match parts.next() {
                    Some(v) => v.parse().map_err(|e| format!("double-click-id: {e}"))?,
                    None => 0.0,
                };
                let c = self.reveal(id)?.bounds.center();
                self.double_click_at(point(c.x + px(dx), c.y));
            }
            "wheel" | "pinch" => {
                let n = nums()?;
                let pos = Self::point(n[0], n[1]);
                self.cx
                    .simulate_mouse_move(w, pos, None, Modifiers::default());
                if cmd == "wheel" {
                    self.cx.simulate_event(
                        w,
                        ScrollEvent {
                            position: pos,
                            delta: ScrollDelta::Lines(point(0.0, n[2])),
                            ..Default::default()
                        },
                    );
                } else {
                    self.cx.simulate_event(
                        w,
                        PinchEvent {
                            position: pos,
                            delta: n[2],
                            ..Default::default()
                        },
                    );
                }
                self.pump(50);
            }
            "scroll" => {
                let n = nums()?;
                let pos = Self::point(n[0], n[1]);
                self.cx
                    .simulate_mouse_move(w, pos, None, Modifiers::default());
                self.cx.simulate_event(
                    w,
                    ScrollEvent {
                        position: pos,
                        delta: ScrollDelta::Pixels(point(px(0.0), px(-n[2]))),
                        ..Default::default()
                    },
                );
                self.pump(50);
            }
            "scroll-id" => {
                // A wheel over the middle of an element's visible part (not scrolled into view).
                let (id, dy) = rest.trim().rsplit_once(' ').ok_or("scroll-id: ID PIXELS")?;
                let dy: f32 = dy.parse().map_err(|e| format!("scroll-id: {e}"))?;
                let placed = self.placed(id.trim())?;
                let pos = placed.bounds.intersect(&placed.clip).center();
                self.cx
                    .simulate_mouse_move(w, pos, None, Modifiers::default());
                self.cx.simulate_event(
                    w,
                    ScrollEvent {
                        position: pos,
                        delta: ScrollDelta::Pixels(point(px(0.0), px(-dy))),
                        ..Default::default()
                    },
                );
                self.pump(50);
            }
            "keys" => {
                let keys =
                    rest.replace("secondary-", &format!("{}-", flexdrum_app::workspace::MOD));
                self.cx.simulate_keystrokes(w, &keys);
                self.pump(50);
            }
            "type" => {
                self.cx.simulate_input(w, rest);
                self.pump(50);
            }
            "wait" => self.pump(rest.trim().parse().map_err(|e| format!("wait: {e}"))?),
            "idle" => {
                let secs: u64 = if rest.trim().is_empty() {
                    120
                } else {
                    rest.trim().parse().map_err(|e| format!("idle: {e}"))?
                };
                let end = Instant::now() + Duration::from_secs(secs);
                // Let queued commands reach the scanner thread before checking.
                self.pump(200);
                loop {
                    let idle = self.cx.read(|cx| self.entity.read(cx).is_idle());
                    if idle {
                        break;
                    }
                    if self.held() {
                        return Err("the scan is held by sim-hold; sim-release first".into());
                    }
                    if Instant::now() > end {
                        return Err(format!("still busy after {secs} s"));
                    }
                    self.pump(50);
                }
                self.pump(100);
            }
            "bench" => {
                let mut a = rest.split_whitespace();
                let usage = "bench NAME FRAMES KIND [ARGS]";
                let name = a.next().ok_or(usage)?.to_string();
                let frames: usize = a
                    .next()
                    .ok_or(usage)?
                    .parse()
                    .map_err(|e| format!("bench: {e}"))?;
                let kind = a.next().ok_or(usage)?;
                let args: Vec<&str> = a.collect();
                let num = |i: usize| -> Result<f32, String> {
                    args.get(i)
                        .ok_or(usage)?
                        .parse()
                        .map_err(|e| format!("bench: {e}"))
                };
                // Back and forth: 0..1..0 over each 120 frames.
                let tri = |i: usize| {
                    let t = (i % 120) as f32 / 60.0;
                    if t <= 1.0 { t } else { 2.0 - t }
                };
                match kind {
                    "still" => self.bench(&name, frames, |_, _| {})?,
                    "scroll" => {
                        let (pos, dy) = (Self::point(num(0)?, num(1)?), num(2)?);
                        self.cx
                            .simulate_mouse_move(w, pos, None, Modifiers::default());
                        self.bench(&name, frames, |h, i| {
                            let dir = if (i / 60) % 2 == 0 { -1.0 } else { 1.0 };
                            h.cx.simulate_event(
                                h.window,
                                ScrollEvent {
                                    position: pos,
                                    delta: ScrollDelta::Pixels(point(px(0.0), px(dir * dy))),
                                    ..Default::default()
                                },
                            );
                        })?
                    }
                    "wheel" => {
                        // A mouse wheel (line steps): zooms the viewer about the pointer, in for
                        // 60 frames, then out.
                        let (pos, lines) = (Self::point(num(0)?, num(1)?), num(2)?);
                        self.cx
                            .simulate_mouse_move(w, pos, None, Modifiers::default());
                        self.bench(&name, frames, |h, i| {
                            let dir = if (i / 60) % 2 == 0 { -1.0 } else { 1.0 };
                            h.cx.simulate_event(
                                h.window,
                                ScrollEvent {
                                    position: pos,
                                    delta: ScrollDelta::Lines(point(0.0, dir * lines)),
                                    ..Default::default()
                                },
                            );
                        })?
                    }
                    "hover" => {
                        let (x, y1, y2) = (num(0)?, num(1)?, num(2)?);
                        self.bench(&name, frames, |h, i| {
                            let y = y1 + (y2 - y1) * tri(i);
                            h.cx.simulate_mouse_move(
                                h.window,
                                Self::point(x, y),
                                None,
                                Modifiers::default(),
                            );
                        })?
                    }
                    "drag-id" => {
                        let id = args.first().ok_or(usage)?;
                        let dx = num(1)?;
                        let c = self.reveal(id)?.bounds.center();
                        self.cx
                            .simulate_mouse_move(w, c, None, Modifiers::default());
                        self.cx
                            .simulate_mouse_down(w, c, MouseButton::Left, Modifiers::default());
                        self.bench(&name, frames, |h, i| {
                            // Center, out to +DX, back through center to -DX, and back.
                            let t = ((i % 120) as f32 / 120.0 * std::f32::consts::TAU).sin();
                            let p = point(c.x + px(dx * t), c.y);
                            h.cx.simulate_mouse_move(
                                h.window,
                                p,
                                MouseButton::Left,
                                Modifiers::default(),
                            );
                        })?;
                        self.cx
                            .simulate_mouse_up(w, c, MouseButton::Left, Modifiers::default());
                        self.pump(50);
                    }
                    "sweep-id" => {
                        let id = args.first().ok_or(usage)?;
                        let (dx, dy) = (num(1)?, num(2)?);
                        let c = self.reveal(id)?.bounds.center();
                        self.cx
                            .simulate_mouse_move(w, c, None, Modifiers::default());
                        self.cx
                            .simulate_mouse_down(w, c, MouseButton::Left, Modifiers::default());
                        self.bench(&name, frames, |h, i| {
                            let t = (i + 1) as f32 / frames as f32;
                            let p = point(c.x + px(dx * t), c.y + px(dy * t));
                            h.cx.simulate_mouse_move(
                                h.window,
                                p,
                                MouseButton::Left,
                                Modifiers::default(),
                            );
                        })?;
                        let end = point(c.x + px(dx), c.y + px(dy));
                        self.cx
                            .simulate_mouse_up(w, end, MouseButton::Left, Modifiers::default());
                        self.pump(50);
                    }
                    "scan" => {
                        self.cx
                            .update(|cx| self.entity.update(cx, |ws, cx| ws.demo(cx)));
                        self.bench(&name, frames, |_, _| {})?
                    }
                    other => return Err(format!("bench: unknown kind {other}")),
                }
            }
            "record" => {
                let mut args = rest.split_whitespace();
                let (Some(path), Some(secs)) = (args.next(), args.next()) else {
                    return Err("record: PATH SECONDS [FPS]".into());
                };
                let secs: f32 = secs.parse().map_err(|e| format!("record: {e}"))?;
                let fps: f32 = args
                    .next()
                    .map_or(Ok(30.0), str::parse)
                    .map_err(|e| format!("record: {e}"))?;
                self.record(path, secs, fps)?;
            }
            "shot" | "shot-help" if !self.shots => {
                println!(
                    "{cmd} {}: skipped, no screenshots on this platform",
                    rest.trim()
                );
            }
            "shot" | "shot-help" => {
                self.pump(30);
                self.settle_springs();
                let target = if cmd == "shot-help" {
                    self.cx
                        .read(|cx| self.entity.read(cx).help_window_handle())
                        .ok_or("shot-help: help is not in its own window")?
                } else {
                    w
                };
                let img = self
                    .cx
                    .capture_screenshot(target)
                    .map_err(|e| format!("screenshot: {e}"))?;
                let path = shot_path(rest.trim());
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|e| format!("making {}: {e}", dir.display()))?;
                }
                img.save(&path)
                    .map_err(|e| format!("saving {}: {e}", path.display()))?;
                println!("shot {} {}x{}", path.display(), img.width(), img.height());
            }
            "state" => print!(
                "{}",
                self.cx.read(|cx| self.entity.read(cx).debug_state(cx))
            ),
            "sim" => {
                self.cx
                    .update(|cx| self.entity.update(cx, |w, cx| w.demo(cx)));
                self.pump(50);
            }
            "sim-hold" => {
                let at = match rest.trim() {
                    "" => 0.0,
                    f => f.parse().map_err(|e| format!("sim-hold: {e}"))?,
                };
                self.hold().arm_at(at);
            }
            "sim-fail" => {
                let n: u64 = rest.trim().parse().map_err(|e| format!("sim-fail: {e}"))?;
                self.cx
                    .update(|cx| self.entity.update(cx, |w, _| w.inject_job_failure(n)));
            }
            "sim-fault" => {
                for spec in rest.split_whitespace() {
                    match &self.host {
                        Some(h) => h.session().sim_faults().apply(spec)?,
                        None => self
                            .cx
                            .read(|cx| self.entity.read(cx).sim_faults().apply(spec))?,
                    }
                }
            }
            "notify-advance" => {
                let secs: u64 = rest
                    .trim()
                    .parse()
                    .map_err(|e| format!("notify-advance: {e}"))?;
                self.cx.update(|cx| {
                    self.entity.update(cx, |w, cx| {
                        w.notify_tick(Instant::now() + Duration::from_secs(secs), cx);
                    })
                });
                self.pump(50);
            }
            "notify-click" => {
                let n: usize = rest
                    .trim()
                    .parse()
                    .map_err(|e| format!("notify-click: {e}"))?;
                self.cx
                    .update(|cx| self.entity.update(cx, |w, cx| w.click_notification(n, cx)))?;
                self.pump(50);
            }
            "sim-step" => {
                let f: f32 = rest.trim().parse().map_err(|e| format!("sim-step: {e}"))?;
                self.hold().release_to(f);
                self.pump(50);
            }
            "render-hold" => flexdrum_app::workspace::render_hold::RENDERS.set(true),
            "render-release" => {
                flexdrum_app::workspace::render_hold::RENDERS.set(false);
                self.pump(50);
            }
            "load-hold" => flexdrum_app::workspace::render_hold::LOADS.set(true),
            "load-release" => {
                flexdrum_app::workspace::render_hold::LOADS.set(false);
                self.pump(50);
            }
            "sim-release" => {
                self.hold().release();
                self.pump(50);
            }
            "host-start" => {
                // `firmware` last: the host keeps firmware (none at first) and takes the app's.
                let (rest, firmware) = match rest.trim().strip_suffix(" firmware") {
                    Some(r) => (r, true),
                    None => (rest.trim(), false),
                };
                let firmware = firmware.then(|| {
                    let root = output_path("host-firmware");
                    let _ = std::fs::remove_dir_all(&root);
                    root
                });
                let (secret, pair) = match rest.trim().split_once(" pair=") {
                    Some((s, code)) => (s, Some(code)),
                    None => (rest.trim(), None),
                };
                let secret = Secret::parse(secret).ok_or("host-start: a longer secret")?;
                let pairing = pair
                    .map(|c| PairingCode::parse(c).ok_or("host-start: pair=8 digits"))
                    .transpose()?;
                let speed = self.cx.read(|cx| self.entity.read(cx).sim_speed_value());
                let host = Host::start(HostConfig {
                    bind: "127.0.0.1:0".parse().unwrap(),
                    secret,
                    source: HostSource::Simulator,
                    name: "test host".into(),
                    sim_speed: flextight::sim::SimSpeed::new(speed),
                    pairing,
                    hold: HoldConfig::new(Spill::new(
                        flexdrum_library::ConfigDir::resolve().spill(),
                        spill::MEMORY_BOUND,
                    )),
                    info: flexdrum_session::remote::compat::HostInfo::this(
                        env!("CARGO_PKG_VERSION"),
                        flexdrum_session::remote::compat::Install::Standalone,
                    ),
                    update: None,
                    accept_firmware: firmware.is_some(),
                    firmware,
                })
                .map_err(|e| format!("host-start: {e}"))?;
                let address = host.addr().to_string();
                self.cx.update(|cx| {
                    self.entity
                        .update(cx, |w, cx| w.set_network_address(&address, cx))
                });
                self.host = Some(host);
                self.pump(50);
            }
            "plug-in" => {
                let scanners = rest
                    .split_whitespace()
                    .map(|w| {
                        let (key, loader) = match w.strip_suffix(":loader") {
                            Some(key) => (key, true),
                            None => (w, false),
                        };
                        flextight::model::Model::from_key(key)
                            .map(|m| (m, loader))
                            .ok_or(format!("plug-in: no scanner {key:?}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                self.cx.update(|cx| {
                    self.entity
                        .update(cx, |w, cx| w.plug_in_scanners(&scanners, cx))
                });
                self.pump(200);
            }
            "scanner-access" => {
                let missing = match rest.trim() {
                    "missing" => true,
                    "ok" => false,
                    _ => return Err("scanner-access missing|ok".into()),
                };
                self.cx.update(|cx| {
                    self.entity
                        .update(cx, |w, cx| w.pin_scanner_access(missing, cx))
                });
                self.pump(50);
            }
            "update-found" => {
                self.cx.update(|cx| {
                    self.entity
                        .update(cx, |w, cx| w.pin_update_found(rest.trim(), cx))
                })?;
                self.pump(50);
            }
            "sharing-look" => {
                let e = self.entity.clone();
                self.cx
                    .update(|cx| e.update(cx, |w, cx| w.look_at_sharing(cx)));
                self.pump(50);
            }
            "flexctl" => {
                let found =
                    (rest.trim() != "none").then(|| flexdrum_app::workspace::cli_tool::Found {
                        path: "/usr/local/bin/flexctl".into(),
                        install: flexdrum_session::remote::compat::Install::Standalone,
                        in_path: true,
                        version: match rest.trim() {
                            "same" => Some(env!("CARGO_PKG_VERSION").into()),
                            "broken" => None,
                            version => Some(version.into()),
                        },
                    });
                self.cx
                    .update(|cx| self.entity.update(cx, |w, cx| w.pin_cli_tool(found, cx)));
                self.pump(50);
            }
            "host-access" => {
                use flexdrum_app::session::StepError;
                let error = match rest.trim() {
                    "search" => StepError::HostMayNotSearch,
                    "use" => StepError::HostMayNotUse,
                    _ => return Err("host-access search|use".into()),
                };
                self.cx.update(|cx| {
                    self.entity
                        .update(cx, |w, cx| w.refuse_host_access(error, cx))
                });
                self.pump(50);
            }
            "scanner-driver" => {
                use flextight::transport::driver::Install;
                let (missing, added) = match rest.trim() {
                    "missing" => (true, Ok(Install::Done)),
                    "refused" => (true, Ok(Install::Refused)),
                    "fails" => (true, Err("Access is denied. [0x5]".to_string())),
                    "ok" => (false, Ok(Install::Done)),
                    _ => return Err("scanner-driver missing|refused|fails|ok".into()),
                };
                self.cx.update(|cx| {
                    self.entity
                        .update(cx, |w, cx| w.pin_scanner_driver(missing, added, cx))
                });
                self.pump(50);
            }
            "driver-fixture" => {
                flextight::firmware::driver::write_synthetic(&output_path(&unquote(rest)))
                    .map_err(|e| format!("driver-fixture: {e}"))?;
            }
            "net-found" => {
                let mut parts = rest.split_whitespace();
                let (Some(name), Some(address)) = (parts.next(), parts.next()) else {
                    return Err("net-found NAME ADDRESS [pair]".into());
                };
                let address: std::net::SocketAddr = match address {
                    "host" => self
                        .host
                        .as_ref()
                        .ok_or("net-found: no host-start yet")?
                        .addr(),
                    a => a.parse().map_err(|e| format!("net-found: {e}"))?,
                };
                let mut pairing = false;
                let mut model = None;
                for word in parts {
                    match word.strip_prefix("model=") {
                        Some(key) => model = Some(key),
                        None => pairing |= word == "pair",
                    }
                }
                self.cx.update(|cx| {
                    self.entity.update(cx, |w, cx| {
                        w.inject_found_host(name, address, pairing, model);
                        cx.notify();
                    })
                });
                self.pump(50);
            }
            "host-drop" => {
                self.cx.read(|cx| self.entity.read(cx).sever_network());
                self.pump(50);
            }
            "task-hold" => {
                self.cx.read(|cx| self.entity.read(cx).hold_tasks(true));
            }
            "task-release" => {
                self.cx.read(|cx| self.entity.read(cx).hold_tasks(false));
                self.pump(50);
            }
            "open" => {
                let rest = rest.trim();
                let path = match rest.strip_prefix("out:") {
                    Some(rel) => output_path(rel),
                    None => std::path::PathBuf::from(rest),
                };
                self.cx
                    .update(|cx| self.entity.update(cx, |w, cx| w.open_paths(vec![path], cx)));
                self.pump(50);
            }
            "answer" => {
                let paths: Vec<_> = split_args(rest)
                    .map_err(|e| format!("answer: {e}"))?
                    .iter()
                    .map(|p| match p.strip_prefix("out:") {
                        Some(rel) => output_path(rel),
                        None => std::path::PathBuf::from(p),
                    })
                    .collect();
                let answer = (!paths.is_empty()).then_some(paths);
                self.cx.update(|cx| pick::queue_answer(cx, answer));
            }
            "import-firmware" => {
                let path = output_path(&unquote(rest));
                self.cx
                    .update(|cx| self.entity.update(cx, |w, cx| w.import_firmware(path, cx)));
                self.pump(50);
            }
            "firmware-fixture" => {
                flextight::firmware::import::write_synthetic_all(&output_path(&unquote(rest)), 185)
                    .map_err(|e| format!("firmware-fixture: {e}"))?;
            }
            "export" => {
                let path = output_path(&unquote(rest));
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("export: {e}"))?;
                }
                self.cx
                    .update(|cx| self.entity.update(cx, |w, cx| w.export_to(path, cx)));
                self.pump(50);
            }
            "expect-file" => {
                let args = split_args(rest).map_err(|e| format!("expect-file: {e}"))?;
                let mut parts = args.iter();
                let path = output_path(parts.next().ok_or("expect-file: no path")?);
                let path = path.display();
                let bytes = std::fs::read(path.to_string())
                    .map_err(|e| format!("expect-file {path}: {e}"))?;
                if bytes.is_empty() {
                    return Err(format!("expect-file {path}: empty"));
                }
                if let Some(magic) = parts.next() {
                    let head = &bytes[..bytes.len().min(16)];
                    if !head.windows(magic.len()).any(|w| w == magic.as_bytes()) {
                        return Err(format!("expect-file {path}: no {magic:?} in {head:?}"));
                    }
                }
                println!("file {path} {} bytes", bytes.len());
            }
            "expect-no-file" => {
                let path = output_path(&unquote(rest));
                if path.exists() {
                    return Err(format!("expect-no-file {}: it exists", path.display()));
                }
            }
            "expect-file-has" => {
                let (path, text) = rest
                    .trim()
                    .split_once(' ')
                    .ok_or("expect-file-has: PATH TEXT")?;
                let path = output_path(path);
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("expect-file-has {}: {e}", path.display()))?;
                if !bytes.windows(text.len()).any(|w| w == text.as_bytes()) {
                    return Err(format!("expect-file-has {}: no {text:?}", path.display()));
                }
                println!("file {} has {text}", path.display());
            }
            "expect-file-lacks" => {
                let (path, text) = rest
                    .trim()
                    .rsplit_once(' ')
                    .ok_or("expect-file-lacks: PATH TEXT")?;
                let path = output_path(path);
                let bytes = std::fs::read(&path)
                    .map_err(|e| format!("expect-file-lacks {}: {e}", path.display()))?;
                if bytes.windows(text.len()).any(|w| w == text.as_bytes()) {
                    return Err(format!(
                        "expect-file-lacks {}: has {text:?}",
                        path.display()
                    ));
                }
                println!("file {} lacks {text}", path.display());
            }
            "wait-for" => {
                let end = Instant::now() + Duration::from_secs(30);
                loop {
                    let state = self.cx.read(|cx| self.entity.read(cx).debug_state(cx));
                    if state.contains(rest.trim()) {
                        break;
                    }
                    if Instant::now() > end {
                        return Err(format!(
                            "no {:?} in state after 30 s:\n{state}",
                            rest.trim()
                        ));
                    }
                    self.pump(20);
                }
            }
            "expect" => {
                // Fails the script unless the state text contains the given words.
                let state = self.cx.read(|cx| self.entity.read(cx).debug_state(cx));
                if !state.contains(rest.trim()) {
                    return Err(format!("expected {:?} in state:\n{state}", rest.trim()));
                }
            }
            "expect-end" => {
                let (label, tail) = rest
                    .split_once('|')
                    .map(|(l, t)| (l.trim(), t.trim()))
                    .ok_or("expect-end LABEL | TAIL")?;
                let state = self.cx.read(|cx| self.entity.read(cx).debug_state(cx));
                let line = state.lines().find(|l| l.starts_with(label));
                let ok = line.is_some_and(|l| {
                    l.strip_suffix(tail)
                        .is_some_and(|head| head.ends_with([' ', ':']))
                });
                if !ok {
                    return Err(format!(
                        "expect-end: {label:?} line does not end with {tail:?}: {line:?}"
                    ));
                }
            }
            "expect-not" => {
                let state = self.cx.read(|cx| self.entity.read(cx).debug_state(cx));
                if state.contains(rest.trim()) {
                    return Err(format!(
                        "did not expect {:?} in state:\n{state}",
                        rest.trim()
                    ));
                }
            }
            "library-fixture-roll" => {
                let (dir, frames) = rest
                    .trim()
                    .rsplit_once(' ')
                    .ok_or("library-fixture-roll: DIR FRAMES")?;
                let frames = frames
                    .parse()
                    .map_err(|e| format!("library-fixture-roll: {e}"))?;
                flexdrum_library::fixtures::write_roll(&output_path(&unquote(dir)), frames)
                    .map_err(|e| format!("library-fixture-roll: {e}"))?;
            }
            "library-fixture" => {
                let files = flexdrum_library::fixtures::write_folder(&output_path(&unquote(rest)))
                    .map_err(|e| format!("library-fixture: {e}"))?;
                println!("library-fixture {} files", files.len());
            }
            "exposure-fixture" => {
                let files =
                    flexdrum_library::fixtures::write_exposure_roll(&output_path(&unquote(rest)))
                        .map_err(|e| format!("exposure-fixture: {e}"))?;
                println!("exposure-fixture {} files", files.len());
            }
            "checker-fixture" => {
                let path = output_path(&unquote(rest));
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("checker-fixture: {e}"))?;
                }
                flexdrum_library::fixtures::write_checker(&path)
                    .map_err(|e| format!("checker-fixture: {e}"))?;
                println!("checker-fixture {}", path.display());
            }
            "target-fixture" => {
                let dir = output_path(&unquote(rest));
                flexdrum_library::fixtures::write_target(&dir)
                    .map_err(|e| format!("target-fixture: {e}"))?;
                println!("target-fixture {}", dir.display());
            }
            "dusty-fixture" => {
                let path = output_path(&unquote(rest));
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("dusty-fixture: {e}"))?;
                }
                flexdrum_library::fixtures::write_dusty(&path)
                    .map_err(|e| format!("dusty-fixture: {e}"))?;
                println!("dusty-fixture {}", path.display());
            }
            "expect-seamless-tiles" => {
                let n = self.tile_seams()?;
                if n == 0 {
                    return Err("expect-seamless-tiles: no tile boundary in view".into());
                }
                println!("seamless across {n} tile boundaries");
            }
            "library-import" => {
                let path = output_path(&unquote(rest));
                self.cx.update(|cx| {
                    self.entity
                        .update(cx, |w, cx| w.library_import(vec![path], cx))
                });
                self.pump(50);
            }
            "copy-tree" => {
                let args = split_args(rest)?;
                let [src, dst] = args.as_slice() else {
                    return Err("copy-tree SRC DST".into());
                };
                copy_tree(&output_path(src), &output_path(dst))
                    .map_err(|e| format!("copy-tree: {e}"))?;
            }
            "rename" => {
                let args = split_args(rest)?;
                let [src, dst] = args.as_slice() else {
                    return Err("rename SRC DST".into());
                };
                let dst = output_path(dst);
                if let Some(dir) = dst.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("rename: {e}"))?;
                }
                std::fs::rename(output_path(src), &dst).map_err(|e| format!("rename: {e}"))?;
            }
            "library-watch" => {
                self.cx
                    .update(|cx| self.entity.update(cx, |w, cx| w.watch_library_folders(cx)));
                self.pump(50);
            }
            "delete" => {
                let path = output_path(&unquote(rest));
                std::fs::remove_file(&path)
                    .map_err(|e| format!("delete {}: {e}", path.display()))?;
            }
            "plant-keyword" => {
                let args = split_args(rest)?;
                let [path, word] = args.as_slice() else {
                    return Err("plant-keyword PATH WORD".into());
                };
                plant_keyword(&output_path(path), word)
                    .map_err(|e| format!("plant-keyword: {e}"))?;
            }
            "flip-byte" => {
                let args = split_args(rest)?;
                let [path, offset] = args.as_slice() else {
                    return Err("flip-byte PATH OFFSET".into());
                };
                let offset: i64 = offset.parse().map_err(|_| "flip-byte: bad OFFSET")?;
                flip_byte(&output_path(path), offset).map_err(|e| format!("flip-byte: {e}"))?;
            }
            "touch" => {
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(output_path(rest.trim().trim_matches('"')))
                    .and_then(|f| f.set_modified(std::time::SystemTime::now()))
                    .map_err(|e| format!("touch: {e}"))?;
            }
            "restart" => {
                let old = self.window;
                let _ = self
                    .cx
                    .update_window(old, |_, window, _| window.remove_window());
                self.pump(100);
                let (window, entity) = open_window(&mut self.cx, self.size, self.scale);
                self.window = window;
                self.entity = entity;
                self.instant_sim();
                let e = self.entity.clone();
                self.cx.update(|cx| {
                    e.update(cx, |w, _| {
                        w.pin_fx_lag();
                        w.pin_arm();
                    })
                });
                self.pump(200);
            }
            "expect-clipboard" => {
                let text = self
                    .cx
                    .read(|cx| cx.read_from_clipboard())
                    .and_then(|c| c.text())
                    .unwrap_or_default();
                if !text.contains(rest.trim()) {
                    return Err(format!(
                        "expected {:?} on the clipboard:\n{text}",
                        rest.trim()
                    ));
                }
            }
            "log" => {
                let (level, text) = rest.trim().split_once(' ').ok_or("log LEVEL TEXT")?;
                let level: log::Level = level.parse().map_err(|_| "log: bad LEVEL")?;
                log::log!(target: "flexdrum_app::uitest", level, "{text}");
            }
            "expect-log" | "expect-log-not" => {
                let path = flexdrum_app::logging::current_file().ok_or("no log file")?;
                let log = std::fs::read_to_string(&path).unwrap_or_default();
                let want = cmd == "expect-log";
                if log.contains(rest.trim()) != want {
                    let lines: Vec<&str> = log.lines().collect();
                    let tail = lines[lines.len().saturating_sub(30)..].join("\n");
                    return Err(format!(
                        "{cmd} {:?}: {} ends:\n{tail}",
                        rest.trim(),
                        path.display()
                    ));
                }
            }
            // A request as the control connection gets it: it must work, or be refused for a
            // reason (`control-refused NotNow {...}`).
            "control" | "control-refused" => {
                let (want, json) = match cmd {
                    "control" => ("Ok(())".to_string(), rest),
                    _ => {
                        let (why, json) = rest.split_once(' ').ok_or("control-refused WHY JSON")?;
                        (format!("Err({why})"), json)
                    }
                };
                let request = serde_json::from_str(json).map_err(|e| format!("control: {e}"))?;
                let done = self
                    .cx
                    .update(|cx| flexdrum_app::workspace::control::perform(&request, cx));
                if format!("{done:?}") != want {
                    return Err(format!("control {json}: {done:?}, not {want}"));
                }
                self.pump(50);
            }
            // The real control connection of this run's config folder, for a program outside.
            "control-listen" => {
                let root = flexdrum_library::ConfigDir::resolve().root().to_path_buf();
                self.cx
                    .update(|cx| flexdrum_app::workspace::control::serve_control(root, cx));
                self.pump(50);
            }
            "echo" => println!("{rest}"),
            other => return Err(format!("unknown command {other:?}")),
        }
        Ok(())
    }
}

/// `p`, or for a relative path, `p` in the output folder.
/// Where `shot` saves: absolute paths as given; relative ones under `FLEXDRUM_UITEST_SHOTS`, or
/// `out/ui-shots` (git-ignored) in the current folder, so screenshots survive the run's throwaway
/// output folder and scripts carry no machine-specific paths.
fn shot_path(p: &str) -> std::path::PathBuf {
    let p = std::path::PathBuf::from(p);
    if p.is_absolute() {
        return p;
    }
    std::env::var_os("FLEXDRUM_UITEST_SHOTS")
        .map_or_else(
            || std::path::PathBuf::from("out/ui-shots"),
            std::path::PathBuf::from,
        )
        .join(p)
}

/// Drops a trailing comment: a `#` that starts the line or follows whitespace, and is followed by
/// whitespace or the end. A `#` inside a word (`accent=#fff`, `2026-041 #1.jpg`) is text.
fn strip_comment(line: &str) -> &str {
    let mut prev_ws = true;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '#' && prev_ws && chars.peek().is_none_or(|&(_, n)| n.is_whitespace()) {
            return line[..i].trim();
        }
        prev_ws = c.is_whitespace();
    }
    line.trim()
}

/// Splits a command's arguments on whitespace; single or double quotes group words with spaces
/// (and may sit inside a word: `out:"a b.tif"`).
fn split_args(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                in_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    out.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            (None, c) => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if quote.is_some() {
        return Err("unterminated quote".into());
    }
    if in_word {
        out.push(cur);
    }
    Ok(out)
}

/// A command's single path argument, with optional quotes around it removed.
fn unquote(rest: &str) -> String {
    match split_args(rest) {
        Ok(mut a) if a.len() == 1 => a.remove(0),
        _ => rest.trim().to_owned(),
    }
}

/// Copies the files under `src` (all depths) to the same places under `dst`.
fn copy_tree(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &to)?;
        } else {
            std::fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

/// Flips one bit at `offset` and restores the file's modification time.
/// What another program does to an export: adds a keyword and a rating to the JPEG's XMP packet
/// (the scan data stays as it was).
fn plant_keyword(path: &std::path::Path, word: &str) -> std::io::Result<()> {
    let mut b = std::fs::read(path)?;
    let id = b"http://ns.adobe.com/xap/1.0/\0";
    let at = b
        .windows(id.len())
        .position(|w| w == id)
        .ok_or_else(|| std::io::Error::other("no XMP packet"))?;
    let seg = at - 4;
    let len = usize::from(u16::from_be_bytes([b[seg + 2], b[seg + 3]]));
    let end = seg + 2 + len;
    let close = b"  </rdf:Description>";
    let pos = b[at..end]
        .windows(close.len())
        .position(|w| w == close)
        .ok_or_else(|| std::io::Error::other("no rdf:Description"))?
        + at;
    let add = format!(
        "   <dc:subject><rdf:Bag><rdf:li>{word}</rdf:li></rdf:Bag></dc:subject>\n   \
         <xmp:Rating>5</xmp:Rating>\n"
    );
    b.splice(pos..pos, add.bytes());
    let len = (len + add.len()) as u16;
    b[seg + 2..seg + 4].copy_from_slice(&len.to_be_bytes());
    std::fs::write(path, b)
}

fn flip_byte(path: &std::path::Path, offset: i64) -> std::io::Result<()> {
    let mtime = std::fs::metadata(path)?.modified()?;
    let mut bytes = std::fs::read(path)?;
    // A negative offset counts from the end of the file.
    let offset = usize::try_from(offset)
        .unwrap_or_else(|_| bytes.len().saturating_sub(offset.unsigned_abs() as usize));
    let b = bytes
        .get_mut(offset)
        .ok_or_else(|| std::io::Error::other("offset past the end of the file"))?;
    *b ^= 1;
    std::fs::write(path, bytes)?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .set_modified(mtime)
}

fn output_path(p: &str) -> std::path::PathBuf {
    let p = std::path::PathBuf::from(p);
    match std::env::var_os("FLEXDRUM_OUTPUT_DIR") {
        Some(dir) if p.is_relative() => std::path::PathBuf::from(dir).join(p),
        _ => p,
    }
}

fn main() {
    // Folders this run made for itself; removed at exit (a full-frame scan is hundreds of MB)
    // unless FLEXDRUM_UITEST_KEEP is set.
    let mut throwaway = Vec::new();
    // Scans and saves go to a throwaway folder unless the caller chose one.
    if std::env::var_os("FLEXDRUM_OUTPUT_DIR").is_none() {
        let own = std::env::temp_dir().join(format!("flexdrum-uitest-{}", std::process::id()));
        throwaway.push(own.clone());
        // One level down: the Library looks for missing scans in the folder above too, where the
        // same made-up scans of scripts that run at the same time would be found (#907).
        let dir = own.join("out");
        // SAFETY: single-threaded at this point, before any other thread is started.
        unsafe { std::env::set_var("FLEXDRUM_OUTPUT_DIR", &dir) };
        println!("output dir {}", dir.display());
    }
    // Batch export's "move to the Trash" goes to a folder in the output folder, never the
    // user's Trash.
    if std::env::var_os("FLEXDRUM_TRASH_DIR").is_none()
        && let Some(out) = std::env::var_os("FLEXDRUM_OUTPUT_DIR")
    {
        // SAFETY: as above.
        unsafe {
            std::env::set_var(
                "FLEXDRUM_TRASH_DIR",
                std::path::Path::new(&out).join("Trash"),
            )
        };
    }
    // Holder profiles and settings too, so tests never touch the user's.
    if std::env::var_os("FLEXDRUM_CONFIG_DIR").is_none() {
        let dir =
            std::env::temp_dir().join(format!("flexdrum-uitest-config-{}", std::process::id()));
        throwaway.push(dir.clone());
        // SAFETY: as above.
        unsafe { std::env::set_var("FLEXDRUM_CONFIG_DIR", &dir) };
    }
    // The app's logger, writing to the run's config folder.
    flexdrum_app::logging::init(Some(flexdrum_library::ConfigDir::resolve().logs()));
    // The performance profile, so scripts do not depend on the machine they run on.
    {
        use flexdrum_app::performance::{Profile, pick};
        let profile = match std::env::var("FLEXDRUM_UITEST_PROFILE").as_deref() {
            Err(_) | Ok("full") => Profile::Full,
            Ok("reduced") => Profile::Reduced,
            Ok("auto") => Profile::Auto,
            Ok(other) => panic!("FLEXDRUM_UITEST_PROFILE: {other}? (full, reduced or auto)"),
        };
        let mut s = flexdrum_app::workspace::AppSettings::load();
        pick(&mut s, profile, &flexdrum_app::platform::machine());
        // Dark, as before the System theme, so shots do not depend on the test window's
        // appearance. A script that wants System selects it.
        if !flexdrum_library::ConfigDir::resolve().settings().exists() {
            s.follow_system = false;
        }
        // An earlier version showed the welcome guide before its beta notice existed.
        if std::env::var_os("FLEXDRUM_UITEST_GUIDE_SEEN").is_some() {
            s.firmware_intro_seen = true;
        }
        s.save();
    }
    // Scripts start on the bare window, not the first-run firmware sheet, unless they ask.
    if std::env::var_os("FLEXDRUM_SKIP_ONBOARDING").is_none() {
        // SAFETY: as above.
        unsafe { std::env::set_var("FLEXDRUM_SKIP_ONBOARDING", "1") };
    }
    let mut size_arg = (1440.0f32, 900.0f32);
    let mut scale_arg = None;
    let mut script: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--size" {
            let v = args.next().expect("--size WxH");
            let (w, h) = v.split_once('x').expect("--size WxH");
            size_arg = (w.parse().expect("width"), h.parse().expect("height"));
        } else if a == "--scale" {
            let v = args.next().expect("--scale S");
            scale_arg = Some(v.parse::<f32>().expect("--scale S"));
        } else {
            script = Some(a);
        }
    }

    let mut cx = ui_test_context(Arc::new(flexdrum_app::icons::Assets));
    cx.update(|cx| {
        flexdrum_app::fonts::ensure_ui_font(cx);
        gpui_kit::init(cx);
        flexdrum_app::fonts::name_ui_font(cx);
        let s = flexdrum_app::workspace::AppSettings::load();
        flexdrum_app::workspace::apply_look(&s, cx);
        flexdrum_app::workspace::bind_keys(cx);
    });
    let (window, entity) = open_window(&mut cx, size_arg, scale_arg);
    let mut h = Harness {
        cx,
        window,
        entity,
        size: size_arg,
        scale: scale_arg,
        animate: std::env::var_os("FLEXDRUM_UITEST_ANIMATE").map(|_| Instant::now()),
        held: None,
        saved: Default::default(),
        work_mark: Default::default(),
        host: None,
        shots: captures_pixels(),
    };
    h.instant_sim();
    let e = h.entity.clone();
    h.cx.update(|cx| {
        e.update(cx, |w, cx| {
            w.pin_scanner_access(false, cx);
            w.pin_cli_tool(None, cx);
            w.pin_fx_lag();
            w.pin_arm();
            w.record_notifications();
            w.record_opens();
        })
    });
    h.pump(100);
    if !flexdrum_app::platform::MAC {
        let row = h.placed("menu-row").expect("menu row").bounds;
        assert!(
            row.origin.y == px(0.) && row.size.height == px(menu_row()),
            "the menu row is drawn at {row:?}, not {}pt tall at the top: update `menu_row`",
            menu_row()
        );
    }

    let reader: Box<dyn BufRead> = match script.as_deref() {
        None | Some("-") => Box::new(std::io::BufReader::new(std::io::stdin())),
        Some(path) => {
            let mut s = String::new();
            std::fs::File::open(path)
                .and_then(|mut f| f.read_to_string(&mut s))
                .expect("read script");
            Box::new(std::io::Cursor::new(s))
        }
    };
    let check_stale = std::env::var_os("FLEXDRUM_UITEST_CHECK_STALE").is_some();
    let times = std::env::var_os("FLEXDRUM_UITEST_TIMES").is_some();
    let mut failed = false;
    for (n, line) in reader.lines().enumerate() {
        let line = line.expect("read line");
        let started = Instant::now();
        let checked = h.run(&line).and_then(|()| {
            if check_stale {
                h.check_fresh(n + 1, &line)
            } else {
                Ok(())
            }
        });
        if times {
            eprintln!(
                "{:7.0} ms  line {}: {line}",
                started.elapsed().as_secs_f64() * 1e3,
                n + 1
            );
        }
        if let Err(e) = checked {
            eprintln!("line {}: {line}: {e}", n + 1);
            failed = true;
            break;
        }
    }
    if std::env::var_os("FLEXDRUM_UITEST_KEEP").is_none() {
        for dir in &throwaway {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    std::process::exit(i32::from(failed));
}

#[cfg(test)]
mod tests {
    use super::{split_args, strip_comment};

    #[test]
    fn comments_need_a_lone_hash() {
        assert_eq!(strip_comment("# note"), "");
        assert_eq!(strip_comment("#"), "");
        assert_eq!(strip_comment("  # note"), "");
        assert_eq!(strip_comment("keys a # note"), "keys a");
        assert_eq!(strip_comment("expect-file x.cube #"), "expect-file x.cube");
        assert_eq!(strip_comment("expect a #1.jpg b"), "expect a #1.jpg b");
        assert_eq!(
            strip_comment("expect accent=#f2a93b"),
            "expect accent=#f2a93b"
        );
        assert_eq!(strip_comment("expect a#b"), "expect a#b");
    }

    #[test]
    fn splits_plain_and_quoted_words() {
        assert_eq!(split_args("").unwrap(), Vec::<String>::new());
        assert_eq!(split_args("a  b").unwrap(), ["a", "b"]);
        assert_eq!(
            split_args("\"a b/c d.tif\" x").unwrap(),
            ["a b/c d.tif", "x"]
        );
        assert_eq!(split_args("out:'a b.tif'").unwrap(), ["out:a b.tif"]);
        assert_eq!(split_args("\"\"").unwrap(), [""]);
        assert!(split_args("\"open").is_err());
    }
}
