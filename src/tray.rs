//! Programmatic tray icon and tray menu wiring.

use std::sync::{Arc, Mutex};

use rune::{AppHandle, Tray, TrayError, TrayEvent, TrayIcon, TrayItem, TraySpec};

use crate::config::Config;
use crate::ui::{self, App};

const TRAY_TOOLTIP: &str = "Backlight — brightness, contrast & volume";

/// A white template sun glyph, rasterized at the sizes Windows asks for.
pub fn tray_icon() -> TrayIcon {
    TrayIcon::rgba(32, 32, sun_rgba(32))
        .with_rgba(24, 24, sun_rgba(24))
        .with_rgba(20, 20, sun_rgba(20))
        .with_rgba(16, 16, sun_rgba(16))
        .template(true)
}

fn sun_rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let c = n * 0.5;
    let r = c - 0.25;
    let ring_outer = r * 0.47;
    let ring_inner = r * 0.31;
    let dot = r * 0.155;
    let ray_in = r * 0.60;
    let ray_out = r * 0.93;
    let ray_half = r * 0.092;
    let subs = 4u32;
    let mut pixels = vec![0u8; (size * size * 4) as usize];

    let dirs: [(f32, f32); 8] = [
        (1.0, 0.0),
        (0.70710677, 0.70710677),
        (0.0, 1.0),
        (-0.70710677, 0.70710677),
        (-1.0, 0.0),
        (-0.70710677, -0.70710677),
        (0.0, -1.0),
        (0.70710677, -0.70710677),
    ];

    for y in 0..size {
        for x in 0..size {
            let mut covered = 0u32;
            for sy in 0..subs {
                for sx in 0..subs {
                    let px = x as f32 + (sx as f32 + 0.5) / subs as f32 - c;
                    let py = y as f32 + (sy as f32 + 0.5) / subs as f32 - c;
                    let dist = (px * px + py * py).sqrt();
                    let mut inside = (dist <= ring_outer && dist >= ring_inner) || dist <= dot;
                    if !inside {
                        for (dx, dy) in dirs {
                            let along = px * dx + py * dy;
                            let across = (px * dy - py * dx).abs();
                            if along >= ray_in && along <= ray_out && across <= ray_half {
                                inside = true;
                                break;
                            }
                        }
                    }
                    if inside {
                        covered += 1;
                    }
                }
            }
            let alpha = ((covered as f32 / (subs * subs) as f32) * 255.0).round() as u8;
            let idx = ((y * size + x) * 4) as usize;
            pixels[idx..idx + 4].copy_from_slice(&[255, 255, 255, alpha]);
        }
    }
    pixels
}

fn preset_items(prefix: &str) -> Vec<TrayItem> {
    [25u32, 50, 75, 100]
        .into_iter()
        .map(|pct| TrayItem::action(format!("{prefix}-{pct}"), format!("{pct}%")))
        .collect()
}

pub fn menu(cfg: &Config, login_enabled: bool, connected: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("open", "Open Backlight"),
        TrayItem::Separator,
        TrayItem::submenu("Brightness", preset_items("bright")).enabled(connected),
        TrayItem::submenu("Volume", preset_items("vol")).enabled(connected),
        TrayItem::Separator,
        TrayItem::check("osd", "Show on-screen display", cfg.osd),
        TrayItem::check("login", "Launch at login", login_enabled),
        TrayItem::action("refresh", "Refresh monitor"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit"),
    ]
}

pub fn install(
    app: AppHandle<App>,
    slot: Arc<Mutex<Option<Tray>>>,
    cfg: Config,
    login_enabled: bool,
) -> Result<(), TrayError> {
    let spec = TraySpec::new(crate::APP_ID, "Backlight", tray_icon())
        .tooltip(TRAY_TOOLTIP)
        .menu(menu(&cfg, login_enabled, false));
    let callback_app = app.clone();
    let tray = Tray::new(spec, move |event| handle_event(&callback_app, event))?;
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(tray);
    Ok(())
}

fn handle_event(app: &AppHandle<App>, event: TrayEvent) {
    match event {
        TrayEvent::Activate { token } => {
            if let Some(token) = token {
                app.activate(token);
            } else {
                app.open();
            }
        }
        TrayEvent::Menu(id) => {
            let id = id.as_str();
            match id {
                "open" => app.open(),
                "osd" => app.update(|s, _| ui::toggle_osd(s)),
                "login" => app.update(|s, _| ui::toggle_login(s)),
                "refresh" => app.update(|s, _| s.request_refresh()),
                "quit" => app.quit(),
                other => {
                    if let Some(rest) = other.strip_prefix("bright-") {
                        if let Ok(pct) = rest.parse::<u32>() {
                            app.update(move |s, _| ui::hotkey_percent(s, 0, pct));
                        }
                    } else if let Some(rest) = other.strip_prefix("vol-") {
                        if let Ok(pct) = rest.parse::<u32>() {
                            app.update(move |s, _| ui::hotkey_percent(s, 2, pct));
                        }
                    }
                }
            }
        }
        _ => {}
    }
}
