//! Backlight — native DDC/CI monitor control panel (Windows, Rune).
//!
//! Starts with a window, or minimized in the tray when `--minimized` is
//! passed (the launch-at-login argument) or `start_minimized` is set in the
//! config. Closing the window keeps the app running in the tray.

// GUI subsystem: no console window follows the tray app around, and closing
// a terminal the app was launched from cannot kill it (see
// `detach_console_unless_tooling`).
#![windows_subsystem = "windows"]

mod config;
mod ddc;
mod osd;
mod tray;
mod ui;
mod worker;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rune::{App as RuneApp, AppHandle, AppSpec, PowerEvent, Tray, Tx};

use config::Config;
use ui::App as UiApp;

pub const APP_ID: &str = "dev.backlight.app";

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn FreeConsole() -> i32;
}

/// Detach any console startup may have attached (std attaches GUI apps
/// launched from a terminal so their prints work) — a tray app must not die
/// when the terminal it was launched from is closed. Headless tooling runs
/// (`--snap`, `--tree`, …) keep the console so their output stays visible.
/// Harmless when there is no console involved (Explorer / login launches).
fn detach_console_unless_tooling() {
    let tooling = std::env::args().any(|a| {
        matches!(
            a.as_str(),
            "--snap"
                | "--tree"
                | "--script"
                | "--scene"
                | "--list-scenes"
                | "--list-windows"
                | "--trace"
                | "--strip"
                | "--video"
                | "--html"
                | "--desktop"
                | "--help"
        )
    });
    if !tooling {
        unsafe {
            FreeConsole();
        }
    }
}

fn init_state() -> UiApp {
    // Placeholder spec init; `App::init` below supplies the real state.
    UiApp::new(Config::default(), true)
}

fn on_close(_s: &mut UiApp, _tx: &mut Tx) {
    // Tray app: the window goes away, the app (and tray) keep running.
}

fn on_power(s: &mut UiApp, event: PowerEvent, _tx: &mut Tx) {
    if matches!(event, PowerEvent::DidWake { .. }) {
        s.request_refresh();
    }
}

fn on_reopen(_s: &mut UiApp, _has_visible_windows: bool, _tx: &mut Tx) -> bool {
    // False: Rune's default brings the (hidden/closed) window back to front.
    false
}

fn bright_up(s: &mut UiApp, _tx: &mut Tx) {
    ui::hotkey_step(s, 0, 10);
}
fn bright_down(s: &mut UiApp, _tx: &mut Tx) {
    ui::hotkey_step(s, 0, -10);
}
fn vol_up(s: &mut UiApp, _tx: &mut Tx) {
    ui::hotkey_step(s, 2, 5);
}
fn vol_down(s: &mut UiApp, _tx: &mut Tx) {
    ui::hotkey_step(s, 2, -5);
}
fn contrast_up(s: &mut UiApp, _tx: &mut Tx) {
    ui::hotkey_step(s, 1, 5);
}
fn contrast_down(s: &mut UiApp, _tx: &mut Tx) {
    ui::hotkey_step(s, 1, -5);
}

/// Registers the global hotkeys at runtime. (Registering more than three
/// startup shortcuts via `App::global_shortcut` overflows the stack in this
/// Rune revision on Windows, so they go through `AppHandle` instead.)
fn register_hotkeys(handle: &AppHandle<UiApp>) {
    let defs: [(&str, fn(&mut UiApp, &mut Tx)); 6] = [
        ("ctrl+alt+up", bright_up),
        ("ctrl+alt+down", bright_down),
        ("ctrl+alt+right", vol_up),
        ("ctrl+alt+left", vol_down),
        ("ctrl+alt+shift+up", contrast_up),
        ("ctrl+alt+shift+down", contrast_down),
    ];
    for (accel, handler) in defs {
        match accel.parse::<rune::Shortcut>() {
            Ok(shortcut) => {
                if let Err(err) = handle.register_shortcut(shortcut, handler) {
                    eprintln!("backlight: shortcut {accel}: {err}");
                }
            }
            Err(err) => eprintln!("backlight: shortcut {accel}: {err}"),
        }
    }
}

fn main() {
    detach_console_unless_tooling();
    rune::handoff::Handoff::new().init();

    let headless = rune::is_headless();
    rune::set_app_id(APP_ID);

    if !headless {
        if !rune::single_instance(APP_ID) {
            return;
        }
        let _ = rune::set_app_icon(include_bytes!("../assets/icon.png").to_vec());
    }

    let minimized_arg = std::env::args().any(|a| a == "--minimized");
    let cfg = if headless { Config::default() } else { Config::load() };
    let start_minimized = !headless && (minimized_arg || cfg.start_minimized);

    let tray_slot: Arc<Mutex<Option<Tray>>> = Arc::new(Mutex::new(None));

    let spec = AppSpec::<UiApp> {
        min_size: Some((380.0, 560.0)),
        scenes: &[
            ("default", |_: &mut UiApp| {}),
            ("disconnected", |s: &mut UiApp| s.scene_disconnected()),
            ("extremes", |s: &mut UiApp| s.scene_extremes()),
        ],
        ..AppSpec::new("Backlight", (420.0, 620.0), init_state, ui::view)
    };

    let mut app = RuneApp::new(spec)
        .keep_running()
        .release_gpu_when_closed()
        .on_close(on_close)
        .on_power(on_power)
        .on_reopen(on_reopen);

    if start_minimized {
        app = app.windowless();
    }

    let osd_handle = if headless {
        None
    } else {
        Some(app.overlay(osd::spec(), osd::OsdState::default()))
    };

    let app_handle = app.handle();

    let login_initial = if headless {
        ui::LoginState::default()
    } else {
        let status = ui::login_status_now();
        ui::LoginState {
            enabled: status.is_enabled(),
            supported: status.is_supported(),
            busy: false,
            error: None,
        }
    };

    if !headless {
        if let Err(err) = tray::install(
            app_handle.clone(),
            Arc::clone(&tray_slot),
            cfg,
            login_initial.enabled,
        ) {
            eprintln!("backlight: tray unavailable: {err}");
        }
    }

    let handle_for_init = app_handle.clone();
    let tray_for_init = Arc::clone(&tray_slot);
    let login_for_init = login_initial.clone();

    app.init(move || {
        let mut state = UiApp::new(cfg, headless);
        state.app_handle = Some(handle_for_init.clone());
        state.tray = Some(tray_for_init.clone());
        state.login = login_for_init.clone();
        if let Some(overlay) = &osd_handle {
            state.osd = Some(osd::OsdController::new(overlay.clone()));
        }
        if !headless {
            state.worker = Some(worker::spawn(handle_for_init.clone()));
        }
        state
    })
    .on_ready({
        let ready_handle = app_handle.clone();
        let hotkeys_done = Arc::new(AtomicBool::new(false));
        move |_| {
            if !headless {
                if !hotkeys_done.swap(true, Ordering::AcqRel) {
                    register_hotkeys(&ready_handle);
                }
                rune::handoff::signal_ready();
            }
        }
    })
    .run();

    drop(tray_slot.lock().unwrap_or_else(|e| e.into_inner()).take());
}
