//! Markdown body presentation and code-block syntax highlighting, aligned
//! with the original Tauri/WebView stylesheet.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use gpui_kit::base::text::{CodeBlock, TextViewDefaults, TextViewStyle};
use gpui_kit::base::Theme;
use gpui_kit::*;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::theme::*;

/// Body text face: Latin UI face with CJK/emoji fallbacks.
pub fn body_font() -> Font {
    Font {
        family: FONT_UI.into(),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Segoe UI Emoji".into(),
            FONT_CJK.into(),
        ])),
        ..Default::default()
    }
}

fn cx_hsla(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// The `TextViewStyle` for Markdown bodies (editor and previews).
pub fn markdown_text_style(theme: &Theme) -> TextViewStyle {
    let heading = |level: u8| -> StyleRefinement {
        let (size, line_height, border, muted) = match level {
            1 => (28., 1.2, true, false),
            2 => (24., 1.225, true, false),
            3 => (20., 1.43, false, false),
            4 => (16., 1.4, false, false),
            5 => (16., 1.4, false, false),
            _ => (16., 1.4, false, true),
        };
        let mut style = StyleRefinement::default()
            .text_size(px(size))
            .line_height(relative(line_height))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(if muted { 0x777777 } else { 0x333333 }));
        if border {
            style = style
                .border_b_1()
                .border_color(rgb(0xeeeeee))
                .pb(px(size * 0.3 + 2.));
        }
        style
    };

    let mut code_block = StyleRefinement::default()
        // Language / copy controls float over the block's top-right corner;
        // they do not reserve a header row.
        .pt(px(12.))
        .pl(px(44.))
        .pr(px(14.))
        .pb(px(14.))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(0xe7eaed))
        .bg(rgb(0xf8f8f8))
        .text_size(px(13.5))
        .line_height(relative(1.55))
        .whitespace_nowrap();
    code_block.overflow.x = Some(Overflow::Scroll);

    TextViewStyle::from_theme(theme)
        .with_foreground(cx_hsla(0x333333))
        .with_muted_foreground(cx_hsla(0x777777))
        .with_link(cx_hsla(0x4183c4))
        .with_link_hover(cx_hsla(0x4183c4))
        .with_code_background(cx_hsla(0xf8f8f8))
        .with_border(cx_hsla(0xdfe2e5))
        .with_paragraph_gap(rems(0.8))
        .with_heading(heading)
        .with_code_block(code_block)
        .with_inline_code_style(
            StyleRefinement::default()
                .text_color(rgb(0x333333))
                .bg(rgb(0xf3f4f4))
                .border_1()
                .border_color(rgb(0xe7eaed))
                .rounded(px(3.))
                .px(px(4.8))
                .py(px(1.6))
                .text_size(px(14.4)),
        )
        .with_blockquote_style(
            StyleRefinement::default()
                .border_l_4()
                .border_color(rgb(0xdfe2e5))
                .pl(px(15.))
                .pr(px(15.))
                .text_color(rgb(0x777777)),
        )
        .with_list_style(StyleRefinement::default().text_color(rgb(0x333333)))
        .with_table(
            StyleRefinement::default()
                .bg(rgb(0xfdfeff))
                .border_1()
                .border_color(rgb(0xdfe2e5)),
        )
        .with_table_head(
            StyleRefinement::default()
                .bg(rgb(0xf8f8f8))
                .text_color(rgb(0x333333))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .with_table_cell(StyleRefinement::default().px(px(13.)).py(px(6.)))
        .with_dark(false)
}

/// Installs the Markdown style and code highlighter as application defaults
/// (replacing the component library's defaults; must run after `gpui_kit::init`).
pub fn install_text_defaults(cx: &mut App) {
    let theme = Theme::global(cx);
    TextViewDefaults::new()
        .with_style(markdown_text_style(&theme))
        .with_inherit_text_color(true)
        .with_code_block_highlighter(highlight_code_block)
        .install(cx);
}

// ------------------------------------------------------------ highlighting

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// The syntax for a code fence language name.
fn find_syntax(language: &str) -> Option<&'static SyntaxReference> {
    let syntaxes = &*SYNTAXES;
    let lower = language.trim().to_lowercase();
    let canonical = match lower.as_str() {
        "plain" | "plaintext" | "text" => return None,
        "jsonc" => "json",
        "sh" => "bash",
        "c++" => "cpp",
        "cs" => "csharp",
        "scss" => "css",
        "ex" => "elixir",
        "js" => "javascript",
        "kt" | "kts" | "ktm" => "kotlin",
        "makefile" => "make",
        "md" | "mdx" => "markdown",
        "markdown-inline" => "markdown_inline",
        "php3" | "php4" | "php5" | "phtml" => "php",
        "protobuf" => "proto",
        "py" | "pyi" => "python",
        "rb" => "ruby",
        "rs" => "rust",
        "ts" => "typescript",
        "yml" => "yaml",
        "shell" | "shellscript" => "bash",
        "node" => "javascript",
        other => other,
    };
    let alias = match canonical {
        "csharp" => "cs",
        "make" => "Makefile",
        "markdown_inline" => "md",
        "embedded_template" | "ejs" => "erb",
        other => other,
    };
    [lower.as_str(), canonical, alias]
        .into_iter()
        .find_map(|token| syntaxes.find_syntax_by_token(token))
        .filter(|syntax| syntax.name != "Plain Text")
}

