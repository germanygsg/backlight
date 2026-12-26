//! Application state, event handlers and the control-panel view.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use rune::tok::{self, radius, space, type_};
use rune::{
    AppHandle, Color, Cursor, Cx, Drag, El, GridTrack, Phase, TextStyle, Tray, Tx, col, el, oklch, oklcha, row, text,
};

use crate::config::Config;
use crate::osd::OsdController;
use crate::worker::{FEATURE_COUNT, Feature, MonitorInfo, WorkerCmd, WorkerEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Sun,
    Contrast,
    Volume,
    Dot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Ready,
    Offline,
}

#[derive(Debug, Clone, Copy)]
pub struct Control {
    pub value: u32,
    pub max: u32,
    pub available: bool,
}

impl Control {
    pub const fn new(value: u32, max: u32, available: bool) -> Self {
        Self { value, max, available }
    }

    pub fn frac(self) -> f32 {
        let max = self.max.max(1) as f32;
        (self.value as f32 / max).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub struct LoginState {
    pub enabled: bool,
    pub supported: bool,
    pub busy: bool,
    pub error: Option<String>,
}

impl Default for LoginState {
    fn default() -> Self {
        Self { enabled: false, supported: true, busy: false, error: None }
    }
}

pub struct App {
    pub controls: [Control; FEATURE_COUNT],
    pub info: MonitorInfo,
    pub link: Link,
    pub error: Option<String>,
    pub refreshing: bool,
    pub write_error: Option<String>,
    pub config_error: Option<String>,
    pub cfg: Config,
    pub login: LoginState,
    pub headless: bool,
    pub worker: Option<Sender<WorkerCmd>>,
    pub app_handle: Option<AppHandle<App>>,
    pub tray: Option<Arc<Mutex<Option<Tray>>>>,
    pub osd: Option<OsdController>,
}

fn demo_controls() -> [Control; FEATURE_COUNT] {
    [
        Control::new(72, 100, true),
        Control::new(50, 100, true),
        Control::new(40, 100, true),
        Control::new(50, 100, true),
        Control::new(50, 100, true),
        Control::new(50, 100, true),
    ]
}

fn disabled_controls() -> [Control; FEATURE_COUNT] {
    [Control::new(0, 100, false); FEATURE_COUNT]
}

impl App {
    pub fn new(cfg: Config, headless: bool) -> Self {
        let (controls, info, link) = if headless {
            (
                demo_controls(),
                MonitorInfo {
                    name: "HKC 24E4".into(),
                    hwid: "HKC2496".into(),
                    device: r"\\.\DISPLAY1".into(),
                    width: 1920,
                    height: 1080,
                },
                Link::Ready,
            )
        } else {
            (disabled_controls(), MonitorInfo::default(), Link::Connecting)
        };
        Self {
            controls,
            info,
            link,
            error: None,
            refreshing: false,
            write_error: None,
            config_error: None,
            cfg,
            login: LoginState::default(),
            headless,
            worker: None,
            app_handle: None,
            tray: None,
            osd: None,
        }
    }

    /// Headless scene: a display that does not answer DDC/CI.
    pub fn scene_disconnected(&mut self) {
        self.link = Link::Offline;
        self.error = Some("The monitor did not answer any DDC/CI query.".into());
        self.controls = disabled_controls();
    }

    /// Headless scene: monitor at its minimum and maximum so slider ends can be checked.
    pub fn scene_extremes(&mut self) {
        self.controls = [
            Control::new(100, 100, true),
            Control::new(0, 100, true),
            Control::new(100, 100, true),
            Control::new(100, 100, true),
            Control::new(0, 100, true),
            Control::new(50, 100, true),
        ];
    }

    pub fn on_worker_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::Snapshot { info, values } => {
                self.info = info;
                self.link = Link::Ready;
                self.error = None;
                self.refreshing = false;
                self.write_error = None;
                for (i, slot) in values.into_iter().enumerate() {
                    match slot {
                        Some(reading) => {
                            let max = reading.max.max(1);
                            self.controls[i] = Control::new(reading.current.min(max), max, true);
                        }
                        None => self.controls[i].available = false,
                    }
                }
                self.refresh_tray();
            }
            WorkerEvent::Disconnected { message } => {
                self.link = Link::Offline;
                self.error = Some(message);
                self.refreshing = false;
                self.write_error = None;
                for control in &mut self.controls {
                    control.available = false;
                }
                self.refresh_tray();
            }
            WorkerEvent::WriteSucceeded { index, .. } => {
                if let Some(control) = self.controls.get_mut(index) {
                    control.available = true;
                }
                self.write_error = None;
            }
            WorkerEvent::WriteFailed { message, .. } => {
                self.write_error = Some(message);
            }
        }
    }

