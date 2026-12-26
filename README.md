# Backlight

**Backlight is a native, lightweight alternative to
[Twinkle Tray](https://github.com/xanderfrangos/twinkle-tray)** for
controlling a monitor's brightness, contrast, volume, and RGB gains over
DDC/CI — with a tray icon, global hotkeys, and an on-screen display.

Twinkle Tray is a fine app, but it's Electron-based: a Chromium renderer, a
GPU process, and friends, idling around **~400 MB of working set** across
4–5 processes. Backlight has **no Electron and no webview at all** — it's a
single native Rust binary built on [Rune](https://github.com/anomalyco/rune),
and it sits in the tray using **~19 MB**. See the
[comparison below](#how-it-compares-to-twinkle-tray).

![Backlight window](docs/screenshot-dark.png)

## Features

- **Native & lightweight** — single-process Rust app on Rune's DX12 renderer;
  no Electron, no webview, no bundled Chromium (see the
  [comparison](#how-it-compares-to-twinkle-tray)).
- **Six sliders** — Brightness, Contrast, Volume, and Red/Green/Blue gains,
  read live from the monitor over DDC/CI.
- **Tray icon & menu** — click to open, right-click for brightness/volume
  presets (25/50/75/100 %), OSD and launch-at-login toggles, refresh, quit.
- **Global hotkeys** (work from any app):
  | Shortcut | Action |
  | --- | --- |
  | `Ctrl+Alt+↑` / `Ctrl+Alt+↓` | Brightness ±10 |
  | `Ctrl+Alt+→` / `Ctrl+Alt+←` | Volume ±5 |
  | `Ctrl+Alt+Shift+↑` / `Ctrl+Alt+Shift+↓` | Contrast ±5 |
- **On-screen display** — a small pill pops up bottom-center when a hotkey or
  tray preset changes a value, and fades away after ~1.5 s:

  ![On-screen display](docs/osd.png)

- **Close-to-tray** — closing the window keeps the app alive in the tray;
  reopening restores the same window and state.
- **Launch at login** — optional, starts minimized in the tray (`--minimized`).
- **Single instance** — launching again just brings the running copy forward.
- **Persistent settings** — `start_minimized` and `osd` in
  `%APPDATA%\backlight\config.ini`.
- **Light & dark themes** — follows the Windows system appearance.
- **Keyboard accessible** — sliders are real `role="slider"` controls: Tab to
  one, arrow keys step, Home/End jump to the ends.

## How it compares to Twinkle Tray

Memory, measured side by side on the development machine (Windows 11,
RTX 5060; Backlight 0.1.0 release build, Twinkle Tray 1.17.2). Twinkle Tray
numbers are summed across all of its processes (main + renderers + GPU);
Backlight is a single process.

| State | Backlight working set | Backlight private | Twinkle Tray working set | Twinkle Tray private |
| --- | ---: | ---: | ---: | ---: |
| **Idle (in the tray)** | **19 MB** | **3.7 MB** | 408 MB | 283 MB |
| **Window / panel open** | 147 MB | 150 MB | 507 MB | 324 MB |

In other words, at idle Backlight uses roughly **20× less working set** (and
~75× less private memory) than Twinkle Tray; even with its window open it's
about 3.4× lighter. After opening and closing Backlight's window once, tray
memory settles around 77 MB working set while the OS trims the released GPU
pages — launched straight into the tray (`--minimized`, the login-item mode)
it never creates the GPU device at all and stays at ~19 MB.

Why the difference? Backlight's windowed cost is mostly Rune's DX12
rendering device; in the tray that device is never created (or is released
on close). Twinkle Tray carries a full Chromium/Electron runtime in every
state. Backlight trades Twinkle Tray's multi-monitor support and plugin
ecosystem for staying out of the way — one monitor, one process, no webview.

## Requirements

- **Windows 10/11 (64-bit)** — the app uses Win32 and the DXVA2 DDC/CI API.
- A monitor with **DDC/CI enabled** (usually a setting in the monitor's own
  on-screen menu) connected over DisplayPort or HDMI.
- To build from source: a stable Rust toolchain with the MSVC target
  (`x86_64-pc-windows-msvc`). No other native dependencies — the Win32 calls
  are imported directly from system DLLs.

It was developed and tested against a **Koorui 24E4 (HKC2496)**, but any
DDC/CI monitor exposing the standard VCP codes below should work; unsupported
features simply show as disabled.

## Supported monitor features (VCP codes)

| Feature | VCP code | Notes |
| --- | --- | --- |
| Brightness | `0x10` | |
| Contrast | `0x12` | |
| Red gain | `0x16` | |
| Green gain | `0x18` | |
| Blue gain | `0x1A` | |
| Volume | `0x62` | Only if the monitor has speakers / a volume control |

Power mode (`0xD6`) and input source (`0x60`) are deliberately **not**
exposed: on many monitors writing them can blank the display or switch inputs
unexpectedly, and a crashed app could leave you staring at a black screen.

## Building

```powershell
cargo build --release
```

The binary lands at `target\release\backlight.exe` (~18 MB). That's the
whole distribution — no installer, no runtime files to deploy.

For development you can enable the `devtools` feature, which turns on Rune's
headless tooling (`--snap`, `--tree`, `--scene`):

```powershell
cargo build --features devtools
target\debug\backlight.exe --snap out.png            # render a screenshot
target\debug\backlight.exe --snap out.png --scene disconnected
target\debug\backlight.exe --list-scenes             # default | disconnected | extremes
cargo test
```

Rune is pinned to a specific git revision (`fe9b5cfd…`) in `Cargo.toml`, and
`.cargo/config.toml` enables `git-fetch-with-cli` for reliable fetching.

## Usage

1. Launch `backlight.exe`. It reads the current values from your monitor
   (the header shows `Connected` once it succeeds) and opens the panel.
2. Drag sliders, or use the hotkeys above from any app.
3. Close the window any time — Backlight keeps running in the tray. Click
   the tray icon (a sun glyph) to bring it back; right-click for presets and
   settings. Use **Quit** in the tray menu to exit fully.
4. Optional toggles in the window's settings card:
   - **Launch at login** — registers `"…\backlight.exe" --minimized` under
     `HKCU\...\Run`, so it starts in the tray at sign-in. You can also remove
     it from Task Manager → Startup apps.
   - **Start in tray** — manual launches also start minimized.
   - **On-screen display** — show/hide the OSD pill for hotkey/tray changes.

### Command line

| Flag | Effect |
| --- | --- |
| `--minimized` | Start with no window, tray only (used by the login item) |
| `--snap <path>` / `--tree <path>` / `--scene <name>` | Headless rendering (debug `devtools` builds only) |

Backlight is a Windows **GUI-subsystem** app: it opens no console window, and
launching it from a terminal returns your prompt immediately — closing that
terminal later will not kill the tray app. (Headless tooling flags are the
exception: they keep the console so their output stays visible.)

### Configuration file

Settings live in `%APPDATA%\backlight\config.ini`:

```ini
; Backlight settings
start_minimized=false
osd=true
```

Missing keys fall back to the defaults above; unknown keys are ignored.

## How it works

```
┌─────────────────────────────── UI thread (Rune) ───────────────────────────────┐
│  ui.rs     App state + view: cards, custom sliders, toggles, status pill      │
│  osd.rs    Overlay pill shown on hotkey/tray changes (auto-hides ~1.5 s)      │
│  tray.rs   Tray icon (programmatic sun glyph) + menu + event handling         │
│  main.rs   Wiring: single instance, hotkeys, login item, power/wake refresh   │
└───────────────────────────────────┬────────────────────────────────────────────┘
                                    │  mpsc commands (Set / Refresh)
┌───────────────────────────────────▼──────────── DDC worker thread ────────────┐
│  worker.rs Owns the monitor handle. Coalesces rapid slider writes so only     │
│            the latest value per feature hits the monitor. Emits snapshots /   │
│            errors back to the UI. Retries silently while the display sleeps.  │
└───────────────────────────────────┬────────────────────────────────────────────┘
                                    │  raw-dylib FFI (no crates)
┌───────────────────────────────────▼────────────────────────────────────────────┐
│  ddc.rs    DXVA2 (`GetVCPFeatureAndVCPFeatureReply` / `SetVCPFeature` under   │
│            the hood), monitor enumeration, EDID name/vendor decoding          │
└────────────────────────────────────────────────────────────────────────────────┘
```

Design notes:

- **No Èlectron-style baggage.** The UI is Rune's native DX12 renderer; the
  release profile uses `opt-level = "s"`, thin LTO, one codegen unit, and
  stripped symbols. Rune is built with only the features the app needs
  (`direct-dx12`, `full-runtime`, `desktop-shell`, `text-system-core`).
- **DDC/CI is slow** (~50 ms per read on the test monitor), so the worker
  thread owns the physical monitor handle, reads an initial snapshot, and
  coalesces slider drags — intermediate values never reach the monitor.
- **Custom sliders** are built directly on Rune's `El` primitives
  (grid-based track/fill/knob, `on_drag` / `on_step` / `on_set_value`)
  instead of a widget kit, keeping the feature set lean.
- **Workaround:** registering more than three startup shortcuts with
  `App::global_shortcut` overflows the stack in this Rune revision on
  Windows, so the six hotkeys are registered at runtime via
  `AppHandle::register_shortcut` from `on_ready` instead.

## Troubleshooting

- **“Offline” / “Monitor unavailable” in the header** — the monitor didn't
  answer DDC/CI. Check that DDC/CI is enabled in the monitor's own menu, try
  a different cable/port (DisplayPort and HDMI usually work; USB-C docks
  sometimes don't pass DDC), then press **Refresh**.
- **A slider is greyed out** — that VCP feature isn't exposed by your
  monitor (reading it returned an error), or the monitor is currently
  unreachable. Greyed-out volume usually means the display has no speakers
  or no DDC/CI volume control.
- **Values occasionally fail to read right after a change** — DDC/CI traffic
  is slow and some monitors drop a read while they're still applying the
  previous write. The worker retries reads and reconnects on its own; press
  **Refresh** if the panel looks stale.
- **Hotkeys do nothing** — another app may already own `Ctrl+Alt+…`
  (registration fails silently and is reported on stderr in dev builds
  only). Try closing the conflicting app. Note the tray presets always work
  as a fallback.
- **It doesn't start at login any more** — check Task Manager → Startup apps
  (Backlight may have been disabled there; that shows as “Requires approval”
  until re-enabled), or toggle **Launch at login** off and on again in the
  app. The registration is a per-user `Run` key value named
  `dev.backlight.app`.
- **Wrong monitor is controlled** — Backlight uses the primary display's
  first DDC/CI-capable physical monitor. Multi-monitor selection isn't
  supported yet.

## Project layout

```
Cargo.toml            Package manifest; Rune pinned to a git revision,
                      lean release profile (opt-level "s", thin LTO, strip)
.cargo/config.toml    git-fetch-with-cli for reliable Rune fetching
assets/icon.png       256×256 app icon (title bar / taskbar / Alt+Tab)
docs/                 README screenshots
src/
  main.rs             Entry point: handoff, single instance, hotkeys,
                      tray/login wiring, OSD + worker setup
  ui.rs               App state and view: header, cards, custom sliders,
                      settings toggles, footer; login/OSD toggle logic
  worker.rs           DDC worker thread: snapshot reads, write coalescing,
                      disconnect/reconnect handling
  ddc.rs              Zero-dependency DXVA2 DDC/CI backend (raw-dylib FFI),
                      monitor enumeration, EDID vendor/name decoding
  tray.rs             Programmatic tray icon rasterizer + menu + events
  osd.rs              Bottom-center OSD overlay (generation-timed auto-hide)
  config.rs           Tiny INI parser/writer for %APPDATA%\backlight\config.ini
```

## Development

```powershell
cargo build --features devtools   # debug build with headless tooling
cargo test                        # unit tests (config parser)
cargo build --release             # lean release build
```

Headless scenes for visual checks: `default`, `disconnected`, and
`extremes` (sliders at their minimums/maximums). Use `--snap <path>` /
`--tree <path>` to render or dump the layout without opening a window.

Code style: `cargo fmt` defaults; modules are single-purpose files matching
the layout above. The DDC layer (`ddc.rs`) is the only `unsafe` code in the
crate — everything else is safe Rust.

## Limitations

- Windows only (Win32 + DXVA2).
- One monitor: the primary display's first DDC/CI-capable panel.
- No power/input-source control (deliberate — see above).
- RGB gains were verified end-to-end (write/read-back) on the Koorui 24E4;
  on other monitors they may be read-only or unsupported, in which case the
  sliders stay disabled.

## License

MIT — see [LICENSE](LICENSE).

