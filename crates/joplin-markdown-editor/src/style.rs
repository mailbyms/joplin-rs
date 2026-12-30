use gpui::{Hsla, Pixels};

use gpui_kit::base::SemanticThemeTokens;

/// Presentation seam for [`super::BlockEditor`]. Private fields, `with_*`
/// setters and readers (ARCHITECTURE.md invariant 12). Unset colours are
/// transparent and are filled from the theme tokens by [`Self::resolved`],
/// mirroring `InputEditorStyle::resolved`.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockEditorStyle {
    foreground: Hsla,
    muted_foreground: Hsla,
    caret: Hsla,
    caret_width: Pixels,
    selection: Hsla,
    composition_underline: Hsla,
    /// Accent used for drag affordances: the border around a selected block
    /// and the drop indicator line while reordering.
    accent: Hsla,
}

impl Default for BlockEditorStyle {
    fn default() -> Self {
        let unset = Hsla::transparent_black();
        Self {
            foreground: unset,
            muted_foreground: unset,
            caret: unset,
            caret_width: crate::support::CURSOR_WIDTH,
            selection: unset,
            composition_underline: unset,
            accent: unset,
        }
    }
}

macro_rules! style_field {
    ($with:ident, $get:ident, $ty:ty) => {
        pub fn $with(mut self, value: $ty) -> Self {
            self.$get = value;
            self
        }
        pub fn $get(&self) -> $ty {
            self.$get
        }
    };
}

impl BlockEditorStyle {
    style_field!(with_foreground, foreground, Hsla);
    style_field!(with_muted_foreground, muted_foreground, Hsla);
    style_field!(with_caret, caret, Hsla);
    style_field!(with_caret_width, caret_width, Pixels);
    style_field!(with_selection, selection, Hsla);
    style_field!(with_composition_underline, composition_underline, Hsla);
    style_field!(with_accent, accent, Hsla);

    /// Whether no selection colour was set, so the view uses the text
    /// renderer's own (`TextViewStyle::selection`).
    pub(crate) fn selection_is_default(&self) -> bool {
        self.selection.a == 0.
    }

    /// Fill unset colours from the active palette.
    pub fn resolved(&self, tokens: &SemanticThemeTokens) -> Self {
        let colors = &tokens.colors;
        let or = |value: Hsla, fallback: Hsla| if value.a == 0. { fallback } else { value };
        let foreground = or(self.foreground, colors.foreground);
        let selection = or(self.selection, colors.selection);
        // Without an explicit accent, use the selection hue at full opacity so
        // drag highlights follow the theme's highlight colour family.
        let accent = or(self.accent, Hsla { a: 1., ..selection });
        Self {
            foreground,
            muted_foreground: or(self.muted_foreground, colors.muted_foreground),
            caret: or(self.caret, foreground),
            selection,
            composition_underline: or(self.composition_underline, foreground),
            accent,
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::rgba;
    use gpui_kit::base::SemanticThemeTokens;

    #[test]
    fn accent_follows_the_selection_hue_unless_overridden() {
        let tokens = SemanticThemeTokens::default();
        let style = BlockEditorStyle::default().resolved(&tokens);
        let selection = tokens.colors.selection;
        assert_eq!(
            style.accent(),
            Hsla { a: 1., ..selection },
            "the default accent is the selection colour made opaque"
        );
        assert!(style.accent().a == 1.);

        let blue = Hsla::from(rgba(0x1d4ed8ff));
        let overridden = BlockEditorStyle::default()
            .with_accent(blue)
            .resolved(&tokens);
        assert_eq!(overridden.accent(), blue);
    }
}