    pub fn request_refresh(&mut self) {
        if self.refreshing {
            return;
        }
        if let Some(worker) = &self.worker {
            self.refreshing = true;
            if worker.send(WorkerCmd::Refresh).is_err() {
                self.refreshing = false;
            }
        }
    }

    /// Applies an absolute value to a feature immediately in the UI and forwards it to the DDC
    /// worker (which coalesces rapid writes).
    pub fn apply_feature(&mut self, index: usize, value: u32) -> Option<(u32, u32)> {
        let control = self.controls.get_mut(index)?;
        if !control.available {
            return None;
        }
        let max = control.max.max(1);
        let value = value.min(max);
        control.value = value;
        let max = control.max;
        if let Some(worker) = &self.worker {
            let _ = worker.send(WorkerCmd::Set { index, value });
        }
        Some((value, max))
    }

    pub fn show_osd(&self, index: usize) {
        if !self.cfg.osd {
            return;
        }
        let Some(control) = self.controls.get(index) else {
            return;
        };
        if !control.available {
            return;
        }
        let Some(osd) = &self.osd else {
            return;
        };
        osd.show(
            Feature::ALL[index].label(),
            control.value,
            control.max,
            feature_accent(index, true),
            feature_glyph(index),
        );
    }

    pub fn refresh_tray(&self) {
        let Some(slot) = &self.tray else {
            return;
        };
        let Ok(guard) = slot.lock() else {
            return;
        };
        if let Some(tray) = guard.as_ref() {
            tray.set_menu(crate::tray::menu(&self.cfg, self.login.enabled, self.link == Link::Ready));
        }
    }
}

fn save_config(app: &mut App) {
    if app.headless {
        return;
    }
    match app.cfg.save() {
        Ok(()) => app.config_error = None,
        Err(err) => app.config_error = Some(err),
    }
}

/// Launch-at-login registration options: always start minimized in the tray at sign-in.
pub fn login_options() -> rune::LoginItemOptions {
    rune::LoginItemOptions::new()
        .app_id(crate::APP_ID)
        .display_name("Backlight")
        .arg("--minimized")
}

pub fn login_status_now() -> rune::LoginItemStatus {
    rune::login_item::status_with(&login_options())
}

pub fn toggle_login(app: &mut App) {
    if app.login.busy || !app.login.supported {
        return;
    }
    let next = !app.login.enabled;
    let Some(handle) = app.app_handle.clone() else {
        // Headless snapshots have no handle; just flip the switch locally.
        app.login.enabled = next;
        app.refresh_tray();
        return;
    };
    app.login.busy = true;
    app.login.error = None;
    let options = login_options();
    let spawned = rune::task::spawn("backlight-login", move || {
        let outcome = rune::login_item::set_enabled_with(next, &options)
            .map(|status| status.is_enabled())
            .map_err(|err| err.to_string());
        let after_failure = if outcome.is_ok() {
            None
        } else {
            Some(rune::login_item::status_with(&options).is_enabled())
        };
        handle.update(move |app, _| {
            app.login.busy = false;
            match outcome {
                Ok(enabled) => {
                    app.login.enabled = enabled;
                    app.login.error = None;
                }
                Err(err) => {
                    app.login.error = Some(err);
                    if let Some(actual) = after_failure {
                        app.login.enabled = actual;
                    }
                }
            }
            app.refresh_tray();
        });
    });
    if spawned.is_err() {
        app.login.busy = false;
        app.login.error = Some("Could not start the login-item task.".into());
    }
}

fn toggle_start_in_tray(app: &mut App) {
    app.cfg.start_minimized = !app.cfg.start_minimized;
    save_config(app);
    app.refresh_tray();
}

