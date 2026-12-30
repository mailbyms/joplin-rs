//! Editor construction and outline-position helpers for both editor modes.

use gpui_kit::component::input::EditorState;
use gpui_kit::*;
use markdown_editor::{BlockEditorState, BlockKind, BlockPosition, BlockSelection, ClipboardPolicy};

/// Build a fresh Markdown source editor for one note.
pub fn create_source_editor(body: &str, window: &mut Window, cx: &mut App) -> Entity<EditorState> {
    let body = body.to_string();
    cx.new(|cx| {
        let state = EditorState::new(window, cx).language("markdown");
        state.default_value(body)
    })
}

/// Build a fresh WYSIWYG (typewriter) editor for one note.
pub fn create_wysiwyg_editor(
    body: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<BlockEditorState> {
    let body = body.to_string();
    cx.new(|cx| {
        BlockEditorState::new(window, cx)
            .with_source(&body)
            // The host intercepts paste so clipboard images and files become
            // Joplin resources instead of raw text.
            .with_clipboard_policy(ClipboardPolicy::Host)
    })
}

/// Byte offsets of headings in document order, matching `pulldown-cmark`'s
/// parse used by `joplin_core::markdown::render` (which produces the outline).
pub fn heading_offsets(source: &str) -> Vec<usize> {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_SMART_PUNCTUATION);
    options.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    let mut offsets = Vec::new();
    let mut in_heading = false;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { .. }) if !in_heading => {
                in_heading = true;
                offsets.push(range.start);
            }
            Event::End(TagEnd::Heading(_)) => in_heading = false,
            _ => {}
        }
    }
    offsets
}

/// The N-th heading leaf (in document order) of the WYSIWYG editor.
pub fn nth_heading_block(state: &BlockEditorState, index: usize) -> Option<markdown_editor::BlockId> {
    let doc = state.model().document();
    doc.leaves()
        .filter(|leaf| matches!(leaf.kind(), BlockKind::Heading { .. }))
        .nth(index)
        .map(|leaf| leaf.id())
}

/// Move the caret of the WYSIWYG editor to the start of the N-th heading.
pub fn jump_to_heading_wysiwyg(
    state: &mut BlockEditorState,
    index: usize,
    cx: &mut Context<BlockEditorState>,
) -> bool {
    let Some(block) = nth_heading_block(state, index) else {
        return false;
    };
    let selection = BlockSelection::caret(BlockPosition::new(block, 0));
    if state.set_selection(selection, cx).is_ok() {
        // Outline jumps align the heading with the top of the viewport (or
        // the end of the document when there is not enough content below).
        state.reveal_caret_at_top(cx);
        true
    } else {
        false
    }
}

/// Select the byte offset of the N-th heading in the source editor, which
/// scrolls the caret into view.
pub fn jump_to_heading_source(
    editor: &mut EditorState,
    source: &str,
    index: usize,
    cx: &mut Context<EditorState>,
) {
    if let Some(offset) = heading_offsets(source).get(index).copied() {
        editor.set_selected_range(offset..offset, cx);
    }
}
