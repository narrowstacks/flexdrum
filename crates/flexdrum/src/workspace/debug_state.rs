//! The plain-text state dump the UI test harness reads.

use flexdrum_imaging::develop::{self, Adjustments};
use gpui_kit::*;

use super::{Workspace, info, prefs, viewer};
use crate::batch::{self, Orient};
use crate::doc::Kind;

impl Workspace {
    /// A plain-text summary of what the window shows, for the UI test harness.
    pub fn debug_state(&self, cx: &App) -> String {
        let mut out = format!(
            "connected: {}\nbusy: {}\nstatus: {}\nstatus mark: {:?}\nframe: {}\nfilm: {:?}\nengine: {:?}\nselected: {:?}\nmarked: {}\n",
            self.connected
                .as_ref()
                .map(|(n, s)| format!("{n} {s}"))
                .unwrap_or_else(|| "no".into()),
            self.busy,
            self.status_line(),
            self.status_mark(),
            self.frame.name,
            self.film,
            self.engine,
            self.selected,
            self.marked.len(),
        );
        out += &self.tasks_debug(cx);
        if let Some(f) = self
            .selected
            .and_then(|i| develop::fade(&self.docs[i].setting()))
        {
            out += &format!(
                "fade: restore={:.0}% gamma=[{:.2}, {:.2}, {:.2}]\n",
                f.restore * 100.0,
                f.gamma[0],
                f.gamma[1],
                f.gamma[2]
            );
        }
        if let Some(v) = self
            .selected
            .and_then(|i| develop::shadow_recovery(&self.docs[i].setting()))
        {
            out += &format!("dark detail: {:.0}%\n", v * 100.0);
        }
        let readout = self.resolution_readout();
        out += &format!(
            "resolution: {:?} zoom={} readout={}{}\n",
            self.resolution,
            self.zoom,
            readout.line.replace('\u{a0}', " "),
            if readout.warn { " (warning)" } else { "" },
        );
        if let Some(n) = &self.resolution_note {
            out += &format!("resolution note: {n}\n");
        }
        out += &self.batch_export_state();
        out += &self.export_sheet_state();
        out += &self.disk_state();
        out += &format!(
            "scan options: size_limit={:?} hint={}\nfilm auto: {} guess={:?}\n",
            self.settings.batch.size_limit_mb,
            readout.hint.as_ref().map_or("", |h| h.0.as_str()),
            self.film_auto,
            self.film_guess.map(|g| (g.film, g.why.as_str(), g.sure)),
        );
        let jobs = self.jobs();
        let focus: Vec<String> = jobs
            .iter()
            .map(|j| match j.request.focus_line_cm {
                Some(y) => format!("{y:.2}"),
                None => "middle".into(),
            })
            .collect();
        out += &format!("autofocus: {} lines={focus:?}\n", self.settings.autofocus);
        out += &format!(
            "focus check: {}\n",
            match &self.focus_check {
                None => "none".to_string(),
                Some(super::focus_check::FocusCheck::Running { crop }) => {
                    format!("running crop={}", crop + 1)
                }
                Some(super::focus_check::FocusCheck::Done { crop, sweep }) => format!(
                    "done crop={} offset={:?} lines={}",
                    crop + 1,
                    sweep.offset,
                    sweep.scores.len()
                ),
                Some(super::focus_check::FocusCheck::Failed(e)) => format!("failed {e}"),
            }
        );
        out += &format!(
            "detail: {}
",
            match &self.detail {
                None => "none".to_string(),
                Some(d) => {
                    let state = match &d.state {
                        super::detail::DetailState::Scanning => "scanning".to_string(),
                        super::detail::DetailState::Failed(e) => format!("failed {e}"),
                        super::detail::DetailState::Scanned { image, shown, .. } => {
                            format!("{}x{} shown={}", image.width, image.height, shown.is_some())
                        }
                    };
                    format!(
                        "{state} dpi={:.0} area=({:.3}, {:.3}, {:.3}, {:.3})",
                        d.dpi, d.area.x, d.area.y, d.area.w, d.area.h
                    )
                }
            }
        );
        let total = batch::estimate_batch(&jobs, self.output_format());
        out += &format!(
            "estimate: {} jobs, 3F {} bytes, {:.0} s{}\n",
            total.jobs,
            total.bytes_3f,
            total.seconds,
            if total.warnings.is_empty() {
                ""
            } else {
                ", over 3F limits"
            }
        );
        for (i, d) in self.docs.iter().enumerate() {
            let kind = match d.kind() {
                Kind::Preview {
                    frame,
                    crops,
                    display,
                } => {
                    let c: Vec<String> = crops
                        .iter()
                        .map(|c| {
                            let mut o = if c.orient == Orient::IDENTITY {
                                String::new()
                            } else {
                                format!(" {}", c.orient.code())
                            };
                            if c.skew != 0.0 {
                                o += &format!(" skew={:+.2}", c.skew);
                            }
                            if let Some(f) = c.look.film {
                                o += &format!(" film={f:?}");
                            }
                            if let Some(e) = c.look.engine {
                                o += &format!(" engine={e:?}");
                            }
                            format!("({:.3},{:.3} {:.3}x{:.3}{o})", c.x, c.y, c.w, c.h)
                        })
                        .collect();
                    let mut view = if *display == Orient::IDENTITY {
                        String::new()
                    } else {
                        format!(" view={}", display.code())
                    };
                    if d.orientation() != *display {
                        view += " lying";
                    }
                    format!("preview {} crops=[{}]{view}", frame.name, c.join(" "))
                }
                Kind::Scan { path } => format!(
                    "scan {}{}{}{}",
                    path.as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    d.doc()
                        .scan_size()
                        .crop(&d.setting())
                        .map_or(String::new(), |(x, y, w, h)| {
                            format!(" crop={x},{y},{w}x{h}")
                        }),
                    if d.cropping() { " cropping" } else { "" },
                    d.stale_view.map_or(String::new(), |s| {
                        format!(" old-picture={}x{}", s.size.0, s.size.1)
                    })
                ),
            };
            let size = d.doc().scan_size();
            let (sw, sh) = if d.is_preview() {
                d.orientation().size((size.width, size.height))
            } else {
                develop::oriented_size(size, &d.render_setting())
            };
            out += &format!(
                "doc {i}: {} [{kind}] {}x{} film={:?} engine={:?} gray={} mix={:?} histogram={} save={:?} dirty={} undo={} redo={} orient={} shown={sw}x{sh} rendered={} badges=[{}]\n",
                d.name,
                d.doc().image.width(),
                d.doc().image.height(),
                develop::film(&d.setting()),
                develop::engine(&d.setting()),
                develop::is_gray(&d.setting()),
                develop::gray_mix(&d.setting()),
                d.histogram
                    .as_ref()
                    .map_or("none", |h| if h.gray { "gray" } else { "rgb" }),
                d.save,
                d.is_dirty(),
                d.history_len().0,
                d.history_len().1,
                d.orientation().code(),
                d.rendered.as_ref().map_or("none".into(), |r| {
                    let s = r.size(0);
                    format!("{}x{}", s.width.0, s.height.0)
                }),
                self.badges(d, cx).describe(),
            );
        }
        out += &format!(
            "clipboard: {}\npaste: groups=[{}] any_frame={}\nclose pending: {}\n",
            self.clipboard
                .as_ref()
                .map_or("empty".to_string(), |(n, _)| n.clone()),
            self.paste_groups
                .iter()
                .map(|g| g.slug())
                .collect::<Vec<_>>()
                .join(","),
            self.paste_any_frame,
            self.close_pending.len(),
        );
        out += &self.dust_state();
        out += &self.ai_dust_state();
        out += &self.auto_rotate_state();
        out += &self.focus_state();
        out += &self.best_dpi_state();
        if let Some(Adjustments::Classic { sharpen: u, .. }) = self
            .selected
            .map(|i| develop::adjustments(&self.docs[i].setting()))
        {
            out += &format!(
                "usm: on={} amount={} radius={} threshold={} color_noise={} color_noise_radius={} dark_limit={}\nsharpening_section: {}\n",
                u.usm,
                u.amount,
                u.radius,
                u.threshold,
                u.color_noise,
                u.color_noise_radius,
                self.selected
                    .and_then(|i| self.docs[i].setting().correction.usm_dark_limit)
                    .unwrap_or(10),
                if self.collapsed.contains("Sharpening") {
                    "collapsed"
                } else {
                    "open"
                },
            );
        }
        if let Some(m) = self
            .selected
            .and_then(|i| develop::modern_sharpening(&self.docs[i].setting()))
        {
            out += &format!(
                "modern_sharpen: amount={} radius={} grain={}\n",
                m.amount, m.radius_um, m.grain_limit
            );
        }
        if let Some(n) = self
            .selected
            .and_then(|i| develop::noise_reduction(&self.docs[i].setting()))
        {
            out += &format!(
                "noise: grain={} size={} detail={} color={} color_size={} shadows={}\n",
                n.grain, n.grain_size, n.detail, n.color, n.color_size, n.shadows
            );
        }
        out += &self.lut_state();
        if let Some(line) = self.crop_entry_state() {
            out += &line;
        }
        out += &self.setup_state();
        if let Some(c) = self.selected.and_then(|i| self.docs[i].clipping.as_ref()) {
            out += &format!(
                "clip overlays: shadows={} highlights={} pixels_gone={}\n",
                c.shadows.is_some(),
                c.highlights.is_some(),
                c.map.forgotten(),
            );
        }
        out += &format!(
            "layout: tab={:?} holder={} drawer={} mode={:?}\nclipping: shadows={} highlights={}\ncrop_sel: {:?}\naspect: {:?} portrait={}\nview_zoom: {:.2} crop_zoom={}\ncompare: {:?}\nsheet: {:?}\nsettings pane: {:?}\npanels: left={} right={} filmstrip={} histogram={}\nlook: {:?} {:?} {:?} theme={:?} surround={:?}\ntemplate: {}\noutput: {}\n",
            self.mode().inspector_tab(self.settings.inspector_tab),
            if self.holder_open { "open" } else { "closed" },
            if self.drawer_open { "open" } else { "closed" },
            self.mode(),
            self.settings.clip_shadows,
            self.settings.clip_highlights,
            self.crop_sel,
            self.aspect,
            self.portrait,
            self.view_zoom,
            self.crop_zoom.is_some(),
            self.compare,
            self.sheet,
            self.settings.settings_pane,
            self.settings.show_left,
            self.settings.show_right,
            self.settings.show_filmstrip,
            self.settings.show_histogram,
            self.settings.brightness,
            self.settings.accent,
            self.settings.text_size,
            self.settings.user_theme,
            self.settings.viewer_surround,
            self.settings.name_template,
            self.output_dir().display(),
        );
        out += &format!("motion: animations={}\n", self.settings.animations);
        if let Some(d) = self.selected.map(|i| &self.docs[i]) {
            out += &format!(
                "view: {}x{} preview={} spinner={} current={}\n",
                d.view().width,
                d.view().height,
                d.quick,
                d.slow && d.sharpens(),
                d.rendered.is_some() && d.rendered_key != 0,
            );
        }
        out += &format!(
            "view_percent: {}\ntiles: {}\nnavigator: {}\npreview hint: {}\n",
            self.zoom_percent()
                .map(|z| format!("{z:.0}"))
                .unwrap_or_else(|| "-".into()),
            match self.tile_counts() {
                None => "none".to_string(),
                Some((r, n)) if r == n => format!("all {n} ready"),
                Some((r, n)) => format!("{r} of {n} ready"),
            },
            self.navigator_part()
                .map(|p| format!("({:.2},{:.2})-({:.2},{:.2})", p.0, p.1, p.2, p.3))
                .unwrap_or_else(|| "hidden".into()),
            self.past_preview_resolution(),
        );
        let (lo, hi, dust) = self.tile_overlay_counts();
        out += &format!(
            "tile overlays: shadows={lo} highlights={hi} dust={dust}\nbefore tiles: {}\n",
            match self.before_tile_counts() {
                None => "none".to_string(),
                Some((r, n)) if r == n => format!("all {n} ready"),
                Some((r, n)) => format!("{r} of {n} ready"),
            },
        );
        if let Some(t) = self.selected.and_then(|i| self.docs[i].nav_thumb.as_ref()) {
            let size = t.size(0);
            out += &format!(
                "navigator picture: {}x{}\n",
                i32::from(size.width),
                i32::from(size.height)
            );
        }
        let hist = self.histogram_data();
        out += &format!(
            "histogram view: source={:?} scope={} counted={}\nbefore: {:?}\n",
            self.hist_source,
            hist.as_ref().map_or("none", |h| h.1.as_str()),
            hist.as_ref().map_or(0, |h| h.0.total()),
            self.selected
                .map_or(self.before_kind, |i| self.before_kind_of(i)),
        );
        let p = crate::theme::palette(cx);
        let hex = |c: Hsla| {
            let c = Rgba::from(c);
            let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
            format!("#{:02x}{:02x}{:02x}", ch(c.r), ch(c.g), ch(c.b))
        };
        out += &format!(
            "style: setting={:?} drawn={:?}\ninspector: panel={:.2} cards={:.2}\ncolors: accent={} on_accent={} accent_text={} crop={}/{}\n",
            self.settings.style,
            p.style,
            crate::theme::effects::inspector_opacity(&p).0,
            crate::theme::effects::inspector_opacity(&p).1,
            hex(p.accent),
            hex(p.accent_fg),
            hex(p.accent_text),
            hex(viewer::crop_ink().0),
            hex(viewer::crop_ink().1),
        );
        for q in &self.queue {
            out += &format!("job {}: {} {:?}", q.id, q.name, q.state);
            out += &self.partial_state(q.id);
            if let Some(w) = &q.focus_warning {
                out += &format!(" focus: {w}");
            }
            out += "\n";
        }
        out += &format!("queue ready: {}\n", self.ready_jobs().len());
        out += &self.crop_pick_state();
        out += &self.notify_state();
        out += &self.open_state();
        out += &self.grid_state();
        out += &self.log_state();
        out += &self.details_state();
        out += &self.value_entry_state(cx);
        out += &self.stats_state();
        out += &self.help_state();
        out += &self.recent_state();
        out += &format!(
            "inspector pinned: {}\n",
            self.inspector_pins.borrow().shown.unwrap_or("none")
        );
        out += &self.tools_state();
        out += &self.find_state(cx);
        out += &self.inspector_width_state();
        out += &self.setups_state();
        out += &self.setup_preview_state();
        out += &self.scan_progress_state(cx);
        out += &self.densitometer_state();
        out += &self.target_state();
        out += &self.negative_state();
        out += &self.tone_state();
        out += &self.color_state();
        out += &self.access_state();
        out += &self.update_state();
        out += &self.driver_state();
        out += &self.fw.debug_line(&self.settings.scanner_models());
        out += &format!(
            "scanners: {:?} model={}\nplugged in: {:?}\n",
            self.settings.scanners,
            self.model().key(),
            self.devices
                .iter()
                .map(|d| d.model.key())
                .collect::<Vec<_>>(),
        );
        out += &format!(
            "{}\nlive_effect: {:?} glow={} quality={:?} shown={:?} full={} rate={:?} interval_ms={}\nsim: simulated={} speed={}\n",
            self.live
                .as_ref()
                .map_or_else(|| "live: none".to_string(), |l| l.summary()),
            self.settings.live_effect,
            self.settings.glow_line,
            self.settings.effects_quality,
            self.shown_effect(cx),
            self.full_effects(cx),
            self.settings.effects_rate,
            self.settings
                .effects_rate
                .interval(self.full_effects(cx), self.native_fps)
                .as_millis(),
            self.simulated,
            prefs::speed_label(self.sim_speed()),
        );
        out += &format!(
            "detected: {:?}\nauto_detect: {}\ncheck_holder: {}\neditor: {}\n",
            self.detected.as_ref().map(|d| &d.text),
            self.settings.auto_detect_holder,
            self.settings.check_holder,
            self.editor.is_some()
        );
        out += &format!(
            "frame detection: margin={:+.1}mm straighten={} after_preview={}\n",
            self.settings.frame_margin_mm,
            self.settings.straighten_frames,
            self.settings.batch.detect_after_preview
        );
        out += &format!(
            "batch fit: each_scan_alone={}\n",
            self.settings.batch.fit_each_scan_alone
        );
        out += &format!(
            "color: rgb={:?} gray={:?} input={:?} approximate={} kept_profiles={}\n",
            self.settings.output_space,
            self.settings.gray_output,
            self.input_profile.name(),
            self.input_profile.is_approximate(),
            self.fw.profiles,
        );
        out += &format!(
            "output profiles: rgb={:?} gray={:?}\n",
            match self.settings.output_space {
                flexdrum_imaging::icc::OutputSpace::Custom(id) =>
                    flexdrum_imaging::icc::custom_profile_name(id),
                _ => None,
            },
            match self.settings.gray_output {
                flexdrum_imaging::icc::GrayOutput::Custom(id) =>
                    flexdrum_imaging::icc::custom_profile_name(id),
                _ => None,
            },
        );
        out += &format!(
            "credit: byline={:?} copyright={:?} keywords={:?}\n",
            self.settings.export.credit.byline,
            self.settings.export.credit.copyright,
            self.settings.export.credit.keywords,
        );
        out += &format!(
            "performance: {:?} working_side={} pool={:?}\n",
            self.settings.performance,
            self.settings.performance.working_side(),
            self.settings.performance.pool(&self.machine),
        );
        out += &format!(
            "view color: managed={} display={:?} origin={} accuracy={:?}\n",
            self.settings.manage_display,
            self.display.name(),
            self.display_origin.label(),
            self.settings.view_accuracy,
        );
        // Whether the selected picture's last render is of the current view color.
        let fresh = self.selected.and_then(|i| self.docs.get(i)).map(|d| {
            d.rendered.is_some()
                && d.rendered_key
                    == crate::render::view_key(&d.render_setting(), &self.view_color(), false)
        });
        out += &format!("view render fresh: {fresh:?}\n");
        out += &format!(
            "output prefs: compress={} max_flexcolor_compat={}\n",
            self.settings.compress_exports, self.settings.max_flexcolor_compat,
        );
        let e = &self.settings.export;
        out += &format!(
            "export: format={:?} bits={} quality={} long_edge={} sharpening={:?} rounding={:?} \
             dng={:?} size_mode={:?} percent={:?} ppi={:?} units={:?}\n",
            e.format,
            e.bits(),
            e.quality(),
            e.long_edge.map_or("full".into(), |v| v.to_string()),
            e.sharpening,
            self.settings.export_rounding,
            e.dng_content,
            self.settings.size_mode,
            e.scale_percent,
            e.ppi,
            self.settings.units,
        );
        let dev = &self.settings.dev;
        out += &format!(
            "developer: overlay={:?} tile_bounds={} flash={} slow_frames={} log={:?} transport={} imaging={} batch={} ui={} scsi={} redact={} record={}\n",
            dev.perf_overlay,
            dev.tile_bounds,
            dev.flash_repaints,
            dev.warn_slow_frames,
            dev.log.level,
            dev.log.transport,
            dev.log.imaging,
            dev.log.batch,
            dev.log.ui,
            dev.log.scsi_trace,
            dev.redact_paths,
            dev.record_scanner,
        );
        out += &self.network_state();
        out += &format!(
            "scanner prefs: calibrate_every_scan={} idle_minutes={} include_serial={}\ninfo_section: {}\n",
            self.settings.calibrate_every_scan,
            self.settings.idle_minutes,
            self.settings.include_serial,
            if self.collapsed.contains("Info") {
                "collapsed"
            } else {
                "open"
            },
        );
        if let Some(rows) = self
            .selected
            .map(|i| self.docs[i].doc())
            .map(|d| info::info_rows(d, self.settings.units))
        {
            out += &match rows {
                Some(rows) => rows
                    .iter()
                    .map(|(k, v)| format!("info {k}: {v}\n"))
                    .collect::<String>(),
                None => "info: none\n".into(),
            };
        }
        out += &self.roll_state();
        out += &self.dx_state();
        out += &self.names_state();
        out += &self.shortcuts_state(cx);
        out += &self.shortcuts_sheet_state(cx);
        for h in &self.profiles.read(cx).store.holders {
            let aps: Vec<String> = h
                .apertures
                .iter()
                .map(|a| {
                    format!(
                        "{}@{:.2}+{:.2}x{:.2}",
                        a.name, a.y_offset, a.height, a.width
                    )
                })
                .collect();
            out += &format!(
                "holder {}: {} group={} code={:?} apertures=[{}]\n",
                h.id,
                h.name,
                h.group(),
                h.code.map(|c| format!("{c:04X}")),
                aps.join(", ")
            );
        }
        out += &self.library_state();
        out += &self.roundtrip_state();
        out
    }
}
