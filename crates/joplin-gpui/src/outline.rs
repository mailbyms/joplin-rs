//! Geometry of the floating outline drawer at the top-left of the note body.
//!
//! Kept free of `gpui_kit::*` so the plain `#[test]` attribute is not
//! shadowed by the re-exported `gpui::test` macro.

use gpui_kit::{Pixels, px};

/// Drawer width in logical pixels (matches the original Tauri stylesheet).
pub const OUTLINE_W: f32 = 180.;
/// The drawer hangs from below the 56px note header.
pub const OUTLINE_TOP: f32 = 56.;
pub const OUTLINE_PAD_TOP: f32 = 14.;
pub const OUTLINE_PAD_BOTTOM: f32 = 18.;
/// `大纲` title row: 16px line box + 8px bottom margin.
pub const OUTLINE_TITLE_H: f32 = 24.;
/// One heading row (single-line, 12px text) and the 1px gap between rows.
pub const OUTLINE_ITEM_H: f32 = 25.;
pub const OUTLINE_ITEM_GAP: f32 = 1.;
/// Height of the status bar the drawer must stay above.
pub const STATUS_BAR_H: f32 = 28.;
/// In-app menu bar above the workspace row (drawn on platforms without a
/// native menu bar, see `render_shell`).
#[cfg(not(target_os = "macos"))]
pub const MENU_BAR_H: f32 = 30.;
#[cfg(target_os = "macos")]
pub const MENU_BAR_H: f32 = 0.;

/// Height of the outline drawer for `items` headings: content-driven rather
/// than a fixed full-height panel, clamped to the room above the status bar
/// so a long outline scrolls inside the drawer.
pub fn outline_panel_height(items: usize, viewport_h: Pixels) -> Pixels {
    let items = items.max(1);
    let content = px(OUTLINE_PAD_TOP
        + OUTLINE_TITLE_H
        + OUTLINE_PAD_BOTTOM
        + items as f32 * OUTLINE_ITEM_H
        + (items - 1) as f32 * OUTLINE_ITEM_GAP);
    let room = viewport_h - px(MENU_BAR_H + OUTLINE_TOP + STATUS_BAR_H);
    content.min(room.max(px(OUTLINE_TITLE_H + OUTLINE_PAD_TOP + OUTLINE_PAD_BOTTOM)))
}

/// Left offset of the drawer inside the note workspace: its left edge lines
/// up with the window-space pointer position `anchor_x` that opened it,
/// clamped so the drawer never leaves the workspace.
pub fn outline_panel_left(anchor_x: Pixels, workspace_left: Pixels, workspace_w: Pixels) -> Pixels {
    let max = (workspace_w - px(OUTLINE_W)).max(px(0.));
    (anchor_x - workspace_left).clamp(px(0.), max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_panel_height_follows_the_heading_count_and_is_capped() {
        let tall = px(1000.);
        let one = outline_panel_height(1, tall);
        let three = outline_panel_height(3, tall);
        assert_eq!(
            one,
            px(OUTLINE_PAD_TOP + OUTLINE_TITLE_H + OUTLINE_PAD_BOTTOM + OUTLINE_ITEM_H),
            "a one-heading drawer hugs its title and single row"
        );
        assert_eq!(
            three,
            one + px(2. * (OUTLINE_ITEM_H + OUTLINE_ITEM_GAP)),
            "each extra heading adds one row and gap"
        );
        assert_eq!(
            outline_panel_height(60, tall),
            tall - px(MENU_BAR_H + OUTLINE_TOP + STATUS_BAR_H),
            "a long outline stops above the status bar and scrolls"
        );
    }

    #[test]
    fn drawer_left_edge_tracks_the_pointer_and_stays_inside_the_workspace() {
        let left = px(500.);
        let width = px(900.);
        assert_eq!(
            outline_panel_left(px(530.), left, width),
            px(30.),
            "the drawer starts right under the pointer that opened it"
        );
        assert_eq!(
            outline_panel_left(px(1400.), left, width),
            width - px(OUTLINE_W),
            "a pointer near the right edge keeps the drawer inside the workspace"
        );
        assert_eq!(
            outline_panel_left(px(100.), left, width),
            px(0.),
            "a pointer left of the workspace clamps to its left edge"
        );
    }
}