pub fn toggle_osd(app: &mut App) {
    app.cfg.osd = !app.cfg.osd;
    if !app.cfg.osd {
        if let Some(osd) = &app.osd {
            osd.hide();
        }
    }
    save_config(app);
    app.refresh_tray();
}

pub fn hotkey_step(app: &mut App, index: usize, delta: i32) {
    let Some(control) = app.controls.get(index) else {
        return;
    };
    if !control.available {
        return;
    }
    let next = (control.value as i64 + delta as i64).clamp(0, control.max as i64) as u32;
    app.apply_feature(index, next);
    app.show_osd(index);
}

pub fn hotkey_percent(app: &mut App, index: usize, percent: u32) {
    let Some(control) = app.controls.get(index) else {
        return;
    };
    if !control.available {
        return;
    }
    let max = control.max.max(1);
    let value = ((max as f32) * (percent.min(100) as f32) / 100.0).round() as u32;
    app.apply_feature(index, value.min(max));
    app.show_osd(index);
}

pub fn feature_accent(index: usize, dark: bool) -> Color {
    match index {
        0 => {
            if dark {
                oklch(0.80, 0.15, 76.0)
            } else {
                oklch(0.62, 0.16, 60.0)
            }
        }
        1 => {
            if dark {
                oklch(0.72, 0.14, 275.0)
            } else {
                oklch(0.56, 0.17, 272.0)
            }
        }
        2 => {
            if dark {
                oklch(0.76, 0.13, 170.0)
            } else {
                oklch(0.57, 0.13, 172.0)
            }
        }
        3 => {
            if dark {
                oklch(0.68, 0.19, 25.0)
            } else {
                oklch(0.58, 0.20, 27.0)
            }
        }
        4 => {
            if dark {
                oklch(0.73, 0.17, 148.0)
            } else {
                oklch(0.56, 0.15, 148.0)
            }
        }
        _ => {
            if dark {
                oklch(0.69, 0.15, 255.0)
            } else {
                oklch(0.55, 0.18, 258.0)
            }
        }
    }
}

pub fn feature_glyph(index: usize) -> Glyph {
    match index {
        0 => Glyph::Sun,
        1 => Glyph::Contrast,
        2 => Glyph::Volume,
        _ => Glyph::Dot,
    }
}

fn success_color(dark: bool) -> Color {
    if dark { oklch(0.76, 0.15, 152.0) } else { oklch(0.55, 0.14, 152.0) }
}

fn danger_color(dark: bool) -> Color {
    if dark { oklch(0.72, 0.17, 25.0) } else { oklch(0.56, 0.19, 27.0) }
}

/// Draws one of the app's small geometric glyphs inside a `size` x `size` box.
pub fn glyph_el(kind: Glyph, size: f32, color: Color) -> El {
    match kind {
        Glyph::Sun => {
            let u = size / 20.0;
            let ray = |left: f32, top: f32, w: f32, h: f32| {
                el().absolute(left * u, top * u).size(w * u, h * u).radius(w.min(h) * u * 0.5).fill(color)
            };
            el()
                .key("glyph-sun")
                .size(size, size)
                .child(ray(8.9, 0.2, 2.2, 3.4))
                .child(ray(8.9, 16.4, 2.2, 3.4))
                .child(ray(0.2, 8.9, 3.4, 2.2))
                .child(ray(16.4, 8.9, 3.4, 2.2))
                .child(el().absolute(3.3 * u, 3.3 * u).size(13.4 * u, 13.4 * u).radius(6.7 * u).border(1.8 * u, color))
                .child(el().absolute(6.6 * u, 6.6 * u).size(6.8 * u, 6.8 * u).radius(3.4 * u).fill(color))
        }
        Glyph::Contrast => {
            let u = size / 18.0;
            el()
                .key("glyph-contrast")
                .size(size, size)
                .child(el().absolute(1.0 * u, 1.0 * u).size(16.0 * u, 16.0 * u).radius(8.0 * u).border(1.9 * u, color))
                .child(el().absolute(6.6 * u, 6.6 * u).size(4.8 * u, 4.8 * u).radius(2.4 * u).fill(color))
        }
        Glyph::Volume => {
            let u = size / 18.0;
            let widths = 2.8;
            let gap = 2.0;
            let left = 0.4;
            let base = 17.0;
            let heights = [6.0, 10.0, 14.0, 17.0];
            let mut bars = el().key("glyph-volume").size(size, size);
            for (i, h) in heights.into_iter().enumerate() {
                let x = left + i as f32 * (widths + gap);
                bars = bars.child(
                    el()
                        .absolute(x * u, (base - h) * u)
                        .size(widths * u, h * u)
                        .radius(widths * u * 0.5)
                        .fill(color),
                );
            }
            bars
        }
        Glyph::Dot => el().key("glyph-dot").size(size, size).center().child(el().size(size * 0.5, size * 0.5).radius(size * 0.25).fill(color)),
    }
}

