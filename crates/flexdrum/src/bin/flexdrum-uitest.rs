//! Offscreen UI test harness: opens the real Flexdrum window without showing it on any
//! display, plays a script of input events, and writes screenshots rendered directly on the GPU.
//! Works with the screen asleep or locked, so the UI can be tested unattended.
//!
//! Usage: `flexdrum-uitest [--size WxH] [SCRIPT]`  (reads stdin when SCRIPT is omitted or `-`)
//! The window size is fixed at launch: macOS applies resizes on its run loop, which this
//! harness does not spin, so test small layouts with `--size`.
//!
//! Script commands, one per line (`#` starts a comment; coordinates are window points):
//!   click X Y [MODS]       left click; MODS: any of shift, secondary (cmd/ctrl), alt
//!   drag X1 Y1 X2 Y2       left-button drag in 12 steps
//!   move X Y               mouse move
//!   scroll X Y DY          scroll the area under X Y down by DY points (negative: up)
//!   keys KEYSTROKES        e.g. `keys secondary-z escape` (secondary = cmd on macOS, ctrl elsewhere)
//!   type TEXT              typed characters
//!   wait MS                let the app run for MS milliseconds
//!   idle [SECONDS]         wait until nothing is scanning, rendering or saving (default 120 s)
//!   shot PATH.png          screenshot of the window
//!   state                  print the window's state as text
//!   sim                    connect the simulator and take a preview
//!   open PATH              open a file as if picked in the Open dialog
//!   expect TEXT            fail unless `state` output contains TEXT
//!   expect-not TEXT        fail when `state` output contains TEXT
//!   wait-for TEXT          let the app run until `state` contains TEXT (fails after 30 s)
//!   echo TEXT              print TEXT
//!
//! Scans are written to $FLEXDRUM_OUTPUT_DIR, or a fresh temp folder when it is unset.
//! The simulator runs instantly unless $FLEXDRUM_SIM_SPEED is set (e.g. `# env:
//! FLEXDRUM_SIM_SPEED=8`).

use std::io::{BufRead, Read};
use std::sync::Arc;
use std::time::{Duration, Instant};

use flexdrum_app::workspace::Workspace;
use gpui_kit::*;

struct Harness {
    cx: VisualTestAppContext,
    window: AnyWindowHandle,
    entity: Entity<Workspace>,
}

