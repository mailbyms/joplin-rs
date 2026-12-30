//! Pin the rem base for a subtree without touching the rest of the window.
//!
//! gpui-component sizes its small button labels with `text_sm()` (0.875rem),
//! which resolves against the window's 16px rem base and renders at 14px.
//! Windows' native menu text is 12px, so the menu bar wraps itself in this
//! element with a rem base of `target / 0.875`.

use gpui_kit::*;

/// Rem base that turns gpui-component's `text_sm` (0.875rem) into `font_px`.
pub fn rem_for_font(font_px: f32) -> Pixels {
    px(font_px / 0.875)
}

/// Wrap `child` so it lays out and paints with `rem` as its rem base.
pub fn fixed<E: IntoElement>(rem: Pixels, child: E) -> RemElement {
    RemElement {
        rem,
        child: child.into_any_element(),
    }
}

pub struct RemElement {
    rem: Pixels,
    child: AnyElement,
}

impl Element for RemElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let rem = self.rem;
        let layout_id = window.with_rem_size(Some(rem), |window| {
            self.child.request_layout(window, cx)
        });
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let rem = self.rem;
        window.with_rem_size(Some(rem), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let rem = self.rem;
        window.with_rem_size(Some(rem), |window| {
            self.child.paint(window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::rem_for_font;

    #[test]
    fn small_button_label_becomes_the_target_size() {
        // gpui-component's `Size::Small` button uses `text_sm()` = 0.875rem.
        let font = 0.875 * rem_for_font(12.).as_f32();
        assert!((font - 12.).abs() < 1e-4, "font={font}");
    }
}