fn icon_tile(accent: Color, glyph: Glyph) -> El {
    row().key("icon-tile").size(26.0, 26.0).center().radius(8.0).fill(accent.alpha(0.15)).child(glyph_el(glyph, 16.0, accent).a11y_hidden())
}

fn value_label(control: Control) -> String {
    if control.available { format!("{}%", control.value) } else { "—".into() }
}

fn hero_card(t: tok::Theme, dark: bool) -> El {
    let accent = feature_accent(0, dark);
    let border = if dark { accent.alpha(0.26) } else { accent.alpha(0.24) };
    col()
        .key("brightness-card")
        .w_full()
        .px(14.0)
        .py(space::S3)
        .gap(10.0)
        .radius(radius::LG)
        .fill(t.card)
        .border(1.0, border)
        .shadow(1.0, 2.0, t.shadow)
        .shadow(10.0, 28.0, t.shadow_soft)
}

fn card(key: &'static str, t: tok::Theme) -> El {
    col()
        .key(key)
        .px(14.0)
        .py(space::S3)
        .gap(8.0)
        .radius(radius::LG)
        .fill(t.card)
        .border(1.0, t.card_border)
        .shadow(1.0, 2.0, t.shadow)
        .shadow(8.0, 24.0, t.shadow_soft)
}

fn header(app: &App, t: tok::Theme, dark: bool) -> El {
    let accent = feature_accent(0, dark);
    let (status, status_color) = match app.link {
        Link::Connecting => ("Connecting…", t.text_secondary),
        Link::Ready => ("Connected", success_color(dark)),
        Link::Offline => ("Offline", danger_color(dark)),
    };
    let subtitle = match app.link {
        Link::Offline => "Monitor unavailable".to_string(),
        _ => {
            if app.info.name.is_empty() {
                "DDC/CI monitor".to_string()
            } else if app.info.width > 0 && app.info.height > 0 {
                format!("{} · {} × {}", app.info.name, app.info.width, app.info.height)
            } else {
                app.info.name.clone()
            }
        }
    };

    row()
        .key("header")
        .w_full()
        .center_y()
        .gap(space::S3)
        .child(
            el()
                .key("logo")
                .size(38.0, 38.0)
                .center()
                .radius(11.0)
                .fill(accent.alpha(0.16))
                .border(1.0, accent.alpha(0.22))
                .child(glyph_el(Glyph::Sun, 20.0, accent).a11y_hidden()),
        )
        .child(
            col()
                .key("title-col")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text("Backlight").key("title").font(TextStyle::new(18.0, 650.0)).color(t.text))
                .child(text(subtitle).key("subtitle").font(type_::LABEL).color(if app.link == Link::Offline { danger_color(dark) } else { t.text_secondary })),
        )
        .child(
            row()
                .key("status-pill")
                .h(24.0)
                .px(9.0)
                .gap(6.0)
                .center_y()
                .radius(12.0)
                .fill(status_color.alpha(0.12))
                .border(1.0, status_color.alpha(0.20))
                .role("status")
                .label(format!("Monitor status: {status}"))
                .child(el().key("status-dot").size(6.0, 6.0).radius(3.0).fill(status_color).a11y_hidden())
                .child(text(status).key("status-text").font(type_::LABEL).color(status_color).a11y_hidden()),
        )
}