impl Harness {
    /// Runs foreground work and lets the scanner thread and background tasks progress.
    fn pump(&mut self, for_ms: u64) {
        let end = Instant::now() + Duration::from_millis(for_ms);
        loop {
            self.cx.run_until_parked();
            let _ = self
                .cx
                .update_window(self.window, |_, window, _| window.refresh());
            self.cx.run_until_parked();
            if Instant::now() >= end {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn point(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn run(&mut self, line: &str) -> Result<(), String> {
        let line = line.split('#').next().unwrap_or("").trim();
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
                let mut m = Modifiers::default();
                for word in parts {
                    match word {
                        "shift" => m.shift = true,
                        "alt" => m.alt = true,
                        "secondary" if cfg!(target_os = "macos") => m.platform = true,
                        "secondary" => m.control = true,
                        other => return Err(format!("unknown modifier {other}")),
                    }
                }
                self.cx
                    .simulate_mouse_move(w, Self::point(n[0], n[1]), None, m);
                self.cx.simulate_click(w, Self::point(n[0], n[1]), m);
                self.pump(50);
            }
            "move" => {
                let n = nums()?;
                self.cx
                    .simulate_mouse_move(w, Self::point(n[0], n[1]), None, Modifiers::default());
                self.pump(20);
            }
            "drag" => {
                let n = nums()?;
                let (a, b) = (Self::point(n[0], n[1]), Self::point(n[2], n[3]));
                self.cx
                    .simulate_mouse_move(w, a, None, Modifiers::default());
                self.cx
                    .simulate_mouse_down(w, a, MouseButton::Left, Modifiers::default());
                for i in 1..=12 {
                    let t = i as f32 / 12.0;
                    let p = Self::point(n[0] + (n[2] - n[0]) * t, n[1] + (n[3] - n[1]) * t);
                    self.cx
                        .simulate_mouse_move(w, p, MouseButton::Left, Modifiers::default());
                    self.pump(5);
                }
                self.cx
                    .simulate_mouse_up(w, b, MouseButton::Left, Modifiers::default());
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
                    if Instant::now() > end {
                        return Err(format!("still busy after {secs} s"));
                    }
                    self.pump(50);
                }
                self.pump(100);
            }
            "shot" => {
                self.pump(30);
                let img = self
                    .cx
                    .capture_screenshot(w)
                    .map_err(|e| format!("screenshot: {e}"))?;
                img.save(rest.trim())
                    .map_err(|e| format!("saving {rest}: {e}"))?;
                println!("shot {} {}x{}", rest.trim(), img.width(), img.height());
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
            "open" => {
                let path = std::path::PathBuf::from(rest.trim());
                self.cx
                    .update(|cx| self.entity.update(cx, |w, cx| w.open_paths(vec![path], cx)));
                self.pump(50);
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
            "expect-not" => {
                let state = self.cx.read(|cx| self.entity.read(cx).debug_state(cx));
                if state.contains(rest.trim()) {
                    return Err(format!(
                        "did not expect {:?} in state:\n{state}",
                        rest.trim()
                    ));
                }
            }
            "echo" => println!("{rest}"),
            other => return Err(format!("unknown command {other:?}")),
        }
        Ok(())
    }
}

fn main() {
    env_logger::init();
    // Scans and saves go to a throwaway folder unless the caller chose one.
    if std::env::var_os("FLEXDRUM_OUTPUT_DIR").is_none() {
        let dir = std::env::temp_dir().join(format!("flexdrum-uitest-{}", std::process::id()));
        // SAFETY: single-threaded at this point, before any other thread is started.
        unsafe { std::env::set_var("FLEXDRUM_OUTPUT_DIR", &dir) };
        println!("output dir {}", dir.display());
    }
    // Holder profiles and settings too, so tests never touch the user's.
    if std::env::var_os("FLEXDRUM_CONFIG_DIR").is_none() {
        let dir =
            std::env::temp_dir().join(format!("flexdrum-uitest-config-{}", std::process::id()));
        // SAFETY: as above.
        unsafe { std::env::set_var("FLEXDRUM_CONFIG_DIR", &dir) };
    }
    let mut size_arg = (1440.0f32, 900.0f32);
    let mut script: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--size" {
            let v = args.next().expect("--size WxH");
            let (w, h) = v.split_once('x').expect("--size WxH");
            size_arg = (w.parse().expect("width"), h.parse().expect("height"));
        } else {
            script = Some(a);
        }
    }

    let platform = gpui_kit::platform::current_platform(false);
    let mut cx =
        VisualTestAppContext::with_asset_source(platform, Arc::new(flexdrum_app::icons::Assets));
    cx.update(|cx| {
        gpui_kit::init(cx);
        let s = flexdrum_app::workspace::AppSettings::load();
        flexdrum_app::theme::apply(s.brightness, s.accent, s.text_size, cx);
        flexdrum_app::workspace::bind_keys(cx);
    });
    let slot: std::rc::Rc<std::cell::RefCell<Option<Entity<Workspace>>>> = Default::default();
    let fill = slot.clone();
    let window = cx
        .open_offscreen_window(size(px(size_arg.0), px(size_arg.1)), move |window, cx| {
            let ws = cx.new(|cx| Workspace::new(window, cx));
            *fill.borrow_mut() = Some(ws.clone());
            // Same root as gpui_kit::open_window, which the component widgets expect.
            cx.new(|cx| gpui_kit::base::Root::new(ws, window, cx))
        })
        .expect("open offscreen window");
    let entity = slot.borrow_mut().take().expect("workspace entity");
    let mut h = Harness {
        cx,
        window: window.into(),
        entity,
    };
    // The simulator runs instantly in tests unless the script asks for a speed.
    if std::env::var_os("FLEXDRUM_SIM_SPEED").is_none() {
        let e = h.entity.clone();
        h.cx.update(|cx| e.update(cx, |w, cx| w.set_sim_speed(0.0, cx)));
    }
    h.pump(100);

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
    let mut failed = false;
    for (n, line) in reader.lines().enumerate() {
        let line = line.expect("read line");
        if let Err(e) = h.run(&line) {
            eprintln!("line {}: {line}: {e}", n + 1);
            failed = true;
            break;
        }
    }
    std::process::exit(i32::from(failed));
}