/// Maps a TextMate scope to a semantic token category.
fn semantic_name(scope: &Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let is = |prefix: &str| {
        scope == prefix
            || scope
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
    };
    let name = if is("punctuation")
        || is("invalid")
        || is("meta")
        || is("source")
        || is("text")
    {
        return None;
    } else if is("comment.block.documentation") || is("comment.line.documentation") {
        "comment.doc"
    } else if is("comment") {
        "comment"
    } else if is("constant.character.escape") {
        "string.escape"
    } else if is("string.regexp") {
        "string.regex"
    } else if is("string") {
        "string"
    } else if is("constant.numeric") {
        "number"
    } else if is("constant.language.boolean") {
        "boolean"
    } else if is("constant") || is("support.constant") || is("entity.name.constant") {
        "constant"
    } else if is("keyword.operator") {
        "operator"
    } else if is("keyword.control.import") || is("meta.preprocessor") {
        "preproc"
    } else if is("keyword") || is("storage.modifier") {
        "keyword"
    } else if is("storage.type") {
        if [
            "class", "enum", "function", "impl", "interface", "module", "namespace", "struct",
            "trait", "type", "let", "var", "const",
        ]
        .iter()
        .any(|word| scope.contains(word))
        {
            "keyword"
        } else {
            "type"
        }
    } else if is("entity.name.function")
        || is("support.function")
        || is("variable.function")
        || is("meta.function-call")
    {
        "function"
    } else if is("entity.name.type")
        || is("entity.name.class")
        || is("entity.name.struct")
        || is("entity.name.enum")
        || is("entity.name.trait")
        || is("entity.name.interface")
        || is("entity.other.inherited-class")
        || is("support.type")
        || is("support.class")
    {
        "type"
    } else if is("entity.name.tag") {
        "tag"
    } else if is("entity.other.attribute-name") {
        "attribute"
    } else if is("entity.name.label") {
        "label"
    } else if is("entity.name.section") || is("markup.heading") {
        "title"
    } else if is("variable.language") {
        "variable.special"
    } else if is("variable.other.member")
        || is("variable.other.property")
        || is("support.variable.property")
        || is("meta.mapping.key")
    {
        "property"
    } else if is("variable") {
        "variable"
    } else if is("markup.bold") {
        "emphasis.strong"
    } else if is("markup.italic") {
        "emphasis"
    } else if is("markup.underline.link") {
        "link_uri"
    } else if is("markup.raw") {
        "text.literal"
    } else {
        return None;
    };
    Some(name)
}

/// One Dark colours on the light code surface.
fn style_for(name: &str) -> Option<HighlightStyle> {
    let color = |hex: u32| Some(cx_hsla(hex));
    let mut style = HighlightStyle::default();
    match name {
        "comment" | "comment.doc" => {
            style.color = color(0x7f848e);
            style.font_style = Some(FontStyle::Italic);
        }
        "string" => style.color = color(0x98c379),
        "string.escape" | "string.regex" | "operator" => style.color = color(0x56b6c2),
        "number" | "boolean" | "constant" => style.color = color(0xd19a66),
        "keyword" | "preproc" => style.color = color(0xc678dd),
        "type" => style.color = color(0xe5c07b),
        "function" | "link_uri" => style.color = color(0x61afef),
        "tag" | "property" | "variable" | "variable.special" | "label" => {
            style.color = color(0xe06c75)
        }
        "attribute" => style.color = color(0xd19a66),
        "title" => {
            style.color = color(0xe06c75);
            style.font_weight = Some(FontWeight::BOLD);
        }
        "emphasis.strong" => style.font_weight = Some(FontWeight::BOLD),
        "emphasis" => style.font_style = Some(FontStyle::Italic),
        _ => return None,
    }
    Some(style)
}

/// Code-block highlighter for `TextViewDefaults`.
pub fn highlight_code_block(block: &CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> {
    // The editor's projected code blocks carry their language in `meta` so
    // the shared renderer does not draw its default corner language label.
    let Some(lang) = block.lang().or_else(|| block.meta()) else {
        return Vec::new();
    };
    let Some(syntax) = find_syntax(lang.as_ref()) else {
        return Vec::new();
    };
    let code = block.code();
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut names: HashMap<Scope, Option<&'static str>> = HashMap::new();
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();

    let mut offset = 0usize;
    for line in LinesWithEndings::from(code.as_ref()) {
        let mut push = |range: Range<usize>, stack: &ScopeStack, out: &mut Vec<(Range<usize>, HighlightStyle)>| {
            if range.is_empty() {
                return;
            }
            let name = stack.scopes.iter().rev().find_map(|scope| {
                *names
                    .entry(*scope)
                    .or_insert_with(|| semantic_name(scope))
            });
            let Some(style) = name.and_then(style_for) else {
                return;
            };
            match out.last_mut() {
                Some((last, last_style)) if last.end == range.start && *last_style == style => {
                    last.end = range.end;
                }
                _ => out.push((range, style)),
            }
        };
        let mut cursor = 0usize;
        if let Ok(operations) = state.parse_line(line, &SYNTAXES) {
            for (index, operation) in operations {
                push(offset + cursor..offset + index, &stack, &mut out);
                let _ = stack.apply(&operation);
                cursor = index;
            }
        }
        push(offset + cursor..offset + line.len(), &stack, &mut out);
        offset += line.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{CodeBlock, highlight_code_block};

    #[test]
    fn code_blocks_highlight_by_lang_or_meta() {
        let normal = CodeBlock::from_code("fn main() {}", Some("rust"));
        let projected = CodeBlock::from_code("fn main() {}", None::<&str>).with_meta(Some("rust".into()));
        let expected = highlight_code_block(&normal);
        assert!(!expected.is_empty(), "rust code gets highlighted");
        assert_eq!(highlight_code_block(&projected), expected);
        assert!(highlight_code_block(&CodeBlock::from_code("plain", None::<&str>)).is_empty());
    }
}