fn slider(app: &App, index: usize, t: tok::Theme, dark: bool) -> El {
    let control = app.controls[index];
    let accent = feature_accent(index, dark);
    let max = control.max.max(1);
    let frac = control.frac();
    let active = app.link == Link::Ready && control.available;

    let (knob_d, bar_h, hit_h) = (18.0f32, 6.0f32, 24.0f32);
    let track_y = (hit_h - bar_h) * 0.5;
    let lead = frac * 2.0;
    let trail = (1.0 - frac).max(0.0) * 2.0;
    let track_color = if dark { oklcha(1.0, 0.0, 0.0, 0.09) } else { oklcha(0.2, 0.01, 265.0, 0.12) };
    let fill_color = if active { accent } else { t.control_off };
    let knob_fill = if active { t.knob } else { t.knob.alpha(0.65) };
    let knob_border = if dark { oklcha(0.0, 0.0, 0.0, 0.35) } else { oklcha(0.2, 0.02, 265.0, 0.18) };

    let visual = el()
        .key("slider-surface")
        .w_full()
        .h(hit_h)
        .grid_columns(&[
            GridTrack::new(0.0, lead),
            GridTrack::fixed(knob_d),
            GridTrack::new(0.0, trail),
        ])
        .child(
            el()
                .key("track")
                .grid_place(0, 3, 0, 1)
                .h(bar_h)
                .mt(track_y)
                .radius(bar_h * 0.5)
                .fill(track_color)
                .a11y_hidden(),
        )
        .child(
            el()
                .key("fill")
                .grid_place(0, 2, 0, 1)
                .h(bar_h)
                .mt(track_y)
                .mr(knob_d * 0.5)
                .radius(bar_h * 0.5)
                .fill(fill_color)
                .a11y_hidden(),
        )
        .child(
            el()
                .key("knob")
                .grid_place(1, 1, 0, 1)
                .size(knob_d, knob_d)
                .radius(knob_d * 0.5)
                .fill(knob_fill)
                .border(1.0, knob_border)
                .shadow(1.0, 3.0, t.knob_shadow)
                .shadow(0.0, 1.0, oklcha(0.0, 0.0, 0.0, 0.25))
                .a11y_hidden(),
        );

    let mut root = el()
        .key(format!("slider-{index}"))
        .w_full()
        .h(hit_h)
        .role("slider")
        .label(Feature::ALL[index].label())
        .range_value(control.value as f64, 0.0, max as f64)
        .range_step(1.0)
        .focusable(active)
        .disabled(!active)
        .focus_ring(2.0, 2.0, accent.alpha(0.85))
        .child(visual);

    if active {
        root = root
            .cursor(Cursor::Pointer)
            .on_drag(move |app: &mut App, d: &mut Drag, _tx: &mut Tx| {
                if matches!(d.phase, Phase::Down | Phase::Move) {
                    let Some(control) = app.controls.get(index) else {
                        return;
                    };
                    let max = control.max.max(1) as f32;
                    let width = d.w.max(1.0);
                    let value = ((d.x / width).clamp(0.0, 1.0) * max).round() as u32;
                    app.apply_feature(index, value);
                }
            })
            .on_step(move |app: &mut App, steps: i32, _tx: &mut Tx| {
                let Some(control) = app.controls.get(index) else {
                    return;
                };
                let next = (control.value as i64 + steps as i64).clamp(0, control.max as i64) as u32;
                app.apply_feature(index, next);
            })
            .on_step_limit(move |app: &mut App, max_end: bool, _tx: &mut Tx| {
                let Some(control) = app.controls.get(index) else {
                    return;
                };
                app.apply_feature(index, if max_end { control.max } else { 0 });
            })
            .on_set_value(move |app: &mut App, value: f64, _tx: &mut Tx| {
                if value.is_finite() {
                    let value = value.round().clamp(0.0, 1_000_000.0) as u32;
                    app.apply_feature(index, value);
                }
            });
    }
    root
}

