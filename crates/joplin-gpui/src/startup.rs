//! Startup window sizing.
//!
//! Instead of opening every window at one fixed size, derive a comfortable
//! initial size from the display's visible work area (excluding the taskbar).
//!
//! Imports are kept narrow so the re-exported `gpui::test` macro does not
//! shadow the plain `#[test]` attribute.

use gpui_kit::{Pixels, Size, px, size};

/// Share of the display work area the window tries to fill.
const FILL: f32 = 0.80;
/// Upper bound so very large displays do not produce a gigantic window.
const MAX_W: f32 = 1440.;
const MAX_H: f32 = 960.;
/// Gap kept between the window and the display edges.
const MARGIN: f32 = 24.;

/// Minimum window size, also used as `window_min_size`.
pub const MIN_W: f32 = 940.;
pub const MIN_H: f32 = 600.;

/// Pick the initial window size for the given visible display area.
pub fn initial_window_size(available: Size<Pixels>) -> Size<Pixels> {
    let avail_w = available.width.as_f32();
    let avail_h = available.height.as_f32();
    let widest = (avail_w - MARGIN).max(MIN_W);
    let tallest = (avail_h - MARGIN).max(MIN_H);
    let w = (avail_w * FILL).clamp(MIN_W, MAX_W).min(widest);
    let h = (avail_h * FILL).clamp(MIN_H, MAX_H).min(tallest);
    size(px(w), px(h))
}

#[cfg(test)]
mod tests {
    use super::{initial_window_size, MAX_H, MAX_W, MIN_H, MIN_W};
    use gpui_kit::{px, size};

    fn dims(w: f32, h: f32) -> (f32, f32) {
        let s = initial_window_size(size(px(w), px(h)));
        (s.width.as_f32(), s.height.as_f32())
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    fn is(w: f32, h: f32, ew: f32, eh: f32) -> bool {
        near(w, ew) && near(h, eh)
    }

    #[test]
    fn scales_with_the_work_area() {
        assert!(is(dims(1440., 860.).0, dims(1440., 860.).1, 1152., 688.));
        assert!(is(dims(1920., 1040.).0, dims(1920., 1040.).1, 1440., 832.));
    }

    #[test]
    fn caps_on_large_displays() {
        assert!(is(dims(3840., 2100.).0, dims(3840., 2100.).1, MAX_W, MAX_H));
    }

    #[test]
    fn holds_the_minimum_on_small_displays() {
        assert!(is(dims(1024., 768.).0, dims(1024., 768.).1, MIN_W, 614.4));
        assert!(is(dims(1200., 700.).0, dims(1200., 700.).1, 960., MIN_H));
        // Never larger than the available area when it can fit the minimum.
        let (w, h) = dims(1000., 620.);
        assert!(w <= 1000. && h <= 620.);
        assert!(is(w, h, MIN_W, MIN_H));
    }
}
