//! Small non-interactive on-screen display shown when a hotkey or tray preset changes a value.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rune::tok::{self, radius, space, type_};
use rune::{Align, Color, Cx, El, GridTrack, OverlayHandle, OverlaySpec, ScreenEdge, col, el, oklch, oklcha, row, text};

use crate::ui::{Glyph, glyph_el};

const HIDE_AFTER: Duration = Duration::from_millis(1500);
const WIDTH: f32 = 304.0;
const HEIGHT: f32 = 64.0;

#[derive(Clone, Debug)]
pub struct OsdState {
    pub label: String,
    pub value: u32,
    pub max: u32,
    pub accent: Color,
    pub glyph: Glyph,
}

impl Default for OsdState {
    fn default() -> Self {
        Self {
            label: String::new(),
            value: 0,
            max: 100,
            accent: oklch(0.78, 0.15, 72.0),
            glyph: Glyph::Sun,
        }
    }
}

/// Cloneable handle the app state keeps to drive the overlay without owning its window.
#[derive(Clone)]
pub struct OsdController {
    overlay: OverlayHandle<OsdState>,
    generation: Arc<AtomicU64>,
}

impl OsdController {
    pub fn new(overlay: OverlayHandle<OsdState>) -> Self {
        Self { overlay, generation: Arc::new(AtomicU64::new(0)) }
    }

    pub fn show(&self, label: &str, value: u32, max: u32, accent: Color, glyph: Glyph) {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let label = label.to_owned();
        let max = max.max(1);
        self.overlay.update(move |state, _| {
            state.label = label;
            state.value = value;
            state.max = max;
            state.accent = accent;
            state.glyph = glyph;
        });
        self.overlay.show();

        let overlay = self.overlay.clone();
        let current = Arc::clone(&self.generation);
        let _ = rune::task::spawn_after("backlight-osd-hide", HIDE_AFTER, move || {
            if current.load(Ordering::Relaxed) == generation {
                overlay.hide();
            }
        });
    }

    pub fn hide(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.overlay.hide();
    }

    pub fn overlay(&self) -> &OverlayHandle<OsdState> {
        &self.overlay
    }
}

pub fn spec() -> OverlaySpec<OsdState> {
    OverlaySpec::new("backlight-osd", (332.0, 92.0), view)
        .edge(ScreenEdge::Bottom)
        .align(Align::Center)
        .margin(56.0)
}

fn track(frac: f32, accent: Color) -> El {
    let frac = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    let rest = (1.0 - frac).max(0.0);
    el()
        .key("osd-track")
        .w_full()
        .h(6.0)
        .radius(3.0)
        .fill(oklcha(1.0, 0.0, 0.0, 0.14))
        .grid_columns(&[GridTrack::new(0.0, frac), GridTrack::new(0.0, rest)])
        .child(el().key("osd-fill").grid_place(0, 1, 0, 1).h(6.0).radius(3.0).fill(accent).a11y_hidden())
        .a11y_hidden()
}

fn view(state: &OsdState, _cx: &mut Cx<OsdState>) -> El {
    let max = state.max.max(1);
    let frac = state.value as f32 / max as f32;
    let accent = state.accent;
    let text_primary = oklch(0.965, 0.003, 265.0);
    let text_secondary = oklch(0.77, 0.008, 265.0);

    row().key("osd-root").w_full().h_full().center().child(
        row()
            .key("osd-pill")
            .w(WIDTH)
            .h(HEIGHT)
            .px(14.0)
            .gap(space::S3)
            .center_y()
            .radius(16.0)
            .fill(oklch(0.17, 0.006, 265.0).alpha(0.96))
            .border(1.0, oklcha(1.0, 0.0, 0.0, 0.10))
            .shadow(6.0, 20.0, oklcha(0.0, 0.0, 0.0, 0.35))
            .shadow(1.0, 2.0, oklcha(0.0, 0.0, 0.0, 0.45))
            .role("status")
            .label(format!("{} {} percent", state.label, state.value))
            .child(
                row()
                    .key("osd-icon")
                    .size(36.0, 36.0)
                    .center()
                    .radius(radius::MD + 2.0)
                    .fill(accent.alpha(0.18))
                    .child(glyph_el(state.glyph, 18.0, accent).a11y_hidden()),
            )
            .child(
                col()
                    .key("osd-body")
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(7.0)
                    .child(
                        row()
                            .key("osd-labels")
                            .w_full()
                            .center_y()
                            .justify_between()
                            .child(text(state.label.clone()).key("osd-label").font(type_::LABEL).color(text_secondary))
                            .child(
                                text(format!("{}%", state.value))
                                    .key("osd-value")
                                    .font(rune::TextStyle::new(15.0, 650.0))
                                    .color(text_primary),
                            ),
                    )
                    .child(track(frac, accent)),
            ),
    )
}

#[allow(dead_code)]
fn _theme_anchor() -> (f32, tok::Theme) {
    (space::S2, tok::theme(true))
}