fn brightness_card(app: &App, t: tok::Theme, dark: bool) -> El {
    let accent = feature_accent(0, dark);
    let control = app.controls[0];
    let value = value_label(control);
    let value_color = if control.available { accent } else { t.text_secondary };
    hero_card(t, dark)
        .child(
            row()
                .key("brightness-head")
                .w_full()
                .center_y()
                .gap(9.0)
                .child(icon_tile(accent, Glyph::Sun))
                .child(
                    text("Brightness")
                        .key("brightness-label")
                        .font(TextStyle::new(14.0, 600.0))
                        .color(t.text),
                )
                .child(el().grow(1.0))
                .child(
                    text(value)
                        .key("brightness-value")
                        .font(TextStyle::new(21.0, 650.0))
                        .color(value_color)
                        .a11y_hidden(),
                ),
        )
        .child(slider(app, 0, t, dark))
}

fn small_card(app: &App, index: usize, t: tok::Theme, dark: bool) -> El {
    let accent = feature_accent(index, dark);
    let control = app.controls[index];
    let label = Feature::ALL[index].label();
    let value_color = if control.available { t.text } else { t.text_secondary };
    let card_key = match index {
        1 => "contrast-card",
        _ => "volume-card",
    };
    card(card_key, t)
        .grow(1.0)
        .min_w(0.0)
        .child(
            row()
                .key("small-head")
                .w_full()
                .center_y()
                .gap(7.0)
                .child(el().size(18.0, 18.0).center().child(glyph_el(feature_glyph(index), 16.0, if control.available { accent } else { t.text_secondary }).a11y_hidden()))
                .child(text(label).key("label").font(TextStyle::new(13.0, 600.0)).color(t.text))
                .child(el().grow(1.0))
                .child(
                    text(value_label(control))
                        .key("value")
                        .font(TextStyle::new(15.0, 650.0))
                        .color(value_color)
                        .a11y_hidden(),
                ),
        )
        .child(slider(app, index, t, dark))
}

fn gain_row(app: &App, index: usize, t: tok::Theme, dark: bool) -> El {
    let accent = feature_accent(index, dark);
    let control = app.controls[index];
    let label = Feature::ALL[index].label();
    col()
        .key(format!("gain-{index}"))
        .w_full()
        .gap(3.0)
        .child(
            row()
                .key("gain-head")
                .w_full()
                .center_y()
                .gap(7.0)
                .child(el().size(8.0, 8.0).radius(4.0).fill(if control.available { accent } else { t.control_off }).a11y_hidden())
                .child(text(label).key("label").font(type_::LABEL).color(t.text))
                .child(el().grow(1.0))
                .child(
                    text(value_label(control))
                        .key("value")
                        .font(type_::LABEL)
                        .color(if control.available { t.text_secondary } else { t.text_secondary.alpha(0.7) })
                        .a11y_hidden(),
                ),
        )
        .child(slider(app, index, t, dark))
}

fn color_card(app: &App, t: tok::Theme, dark: bool) -> El {
    card("color-card", t)
        .w_full()
        .gap(6.0)
        .child(
            row()
                .key("color-head")
                .w_full()
                .center_y()
                .child(
                    text("Color balance")
                        .key("label")
                        .font(TextStyle::new(13.0, 600.0))
                        .color(t.text),
                )
                .child(el().grow(1.0))
                .child(text("RGB gain").key("hint").font(type_::SECTION).color(t.text_secondary)),
        )
        .child(gain_row(app, 3, t, dark))
        .child(gain_row(app, 4, t, dark))
        .child(gain_row(app, 5, t, dark))
}

fn toggle_switch(on: bool, disabled: bool, dark: bool, t: tok::Theme) -> El {
    let accent = feature_accent(0, dark);
    let (w, h, k) = (36.0f32, 20.0f32, 16.0f32);
    let inset = (h - k) * 0.5;
    let fill = if disabled {
        if on { accent.alpha(0.45) } else { t.control_off.alpha(0.7) }
    } else if on {
        accent
    } else {
        t.control_off
    };
    let knob = if disabled { t.knob.alpha(0.75) } else { t.knob };
    el()
        .key("switch")
        .size(w, h)
        .radius(h * 0.5)
        .fill(fill)
        .motion(tok::motion::SNAPPY)
        .child(
            el()
                .key("knob")
                .size(k, k)
                .absolute(if on { w - k - inset } else { inset }, inset)
                .radius(k * 0.5)
                .fill(knob)
                .shadow(1.0, 3.0, t.knob_shadow)
                .shadow(0.0, 0.5, t.edge),
        )
}

fn toggle_row(
    key: &'static str,
    label: &'static str,
    on: bool,
    disabled: bool,
    dark: bool,
    t: tok::Theme,
    action: fn(&mut App),
) -> El {
    let row = row()
        .key(key)
        .w_full()
        .h(34.0)
        .px(10.0)
        .center_y()
        .justify_between()
        .radius(radius::MD)
        .role("switch")
        .label(label)
        .checked(on)
        .disabled(disabled)
        .focusable(!disabled)
        .hover(if disabled { Color::TRANSPARENT } else { t.hover })
        .press(if disabled { Color::TRANSPARENT } else { t.press })
        .child(
            text(label)
                .key("label")
                .font(type_::BODY)
                .color(if disabled { t.text_secondary } else { t.text })
                .a11y_hidden(),
        )
        .child(toggle_switch(on, disabled, dark, t).a11y_hidden());
    if disabled { row } else { row.cursor(Cursor::Pointer).on_press(action) }
}

fn settings_card(app: &App, t: tok::Theme, dark: bool) -> El {
    let sep = || el().h(1.0).ml(space::S3).mr(space::S3).fill(t.separator).a11y_hidden();
    let login_disabled = app.login.busy || !app.login.supported;
    col()
        .key("settings-card")
        .w_full()
        .padding(6.0)
        .radius(radius::LG)
        .fill(t.card)
        .border(1.0, t.card_border)
        .shadow(1.0, 2.0, t.shadow)
        .shadow(8.0, 24.0, t.shadow_soft)
        .child(toggle_row("opt-login", "Launch at login", app.login.enabled, login_disabled, dark, t, toggle_login))
        .child(sep())
        .child(toggle_row("opt-start-tray", "Start in tray", app.cfg.start_minimized, false, dark, t, toggle_start_in_tray))
        .child(sep())
        .child(toggle_row("opt-osd", "On-screen display", app.cfg.osd, false, dark, t, toggle_osd))
}

fn footer(app: &App, t: tok::Theme, dark: bool) -> El {
    let danger = danger_color(dark);
    let (message, color) = if let Some(err) = &app.login.error {
        (format!("Login item: {err}"), danger)
    } else if let Some(err) = &app.write_error {
        (format!("DDC write failed: {err}"), danger)
    } else if let Some(err) = &app.config_error {
        (format!("Settings not saved: {err}"), danger)
    } else if app.link == Link::Offline {
        ("No DDC/CI response — press Refresh to retry".to_string(), danger)
    } else if app.link == Link::Connecting {
        ("Reading monitor settings…".to_string(), t.text_secondary)
    } else {
        ("Ctrl+Alt+↑↓ brightness · ←→ volume".to_string(), t.text_secondary)
    };

    let refresh_label = if app.refreshing { "Refreshing…" } else { "Refresh" };
    let refresh = row()
        .key("refresh")
        .role("button")
        .label("Refresh monitor readings")
        .h(26.0)
        .px(10.0)
        .center()
        .radius(7.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .hover(t.hover)
        .press(t.press)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .on_press(|app: &mut App| app.request_refresh())
        .child(text(refresh_label).key("label").font(type_::LABEL).color(t.text));

    row()
        .key("footer")
        .w_full()
        .center_y()
        .gap(space::S2)
        .px(2.0)
        .child(
            text(message)
                .key("footer-text")
                .grow(1.0)
                .min_w(0.0)
                .font(type_::LABEL)
                .color(color),
        )
        .child(refresh)
}

pub fn view(app: &App, cx: &mut Cx<App>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);

    col()
        .key("window")
        .w_full()
        .h_full()
        .fill(t.bg)
        .px(20.0)
        .py(16.0)
        .gap(space::S3)
        .child(header(app, t, dark))
        .child(brightness_card(app, t, dark))
        .child(
            row()
                .key("mid-row")
                .w_full()
                .gap(space::S3)
                .child(small_card(app, 1, t, dark))
                .child(small_card(app, 2, t, dark)),
        )
        .child(color_card(app, t, dark))
        .child(settings_card(app, t, dark))
        .child(footer(app, t, dark))
}
